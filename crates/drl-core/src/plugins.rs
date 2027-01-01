//! Calls and events between the frontend and the plugin processes (docs/design/plugin-host.md, "Step 3"). The core
//! is connected to each plugin's own socket (CONTRACT.md §2.6); the host only says which processes run (`host.rs`).
//! Arguments, results and event data stay the JSON text they came in: nothing is rounded or reformatted.
#![cfg_attr(not(unix), allow(dead_code))] // nothing starts plugins there

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::value::RawValue;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::ws::{Fields, LocalCalls, Outbox};

/// The panel shows these texts, and plugins get them.
pub(crate) const CRASHED: &str = "backend stopped unexpectedly; it starts again by itself, and if it keeps stopping, reload the plugin";
pub(crate) const STOPPED: &str = "Plugin has been stopped";
/// How long the last replies of a crashed process may take to be read.
const LAST_REPLIES: Duration = Duration::from_secs(1);

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A call sent to a plugin and not answered yet. `id` is the frontend's, `token` tells apart two calls with the same
/// id (a reloaded Steam page counts from 1 again).
struct Call {
    id: i64,
    token: u64,
    legacy: bool,
    method: String,
}

type Pending = Arc<Mutex<HashMap<u64, Call>>>;

struct Running {
    label: String,
    /// A backend in Rust: only these get the loader's own events.
    native: bool,
    #[cfg(unix)]
    socket: std::path::PathBuf,
    lines: mpsc::UnboundedSender<String>,
    pending: Pending,
    ended: Arc<AtomicBool>,
    connection: JoinHandle<()>,
    legacy_warned: bool,
}

/// The running plugins, and the frontend their replies and events go to.
#[derive(Clone)]
pub struct Processes {
    running: Arc<Mutex<HashMap<String, Running>>>,
    pub(crate) frontend: Arc<Mutex<LocalCalls>>,
    pub(crate) events: Outbox,
}

impl Default for Processes {
    fn default() -> Self {
        let events = Outbox::default();
        Self {
            running: Arc::default(),
            frontend: Arc::new(Mutex::new(LocalCalls::new(events.clone()))),
            events,
        }
    }
}

impl Processes {
    /// Sends the call to its plugin. `false`: not a plugin call, or one to refuse (unknown, stopped or passive plugin,
    /// private method, odd arguments). Called with `frontend` locked.
    pub(crate) fn call(&self, route: &str, args: &[&RawValue], id: i64, token: u64) -> bool {
        let legacy = match route {
            "loader/call_plugin_method" => false,
            "loader/call_legacy_plugin_method" => true,
            _ => return false,
        };
        let [name, method, rest @ ..] = args else {
            return false;
        };
        let (Ok(name), Ok(method_name)) = (
            serde_json::from_str::<String>(name.get()),
            serde_json::from_str::<String>(method.get()),
        ) else {
            return false;
        };
        let args = match (legacy, rest) {
            (false, _) => {
                let rest: Vec<&str> = rest.iter().map(|a| a.get()).collect();
                format!("[{}]", rest.join(","))
            }
            (true, [kwargs]) if kwargs.get().starts_with('{') => kwargs.get().to_owned(),
            _ => return false,
        };
        if method_name.starts_with('_') {
            return false;
        }
        // a line break can only be formatting between values, but it would end the message on the plugin's socket
        let args = args.replace(['\n', '\r'], " ");
        let mut running = lock(&self.running);
        let Some(plugin) = running.get_mut(&name) else {
            return false;
        };
        if legacy && !plugin.legacy_warned {
            plugin.legacy_warned = true;
            eprintln!(
                "core: plugin {} is using legacy method calls. This will be removed in a future release.",
                plugin.label
            );
        }
        let legacy_field = if legacy { r#","legacy":true"# } else { "" };
        let line = format!(
            "{{\"type\":0,\"method\":{},\"args\":{args},\"id\":{token}{legacy_field}}}\n",
            method.get()
        );
        lock(&plugin.pending).insert(
            token,
            Call {
                id,
                token,
                legacy,
                method: method_name,
            },
        );
        let _ = plugin.lines.send(line); // connection lost: the call waits for the report of the process's end
        true
    }

    /// A plugin process started and will listen on `socket`.
    #[cfg(unix)]
    pub fn started(&self, name: &str, label: &str, socket: std::path::PathBuf, native: bool) {
        let (lines, to_plugin) = mpsc::unbounded_channel();
        let pending = Pending::default();
        let ended = Arc::new(AtomicBool::new(false));
        let connection = tokio::spawn(connection(
            socket.clone(),
            to_plugin,
            Reader {
                name: name.to_owned(),
                label: label.to_owned(),
                pending: pending.clone(),
                frontend: self.frontend.clone(),
                events: self.events.clone(),
            },
            ended.clone(),
        ));
        let old = lock(&self.running).insert(
            name.to_owned(),
            Running {
                label: label.to_owned(),
                native,
                socket,
                lines,
                pending,
                ended,
                connection,
                legacy_warned: false,
            },
        );
        if let Some(old) = old {
            self.stop(old);
        }
    }

    /// The plugin is being stopped, or its process ended as expected: its panel goes too, so calls are discarded.
    pub fn stopped(&self, name: &str) {
        let old = lock(&self.running).remove(name);
        if let Some(old) = old {
            self.stop(old);
        }
    }

    /// Tells the plugin that it is stopped for good, so it runs `_uninstall` too; waits until it knows, or a second.
    #[cfg(unix)]
    pub async fn announce_uninstall(&self, name: &str) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let Some(socket) = lock(&self.running).get(name).map(|p| p.socket.clone()) else {
            return;
        };
        let tell = async {
            let mut plugin = tokio::net::UnixStream::connect(socket).await?;
            plugin
                .write_all(b"{\"uninstall\": true, \"confirm\": true}\n")
                .await?;
            // the whole answer: closing before it is read would be an error in the plugin
            BufReader::new(plugin).read_line(&mut String::new()).await
        };
        let _ = tokio::time::timeout(Duration::from_secs(1), tell).await;
    }

