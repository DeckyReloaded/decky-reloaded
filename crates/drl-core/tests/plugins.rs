//! The core with a fake Python host, which only says that processes started and ended, and fake plugins on real sockets
//! (docs/design/plugin-host.md, docs/design/python-host.md).
#![cfg(unix)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use drl_core::manager::Manager;
use drl_core::routes::Routes;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

const CRASHED: &str = "backend stopped unexpectedly; it starts again by itself, and if it keeps stopping, reload the plugin";

async fn read_head(s: &mut TcpStream) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(s.read_u8().await.unwrap());
    }
}

struct Core {
    addr: SocketAddr,
    dir: PathBuf,
    manager: Manager,
    channel: OwnedWriteHalf,
    from_core: Lines<BufReader<OwnedReadHalf>>,
    last_pid: i64,
    /// Every process there was: pid and the plugin's name.
    running: Vec<(Value, Value)>,
}

impl Core {
    /// Without installed plugins; tests report some as running anyway.
    async fn start(test: &str) -> Self {
        Self::with_plugins(test, &[]).await
    }

    /// With these plugins installed and started.
    async fn with_plugins(test: &str, names: &[&str]) -> Self {
        let mut core = Self::start_in(test, names).await;
        for _ in names {
            let start = core.asked().await;
            core.done(&start).await;
        }
        core.ready().await;
        core
    }

