//! Updates of the loader (docs/design/installer.md, "Loader updates") against a local server in place of GitHub and
//! scripts in place of systemd. The "loader" answers unless its file says `broken`.
#![cfg(unix)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use drl_core::updater::{Place, watch};
use futures_util::{SinkExt, StreamExt};
use graviola::hashing::{Hash, Sha256};
use graviola::signing::eddsa::Ed25519SigningKey;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

const UNIT: &str = "[Service]\nExecStart=x\nEnvironment=UNPRIVILEGED_PATH=${HOMEBREW_FOLDER}\n";

/// Where scripts/pack.sh writes the version a build was made as, and what it writes.
fn packed_as(tag: &str) -> (String, String) {
    let version = tag.trim_start_matches('v');
    let path = format!("backend/decky_loader-{version}.dist-info/METADATA");
    (
        path,
        format!("Metadata-Version: 2.1\nName: decky_loader\nVersion: {version}\n"),
    )
}

/// A packed folder, as scripts/pack.sh makes it.
fn packed(files: &[(&str, &str)]) -> Vec<u8> {
    static NUMBER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let number = NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("drl-packed-{}-{number}", std::process::id()));
    std::fs::create_dir_all(dir.join("x")).unwrap();
    for (name, text) in files {
        std::fs::create_dir_all(dir.join("x").join(name).parent().unwrap()).unwrap();
        std::fs::write(dir.join("x").join(name), text).unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(dir.join("x").join(name), mode).unwrap();
    }
    let tar = std::process::Command::new("tar")
        .args(["-cz", "-C"])
        .arg(&dir)
        .arg("x")
        .output();
    std::fs::remove_dir_all(&dir).unwrap();
    tar.unwrap().stdout
}

const CPU: &str = match cfg!(target_arch = "aarch64") {
    true => "arm64",
    false => "x86_64",
};

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

async fn read_head(s: &mut TcpStream) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(s.read_u8().await.unwrap());
    }
    String::from_utf8(head).unwrap()
}

/// What the server answers with 403, as GitHub does over its limit.
const LIMIT: &[u8] = b"over the limit";

/// Answers every request with what `body` has for its path, else 404.
async fn serve(body: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let head = read_head(&mut s).await;
            let found = body(head.split(' ').nth(1).unwrap());
            let status = match found.as_deref() {
                Some(LIMIT) => "403 Forbidden",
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
    place: Place,
    /// Where the core answers.
    addr: SocketAddr,
    /// Signs releases; its public key is the place's release key.
    signer: Ed25519SigningKey,
    /// Keeps the channel open.
    _host: UnixStream,
}

fn hex(data: &[u8]) -> String {
    Sha256::hash(data)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn pem(signer: &Ed25519SigningKey) -> String {
    let mut der = [0; 64];
    let der = signer.public_key().to_spki_der(&mut der).unwrap();
    let base64 = data_encoding::BASE64.encode(der);
    format!("-----BEGIN PUBLIC KEY-----\n{base64}\n-----END PUBLIC KEY-----\n")
}

/// In place of Steam's browser, with one tab. The panel goes into it and never says by itself that it started.
#[derive(Clone)]
struct FakeSteam {
    /// What steam_state.js answers.
    state: Arc<Mutex<Value>>,
    /// The arguments message.js was called with.
    said: Arc<Mutex<Vec<String>>>,
    /// A game starts once the program was downloaded and Steam was asked for its state this many times more.
    game_after: Arc<Mutex<Option<u32>>>,
    downloads: Arc<AtomicU32>,
}

/// How long the panel has to start in these tests.
const STARTS_IN: Duration = Duration::from_millis(1200);

impl FakeSteam {
    fn new() -> Self {
        let state = json!({"started": true, "game_mode": true, "locked": false, "game": false, "language": "en"});
        Self {
            state: Arc::new(Mutex::new(state)),
            said: Arc::default(),
            game_after: Arc::default(),
            downloads: Arc::default(),
        }
    }

    fn downloads(&self) -> u32 {
        self.downloads.load(Ordering::Relaxed)
    }

    fn set(&self, key: &str, value: bool) {
        self.state.lock().unwrap()[key] = value.into();
    }

    fn said(&self) -> Vec<String> {
        self.said.lock().unwrap().clone()
    }

    async fn serve(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (me, at) = (self.clone(), address.clone());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let (me, at) = (me.clone(), at.clone());
                tokio::spawn(async move {
                    let mut start = [0; 9];
                    s.peek(&mut start).await.unwrap();
                    if &start == b"GET /json" {
                        read_head(&mut s).await;
                        let tabs = json!([{"title": "SharedJSContext", "id": "1",
                            "url": "https://steamloopback.host/routes/library", "webSocketDebuggerUrl": format!("ws://{at}/page")}]);
                        let tabs = tabs.to_string();
                        let head =
                            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", tabs.len());
                        s.write_all((head + &tabs).as_bytes()).await.unwrap();
                        return;
                    }
                    let mut page = tokio_tungstenite::accept_async(s).await.unwrap();
                    while let Some(Ok(Message::Text(text))) = page.next().await {
                        let asked: Value = serde_json::from_str(&text).unwrap();
                        let answer =
                            json!({"id": asked["id"], "result": {"result": me.answer(&asked)}});
                        page.send(Message::text(answer.to_string())).await.unwrap();
                    }
                });
            }
        });
        address
    }

    fn answer(&self, asked: &Value) -> Value {
        let code = asked["params"]["expression"].as_str().unwrap_or_default();
        if code.contains("GetUIMode") {
            if self.downloads() > 0 {
                let mut after = self.game_after.lock().unwrap();
                match *after {
                    Some(0) => {
                        *after = None;
                        self.set("game", true);
                    }
                    Some(more) => *after = Some(more - 1),
                    None => {}
                }
            }
            json!({"value": self.state.lock().unwrap().to_string()})
        } else if let Some((_, given)) = code.rsplit_once("\n)(") {
            self.said.lock().unwrap().push(given.to_owned());
            json!({"value": !given.starts_with("null")})
        } else {
            if code.contains("/frontend/index.js") {
                self.set("has_panel", true);
            }
            json!({})
        }
    }
}

impl Loader {
    /// Version v1 is installed.
    async fn start(test: &str) -> Self {
        Self::start_as(test, "v1", None).await
    }

