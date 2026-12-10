//! Updates of the loader (docs/design/installer.md, "Loader updates") against a local server in place of GitHub and
//! scripts in place of systemd. The "loader" answers unless its file says `broken`.
#![cfg(unix)]

use std::collections::HashMap;
use std::io::Write;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use drl_core::updater::{Place, watch};
use futures_util::{SinkExt, StreamExt};
use graviola::hashing::{Hash, Sha256};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

const UNIT: &str = "[Service]\nExecStart=x\nEnvironment=UNPRIVILEGED_PATH=${HOMEBREW_FOLDER}\n";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

async fn read_head(s: &mut TcpStream) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(s.read_u8().await.unwrap());
    }
    String::from_utf8(head).unwrap()
}

/// Answers every request with what `body` has for its path, else 404.
async fn serve(body: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let head = read_head(&mut s).await;
            let found = body(head.split(' ').nth(1).unwrap());
            let status = match found {
                Some(_) => "200 OK",
                None => "404 Not Found",
            };
            let data = found.unwrap_or_default();
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                data.len()
            );
            let _ = s.write_all(&[head.into_bytes(), data].concat()).await;
        }
    });
    addr
}

struct Loader {
    dir: PathBuf,
    github: Files,
    /// Of the server in place of GitHub.
    server: String,
    front: WebSocketStream<TcpStream>,
    calls: i64,
    /// Keeps the channel open.
    _backend: UnixStream,
}

