//! The installed plugins: which exist, which run, and everything that changes that (docs/design/plugin-host.md,
//! "Step 4"). The backend, or the Python host, makes and stops the processes when told; `host.rs` is the connection to it.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use std::time::Duration;
use std::time::Instant;

use drl_settings::Settings;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::host_user;
use crate::installed::{self, Plugin};
use crate::installer;
use crate::owners;
use crate::plugins::{CRASHED, Processes, STOPPED, lock};
use crate::requests::Identity;
use crate::routes::RouteError;
use crate::supervisor::{DELAYS, Decision, PluginStates, Supervisor};
use crate::system::Task;
use crate::ws::reply;

type Pending = HashMap<u64, oneshot::Sender<Result<(), String>>>;
type Job = Pin<Box<dyn Future<Output = ()> + Send>>;

/// One connection to the backend.
pub struct Backend {
    lines: mpsc::UnboundedSender<String>,
    /// Requests waiting for `done`, by id; `None` once the connection is lost.
    pending: Mutex<Option<Pending>>,
    next_id: AtomicU64,
}

impl Backend {
    /// The receiver gets the lines to write to the backend.
    pub fn new() -> (Arc<Self>, mpsc::UnboundedReceiver<String>) {
        let (lines, to_write) = mpsc::unbounded_channel();
        let backend = Self {
            lines,
            pending: Mutex::new(Some(HashMap::new())),
            next_id: AtomicU64::new(1),
        };
        (Arc::new(backend), to_write)
    }

    fn send(&self, msg: &Value) {
        let _ = self.lines.send(format!("{msg}\n")); // connection lost: `lost` drops what waits for an answer
    }

    /// Sends a request and waits until the backend is done with it; `None`: the connection was lost first.
    async fn request(&self, mut msg: Value) -> Option<Result<(), String>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        msg["id"] = id.into();
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).as_mut()?.insert(id, tx);
        self.send(&msg);
        rx.await.ok()
    }

    fn done(&self, msg: &Value) {
        let waiting = msg["id"]
            .as_u64()
            .and_then(|id| lock(&self.pending).as_mut()?.remove(&id));
        if let Some(tx) = waiting {
            let _ = tx.send(msg["error"].as_str().map_or(Ok(()), |e| Err(e.to_owned())));
        }
    }

    pub fn lost(&self) {
        *lock(&self.pending) = None;
    }
}