    /// `steam`: the panel goes into it.
    async fn start_as(test: &str, version: &str, steam: Option<&FakeSteam>) -> Self {
        let dir = std::env::temp_dir().join(format!("drl-updates-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for folder in ["etc", "app-a", "opt/python-1"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        std::os::unix::fs::symlink("app-a", dir.join("app")).unwrap();
        for (name, text) in [
            ("app/drl-core", "core v1"),
            ("app/python", "python-1\n"),
            ("etc/decky-reloaded.service", "unit v1"),
        ] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        for name in ["systemctl", "systemd-run"] {
            let log = dir.join(format!("{name}.log"));
            let script = format!(
                "#!/bin/sh
case \"$1\" in is-failed|is-active) exit 1 ;; esac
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
        let steam_too = steam.cloned();
        let server = serve(move |path| {
            if let Some(steam) = steam_too.as_ref()
                && path.starts_with("/files/decky-reloaded-")
            {
                steam.downloads.fetch_add(1, Ordering::Relaxed);
            }
            files.lock().unwrap().get(path).cloned()
        })
        .await;
        let program = dir.join("app/drl-core");
        let starts = std::sync::atomic::AtomicUsize::new(0);
        let loader = serve(move |path| {
            let works = std::fs::read(&program).is_ok_and(|text| text != b"broken");
            let token = match std::fs::read(&program).is_ok_and(|text| text == b"crashes") {
                true => starts.fetch_add(1, Ordering::Relaxed).to_string(), // another start each time
                false => "token".into(),
            };
            (works && path == "/auth/token").then(|| token.into())
        })
        .await;

        let server = format!("http://{server}");
        let signer = Ed25519SigningKey::generate().unwrap();
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let place = Place {
            dir: dir.clone(),
            pythons: dir.join("opt"),
            unit: dir.join("etc/decky-reloaded.service"),
            homebrew: "/home/x/homebrew".into(),
            keep_unit: false,
            systemctl: path("systemctl"),
            systemd_run: path("systemd-run"),
            address: loader.to_string(),
            api: server.clone(),
            web: server.clone(),
            release_key: pem(&signer),
            steady: 2,
            patience: 3,
        };
        let mut routes =
            drl_core::routes::Routes::new(dir.clone()).with_updates(Some(place.clone()));
        if let Some(steam) = steam {
            routes = routes.with_steam(&steam.serve().await, STARTS_IN);
            routes.steam().keep_panel();
        }
        let (listener, socket) = drl_core::host::bind(&dir).unwrap();
        tokio::spawn(drl_core::host::serve(listener, routes.manager()));
        let core = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = core.local_addr().unwrap();
        tokio::spawn(drl_core::serve(core, routes));
        let mut host = UnixStream::connect(socket).await.unwrap();
        let hello = json!({"type": "hello", "protocol": 4, "token": "t", "user_agent": "DeckyReloaded/v1 (x)",
            "version": version, "decky": "v4.0.0", "repo": "o/r", "branch": "main", "pr": ""});
        let hello = format!("{hello}\n");
        host.write_all(hello.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;

        let mut s = TcpStream::connect(addr).await.unwrap();
        let upgrade = b"GET /ws?auth=t HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
        s.write_all(upgrade).await.unwrap();
        read_head(&mut s).await;
        Self {
            dir,
            github,
            server,
            front: WebSocketStream::from_raw_socket(s, Role::Client, None).await,
            calls: 0,
            place,
            addr,
            signer,
            _host: host,
        }
    }

    fn publish(&self, path: &str, data: impl Into<Vec<u8>>) {
        let mut files = self.github.lock().unwrap();
        files.insert(path.to_owned(), data.into());
    }

    /// `SHA256SUMS` of the published files, signed with `signer`.
    fn sign(&self, signer: &Ed25519SigningKey) {
        let files = self.github.lock().unwrap();
        let mut sums: Vec<String> = files
            .iter()
            .filter_map(|(path, data)| {
                Some(format!(
                    "{}  {}\n",
                    hex(data),
                    path.strip_prefix("/files/")?
                ))
            })
            .filter(|line| !line.contains("SHA256SUMS"))
            .collect();
        drop(files);
        sums.sort();
        let sums = sums.concat();
        self.publish("/files/SHA256SUMS.sig", signer.sign(sums.as_bytes()));
        self.publish("/files/SHA256SUMS", sums);
    }

    /// Releases of these versions, the newest first; the files are those of the newest, signed.
    /// `core`: its drl-core; `python`: the Python it needs.
    fn release(&self, versions: &[&str], core: &str, python: &str) {
        let asset = |name: &str, data: Vec<u8>| {
            let name = format!("{name}-{CPU}.tar.gz");
            let asset = json!({"name": name, "size": data.len(), "digest": format!("sha256:{}", hex(&data)),
                "browser_download_url": format!("{}/files/{name}", self.server)});
            self.publish(&format!("/files/{name}"), data);
            asset
        };
        let (meta, version) = packed_as(versions[0]);
        let app = [
            ("drl-core", core),
            ("python", python),
            ("decky-reloaded.service", UNIT),
            (&meta, &version),
        ];
        let of = |name: &str| json!({"name": name, "size": 100, "browser_download_url": format!("{}/files/{name}", self.server)});
        let assets = json!([
            of("decky-reloaded.sh"),
            of("decky-reloaded-riscv.tar.gz"),
            asset("decky-reloaded", packed(&app)),
            asset(python, packed(&[("python3.14", python)])),
            of("SHA256SUMS"),
            of("SHA256SUMS.sig"),
        ]);
        let releases = versions.iter().map(
            |tag| json!({"tag_name": tag, "draft": false, "prerelease": tag.contains("-pre"), "assets": assets}),
        );
        let releases: Value = releases.collect();
        self.publish("/repos/o/r/releases", releases.to_string());
        self.sign(&self.signer);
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

    fn installed(&self) -> [String; 3] {
        self.read(["app/drl-core", "app/python", "etc/decky-reloaded.service"])
    }

    /// Everything in the folders of the programs and the Pythons.
    fn left(&self) -> String {
        let mut names = vec![];
        for folder in ["", "opt"] {
            for entry in std::fs::read_dir(self.dir.join(folder)).unwrap().flatten() {
                names.push(entry.file_name().into_string().unwrap());
            }
        }
        names.retain(|n| {
            ["app", "pyth", "upda", "deck"]
                .iter()
                .any(|s| n.starts_with(s))
        });
        names.sort();
        names.join(" ")
    }

    fn read<const N: usize>(&self, names: [&str; N]) -> [String; N] {
        names.map(|name| std::fs::read_to_string(self.dir.join(name)).unwrap_or_default())
    }

    /// Does what `systemd-run` was asked to do.
    async fn watch(&self) {
        let [asked] = self.read(["systemd-run.log"]);
        let args: Vec<String> = asked.lines().map(str::to_owned).collect();
        let start = args.iter().rposition(|a| a == "--watch-update").unwrap();
        // the version before watches: the one `app` does not lead to
        let new = std::fs::read_link(self.dir.join("app")).unwrap();
        let old = if new == Path::new("app-a") {
            "app-b"
        } else {
            "app-a"
        };
        assert_eq!(
            Path::new(&args[start - 1]),
            self.dir.join(old).join("drl-core")
        );
        watch(&args[start + 1..]).await.unwrap();
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const V1: [&str; 3] = ["core v1", "python-1\n", "unit v1"];
const ONLY_V1: &str = "app app-a python-1";

async fn with_release(test: &str, core: &str, python: &str) -> Loader {
    let me = Loader::start(test).await;
    me.release(&["v2"], core, python);
    me
}

#[tokio::test]
async fn installs_a_new_version_and_keeps_the_old_one() {
    let mut me = with_release("new", "core v2", "python-2").await;
    let (events, answer) = me.call("updater/check_for_updates", json!([])).await;
    assert_eq!(events, [json!(["loader/notify_updates", []])]);
    let info = &answer["result"];
    assert_eq!(info["current"], "v1", "{answer}");
    assert_eq!(info["remote"]["tag_name"], "v2");
    assert_eq!(info["gitPR"], Value::Null);
    assert_eq!(
        me.call("drl/version_info", json!([])).await.1["result"],
        *info
    );
    let about = me.call("drl/about", json!([])).await.1["result"].clone();
    assert_eq!(about, json!({"version": "1"}));
    // the same for plugins, with Decky's version
    let mut for_plugins = info.clone();
    for_plugins["current"] = "v4.0.0".into();
    assert_eq!(
        me.call("updater/get_version_info", json!([])).await.1["result"],
        for_plugins
    );

    let (events, answer) = me.call("updater/do_update", json!([])).await;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    assert!(answer.get("error").is_none(), "{answer}");
    let last = &events[events.len() - 2..];
    let progress = "updater/update_download_percentage";
    assert_eq!(last[0], json!([progress, [100]]));
    assert_eq!(last[1], json!(["updater/finish_download", []]));
    let unit = UNIT.replace("${HOMEBREW_FOLDER}", "/home/x/homebrew");
    let v2 = ["core v2", "python-2", &unit];
    assert_eq!(me.installed(), v2);
    let core = std::fs::metadata(me.dir.join("app/drl-core")).unwrap();
    assert_eq!(core.permissions().mode() & 0o777, 0o755);
    // the old one stays until the new one works
    let both = "app app-a app-b decky-reloaded.service.prev python-1 python-2";
    assert_eq!(me.left(), both);

    me.watch().await;
    assert_eq!(me.installed(), v2);
    assert_eq!(me.left(), "app app-b python-2");
    let (_, answer) = me.call("drl/failed_update", json!([])).await;
    assert_eq!(answer["result"], Value::Null);
}

/// Most updates: the program is small, its Python is not.
#[tokio::test]
async fn downloads_python_only_when_it_is_another_one() {
    let mut me = with_release("same-python", "core v2", "python-1").await;
    let python = format!("/files/python-1-{CPU}.tar.gz");
    me.github.lock().unwrap().remove(&python);
    me.call("updater/check_for_updates", json!([])).await;
    let (_, answer) = me.call("updater/do_update", json!([])).await;
    assert!(answer.get("error").is_none(), "{answer}");
    assert_eq!(me.installed()[0], "core v2");
    me.watch().await;
    assert_eq!(me.left(), "app app-b python-1");
}

#[tokio::test]
async fn a_version_that_does_not_start_is_replaced_by_the_old_one() {
    let mut me = with_release("broken", "broken", "python-2").await;
    me.call("updater/check_for_updates", json!([])).await;
    let (_, answer) = me.call("updater/do_update", json!([])).await;
    assert!(answer.get("error").is_none(), "{answer}");
    assert_eq!(me.installed()[0], "broken");

    me.watch().await;
    assert_eq!(me.installed(), V1);
    assert_eq!(me.left(), ONLY_V1);
    let [asked] = me.read(["systemctl.log"]);
    assert!(asked.ends_with("daemon-reload\nstart\ndecky-reloaded\n"));
    // said once
    for expected in [json!("v2"), Value::Null] {
        let (_, answer) = me.call("drl/failed_update", json!([])).await;
        assert_eq!(answer["result"], expected);
    }
}

/// systemd has it back so soon that every question is answered.
#[tokio::test]
async fn a_version_that_crashes_again_and_again_is_replaced_too() {
    let mut me = with_release("crashes", "crashes", "python-2").await;
    me.update().await;
    assert_eq!(me.installed()[0], "crashes");
    me.watch().await;
    assert_eq!(me.installed(), V1);
}

/// The old program comes back and the service starts, whatever else fails.
#[tokio::test]
async fn starts_the_old_version_also_without_its_service_file() {
    let mut me = with_release("no-unit", "broken", "python-2").await;
    me.call("updater/check_for_updates", json!([])).await;
    me.call("updater/do_update", json!([])).await;
    let old = me.dir.join("decky-reloaded.service.prev");
    std::fs::remove_file(&old).unwrap();
    std::fs::create_dir(&old).unwrap();
    me.watch().await;
    assert_eq!(me.installed()[0], "core v1");
    let [asked, unit] = me.read(["systemctl.log", "etc/decky-reloaded.service"]);
    assert!(asked.ends_with("daemon-reload\nstart\ndecky-reloaded\n"));
    assert!(unit.starts_with("[Service]"));
}

#[tokio::test]
async fn a_version_is_on_trial_only_for_a_while() {
    let mut me = with_release("trial", "core v2", "python-1").await;
    assert!(!me.place.on_trial());
    me.call("updater/check_for_updates", json!([])).await;
    me.call("updater/do_update", json!([])).await;
    assert!(me.place.on_trial());
    let earlier = std::process::Command::new("touch")
        .args(["-d", "20 minutes ago"])
        .arg(me.dir.join("trial"))
        .status();
    assert!(earlier.unwrap().success());
    assert!(!me.place.on_trial());
}

/// The device is turned off before the watcher has decided: the version that ran can still be switched back to.
#[tokio::test]
async fn an_update_nobody_watched_leaves_the_way_back() {
    let mut me = with_release("unwatched", "broken", "python-2").await;
    me.can_switch_back();
    me.update().await;
    assert_eq!(me.installed()[0], "broken");
    assert!(me.place.on_trial());
    assert_eq!(me.previous(), "app-a");
    let answer = me.rescue("do=rollback").await;
    assert!(answer.contains("value=\"1\""), "{answer}"); // asks whether to switch
    // turned off a moment earlier, before the link changed: the version in use is not one to switch to
    me.can_switch_back();
    std::fs::write(me.dir.join("previous"), "app-b").unwrap();
    let answer = me.rescue("do=rollback").await;
    assert!(
        answer.contains("location: /rescue?failed=none\r\n"),
        "{answer}"
    );
}

/// The device is turned off, or the disk fails, while an old Python is deleted: half of it must not pass for a whole one.
#[tokio::test]
async fn half_a_deleted_python_is_never_taken_for_a_whole_one() {
    let mut me = with_release("half-python", "core v2", "python-2").await;
    let old = me.dir.join("opt/python-0");
    std::fs::create_dir_all(old.join("lib")).unwrap();
    std::fs::write(old.join("lib/a.py"), "a").unwrap();
    let mode = |dir: &Path, mode| {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(&old.join("lib"), 0o555);
    me.update().await;
    assert!(!old.exists());
    let half = me.dir.join("opt/python-0.removed");
    if half.exists() {
        mode(&half.join("lib"), 0o755); // root deletes it all the same
    }
    me.watch().await;
    assert_eq!(me.left(), "app app-b python-2");
}

#[tokio::test]
async fn goes_back_at_once_when_systemd_gives_up() {
    let me = Loader::start("given-up").await;
    std::fs::create_dir(me.dir.join("app-b")).unwrap();
    std::fs::write(me.dir.join("app-b/drl-core"), "broken").unwrap();
    std::fs::remove_file(me.dir.join("app")).unwrap();
    std::os::unix::fs::symlink("app-b", me.dir.join("app")).unwrap();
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
        path("opt"),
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
    for what in ["decky-reloaded", "python-2"] {
        let mut me = with_release(&format!("failed-{what}"), "core v2", "python-2").await;
        me.call("updater/check_for_updates", json!([])).await;
        let (path, expected) = (format!("/files/{what}-{CPU}.tar.gz"), "SHA-256");
        me.publish(&path, "something else");
        let (events, answer) = me.call("updater/do_update", json!([])).await;
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.contains(expected), "{message}");
        assert_eq!(events.last(), Some(&json!(["updater/update_failed", []])));
        assert_eq!(me.installed(), V1);
        assert_eq!(me.left(), ONLY_V1);
        assert_eq!(me.read(["systemd-run.log", "systemctl.log"]), ["", ""]);
    }
}

/// Packed wrong: it names a Python the release does not have.
#[tokio::test]
async fn a_version_without_its_python_changes_nothing() {
    let mut me = with_release("no-python", "core v2", "python-2").await;
    let (meta, version) = packed_as("v2");
    let app = [
        ("drl-core", "core v2"),
        ("python", "python-3"),
        ("decky-reloaded.service", UNIT),
        (&meta, &version),
    ];
    me.release(&["v2"], "core v2", "python-2");
    let name = format!("decky-reloaded-{CPU}.tar.gz");
    let app = packed(&app);
    let mut releases: Value =
        serde_json::from_slice(&me.github.lock().unwrap()["/repos/o/r/releases"]).unwrap();
    for asset in releases[0]["assets"].as_array_mut().unwrap() {
        if asset["name"] == name {
            asset["digest"] = format!("sha256:{}", hex(&app)).into();
        }
    }
    me.publish("/repos/o/r/releases", releases.to_string());
    me.publish(&format!("/files/{name}"), app);
    me.sign(&me.signer);
    me.call("updater/check_for_updates", json!([])).await;
    let (_, answer) = me.call("updater/do_update", json!([])).await;
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("python-3"), "{message}");
    assert_eq!(me.installed(), V1);
}

/// The signed checksums name no version: an old signed build offered under a newer tag is refused.
#[tokio::test]
async fn a_release_holds_the_version_of_its_tag() {
    let mut me = Loader::start("old-build").await;
    me.release(&["v2"], "core v2", "python-2");
    let releases =
        String::from_utf8(me.github.lock().unwrap()["/repos/o/r/releases"].clone()).unwrap();
    me.publish("/repos/o/r/releases", releases.replace("\"v2\"", "\"v3\""));
    me.call("updater/check_for_updates", json!([])).await;
    let (_, answer) = me.call("updater/do_update", json!([])).await;
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("release v3 holds version 2"), "{message}");
    assert_eq!(me.installed(), V1);
    assert_eq!(me.left(), ONLY_V1);
}

#[tokio::test]
async fn only_a_release_signed_with_the_release_key_is_taken() {
    for (test, expected) in [
        ("unsigned", "has no SHA256SUMS.sig"),
        ("other-key", "not signed with"),
    ] {
        let mut me = with_release(test, "core v2", "python-2").await;
        match test {
            "unsigned" => drop(me.github.lock().unwrap().remove("/files/SHA256SUMS.sig")),
            _ => me.sign(&Ed25519SigningKey::generate().unwrap()),
        }
        if test == "unsigned" {
            let mut releases: Value =
                serde_json::from_slice(&me.github.lock().unwrap()["/repos/o/r/releases"]).unwrap();
            let assets = releases[0]["assets"].as_array_mut().unwrap();
            assets.retain(|asset| asset["name"] != "SHA256SUMS.sig");
            me.publish("/repos/o/r/releases", releases.to_string());
        }
        me.call("updater/check_for_updates", json!([])).await;
        let (_, answer) = me.call("updater/do_update", json!([])).await;
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.contains(expected), "{message}");
        assert_eq!(me.installed(), V1);
        assert_eq!(me.left(), ONLY_V1);
    }
}

#[tokio::test]
async fn prereleases_only_for_those_who_want_them() {
    let mut me = Loader::start("channel").await;
    me.release(&["v3-pre1", "v2", "nightly"], "x", "python-1");
    // 2: Decky's nightly channel, which is stable here and becomes so in the settings
    for (branch, newest, count) in [(0, "v2", 1), (1, "v3-pre1", 2), (2, "v2", 1)] {
        std::fs::create_dir_all(me.dir.join("settings")).unwrap();
        let settings = json!({"branch": branch}).to_string();
        std::fs::write(me.dir.join("settings/loader.json"), settings).unwrap();
        let (_, answer) = me.call("updater/check_for_updates", json!([])).await;
        assert_eq!(answer["result"]["remote"]["tag_name"], newest, "{answer}");
        assert_eq!(answer["result"]["all"].as_array().unwrap().len(), count);
        assert_eq!(answer["result"]["older"], false, "{answer}");
    }
    let settings = std::fs::read_to_string(me.dir.join("settings/loader.json")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&settings).unwrap()["branch"],
        0
    );
}

#[tokio::test]
async fn the_highest_version_wins_not_the_last_published() {
    let mut me = Loader::start("highest").await;
    // GitHub lists the newest first: a fix for 1.0 published after the 1.1 beta
    me.release(
        &["v1.0.1", "v1.1.0-pre.2", "v1.1.0-pre.10", "v1.0.0"],
        "x",
        "python-1",
    );
    for (branch, newest) in [(0, "v1.0.1"), (1, "v1.1.0-pre.10")] {
        std::fs::create_dir_all(me.dir.join("settings")).unwrap();
        let settings = json!({"branch": branch}).to_string();
        std::fs::write(me.dir.join("settings/loader.json"), settings).unwrap();
        let (_, answer) = me.call("updater/check_for_updates", json!([])).await;
        assert_eq!(answer["result"]["remote"]["tag_name"], newest, "{answer}");
    }
}

#[tokio::test]
async fn before_the_first_stable_release_stable_offers_nothing_and_beta_the_newest() {
    let mut me = Loader::start("only-betas").await;
    me.release(&["v1.0.0-pre.2", "v1.0.0-pre.1"], "x", "python-1");
    for (branch, newest) in [(0, Value::Null), (1, json!("v1.0.0-pre.2"))] {
        std::fs::create_dir_all(me.dir.join("settings")).unwrap();
        let settings = json!({"branch": branch}).to_string();
        std::fs::write(me.dir.join("settings/loader.json"), settings).unwrap();
        let (_, answer) = me.call("updater/check_for_updates", json!([])).await;
        assert_eq!(answer["result"]["remote"]["tag_name"], newest, "{answer}");
        assert_eq!(answer["result"]["older"], false, "{answer}");
    }
}

/// What GitHub does not answer after a switch must not leave the other channel's version to be installed.
#[tokio::test]
async fn a_switch_of_the_channel_forgets_the_other_ones_version() {
    let mut me = Loader::start("switched").await;
    me.release(&["v3-pre1", "v2"], "x", "python-1");
    std::fs::create_dir_all(me.dir.join("settings")).unwrap();
    let channel = |me: &Loader, branch: i64| {
        let settings = json!({"branch": branch}).to_string();
        std::fs::write(me.dir.join("settings/loader.json"), settings).unwrap();
    };
    channel(&me, 1);
    me.call("updater/check_for_updates", json!([])).await;
    let releases = me.github.lock().unwrap().remove("/repos/o/r/releases");

    // the same channel: what is known stays
    let (events, answer) = me.call("updater/check_for_updates", json!([])).await;
    assert!(answer.get("error").is_some() && events.is_empty());
    let (_, info) = me.call("drl/version_info", json!([])).await;
    assert_eq!(info["result"]["remote"]["tag_name"], "v3-pre1");

    channel(&me, 0);
    let (events, answer) = me.call("updater/check_for_updates", json!([])).await;
    assert!(answer.get("error").is_some(), "{answer}");
    assert_eq!(events, [json!(["loader/notify_updates", []])]);
    let (_, info) = me.call("drl/version_info", json!([])).await;
    assert_eq!(info["result"]["remote"], Value::Null, "{info}");
    assert_eq!(info["result"]["all"], json!([]));
    let (_, answer) = me.call("updater/do_update", json!([])).await;
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("no new version is known"), "{message}");

    me.publish("/repos/o/r/releases", releases.unwrap());
    let (_, answer) = me.call("updater/check_for_updates", json!([])).await;
    assert_eq!(answer["result"]["remote"]["tag_name"], "v2", "{answer}");
}

/// The fields as GitHub's API names them (docs.github.com, "List releases"), and one that is not there.
#[tokio::test]
async fn a_release_without_a_size_is_an_error_not_a_size_of_nothing() {
    let mut me = Loader::start("fields").await;
    let mut releases = json!([{
        "url": "u", "assets_url": "u", "upload_url": "u", "html_url": "u", "id": 1, "node_id": "x", "author": {"login": "o"},
        "tag_name": "v2", "target_commitish": "main", "name": "Release v2", "draft": false, "prerelease": false,
        "created_at": "2026-12-24T10:00:00Z", "published_at": "2026-12-24T11:00:00Z", "body": null,
        "assets": [{"url": "u", "id": 2, "node_id": "x", "name": "SHA256SUMS", "label": null, "content_type": "x",
            "state": "uploaded", "size": 700, "digest": null, "download_count": 3, "browser_download_url": "u"}],
    }]);
    me.publish("/repos/o/r/releases", releases.to_string());
    let (_, answer) = me.call("updater/check_for_updates", json!([])).await;
    assert_eq!(answer["result"]["remote"], releases[0], "{answer}"); // the panel gets it as it is
    releases[0]["draft"] = true.into(); // which GitHub shows to those who may publish it
    me.publish("/repos/o/r/releases", releases.to_string());
    let (_, answer) = me.call("updater/check_for_updates", json!([])).await;
    assert_eq!(answer["result"]["remote"], Value::Null, "{answer}");
    let asset = releases[0]["assets"][0].as_object_mut().unwrap();
    asset.remove("size");
    me.publish("/repos/o/r/releases", releases.to_string());
    let (_, answer) = me.call("updater/check_for_updates", json!([])).await;
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("missing field `size`"), "{message}");
}

/// Decky's routes for them stay, with nothing to offer: such a build cannot be signed.
#[tokio::test]
async fn builds_of_pull_requests_are_refused() {
    let mut me = Loader::start("testing").await;
    let (_, answer) = me.call("updater/get_testing_versions", json!([])).await;
    assert_eq!(answer["result"], json!([]), "{answer}");
    let route = "updater/download_testing_version";
    let (_, answer) = me.call(route, json!([7, "0123abc"])).await;
    assert_eq!(answer["error"]["name"], "UpdateError", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("not signed"), "{message}");
    assert_eq!(me.installed(), V1);
}

/// Cancelling tells the panel about it on the connection that asked: this once waited for itself for ever.
#[tokio::test]
async fn the_connection_to_github_can_be_cancelled() {
    let mut me = Loader::start("github").await;
    let (mut events, answer) = me.call("drl/github_cancel", json!([])).await;
    assert_eq!(answer["result"], Value::Null, "{answer}");
    let (late, answer) = me.call("drl/github", json!([])).await;
    assert_eq!(answer["result"]["connected"], false, "{answer}");
    events.extend(late); // before or after the answer
    assert_eq!(events[0][0], "drl/github", "{events:?}");
    let (_, answer) = me.call("drl/github_disconnect", json!([])).await;
    assert_eq!(answer["result"], true, "{answer}");
    let (_, answer) = me.call("drl/github_releases", json!(["../x", null])).await;
    assert!(answer.get("error").is_some(), "{answer}");
}

impl Loader {
    /// Version v1 can switch back by itself (scripts/pack.sh puts the installer into a release).
    fn can_switch_back(&self) {
        std::fs::write(self.dir.join("app/decky-reloaded.sh"), "installer").unwrap();
    }

    fn previous(&self) -> String {
        std::fs::read_to_string(self.dir.join("previous")).unwrap_or_default()
    }

    async fn update(&mut self) {
        self.call("updater/check_for_updates", json!([])).await;
        let (_, answer) = self.call("updater/do_update", json!([])).await;
        assert!(answer.get("error").is_none(), "{answer}");
    }

    /// A form of the rescue page sent: the answer.
    async fn rescue(&self, body: &str) -> String {
        let port = self.addr.port();
        let mut s = TcpStream::connect(self.addr).await.unwrap();
        let request = format!(
            "POST /rescue HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://localhost:{port}\r\n\
             Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        s.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        answer
    }
}

/// docs/design/rescue.md, "Keeping the version before".
#[tokio::test]
async fn keeps_the_version_before_to_switch_back_to() {
    let mut me = with_release("kept", "core v2", "python-2").await;
    me.can_switch_back();
    me.update().await;
    me.watch().await;
    assert_eq!(me.installed()[0], "core v2");
    assert_eq!(me.left(), "app app-a app-b python-1 python-2");
    assert_eq!(me.previous(), "app-a");
    assert!(!me.place.on_trial()); // its starts count for safe mode

    // the kept one goes only when the next version is unpacked; that one cannot switch back, so nothing is kept after it
    me.release(&["v3"], "core v3", "python-3");
    me.github
        .lock()
        .unwrap()
        .remove(&format!("/files/decky-reloaded-{CPU}.tar.gz"));
    me.call("updater/check_for_updates", json!([])).await;
    let (_, answer) = me.call("updater/do_update", json!([])).await;
    assert!(answer.get("error").is_some(), "{answer}");
    assert_eq!(me.previous(), "app-a");
    assert_eq!(me.left(), "app app-a app-b python-1 python-2");
    me.release(&["v3"], "core v3", "python-3");
    me.update().await;
    assert_eq!(me.installed()[0], "core v3");
    assert_eq!(me.previous(), "app-b"); // the one that ran, until v3 has shown it does
    assert_eq!(
        me.left(),
        "app app-a app-b decky-reloaded.service.prev python-2 python-3"
    );
    me.watch().await;
    assert_eq!(me.left(), "app app-a python-3");
    assert_eq!(me.previous(), "");
}

#[tokio::test]
async fn a_failed_version_is_never_kept() {
    let mut me = with_release("not-kept", "broken", "python-2").await;
    me.can_switch_back();
    me.update().await;
    me.watch().await;
    assert_eq!(me.installed(), V1);
    assert_eq!(me.left(), ONLY_V1);
    assert_eq!(me.previous(), "");
}

#[tokio::test]
async fn the_rescue_page_switches_to_the_kept_version() {
    let mut me = with_release("switch", "core v2", "python-2").await;
    let answer = me.rescue("do=rollback").await;
    assert!(
        answer.contains("location: /rescue?failed=none\r\n"),
        "{answer}"
    );
    me.can_switch_back();
    std::fs::create_dir_all(me.dir.join("app/backend/decky_loader-1.dist-info")).unwrap();
    let meta = "Metadata-Version: 2.1\nName: decky_loader\nVersion: 1\n";
    std::fs::write(
        me.dir.join("app/backend/decky_loader-1.dist-info/METADATA"),
        meta,
    )
    .unwrap();
    me.update().await;
    me.watch().await;

    // asked first, and refused while anything else changes the versions
    let answer = me.rescue("do=rollback").await;
    assert!(
        answer.starts_with("HTTP/1.1 200 ") && answer.contains("value=\"1\""),
        "{answer}"
    );
    assert!(answer.contains("Switch to version 1"), "{answer}");
    let file = std::fs::File::create(me.dir.join(".slots.lock")).unwrap();
    let held = nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock).unwrap();
    let answer = me.rescue("do=rollback&sure=1").await;
    assert!(
        answer.contains("location: /rescue?failed=busy\r\n"),
        "{answer}"
    );
    drop(held);
    assert_eq!(me.read(["systemd-run.log"])[0].matches("rescue").count(), 0);

    let answer = me.rescue("do=rollback&sure=1").await;
    assert!(
        answer.contains("http-equiv=\"refresh\" content=\"20;url=/rescue\""),
        "{answer}"
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let [asked] = me.read(["systemd-run.log"]);
    let script = me.dir.join("app/decky-reloaded.sh");
    let expected = "--unit=decky-reloaded-rescue\n--description=DeckyReloaded rescue\n--setenv=DRL_INSTALLER_UPDATED=1\n";
    assert!(asked.contains(expected), "{asked}");
    assert!(
        asked.ends_with(&format!("/bin/bash\n{}\nrollback\n", script.display())),
        "{asked}"
    );

    let answer = me.rescue("do=decky").await;
    assert!(
        answer.contains("Remove DeckyReloaded") && answer.contains("value=\"1\""),
        "{answer}"
    );
    me.rescue("do=decky&sure=1").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(me.read(["systemd-run.log"])[0].ends_with("\nuninstall\n"));
}

/// What `decky-reloaded.sh state` says decides what the page says before going back.
#[tokio::test]
async fn the_rescue_page_says_why_decky_loader_could_not_start_again() {
    let me = Loader::start("why-not").await;
    let gone = "Decky Loader is not installed. If you go on";
    let old = me.dir.parent().unwrap().join("homebrew-reloaded"); // no obstacle: the installer renames it
    std::fs::create_dir_all(&old).unwrap();
    for (state, expected) in [
        ("drl=running\\ndecky=parked\\ncan_go_back=yes", None),
        (
            "decky=parked\\ncan_go_back=no\\nwhy_not=Its program is missing <a=b>",
            Some("Its program is missing &lt;a=b&gt;"),
        ),
        (
            "decky=none\\ncan_go_back=no\\nwhy_not=Decky Loader is not installed.",
            Some(gone),
        ),
        ("", Some(gone)), // an installer that does not know it: there is no homebrew-decky
    ] {
        let script = format!("[ \"$1\" = state ] && printf '{state}\\n'");
        std::fs::write(me.dir.join("app/decky-reloaded.sh"), script).unwrap();
        let answer = me.rescue("do=decky").await;
        assert!(answer.contains("value=\"1\""), "{answer}"); // going on is always possible
        // without Decky Loader the page says what happens: DeckyReloaded is removed
        let removes = expected == Some(gone);
        assert_eq!(
            answer.contains(">Remove DeckyReloaded<"),
            removes,
            "{answer}"
        );
        assert_eq!(answer.contains("name=\"remove\""), removes, "{answer}");
        assert_eq!(
            answer.contains("DeckyReloaded stops, and Decky Loader"),
            !removes,
            "{answer}"
        );
        let class = "<p class=\"result failed\">";
        match expected {
            Some(why) => assert!(answer.contains(&format!("{class}{why}")), "{answer}"),
            None => assert!(!answer.contains(class), "{answer}"),
        }
    }
    let _ = std::fs::remove_dir(old);
}

/// Version v1.0.0 with a panel that does not start, and `core` as v1.0.1.
async fn without_panel(test: &str, core: &str) -> (Loader, FakeSteam) {
    let steam = FakeSteam::new();
    let me = Loader::start_as(test, "v1.0.0", Some(&steam)).await;
    me.release(&["v1.0.1"], core, "python-1");
    (me, steam)
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..400 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("not in 20 s: {what}");
}

/// Long enough for a message or an update that must not come.
const NOTHING_IN: Duration = Duration::from_secs(3);

impl Loader {
    fn started_update(&self) -> bool {
        self.read(["systemd-run.log"])[0].contains("--watch-update\nv1.0.1\n")
    }

    fn place_is_free(&self) -> bool {
        let file = std::fs::File::create(self.dir.join(".slots.lock")).unwrap();
        nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock).is_ok()
    }

    fn tried(&self) -> String {
        self.read([".tried-for-steam"])[0].clone()
    }
}

#[tokio::test]
async fn a_panel_that_does_not_start_gets_the_newer_version() {
    let (me, steam) = without_panel("no-panel", "core v1.0.1").await;
    until("the update", || me.started_update()).await;
    assert_eq!(me.installed()[0], "core v1.0.1");
    assert_eq!(me.tried(), "v1.0.1\n");
    let said = steam.said();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("does not work with this Steam version yet"),
        "{said:?}"
    );
    assert!(said[0].contains("Version 1.0.1"), "{said:?}");
}

/// No version of the loader helps: nothing is looked for or put in.
#[tokio::test]
async fn a_steam_that_is_too_old_is_told_to_update() {
    let (mut me, steam) = without_panel("old-steam", "core v1.0.1").await;
    steam.set("old", true);
    until("the message", || !steam.said().is_empty()).await;
    tokio::time::sleep(NOTHING_IN).await;
    assert_eq!(me.installed(), V1);
    let (_, info) = me.call("drl/version_info", json!([])).await;
    assert_eq!(info["result"]["remote"], Value::Null, "{info}");
    let said = steam.said();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("too old for DeckyReloaded") && said[0].contains("Update Steam"),
        "{said:?}"
    );
}

