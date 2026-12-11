//! The core's HTTP and WebSocket server, without plugins.

use std::net::SocketAddr;

use drl_core::manager::Host;
use drl_core::routes::Routes;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

/// Starts the core; its token is `good`.
async fn start(test: &str) -> (SocketAddr, drl_core::supervisor::PluginStates) {
    let root = std::env::temp_dir().join(format!("drl-server-{test}-{}", std::process::id()));
    let routes = Routes::new(root);
    let hello = json!({"type": "hello", "protocol": 4, "token": "good", "user_agent": "x"});
    routes.manager().on_message(&Host::new().0, &hello);
    let plugins = routes.plugins();
    let core = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = core.local_addr().unwrap();
    tokio::spawn(drl_core::serve(core, routes));
    (addr, plugins)
}

/// Asks for the panel's WebSocket and reads the response head.
async fn upgrade(core: SocketAddr, token: &str) -> (TcpStream, String) {
    let mut s = TcpStream::connect(core).await.unwrap();
    s.set_nodelay(true).unwrap();
    let request = format!(
        "GET /ws?auth={token} HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n"
    );
    s.write_all(request.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(s.read_u8().await.unwrap());
    }
    (s, String::from_utf8(head).unwrap())
}

async fn panel(core: SocketAddr) -> WebSocketStream<TcpStream> {
    let (s, head) = upgrade(core, "good").await;
    assert!(head.starts_with("HTTP/1.1 101 "), "{head}");
    // the answer to the key of RFC 6455 §1.3
    assert!(
        head.contains("sec-websocket-accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
        "{head}"
    );
    assert!(!head.contains("extensions"), "{head}");
    WebSocketStream::from_raw_socket(s, Role::Client, None).await
}

async fn message(ws: &mut WebSocketStream<TcpStream>) -> Value {
    match ws.next().await {
        Some(Ok(Message::Text(text))) => serde_json::from_str(&text).unwrap(),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_wrong_token_is_refused() {
    let (core, _) = start("token").await;
    let (_, head) = upgrade(core, "wrong").await;
    assert!(head.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{head}");
}

/// The frontend acknowledges a reply and calls again at once. Without TCP_NODELAY the call waits about 40 ms for the
/// acknowledgement's delayed ACK.
#[tokio::test]
async fn small_messages_are_sent_at_once() {
    let (core, _) = start("small").await;
    let mut ws = panel(core).await;
    let start = std::time::Instant::now();
    for id in 0..50 {
        for message in [
            json!({"type": 3, "id": id}),
            json!({"type": 0, "id": id, "route": "utilities/ping", "args": []}),
        ] {
            ws.send(Message::text(message.to_string())).await.unwrap();
        }
        let pong = json!({"type": 1, "id": id, "result": "pong"});
        assert_eq!(message(&mut ws).await, pong);
    }
    let took = start.elapsed();
    assert!(took.as_millis() < 1000, "50 calls took {took:?}");
}

#[tokio::test]
async fn plugin_state_changes_reach_the_frontend_as_events() {
    let (core, plugins) = start("states").await;
    let mut ws = panel(core).await;
    // the connection subscribes when it starts: make sure it runs before the change
    let call = r#"{"type":0,"id":1,"route":"drl/plugin_states","args":[]}"#;
    ws.send(Message::text(call)).await.unwrap();
    let none = json!({"type": 1, "id": 1, "result": {}});
    assert_eq!(message(&mut ws).await, none);
    plugins.stopped("A", 4);
    assert_eq!(
        message(&mut ws).await,
        json!({"type": 5, "event": "drl/plugin_state", "args": ["A", {"state": "stopped", "crashes": 4}]})
    );
}

/// A web page whose name its DNS server points at this device asks with that name.
#[tokio::test]
async fn only_this_device_gets_the_token() {
    let (core, _) = start("host").await;
    for (host, local) in [
        ("127.0.0.1:1337", true),
        ("localhost:1337", true),
        ("LOCALHOST", true),
        ("[::1]:1337", true),
        ("192.168.0.7:1337", true),
        ("evil.example:1337", false),
        ("localhost.evil.example", false),
        ("127.0.0.1.evil.example:1337", false),
    ] {
        for path in ["/auth/token", "/ws?auth=good", "/plugins/A/data/x"] {
            let mut s = TcpStream::connect(core).await.unwrap();
            let request =
                format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
            s.write_all(request.as_bytes()).await.unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).await.unwrap();
            let refused = answer.ends_with("\r\n\r\nForbidden");
            assert!(local || refused, "{host} {path}: {answer}");
            if path == "/plugins/A/data/x" {
                assert_ne!(refused, local, "{host}: {answer}");
            }
        }
    }
}
