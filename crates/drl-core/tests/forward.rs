//! The core in front of a fake backend: requests and upgrades must arrive unchanged, except calls to the core's own
//! WebSocket routes.

use std::convert::Infallible;
use std::net::SocketAddr;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

async fn fake_backend(mut req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let auth = req
        .headers()
        .get("x-decky-auth")
        .map(|v| v.to_str().unwrap().to_owned());
    let target = req.uri().path_and_query().unwrap().to_string();
    if matches!(req.uri().path(), "/ws" | "/tunnel") {
        if req.uri().query() != Some("auth=good") {
            let mut resp = Response::new(Full::from("Forbidden"));
            *resp.status_mut() = StatusCode::FORBIDDEN;
            return Ok(resp);
        }
        let extensions = req.headers().contains_key("sec-websocket-extensions");
        let ws = req.uri().path() == "/ws";
        let on_upgrade = hyper::upgrade::on(&mut req);
        tokio::spawn(async move {
            let io = TokioIo::new(on_upgrade.await.unwrap());
            if ws {
                // echoes text messages but acknowledgements, and says whether compression was offered to it
                let mut sock = WebSocketStream::from_raw_socket(io, Role::Server, None).await;
                while let Some(Ok(Message::Text(t))) = sock.next().await {
                    if t.contains("\"type\":3") {
                        continue;
                    }
                    let reply = format!("backend:{t} ext={extensions}");
                    sock.send(Message::text(reply)).await.unwrap();
                }
                return;
            }
            let mut io = io;
            let mut buf = [0u8; 64];
            loop {
                let n = io.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                io.write_all(&buf[..n]).await.unwrap(); // echo
            }
        });
        let mut resp = Response::new(Full::default());
        *resp.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
        resp.headers_mut()
            .insert("upgrade", "websocket".parse().unwrap());
        resp.headers_mut()
            .insert("connection", "Upgrade".parse().unwrap());
        return Ok(resp);
    }
    let method = req.method().to_string();
    let body = req.into_body().collect().await.unwrap().to_bytes();
    let text = format!(
        "{method} {target} auth={auth:?} body={}",
        String::from_utf8_lossy(&body)
    );
    let mut resp = Response::new(Full::from(text));
    resp.headers_mut()
        .insert("content-type", "text/x-test".parse().unwrap());
    resp.headers_mut().insert(
        "access-control-allow-origin",
        "https://steamloopback.host".parse().unwrap(),
    );
    Ok(resp)
}

/// Starts the fake backend and the core; returns the core's address.
async fn start() -> SocketAddr {
    start_with(drl_core::routes::Routes::new(None)).await
}

async fn start_with(routes: drl_core::routes::Routes) -> SocketAddr {
    let manager = routes.manager();
    let hello =
        serde_json::json!({"type": "hello", "protocol": 2, "token": "good", "user_agent": "x"});
    manager.on_message(&drl_core::manager::Backend::new().0, &hello);
    let backend = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = backend.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (s, _) = backend.accept().await.unwrap();
            tokio::spawn(
                http1::Builder::new()
                    .serve_connection(TokioIo::new(s), service_fn(fake_backend))
                    .with_upgrades(),
            );
        }
    });
    let core = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core_addr = core.local_addr().unwrap();
    tokio::spawn(drl_core::serve_with(core, backend_addr, routes));
    core_addr
}

/// Sends a raw HTTP/1.1 request; returns the response text when the server closes or it ends with `until`.
async fn raw_until(addr: SocketAddr, request: &str, until: Option<&str>) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let read = async {
        let mut buf = [0u8; 4096];
        loop {
            let n = s.read(&mut buf).await.unwrap();
            out.extend_from_slice(&buf[..n]);
            if n == 0 || until.is_some_and(|u| out.ends_with(u.as_bytes())) {
                break;
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), read)
        .await
        .expect("no complete response within 10 s");
    String::from_utf8(out).unwrap()
}

async fn raw(addr: SocketAddr, request: &str) -> String {
    raw_until(addr, request, None).await
}

#[tokio::test]
async fn forwards_path_query_headers_and_status() {
    let core = start().await;
    let resp = raw(
        core,
        "GET /plugins/A%20B/dist/index.js?t=1&x=%2F HTTP/1.1\r\nHost: 127.0.0.1:1337\r\nX-Decky-Auth: tok\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"), "{resp}");
    assert!(resp.contains("content-type: text/x-test\r\n"), "{resp}");
    assert!(
        resp.contains("access-control-allow-origin: https://steamloopback.host\r\n"),
        "{resp}"
    );
    assert!(
        resp.ends_with("GET /plugins/A%20B/dist/index.js?t=1&x=%2F auth=Some(\"tok\") body="),
        "{resp}"
    );
}

#[tokio::test]
async fn forwards_request_bodies() {
    let core = start().await;
    let resp = raw(
        core,
        "POST /fetch HTTP/1.1\r\nHost: x\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"a\": \"ą\"}",
    )
    .await;
    assert!(
        resp.ends_with("POST /fetch auth=None body={\"a\": \"ą\"}"),
        "{resp}"
    );
}