/// It was put in once and did not help, or came back out.
#[tokio::test]
async fn a_version_is_put_in_by_itself_only_once() {
    let (me, steam) = without_panel("tried", "core v1.0.1").await;
    std::fs::write(me.dir.join(".tried-for-steam"), "v1.0.1\n").unwrap();
    until("the message", || !steam.said().is_empty()).await;
    tokio::time::sleep(NOTHING_IN).await;
    assert_eq!(me.installed(), V1);
    let said = steam.said();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("No fix is out yet"), "{said:?}");
}

#[tokio::test]
async fn an_update_that_fails_is_not_tried_again() {
    let (me, steam) = without_panel("fix-fails", "core v1.0.1").await;
    me.sign(&Ed25519SigningKey::generate().unwrap());
    until("both messages", || steam.said().len() == 2).await;
    tokio::time::sleep(NOTHING_IN).await;
    assert_eq!(me.installed(), V1);
    assert_eq!(me.tried(), "v1.0.1\n");
    let said = steam.said();
    assert_eq!(said.len(), 2, "{said:?}");
    // only changes the first one, if that is still open
    assert!(
        said[1].contains("could not look for a fix") && said[1].ends_with("true)"),
        "{said:?}"
    );
}

/// A full or read-only disk: without the note nothing is put in, and it is not tried again every few seconds.
#[tokio::test]
async fn without_a_note_of_the_attempt_there_is_none() {
    let (me, steam) = without_panel("no-note", "core v1.0.1").await;
    std::fs::create_dir(me.dir.join(".tried-for-steam")).unwrap();
    until("both messages", || steam.said().len() == 2).await;
    tokio::time::sleep(NOTHING_IN).await;
    assert_eq!(me.installed(), V1);
    assert_eq!(steam.said().len(), 2, "{:?}", steam.said());
}