#[derive(Default)]
struct State {
    supervisor: Supervisor,
    /// The process that runs each plugin now: on a reload the old one's end may be reported after the new one's start.
    pids: HashMap<String, i64>,
    /// Crashed plugins waiting for their restart, with the number of the crash. Reloading, disabling or removing the
    /// plugin meanwhile takes it out.
    restarts: HashMap<String, u64>,
    crashes: u64,
    /// The backend connected now.
    backend: Option<Arc<Backend>>,
    /// The backend is only the Python host (docs/design/python-host.md): it makes and ends processes, the core does the
    /// rest.
    host: bool,
    /// Processes the host was asked to end, and who waits for that.
    ending: HashMap<i64, oneshot::Sender<()>>,
    identity: Option<Identity>,
    /// Loaded plugins in Decky's order, a plugin loaded again last, and whether each is disabled.
    list: Vec<(Plugin, bool)>,
    /// Every plugin was started: the list is complete. Never with a backend that keeps the list itself.
    ready: bool,
    /// Not started yet; `None` before the folder was read. The next connection goes on when one is lost.
    to_start: Option<VecDeque<Plugin>>,
    /// One queue of operations per plugin name.
    queues: HashMap<String, mpsc::UnboundedSender<Job>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Why {
    /// Asked for by the user or the installer.
    Asked,
    FileChanged,
    Crashed,
}

#[derive(Clone)]
pub struct Manager {
    /// The folder with `plugins` and `settings`; unknown: the backend keeps the plugins itself.
    root: Option<PathBuf>,
    /// Never held while `processes` is used: a call comes in with the frontend's lock held and then takes this one.
    state: Arc<Mutex<State>>,
    /// Held while loader.json is read and written. The backend writes the file too, without it.
    settings: Arc<Mutex<()>>,
    pub states: PluginStates,
    pub processes: Processes,
    /// The core looks for new versions of the loader, so the backend does not.
    pub updates: Arc<AtomicBool>,
    /// The core puts the panel into Steam, so the backend does not.
    pub steam: Arc<AtomicBool>,
}

impl Manager {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            state: Arc::default(),
            settings: Arc::default(),
            states: PluginStates::default(),
            processes: Processes::default(),
            updates: Arc::default(),
            steam: Arc::default(),
        }
    }

    /// Runs `f` on loader.json, read fresh: the backend writes it too. `None`: the folder is unknown or not readable.
    pub fn settings<R>(&self, f: impl FnOnce(&mut Settings) -> R) -> Option<R> {
        let dir = self.root.as_ref()?.join("settings");
        let _held = lock(&self.settings);
        match Settings::open(&dir, "loader") {
            Ok(mut settings) => Some(f(&mut settings)),
            Err(e) => {
                eprintln!("core: cannot open loader settings: {e}");
                None
            }
        }
    }

    pub(crate) fn identity(&self) -> Option<Identity> {
        lock(&self.state).identity.clone()
    }

    pub(crate) fn root(&self) -> Option<PathBuf> {
        self.root.clone()
    }

    pub(crate) fn plugins_dir(&self) -> Option<PathBuf> {
        Some(self.root.as_ref()?.join("plugins"))
    }

    /// The core keeps the list of plugins, and it is complete.
    pub(crate) fn ready(&self) -> bool {
        lock(&self.state).ready
    }

    pub(crate) fn is_disabled(&self, name: &str) -> bool {
        self.settings(|s| disabled_plugins(s).iter().any(|n| n == name))
            .unwrap_or(false)
    }

    // ---- routes ----

    /// The answer to a call about the plugins that needs no waiting; `None`: not one, or the backend's (it knows how
    /// Decky refuses an unknown plugin).
    pub fn call(&self, route: &str, args: &[Value]) -> Option<Result<Value, RouteError>> {
        match (route, args) {
            ("loader/get_plugins", []) => {
                let state = lock(&self.state);
                state.ready.then(|| {
                    Ok(state
                        .list
                        .iter()
                        .map(|(p, disabled)| {
                            json!({"name": p.name, "version": p.version, "load_type": p.load_type, "disabled": disabled})
                        })
                        .collect())
                })
            }
            ("loader/reload_plugin", [Value::String(name)]) => {
                let folder = self.folder(name)?;
                let me = self.clone();
                self.queue(name, async move { me.load(&folder, Why::Asked).await });
                Some(Ok(Value::Null))
            }
            // only the setting: it takes effect at the next start
            ("utilities/set_all_plugins_disabled", []) => {
                let names: Vec<Value> = {
                    let state = lock(&self.state);
                    if !state.ready {
                        return None;
                    }
                    state
                        .list
                        .iter()
                        .map(|(p, _)| p.name.clone().into())
                        .collect()
                };
                let written = self.settings(|s| {
                    let mut disabled = disabled_plugins(s);
                    for name in names {
                        if !disabled.contains(&name) {
                            disabled.push(name);
                        }
                    }
                    s.set("disabled_plugins", disabled.into())
                })?;
                Some(written.map(|()| Value::Null).map_err(RouteError::io))
            }
            _ => None,
        }
    }

    /// Starts a call that is answered when the plugin has started or stopped; `false`: not one, or the backend's.
    pub(crate) fn start_call(&self, route: &str, args: &[Value], id: i64, token: u64) -> bool {
        let [Value::String(name)] = args else {
            return false;
        };
        let me = self.clone();
        let plugin = name.clone();
        let answer = move |me: &Self, result: Result<(), RouteError>| {
            let text = reply(id, result.map(|()| Value::Null));
            lock(&me.processes.frontend).finish(id, token, text);
        };
        match route {
            "utilities/disable_plugin" if self.folder(name).is_some() => {
                self.queue(name, async move {
                    let result = me.disable(&plugin).await;
                    answer(&me, result);
                });
            }
            "utilities/enable_plugin" if lock(&self.state).ready => {
                let root = self.root.as_ref().map(|r| r.join("plugins"));
                let Some(folder) = root.and_then(|r| installed::find(&r, name)) else {
                    return false;
                };
                self.queue(name, async move {
                    let result = me.enable(&plugin, &folder).await;
                    answer(&me, result);
                });
            }
            _ => return false,
        }
        true
    }

    // ---- operations: one at a time per plugin ----

    /// Runs `job` after the ones already waiting for this plugin; other plugins do not wait for it.
    pub(crate) fn queue(&self, name: &str, job: impl Future<Output = ()> + Send + 'static) {
        let mut state = lock(&self.state);
        let queue = state.queues.entry(name.to_owned()).or_insert_with(|| {
            let (tx, mut jobs) = mpsc::unbounded_channel::<Job>();
            tokio::spawn(async move {
                while let Some(job) = jobs.recv().await {
                    job.await;
                }
            });
            tx
        });
        let _ = queue.send(Box::pin(job));
    }

    /// After the installer put a plugin into `folder`.
    pub(crate) async fn load_again(&self, folder: &str) {
        self.load(folder, Why::Asked).await;
    }

    /// The plugin is gone from the backend.
    pub(crate) fn forget(&self, name: &str) {
        lock(&self.state).list.retain(|(p, _)| p.name != name);
        self.forget_crashes(name);
        self.states.running(name);
    }

    /// The name of the plugin loaded from `folder`.
    pub(crate) fn name_of(&self, folder: &str) -> Option<String> {
        let state = lock(&self.state);
        let (plugin, _) = state.list.iter().find(|(p, _)| p.folder == folder)?;
        Some(plugin.name.clone())
    }

    /// Loads the plugin in `folder`, also one that runs already. Problems are only logged, as in Decky.
    async fn load(&self, folder: &str, why: Why) {
        let Some(root) = &self.root else { return };
        let plugin = match installed::read(&root.join("plugins"), folder) {
            Ok(plugin) => plugin,
            Err(e) => return eprintln!("core: Could not load {folder}: {e}"),
        };
        let name = plugin.name.clone();
        let disabled = self.is_disabled(&name);
        let loaded = {
            let state = lock(&self.state);
            let found = state.list.iter().find(|(p, _)| p.name == name);
            found.map(|(p, _)| p.changed)
        };
        if why == Why::FileChanged && loaded == Some(plugin.changed) {
            return; // installed or reloaded just now
        }
        if why == Why::FileChanged && !disabled && !plugin.debug && loaded.is_some() {
            return eprintln!(
                "core: Plugin {name} is already loaded and has requested to not be re-loaded"
            );
        }
        if why != Why::Crashed {
            self.forget_crashes(&name);
        }
        let msg = json!({"type": "load_plugin", "folder": folder, "start": !disabled});
        if let Err(e) = self.ask(msg).await {
            return eprintln!("core: Could not load {folder}: {e}");
        }
        let args = json!([name, plugin.version, plugin.load_type, true, 15000]);
        self.put(plugin, disabled);
        if !disabled {
            self.event("loader/import_plugin", args);
        }
    }

    async fn disable(&self, name: &str) -> Result<(), RouteError> {
        let changed = self.settings(|s| {
            let mut disabled = disabled_plugins(s);
            if disabled.iter().any(|n| n == name) {
                return Ok(false);
            }
            disabled.push(name.into());
            s.set("disabled_plugins", disabled.into()).map(|()| true)
        });
        if !settings_result(changed)? {
            return Ok(());
        }
        if let Some((_, disabled)) = lock(&self.state)
            .list
            .iter_mut()
            .find(|(p, _)| p.name == name)
        {
            *disabled = true;
        }
        if let Err(e) = self.ask(json!({"type": "stop_plugin", "name": name})).await {
            eprintln!("core: could not stop {name}: {e}");
        }
        self.forget_crashes(name);
        self.states.running(name); // nothing to show about it any more
        self.event("loader/disable_plugin", json!([name]));
        Ok(())
    }

    async fn enable(&self, name: &str, folder: &str) -> Result<(), RouteError> {
        let written = self.settings(|s| {
            let mut disabled = disabled_plugins(s);
            match disabled.iter().position(|n| n == name) {
                Some(i) => {
                    disabled.remove(i);
                    s.set("disabled_plugins", disabled.into())
                }
                None => Ok(()),
            }
        });
        settings_result(written)?;
        self.load(folder, Why::Asked).await;
        Ok(())
    }

    /// A request to the backend connected now.
    pub(crate) async fn ask(&self, msg: Value) -> Result<(), String> {
        let backend = lock(&self.state).backend.clone();
        let result = match backend {
            Some(backend) => self.request(&backend, msg).await,
            None => None,
        };
        result.unwrap_or_else(|| Err("no connection to the backend".into()))
    }

    /// `None`: the connection was lost first.
    async fn request(&self, backend: &Arc<Backend>, msg: Value) -> Option<Result<(), String>> {
        if !lock(&self.state).host {
            return backend.request(msg).await;
        }
        let name = msg["name"].as_str().unwrap_or_default();
        match (msg["type"].as_str(), msg["folder"].as_str()) {
            (Some("load_plugin"), Some(folder)) => {
                return self.run(backend, folder, msg["start"] == true).await;
            }
            #[cfg(unix)]
            (Some("remove_plugin"), _) => self.processes.announce_uninstall(name).await,
            _ => {} // stop_plugin
        }
        self.end(backend, name).await.map(Ok)
    }

    /// Has the host run the plugin in `folder` instead of its process from before; without `start` only that one ends.
    async fn run(
        &self,
        backend: &Arc<Backend>,
        folder: &str,
        start: bool,
    ) -> Option<Result<(), String>> {
        let Some(plugins) = self.plugins_dir() else {
            return Some(Err("no plugins folder".into()));
        };
        let plugin = match installed::read(&plugins, folder) {
            Ok(plugin) => plugin,
            Err(e) => return Some(Err(e)),
        };
        let home = host_user::unprivileged_path().or_else(|| self.root());
        let (dir, name) = (plugins.clone(), folder.to_owned());
        let prepared = tokio::task::spawn_blocking(move || {
            owners::prepare(&dir, &name, &home.unwrap_or_default())
        });
        match prepared.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Some(Err(e.to_string())),
            Err(e) => return Some(Err(e.to_string())),
        }
        self.end(backend, &plugin.name).await?;
        if !start {
            return Some(Ok(()));
        }
        let label = plugin.label();
        if plugin.passive {
            eprintln!("core: Plugin {label} is passive");
        } else {
            let msg = json!({
                "type": "start", "name": plugin.name, "flags": plugin.flags, "file": plugins.join(folder).join("main.py"),
                "folder": folder, "plugins": plugins, "version": plugin.version, "author": plugin.author,
                "api_version": plugin.api_version,
            });
            if let Err(e) = backend.request(msg).await? {
                return Some(Err(e));
            }
        }
        eprintln!("core: Loaded {label}");
        Some(Ok(()))
    }

    /// Ends the plugin's process, if it has one, and waits for that; the host kills it after 5 s.
    async fn end(&self, backend: &Arc<Backend>, name: &str) -> Option<()> {
        let (tx, ended) = oneshot::channel();
        let pid = {
            let mut state = lock(&self.state);
            let Some(pid) = state.pids.get(name).copied() else {
                return Some(());
            };
            state.ending.insert(pid, tx);
            pid
        };
        self.processes.stopped(name);
        backend.send(&json!({"type": "stop", "pid": pid}));
        ended.await.ok()
    }

    /// Only the Python host is there: nobody answers what the core does not.
    pub(crate) fn hosted(&self) -> bool {
        lock(&self.state).host
    }

    /// Why the plugin cannot take a call, in Decky's words; `None`: there is no such plugin.
    pub(crate) fn refused_call(&self, name: &str, method: &str) -> Option<String> {
        let state = lock(&self.state);
        let (plugin, disabled) = state.list.iter().find(|(p, _)| p.name == name)?;
        Some(if method.starts_with('_') {
            let label = plugin.label();
            format!("Plugin {label} tried to call private method {method}")
        } else if plugin.passive {
            "This plugin is passive (aka does not implement main.py)".into()
        } else if *disabled {
            STOPPED.into()
        } else {
            CRASHED.into()
        })
    }

    /// Whatever the core leaves to the backend is answered. The host answers nothing, so then it is enough that the
    /// plugins are started.
    pub(crate) async fn answers(&self, backend: std::net::SocketAddr) -> bool {
        let (host, ready) = {
            let state = lock(&self.state);
            (state.host, state.ready)
        };
        match host {
            true => ready,
            false => tokio::net::TcpStream::connect(backend).await.is_ok(),
        }
    }

    pub(crate) fn event(&self, event: &str, args: Value) {
        let text = json!({"type": 5, "event": event, "args": args}).to_string();
        lock(&self.processes.frontend).event(text);
    }

    /// The folder of a loaded plugin.
    pub(crate) fn folder(&self, name: &str) -> Option<String> {
        let state = lock(&self.state);
        let (plugin, _) = state.list.iter().find(|(p, _)| p.name == name)?;
        Some(plugin.folder.clone())
    }

    fn put(&self, plugin: Plugin, disabled: bool) {
        let mut state = lock(&self.state);
        state.list.retain(|(p, _)| p.name != plugin.name);
        state.list.push((plugin, disabled));
    }

    fn forget_crashes(&self, name: &str) {
        let mut state = lock(&self.state);
        state.restarts.remove(name);
        state.supervisor.forget(name);
    }

    // ---- the backend ----

    /// A backend connected: the first message says what the core does.
    pub fn connected(&self, backend: &Arc<Backend>) {
        let protocol = if self.root.is_some() { 3 } else { 2 };
        let updates = self.updates.load(Ordering::Relaxed);
        let steam = self.steam.load(Ordering::Relaxed);
        backend.send(
            &json!({"type": "hello", "protocol": protocol, "updates": updates, "steam": steam}),
        );
        let mut state = lock(&self.state);
        state.backend = Some(backend.clone());
        state.ending.clear();
    }

    /// Starts the installed plugins one after another, in the order the folder lists them. A disabled one is only
    /// made known to the backend, which serves its files.
    async fn start_plugins(self, backend: Arc<Backend>) {
        let Some(root) = &self.root else { return };
        if lock(&self.state).host
            && let Err(e) = owners::plugins_folder(&root.join("plugins"))
        {
            eprintln!("core: cannot prepare the plugins folder: {e}");
        }
        if self.hosted() {
            let debugging = self.settings(|s| s.get("cef_forward") == Some(&true.into()));
            let route = match debugging {
                Some(true) => "utilities/allow_remote_debugging",
                _ => "utilities/disallow_remote_debugging",
            };
            if let Some(task) = Task::of(route) {
                tokio::spawn(task.run());
            }
        }
        loop {
            let next = lock(&self.state)
                .to_start
                .get_or_insert_with(|| {
                    installer::clean_up(&root.join("plugins"));
                    installed::scan(&root.join("plugins")).into()
                })
                .front()
                .cloned();
            let Some(plugin) = next else { break };
            let disabled = self.is_disabled(&plugin.name);
            let msg = json!({"type": "load_plugin", "folder": plugin.folder, "start": !disabled});
            let Some(result) = self.request(&backend, msg).await else {
                return; // the next connection goes on with this plugin
            };
            if let Some(left) = &mut lock(&self.state).to_start {
                left.pop_front();
            }
            match result {
                Ok(()) => self.put(plugin, disabled),
                Err(e) => eprintln!("core: Could not load {}: {e}", plugin.folder),
            }
        }
        let order: Vec<Value> = {
            let mut state = lock(&self.state);
            state.ready = true;
            let names = state.list.iter().map(|(p, _)| p.name.clone().into());
            names.collect()
        };
        let written = self.settings(|s| match s.get("pluginOrder") {
            None | Some(Value::Null) => s.set("pluginOrder", order.into()),
            _ => Ok(()),
        });
        if let Some(Err(e)) = written {
            eprintln!("core: cannot write the plugin order: {e}");
        }
        if self.hosted()
            && let Some(identity) = self.identity()
        {
            crate::updater::channel(&self, &identity.version);
        }
        #[cfg(target_os = "linux")]
        if self.hosted() && std::env::var("LIVE_RELOAD").map_or(true, |v| v == "1") {
            tokio::spawn(self.clone().reload_changed());
        }
        // the backend opens its port now, so nobody sees half of the plugins
        backend.send(&json!({"type": "plugins_started"}));
    }

    /// Loads plugins again when their files change, and new ones. Not in the first seconds, as in Decky.
    #[cfg(target_os = "linux")]
    async fn reload_changed(self) {
        const START: Duration = Duration::from_secs(10);
        /// A plugin is copied file by file.
        const QUIET: Duration = Duration::from_millis(500);
        tokio::time::sleep(START).await;
        let Some(plugins) = self.plugins_dir() else {
            return;
        };
        let (send, mut changed) = mpsc::unbounded_channel();
        if let Err(e) = crate::watcher::start(&plugins, send) {
            return eprintln!("core: changes of plugin files are not noticed: {e}");
        }
        eprintln!("core: Hot reload enabled");
        while let Some(folder) = changed.recv().await {
            let mut folders = vec![folder];
            while let Ok(Some(folder)) = tokio::time::timeout(QUIET, changed.recv()).await {
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
            for folder in folders {
                if !plugins.join(&folder).join("plugin.json").is_file() {
                    continue;
                }
                match installed::read(&plugins, &folder) {
                    Ok(plugin) => {
                        let me = self.clone();
                        self.queue(&plugin.name, async move {
                            me.load(&folder, Why::FileChanged).await;
                        });
                    }
                    Err(e) => eprintln!("core: Could not load {folder}: {e}"),
                }
            }
        }
    }

    pub fn on_message(&self, backend: &Arc<Backend>, msg: &Value) {
        let name = msg["name"].as_str().unwrap_or_default();
        let pid = msg["pid"].as_i64();
        match msg["type"].as_str() {
            Some("hello") => {
                eprintln!("core: backend connected (protocol {})", msg["protocol"]);
                if let (Some(token), Some(agent)) =
                    (msg["token"].as_str(), msg["user_agent"].as_str())
                {
                    let text = |key: &str| msg[key].as_str().unwrap_or_default().to_owned();
                    lock(&self.state).identity = Some(Identity {
                        token: token.to_owned(),
                        user_agent: agent.to_owned(),
                        version: text("version"),
                        repo: text("repo"),
                        branch: text("branch"),
                        pr: text("pr"),
                        files: msg["files"].as_str().map(PathBuf::from),
                    });
                }
                let protocol = msg["protocol"].as_u64().unwrap_or(0);
                lock(&self.state).host = protocol >= 4;
                if protocol >= 3 {
                    tokio::spawn(self.clone().start_plugins(backend.clone()));
                }
            }
            Some("done" | "start_failed") => backend.done(msg),
            Some("import_plugin") => self.import(backend.clone(), msg),
            Some("plugin_removed") => self.forget(name),
            Some("plugin_started") if !name.is_empty() => {
                if let Some(pid) = pid
                    && lock(&self.state).pids.insert(name.to_owned(), pid) == Some(pid)
                {
                    return; // reported again after the channel reconnected
                }
                #[cfg(unix)]
                if let Some(socket) = msg["socket"].as_str() {
                    let label = msg["label"].as_str().unwrap_or(name);
                    self.processes.started(name, label, socket.into());
                }
                self.states.running(name);
                backend.done(msg); // the host's answer to `start`
            }
            Some("plugin_stopping") if !name.is_empty() => {
                if pid.is_some() && lock(&self.state).pids.get(name).copied() == pid {
                    self.processes.stopped(name);
                }
            }
            Some("plugin_exited") if !name.is_empty() => {
                // it may have ended on its own just before the host was asked to end it
                let waiting = pid.and_then(|pid| lock(&self.state).ending.remove(&pid));
                let expected = waiting.is_some() || msg["expected"].as_bool().unwrap_or(true);
                self.exited(name, pid, expected, &msg["code"]);
                if let Some(waiting) = waiting {
                    let _ = waiting.send(());
                }
            }
            _ => {} // unknown types: the backend may be newer
        }
    }

    /// The installer put a plugin into `folder`, or a file in it changed (`refresh`).
    fn import(&self, backend: Arc<Backend>, msg: &Value) {
        let folder = msg["folder"].as_str().unwrap_or_default().to_owned();
        let why = match msg["refresh"] {
            Value::Bool(true) => Why::FileChanged,
            _ => Why::Asked,
        };
        let done = json!({"type": "done", "id": msg["id"], "error": null});
        let Some(root) = &self.root else { return };
        match installed::read(&root.join("plugins"), &folder) {
            Ok(plugin) => {
                let me = self.clone();
                self.queue(&plugin.name, async move {
                    me.load(&folder, why).await;
                    backend.send(&done);
                });
            }
            Err(e) => {
                eprintln!("core: Could not load {folder}: {e}");
                backend.send(&done);
            }
        }
    }

    fn exited(&self, name: &str, pid: Option<i64>, expected: bool, code: &Value) {
        {
            let mut state = lock(&self.state);
            let current = state.pids.get(name).copied();
            if pid.is_some() && current.is_some() && current != pid {
                return; // an earlier process of a plugin that runs again
            }
            state.pids.remove(name);
        }
        if expected {
            self.processes.stopped(name);
        } else {
            self.processes.crashed(name);
        }
        let mut state = lock(&self.state);
        match state.supervisor.on_exit(name, expected, Instant::now()) {
            None => {}
            Some(Decision::GiveUp) => {
                self.states.stopped(name, DELAYS.len() + 1);
                eprintln!(
                    "core: plugin {name} crashed (exit {code}) too often, it stays stopped until it is reloaded"
                );
            }
            Some(Decision::RestartAfter(delay)) => {
                self.states.restarting(name, delay);
                eprintln!("core: plugin {name} crashed (exit {code}), restarting it in {delay:?}");
                state.crashes += 1;
                let crash = state.crashes;
                state.restarts.insert(name.to_owned(), crash);
                let (me, name) = (self.clone(), name.to_owned());
                tokio::spawn(async move {
                    tokio::time::sleep(delay).await;
                    let (plugin, job) = (name.clone(), me.clone());
                    me.queue(&name, async move { job.restart(&plugin, crash).await });
                });
            }
        }
    }

    async fn restart(&self, name: &str, crash: u64) {
        {
            let mut state = lock(&self.state);
            if state.restarts.get(name) != Some(&crash) {
                return; // reloaded, disabled or removed meanwhile
            }
            state.restarts.remove(name);
        }
        if let Some(folder) = self.folder(name) {
            self.load(&folder, Why::Crashed).await;
        }
    }
}

fn disabled_plugins(settings: &Settings) -> Vec<Value> {
    match settings.get("disabled_plugins") {
        Some(Value::Array(names)) => names.clone(),
        _ => vec![],
    }
}

fn settings_result<T>(result: Option<std::io::Result<T>>) -> Result<T, RouteError> {
    result
        .unwrap_or_else(|| Err(std::io::Error::other("cannot open loader settings")))
        .map_err(RouteError::io)
}
