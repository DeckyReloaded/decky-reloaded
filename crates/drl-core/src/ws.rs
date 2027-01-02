//! The frontend's WebSocket (`/ws`, docs/compat/CONTRACT.md §3.2): the core answers the calls to its routes and sends
//! plugin calls to the plugins (`plugins.rs`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use bytes::Bytes;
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
use tokio_tungstenite::tungstenite::protocol::frame::Frame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::{Data, OpCode};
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
/// them, as in Decky: a frontend that reconnects sends its unresolved calls again (FULL_SYNC) and gets the
/// same replies.
#[derive(Default)]
pub struct LocalCalls {
    replies: HashMap<i64, Reply>,
    next_token: u64,
    outbox: Outbox,
    /// The frontend on `outbox` sent something. Its first message is the FULL_SYNC that drops an earlier page's
    /// calls; replies to those must not reach a new page, which counts its calls from 1 again.
    heard: bool,
}

/// To the newest frontend connection. No limit: plugin replies and events may not get lost or out of order. It has a lock of
/// its own, so whoever answers a call, with `LocalCalls` locked, can send events too.
#[derive(Clone, Default)]
pub struct Outbox(Arc<Mutex<Option<mpsc::UnboundedSender<String>>>>);

impl Outbox {
    /// Dropped when no frontend is connected, as in Decky.
    pub(crate) fn send(&self, text: String) {
        if let Some(outbox) = &*lock(&self.0) {
            let _ = outbox.send(text);
        }
    }
}

struct Reply {
    token: u64,
    /// `None`: the plugin has not answered yet.
    text: Option<String>,
}

impl LocalCalls {
    pub(crate) fn new(outbox: Outbox) -> Self {
        Self {
            outbox,
            ..Default::default()
        }
    }

    pub fn attach(&mut self, outbox: mpsc::UnboundedSender<String>) {
        *lock(&self.outbox.0) = Some(outbox);
        self.heard = false;
    }

    /// A plugin's answer to call `id`, unless the frontend gave the call up meanwhile.
    pub(crate) fn finish(&mut self, id: i64, token: u64, text: String) {
        match self.replies.get_mut(&id) {
            Some(reply) if reply.token == token => reply.text = Some(text.clone()),
            _ => return,
        }
        if self.heard {
            self.outbox.send(text);
        }
    }

    /// What the frontend gets at once for its message.
    pub fn on_frontend(&mut self, routes: &Routes, text: &str) -> Vec<String> {
        self.heard = true;
        let Ok(msg) = serde_json::from_str::<Fields>(text) else {
            return vec![];
        };
        match int(&msg, "type") {
            Some(CALL) => self.call(routes, &msg).into_iter().collect(),
            Some(RECEIVED_RESPONSE) => {
                int(&msg, "id").and_then(|id| self.replies.remove(&id));
                vec![]
            }
            Some(FULL_SYNC) => {
                let messages = msg.get("messages").map_or("", |m| m.get());
                let messages: Vec<Fields> = serde_json::from_str(messages).unwrap_or_default();
                let ids: HashSet<i64> = messages.iter().filter_map(|m| int(m, "id")).collect();
                self.replies.retain(|id, _| ids.contains(id)); // the rest is resolved on the frontend
                let calls = messages.iter().filter_map(|m| self.call(routes, m));
                calls.collect()
            }
            _ => vec![],
        }
    }

    /// `None`: answered later, through `finish`.
    fn call(&mut self, routes: &Routes, msg: &Fields) -> Option<String> {
        let id = int(msg, "id")?;
        if let Some(reply) = self.replies.get(&id) {
            return reply.text.clone();
        }
        self.next_token += 1;
        let token = self.next_token;
        let text = Self::start(routes, msg, id, token);
        let kept = Reply {
            token,
            text: text.clone(),
        };
        self.replies.insert(id, kept);
        text
    }