#[tokio::test]
async fn nobody_goes_online_when_the_user_turned_updates_off() {
    let steam = FakeSteam::new();
    let mut me = Loader::start_as("checks-off", "v1.0.0", Some(&steam)).await;
    std::fs::create_dir_all(me.dir.join("settings")).unwrap();
    let off = json!({"updateAutoCheck": false}).to_string();
    std::fs::write(me.dir.join("settings/loader.json"), off).unwrap();
    me.release(&["v1.0.1"], "core v1.0.1", "python-1");
    until("the message", || !steam.said().is_empty()).await;
    tokio::time::sleep(NOTHING_IN).await;
    assert_eq!(me.installed(), V1);
    let (_, info) = me.call("drl/version_info", json!([])).await;
    assert_eq!(info["result"]["remote"], Value::Null, "{info}");
    let said = steam.said();
    assert!(
        said.len() == 1 && said[0].contains("is turned off"),
        "{said:?}"
    );
}

#[tokio::test]
async fn no_message_while_steam_starts_is_locked_or_in_desktop_mode() {
    for (key, value) in [("started", false), ("game_mode", false), ("locked", true)] {
        let (me, steam) = without_panel(&format!("not-due-{key}"), "core v1.0.1").await;
        steam.set(key, value);
        tokio::time::sleep(STARTS_IN + NOTHING_IN).await;
        assert_eq!(steam.said(), [""; 0], "{key}");
        assert_eq!(me.installed(), V1, "{key}");
        steam.set(key, !value);
        until("the message", || !steam.said().is_empty()).await;
    }
}