    /// Whether the plugin runs a backend in Rust now.
    pub(crate) fn native(&self, name: &str) -> bool {
        lock(&self.running).get(name).is_some_and(|p| p.native)
    }

    /// Gives every running backend in Rust one of the loader's events (docs/design/events.md) and waits until all have
    /// handled it, or `wait`. Python plugins get Decky's API only, so none of these.
    #[cfg(unix)]
    pub async fn tell_all(&self, event: &str, args: serde_json::Value, wait: Duration) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let sockets: Vec<_> = lock(&self.running)
            .values()
            .filter(|p| p.native)
            .map(|p| p.socket.clone())
            .collect();
        let line = serde_json::json!({"drl_event": event, "args": args}).to_string() + "\n";
        let mut all = tokio::task::JoinSet::new();
        for socket in sockets {
            let line = line.clone();
            all.spawn(async move {
                let mut plugin = tokio::net::UnixStream::connect(socket).await?;
                plugin.write_all(line.as_bytes()).await?;
                BufReader::new(plugin).read_line(&mut String::new()).await
            });
        }
        // the ones still busy go on; only waiting for them ends
        let _ =
            tokio::time::timeout(wait, async { while all.join_next().await.is_some() {} }).await;
        all.detach_all();
    }

    fn stop(&self, plugin: Running) {
        plugin.connection.abort();
        fail_all(&self.frontend, &plugin.pending, &plugin.label, true);
    }

    /// The process ended on its own: what it still answered counts, the other calls fail.
    pub fn crashed(&self, name: &str) {
        let Some(plugin) = lock(&self.running).remove(name) else {
            return;
        };
        let frontend = self.frontend.clone();
        tokio::spawn(async move {
            let Running {
                label,
                lines,
                pending,
                ended,
                mut connection,
                ..
            } = plugin;
            ended.store(true, Ordering::Relaxed);
            drop(lines);
            if tokio::time::timeout(LAST_REPLIES, &mut connection)
                .await
                .is_err()
            {
                connection.abort();
            }
            fail_all(&frontend, &pending, &label, false);
        });
    }
}

