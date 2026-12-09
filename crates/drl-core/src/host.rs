//! The core's side of the backend channel (docs/design/plugin-host.md, "Channel" and "Protocol, version 1").

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::Mutex;

use crate::supervisor::{DELAYS, Decision, PluginStates, Supervisor};

struct State {
    supervisor: Supervisor,
    plugins: PluginStates,
    /// Restarts the core asked for: their `plugin_started` is not the user reloading the plugin.
    restarting: HashSet<String>,
    /// The backend connected now; a restart due after a reconnect goes to the new connection.
    backend: Option<OwnedWriteHalf>,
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

/// Serves backend connections until the listener fails.
pub async fn serve(listener: UnixListener, plugins: PluginStates) -> std::io::Result<()> {
    let state = Arc::new(Mutex::new(State {
        supervisor: Supervisor::default(),
        plugins,
        restarting: HashSet::new(),
        backend: None,
    }));
    loop {
        let (stream, _) = listener.accept().await?;
        let (read, write) = stream.into_split();
        state.lock().await.backend = Some(write);
        let state = state.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                    on_message(&state, &msg).await;
                }
            }
        });
    }
}

async fn on_message(state: &Arc<Mutex<State>>, msg: &Value) {
    let name = msg["name"].as_str().unwrap_or_default().to_owned();
    match msg["type"].as_str() {
        Some("hello") => eprintln!("core: backend connected (protocol {})", msg["protocol"]),
        Some("plugin_started") if !name.is_empty() => {
            let mut s = state.lock().await;
            if !s.restarting.remove(&name) {
                s.supervisor.forget(&name); // loaded by the user or at start: count crashes from zero
            }
            s.plugins.running(&name);
        }
        Some("plugin_exited") if !name.is_empty() => {
            let expected = msg["expected"].as_bool().unwrap_or(true);
            let mut s = state.lock().await;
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
                        let line = format!("{}\n", json!({"type": "restart_plugin", "name": name}));
                        let sent = match s.backend.as_mut() {
                            Some(w) => w.write_all(line.as_bytes()).await.is_ok(),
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