/// A slow disk: the panel still asks for its files.
#[tokio::test]
async fn no_message_while_the_panel_still_loads() {
    let (me, steam) = without_panel("loading", "core v1.0.1").await;
    let start = std::time::Instant::now();
    while start.elapsed() < STARTS_IN + NOTHING_IN {
        let mut s = TcpStream::connect(me.addr).await.unwrap();
        let request =
            b"GET /frontend/chunk.js HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
        s.write_all(request).await.unwrap();
        s.read_to_end(&mut vec![]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(steam.said(), [""; 0]);
    until("the message", || !steam.said().is_empty()).await;
}

#[tokio::test]
async fn a_running_game_is_not_disturbed_by_the_update() {
    let (me, steam) = without_panel("game", "core v1.0.1").await;
    steam.set("game", true);
    until("the message", || !steam.said().is_empty()).await;
    tokio::time::sleep(NOTHING_IN).await;
    assert_eq!(me.installed(), V1);
    assert_eq!(me.tried(), "");
    steam.set("game", false);
    until("the update", || me.started_update()).await;
}

/// The game starts while the files come, or while they are unpacked.
#[tokio::test]
async fn a_game_started_during_the_download_is_not_disturbed_either() {
    for after in [0, 1] {
        let (me, steam) = without_panel(&format!("game-{after}"), "core v1.0.1").await;
        *steam.game_after.lock().unwrap() = Some(after);
        std::fs::write(me.dir.join("previous"), "app-b").unwrap();
        until("the game", || steam.state.lock().unwrap()["game"] == true).await;
        tokio::time::sleep(NOTHING_IN).await;
        assert_eq!(me.installed(), V1, "{after}");
        // not even for a moment: the device may be turned off while it unpacks
        assert!(!me.dir.join(".tried-for-steam").exists(), "{after}");
        assert_eq!(steam.downloads(), 1, "{after}");
        // the version kept goes only when the new one is unpacked
        assert_eq!(me.previous() == "app-b", after == 0);
        assert!(me.place_is_free(), "{after}");
        steam.set("game", false);
        until("the update", || me.started_update()).await;
        assert_eq!(steam.said().len(), 1, "{:?}", steam.said());
    }
}

#[tokio::test]
async fn a_download_that_failed_is_tried_again_after_a_pause() {
    let (me, steam) = without_panel("offline", "core v1.0.1").await;
    let program = format!("/files/decky-reloaded-{CPU}.tar.gz");
    let data = me.github.lock().unwrap().remove(&program).unwrap();
    until("the download", || steam.downloads() == 1).await;
    tokio::time::sleep(NOTHING_IN).await;
    assert_eq!((steam.downloads(), me.tried().as_str()), (1, ""));
    me.publish(&program, data);
    until("the update", || me.started_update()).await;
    assert_eq!(me.tried(), "v1.0.1\n");
}

#[tokio::test]
async fn github_is_asked_again_when_it_did_not_answer() {
    let (me, steam) = without_panel("no-answer", "core v1.0.1").await;
    let releases = me.github.lock().unwrap().remove("/repos/o/r/releases");
    until("the message", || !steam.said().is_empty()).await;
    me.publish("/repos/o/r/releases", releases.unwrap());
    until("the update", || me.started_update()).await;
}

/// The user went back from a version, here to the stable one: it does not come again by itself.
#[tokio::test]
async fn a_version_the_user_left_is_not_put_in_by_itself() {
    let steam = FakeSteam::new();
    steam.set("started", false);
    let mut me = Loader::start_as("left", "v1.0.1", Some(&steam)).await;
    me.release(&["v1.0.0"], "core v1.0.0", "python-1");
    me.update().await;
    assert_eq!(me.tried(), "v1.0.1\n");

    let (me, steam) = without_panel("left-by-script", "core v1.0.1").await;
    // as decky-reloaded.sh writes it
    std::fs::write(me.dir.join(".tried-for-steam"), "1.0.1\n").unwrap();
    until("the message", || !steam.said().is_empty()).await;
    tokio::time::sleep(NOTHING_IN).await;
    assert_eq!(me.installed(), V1);
}

#[tokio::test]
async fn a_panel_that_starts_late_takes_the_message_away() {
    let (mut me, steam) = without_panel("late", "core v1.0.1").await;
    std::fs::write(me.dir.join(".tried-for-steam"), "v1.0.1\n").unwrap();
    until("the message", || !steam.said().is_empty()).await;
    me.call("drl/panel_ready", json!([true])).await;
    until("it is gone", || steam.said().len() == 2).await;
    assert_eq!(steam.said()[1], "null, false)");
}

#[tokio::test]
async fn a_panel_without_steams_menu_does_not_work_either() {
    let mut said = vec![];
    for in_menu in [true, false] {
        let (mut me, steam) = without_panel(&format!("menu-{in_menu}"), "core v1.0.1").await;
        until("the panel is in Steam", || {
            steam.state.lock().unwrap()["has_panel"] == true
        })
        .await;
        me.call("drl/panel_ready", json!([in_menu])).await;
        tokio::time::sleep(STARTS_IN + NOTHING_IN).await;
        said.push(steam.said().len());
    }
    assert_eq!(said, [0, 1]);
}

/// docs/design/rescue.md: the way to an update when the panel does not work.
#[tokio::test]
async fn the_rescue_page_looks_for_updates_and_installs_them() {
    let me = Loader::start_as("rescue-update", "v1.0.0", None).await;
    let get = async |path: &str| {
        let mut s = TcpStream::connect(me.addr).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            me.addr.port()
        );
        s.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        answer
    };
    // GitHub does not answer: why, once
    assert!(!get("/rescue").await.contains("value=\"update\""));
    let answer = me.rescue("do=check").await;
    assert!(answer.contains("/rescue?failed=update\r\n"), "{answer}");
    let page = get("/rescue?failed=update").await;
    assert!(page.contains("GitHub answered 404"), "{page}");
    assert!(
        !get("/rescue?failed=update")
            .await
            .contains("GitHub answered")
    );
    // GitHub's limit has a text of its own, that does not blame the network
    me.publish("/repos/o/r/releases", LIMIT);
    me.rescue("do=check").await;
    let page = get("/rescue?failed=update").await;
    assert!(page.contains("GitHub allows no more checks"), "{page}");
    assert!(!page.contains("online"), "{page}");
    // nothing to update to
    let answer = me.rescue("do=update").await;
    assert!(answer.contains("/rescue?failed=failed\r\n"), "{answer}");
    me.release(&["v1.0.0"], "core v1", "python-1");
    let answer = me.rescue("do=check").await;
    assert!(answer.contains("/rescue?done=check\r\n"), "{answer}");
    let page = get("/rescue?done=check").await;
    assert!(page.contains("Up to date: running 1.0.0"), "{page}");
    assert!(!page.contains("value=\"update\""), "{page}");

    me.release(&["v1.0.1"], "core v1.0.1", "python-1");
    me.rescue("do=check").await;
    let page = get("/rescue?done=check").await;
    assert!(page.contains("Update to 1.0.1 available!"), "{page}");
    assert!(
        page.contains("value=\"update\"") && page.contains("<span>Update to 1.0.1</span></button>"),
        "{page}"
    );
    // one that fails says so on the page that waits for it
    me.sign(&Ed25519SigningKey::generate().unwrap());
    let answer = me.rescue("do=update").await;
    assert!(
        answer.contains("content=\"20;url=/rescue?updating=1\""),
        "{answer}"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let answer = get("/rescue?updating=1").await;
    assert!(answer.contains("/rescue?failed=update\r\n"), "{answer}");
    assert!(
        get("/rescue?failed=update")
            .await
            .contains("not signed with")
    );
    assert_eq!(me.installed(), V1);

    me.sign(&me.signer);
    me.rescue("do=update").await;
    until("the update", || me.started_update()).await;
    assert_eq!(me.installed()[0], "core v1.0.1");
    let answer = get("/rescue?updating=1").await;
    assert!(answer.contains("updating=1"), "still on trial: {answer}");
}
