//! The frontend's WebSocket (`/ws`, docs/compat/CONTRACT.md §3.2): the core answers calls to its own routes and sends
//! plugin calls to the plugins (`plugins.rs`). What is left goes to the backend over a connection of the core's own.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use hyper::header::{self, HeaderValue};
use hyper::upgrade::Upgraded;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::net;
use crate::plugins::lock;
use crate::refusals;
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
        let mut out = self.sort(routes, text);
        if routes.manager().hosted() {
            out.retain(|out| matches!(out, Out::Frontend(_))); // what is left only concerns a backend's own calls
        }
        out
    }

    fn sort(&mut self, routes: &Routes, text: &str) -> Vec<Out> {
        self.heard = true;
        let Ok(msg) = serde_json::from_str::<Fields>(text) else {
            return vec![Out::Backend(text.to_owned())]; // `close` and anything else the backend handles
        };
        match int(&msg, "type") {
            Some(CALL) => match self.call(routes, &msg) {
                Answer::Now(reply) => vec![Out::Frontend(reply)],
                Answer::Later => vec![],
                Answer::Backend => {
                    let route = msg.get("route").map_or("", |r| r.get());
                    eprintln!("core: call left to the backend: {route}");
                    vec![Out::Backend(text.to_owned())]
                }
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
            None if routes.manager().hosted() => {
                let text = Self::refused(routes, msg, id);
                let reply = Reply {
                    token,
                    text: Some(text.clone()),
                };
                self.replies.insert(id, reply);
                Answer::Now(text)
            }
            None => Answer::Backend,
        }
    }

    fn refused(routes: &Routes, msg: &Fields, id: i64) -> String {
        let field = |key: &str| msg.get(key).map_or("null", |v| v.get());
        let route: String = serde_json::from_str(field("route")).unwrap_or_default();
        let args: Vec<Value> = serde_json::from_str(field("args")).unwrap_or_default();
        refusals::call(routes, &route, &args, id)
    }

    /// `None`: the backend's call. `Some(None)`: answered later.
    fn start(routes: &Routes, msg: &Fields, id: i64, token: u64) -> Option<Option<String>> {
        let route: String = serde_json::from_str(msg.get("route")?.get()).ok()?;
        let args = msg.get("args")?.get();
        let raw: Vec<&RawValue> = serde_json::from_str(args).ok()?;
        if routes.processes().call(&route, &raw, id, token) {
            return Some(None);
        }
        let args: Vec<Value> = serde_json::from_str(args).ok()?;
        if routes.start_call(&route, &args, id, token) {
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

/// Accepts the frontend's connection; the token was checked.
pub(crate) fn accept<B>(
    mut req: Request<B>,
    backend: SocketAddr,
    routes: Arc<Routes>,
    calls: Arc<Mutex<LocalCalls>>,
) -> Option<Response<crate::Body>> {
    let key = derive_accept_key(req.headers().get(header::SEC_WEBSOCKET_KEY)?.as_bytes());
    let upgraded = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        if let Ok(upgraded) = upgraded.await {
            serve(upgraded, backend, routes, calls).await;
        }
    });
    // compression is not offered: on loopback it gains nothing
    let mut resp = Response::new(crate::full(Default::default()));
    *resp.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    for (name, value) in [
        (header::CONNECTION, "upgrade"),
        (header::UPGRADE, "websocket"),
        (header::SEC_WEBSOCKET_ACCEPT, key.as_str()),
    ] {
        resp.headers_mut()
            .insert(name, HeaderValue::from_str(value).ok()?);
    }
    Some(resp)
}

type Socket = WebSocketStream<TokioIo<Upgraded>>;

/// Decky has no size limit towards the frontend; a message over the default 16 MiB would end the connection.
fn no_limit() -> Option<WebSocketConfig> {
    let config = WebSocketConfig::default();
    Some(config.max_message_size(None).max_frame_size(None))
}

/// Connects to a WebSocket on this device.
pub(crate) async fn connect(address: &str, path: &str) -> Result<Socket, String> {
    let response = net::get_local(address, path, true).await?;
    if response.status() != StatusCode::SWITCHING_PROTOCOLS {
        return Err(format!("{address} refused: {}", response.status()));
    }
    let upgraded = hyper::upgrade::on(response).await;
    let upgraded = TokioIo::new(upgraded.map_err(|e| e.to_string())?);
    Ok(WebSocketStream::from_raw_socket(upgraded, Role::Client, no_limit()).await)
}

/// The connection to the backend, made when something has to go there.
struct Backend {
    address: String,
    path: String,
    socket: Option<Socket>,
}

impl Backend {
    async fn open(&mut self) -> Result<&mut Socket, String> {
        if self.socket.is_none() {
            self.socket = Some(connect(&self.address, &self.path).await?);
        }
        self.socket.as_mut().ok_or_else(String::new)
    }

    async fn send(&mut self, text: String) -> Result<(), String> {
        if self.socket.is_none() {
            match serde_json::from_str::<Fields>(&text).ok().as_ref() {
                // nothing of this connection's to acknowledge or keep there
                Some(msg) if int(msg, "type") == Some(RECEIVED_RESPONSE) => return Ok(()),
                Some(msg) if int(msg, "type") == Some(FULL_SYNC) => {
                    if msg.get("messages").is_some_and(|m| m.get() == "[]") {
                        return Ok(());
                    }
                }
                // it must not take a call for one of an earlier page with the same number
                _ => {
                    let sync = format!(r#"{{"type":{FULL_SYNC},"messages":[]}}"#);
                    let socket = self.open().await?;
                    let sent = socket.send(Message::text(sync)).await;
                    sent.map_err(|e| e.to_string())?;
                }
            }
        }
        let sent = self.open().await?.send(Message::text(text)).await;
        sent.map_err(|e| e.to_string())
    }

    async fn next(&mut self) -> Option<Message> {
        match &mut self.socket {
            Some(socket) => socket.next().await?.ok(),
            None => std::future::pending().await,
        }
    }
}

/// Runs one frontend connection until it closes, a newer one takes its place, or the backend ends its own.
async fn serve(
    frontend: Upgraded,
    backend: SocketAddr,
    routes: Arc<Routes>,
    calls: Arc<Mutex<LocalCalls>>,
) {
    let io = TokioIo::new(frontend);
    let mut front = WebSocketStream::from_raw_socket(io, Role::Server, no_limit()).await;
    let mut back = Backend {
        address: backend.to_string(),
        path: format!("/ws?auth={}", routes.token().unwrap_or_default()),
        socket: None,
    };
    let (outbox, mut from_plugins) = mpsc::unbounded_channel();
    lock(&calls).attach(outbox);
    let mut events = routes.plugins().subscribe();
    if routes.backend_sends_events()
        && let Err(e) = back.open().await
    {
        eprintln!("core: cannot connect to the backend: {e}");
    }
    loop {
        tokio::select! {
            event = events.recv() => {
                // an error: fell behind; it cannot be closed while `routes` holds the sender
                if let Ok(event) = event && front.send(Message::text(event)).await.is_err() { break }
            }
            text = from_plugins.recv() => {
                let Some(text) = text else { break }; // a newer connection, as in Decky
                if front.send(Message::text(text)).await.is_err() { break }
            }
            msg = front.next() => {
                let text = match msg {
                    Some(Ok(Message::Text(text))) if text != "close" => text,
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_))) => continue,
                    _ => break,
                };
                let outs = lock(&calls).on_frontend(&routes, &text);
                let mut failed = false;
                for out in outs {
                    let sent = match out {
                        Out::Backend(t) => back.send(t).await,
                        Out::Frontend(t) => front.send(Message::text(t)).await.map_err(|e| e.to_string()),
                    };
                    if let Err(e) = sent {
                        eprintln!("core: the panel's connection failed: {e}");
                        failed = true;
                        break;
                    }
                }
                if failed { break }
            }
            msg = back.next() => {
                match msg {
                    Some(Message::Ping(_) | Message::Pong(_)) => {}
                    Some(msg @ Message::Text(_)) => if front.send(msg).await.is_err() { break },
                    _ => break,
                }
            }
        }
    }
    let _ = front.close(None).await;
    if let Some(mut socket) = back.socket {
        let _ = socket.close(None).await;
    }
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
