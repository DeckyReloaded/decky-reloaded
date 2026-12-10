//! The core's side of the backend channel (docs/design/plugin-host.md, "Channel" and "Protocol").

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use drl_settings::Settings;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::{Mutex, oneshot};

use crate::installed::{self, Plugin};
use crate::plugins::Processes;
use crate::supervisor::{DELAYS, Decision, PluginStates, Supervisor};

struct State {
    supervisor: Supervisor,
    plugins: PluginStates,
    processes: Processes,
    /// The process that runs each plugin now: on a reload the old one's end may be reported after the new one's start.
    pids: HashMap<String, i64>,
    /// Restarts the core asked for: their `plugin_started` is not the user reloading the plugin.
    restarting: HashSet<String>,
    /// The backend connected now; a restart due after a reconnect goes to the new connection.
    backend: Option<Arc<Backend>>,
    /// The folder with `plugins` and `settings`; unknown: the backend finds and starts the plugins itself.
    root: Option<PathBuf>,
    start: Start,
}

/// The plugins' first start, carried on by the next connection when one is lost.
#[derive(Default)]
struct Start {
    /// Not started yet; `None` before the folder was read.
    left: Option<VecDeque<Plugin>>,
    loaded: Vec<String>,
}

type Pending = HashMap<u64, oneshot::Sender<Result<(), String>>>;

/// One connection to the backend.
struct Backend {
    write: Mutex<OwnedWriteHalf>,
    /// Requests waiting for `done`, by id; `None` once the connection is lost.
    pending: std::sync::Mutex<Option<Pending>>,
    next_id: AtomicU64,
}

impl Backend {
    fn new(write: OwnedWriteHalf) -> Self {
        Self {
            write: Mutex::new(write),
            pending: std::sync::Mutex::new(Some(HashMap::new())),
            next_id: AtomicU64::new(1),
        }
    }

    async fn send(&self, msg: &Value) -> bool {
        let line = format!("{msg}\n");
        self.write
            .lock()
            .await
            .write_all(line.as_bytes())
            .await
            .is_ok()
    }

    /// Sends a request and waits until the backend is done with it; `None`: the connection was lost first.
    async fn request(&self, mut msg: Value) -> Option<Result<(), String>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        msg["id"] = id.into();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().as_mut()?.insert(id, tx);
        self.send(&msg).await; // not sent: the reading side ends too and drops what waits
        rx.await.ok()
    }

    fn done(&self, msg: &Value) {
        let waiting = msg["id"]
            .as_u64()
            .and_then(|id| self.pending.lock().unwrap().as_mut()?.remove(&id));
        if let Some(tx) = waiting {
            let _ = tx.send(msg["error"].as_str().map_or(Ok(()), |e| Err(e.to_owned())));
        }
    }

    fn lost(&self) {
        *self.pending.lock().unwrap() = None;
    }
}

/// A folder only the core's user can open, for the socket: `$RUNTIME_DIRECTORY` from systemd, else a new
/// `drl-core-<pid>` in the temporary directory.
pub fn socket_dir() -> std::io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("RUNTIME_DIRECTORY") {
        return Ok(PathBuf::from(dir));
    }
    let dir = std::env::temp_dir().join(format!("drl-core-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // left by an earlier process with the same pid
    let mut builder = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir)?;
    Ok(dir)
}

pub fn bind(dir: &Path) -> std::io::Result<(UnixListener, PathBuf)> {
    let path = dir.join("host.sock");
    let _ = std::fs::remove_file(&path);
    Ok((UnixListener::bind(&path)?, path))
}

/// Serves backend connections until the listener fails. With `root`, the folder that holds `plugins` and `settings`,
/// the core says which plugins start.
pub async fn serve(
    listener: UnixListener,
    plugins: PluginStates,
    processes: Processes,
    root: Option<PathBuf>,
) -> std::io::Result<()> {
    let hello = json!({"type": "hello", "protocol": if root.is_some() { 3 } else { 2 }});
    let state = Arc::new(Mutex::new(State {
        supervisor: Supervisor::default(),
        plugins,
        processes,
        pids: HashMap::new(),
        restarting: HashSet::new(),
        backend: None,
        root,
        start: Start::default(),
    }));
    loop {
        let (stream, _) = listener.accept().await?;
        let (read, write) = stream.into_split();
        let backend = Arc::new(Backend::new(write));
        if !backend.send(&hello).await {
            continue;
        }
        state.lock().await.backend = Some(backend.clone());
        let state = state.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                    on_message(&state, &backend, &msg).await;
                }
            }
            backend.lost();
        });
    }
}

