//! The DeckyReloaded core owns the loader's public port (1337) and sits in front of the Python backend.
//!
//! Routes are moved from Python to Rust piece by piece. Until a route has a Rust handler, the request goes to the
//! backend unchanged: same method, path, headers and body. The panel's WebSocket `/ws` ends here (`ws.rs`). Other
//! upgrades become a byte-for-byte tunnel.

mod filepicker;
mod files;
#[cfg(unix)]
pub mod host;
mod host_user;
pub mod installed;
pub mod installer;
mod legacy;
pub mod manager;
pub mod net;
mod owners;
pub mod plugins;
mod refusals;
pub mod requests;
pub mod routes;
pub mod steam;
pub mod supervisor;
mod system;
pub mod updater;
#[cfg(target_os = "linux")]
mod watcher;
pub mod ws;

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, Uri};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioIo};
use tokio::net::TcpListener;

pub(crate) type Body = BoxBody<Bytes, hyper::Error>;
type Backend = Client<HttpConnector, Body>;

/// Hop-by-hop headers belong to one connection and are not forwarded (RFC 9110 §7.6.1), except on upgrades.
const HOP_BY_HOP: [HeaderName; 6] = [
    header::CONNECTION,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
];

/// Serves connections from `listener` until the task is dropped, forwarding them to `backend`.
pub async fn serve(listener: TcpListener, backend: SocketAddr) -> std::io::Result<()> {
    serve_with(listener, backend, routes::Routes::from_env()).await
}

/// `serve` with the core's own routes given (tests).
pub async fn serve_with(
    listener: TcpListener,
    backend: SocketAddr,
    routes: routes::Routes,
) -> std::io::Result<()> {
    // TCP_NODELAY on both sides: most messages are small, and without it one sent right after another waits for the
    // receiver's delayed ACK (about 40 ms).
    let mut connector = HttpConnector::new();
    connector.set_nodelay(true);
    let client: Backend = Client::builder(TokioExecutor::new()).build(connector);
    let local = Local {
        calls: routes.processes().frontend,
        routes: Arc::new(routes),
    };
    loop {
        let (stream, _) = listener.accept().await?;
        let _ = stream.set_nodelay(true);
        let client = client.clone();
        let local = local.clone();
        tokio::spawn(async move {
            let service =
                service_fn(move |req| forward(client.clone(), backend, local.clone(), req));
            if let Err(e) = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades()
                .await
                && !e.is_incomplete_message()
            {
                eprintln!("core: connection error: {e}");
            }
        });
    }
}

#[derive(Clone)]
struct Local {
    routes: Arc<routes::Routes>,
    /// Shared by all connections: the frontend reconnects and asks again (FULL_SYNC).
    calls: Arc<Mutex<ws::LocalCalls>>,
}

