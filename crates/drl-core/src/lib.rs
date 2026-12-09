//! The DeckyReloaded core owns the loader's public port (1337) and sits in front of the Python backend.
//!
//! Routes are moved from Python to Rust piece by piece. Until a route has a Rust handler, the request goes to the
//! backend unchanged: same method, path, headers and body, and upgrades (the `/ws` WebSocket) become a byte-for-byte
//! tunnel. Auth (`X-Decky-Auth`, `/ws?auth=`) is still checked by the backend.

use std::convert::Infallible;
use std::net::SocketAddr;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode, Uri};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioIo};
use tokio::net::TcpListener;

type Body = BoxBody<Bytes, hyper::Error>;
type Backend = Client<HttpConnector, Incoming>;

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
    let client: Backend = Client::builder(TokioExecutor::new()).build_http();
    loop {
        let (stream, _) = listener.accept().await?;
        let client = client.clone();
        tokio::spawn(async move {
            let service = service_fn(move |req| forward(client.clone(), backend, req));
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

async fn forward(
    client: Backend,
    backend: SocketAddr,
    mut req: Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    let upgrade = req.headers().contains_key(header::UPGRADE);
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
                    let _ = tokio::io::copy_bidirectional(
                        &mut TokioIo::new(down),
                        &mut TokioIo::new(up),
                    )
                    .await;
                }
            });
        }
    } else {
        strip_hop_by_hop(resp.headers_mut());
    }
    Ok(resp.map(BodyExt::boxed))
}

fn strip_hop_by_hop(headers: &mut HeaderMap) {
    for name in &HOP_BY_HOP {
        headers.remove(name);
    }
}

fn plain(status: StatusCode, text: &'static str) -> Response<Body> {
    let mut resp = Response::new(
        Full::new(Bytes::from_static(text.as_bytes()))
            .map_err(|e| match e {})
            .boxed(),
    );
    *resp.status_mut() = status;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp
}