    /// `None`: answered later.
    fn start(routes: &Routes, msg: &Fields, id: i64, token: u64) -> Option<String> {
        let field = |key: &str| msg.get(key).map_or("null", |v| v.get());
        let route: String = serde_json::from_str(field("route")).unwrap_or_default();
        let Ok(raw) = serde_json::from_str::<Vec<&RawValue>>(field("args")) else {
            return Some(refusals::call(&routes.manager(), &route, &[], id));
        };
        if routes.processes().call(&route, &raw, id, token) {
            return None;
        }
        if Self::wake(routes, &route, &raw, id, token) {
            return None;
        }
        let args: Vec<Value> = serde_json::from_str(field("args")).unwrap_or_default();
        if let Some(answer) = routes.later(&route, &args) {
            let frontend = routes.processes().frontend;
            tokio::spawn(async move {
                let text = reply(id, answer.await);
                lock(&frontend).finish(id, token, text);
            });
            return None;
        }
        Some(match routes.call(&route, &args) {
            Some(answer) => reply(id, answer),
            None => refusals::call(&routes.manager(), &route, &args, id),
        })
    }

    /// A call of a plugin whose backend waits for its first one: it goes on once the backend runs.
    fn wake(routes: &Routes, route: &str, raw: &[&RawValue], id: i64, token: u64) -> bool {
        let calls = [
            "loader/call_plugin_method",
            "loader/call_legacy_plugin_method",
        ];
        let [name, method, ..] = raw else {
            return false;
        };
        let text = |value: &RawValue| serde_json::from_str::<String>(value.get()).ok();
        let (true, Some(name), Some(method)) = (calls.contains(&route), text(name), text(method))
        else {
            return false;
        };
        if method.starts_with('_') {
            return false;
        }
        let (manager, processes) = (routes.manager(), routes.processes());
        let route = route.to_owned();
        let kept: Vec<Box<RawValue>> = raw.iter().map(|&a| a.to_owned()).collect();
        routes.manager().wake_for(&name, move || {
            let raw: Vec<&RawValue> = kept.iter().map(|a| &**a).collect();
            if !processes.call(&route, &raw, id, token) {
                let args = kept.iter().map(|a| serde_json::from_str(a.get()));
                let args: Vec<Value> = args.collect::<Result<_, _>>().unwrap_or_default();
                let text = refusals::call(&manager, &route, &args, id);
                lock(&processes.frontend).finish(id, token, text);
            }
        })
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
pub(crate) fn accept<B>(mut req: Request<B>, routes: Arc<Routes>) -> Option<Response<crate::Body>> {
    let key = derive_accept_key(req.headers().get(header::SEC_WEBSOCKET_KEY)?.as_bytes());
    let upgraded = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        if let Ok(upgraded) = upgraded.await {
            serve(upgraded, routes).await;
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

/// A long text in several frames: tungstenite keeps a buffer as large as the largest frame it sent for as long as the
/// connection lasts.
fn message(text: String) -> Vec<Message> {
    const LARGEST: usize = 128 * 1024;
    if text.len() <= LARGEST {
        return vec![Message::text(text)];
    }
    let text = Bytes::from(text);
    let starts = (0..text.len()).step_by(LARGEST);
    let frames = starts.map(|start| {
        let end = text.len().min(start + LARGEST);
        let kind = if start == 0 {
            Data::Text
        } else {
            Data::Continue
        };
        let last = end == text.len();
        Message::Frame(Frame::message(
            text.slice(start..end),
            OpCode::Data(kind),
            last,
        ))
    });
    frames.collect()
}

/// Runs one frontend connection until it closes or a newer one takes its place.
async fn serve(frontend: Upgraded, routes: Arc<Routes>) {
    let io = TokioIo::new(frontend);
    let mut front = WebSocketStream::from_raw_socket(io, Role::Server, no_limit()).await;
    let calls: Arc<Mutex<LocalCalls>> = routes.processes().frontend;
    let (outbox, mut from_plugins) = mpsc::unbounded_channel();
    lock(&calls).attach(outbox);
    let mut events = routes.plugins().subscribe();
    loop {
        let texts = tokio::select! {
            // an error: fell behind; it cannot be closed while `routes` holds the sender
            event = events.recv() => event.into_iter().collect(),
            text = from_plugins.recv() => match text {
                Some(text) => vec![text],
                None => break, // a newer connection, as in Decky
            },
            msg = front.next() => match msg {
                Some(Ok(Message::Text(text))) if text != "close" => lock(&calls).on_frontend(&routes, &text),
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_))) => continue,
                _ => break,
            },
        };
        for part in texts.into_iter().flat_map(message) {
            if front.send(part).await.is_err() {
                return;
            }
        }
    }
    let _ = front.close(None).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(calls: &mut LocalCalls, text: &str) -> Vec<Value> {
        let routes = Routes::new(std::env::temp_dir().join("drl-ws-nothing"));
        let answers = calls.on_frontend(&routes, text).into_iter();
        answers.map(|t| serde_json::from_str(&t).unwrap()).collect()
    }

    #[test]
    fn a_reply_is_kept_until_acknowledged() {
        let mut calls = LocalCalls::default();
        let ping = r#"{"type":0,"id":7,"route":"utilities/ping","args":[]}"#;
        let pong = [json!({"type": 1, "id": 7, "result": "pong"})];
        assert_eq!(ask(&mut calls, ping), pong);
        // repeated after a reconnect: same reply
        assert_eq!(ask(&mut calls, ping), pong);
        for nothing in [
            r#"{"type":3,"id":7}"#,
            r#"{"type":3,"id":8}"#,
            "close",
            "{}",
        ] {
            assert!(ask(&mut calls, nothing).is_empty());
        }
        assert!(calls.replies.is_empty());
    }

    #[test]
    fn a_long_message_is_cut_into_frames() {
        assert_eq!(message("short".into()), [Message::text("short")]);
        let text = "aż🎮".repeat(50_000);
        let frames = message(text.clone()).into_iter().map(|part| match part {
            Message::Frame(frame) => frame,
            other => panic!("one frame: {}", other.len()),
        });
        let frames: Vec<Frame> = frames.collect();
        assert_eq!(frames.len(), 3);
        for (i, frame) in frames.iter().enumerate() {
            let kind = if i == 0 { Data::Text } else { Data::Continue };
            assert_eq!(frame.header().opcode, OpCode::Data(kind));
            assert_eq!(frame.header().is_final, i == 2);
            assert!(frame.payload().len() <= 128 * 1024);
        }
        let whole: Vec<u8> = frames.iter().flat_map(|f| f.payload().to_vec()).collect();
        assert_eq!(whole, text.into_bytes());
    }

    #[test]
    fn what_no_route_takes_is_refused() {
        let mut calls = LocalCalls::default();
        for (id, call, name) in [
            (
                1,
                r#""route":"no/such_route","args":[]"#,
                "RouteNotFoundError",
            ),
            (2, r#""route":"utilities/ping","args":[1]"#, "TypeError"),
            (3, r#""route":"utilities/ping","args":7"#, "TypeError"),
            (4, r#""args":[]"#, "RouteNotFoundError"),
        ] {
            let answer = ask(&mut calls, &format!(r#"{{"type":0,"id":{id},{call}}}"#));
            assert_eq!(answer[0]["id"], id);
            let error = answer[0]["error"]["name"].as_str().unwrap_or_default();
            assert_eq!(error, name);
        }
    }

    #[test]
    fn full_sync_repeats_open_calls_and_forgets_the_rest() {
        let mut calls = LocalCalls::default();
        for id in [1, 2] {
            let ping = format!(r#"{{"type":0,"id":{id},"route":"utilities/ping","args":[]}}"#);
            ask(&mut calls, &ping);
        }
        let sync = r#"{"type":4,"messages":[
            {"type":0,"id":2,"route":"utilities/ping","args":[]},
            {"type":0,"id":3,"route":"utilities/ping","args":[]}]}"#;
        let ids: Vec<Value> = ask(&mut calls, sync)
            .iter()
            .map(|m| m["id"].clone())
            .collect();
        assert_eq!(ids, [2, 3]);
        // id 1 was not in the sync: resolved on the frontend
        assert!(!calls.replies.contains_key(&1));
    }
}