#[tokio::test]
async fn a_wrong_token_is_refused() {
    let core = start().await;
    // A refused upgrade keeps the connection open, so read until the body.
    let resp = raw_until(
        core,
        "GET /ws?auth=wrong HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
        Some("Forbidden"),
    )
    .await;
    assert!(resp.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{resp}");
    assert!(resp.ends_with("Forbidden"), "{resp}");
}

/// Sends an upgrade request and reads the response head.
async fn upgrade(core: SocketAddr, request: &[u8]) -> TcpStream {
    let mut s = TcpStream::connect(core).await.unwrap();
    s.write_all(request).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(s.read_u8().await.unwrap());
    }
    let head = String::from_utf8(head).unwrap();
    assert!(
        head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
        "{head}"
    );
    if head.contains("sec-websocket-accept") {
        // the answer to the key of RFC 6455 §1.3
        assert!(
            head.contains(": s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
            "{head}"
        );
        assert!(!head.contains("extensions"), "{head}");
    }
    s
}

#[tokio::test]
async fn frontend_websocket_core_answers_its_routes_and_passes_the_rest() {
    let core = start().await;
    let s = upgrade(
        core,
        b"GET /ws?auth=good HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n",
    )
    .await;
    let mut ws = WebSocketStream::from_raw_socket(s, Role::Client, None).await;
    let mut ask = async |text: &str| {
        ws.send(Message::text(text)).await.unwrap();
        match ws.next().await {
            Some(Ok(Message::Text(t))) => t.to_string(),
            other => panic!("{other:?}"),
        }
    };
    let pong = ask(r#"{"type":0,"id":1,"route":"utilities/ping","args":[]}"#).await;
    let pong: serde_json::Value = serde_json::from_str(&pong).unwrap();
    assert_eq!(
        pong,
        serde_json::json!({"type": 1, "id": 1, "result": "pong"})
    );
    let other = r#"{"type":0,"id":2,"route":"loader/get_plugins","args":[]}"#;
    assert_eq!(ask(other).await, format!("backend:{other} ext=false"));
}

/// The frontend acknowledges a reply and calls again at once. Without TCP_NODELAY the call waits about 40 ms for the
/// acknowledgement's delayed ACK.
#[tokio::test]
async fn small_messages_are_sent_at_once() {
    let core = start().await;
    let s = upgrade(
        core,
        b"GET /ws?auth=good HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
    )
    .await;
    s.set_nodelay(true).unwrap();
    let mut ws = WebSocketStream::from_raw_socket(s, Role::Client, None).await;
    let start = std::time::Instant::now();
    for id in 0..50 {
        ws.send(Message::text(format!(r#"{{"type":3,"id":{id}}}"#)))
            .await
            .unwrap();
        ws.send(Message::text(format!(
            r#"{{"type":0,"id":{id},"route":"x","args":[]}}"#
        )))
        .await
        .unwrap();
        ws.next().await.unwrap().unwrap();
    }
    let took = start.elapsed();
    assert!(took.as_millis() < 1000, "50 calls took {took:?}");
}

#[tokio::test]
async fn plugin_state_changes_reach_the_frontend_as_events() {
    let routes = drl_core::routes::Routes::new(None);
    let plugins = routes.plugins();
    let core = start_with(routes).await;
    let s = upgrade(
        core,
        b"GET /ws?auth=good HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
    )
    .await;
    let mut ws = WebSocketStream::from_raw_socket(s, Role::Client, None).await;
    // the bridge subscribes when it starts: make sure it runs before the change
    ws.send(Message::text(
        r#"{"type":0,"id":1,"route":"drl/plugin_states","args":[]}"#,
    ))
    .await
    .unwrap();
    let Some(Ok(Message::Text(t))) = ws.next().await else {
        panic!()
    };
    let reply: serde_json::Value = serde_json::from_str(&t).unwrap();
    assert_eq!(reply, serde_json::json!({"type": 1, "id": 1, "result": {}}));
    plugins.stopped("A", 4);
    let Some(Ok(Message::Text(t))) = ws.next().await else {
        panic!()
    };
    let event: serde_json::Value = serde_json::from_str(&t).unwrap();
    assert_eq!(
        event,
        serde_json::json!({"type": 5, "event": "drl/plugin_state", "args": ["A", {"state": "stopped", "crashes": 4}]})
    );
}

#[tokio::test]
async fn other_upgrades_become_a_byte_tunnel() {
    let core = start().await;
    let mut s = upgrade(
        core,
        b"GET /tunnel?auth=good HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
    )
    .await;
    for msg in [&b"\x81\x05hello"[..], &[0u8, 255, 10, 13][..]] {
        s.write_all(msg).await.unwrap();
        let mut back = vec![0u8; msg.len()];
        s.read_exact(&mut back).await.unwrap();
        assert_eq!(back, msg);
    }
}

#[tokio::test]
async fn unreachable_backend_gives_502() {
    let core = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = core.local_addr().unwrap();
    let dead = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap(); // closed right away
    tokio::spawn(drl_core::serve(core, dead));
    let resp = raw(
        addr,
        "GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(resp.starts_with("HTTP/1.1 502 Bad Gateway\r\n"), "{resp}");
}
