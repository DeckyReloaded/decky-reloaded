//! The frontend's WebSocket (`/ws`, docs/compat/CONTRACT.md §3.2) after the backend accepted the handshake: the core
//! reads every message and answers calls to its own routes; everything else passes through unchanged.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

use crate::routes::Routes;

const CALL: i64 = 0;
const REPLY: i64 = 1;
const ERROR: i64 = -1;
const RECEIVED_RESPONSE: i64 = 3;
const FULL_SYNC: i64 = 4;

/// Replies to calls answered by the core, kept until the frontend acknowledges them, like the backend does: a
/// frontend that reconnects sends its unresolved calls again (FULL_SYNC) and gets the same replies.
#[derive(Default)]
pub struct LocalCalls {
    replies: HashMap<i64, String>,
}

/// Where a message from the frontend goes.
#[derive(Debug, PartialEq)]
pub enum Out {
    Backend(String),
    Frontend(String),
}

impl LocalCalls {
    pub fn on_frontend(&mut self, routes: &Routes, text: &str) -> Vec<Out> {
        let Ok(msg) = serde_json::from_str::<Value>(text) else {
            return vec![Out::Backend(text.to_owned())]; // `close` and anything else the backend handles
        };
        match msg["type"].as_i64() {
            Some(CALL) => match self.call(routes, &msg) {
                Some(reply) => vec![Out::Frontend(reply)],
                None => vec![Out::Backend(text.to_owned())],
            },
            Some(RECEIVED_RESPONSE) => match msg["id"].as_i64() {
                Some(id) if self.replies.remove(&id).is_some() => vec![],
                _ => vec![Out::Backend(text.to_owned())],
            },
            Some(FULL_SYNC) => {
                let Some(messages) = msg["messages"].as_array() else {
                    return vec![Out::Backend(text.to_owned())];
                };
                let ids: Vec<i64> = messages.iter().filter_map(|m| m["id"].as_i64()).collect();
                self.replies.retain(|id, _| ids.contains(id)); // the rest is resolved on the frontend
                let mut out = vec![];
                let mut backend = vec![];
                for m in messages {
                    match self.call(routes, m) {
                        Some(reply) => out.push(Out::Frontend(reply)),
                        None => backend.push(m.clone()),
                    }
                }
                // always sent: the backend drops its own replies that are no longer waited for
                out.push(Out::Backend(
                    json!({"type": FULL_SYNC, "messages": backend}).to_string(),
                ));
                out
            }
            _ => vec![Out::Backend(text.to_owned())],
        }
    }

    fn call(&mut self, routes: &Routes, msg: &Value) -> Option<String> {
        let id = msg["id"].as_i64()?;
        if let Some(reply) = self.replies.get(&id) {
            return Some(reply.clone());
        }
        let route = msg["route"].as_str()?;
        let args = msg["args"].as_array()?;
        let reply = match routes.call(route, args)? {
            Ok(result) => json!({"type": REPLY, "id": id, "result": result}),
            Err(e) => json!({"type": ERROR, "id": id, "error": {"name": e.name, "message": e.message, "traceback": null}}),
        }
        .to_string();
        self.replies.insert(id, reply.clone());
        Some(reply)
    }
}

