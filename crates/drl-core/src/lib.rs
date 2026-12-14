//! The DeckyReloaded core: everything the panel and Steam ask for on the loader's port (1337). Plugins run in processes
//! that a Python host forks (docs/design/python-host.md); the core is connected to the host (`host.rs`) and to each
//! plugin (`plugins.rs`).

mod backup;
pub mod blocklist;
mod filepicker;
mod files;
mod github;
#[cfg(unix)]
pub mod host;
mod host_user;
pub mod inspect;
pub mod installed;
pub mod installer;
mod legacy;
pub mod manager;
#[cfg(target_os = "linux")]
mod memory;
pub mod net;
mod owners;
mod peer;
pub mod plugins;
mod previous;
mod refusals;
mod report;
pub mod requests;
pub mod rescue;
pub mod routes;
pub mod safe_mode;
pub mod signature;
pub mod steam;
pub mod supervisor;
mod system;
pub mod updater;
#[cfg(target_os = "linux")]
mod watcher;
pub mod ws;

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;

pub(crate) type Body = BoxBody<Bytes, hyper::Error>;

/// What a plugin can ask DeckyReloaded for: `DRL_FEATURES` for its backend, `drl/about` for the panel
/// (docs/design/detection.md). A name is only ever added.
pub const FEATURES: &[&str] = &[
    "permissions",
    "updates",
    "resources",
    "min_version",
    "cleanup",
];

/// Hop-by-hop headers belong to one connection and are not passed on (RFC 9110 §7.6.1).
const HOP_BY_HOP: [HeaderName; 6] = [
    header::CONNECTION,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
];

/// A connection that asks for nothing this long is closed, as in Decky (aiohttp's keep-alive).
const IDLE: Duration = Duration::from_secs(75);

/// Serves connections from `listener` until the task is dropped.
pub async fn serve(listener: TcpListener, routes: routes::Routes) -> Infallible {
    let routes = Arc::new(routes);
    let port = listener.local_addr().map_or(0, |a| a.port());
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                // e.g. too many open files, when a program leaves its connections open: no reason to stop the plugins
                eprintln!("core: cannot accept a connection: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        // most messages are small, and without it one sent right after another waits for the receiver's delayed ACK
        // (about 40 ms)
        let _ = stream.set_nodelay(true);
        let routes = routes.clone();
        tokio::spawn(async move {
            let trusted = peer::may_have_token(peer, port);
            let service = service_fn(move |req| answer(routes.clone(), req, trusted, port));
            // a timeout: nothing was asked on the connection for a while
            if let Err(e) = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(IDLE)
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades()
                .await
                && !e.is_incomplete_message()
                && !e.is_timeout()
            {
                eprintln!("core: connection error: {e}");
            }
        });
    }
}

async fn answer(
    routes: Arc<routes::Routes>,
    req: Request<Incoming>,
    trusted: bool,
    port: u16,
) -> Result<Response<Body>, Infallible> {
    if !is_local(req.headers().get(header::HOST)) {
        return Ok(plain(StatusCode::FORBIDDEN, "Forbidden"));
    }
    if !trusted {
        // the plugins' files, as anyone may have them in Decky; nothing that takes or gives the token
        let files = files::answer(&routes, &req).await;
        return Ok(files.unwrap_or_else(|| plain(StatusCode::FORBIDDEN, "Forbidden")));
    }
    let path = req.uri().path();
    if path == "/rescue" || path.starts_with("/rescue/") {
        return Ok(rescue::answer(&routes, req, port).await);
    }
    if req.uri().path() == "/ws" && req.headers().contains_key(header::UPGRADE) {
        if !routes.may_connect(req.uri().query()) {
            return Ok(plain(StatusCode::FORBIDDEN, "Forbidden"));
        }
        let accepted = ws::accept(req, routes);
        return Ok(accepted.unwrap_or_else(|| plain(StatusCode::BAD_REQUEST, "Bad Request")));
    }
    if req.uri().path() == "/frontend/index.js" {
        routes.steam().script_fetched();
    }
    if let Some(resp) = files::answer(&routes, &req).await {
        return Ok(resp);
    }
    let (head, body) = req.into_parts();
    let utility = head.uri.path().strip_prefix("/methods/");
    let answered = match utility {
        Some(name) if head.method == Method::POST && routes.is_authorized(&head.headers) => {
            Some(legacy_method(&routes, name, &head.headers, body).await)
        }
        _ if head.uri.path() == "/fetch" => match routes.identity() {
            Some(identity) => requests::fetch(routes.client(), &identity, &head, body).await,
            None => None,
        },
        _ if head.method == Method::GET && head.uri == "/auth/token" => {
            auth_token(&routes, &head.headers)
        }
        _ => None,
    };
    Ok(answered.unwrap_or_else(|| refusals::http(&routes, &head)))
}

/// The token, which Steam's window, the installer and the updater take as the sign that the loader is ready: only once
/// all plugins are started.
fn auth_token(routes: &routes::Routes, headers: &HeaderMap) -> Option<Response<Body>> {
    let token = routes.token().filter(|_| routes.manager().ready())?;
    let mut resp = plain(StatusCode::OK, "");
    *resp.body_mut() = full(token.into());
    requests::allow_steam(resp.headers_mut(), headers.get(header::ORIGIN).cloned());
    Some(resp)
}

/// Whether the loader was asked for by an address or as `localhost`. Any other name may be a web page's own that its
/// DNS server points at this device (DNS rebinding): the browser would let that page read the token.
fn is_local(host: Option<&header::HeaderValue>) -> bool {
    let Some(host) = host else {
        return true; // not a browser
    };
    let Ok(host) = host.to_str() else {
        return false;
    };
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    let address = name.trim_start_matches('[').trim_end_matches(']');
    name.eq_ignore_ascii_case("localhost") || address.parse::<std::net::IpAddr>().is_ok()
}

async fn legacy_method(
    routes: &routes::Routes,
    name: &str,
    headers: &HeaderMap,
    body: Incoming,
) -> Response<Body> {
    let Ok(body) = body.collect().await else {
        return plain(StatusCode::BAD_REQUEST, "Bad Request");
    };
    let answer = match serde_json::from_slice(&body.to_bytes()) {
        Ok(serde_json::Value::Object(named)) => routes.legacy_method(name, &named).await,
        Ok(other) => legacy::failed(&legacy::not_named(name, &other)),
        Err(_) => routes.legacy_method(name, &Default::default()).await, // also without a body
    };
    let mut resp = Response::new(full(answer.to_string().into()));
    let json = header::HeaderValue::from_static("application/json; charset=utf-8");
    resp.headers_mut().insert(header::CONTENT_TYPE, json);
    requests::allow_steam(resp.headers_mut(), headers.get(header::ORIGIN).cloned());
    resp
}

fn full(body: Bytes) -> Body {
    Full::new(body).map_err(|e| match e {}).boxed()
}

fn strip_hop_by_hop(headers: &mut HeaderMap) {
    for name in &HOP_BY_HOP {
        headers.remove(name);
    }
}

fn plain(status: StatusCode, text: &'static str) -> Response<Body> {
    let mut resp = Response::new(full(Bytes::from_static(text.as_bytes())));
    *resp.status_mut() = status;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp
}
