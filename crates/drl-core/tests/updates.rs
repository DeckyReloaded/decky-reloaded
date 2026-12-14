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
use graviola::signing::eddsa::Ed25519SigningKey;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

const UNIT: &str = "[Service]\nExecStart=x\nEnvironment=UNPRIVILEGED_PATH=${HOMEBREW_FOLDER}\n";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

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

impl Loader {
    /// Version v1 is installed.
    async fn start(test: &str) -> Self {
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
        let server = serve(move |path| files.lock().unwrap().get(path).cloned()).await;
        let program = dir.join("app/drl-core");
        let loader = serve(move |path| {
            let works = std::fs::read(&program).is_ok_and(|text| text != b"broken");
            (works && path == "/auth/token").then(Vec::new)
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
            nightly: format!("{server}/nightly"),
            release_key: pem(&signer),
            steady: 2,
            patience: 3,
        };
        let routes = drl_core::routes::Routes::new(dir.clone()).with_updates(Some(place.clone()));
        let (listener, socket) = drl_core::host::bind(&dir).unwrap();
        tokio::spawn(drl_core::host::serve(listener, routes.manager()));
        let core = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = core.local_addr().unwrap();
        tokio::spawn(drl_core::serve(core, routes));
        let mut host = UnixStream::connect(socket).await.unwrap();
        let hello = json!({"type": "hello", "protocol": 4, "token": "t", "user_agent": "DeckyReloaded/v1 (x)",
            "version": "v1", "repo": "o/r", "branch": "main", "pr": ""});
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
        let assets = json!([
            {"name": "decky-reloaded.sh"},
            {"name": "decky-reloaded-riscv.tar.gz"},
            asset("decky-reloaded", packed(&app)),
            asset(python, packed(&[("python3.14", python)])),
            {"name": "SHA256SUMS", "browser_download_url": format!("{}/files/SHA256SUMS", self.server)},
            {"name": "SHA256SUMS.sig", "browser_download_url": format!("{}/files/SHA256SUMS.sig", self.server)},
        ]);
        let releases = versions.iter().map(
            |tag| json!({"tag_name": tag, "prerelease": tag.contains("-pre") || tag.contains("-rc"), "assets": assets}),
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
        me.call("updater/get_version_info", json!([])).await.1["result"],
        *info
    );
    let about = me.call("drl/about", json!([])).await.1["result"].clone();
    assert_eq!(
        about,
        json!({"version": "1", "features": drl_core::FEATURES})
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
        .args(["-h", "-d", "20 minutes ago"])
        .arg(me.dir.join("app"))
        .status();
    assert!(earlier.unwrap().success());
    assert!(!me.place.on_trial());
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
        let (_, answer) = me.call("updater/do_update", json!([])).await;
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.contains(expected), "{message}");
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
        &["v1.0.1", "v1.1.0-rc.2", "v1.1.0-rc.10", "v1.0.0"],
        "x",
        "python-1",
    );
    for (branch, newest) in [(0, "v1.0.1"), (1, "v1.1.0-rc.10")] {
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
    me.release(&["v1.0.0-rc.2", "v1.0.0-rc.1"], "x", "python-1");
    for (branch, newest) in [(0, Value::Null), (1, json!("v1.0.0-rc.2"))] {
        std::fs::create_dir_all(me.dir.join("settings")).unwrap();
        let settings = json!({"branch": branch}).to_string();
        std::fs::write(me.dir.join("settings/loader.json"), settings).unwrap();
        let (_, answer) = me.call("updater/check_for_updates", json!([])).await;
        assert_eq!(answer["result"]["remote"]["tag_name"], newest, "{answer}");
        assert_eq!(answer["result"]["older"], false, "{answer}");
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

    let runs = json!({"workflow_runs": [
        {"id": 1, "name": "Builder", "conclusion": "failure"},
        {"id": 2, "name": "Builder", "conclusion": "success"},
        {"id": 3, "name": "Rust", "conclusion": "success"},
    ]});
    let path = format!("/repos/o/r/actions/runs?head_sha={COMMIT}");
    me.publish(&path, runs.to_string());
    let app = format!("decky-reloaded-{CPU}.tar.gz");
    let python = format!("python-2-{CPU}.tar.gz");
    let artifacts = json!({"artifacts": [{"id": 1, "name": "other"},
        {"id": 20, "name": app, "size_in_bytes": 10}, {"id": 30, "name": python, "size_in_bytes": 10}]});
    me.publish("/repos/o/r/actions/runs/2/artifacts", artifacts.to_string());
    let files = [
        ("drl-core", "core of the pull request"),
        ("python", "python-2"),
        ("decky-reloaded.service", UNIT),
    ];
    for (id, name, data) in [
        (20, app, packed(&files)),
        (30, python, packed(&[("x", "y")])),
    ] {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(name, options).unwrap();
        zip.write_all(&data).unwrap();
        let path = format!("/nightly/o/r/actions/artifacts/{id}.zip");
        me.publish(&path, zip.finish().unwrap().into_inner());
    }
    let route = "updater/download_testing_version";
    let (_, answer) = me.call(route, json!([7, "../x"])).await;
    assert_eq!(answer["error"]["message"], "\"../x\" is not a commit");
    let (_, answer) = me.call(route, json!([7, COMMIT])).await;
    assert!(answer.get("error").is_none(), "{answer}");
    let [core, python, _] = me.installed();
    assert_eq!([core, python], ["core of the pull request", "python-2"]);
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
    assert_eq!(me.previous(), "");
    assert_eq!(
        me.left(),
        "app app-a app-b decky-reloaded.service.prev python-2 python-3"
    );
    me.watch().await;
    assert_eq!(me.left(), "app app-a python-3");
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
        answer.contains("Go back to Decky Loader") && answer.contains("value=\"1\""),
        "{answer}"
    );
    me.rescue("do=decky&sure=1").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(me.read(["systemd-run.log"])[0].ends_with("\nuninstall\n"));
}