fn fail_all(frontend: &Mutex<LocalCalls>, pending: &Pending, label: &str, stopped: bool) {
    let calls = std::mem::take(&mut *lock(pending));
    for call in calls.into_values() {
        if stopped && !call.legacy {
            let text = format!(r#"{{"type":2,"id":{}}}"#, call.id); // DISCARD
            lock(frontend).finish(call.id, call.token, text);
        } else {
            let message = json_string(if stopped { STOPPED } else { CRASHED });
            answer(frontend, label, call, false, &message);
        }
    }
}

/// The plugin's answer as the message the frontend gets in Decky; `res` is JSON.
fn answer(frontend: &Mutex<LocalCalls>, label: &str, call: Call, success: bool, res: &str) {
    let id = call.id;
    let text = if call.legacy {
        format!(r#"{{"type":1,"id":{id},"result":{{"result":{res},"success":{success}}}}}"#)
    } else if success {
        format!(r#"{{"type":1,"id":{id},"result":{res}}}"#)
    } else {
        let message = serde_json::from_str::<String>(res).unwrap_or_else(|_| res.to_owned());
        eprintln!(
            "core: method {} of plugin {label} failed: {message}",
            call.method
        );
        // the frontend shows the traceback; the message alone is not in what it reads
        let traceback = json_string(&format!(
            "Traceback (most recent call last):\nException: {message}\n"
        ));
        format!(
            r#"{{"type":-1,"id":{id},"error":{{"name":"Exception","message":{res},"traceback":{traceback}}}}}"#
        )
    };
    lock(frontend).finish(id, call.token, text);
}

fn json_string(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// Handles what a plugin process writes.
struct Reader {
    name: String,
    label: String,
    pending: Pending,
    frontend: Arc<Mutex<LocalCalls>>,
    events: Outbox,
}

impl Reader {
    fn on_line(&self, line: &[u8]) {
        if self.message(line).is_none() {
            // e.g. NaN, which Python writes and JSON does not have: the frontend could not read it either
            eprintln!(
                "core: a message from plugin {} is not valid, ignored ({} bytes)",
                self.label,
                line.len()
            );
        }
    }

    fn message(&self, line: &[u8]) -> Option<()> {
        let msg: Fields = serde_json::from_slice(line).ok()?;
        match msg.get("type")?.get() {
            "1" => {
                let token = msg.get("id")?.get().parse().ok()?;
                let success = msg.get("success")?.get() == "true";
                let res = msg.get("res")?.get();
                let call = lock(&self.pending).remove(&token)?;
                answer(&self.frontend, &self.label, call, success, res);
            }
            "2" => {
                let text = format!(
                    r#"{{"type":5,"event":"loader/plugin_event","args":[{{"plugin":{},"event":{},"args":{}}}]}}"#,
                    json_string(&self.name),
                    msg.get("event")?.get(),
                    msg.get("args")?.get()
                );
                self.events.send(text);
            }
            _ => return None,
        }
        Some(())
    }
}

/// One plugin's connection: opened as soon as the plugin listens (it runs `_migration` first), until the plugin's end.
#[cfg(unix)]
async fn connection(
    socket: std::path::PathBuf,
    mut to_plugin: mpsc::UnboundedReceiver<String>,
    reader: Reader,
    ended: Arc<AtomicBool>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let since = std::time::Instant::now();
    let stream = loop {
        if let Ok(stream) = tokio::net::UnixStream::connect(&socket).await {
            break stream;
        }
        if ended.load(Ordering::Relaxed) {
            return;
        }
        // one that does not listen by now may never do it
        let wait = match since.elapsed() < Duration::from_secs(10) {
            true => Duration::from_millis(50),
            false => Duration::from_secs(1),
        };
        tokio::time::sleep(wait).await;
    };
    let (read, mut write) = stream.into_split();
    let writing = async {
        // this exact line: TAKE_EVENTS in localsocket.py
        let mut line = "{\"events\": true}\n".to_owned();
        while write.write_all(line.as_bytes()).await.is_ok() {
            drop(line); // a large argument must not be kept until the next call
            match to_plugin.recv().await {
                Some(next) => line = next,
                None => break,
            }
        }
    };
    let reading = async {
        let mut read = BufReader::new(read);
        let mut line = Vec::new();
        while read.read_until(b'\n', &mut line).await.is_ok_and(|n| n > 0) {
            reader.on_line(&line);
            line.clear();
            line.shrink_to(64 * 1024); // one large answer must not be kept until the plugin ends
        }
    };
    tokio::join!(writing, reading);
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn resident_mib() -> usize {
        let pages = std::fs::read_to_string("/proc/self/statm").unwrap();
        pages.split(' ').nth(1).unwrap().parse::<usize>().unwrap() * 4 / 1024
    }

    #[tokio::test]
    async fn a_large_message_is_not_kept_in_memory() {
        let dir = std::env::temp_dir().join(format!("drl-large-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let processes = Processes::default();
        let (outbox, mut events) = mpsc::unbounded_channel();
        lock(&processes.frontend).attach(outbox);
        let before = resident_mib();
        let mut plugins = vec![];
        for name in ["a", "b", "c", "d"] {
            let listener = tokio::net::UnixListener::bind(dir.join(name)).unwrap();
            processes.started(name, name, dir.join(name), false);
            let (mut plugin, _) = listener.accept().await.unwrap();
            let _ = plugin.read(&mut [0; 64]).await.unwrap();
            let large = vec![b'x'; 32 << 20];
            for part in [br#"{"type":2,"event":"e","args":[""#, &large[..], b"\"]}\n"] {
                plugin.write_all(part).await.unwrap();
            }
            assert!(events.recv().await.unwrap().len() > large.len());
            plugins.push(plugin);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let grown = resident_mib().saturating_sub(before);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(grown < 64, "{grown} MiB after four messages of 32 MiB");
    }
}