impl Loader {
    /// Version v1 is installed.
    async fn start(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("drl-updates-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("etc")).unwrap();
        for (name, text) in [
            ("drl-core", "core v1"),
            ("PluginLoader", "loader v1"),
            (".loader.version", "v1"),
            ("etc/decky-reloaded.service", "unit v1"),
        ] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        for name in ["systemctl", "systemd-run"] {
            let log = dir.join(format!("{name}.log"));
            let script = format!(
                "#!/bin/sh
[ \"$1\" = is-failed ] && exit 1
printf '%s\n' \"$@\" >> {}
",
                log.display()
            );
            std::fs::write(dir.join(name), script).unwrap();
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(dir.join(name), mode).unwrap();
        }
        let github = Files::default();
        let files = github.clone();
        let server = serve(move |path| files.lock().unwrap().get(path).cloned()).await;
        let program = dir.join("PluginLoader");
        let loader = serve(move |path| {
            let works = std::fs::read(&program).is_ok_and(|text| text != b"broken");
            (works && path == "/auth/token").then(Vec::new)
        })
        .await;

        let server = format!("http://{server}");
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let place = Place {
            dir: dir.clone(),
            unit: dir.join("etc/decky-reloaded.service"),
            homebrew: "/home/x/homebrew".into(),
            keep_unit: false,
            systemctl: path("systemctl"),
            systemd_run: path("systemd-run"),
            address: loader.to_string(),
            api: server.clone(),
            raw: format!("{server}/raw"),
            nightly: format!("{server}/nightly"),
            steady: 2,
            patience: 3,
        };
        let routes = drl_core::routes::Routes::new(Some(dir.clone())).with_updates(Some(place));
        let (listener, socket) = drl_core::host::bind(&dir).unwrap();
        tokio::spawn(drl_core::host::serve(listener, routes.manager()));
        let core = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = core.local_addr().unwrap();
        let backend = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_addr = backend.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = backend.accept().await.unwrap();
            read_head(&mut s).await;
            let accept = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n";
            s.write_all(accept).await.unwrap();
            std::future::pending::<()>().await;
        });
        tokio::spawn(drl_core::serve_with(core, backend_addr, routes));
        let mut backend = UnixStream::connect(socket).await.unwrap();
        let hello = json!({"type": "hello", "protocol": 2, "token": "t", "user_agent": "DeckyReloaded/v1 (x)",
            "version": "v1", "repo": "o/r", "branch": "main", "pr": ""});
        let hello = format!("{hello}\n");
        backend.write_all(hello.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;

        let mut s = TcpStream::connect(addr).await.unwrap();
        let upgrade = b"GET /ws?auth=t HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
        s.write_all(upgrade).await.unwrap();
        read_head(&mut s).await;
        Self {
            dir,
            github,
            server,
            front: WebSocketStream::from_raw_socket(s, Role::Client, None).await,
            calls: 0,
            _backend: backend,
        }
    }

    fn publish(&self, path: &str, data: impl Into<Vec<u8>>) {
        let mut files = self.github.lock().unwrap();
        files.insert(path.to_owned(), data.into());
    }

    /// Releases of these versions, the newest first; the files are those of the newest.
    fn release(&self, versions: &[&str], loader: &str) {
        let asset = |name: &str, text: &str| {
            let name = match cfg!(target_arch = "aarch64") {
                true => format!("{name}-arm64"),
                false => name.to_owned(),
            };
            self.publish(&format!("/files/{name}"), text);
            let hash: String = Sha256::hash(text.as_bytes())
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            json!({"name": name, "size": text.len(), "digest": format!("sha256:{hash}"),
                "browser_download_url": format!("{}/files/{name}", self.server)})
        };
        let assets = json!([asset("drl-core", "core v2"), asset("PluginLoader", loader)]);
        let releases = versions.iter().map(
            |tag| json!({"tag_name": tag, "prerelease": tag.contains("-pre"), "assets": assets}),
        );
        let releases: Value = releases.collect();
        self.publish("/repos/o/r/releases", releases.to_string());
        for tag in versions {
            let path = format!("/raw/o/r/{tag}/dist/decky-reloaded.service");
            self.publish(&path, UNIT);
        }
    }

    /// The answer, and the events before it.
    async fn call(&mut self, route: &str, args: Value) -> (Vec<Value>, Value) {
        self.calls += 1;
        let call = json!({"type": 0, "id": self.calls, "route": route, "args": args});
        let call = Message::text(call.to_string());
        self.front.send(call).await.unwrap();
        let mut events = vec![];
        loop {
            let next = timeout(Duration::from_secs(10), self.front.next()).await;
            let Ok(Some(Ok(Message::Text(text)))) = next else {
                panic!("{route}: {next:?}")
            };
            let msg: Value = serde_json::from_str(&text).unwrap();
            if msg["id"] == self.calls {
                return (events, msg);
            }
            events.push(json!([msg["event"], msg["args"]]));
        }
    }

    fn installed(&self) -> [String; 4] {
        self.read([
            "drl-core",
            "PluginLoader",
            "etc/decky-reloaded.service",
            ".loader.version",
        ])
    }

    fn read<const N: usize>(&self, names: [&str; N]) -> [String; N] {
        names.map(|name| std::fs::read_to_string(self.dir.join(name)).unwrap_or_default())
    }

    /// Does what `systemd-run` was asked to do.
    async fn watch(&self) {
        let [asked] = self.read(["systemd-run.log"]);
        let args: Vec<String> = asked.lines().map(str::to_owned).collect();
        let start = args.iter().position(|a| a == "--watch-update").unwrap();
        assert_eq!(Path::new(&args[start - 1]), self.dir.join("drl-core.prev"));
        watch(&args[start + 1..]).await.unwrap();
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const V1: [&str; 4] = ["core v1", "loader v1", "unit v1", "v1"];

async fn with_release(test: &str, loader: &str) -> Loader {
    let me = Loader::start(test).await;
    me.release(&["v2"], loader);
    me
}

#[tokio::test]
async fn installs_a_new_version_and_keeps_the_old_one() {
    let mut me = with_release("new", "loader v2").await;
    let (events, answer) = me.call("updater/check_for_updates", json!([])).await;
    assert_eq!(events, [json!(["loader/notify_updates", []])]);
    let info = &answer["result"];
    assert_eq!(info["current"], "v1", "{answer}");
    assert_eq!(info["remote"]["tag_name"], "v2");
    assert_eq!(info["gitPR"], Value::Null);
    assert_eq!(
        me.call("updater/get_version_info", json!([])).await.1["result"],
        *info
    );

    let (events, answer) = me.call("updater/do_update", json!([])).await;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    assert!(answer.get("error").is_none(), "{answer}");
    let last = &events[events.len() - 2..];
    let progress = "updater/update_download_percentage";
    assert_eq!(last[0], json!([progress, [100]]));
    assert_eq!(last[1], json!(["updater/finish_download", []]));
    let unit = UNIT.replace("${HOMEBREW_FOLDER}", "/home/x/homebrew");
    let v2 = ["core v2", "loader v2", &unit, "v2"];
    assert_eq!(me.installed(), v2);
    for (name, mode) in [("drl-core", 0o755), ("PluginLoader", 0o755)] {
        let file = std::fs::metadata(me.dir.join(name)).unwrap();
        assert_eq!(file.permissions().mode() & 0o777, mode, "{name}");
    }

    me.watch().await;
    assert_eq!(me.installed(), v2);
    let kept = [
        "drl-core.prev",
        "PluginLoader.prev",
        "decky-reloaded.service.prev",
        ".loader.version.prev",
    ];
    assert_eq!(me.read(kept), V1);
    let (_, answer) = me.call("drl/failed_update", json!([])).await;
    assert_eq!(answer["result"], Value::Null);
}

#[tokio::test]
async fn a_version_that_does_not_start_is_replaced_by_the_old_one() {
    let mut me = with_release("broken", "broken").await;
    me.call("updater/check_for_updates", json!([])).await;
    let (_, answer) = me.call("updater/do_update", json!([])).await;
    assert!(answer.get("error").is_none(), "{answer}");
    assert_eq!(me.installed()[1], "broken");

    me.watch().await;
    assert_eq!(me.installed(), V1);
    let [asked] = me.read(["systemctl.log"]);
    assert!(asked.ends_with("daemon-reload\nstart\ndecky-reloaded\n"));
    // said once
    for expected in [json!("v2"), Value::Null] {
        let (_, answer) = me.call("drl/failed_update", json!([])).await;
        assert_eq!(answer["result"], expected);
    }
}

#[tokio::test]
async fn goes_back_at_once_when_systemd_gives_up() {
    let me = with_release("given-up", "x").await;
    for (name, text) in [
        ("PluginLoader", "broken"),
        ("PluginLoader.prev", "loader v1"),
    ] {
        std::fs::write(me.dir.join(name), text).unwrap();
    }
    // `is-failed` succeeds
    std::fs::write(
        me.dir.join("systemctl"),
        "#!/bin/sh
exit 0
",
    )
    .unwrap();
    let path = |name: &str| me.dir.join(name).to_string_lossy().into_owned();
    let nobody = "127.0.0.1:1".to_owned();
    let args = [
        "v2".into(),
        path(""),
        path("etc/decky-reloaded.service"),
        path("systemctl"),
        nobody,
        "2".into(),
        "60".into(),
    ];
    let watching = timeout(Duration::from_secs(5), watch(&args)).await;
    watching.unwrap().unwrap();
    assert_eq!(me.installed(), V1);
}

#[tokio::test]
async fn a_failed_download_changes_nothing() {
    for what in ["PluginLoader", "drl-core", "unit"] {
        let mut me = with_release(&format!("failed-{what}"), "loader v2").await;
        me.call("updater/check_for_updates", json!([])).await;
        let (path, expected) = match what {
            "unit" => {
                let path = "/raw/o/r/v2/dist/decky-reloaded.service".to_owned();
                (path, "service file")
            }
            name => {
                let files = me.github.lock().unwrap();
                let path = files
                    .keys()
                    .find(|k| k.starts_with(&format!("/files/{name}")));
                (path.unwrap().clone(), "SHA-256")
            }
        };
        me.publish(&path, "something else");
        let (_, answer) = me.call("updater/do_update", json!([])).await;
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.contains(expected), "{message}");
        assert_eq!(me.installed(), V1);
        let left = std::fs::read_dir(&me.dir).unwrap().flatten();
        let left = left.map(|e| e.file_name().into_string().unwrap());
        let left: Vec<String> = left
            .filter(|n| n.ends_with(".new") || n.ends_with(".prev"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(me.read(["systemd-run.log", "systemctl.log"]), ["", ""]);
    }
}

#[tokio::test]
async fn prereleases_only_for_those_who_want_them() {
    let mut me = Loader::start("channel").await;
    me.release(&["v3-pre1", "v2", "nightly"], "x");
    for (branch, newest, count) in [(0, "v2", 1), (1, "v3-pre1", 2)] {
        std::fs::create_dir_all(me.dir.join("settings")).unwrap();
        let settings = json!({"branch": branch}).to_string();
        std::fs::write(me.dir.join("settings/loader.json"), settings).unwrap();
        let (_, answer) = me.call("updater/check_for_updates", json!([])).await;
        assert_eq!(answer["result"]["remote"]["tag_name"], newest, "{answer}");
        assert_eq!(answer["result"]["all"].as_array().unwrap().len(), count);
    }
}

#[tokio::test]
async fn installs_the_build_of_a_pull_request() {
    let mut me = Loader::start("testing").await;
    let pulls = json!([{"number": 7, "title": "Fix", "html_url": "u", "head": {"sha": COMMIT}}]);
    me.publish("/repos/o/r/pulls?state=open", pulls.to_string());
    let (_, answer) = me.call("updater/get_testing_versions", json!([])).await;
    let expected = json!([{"id": 7, "name": "Fix", "link": "u", "head_sha": COMMIT}]);
    assert_eq!(answer["result"], expected);

    let (arch, suffix) = match cfg!(target_arch = "aarch64") {
        true => ("arm64", "-arm64"),
        false => ("x86_64", ""),
    };
    let runs = json!({"workflow_runs": [
        {"id": 1, "name": "Builder (core)", "conclusion": "failure"},
        {"id": 2, "name": "Builder (core)", "conclusion": "success"},
        {"id": 3, "name": format!("Builder (Linux, {arch})"), "conclusion": "success"},
    ]});
    let path = format!("/repos/o/r/actions/runs?head_sha={COMMIT}");
    me.publish(&path, runs.to_string());
    for (run, id, name) in [(2, 20, "drl-core"), (3, 30, "PluginLoader")] {
        let artifacts = json!({"artifacts": [{"id": 1, "name": "other"},
            {"id": id, "name": format!("{name}{suffix}"), "size_in_bytes": 10}]});
        let path = format!("/repos/o/r/actions/runs/{run}/artifacts");
        me.publish(&path, artifacts.to_string());
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(name, options).unwrap();
        zip.write_all(format!("{name} of the pull request").as_bytes())
            .unwrap();
        let path = format!("/nightly/o/r/actions/artifacts/{id}.zip");
        me.publish(&path, zip.finish().unwrap().into_inner());
    }
    let path = format!("/raw/o/r/{COMMIT}/dist/decky-reloaded.service");
    me.publish(&path, UNIT);
    let route = "updater/download_testing_version";
    let (_, answer) = me.call(route, json!([7, "../x"])).await;
    assert_eq!(answer["error"]["message"], "\"../x\" is not a commit");
    let (_, answer) = me.call(route, json!([7, COMMIT])).await;
    assert!(answer.get("error").is_none(), "{answer}");
    let [core, loader, _, version] = me.installed();
    assert_eq!(core, "drl-core of the pull request");
    assert_eq!(loader, "PluginLoader of the pull request");
    assert_eq!(version, "PR-7");
}
