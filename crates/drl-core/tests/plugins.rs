//! Plugin calls and events through the core (docs/design/plugin-host.md, "Step 3"): a fake backend, which only
//! reports plugin processes and echoes what the core leaves to it, and fake plugins on real sockets.
#![cfg(unix)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

const CRASHED: &str = "backend stopped unexpectedly; reload the plugin to start it again";

async fn read_head(s: &mut TcpStream) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(s.read_u8().await.unwrap());
    }
}

struct Core {
    addr: SocketAddr,
    dir: PathBuf,
    channel: OwnedWriteHalf,
    from_core: Lines<BufReader<OwnedReadHalf>>,
}

impl Core {
    async fn start(test: &str) -> Self {
        Self::start_in(test, &[]).await
    }

    /// With these plugins installed and started, the core keeps the list of plugins.
    async fn with_plugins(test: &str, names: &[&str]) -> Self {
        let mut core = Self::start_in(test, names).await;
        core.report(json!({"type": "hello", "protocol": 3})).await;
        assert_eq!(core.asked().await["protocol"], 3);
        for _ in names {
            let msg = core.asked().await;
            assert_eq!(msg["type"], "load_plugin");
            core.done(&msg).await;
        }
        assert_eq!(core.asked().await["type"], "plugins_started");
        core
    }