/// Starts the installed plugins one after another, in the order the folder lists them. A disabled one is only made
/// known to the backend, which serves its files.
async fn start_plugins(state: Arc<Mutex<State>>, backend: Arc<Backend>) {
    let Some(root) = state.lock().await.root.clone() else {
        return;
    };
    let settings = || {
        Settings::open(&root.join("settings"), "loader")
            .inspect_err(|e| eprintln!("core: cannot open loader settings: {e}"))
            .ok()
    };
    let disabled = settings()
        .and_then(|s| s.get("disabled_plugins").cloned())
        .unwrap_or_default();
    let is_disabled = |name: &str| {
        disabled
            .as_array()
            .is_some_and(|d| d.iter().any(|n| n == name))
    };
    loop {
        let next = {
            let mut s = state.lock().await;
            s.start
                .left
                .get_or_insert_with(|| installed::scan(&root.join("plugins")).into())
                .front()
                .cloned()
        };
        let Some(plugin) = next else { break };
        let start = !is_disabled(&plugin.name);
        let msg = json!({"type": "load_plugin", "folder": plugin.folder, "start": start});
        let Some(result) = backend.request(msg).await else {
            return; // the next connection goes on with this plugin
        };
        let mut s = state.lock().await;
        if let Some(left) = &mut s.start.left {
            left.pop_front();
        }
        match result {
            Ok(()) => s.start.loaded.push(plugin.name),
            Err(e) => eprintln!("core: Could not load {}: {e}", plugin.folder),
        }
    }
    let loaded = std::mem::take(&mut state.lock().await.start.loaded);
    if let Some(mut settings) = settings()
        && settings.get("pluginOrder").is_none_or(Value::is_null)
        && let Err(e) = settings.set("pluginOrder", loaded.into())
    {
        eprintln!("core: cannot write the plugin order: {e}");
    }
    // the backend opens its port now, so nobody sees half of the plugins
    backend.send(&json!({"type": "plugins_started"})).await;
}

async fn on_message(state: &Arc<Mutex<State>>, backend: &Arc<Backend>, msg: &Value) {
    let name = msg["name"].as_str().unwrap_or_default().to_owned();
    let pid = msg["pid"].as_i64();
    match msg["type"].as_str() {
        Some("hello") => {
            eprintln!("core: backend connected (protocol {})", msg["protocol"]);
            if msg["protocol"].as_u64().unwrap_or(0) >= 3 {
                tokio::spawn(start_plugins(state.clone(), backend.clone()));
            }
        }
        Some("done") => backend.done(msg),
        Some("plugin_started") if !name.is_empty() => {
            let mut s = state.lock().await;
            if let Some(pid) = pid
                && s.pids.insert(name.clone(), pid) == Some(pid)
            {
                return; // reported again after the channel reconnected
            }
            if let Some(socket) = msg["socket"].as_str() {
                let label = msg["label"].as_str().unwrap_or(&name);
                s.processes.started(&name, label, socket.into());
            }
            if !s.restarting.remove(&name) {
                s.supervisor.forget(&name); // loaded by the user or at start: count crashes from zero
            }
            s.plugins.running(&name);
        }
        Some("plugin_stopping") if !name.is_empty() => {
            let s = state.lock().await;
            if pid.is_some() && s.pids.get(&name).copied() == pid {
                s.processes.stopped(&name);
            }
        }
        Some("plugin_exited") if !name.is_empty() => {
            let expected = msg["expected"].as_bool().unwrap_or(true);
            let mut s = state.lock().await;
            let current = s.pids.get(&name).copied();
            if pid.is_some() && current.is_some() && current != pid {
                return; // an earlier process of a plugin that runs again
            }
            s.pids.remove(&name);
            if expected {
                s.processes.stopped(&name);
            } else {
                s.processes.crashed(&name);
            }
            let decision = s.supervisor.on_exit(&name, expected, Instant::now());
            match decision {
                None => {}
                Some(Decision::GiveUp) => {
                    s.plugins.stopped(&name, DELAYS.len() + 1);
                    eprintln!(
                        "core: plugin {name} crashed (exit {}) too often, it stays stopped until it is reloaded",
                        msg["code"]
                    );
                }
                Some(Decision::RestartAfter(delay)) => {
                    s.plugins.restarting(&name, delay);
                    drop(s);
                    eprintln!(
                        "core: plugin {name} crashed (exit {}), restarting it in {delay:?}",
                        msg["code"]
                    );
                    let state = state.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(delay).await;
                        let mut s = state.lock().await;
                        let msg = json!({"type": "restart_plugin", "name": name});
                        let sent = match &s.backend {
                            Some(backend) => backend.send(&msg).await,
                            None => false,
                        };
                        if sent {
                            s.restarting.insert(name);
                        }
                    });
                }
            }
        }
        _ => {} // unknown types: the backend may be newer
    }
}