/// Runs one frontend connection until either side closes.
pub async fn bridge<F, B>(
    frontend: F,
    backend: B,
    routes: Arc<Routes>,
    calls: Arc<Mutex<LocalCalls>>,
) where
    F: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    let front = WebSocketStream::from_raw_socket(frontend, Role::Server, None).await;
    let back = WebSocketStream::from_raw_socket(backend, Role::Client, None).await;
    let (mut front_tx, mut front_rx) = front.split();
    let (mut back_tx, mut back_rx) = back.split();
    let mut events = routes.plugins().subscribe();
    loop {
        tokio::select! {
            event = events.recv() => {
                match event {
                    Ok(e) => if front_tx.send(Message::text(e)).await.is_err() { break },
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => {} // closed: cannot happen while `routes` holds the sender
                }
            }
            msg = front_rx.next() => {
                let Some(Ok(msg)) = msg else { break };
                let outs = match &msg {
                    Message::Text(text) => calls.lock().map(|mut c| c.on_frontend(&routes, text)).unwrap_or_default(),
                    Message::Binary(_) => { if back_tx.send(msg).await.is_err() { break } continue }
                    Message::Close(_) => { let _ = back_tx.send(msg).await; break }
                    _ => continue, // pings are answered by each side's own socket
                };
                for out in outs {
                    let sent = match out {
                        Out::Backend(t) => back_tx.send(Message::text(t)).await,
                        Out::Frontend(t) => front_tx.send(Message::text(t)).await,
                    };
                    if sent.is_err() { return }
                }
            }
            msg = back_rx.next() => {
                let Some(Ok(msg)) = msg else { break };
                match msg {
                    Message::Text(_) | Message::Binary(_) => if front_tx.send(msg).await.is_err() { break },
                    Message::Close(_) => { let _ = front_tx.send(msg).await; break }
                    _ => {}
                }
            }
        }
    }
    let _ = front_tx.close().await;
    let _ = back_tx.close().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend(out: &Out) -> Value {
        match out {
            Out::Backend(t) => serde_json::from_str(t).unwrap_or(Value::Null),
            Out::Frontend(t) => panic!("to the frontend: {t}"),
        }
    }

    fn frontend(out: &Out) -> Value {
        match out {
            Out::Frontend(t) => serde_json::from_str(t).unwrap(),
            Out::Backend(t) => panic!("to the backend: {t}"),
        }
    }

    #[test]
    fn local_call_is_answered_and_kept_until_acknowledged() {
        let routes = Routes::new(None);
        let mut calls = LocalCalls::default();
        let ping = r#"{"type":0,"id":7,"route":"utilities/ping","args":[]}"#;
        let out = calls.on_frontend(&routes, ping);
        assert_eq!(
            frontend(&out[0]),
            json!({"type": 1, "id": 7, "result": "pong"})
        );
        // repeated after a reconnect: same reply
        assert_eq!(calls.on_frontend(&routes, ping), out);
        assert!(
            calls
                .on_frontend(&routes, r#"{"type":3,"id":7}"#)
                .is_empty()
        );
        // acknowledged ids of other calls belong to the backend
        assert_eq!(
            backend(&calls.on_frontend(&routes, r#"{"type":3,"id":8}"#)[0])["id"],
            8
        );
    }

    #[test]
    fn other_messages_pass_through_unchanged() {
        let routes = Routes::new(None);
        let mut calls = LocalCalls::default();
        for text in [
            r#"{"type":0,"id":1,"route":"loader/get_plugins","args":[]}"#,
            r#"{"type":0,"id":2,"route":"utilities/ping","args":[1]}"#,
            "close",
        ] {
            assert_eq!(
                calls.on_frontend(&routes, text),
                vec![Out::Backend(text.into())]
            );
        }
    }

    #[test]
    fn full_sync_is_split_between_core_and_backend() {
        let routes = Routes::new(None);
        let mut calls = LocalCalls::default();
        calls.on_frontend(
            &routes,
            r#"{"type":0,"id":1,"route":"utilities/ping","args":[]}"#,
        );
        calls.on_frontend(
            &routes,
            r#"{"type":0,"id":2,"route":"utilities/ping","args":[]}"#,
        );
        let sync = r#"{"type":4,"messages":[
            {"type":0,"id":2,"route":"utilities/ping","args":[]},
            {"type":0,"id":3,"route":"loader/get_plugins","args":[]}]}"#;
        let out = calls.on_frontend(&routes, sync);
        assert_eq!(out.len(), 2);
        assert_eq!(frontend(&out[0])["id"], 2);
        assert_eq!(
            backend(&out[1]),
            json!({"type": 4, "messages": [{"type": 0, "id": 3, "route": "loader/get_plugins", "args": []}]})
        );
        // id 1 was not in the sync: resolved on the frontend, forgotten here
        assert!(!calls.replies.contains_key(&1));
    }
}