    async fn start_in(test: &str, names: &[&str]) -> Self {
        let dir = std::env::temp_dir().join(format!("drl-plugins-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in names {
            install(&dir, name, "[]");
        }

        let backend = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_addr = backend.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = backend.accept().await.unwrap();
                tokio::spawn(async move {
                    read_head(&mut s).await;
                    s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n")
                        .await
                        .unwrap();
                    let mut ws = WebSocketStream::from_raw_socket(s, Role::Server, None).await;
                    while let Some(Ok(Message::Text(t))) = ws.next().await {
                        let msg: Value = serde_json::from_str(&t).unwrap();
                        if msg["type"] == 0 {
                            let reply = json!({"to_backend": msg["id"]}).to_string();
                            ws.send(Message::text(reply)).await.unwrap();
                        }
                    }
                });
            }
        });

        let root = (!names.is_empty()).then(|| dir.clone());
        let routes = drl_core::routes::Routes::new(root);
        let hello = json!({"type": "hello", "protocol": 2, "token": "x", "user_agent": "x"});
        let (backend, _) = drl_core::manager::Backend::new();
        routes.manager().on_message(&backend, &hello);
        let (listener, path) = drl_core::host::bind(&dir).unwrap();
        tokio::spawn(drl_core::host::serve(listener, routes.manager()));
        let core = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = core.local_addr().unwrap();
        tokio::spawn(drl_core::serve_with(core, backend_addr, routes));
        let (read, channel) = UnixStream::connect(path).await.unwrap().into_split();
        Self {
            addr,
            dir,
            channel,
            from_core: BufReader::new(read).lines(),
        }
    }

    async fn report(&mut self, msg: Value) {
        self.channel
            .write_all(format!("{msg}\n").as_bytes())
            .await
            .unwrap();
        // handled in order, but not before this returns
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    /// The core's next message to the backend.
    async fn asked(&mut self) -> Value {
        let line = timeout(Duration::from_secs(5), self.from_core.next_line()).await;
        serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap()
    }

    async fn asks_nothing(&mut self) {
        let got = timeout(Duration::from_millis(300), self.from_core.next_line()).await;
        assert!(got.is_err(), "{got:?}");
    }

    async fn done(&mut self, request: &Value) {
        self.report(json!({"type": "done", "id": request["id"], "error": null}))
            .await;
    }

    fn disabled(&self) -> Value {
        let text = std::fs::read(self.dir.join("settings/loader.json")).unwrap();
        serde_json::from_slice::<Value>(&text).unwrap()["disabled_plugins"].clone()
    }

    async fn report_started(&mut self, name: &str, pid: i64) -> PathBuf {
        let socket = self.dir.join(format!("plugin-{pid}"));
        self.report(json!({"type": "plugin_started", "name": name, "pid": pid, "socket": socket, "label": name}))
            .await;
        socket
    }

    async fn plugin(&mut self, name: &str, pid: i64) -> Plugin {
        let socket = self.report_started(name, pid).await;
        Plugin::listen(socket).await
    }

    async fn frontend(&self) -> Frontend {
        let mut s = TcpStream::connect(self.addr).await.unwrap();
        s.write_all(b"GET /ws?auth=x HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n")
            .await
            .unwrap();
        read_head(&mut s).await;
        let no_limit = WebSocketConfig::default()
            .max_message_size(None)
            .max_frame_size(None);
        Frontend(WebSocketStream::from_raw_socket(s, Role::Client, Some(no_limit)).await)
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn install(root: &std::path::Path, name: &str, flags: &str) {
    let dir = root.join("plugins").join(name.to_lowercase());
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!(r#"{{"name": "{name}", "author": "x", "flags": {flags}}}"#);
    std::fs::write(dir.join("plugin.json"), text).unwrap();
    let package = r#"{"version": "1.0", "type": "module"}"#;
    std::fs::write(dir.join("package.json"), package).unwrap();
}

struct Frontend(WebSocketStream<TcpStream>);

impl Frontend {
    async fn send(&mut self, text: &str) {
        self.0.send(Message::text(text)).await.unwrap();
    }

    async fn route(&mut self, id: i64, route: &str, args: Value) {
        self.send(&json!({"type": 0, "id": id, "route": route, "args": args}).to_string())
            .await;
    }

    async fn call(&mut self, id: i64, args: Value) {
        self.route(id, "loader/call_plugin_method", args).await;
    }

    /// `[name, disabled]` of every plugin in `loader/get_plugins`.
    async fn plugins(&mut self, id: i64) -> Value {
        self.route(id, "loader/get_plugins", json!([])).await;
        let reply = self.message().await;
        assert_eq!(reply["id"], id);
        let list = reply["result"].as_array().unwrap().iter();
        list.map(|p| json!([p["name"], p["disabled"]])).collect()
    }

    async fn call_legacy(&mut self, id: i64, args: Value) {
        self.send(&json!({"type": 0, "id": id, "route": "loader/call_legacy_plugin_method", "args": args}).to_string())
            .await;
    }

    /// The next message but the supervisor's own events about crashes.
    async fn text(&mut self) -> String {
        loop {
            match timeout(Duration::from_secs(10), self.0.next()).await {
                Ok(Some(Ok(Message::Text(t)))) if t.contains("drl/plugin_state") => {}
                Ok(Some(Ok(Message::Text(t)))) => return t.to_string(),
                other => panic!("{other:?}"),
            }
        }
    }

    async fn message(&mut self) -> Value {
        serde_json::from_str(&self.text().await).unwrap()
    }

    async fn nothing(&mut self) {
        let got = timeout(Duration::from_millis(300), self.0.next()).await;
        assert!(got.is_err(), "{got:?}");
    }
}

struct Plugin {
    lines: Lines<BufReader<OwnedReadHalf>>,
    write: OwnedWriteHalf,
}

impl Plugin {
    async fn listen(socket: PathBuf) -> Self {
        let listener = UnixListener::bind(socket).unwrap();
        let (s, _) = timeout(Duration::from_secs(5), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let (read, write) = s.into_split();
        let mut lines = BufReader::new(read).lines();
        assert_eq!(
            lines.next_line().await.unwrap().unwrap(),
            r#"{"events": true}"#
        );
        Self { lines, write }
    }

    async fn line(&mut self) -> String {
        timeout(Duration::from_secs(5), self.lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    }

    async fn got(&mut self) -> Value {
        serde_json::from_str(&self.line().await).unwrap()
    }

    async fn say(&mut self, text: &str) {
        self.write
            .write_all(format!("{text}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn reply(&mut self, call: &Value, success: bool, res: &str) {
        let id = &call["id"];
        self.say(&format!(
            r#"{{"type": 1, "res": {res}, "success": {success}, "id": {id}}}"#
        ))
        .await;
    }
}

#[tokio::test]
async fn answers_reach_the_frontend_as_from_the_backend() {
    let mut core = Core::start("answers").await;
    let mut front = core.frontend().await;
    let mut plugin = core.plugin("A", 1).await;

    // arguments and results as they were written: a big integer, a float, an emoji
    let exact = r#"[12345678901234567890123,1.10,"🎮"]"#;
    front
        .send(&format!(
            r#"{{"type":0,"id":1,"route":"loader/call_plugin_method","args":["A","echo",{exact}]}}"#
        ))
        .await;
    let line = plugin.line().await;
    assert!(line.contains(&format!(r#""args":[{exact}]"#)), "{line}");
    let call: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(call["type"], 0);
    assert_eq!(call["method"], "echo");
    assert!(call.get("legacy").is_none());
    plugin.reply(&call, true, exact).await;
    assert_eq!(
        front.text().await,
        format!(r#"{{"type":1,"id":1,"result":{exact}}}"#)
    );

    front.call(2, json!(["A", "fail"])).await;
    let call = plugin.got().await;
    assert_eq!(call["args"], json!([]));
    plugin.reply(&call, false, r#""bad \"thing\"""#).await;
    assert_eq!(
        front.message().await,
        json!({"type": -1, "id": 2, "error": {"name": "Exception", "message": "bad \"thing\"",
            "traceback": "Traceback (most recent call last):\nException: bad \"thing\"\n"}})
    );

    for (id, success) in [(3, true), (4, false)] {
        front
            .call_legacy(id, json!(["A", "old", {"a": 1, "b": null}]))
            .await;
        let call = plugin.got().await;
        assert_eq!(call["legacy"], true);
        assert_eq!(call["args"], json!({"a": 1, "b": null}));
        plugin.reply(&call, success, r#""text""#).await;
        assert_eq!(
            front.message().await,
            json!({"type": 1, "id": id, "result": {"result": "text", "success": success}})
        );
    }
}

#[tokio::test]
async fn what_the_backend_refuses_goes_to_it() {
    let mut core = Core::start("refused").await;
    let mut front = core.frontend().await;
    let _plugin = core.plugin("A", 1).await;
    for (id, args) in [
        (1, json!(["Unknown", "m"])),
        (2, json!(["A", "_private"])),
        (3, json!(["A"])),
        (4, json!([1, "m"])),
    ] {
        front.call(id, args).await;
        assert_eq!(front.message().await, json!({"to_backend": id}));
    }
    for (id, args) in [(5, json!(["A", "m", null])), (6, json!(["A", "_m", {}]))] {
        front.call_legacy(id, args).await;
        assert_eq!(front.message().await, json!({"to_backend": id}));
    }
}

#[tokio::test]
async fn events_and_replies_keep_their_order() {
    let mut core = Core::start("order").await;
    let mut front = core.frontend().await;
    let mut plugin = core.plugin("A", 1).await;
    front.call(1, json!(["A", "m"])).await;
    let call = plugin.got().await;
    for i in 0..200 {
        plugin
            .say(&format!(r#"{{"type": 2, "event": "e", "args": [{i}]}}"#))
            .await;
    }
    plugin
        .say(r#"{"type": 2, "event": "e", "args": [NaN]}"#)
        .await; // not JSON: skipped
    plugin.reply(&call, true, "null").await;
    for i in 0..200 {
        assert_eq!(
            front.message().await,
            json!({"type": 5, "event": "loader/plugin_event", "args": [{"plugin": "A", "event": "e", "args": [i]}]})
        );
    }
    assert_eq!(
        front.message().await,
        json!({"type": 1, "id": 1, "result": null})
    );
}

#[tokio::test]
async fn calls_wait_for_a_starting_plugin_and_are_discarded_when_it_stops() {
    let mut core = Core::start("stop").await;
    let mut front = core.frontend().await;
    let socket = core.report_started("A", 1).await;
    front.call(1, json!(["A", "early"])).await;
    front.nothing().await;
    let mut plugin = Plugin::listen(socket).await;
    assert_eq!(plugin.got().await["method"], "early");

    core.report(json!({"type": "plugin_stopping", "name": "A", "pid": 1}))
        .await;
    assert_eq!(front.message().await, json!({"type": 2, "id": 1}));
    front.call(2, json!(["A", "m"])).await; // no longer the core's
    assert_eq!(front.message().await, json!({"to_backend": 2}));

    // reloaded; the old process is reported as ended only now
    let mut plugin = core.plugin("A", 2).await;
    core.report(
        json!({"type": "plugin_exited", "name": "A", "pid": 1, "code": 0, "expected": true}),
    )
    .await;
    front.call_legacy(3, json!(["A", "m", {}])).await;
    assert_eq!(plugin.got().await["method"], "m");
    core.report(
        json!({"type": "plugin_exited", "name": "A", "pid": 2, "code": 0, "expected": true}),
    )
    .await;
    assert_eq!(
        front.message().await,
        json!({"type": 1, "id": 3, "result": {"result": "Plugin has been stopped", "success": false}})
    );
}

#[tokio::test]
async fn a_crash_fails_the_calls_it_did_not_answer() {
    let mut core = Core::start("crash").await;
    let mut front = core.frontend().await;
    let mut plugin = core.plugin("A", 1).await;
    front.call(1, json!(["A", "answered"])).await;
    let call = plugin.got().await;
    front.call(2, json!(["A", "m"])).await;
    plugin.got().await;
    plugin.reply(&call, true, "1").await;
    drop(plugin);
    core.report(
        json!({"type": "plugin_exited", "name": "A", "pid": 1, "code": -11, "expected": false}),
    )
    .await;
    assert_eq!(
        front.message().await,
        json!({"type": 1, "id": 1, "result": 1})
    );
    let error = front.message().await;
    assert_eq!(error["type"], -1);
    assert_eq!(error["error"]["message"], CRASHED);

    // one that died before it listened
    core.report_started("B", 2).await;
    front.call_legacy(3, json!(["B", "m", {}])).await;
    core.report(
        json!({"type": "plugin_exited", "name": "B", "pid": 2, "code": 0, "expected": false}),
    )
    .await;
    assert_eq!(
        front.message().await,
        json!({"type": 1, "id": 3, "result": {"result": CRASHED, "success": false}})
    );
}

#[tokio::test]
async fn a_call_survives_a_reconnect_and_runs_once() {
    let mut core = Core::start("reconnect").await;
    let mut plugin = core.plugin("A", 1).await;
    let mut front = core.frontend().await;
    front.call(1, json!(["A", "slow"])).await;
    let call = plugin.got().await;
    let resend = |id: i64| {
        json!({"type": 4, "messages": [{"type": 0, "id": id, "route": "loader/call_plugin_method", "args": ["A", "slow"]}]})
            .to_string()
    };

    let mut front = {
        drop(front);
        core.frontend().await
    };
    front.send(&resend(1)).await;
    front.nothing().await;
    plugin.reply(&call, true, "1").await;
    let reply = json!({"type": 1, "id": 1, "result": 1});
    assert_eq!(front.message().await, reply);

    // not acknowledged: the same reply again, without another call of the plugin
    let mut front = {
        drop(front);
        core.frontend().await
    };
    front.send(&resend(1)).await;
    assert_eq!(front.message().await, reply);
    front.send(r#"{"type":3,"id":1}"#).await;

    // a reloaded Steam page counts from 1 again: the old page's reply is not the new call's
    front.call(1, json!(["A", "old page"])).await;
    let old = plugin.got().await;
    assert_eq!(old["method"], "old page"); // also: "slow" was called once
    let mut front = {
        drop(front);
        core.frontend().await
    };
    front.send(r#"{"type":4,"messages":[]}"#).await;
    front.call(1, json!(["A", "new page"])).await;
    let new = plugin.got().await;
    plugin.reply(&old, true, r#""old""#).await;
    plugin.reply(&new, true, r#""new""#).await;
    assert_eq!(front.message().await["result"], "new");
}

#[tokio::test]
async fn big_replies_and_a_plugin_that_does_not_read() {
    let mut core = Core::start("big").await;
    let mut front = core.frontend().await;
    let stuck = core.plugin("Stuck", 1).await;
    let mut plugin = core.plugin("A", 2).await;
    let megabyte = "x".repeat(1 << 20);
    for id in 1..=5 {
        front.call(id, json!(["Stuck", "m", megabyte])).await;
    }
    front.call(6, json!(["A", "m"])).await;
    let call = plugin.got().await;
    let big = "x".repeat(17 << 20); // over tungstenite's default limit
    let say = tokio::spawn(async move {
        plugin.reply(&call, true, &format!("\"{big}\"")).await;
        plugin
    });
    let reply = front.message().await;
    assert_eq!(reply["id"], 6);
    assert_eq!(reply["result"].as_str().unwrap().len(), 17 << 20);
    say.await.unwrap();
    drop(stuck);
}

fn import_event(name: &str) -> Value {
    json!({"type": 5, "event": "loader/import_plugin", "args": [name, "1.0", 1, true, 15000]})
}

fn null(id: i64) -> Value {
    json!({"type": 1, "id": id, "result": null})
}

#[tokio::test]
async fn disable_and_enable() {
    let mut core = Core::with_plugins("disable", &["A", "B"]).await;
    let mut front = core.frontend().await;
    front
        .route(1, "utilities/disable_plugin", json!(["A"]))
        .await;
    let stop = core.asked().await;
    assert_eq!(
        stop,
        json!({"type": "stop_plugin", "id": stop["id"], "name": "A"})
    );
    front.nothing().await; // answered when the plugin has stopped
    core.done(&stop).await;
    let event = json!({"type": 5, "event": "loader/disable_plugin", "args": ["A"]});
    assert_eq!(front.message().await, event);
    assert_eq!(front.message().await, null(1));
    assert_eq!(core.disabled(), json!(["A"]));
    let list = front.plugins(2).await;
    assert!(list.as_array().unwrap().contains(&json!(["A", true])));
    assert!(list.as_array().unwrap().contains(&json!(["B", false])));

    // already disabled: nothing to do; a reload only makes its files known again
    front
        .route(3, "utilities/disable_plugin", json!(["A"]))
        .await;
    assert_eq!(front.message().await, null(3));
    front.route(4, "loader/reload_plugin", json!(["A"])).await;
    assert_eq!(front.message().await, null(4));
    let load = core.asked().await;
    assert_eq!(
        load,
        json!({"type": "load_plugin", "id": load["id"], "folder": "a", "start": false})
    );
    core.done(&load).await;
    front.nothing().await;

    front
        .route(5, "utilities/enable_plugin", json!(["A"]))
        .await;
    let load = core.asked().await;
    assert_eq!(load["start"], true);
    core.done(&load).await;
    assert_eq!(front.message().await, import_event("A"));
    assert_eq!(front.message().await, null(5));
    assert_eq!(core.disabled(), json!([]));
    // loaded again: last in the list
    assert_eq!(front.plugins(6).await, json!([["B", false], ["A", false]]));

    // only the setting: the plugins go on running
    front
        .route(7, "utilities/set_all_plugins_disabled", json!([]))
        .await;
    assert_eq!(front.message().await, null(7));
    assert_eq!(core.disabled(), json!(["B", "A"]));
    core.asks_nothing().await;
}

#[tokio::test]
async fn unknown_plugins_are_the_backends() {
    let core = Core::with_plugins("unknown", &["A"]).await;
    let mut front = core.frontend().await;
    for (id, route) in [
        (1, "loader/reload_plugin"),
        (2, "utilities/disable_plugin"),
        (3, "utilities/enable_plugin"),
    ] {
        front.route(id, route, json!(["Unknown"])).await;
        assert_eq!(front.message().await, json!({"to_backend": id}));
        front.route(id + 10, route, json!([])).await;
        assert_eq!(front.message().await, json!({"to_backend": id + 10}));
    }
}

/// The installer and the updater take the token as the sign that the loader is ready.
#[tokio::test]
async fn the_token_only_once_all_plugins_are_started() {
    let mut core = Core::start_in("token", &["A"]).await;
    let get = async |addr| {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let request = b"GET /auth/token HTTP/1.1\r\nHost: x\r\nOrigin: https://steamloopback.host\r\nConnection: close\r\n\r\n";
        s.write_all(request).await.unwrap();
        let mut answer = String::new();
        let _ = timeout(Duration::from_secs(1), s.read_to_string(&mut answer)).await;
        answer
    };
    // the fake backend's answer to everything, which is no answer here
    assert!(!get(core.addr).await.starts_with("HTTP/1.1 200"));
    core.report(json!({"type": "hello", "protocol": 3})).await;
    core.asked().await;
    let load = core.asked().await;
    core.done(&load).await;
    core.asked().await;
    let answer = get(core.addr).await;
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
    let cors = "access-control-allow-origin: https://steamloopback.host\r\n";
    assert!(answer.contains(cors), "{answer}");
    assert!(answer.ends_with("\r\n\r\nx"), "{answer}");
}

#[tokio::test]
async fn a_newer_panel_takes_the_place_of_the_one_before() {
    let core = Core::with_plugins("newer", &["A"]).await;
    let mut old = core.frontend().await;
    old.route(1, "no/such_route", json!([])).await;
    assert_eq!(old.message().await, json!({"to_backend": 1}));
    let mut new = core.frontend().await;
    let ended = timeout(Duration::from_secs(5), old.0.next()).await.unwrap();
    assert!(!matches!(ended, Some(Ok(Message::Text(_)))), "{ended:?}");
    new.route(1, "utilities/ping", json!([])).await;
    assert_eq!(new.message().await["id"], 1);
}

#[tokio::test]
async fn one_operation_at_a_time_per_plugin() {
    let mut core = Core::with_plugins("queue", &["A", "B"]).await;
    let mut front = core.frontend().await;
    front.route(1, "loader/reload_plugin", json!(["A"])).await;
    assert_eq!(front.message().await, null(1));
    let reload = core.asked().await;
    front
        .route(2, "utilities/disable_plugin", json!(["A"]))
        .await;
    core.asks_nothing().await; // the reload is not done
    front
        .route(3, "utilities/disable_plugin", json!(["B"]))
        .await;
    let stop = core.asked().await; // B does not wait for A
    assert_eq!(stop["name"], "B");
    core.done(&stop).await;
    assert_eq!(front.message().await["args"], json!(["B"]));
    assert_eq!(front.message().await, null(3));
    core.done(&reload).await;
    assert_eq!(front.message().await, import_event("A"));
    let stop = core.asked().await;
    assert_eq!(stop["name"], "A");
    core.done(&stop).await;
    assert_eq!(front.message().await["args"], json!(["A"]));
    assert_eq!(front.message().await, null(2));
}

#[tokio::test]
async fn installer_and_file_changes() {
    let mut core = Core::with_plugins("install", &["A"]).await;
    let mut front = core.frontend().await;
    let import = |id: i64, folder: &str, refresh: bool| json!({"type": "import_plugin", "id": id, "folder": folder, "refresh": refresh});
    let done = |id: i64| json!({"type": "done", "id": id, "error": null});

    // a changed file reloads only a plugin with the debug flag
    core.report(import(1, "a", true)).await;
    assert_eq!(core.asked().await, done(1));
    install(&core.dir, "A", r#"["debug"]"#);
    core.report(import(2, "a", true)).await;
    let load = core.asked().await;
    core.done(&load).await;
    assert_eq!(core.asked().await, done(2));
    assert_eq!(front.message().await, import_event("A"));

    // the installer waits until its plugin is loaded, also behind a reload
    install(&core.dir, "New", "[]");
    core.report(import(3, "new", false)).await;
    let load = core.asked().await;
    assert_eq!(load["folder"], "new");
    core.asks_nothing().await;
    core.done(&load).await;
    assert_eq!(core.asked().await, done(3));
    assert_eq!(front.message().await, import_event("New"));
    assert_eq!(
        front.plugins(1).await,
        json!([["A", false], ["New", false]])
    );

    core.report(json!({"type": "plugin_removed", "name": "A"}))
        .await;
    assert_eq!(front.plugins(2).await, json!([["New", false]]));
    core.report(import(4, "missing", false)).await;
    assert_eq!(core.asked().await, done(4));
}

#[tokio::test]
async fn crashed_plugins_restart_unless_something_else_came_first() {
    let mut core = Core::with_plugins("restart", &["A", "B", "C"]).await;
    let mut front = core.frontend().await;
    for (pid, name) in [(1, "A"), (2, "B"), (3, "C")] {
        core.report(json!({"type": "plugin_started", "name": name, "pid": pid}))
            .await;
        let expected = name == "C";
        core.report(json!({"type": "plugin_exited", "name": name, "pid": pid, "code": -11, "expected": expected}))
            .await;
    }
    front
        .route(1, "utilities/disable_plugin", json!(["B"]))
        .await;
    let stop = core.asked().await;
    core.done(&stop).await;
    assert_eq!(front.message().await["args"], json!(["B"]));
    assert_eq!(front.message().await, null(1));
    front.route(2, "drl/plugin_states", json!([])).await;
    let states = front.message().await["result"].clone();
    assert_eq!(states["A"]["state"], "restarting");
    assert_eq!(states.as_object().unwrap().len(), 1);

    core.asks_nothing().await; // not before the delay
    let load = core.asked().await;
    assert_eq!(
        load,
        json!({"type": "load_plugin", "id": load["id"], "folder": "a", "start": true})
    );
    core.report(json!({"type": "plugin_started", "name": "A", "pid": 4}))
        .await;
    core.done(&load).await;
    assert_eq!(front.message().await, import_event("A"));
    front.route(3, "drl/plugin_states", json!([])).await;
    assert_eq!(front.message().await["result"], json!({}));
    core.asks_nothing().await; // not B, and C ended as expected
}

fn zip_of(dir: &std::path::Path, name: &str, folder: &str, version: &str) -> String {
    use std::io::Write;
    let path = dir.join(format!("{folder}-{version}.zip"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let plugin = format!(r#"{{"name": "{name}", "author": "x", "flags": []}}"#);
    let package = format!(r#"{{"version": "{version}"}}"#);
    for (file, text) in [("plugin.json", plugin), ("package.json", package)] {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(format!("{folder}/{file}"), options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    format!("file://{}", path.display())
}

impl Core {
    fn settings(&self) -> Value {
        let text = std::fs::read(self.dir.join("settings/loader.json")).unwrap();
        serde_json::from_slice(&text).unwrap()
    }

    fn folders(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.join("plugins"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Frontend {
    /// Asks for an install and says yes; the events until the answer, without the progress.
    async fn install(&mut self, id: i64, args: Value) -> (Vec<Value>, Value) {
        self.route(id, "utilities/install_plugin", args).await;
        let question = self.message().await;
        assert_eq!(question["event"], "loader/add_plugin_install_prompt");
        assert_eq!(self.message().await["result"], Value::Null);
        let request = json!([question["args"][2]]);
        self.route(id + 1, "utilities/confirm_plugin_install", request)
            .await;
        self.until_answer(id + 1).await
    }

    async fn until_answer(&mut self, id: i64) -> (Vec<Value>, Value) {
        let mut events = vec![];
        loop {
            let msg = self.message().await;
            if msg["id"] == id {
                return (events, msg);
            }
            if msg["event"] != "loader/plugin_download_info" {
                events.push(json!([msg["event"], msg["args"]]));
            }
        }
    }
}

/// The backend's side of one operation: agrees to everything the core asks for.
fn agree(mut core: Core, messages: usize) -> tokio::task::JoinHandle<(Core, Vec<Value>)> {
    tokio::spawn(async move {
        let mut asked = vec![];
        for _ in 0..messages {
            let msg = core.asked().await;
            core.done(&msg).await;
            asked.push(json!([
                msg["type"],
                msg["folder"],
                msg["name"],
                msg["start"]
            ]));
        }
        (core, asked)
    })
}

#[tokio::test]
async fn installs_updates_and_uninstalls() {
    let mut core = Core::with_plugins("installer", &["Kept", "Off"]).await;
    let agent = "DeckyReloaded/v1 (x)";
    core.report(json!({"type": "hello", "protocol": 2, "token": "x", "user_agent": agent}))
        .await;
    let mut page = core.frontend().await;
    page.route(1, "utilities/disable_plugin", json!(["Off"]))
        .await;
    let msg = core.asked().await;
    core.done(&msg).await;
    page.until_answer(1).await;
    let hidden = json!(["hiddenPlugins", ["Kept", "Off"]]);
    page.route(2, "utilities/settings/set", hidden).await;
    page.until_answer(2).await;

    // a new plugin, whose name only its plugin.json says
    let zip = zip_of(&core.dir, "New One", "new-one", "1.0");
    let backend = agree(core, 1);
    let (events, answer) = page.install(10, json!([zip, "new-one-1.0", "dev"])).await;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    assert_eq!(
        events,
        [
            json!(["loader/plugin_download_start", ["new-one-1.0"]]),
            json!(["loader/import_plugin", ["New One", "1.0", 0, true, 15000]]),
            json!(["loader/plugin_download_finish", ["New One"]]),
        ]
    );
    let (mut core, asked) = backend.await.unwrap();
    assert_eq!(asked, [json!(["load_plugin", "new-one", null, true])]);
    assert_eq!(core.folders(), ["kept", "new-one", "off"]);
    let origin = &core.settings()["drl_plugin_origins"]["New One"];
    assert_eq!(origin["version"], "1.0");
    assert_eq!(origin["source"], Value::Null);
    assert_eq!(origin["artifact"], zip);

    // a wrong checksum: nothing is stopped or changed
    let zip = zip_of(&core.dir, "Kept", "kept", "2.0");
    let (events, answer) = page.install(20, json!([zip, "Kept", "2.0", "00", 2])).await;
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("SHA-256 Mismatch"), "{answer}");
    assert_eq!(events, [json!(["loader/plugin_download_start", ["Kept"]])]);
    core.asks_nothing().await;
    assert_eq!(core.folders(), ["kept", "new-one", "off"]);

    // a disabled plugin, which also gets another folder: stays disabled, hidden and in its place
    let order = core.settings()["pluginOrder"].clone();
    let zip = zip_of(&core.dir, "Off", "off-renamed", "2.0");
    let backend = agree(core, 2);
    let list = "https://list.example/plugins.json";
    let (events, answer) = page
        .install(30, json!([zip, "Off", "2.0", "", 2, list]))
        .await;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    assert_eq!(
        events,
        [
            json!(["loader/plugin_download_start", ["Off"]]),
            json!(["loader/unload_plugin", ["Off"]]),
            json!(["loader/disable_plugin", ["Off", "2.0"]]),
            json!(["loader/plugin_download_finish", ["Off"]]),
        ]
    );
    let (core, asked) = backend.await.unwrap();
    assert_eq!(
        asked,
        [
            json!(["remove_plugin", null, "Off", null]),
            json!(["load_plugin", "off-renamed", null, false]),
        ]
    );
    assert_eq!(core.folders(), ["kept", "new-one", "off-renamed"]);
    let settings = core.settings();
    assert_eq!(settings["pluginOrder"], order);
    assert_eq!(settings["disabled_plugins"], json!(["Off"]));
    assert_eq!(settings["hiddenPlugins"], json!(["Kept", "Off"]));
    assert_eq!(settings["drl_plugin_origins"]["Off"]["source"], list);

    // uninstalling keeps what the plugin saved, unless the user wants it gone
    for folder in ["kept", "off-renamed"] {
        for (kind, file) in [("settings", "a.json"), ("data", ""), ("logs", "c.log")] {
            let dir = core.dir.join(kind).join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            if !file.is_empty() {
                std::fs::write(dir.join(file), "").unwrap();
            }
        }
    }
    let backend = agree(core, 2);
    page.route(40, "utilities/uninstall_plugin", json!(["Off", true]))
        .await;
    let (events, answer) = page.until_answer(40).await;
    assert_eq!(answer["result"], Value::Null);
    assert_eq!(events, [json!(["loader/unload_plugin", ["Off"]])]);
    page.route(41, "utilities/uninstall_plugin", json!(["Kept"]))
        .await;
    page.until_answer(41).await;
    let (core, _) = backend.await.unwrap();
    assert_eq!(core.folders(), ["new-one"]);
    let exists = |path: &str| core.dir.join(path).exists();
    for kind in ["settings", "data", "logs"] {
        assert!(!exists(&format!("{kind}/off-renamed")), "{kind}");
    }
    assert!(exists("settings/kept/a.json") && exists("logs/kept/c.log"));
    assert!(!exists("data/kept"), "empty");
    let settings = core.settings();
    assert_eq!(settings["disabled_plugins"], json!([]));
    assert_eq!(settings["hiddenPlugins"], json!([]));
    assert_eq!(settings["pluginOrder"], json!(["New One"]));
    let origins = settings["drl_plugin_origins"].as_object().unwrap();
    assert_eq!(origins.len(), 1);
    assert_eq!(page.plugins(50).await, json!([["New One", false]]));

    // an unknown plugin and an unknown request are the backend's to refuse
    page.route(60, "utilities/uninstall_plugin", json!(["Off"]))
        .await;
    assert_eq!(page.message().await["to_backend"], 60);
    page.route(61, "utilities/confirm_plugin_install", json!(["1.2"]))
        .await;
    assert_eq!(page.message().await["to_backend"], 61);
}

/// What the core answers of the old utilities never reaches the backend, which here only knows the WebSocket.
#[tokio::test]
async fn old_utilities_with_named_arguments() {
    let mut core = Core::with_plugins("legacy", &["A"]).await;
    core.report(json!({"type": "hello", "protocol": 3, "token": "x", "user_agent": "x"}))
        .await;
    let mut front = core.frontend().await;
    let route = "utilities/_call_legacy_utility";
    let named = json!({"value": [1], "key": "a"});
    front.route(1, route, json!(["set_setting", named])).await;
    let set = json!({"result": null, "success": true});
    assert_eq!(front.message().await["result"], set);
    let unknown = json!(["execute_in_tab", {}]);
    front.route(2, route, unknown).await;
    assert_eq!(front.message().await["result"]["success"], false);

    let mut s = TcpStream::connect(core.addr).await.unwrap();
    let body = r#"{"key": "a", "default": 0}"#;
    let request = format!(
        "POST /methods/get_setting HTTP/1.1\r\nHost: x\r\nX-Decky-Auth: x\r\nConnection: close\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).await.unwrap();
    assert!(
        answer.ends_with(r#"{"result":[1],"success":true}"#),
        "{answer}"
    );
}

/// Files come from the core: the backend here knows only the WebSocket.
#[tokio::test]
async fn files_of_plugins_and_nothing_else() {
    let mut core = Core::with_plugins("files", &["A"]).await;
    let panel = core.dir.join("panel");
    let hello =
        json!({"type": "hello", "protocol": 3, "token": "x", "user_agent": "x", "files": panel});
    core.report(hello).await;
    for (file, text) in [
        ("panel/static/index.js", "panel"),
        ("data/a/x y.txt", "0123456789"),
        ("plugins/a/dist/index.js", "a\r\nb\rc\n"),
        ("outside.txt", "secret"),
    ] {
        let file = core.dir.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let outside = format!("/plugins/A/data/{}/outside.txt", core.dir.display());
    for (path, status, body) in [
        ("/frontend/index.js", 200, "panel"),
        ("/static/index.js", 200, "panel"),
        ("/plugins/A/data/x%20y.txt", 206, "234"),
        ("/plugins/A/dist/index.js", 200, "a\r\nb\rc\n"),
        ("/plugins/A/frontend_bundle", 200, "a\nb\nc\n"),
        ("/plugins/A/data/../../outside.txt", 404, ""),
        ("/plugins/A/assets/..%2f..%2F..%2f..%2foutside.txt", 404, ""),
        (&outside, 404, ""),
    ] {
        let mut s = TcpStream::connect(core.addr).await.unwrap();
        let range = if status == 206 {
            "Range: bytes=2-4\r\n"
        } else {
            ""
        };
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: x\r\nX-Decky-Auth: x\r\nConnection: close\r\n{range}\r\n"
        );
        s.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status} ")),
            "{path}: {answer}"
        );
        assert!(
            answer.ends_with(&format!("\r\n\r\n{body}")),
            "{path}: {answer}"
        );
    }
}
