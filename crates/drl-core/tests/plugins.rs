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
    _channel_read: OwnedReadHalf,
}

impl Core {
    async fn start(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("drl-plugins-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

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

        let routes = drl_core::routes::Routes::new(None);
        let (listener, path) = drl_core::host::bind(&dir).unwrap();
        tokio::spawn(drl_core::host::serve(
            listener,
            routes.plugins(),
            routes.processes(),
            None,
        ));
        let core = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = core.local_addr().unwrap();
        tokio::spawn(drl_core::serve_with(core, backend_addr, routes));
        let (read, channel) = UnixStream::connect(path).await.unwrap().into_split();
        Self {
            addr,
            dir,
            channel,
            _channel_read: read,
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
        s.write_all(b"GET /ws?auth=x HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n")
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

struct Frontend(WebSocketStream<TcpStream>);

impl Frontend {
    async fn send(&mut self, text: &str) {
        self.0.send(Message::text(text)).await.unwrap();
    }

    async fn call(&mut self, id: i64, args: Value) {
        self.send(
            &json!({"type": 0, "id": id, "route": "loader/call_plugin_method", "args": args})
                .to_string(),
        )
        .await;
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
