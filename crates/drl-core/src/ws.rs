//! The frontend's WebSocket (`/ws`, docs/compat/CONTRACT.md §3.2) after the backend accepted the handshake: the core
//! reads every message, answers calls to its own routes and sends plugin calls to the plugins (`plugins.rs`);
//! everything else passes through unchanged.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::plugins::lock;
use crate::routes::{RouteError, Routes};

const CALL: i64 = 0;
const REPLY: i64 = 1;
const ERROR: i64 = -1;
const RECEIVED_RESPONSE: i64 = 3;
const FULL_SYNC: i64 = 4;

/// A message's fields, their values still the JSON text they came in.
pub(crate) type Fields<'a> = HashMap<&'a str, &'a RawValue>;

fn int(msg: &Fields, field: &str) -> Option<i64> {
    msg.get(field)?.get().parse().ok()
}

/// Calls the core answers, itself or through a plugin's process. Replies are kept until the frontend acknowledges
/// them, like the backend does: a frontend that reconnects sends its unresolved calls again (FULL_SYNC) and gets the
/// same replies.
#[derive(Default)]
pub struct LocalCalls {
    replies: HashMap<i64, Reply>,
    next_token: u64,
    /// To the newest frontend connection. No limit: plugin replies and events may not get lost or out of order.
    outbox: Option<mpsc::UnboundedSender<String>>,
    /// The frontend on `outbox` sent something. Its first message is the FULL_SYNC that drops an earlier page's
    /// calls; replies to those must not reach a new page, which counts its calls from 1 again.
    heard: bool,
}

struct Reply {
    token: u64,
    /// `None`: the plugin has not answered yet.
    text: Option<String>,
}

/// Where a message from the frontend goes.
#[derive(Debug, PartialEq)]
pub enum Out {
    Backend(String),
    Frontend(String),
}

enum Answer {
    Now(String),
    /// Sent through `finish`.
    Later,
    Backend,
}

impl LocalCalls {
    pub fn attach(&mut self, outbox: mpsc::UnboundedSender<String>) {
        self.outbox = Some(outbox);
        self.heard = false;
    }

    /// A plugin's answer to call `id`, unless the frontend gave the call up meanwhile.
    pub(crate) fn finish(&mut self, id: i64, token: u64, text: String) {
        match self.replies.get_mut(&id) {
            Some(reply) if reply.token == token => reply.text = Some(text.clone()),
            _ => return,
        }
        if self.heard {
            self.event(text);
        }
    }

    /// Dropped when no frontend is connected, as in Decky.
    pub(crate) fn event(&self, text: String) {
        if let Some(outbox) = &self.outbox {
            let _ = outbox.send(text);
        }
    }

    pub fn on_frontend(&mut self, routes: &Routes, text: &str) -> Vec<Out> {
        self.heard = true;
        let Ok(msg) = serde_json::from_str::<Fields>(text) else {
            return vec![Out::Backend(text.to_owned())]; // `close` and anything else the backend handles
        };
        match int(&msg, "type") {
            Some(CALL) => match self.call(routes, &msg) {
                Answer::Now(reply) => vec![Out::Frontend(reply)],
                Answer::Later => vec![],
                Answer::Backend => vec![Out::Backend(text.to_owned())],
            },
            Some(RECEIVED_RESPONSE) => match int(&msg, "id") {
                Some(id) if self.replies.remove(&id).is_some() => vec![],
                _ => vec![Out::Backend(text.to_owned())],
            },
            Some(FULL_SYNC) => {
                let messages = msg
                    .get("messages")
                    .and_then(|m| serde_json::from_str::<Vec<&RawValue>>(m.get()).ok());
                let Some(messages) = messages else {
                    return vec![Out::Backend(text.to_owned())];
                };
                let parsed: Vec<(&str, Fields)> = messages
                    .iter()
                    .map(|m| (m.get(), serde_json::from_str(m.get()).unwrap_or_default()))
                    .collect();
                let ids: HashSet<i64> = parsed.iter().filter_map(|(_, m)| int(m, "id")).collect();
                self.replies.retain(|id, _| ids.contains(id)); // the rest is resolved on the frontend
                let mut out = vec![];
                let mut backend = vec![];
                for (text, m) in &parsed {
                    match self.call(routes, m) {
                        Answer::Now(reply) => out.push(Out::Frontend(reply)),
                        Answer::Later => {}
                        Answer::Backend => backend.push(*text),
                    }
                }
                // always sent: the backend drops its own replies that are no longer waited for
                out.push(Out::Backend(format!(
                    r#"{{"type":{FULL_SYNC},"messages":[{}]}}"#,
                    backend.join(",")
                )));
                out
            }
            _ => vec![Out::Backend(text.to_owned())],
        }
    }

    fn call(&mut self, routes: &Routes, msg: &Fields) -> Answer {
        let Some(id) = int(msg, "id") else {
            return Answer::Backend;
        };
        if let Some(reply) = self.replies.get(&id) {
            return reply.text.clone().map_or(Answer::Later, Answer::Now);
        }
        self.next_token += 1;
        let token = self.next_token;
        match Self::start(routes, msg, id, token) {
            Some(text) => {
                let reply = Reply {
                    token,
                    text: text.clone(),
                };
                self.replies.insert(id, reply);
                text.map_or(Answer::Later, Answer::Now)
            }
            None => Answer::Backend,
        }
    }

    /// `None`: the backend's call. `Some(None)`: answered later, by a plugin or when one has started or stopped.
    fn start(routes: &Routes, msg: &Fields, id: i64, token: u64) -> Option<Option<String>> {
        let route: String = serde_json::from_str(msg.get("route")?.get()).ok()?;
        let args = msg.get("args")?.get();
        let raw: Vec<&RawValue> = serde_json::from_str(args).ok()?;
        if routes.processes().call(&route, &raw, id, token) {
            return Some(None);
        }
        let args: Vec<Value> = serde_json::from_str(args).ok()?;
        if routes.manager().start_call(&route, &args, id, token) {
            return Some(None);
        }
        Some(Some(reply(id, routes.call(&route, &args)?)))
    }
}

/// The answer to call `id`.
pub(crate) fn reply(id: i64, result: Result<Value, RouteError>) -> String {
    match result {
        Ok(result) => json!({"type": REPLY, "id": id, "result": result}),
        Err(e) => {
            json!({"type": ERROR, "id": id, "error": {"name": e.name, "message": e.message, "traceback": null}})
        }
    }
    .to_string()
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
    // Decky has no size limit towards the frontend; a reply over the default 16 MiB would end the connection.
    let no_limit = WebSocketConfig::default()
        .max_message_size(None)
        .max_frame_size(None);
    let front = WebSocketStream::from_raw_socket(frontend, Role::Server, Some(no_limit)).await;
    let back = WebSocketStream::from_raw_socket(backend, Role::Client, Some(no_limit)).await;
    let (outbox, mut from_plugins) = mpsc::unbounded_channel();
    lock(&calls).attach(outbox);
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
            // a newer connection took the outbox over: None, and this branch stays off
            Some(text) = from_plugins.recv() => {
                if front_tx.send(Message::text(text)).await.is_err() { break }
            }
            msg = front_rx.next() => {
                let Some(Ok(msg)) = msg else { break };
                let outs = match &msg {
                    Message::Text(text) => lock(&calls).on_frontend(&routes, text),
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
