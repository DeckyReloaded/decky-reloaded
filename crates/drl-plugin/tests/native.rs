//! A backend as its own process, spoken to over its socket and with signals, as a loader does it.
#![cfg(unix)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use drl_plugin::{Plugin, Value, emit, json};

const WAIT: Duration = Duration::from_secs(20);
const LOADER: (&str, &str) = ("DRL_VERSION", "1.2.3");

/// One line in `steps.txt` of the plugin's runtime folder.
fn note(line: &str) {
    let path = drl_plugin::runtime_dir().unwrap().join("steps.txt");
    let mut options = std::fs::OpenOptions::new();
    let mut file = options.create(true).append(true).open(path).unwrap();
    writeln!(file, "{line}").unwrap();
}

/// The backend of the other tests, which run this one alone in a process of its own.
#[test]
fn backend() {
    if std::env::var_os("DRL_PLUGIN_SOCKET").is_none() {
        return;
    }
    Plugin::new()
        .method("echo", |args| async move { Ok(json!(args)) })
        .method("emit", |args| async move {
            emit("event", args);
            Ok(Value::Null)
        })
        .method("copy", |_| async {
            let work = || {
                note("copy starts");
                std::thread::sleep(Duration::from_secs(2));
                note("copy ends");
            };
            tokio::task::spawn_blocking(work).await.unwrap();
            Ok(Value::Null)
        })
        .method("panic_now", |_| async { panic!("secret=token123") })
        .method("panic_later", |_| async {
            tokio::spawn(async { panic!("secret=token123") });
            Ok(Value::Null)
        })
        .on_main(|| async { note("main") })
        .on_unload(|| async { note("unload") })
        .on_uninstall(|| async { note("uninstall") })
        .run()
}

/// The folder of one test, removed at its end.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("drl-native-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.join(file)).unwrap_or_default()
    }

    fn steps(&self) -> Vec<String> {
        self.read("steps.txt").lines().map(str::to_owned).collect()
    }

    /// Starts the backend; `before` runs in the shell that then becomes it.
    fn start(&self, socket: &str, before: &str, env: &[(&str, &str)]) -> Backend {
        let socket = self.0.join(socket);
        let child = Command::new("sh")
            .args([
                "-c",
                &format!("{before} exec \"$0\" --exact backend --nocapture"),
            ])
            .arg(std::env::current_exe().unwrap())
            .env_remove("DRL_VERSION")
            .env("DRL_PLUGIN_SOCKET", &socket)
            .env("DRL_PLUGIN_LOG", self.0.join("plugin.log"))
            .env("DECKY_PLUGIN_NAME", format!("native {}", self.0.display()))
            .env("DECKY_PLUGIN_RUNTIME_DIR", &self.0)
            .envs(env.iter().copied())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(self.0.join("stderr.txt")).unwrap())
            .spawn()
            .unwrap();
        Backend { child, socket }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Backend {
    child: Child,
    socket: PathBuf,
}

impl Drop for Backend {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Backend {
    fn connect(&self) -> Connection {
        let stream = until("the socket", || UnixStream::connect(&self.socket).ok());
        stream.set_read_timeout(Some(WAIT)).unwrap();
        Connection {
            read: BufReader::new(stream.try_clone().unwrap()),
            write: stream,
        }
    }

    fn stop(&self) {
        let pid = self.child.id().to_string();
        assert!(Command::new("kill").arg(pid).status().unwrap().success());
    }

    fn ended(&mut self) -> ExitStatus {
        until("the end of the backend", || self.child.try_wait().unwrap())
    }

    /// The processor time it used so far, in ticks of 10 ms.
    fn ticks(&self) -> u64 {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", self.child.id())).unwrap();
        let (_, fields) = stat.rsplit_once(')').unwrap();
        let times = fields.split_whitespace().skip(11).take(2);
        times.map(|t| t.parse::<u64>().unwrap()).sum()
    }
}

struct Connection {
    read: BufReader<UnixStream>,
    write: UnixStream,
}

impl Connection {
    fn send(&mut self, line: &Value) {
        writeln!(self.write, "{line}").unwrap();
    }

    fn line(&mut self) -> Value {
        let mut line = String::new();
        self.read.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn call(&mut self, method: &str, args: &Value) -> Value {
        self.send(&json!({"id": 1, "method": method, "args": args}));
        self.line()
    }
}

fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + WAIT;
    loop {
        if let Some(found) = check() {
            return found;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_panic_leaves_its_place_in_the_log_but_not_its_message() {
    for (method, success) in [("panic_now", false), ("panic_later", true)] {
        let place = Place::new(method);
        let backend = place.start("a.sock", "", &[LOADER]);
        let mut calls = backend.connect();
        let answer = calls.call(method, &json!([]));
        assert_eq!(answer["success"], success);
        assert!(!answer.to_string().contains("token123"), "{answer}");
        until("the handler there was before", || {
            place.read("stderr.txt").contains("token123").then_some(())
        });
        let log = place.read("plugin.log");
        assert_eq!(log.matches("[ERROR]: panicked at ").count(), 1, "{log}");
        assert!(!log.contains("token123"), "{log}");
        assert_eq!(calls.call("echo", &json!([1]))["res"], json!([1]));
    }
}

#[test]
fn the_next_backend_waits_for_blocking_work_of_the_earlier_one() {
    let place = Place::new("copy");
    let mut first = place.start("a.sock", "", &[LOADER]);
    let mut calls = first.connect();
    calls.send(&json!({"id": 1, "method": "copy", "args": []}));
    until("the copy", || (place.steps().len() == 2).then_some(()));
    calls.send(&json!({"uninstall": true, "confirm": true})); // which removes the lock's file at the end
    assert_eq!(calls.line(), json!({}));
    first.stop();
    let second = place.start("b.sock", "", &[LOADER]);
    second.connect().call("echo", &json!([]));
    assert_eq!(first.ended().code(), Some(0));
    until("the second start", || {
        (place.steps().len() == 6).then_some(())
    });
    let steps = place.steps();
    let at = |step: &str| steps.iter().rposition(|s| s == step).unwrap();
    assert!(at("copy ends") < at("main"), "{steps:?}");
}

#[test]
fn a_connection_that_asks_gets_the_events() {
    let place = Place::new("events");
    let backend = place.start("a.sock", "", &[LOADER]);
    let (mut calls, mut events) = (backend.connect(), backend.connect());
    calls.call("echo", &json!([]));
    events.send(&json!({"events": true})); // written without a space after the colon
    events.call("echo", &json!([])); // so the line before it was read
    assert_eq!(calls.call("emit", &json!(["x"]))["type"], 1);
    assert_eq!(
        events.line(),
        json!({"type": 2, "event": "event", "args": ["x"]})
    );
}

#[test]
fn a_backend_under_the_shim_ends_when_nobody_connects() {
    let place = Place::new("alone");
    assert_eq!(place.start("a.sock", "", &[]).ended().code(), Some(0));
    assert_eq!(place.steps(), ["main", "unload"]);
}

#[test]
fn more_connections_than_files_it_may_open_keep_it_idle() {
    let place = Place::new("files");
    let backend = place.start("a.sock", "ulimit -n 24;", &[LOADER]);
    let _open: Vec<_> = (0..40).map(|_| backend.connect()).collect();
    std::thread::sleep(Duration::from_millis(300));
    let before = backend.ticks();
    std::thread::sleep(Duration::from_secs(1));
    let used = backend.ticks() - before;
    assert!(used < 30, "{used} of 100 ticks");
}