    async fn start_in(test: &str, names: &[&str]) -> Self {
        let dir = std::env::temp_dir().join(format!("drl-plugins-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in names {
            install(&dir, name, "[]");
        }
        let routes = Routes::new(dir.clone());
        let manager = routes.manager();
        let (listener, path) = drl_core::host::bind(&dir).unwrap();
        tokio::spawn(drl_core::host::serve(listener, manager.clone()));
        let core = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = core.local_addr().unwrap();
        tokio::spawn(drl_core::serve(core, routes));
        let (read, channel) = UnixStream::connect(path).await.unwrap().into_split();
        let mut core = Self {
            addr,
            manager,
            channel,
            from_core: BufReader::new(read).lines(),
            last_pid: 1000,
            running: vec![],
            dir,
        };
        let agent = "DeckyReloaded/v1 (x)";
        let panel = core.dir.join("panel");
        core.report(json!({"type": "hello", "protocol": 4, "token": "x", "user_agent": agent, "files": panel, "version": "v0.1.0"}))
            .await;
        core
    }

    async fn ready(&self) {
        for _ in 0..100 {
            if self.manager.call("loader/get_plugins", &[]).is_some() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("not ready");
    }

    async fn report(&mut self, msg: Value) {
        self.channel
            .write_all(format!("{msg}\n").as_bytes())
            .await
            .unwrap();
        // handled in order, but not before this returns
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    /// The core's next message to the host.
    async fn asked(&mut self) -> Value {
        let line = timeout(Duration::from_secs(5), self.from_core.next_line()).await;
        serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap()
    }

    async fn asks_nothing(&mut self) {
        let got = timeout(Duration::from_millis(300), self.from_core.next_line()).await;
        assert!(got.is_err(), "{got:?}");
    }

    /// Does what the core asked for: a new process runs, or the one to stop has ended.
    async fn done(&mut self, request: &Value) {
        let answer = match request["type"].as_str() {
            Some("start") => {
                self.last_pid += 1;
                let (name, pid) = (&request["name"], self.last_pid);
                let socket = self.dir.join(format!("plugin-{pid}"));
                let native = !request["backend"].is_null(); // as the host does
                json!({"type": "plugin_started", "id": request["id"], "name": name, "pid": pid, "socket": socket, "label": name, "native": native})
            }
            Some("stop") => {
                let name = self.name_of(&request["pid"]);
                json!({"type": "plugin_exited", "name": name, "pid": request["pid"], "code": 0, "expected": true})
            }
            _ => panic!("{request}"),
        };
        if answer["type"] == "plugin_started" {
            self.running
                .push((answer["pid"].clone(), answer["name"].clone()));
        }
        self.report(answer).await;
    }

    /// The plugin the process `pid` runs.
    fn name_of(&self, pid: &Value) -> Value {
        let found = self.running.iter().find(|(p, _)| p == pid);
        found.unwrap().1.clone()
    }

    async fn asked_to_start(&mut self, name: &str) -> Value {
        let msg = self.asked().await;
        assert_eq!(
            (&msg["type"], &msg["name"]),
            (&json!("start"), &json!(name))
        );
        msg
    }

    async fn asked_to_stop(&mut self, name: &str) -> Value {
        let msg = self.asked().await;
        assert_eq!(msg["type"], "stop");
        assert_eq!(self.name_of(&msg["pid"]), name);
        msg
    }

    fn disabled(&self) -> Value {
        let text = std::fs::read(self.dir.join("settings/loader.json")).unwrap();
        serde_json::from_slice::<Value>(&text).unwrap()["disabled_plugins"].clone()
    }

    async fn report_started(&mut self, name: &str, pid: i64) -> PathBuf {
        self.report_running(name, pid, false).await
    }

    async fn report_running(&mut self, name: &str, pid: i64, native: bool) -> PathBuf {
        let socket = self.dir.join(format!("plugin-{pid}"));
        let msg = json!({"type": "plugin_started", "name": name, "pid": pid, "socket": socket, "label": name, "native": native});
        self.report(msg).await;
        socket
    }

    async fn plugin(&mut self, name: &str, pid: i64) -> Plugin {
        let socket = self.report_started(name, pid).await;
        Plugin::listen(socket).await
    }

    /// One whose backend is in Rust: the host says so when it starts it.
    async fn rust_plugin(&mut self, name: &str, pid: i64) -> Plugin {
        let socket = self.report_running(name, pid, true).await;
        Plugin::listen(socket).await
    }

    async fn frontend(&self) -> Frontend {
        let mut s = TcpStream::connect(self.addr).await.unwrap();
        s.write_all(b"GET /ws?auth=x HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n")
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
    std::fs::write(dir.join("main.py"), "").unwrap();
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
    /// For the connections the core opens apart from the first, such as the loader's events.
    listener: UnixListener,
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
        Self {
            lines,
            write,
            listener,
        }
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
async fn answers_reach_the_frontend_as_in_decky() {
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

/// In Decky's words; the contract test compares them with Decky's.
#[tokio::test]
async fn what_no_plugin_can_answer_is_refused() {
    let core = Core::with_plugins("refused", &["A"]).await;
    let mut front = core.frontend().await;
    for (id, route, args, name, message) in [
        (
            1,
            "loader/call_plugin_method",
            json!(["Unknown", "m"]),
            "KeyError",
            "'Unknown'",
        ),
        (
            2,
            "loader/call_plugin_method",
            json!(["A", "_m"]),
            "RuntimeError",
            "Plugin A (v1.0) tried to call private method _m",
        ),
        (
            3,
            "loader/call_plugin_method",
            json!(["A"]),
            "TypeError",
            "",
        ),
        (
            4,
            "loader/call_plugin_method",
            json!([1, "m"]),
            "TypeError",
            "",
        ),
        (
            5,
            "loader/reload_plugin",
            json!(["Unknown"]),
            "KeyError",
            "'Unknown'",
        ),
        (
            6,
            "utilities/disable_plugin",
            json!(["Unknown"]),
            "KeyError",
            "'Unknown'",
        ),
        (
            7,
            "utilities/enable_plugin",
            json!(["Unknown"]),
            "AssertionError",
            "",
        ),
        (8, "utilities/enable_plugin", json!([]), "TypeError", ""),
    ] {
        front.route(id, route, args).await;
        let answer = front.message().await;
        assert_eq!((&answer["type"], &answer["id"]), (&json!(-1), &json!(id)));
        assert_eq!(answer["error"]["name"], name, "{answer}");
        let got = answer["error"]["message"].as_str().unwrap();
        assert!(got == message || name == "TypeError", "{answer}");
    }
    for (id, args) in [(10, json!(["A", "m", null])), (11, json!(["A", "_m", {}]))] {
        front.call_legacy(id, args).await;
        assert_eq!(front.message().await["result"]["success"], false);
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

    // a new process; the old one is reported as ended only later
    let mut plugin = core.plugin("A", 2).await;
    assert_eq!(front.message().await, json!({"type": 2, "id": 1}));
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
    let stop = core.asked_to_stop("A").await;
    front.nothing().await; // answered when the plugin has stopped
    core.done(&stop).await;
    let event = json!({"type": 5, "event": "loader/disable_plugin", "args": ["A"]});
    assert_eq!(front.message().await, event);
    assert_eq!(front.message().await, null(1));
    assert_eq!(core.disabled(), json!(["A"]));
    let list = front.plugins(2).await;
    assert!(list.as_array().unwrap().contains(&json!(["A", true])));
    assert!(list.as_array().unwrap().contains(&json!(["B", false])));

    // already disabled: nothing to do, and a reload does not start it
    front
        .route(3, "utilities/disable_plugin", json!(["A"]))
        .await;
    assert_eq!(front.message().await, null(3));
    front.route(4, "loader/reload_plugin", json!(["A"])).await;
    assert_eq!(front.message().await, null(4));
    core.asks_nothing().await;
    let event = json!({"type": 5, "event": "loader/disable_plugin", "args": ["A", "1.0"]});
    assert_eq!(front.message().await, event);
    front.nothing().await;

    front
        .route(5, "utilities/enable_plugin", json!(["A"]))
        .await;
    let start = core.asked_to_start("A").await;
    core.done(&start).await;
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

/// The installer and the updater take the token as the sign that the loader is ready.
#[tokio::test]
async fn the_token_only_once_all_plugins_are_started() {
    let mut core = Core::start_in("token", &["A"]).await;
    let get = async |addr| {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let request = b"GET /auth/token HTTP/1.1\r\nHost: localhost\r\nOrigin: https://steamloopback.host\r\nConnection: close\r\n\r\n";
        s.write_all(request).await.unwrap();
        let mut answer = String::new();
        let _ = timeout(Duration::from_secs(1), s.read_to_string(&mut answer)).await;
        answer
    };
    assert!(get(core.addr).await.starts_with("HTTP/1.1 502"));
    let start = core.asked().await;
    core.done(&start).await;
    core.ready().await;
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
    let answer = old.message().await;
    assert_eq!(answer["error"]["name"], "RouteNotFoundError");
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
    let stop = core.asked_to_stop("A").await;
    front
        .route(2, "utilities/disable_plugin", json!(["A"]))
        .await;
    core.asks_nothing().await; // the reload is not done
    front
        .route(3, "utilities/disable_plugin", json!(["B"]))
        .await;
    let stop_b = core.asked_to_stop("B").await; // B does not wait for A
    core.done(&stop_b).await;
    assert_eq!(front.message().await["args"], json!(["B"]));
    assert_eq!(front.message().await, null(3));
    core.done(&stop).await;
    let start = core.asked_to_start("A").await;
    core.done(&start).await;
    assert_eq!(front.message().await, import_event("A"));
    let stop = core.asked_to_stop("A").await;
    core.done(&stop).await;
    assert_eq!(front.message().await["args"], json!(["A"]));
    assert_eq!(front.message().await, null(2));
}

/// Files are watched from 10 s after the start on.
#[tokio::test]
#[cfg(target_os = "linux")]
async fn changed_files_load_a_plugin_again() {
    let mut core = Core::with_plugins("watched", &["A", "B"]).await;
    let mut front = core.frontend().await;
    tokio::time::sleep(Duration::from_secs(11)).await;
    // only a plugin with the debug flag
    std::fs::write(core.dir.join("plugins/b/main.py"), "# new").unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    core.asks_nothing().await;
    install(&core.dir, "A", r#"["debug"]"#);
    let stop = core.asked_to_stop("A").await;
    assert_eq!(stop["clean"], false); // the plugin's own updater may have changed them
    core.done(&stop).await;
    let start = core.asked_to_start("A").await;
    core.done(&start).await;
    assert_eq!(front.message().await, import_event("A"));
    // a new one
    install(&core.dir, "New", "[]");
    let start = core.asked_to_start("New").await;
    core.done(&start).await;
    assert_eq!(front.message().await, import_event("New"));
    core.asks_nothing().await;
}

#[tokio::test]
async fn safe_mode_holds_plugins_back_until_they_are_turned_on() {
    let mut core = Core::with_plugins("safe", &["A", "B", "C", "D"]).await;
    let mut front = core.frontend().await;
    front
        .route(1, "utilities/disable_plugin", json!(["D"]))
        .await;
    let stop = core.asked_to_stop("D").await;
    core.done(&stop).await;
    assert_eq!(front.message().await["args"], json!(["D"]));
    assert_eq!(front.message().await, null(1));
    front.route(2, "drl/safe_mode", json!([])).await;
    assert_eq!(front.message().await, null(2));

    // Steam failed while the panel loaded B
    core.manager.safe_mode.allow(core.dir.clone(), false);
    front.route(3, "drl/loading_plugin", json!(["B"])).await;
    assert_eq!(front.message().await, null(3));
    let manager = core.manager.clone();
    let entered = tokio::spawn(async move { manager.enter_safe_mode("steam").await });
    for _ in 0..3 {
        let stop = core.asked().await;
        assert_eq!(stop["type"], "stop");
        core.done(&stop).await;
    }
    entered.await.unwrap();
    let mode = json!({"reason": "steam", "plugin": "B"});
    let told = json!({"type": 5, "event": "drl/safe_mode", "args": [mode]});
    assert_eq!(front.message().await, told);
    front.route(4, "drl/safe_mode", json!([])).await;
    assert_eq!(front.message().await["result"], mode);
    let all_off = json!([["A", true], ["B", true], ["C", true], ["D", true]]);
    let mut plugins = front.plugins(5).await;
    plugins
        .as_array_mut()
        .unwrap()
        .sort_by_key(|p| p[0].to_string());
    assert_eq!(plugins, all_off);
    assert_eq!(core.disabled(), json!(["D"])); // the user's own choice is kept apart
    let page = rescue(core.addr, "GET", "", "").await;
    assert!(page.contains("Loading at the time: B."), "{page}");

    // reloading does not start one, the user does
    let _ = core.manager.call("loader/reload_plugin", &[json!("C")]);
    core.asks_nothing().await;
    let event = json!({"type": 5, "event": "loader/disable_plugin", "args": ["C", "1.0"]});
    assert_eq!(front.message().await, event);
    front
        .route(6, "utilities/enable_plugin", json!(["A"]))
        .await;
    let start = core.asked_to_start("A").await;
    core.done(&start).await;
    assert_eq!(front.message().await, import_event("A"));
    assert_eq!(front.message().await, null(6));

    // all but the one at fault
    front.route(7, "drl/leave_safe_mode", json!(["B"])).await;
    let over = json!({"type": 5, "event": "drl/safe_mode", "args": [null]});
    let mut got = [front.message().await, front.message().await];
    got.sort_by_key(|m| m["type"].as_i64());
    assert_eq!(got, [null(7), over]);
    let start = core.asked_to_start("C").await;
    core.done(&start).await;
    assert_eq!(front.message().await, import_event("C"));
    assert_eq!(core.disabled(), json!(["D", "B"]));
    core.asks_nothing().await;
    assert!(!core.dir.join(".safe-mode").exists());

    // the one at fault was turned on by hand before
    let manager = core.manager.clone();
    let entered = tokio::spawn(async move { manager.enter_safe_mode("steam").await });
    for _ in 0..2 {
        let stop = core.asked().await;
        core.done(&stop).await;
    }
    entered.await.unwrap();
    assert_eq!(front.message().await["event"], "drl/safe_mode");
    front
        .route(8, "utilities/enable_plugin", json!(["A"]))
        .await;
    let start = core.asked_to_start("A").await;
    core.done(&start).await;
    front.route(9, "drl/leave_safe_mode", json!(["A"])).await;
    let mut asked = vec![];
    for _ in 0..2 {
        let msg = core.asked().await;
        let name = match msg["type"] == "stop" {
            true => core.name_of(&msg["pid"]).as_str().unwrap().to_owned(),
            false => msg["name"].as_str().unwrap().to_owned(),
        };
        asked.push(format!("{} {name}", msg["type"].as_str().unwrap()));
        core.done(&msg).await;
    }
    asked.sort();
    assert_eq!(asked, ["start C", "stop A"]);
    assert_eq!(core.disabled(), json!(["D", "B", "A"]));
}

#[tokio::test]
async fn crashed_plugins_restart_unless_something_else_came_first() {
    let mut core = Core::with_plugins("restart", &["A", "B", "C"]).await;
    let mut front = core.frontend().await;
    for (pid, name) in core.running.clone() {
        let expected = name == "C";
        core.report(json!({"type": "plugin_exited", "name": name, "pid": pid, "code": -11, "expected": expected}))
            .await;
    }
    front
        .route(1, "utilities/disable_plugin", json!(["B"]))
        .await;
    assert_eq!(front.message().await["args"], json!(["B"]));
    assert_eq!(front.message().await, null(1));
    front.route(2, "drl/plugin_states", json!([])).await;
    let states = front.message().await["result"].clone();
    assert_eq!(states["A"]["state"], "restarting");
    assert_eq!(states.as_object().unwrap().len(), 1);

    core.asks_nothing().await; // not before the delay
    let start = core.asked_to_start("A").await;
    core.done(&start).await;
    assert_eq!(front.message().await, import_event("A"));
    front.route(3, "drl/plugin_states", json!([])).await;
    assert_eq!(front.message().await["result"], json!({}));
    core.asks_nothing().await; // not B, and C ended as expected
}

#[tokio::test]
async fn a_rust_backend_starts_again_when_it_asks_once() {
    let mut core = Core::with_plugins("asks", &["R", "P"]).await;
    let mut front = core.frontend().await;
    core.report_running("R", 100, true).await;
    let exit = |name: &str, pid: i64| json!({"type": "plugin_exited", "name": name, "pid": pid, "code": 75, "expected": false});
    core.report(exit("R", 100)).await;
    let start = core.asked_to_start("R").await; // at once, not after a crash's delay
    core.done(&start).await;
    assert_eq!(front.message().await, import_event("R"));

    // a second time soon after, or a Python plugin with that code: a crash
    core.report_running("R", 101, true).await;
    core.report(exit("R", 101)).await;
    let p = core
        .running
        .iter()
        .find(|(_, n)| n == "P")
        .unwrap()
        .0
        .as_i64()
        .unwrap();
    core.report(exit("P", p)).await;
    front.route(1, "drl/plugin_states", json!([])).await;
    let states = front.message().await["result"].clone();
    assert_eq!(
        (&states["R"]["state"], &states["P"]["state"]),
        (&json!("restarting"), &json!("restarting")),
        "{states}"
    );
}

fn zip_of(dir: &std::path::Path, name: &str, folder: &str, version: &str) -> String {
    zip_with(dir, name, folder, version, "")
}

/// `decky_reloaded`'s field naming a backend in Rust for this CPU, at `bin/b`; `put_backend` writes the program.
fn backend() -> String {
    format!(r#""backend": {{"{}": "bin/b"}}"#, std::env::consts::ARCH)
}

/// The head of a program for this CPU, all `installed::read` looks at.
fn program() -> Vec<u8> {
    let machine: u16 = if std::env::consts::ARCH == "aarch64" {
        183
    } else {
        62
    };
    let mut head = vec![0x7f, b'E', b'L', b'F', 2, 1];
    head.resize(18, 0);
    head.extend(machine.to_le_bytes());
    head
}

fn put_backend(plugin: &std::path::Path) {
    std::fs::create_dir_all(plugin.join("bin")).unwrap();
    std::fs::write(plugin.join("bin/b"), program()).unwrap();
}

/// `more`: what else `plugin.json` has, starting with a comma.
fn zip_with(dir: &std::path::Path, name: &str, folder: &str, version: &str, more: &str) -> String {
    use std::io::Write;
    let path = dir.join(format!("{folder}-{version}.zip"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let plugin = format!(r#"{{"name": "{name}", "author": "x", "flags": []{more}}}"#);
    let package = format!(r#"{{"version": "{version}"}}"#);
    let main = String::new();
    for (file, text) in [
        ("plugin.json", plugin),
        ("package.json", package),
        ("main.py", main),
    ] {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(format!("{folder}/{file}"), options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    // a backend in Rust, if `more` names one
    zip.start_file(
        format!("{folder}/bin/b"),
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(&program()).unwrap();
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

/// The host's side of one operation: does everything the core asks for.
fn agree(mut core: Core, messages: usize) -> tokio::task::JoinHandle<(Core, Vec<Value>)> {
    tokio::spawn(async move {
        let mut asked = vec![];
        for _ in 0..messages {
            let msg = core.asked().await;
            let name = match msg["type"].as_str() {
                Some("stop") => core.name_of(&msg["pid"]),
                _ => msg["folder"].clone(),
            };
            core.done(&msg).await;
            asked.push(json!([msg["type"], name]));
        }
        (core, asked)
    })
}

#[tokio::test]
async fn installs_updates_and_uninstalls() {
    let mut core = Core::with_plugins("installer", &["Kept", "Off"]).await;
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
    let host = agree(core, 1);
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
    let (mut core, asked) = host.await.unwrap();
    assert_eq!(asked, [json!(["start", "new-one"])]);
    assert_eq!(core.folders(), ["kept", "new-one", "off"]);
    let origin = &core.settings()["drl_plugin_origins"]["New One"];
    assert_eq!(origin["version"], "1.0");
    assert_eq!(origin["source"], Value::Null);
    assert_eq!(origin["artifact"], zip);
    assert_eq!(origin["sha256"].as_str().unwrap().len(), 64);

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
    core.asks_nothing().await;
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
                std::fs::write(dir.join(file), "12345").unwrap();
            }
        }
    }
    #[cfg(unix)]
    {
        let big = core.dir.join("big");
        std::fs::write(&big, "x".repeat(99999)).unwrap();
        std::os::unix::fs::symlink(&big, core.dir.join("data/kept/link")).unwrap();
        page.route(38, "drl/plugin_data", json!(["Kept"])).await;
        let size = page.until_answer(38).await.1["result"].as_u64().unwrap();
        assert!((10..9999).contains(&size), "{size}");
        page.route(42, "drl/disk", json!([])).await;
        let disk = page.until_answer(42).await.1["result"].as_u64().unwrap();
        assert!((size..99999).contains(&disk), "{disk}");
        page.route(43, "drl/memory", json!([])).await;
        let memory = page.until_answer(43).await.1["result"].clone();
        assert!(
            memory["total"].is_u64() && memory["plugins"].is_object(),
            "{memory}"
        );
        std::fs::remove_file(core.dir.join("data/kept/link")).unwrap();
    }
    page.route(39, "drl/plugin_data", json!(["New One"])).await;
    assert_eq!(page.until_answer(39).await.1["result"], Value::Null);
    let host = agree(core, 1);
    page.route(40, "utilities/uninstall_plugin", json!(["Off", true]))
        .await;
    let (events, answer) = page.until_answer(40).await;
    assert_eq!(answer["result"], Value::Null);
    assert_eq!(events, [json!(["loader/unload_plugin", ["Off"]])]);
    page.route(41, "utilities/uninstall_plugin", json!(["Kept"]))
        .await;
    page.until_answer(41).await;
    let (core, asked) = host.await.unwrap();
    assert_eq!(asked, [json!(["stop", "Kept"])]);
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

    page.route(55, "drl/plugin_info", json!(["New One"])).await;
    let found = page.until_answer(55).await.1["result"].clone();
    assert_eq!(
        (&found["name"], &found["root"]),
        (&json!("New One"), &json!(false))
    );
    page.route(56, "drl/plugin_info", json!(["Nobody"])).await;
    assert_eq!(page.until_answer(56).await.1["result"], Value::Null);

    // looking into the files first: one is wrong, the other is installed as it was looked at
    let zip = zip_of(&core.dir, "Looked", "looked", "3.0");
    let path = zip.strip_prefix("file://").unwrap().to_owned();
    let bad = core.dir.join("bad.zip");
    std::fs::write(&bad, "<html>").unwrap();
    let bad = format!("file://{}", bad.display());
    let wanted = |name: &str, artifact: &str| json!({"name": name, "version": "3.0", "hash": "", "artifact": artifact});
    let asked = json!([[wanted("Looked", &zip), wanted("Bad", &bad)]]);
    page.route(70, "utilities/install_plugins", asked).await;
    let id = page.message().await["args"][0].clone();
    page.until_answer(70).await;
    page.route(71, "drl/check_install", json!([id])).await;
    let found = page.until_answer(71).await.1["result"].clone();
    assert_eq!(found[0]["name"], "Looked");
    assert_eq!(found[0]["installed"], Value::Null);
    assert_eq!(found[0]["checksum"], "missing");
    assert_eq!(found[1]["error"]["code"], "not_zip");
    std::fs::remove_file(path).unwrap(); // not read again
    let host = agree(core, 1);
    page.route(72, "utilities/confirm_plugin_install", json!([id]))
        .await;
    let answer = page.until_answer(72).await.1;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    let (core, _) = host.await.unwrap();
    assert_eq!(
        core.folders(),
        ["looked", "new-one"],
        "and no waiting files"
    );

    // looked at and cancelled
    let zip = zip_of(&core.dir, "Looked", "looked", "4.0");
    page.route(
        73,
        "utilities/install_plugin",
        json!([zip, "some file", "dev"]),
    )
    .await;
    let id = page.message().await["args"][2].clone();
    page.until_answer(73).await;
    page.route(74, "drl/check_install", json!([id])).await;
    let found = page.until_answer(74).await.1["result"][0].clone();
    assert_eq!(
        found["installed"],
        json!({"version": "3.0", "root": false, "updates": null}),
        "{found}"
    );
    assert_eq!(core.folders().len(), 3, "the waiting file");
    page.route(75, "utilities/cancel_plugin_install", json!([id]))
        .await;
    page.until_answer(75).await;
    assert_eq!(core.folders(), ["looked", "new-one"]);
    page.route(76, "drl/check_install", json!([id])).await;
    assert_eq!(page.until_answer(76).await.1["result"], Value::Null);

    // another plugin that unpacks into the folder of "Looked": the window names the one it replaces
    let zip = zip_of(&core.dir, "Other", "looked", "1.0");
    page.route(77, "utilities/install_plugin", json!([zip, "Other", "1.0"]))
        .await;
    let id = page.message().await["args"][2].clone();
    page.until_answer(77).await;
    page.route(78, "drl/check_install", json!([id])).await;
    let found = page.until_answer(78).await.1["result"][0].clone();
    assert_eq!(found["installed"], Value::Null, "{found}");
    assert_eq!(
        found["same_folder"],
        json!({"name": "Looked", "version": "3.0"})
    );
    page.route(79, "utilities/cancel_plugin_install", json!([id]))
        .await;
    page.until_answer(79).await;
    assert_eq!(core.folders(), ["looked", "new-one"]);

    // a plugin there that does not load is named all the same, and a folder with no plugin.json still warns
    let broken = core.dir.join("plugins/broken");
    std::fs::create_dir_all(&broken).unwrap();
    for (case, plugin, warned) in [
        (
            80,
            Some(r#"{"name": "Broken"}"#),
            json!({"name": "Broken", "version": null}),
        ),
        (82, None, json!({"name": null, "version": null})),
    ] {
        let _ = std::fs::remove_file(broken.join("plugin.json"));
        std::fs::write(broken.join("leftover"), "").unwrap();
        if let Some(plugin) = plugin {
            std::fs::write(broken.join("plugin.json"), plugin).unwrap();
        }
        let zip = zip_of(&core.dir, "Other", "broken", "1.0");
        page.route(
            case,
            "utilities/install_plugin",
            json!([zip, "Other", "1.0"]),
        )
        .await;
        let id = page.message().await["args"][2].clone();
        page.until_answer(case).await;
        page.route(case + 1, "drl/check_install", json!([id])).await;
        let found = page.until_answer(case + 1).await.1["result"][0].clone();
        assert_eq!(found["same_folder"], warned, "{found}");
        page.route(case + 100, "utilities/cancel_plugin_install", json!([id]))
            .await;
        page.until_answer(case + 100).await;
    }
    std::fs::remove_dir_all(&broken).unwrap();
    assert_eq!(core.folders(), ["looked", "new-one"]);

    // the yes to a file the window refused: each problem with its step, for the panel to say in its language
    let zip = zip_of(&core.dir, "Other", "other", "1.0");
    let wrong = "0".repeat(64);
    page.route(
        90,
        "utilities/install_plugin",
        json!([zip, "Other", "1.0", wrong]),
    )
    .await;
    let id = page.message().await["args"][2].clone();
    page.until_answer(90).await;
    page.route(91, "drl/check_install", json!([id])).await;
    let error = page.until_answer(91).await.1["result"][0]["error"].clone();
    assert_eq!(error["code"], "checksum", "{error}");
    page.route(92, "drl/confirm_install", json!([id, []])).await;
    let answer = page.until_answer(92).await.1;
    let problems = answer["error"]["message"].as_str().unwrap();
    let problems: Value = serde_json::from_str(problems).unwrap();
    assert_eq!(problems[0]["name"], "Other", "{problems}");
    assert_eq!(problems[0]["step"], "other", "{problems}");
    assert_eq!(core.folders(), ["looked", "new-one"]);

    // an unknown plugin and an unknown request
    page.route(60, "utilities/uninstall_plugin", json!(["Off"]))
        .await;
    assert_eq!(page.message().await["error"]["name"], "AssertionError");
    page.route(61, "utilities/confirm_plugin_install", json!(["1.2"]))
        .await;
    assert_eq!(page.message().await["error"]["name"], "KeyError");
}

#[tokio::test]
async fn old_utilities_with_named_arguments() {
    let core = Core::with_plugins("legacy", &["A"]).await;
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
        "POST /methods/get_setting HTTP/1.1\r\nHost: localhost\r\nX-Decky-Auth: x\r\nConnection: close\r\n\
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

#[tokio::test]
async fn files_of_plugins_and_nothing_else() {
    let core = Core::with_plugins("files", &["A"]).await;
    for (file, text) in [
        ("panel/static/index.js", "panel"),
        ("data/a/x y.txt", "0123456789"),
        ("plugins/a/dist/index.js", "a\r\nb\rc\n"),
        ("plugins/a/dist/assets/a.html", "<script>"),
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
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nX-Decky-Auth: x\r\nConnection: close\r\n{range}\r\n"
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
    // every way to a plugin's `assets` or `data` is sandboxed, so a page there cannot use the rescue page
    for (path, sandboxed) in [
        ("/plugins/A/assets/a.html", true),
        ("/plugins/A/dist/assets/a.html", true),
        ("/plugins/A/dist/x/..%2fassets/a.html", true),
        ("/plugins/A/dist/.//assets/a.html", true),
        ("/plugins/A/data/x%20y.txt", true),
        ("/plugins/A/dist/index.js", false),
    ] {
        let mut s = TcpStream::connect(core.addr).await.unwrap();
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        s.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 "), "{path}: {answer}");
        let csp = answer
            .to_lowercase()
            .contains("content-security-policy: sandbox\r\n");
        assert_eq!(csp, sandboxed, "{path}: {answer}");
    }
}

#[tokio::test]
async fn an_update_source_counts_once_the_user_agreed_to_it() {
    let core = Core::with_plugins("updates", &["Old"]).await;
    let mut page = core.frontend().await;
    let says = |url: &str| {
        let backend = backend();
        format!(r#", "decky_reloaded": {{{backend}, "updates": "{url}"}}"#)
    };
    let (first, other) = ("https://github.com/a/b", "https://github.com/c/d");
    // nobody was asked about a plugin that was here before
    put_backend(&core.dir.join("plugins/old"));
    let file = core.dir.join("plugins/old/plugin.json");
    let text = format!(
        r#"{{"name": "Old", "author": "x", "flags": []{}}}"#,
        says(first)
    );
    std::fs::write(file, text).unwrap();
    page.route(1, "drl/update_sources", json!([])).await;
    let sources = page.until_answer(1).await.1["result"].clone();
    assert_eq!(sources, json!({"Old": {"url": first, "agreed": true}}));

    // two updates in one window, one of them left out
    let new = zip_with(&core.dir, "New", "new", "1.0", &says(first));
    let old = zip_with(&core.dir, "Old", "old", "2.0", &says(other));
    let wanted = |name: &str, version: &str, artifact: &str| json!({"name": name, "version": version, "hash": "", "artifact": artifact, "source": "https://example.org/list.json"});
    let asked = json!([[wanted("Old", "2.0", &old), wanted("New", "1.0", &new)]]);
    page.route(2, "utilities/install_plugins", asked).await;
    let id = page.message().await["args"][0].clone();
    page.until_answer(2).await;
    page.route(3, "drl/check_install", json!([id])).await;
    let found = page.until_answer(3).await.1["result"].clone();
    assert_eq!(found[0]["updates"], other);
    assert_eq!(found[0]["installed"]["updates"], first);
    let host = agree(core, 1);
    page.route(4, "drl/confirm_install", json!([id, [0]])).await;
    let answer = page.until_answer(4).await.1;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    let (core, asked) = host.await.unwrap();
    assert_eq!(asked, [json!(["start", "new"])]);
    assert_eq!(
        core.settings()["drl_plugin_origins"]["New"]["updates"],
        first
    );

    // an update that confirms itself does not agree to another source, even when the window looked at it already
    let new = zip_with(&core.dir, "New", "new", "2.0", &says(other));
    let host = agree(core, 2);
    page.route(
        5,
        "utilities/install_plugin",
        json!([new, "New", "2.0", "", 2]),
    )
    .await;
    let id = page.message().await["args"][2].clone();
    page.until_answer(5).await;
    page.route(6, "drl/check_install", json!([id])).await;
    page.until_answer(6).await;
    page.route(8, "utilities/confirm_plugin_install", json!([id]))
        .await;
    page.until_answer(8).await;
    let (core, _) = host.await.unwrap();
    page.route(7, "drl/update_sources", json!([])).await;
    let sources = page.until_answer(7).await.1["result"].clone();
    assert_eq!(sources["New"], json!({"url": other, "agreed": false}));
    assert_eq!(
        core.settings()["drl_plugin_origins"]["New"]["updates"],
        first
    );
}

#[tokio::test]
async fn a_python_plugin_names_its_own_update_source() {
    let core = Core::with_plugins("python-updates", &["Py"]).await;
    let mut page = core.frontend().await;
    let file = core.dir.join("plugins/py/plugin.json");
    let text = r#"{"name": "Py", "author": "x", "flags": [], "decky_reloaded":
        {"updates": "https://github.com/a/b"}}"#;
    std::fs::write(file, text).unwrap();
    page.route(1, "drl/update_sources", json!([])).await;
    let sources = page.until_answer(1).await.1["result"].clone();
    assert_eq!(
        sources,
        json!({"Py": {"url": "https://github.com/a/b", "agreed": true}})
    );
}

#[tokio::test]
async fn a_plugin_cannot_make_its_own_update_root() {
    let core = Core::with_plugins("no-silent-root", &["Kept"]).await;
    let mut page = core.frontend().await;
    let rooted = r#", "flags": ["root"]"#;
    let zip = zip_with(&core.dir, "Kept", "kept", "2.0", rooted);
    let (_, answer) = page.install(10, json!([zip, "Kept", "2.0", "", 2])).await;
    let message = answer["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("wants to run as root"), "{answer}");
    let plugin = std::fs::read_to_string(core.dir.join("plugins/kept/plugin.json")).unwrap();
    assert!(!plugin.contains("root"), "{plugin}");
}

#[tokio::test]
async fn goes_back_to_the_kept_version_with_its_settings() {
    let core = Core::with_plugins("go-back", &["Kept"]).await;
    let mut page = core.frontend().await;
    let settings = core.dir.join("settings/kept/a.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, "of 1.0").unwrap();

    let zip = zip_of(&core.dir, "Kept", "kept", "2.0");
    let list = "https://list.example/plugins.json";
    let host = agree(core, 2);
    let (_, answer) = page
        .install(10, json!([zip, "Kept", "2.0", "", 2, list]))
        .await;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    let (core, asked) = host.await.unwrap();
    assert_eq!(asked, [json!(["stop", "Kept"]), json!(["start", "kept"])]);
    assert_eq!(
        core.settings()["drl_plugin_origins"]["Kept"]["source"],
        list
    );
    std::fs::write(&settings, "of 2.0").unwrap();
    page.route(12, "drl/previous_versions", json!([])).await;
    assert_eq!(
        page.until_answer(12).await.1["result"],
        json!({"Kept": "1.0"})
    );

    let host = agree(core, 2);
    page.route(13, "drl/go_back", json!(["Kept"])).await;
    let (_, answer) = page.until_answer(13).await;
    assert_eq!(answer["result"], "1.0", "{answer}");
    let (core, asked) = host.await.unwrap();
    assert_eq!(asked, [json!(["stop", "Kept"]), json!(["start", "kept"])]);
    let package = std::fs::read_to_string(core.dir.join("plugins/kept/package.json")).unwrap();
    assert!(package.contains("1.0"), "{package}");
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), "of 1.0");
    assert_eq!(core.settings()["skippedUpdates"], json!({"Kept": "2.0"}));
    // where 1.0 came from is not known, as before the update
    assert_eq!(core.settings()["drl_plugin_origins"], json!({}));
    page.route(14, "drl/previous_versions", json!([])).await;
    assert_eq!(page.until_answer(14).await.1["result"], json!({}));
    page.route(15, "drl/go_back", json!(["Kept"])).await;
    assert!(page.until_answer(15).await.1["error"].is_object());
    assert_eq!(core.folders(), ["kept"]);
}

/// Many plugins update themselves from a file they downloaded: a backup must not ask for that file at the old address.
#[tokio::test]
async fn an_update_from_a_file_keeps_the_address_but_not_as_its_own() {
    let core = Core::with_plugins("other-file", &["Kept"]).await;
    let mut page = core.frontend().await;
    let artifact = "https://example.org/kept-1.0.zip";
    let mut settings = core.settings();
    settings["drl_plugin_origins"] = json!({"Kept": {"artifact": artifact, "source": null}});
    std::fs::write(core.dir.join("settings/loader.json"), settings.to_string()).unwrap();
    let zip = zip_of(&core.dir, "Kept", "kept", "2.0");
    let host = agree(core, 2);
    let (_, answer) = page.install(10, json!([zip, "Kept", "2.0", "", 2])).await;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    let (core, _) = host.await.unwrap();
    let origin = &core.settings()["drl_plugin_origins"]["Kept"];
    assert_eq!(origin["artifact"], artifact);
    assert_eq!(origin["version"], "2.0");
    assert_eq!(origin["other_file"], true);
}

/// As on a disk so full that no folder can be made.
#[tokio::test]
async fn a_plugin_is_uninstalled_also_without_room_to_move_it() {
    let core = Core::with_plugins("no-room", &["Kept"]).await;
    let mut page = core.frontend().await;
    std::fs::create_dir(core.dir.join("plugins/.drl-install-0")).unwrap();
    let host = agree(core, 1);
    page.route(1, "utilities/uninstall_plugin", json!(["Kept", true]))
        .await;
    let answer = page.until_answer(1).await.1;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    let (core, asked) = host.await.unwrap();
    assert_eq!(asked, [json!(["stop", "Kept"])]);
    assert!(core.folders().is_empty(), "{:?}", core.folders());
}

/// Its row and its process would stay until the loader starts again.
#[tokio::test]
async fn a_plugin_deleted_or_damaged_by_hand_can_be_uninstalled() {
    let core = Core::with_plugins("by-hand", &["Gone", "Broken", "Replaced"]).await;
    let mut page = core.frontend().await;
    let plugins = core.dir.join("plugins");
    let data = core.dir.join("settings/gone");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("a.json"), "1").unwrap();
    std::fs::remove_dir_all(plugins.join("gone")).unwrap();
    std::fs::write(plugins.join("broken/plugin.json"), "{").unwrap();
    let other = r#"{"name": "Other", "author": "x", "flags": []}"#;
    std::fs::write(plugins.join("replaced/plugin.json"), other).unwrap();
    let mut settings = core.settings();
    settings["pluginOrder"] = json!(["Gone", "Other", "Broken", "Replaced"]);
    std::fs::write(core.dir.join("settings/loader.json"), settings.to_string()).unwrap();
    let host = agree(core, 3);
    for (id, name) in [(1, "Gone"), (2, "Broken"), (3, "Replaced")] {
        page.route(id, "utilities/uninstall_plugin", json!([name, true]))
            .await;
        let answer = page.until_answer(id).await.1;
        assert_eq!(answer["result"], Value::Null, "{answer}");
        assert!(answer["error"].is_null(), "{answer}");
    }
    let (core, asked) = host.await.unwrap();
    let stopped = ["Gone", "Broken", "Replaced"].map(|name| json!(["stop", name]));
    assert_eq!(asked, stopped);
    assert_eq!(core.folders(), ["replaced"]);
    assert_eq!(core.settings()["pluginOrder"], json!(["Other"]));
    assert!(!data.exists());
    assert_eq!(page.plugins(4).await, json!([]));
}

#[tokio::test]
async fn fields_the_loader_does_not_know_change_nothing() {
    let core = Core::with_plugins("unknown-fields", &["Kept"]).await;
    let mut page = core.frontend().await;
    let mine = format!("drl-test-{}", std::process::id());
    let more = format!(
        r#", "decky_reloaded": {{{}, "permissions": ["network"], "resources": ["tdp"], "min_version": "99",
            "arch": ["arm"], "cleanup": ["~/.config/{mine}"]}}"#,
        backend()
    );
    let zip = zip_with(&core.dir, "New", "new", "1.0", &more);
    page.route(1, "utilities/install_plugin", json!([zip, "New", "1.0"]))
        .await;
    let id = page.message().await["args"][2].clone();
    page.until_answer(1).await;
    page.route(2, "drl/check_install", json!([id])).await;
    let found = page.until_answer(2).await.1["result"][0].clone();
    assert_eq!(found["fits"], true, "{found}");
    assert_eq!(found["arch"], json!([std::env::consts::ARCH]));
    for field in ["permissions", "resources", "min_version", "cleanup"] {
        assert!(found.get(field).is_none(), "{field}: {found}");
    }
    let host = agree(core, 1);
    page.route(3, "drl/confirm_install", json!([id, []])).await;
    let answer = page.until_answer(3).await.1;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    let (core, asked) = host.await.unwrap();
    assert_eq!(asked, [json!(["start", "new"])]);

    // the loader deletes nothing outside its own folders
    let home = core.dir.parent().unwrap(); // the loader's folder is ~/homebrew
    let elsewhere = home.join(".config").join(&mine);
    std::fs::create_dir_all(&elsewhere).unwrap();
    let host = agree(core, 1);
    page.route(4, "utilities/uninstall_plugin", json!(["New", true]))
        .await;
    assert_eq!(page.until_answer(4).await.1["result"], Value::Null);
    let (core, _) = host.await.unwrap();
    assert_eq!(core.folders(), ["kept"]);
    let stayed = elsewhere.is_dir();
    let _ = std::fs::remove_dir_all(&elsewhere);
    assert!(stayed);
}

#[tokio::test]
async fn backends_get_no_events_of_deckyreloaded() {
    let mut core = Core::start("games").await;
    let mut front = core.frontend().await;
    let rust = core.rust_plugin("A", 1).await;
    let python = core.plugin("P", 2).await;
    front.route(1, "drl/game", json!([730, true])).await;
    // not in 1.0 (docs/design/events.md)
    assert!(front.message().await["error"].is_object());
    for plugin in [rust, python] {
        let told = timeout(Duration::from_millis(300), plugin.listener.accept()).await;
        assert!(told.is_err(), "a plugin was told");
    }
}

/// The rescue page with `request` sent as it is: its whole answer.
async fn rescue(core: SocketAddr, method: &str, more: &str, body: &str) -> String {
    let port = core.port();
    let mut s = TcpStream::connect(core).await.unwrap();
    let request = format!(
        "{method} /rescue{more} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).await.unwrap();
    answer
}

/// docs/design/rescue.md: the same as the panel's switches, without Steam.
#[tokio::test]
async fn the_rescue_page_turns_plugins_off_and_on() {
    let mut core = Core::with_plugins("rescue", &["A", "<b>"]).await;
    core.manager.safe_mode.allow(core.dir.clone(), false);
    let addr = core.addr;
    let post = |body: &'static str| tokio::spawn(rescue(addr, "POST", "", body));
    let page = rescue(addr, "GET", "", "").await;
    assert!(
        page.contains("&lt;b&gt;") && !page.contains("<b>"),
        "{page}"
    );
    assert!(page.contains("<html lang=\"en-US\" dir=\"ltr\">"), "{page}");

    let answer = post("do=off&plugin=A");
    let stop = core.asked_to_stop("A").await;
    core.done(&stop).await;
    assert!(
        answer
            .await
            .unwrap()
            .contains("location: /rescue?done=off\r\n")
    );
    assert_eq!(core.disabled(), json!(["A"]));
    let page = rescue(addr, "GET", "?done=off", "").await;
    assert!(page.contains("class=\"result done\""), "{page}");
    let switch = |on, name| format!("aria-checked=\"{on}\" aria-label=\"{name}\"");
    assert!(
        page.contains(&switch(false, "A")) && page.contains(&switch(true, "&lt;b&gt;")),
        "{page}"
    );
    let answer = post("do=on&plugin=A");
    let start = core.asked_to_start("A").await;
    core.done(&start).await;
    assert!(answer.await.unwrap().contains("?done=on\r\n"));
    assert_eq!(core.disabled(), json!([]));
    let answer = post("do=off&plugin=nobody").await.unwrap();
    assert!(answer.contains("?failed=failed\r\n"), "{answer}");

    let answer = post("do=all_off");
    for _ in 0..2 {
        let stop = core.asked().await;
        assert_eq!(stop["type"], "stop");
        core.done(&stop).await;
    }
    assert!(answer.await.unwrap().contains("?done=all_off\r\n"));
    let answer = post("do=all_on");
    for _ in 0..2 {
        let start = core.asked().await;
        assert_eq!(start["type"], "start");
        core.done(&start).await;
    }
    assert!(answer.await.unwrap().contains("?done=all_on\r\n"));
    assert_eq!(core.disabled(), json!([]));

    let answer = post("do=safe_on");
    for _ in 0..2 {
        let stop = core.asked().await;
        core.done(&stop).await;
    }
    assert!(answer.await.unwrap().contains("?done=safe_on\r\n"));
    let mode = core
        .manager
        .call("drl/safe_mode", &[])
        .unwrap()
        .ok()
        .unwrap();
    assert_eq!(mode, json!({"reason": "user", "plugin": null}));
    let page = rescue(addr, "GET", "", "").await;
    assert!(
        page.contains("You turned on safe mode on the rescue page"),
        "{page}"
    );
    let answer = post("do=safe_off");
    for _ in 0..2 {
        let start = core.asked().await;
        core.done(&start).await;
    }
    assert!(answer.await.unwrap().contains("?done=safe_off\r\n"));
    assert_eq!(
        core.manager
            .call("drl/safe_mode", &[])
            .unwrap()
            .ok()
            .unwrap(),
        Value::Null
    );

    std::fs::create_dir_all(core.dir.join("logs")).unwrap();
    let answer = post("do=report").await.unwrap();
    assert!(answer.contains("?done=report\r\n"), "{answer}");
    let failed = rescue(addr, "GET", "?failed=report", "").await;
    assert!(failed.contains("Could not save the report"), "{failed}");
    let page = rescue(addr, "GET", "?done=report", "").await;
    assert!(
        page.contains(&format!("{}/logs/report-", core.dir.display())),
        "{page}"
    );
    let names = std::fs::read_dir(core.dir.join("logs")).unwrap().flatten();
    let reports: Vec<_> = names
        .filter(|e| e.file_name().to_string_lossy().starts_with("report-"))
        .collect();
    assert_eq!(reports.len(), 1);
    let saved = std::fs::read_to_string(reports[0].path()).unwrap();
    assert!(saved.contains("\nSafe mode: off\n"), "{saved}");

    // in the browser's language, English where a text is missing; never a path from the request
    let locales = core.dir.join("panel/locales");
    std::fs::create_dir_all(&locales).unwrap();
    std::fs::write(
        locales.join("pl-PL.json"),
        r#"{"Rescue": {"title": "Ratunek"}}"#,
    )
    .unwrap();
    let polish = |asked: &'static str| async move {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "GET /rescue HTTP/1.1\r\nHost: localhost:{}\r\nAccept-Language: {asked}\r\nConnection: close\r\n\r\n",
            addr.port()
        );
        s.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        answer
    };
    let page = polish("pl,en;q=0.5").await;
    assert!(
        page.contains("lang=\"pl-PL\"") && page.contains("<h1>Ratunek</h1>"),
        "{page}"
    );
    assert!(page.contains("Turn off"), "{page}");
    let page = polish("../../panel/locales/pl-PL").await;
    assert!(page.contains("lang=\"en-US\""), "{page}");
}

/// docs/design/lazy-start.md: no process until the first call, and calls keep their order.
#[tokio::test]
async fn a_backend_starts_at_its_first_call_when_the_plugin_asks() {
    let mut core = Core::with_plugins("lazy", &["A"]).await;
    let file = core.dir.join("plugins/a/plugin.json");
    let lazy = r#"{"name": "A", "author": "x", "flags": [], "decky_reloaded": {"start": "on_first_call"}}"#;
    std::fs::write(file, lazy).unwrap();
    let mut page = core.frontend().await;

    page.route(1, "loader/reload_plugin", json!(["A"])).await;
    let stop = core.asked_to_stop("A").await;
    core.done(&stop).await;
    core.asks_nothing().await;
    page.route(6, "drl/plugin_states", json!([])).await;
    loop {
        let reply = page.message().await;
        if reply["id"] == 6 {
            assert_eq!(reply["result"], json!({"A": {"state": "waiting"}}));
            break;
        }
    }

    page.call(2, json!(["A", "first"])).await;
    page.call(3, json!(["A", "second"])).await;
    let start = core.asked_to_start("A").await;
    let plugin = tokio::spawn(Plugin::listen(core.dir.join("plugin-1002")));
    core.done(&start).await;
    let mut plugin = plugin.await.unwrap();
    assert!(plugin.line().await.contains("\"first\""));
    assert!(plugin.line().await.contains("\"second\""));

    // one never called starts to be uninstalled, so `_uninstall` runs
    page.route(4, "loader/reload_plugin", json!(["A"])).await;
    let stop = core.asked_to_stop("A").await;
    core.done(&stop).await;
    page.route(5, "utilities/uninstall_plugin", json!(["A"]))
        .await;
    let start = core.asked_to_start("A").await;
    core.done(&start).await;
    // it listens only once it has loaded, as a real one does
    tokio::time::sleep(Duration::from_millis(300)).await;
    let listener = UnixListener::bind(core.dir.join("plugin-1003")).unwrap();
    let told = timeout(Duration::from_secs(5), async {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let line = BufReader::new(read).lines().next_line().await.unwrap();
            if line.is_some_and(|line| line.contains("\"uninstall\"")) {
                write.write_all(b"{}\n").await.unwrap();
                break;
            }
        }
    });
    told.await.expect("it was not told to run `_uninstall`");
    let stop = core.asked_to_stop("A").await;
    core.done(&stop).await;
}