async fn forward(
    client: Backend,
    backend: SocketAddr,
    local: Local,
    mut req: Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    let upgrade = req.headers().contains_key(header::UPGRADE);
    if !upgrade
        && req.uri().path() == "/fetch"
        && let Some((client, identity)) = local.routes.network()
    {
        req = match requests::fetch(&client, &identity, req).await {
            Ok(resp) => return Ok(resp),
            Err(req) => req,
        };
    }
    if !upgrade && let Some(resp) = files::answer(&local.routes, &req).await {
        return Ok(resp);
    }
    if upgrade && req.uri().path() == "/ws" {
        if !local.routes.may_connect(req.uri().query()) {
            return Ok(plain(StatusCode::FORBIDDEN, "Forbidden"));
        }
        let accepted = ws::accept(req, backend, local.routes, local.calls);
        return Ok(accepted.unwrap_or_else(|| plain(StatusCode::BAD_REQUEST, "Bad Request")));
    }
    if req.method() == Method::GET
        && req.uri() == "/auth/token"
        && let Some(resp) = auth_token(&local.routes, backend, req.headers()).await
    {
        return Ok(resp);
    }
    let method = (req.method() == Method::POST).then(|| req.uri().path());
    let mut req = match method.and_then(|path| path.strip_prefix("/methods/")) {
        Some(name) if local.routes.is_authorized(req.headers()) => {
            let name = name.to_owned();
            match legacy_method(&local.routes, &name, req).await {
                Ok(resp) => return Ok(resp),
                Err(req) => req,
            }
        }
        _ => req.map(BodyExt::boxed),
    };
    if local.routes.manager().hosted() {
        let refused = refusals::http(&local.routes, req.method(), req.uri(), req.headers());
        return Ok(refused);
    }
    let downstream = upgrade.then(|| hyper::upgrade::on(&mut req));
    let path = req.uri().path_and_query().map_or("/", |p| p.as_str());
    *req.uri_mut() = match format!("http://{backend}{path}").parse::<Uri>() {
        Ok(uri) => uri,
        Err(_) => return Ok(plain(StatusCode::BAD_REQUEST, "Bad Request")),
    };
    if !upgrade {
        strip_hop_by_hop(req.headers_mut());
    }

    let mut resp = match client.request(req).await {
        Ok(resp) => resp,
        Err(e) => {
            eprintln!("core: backend unreachable: {e}");
            return Ok(plain(StatusCode::BAD_GATEWAY, "Bad Gateway"));
        }
    };

    if resp.status() == StatusCode::SWITCHING_PROTOCOLS {
        if let Some(downstream) = downstream {
            let upstream = hyper::upgrade::on(&mut resp);
            tokio::spawn(async move {
                if let (Ok(down), Ok(up)) = (downstream.await, upstream.await) {
                    let (mut down, mut up) = (TokioIo::new(down), TokioIo::new(up));
                    let _ = tokio::io::copy_bidirectional(&mut down, &mut up).await;
                }
            });
        }
    } else {
        strip_hop_by_hop(resp.headers_mut());
    }
    Ok(resp.map(BodyExt::boxed))
}

/// The token, which Steam's window, the installer and the updater take as the sign that the loader is ready: only once
/// all plugins are started and the backend listens. `None`: not yet, or the backend keeps the plugins; it answers.
async fn auth_token(
    routes: &routes::Routes,
    backend: SocketAddr,
    headers: &HeaderMap,
) -> Option<Response<Body>> {
    let token = routes.token().filter(|_| routes.manager().ready())?;
    if !routes.manager().answers(backend).await {
        return None;
    }
    let mut resp = plain(StatusCode::OK, "");
    *resp.body_mut() = full(token.into());
    requests::allow_steam(resp.headers_mut(), headers.get(header::ORIGIN).cloned());
    Some(resp)
}

/// `Err`: the backend answers.
#[allow(clippy::result_large_err)] // moved straight on to the backend
async fn legacy_method(
    routes: &routes::Routes,
    name: &str,
    req: Request<Incoming>,
) -> Result<Response<Body>, Request<Body>> {
    let origin = req.headers().get(header::ORIGIN).cloned();
    let (head, body) = req.into_parts();
    let Ok(body) = body.collect().await else {
        return Ok(plain(StatusCode::BAD_REQUEST, "Bad Request"));
    };
    let body = body.to_bytes();
    let answer = match serde_json::from_slice(&body) {
        Ok(serde_json::Value::Object(named)) => routes.legacy_method(name, &named).await,
        Ok(other) => Some(legacy::failed(&legacy::not_named(name, &other))),
        Err(_) => routes.legacy_method(name, &Default::default()).await, // also without a body
    };
    if let Some(answer) = answer {
        let mut resp = Response::new(full(answer.to_string().into()));
        let json = header::HeaderValue::from_static("application/json; charset=utf-8");
        resp.headers_mut().insert(header::CONTENT_TYPE, json);
        requests::allow_steam(resp.headers_mut(), origin);
        return Ok(resp);
    }
    Err(Request::from_parts(head, full(body)))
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
