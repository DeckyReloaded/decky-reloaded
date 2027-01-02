//! The installed plugins: which exist, which run, and everything that changes that (docs/design/plugin-host.md,
//! "Step 4"). The Python host makes and ends their processes when told; `host.rs` is the connection to it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use drl_settings::Settings;
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::host_user;
use crate::installed::{self, Plugin};
use crate::installer;
use crate::owners;
use crate::plugins::{CRASHED, Processes, STOPPED, lock};
use crate::requests::Identity;
use crate::routes::{Answer, RouteError};
use crate::safe_mode::SafeMode;
use crate::supervisor::{DELAYS, Decision, PluginStates, Supervisor};
use crate::system::Task;

/// A loader that runs this long with its plugins has not failed to start.
const WORKS_AFTER: Duration = Duration::from_secs(60);
/// In the trusted settings (`Manager::trusted`): where a plugin was installed from, by its name.
pub(crate) const ORIGINS: &str = "drl_plugin_origins";
const GONE: &str = "the Python host is gone";
/// The exit code a backend in Rust ends with to be started again at once (`EX_TEMPFAIL`).
pub const RESTART_CODE: i64 = 75;
const RESTART_AGAIN: Duration = Duration::from_secs(10);
/// How often a locked home folder is tried again.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

type Pending = HashMap<u64, oneshot::Sender<Result<(), String>>>;
type Job = Pin<Box<dyn Future<Output = ()> + Send>>;

pub(crate) fn object(settings: &Settings, key: &str) -> Map<String, Value> {
    match settings.get(key) {
        Some(Value::Object(object)) => object.clone(),
        _ => Map::new(),
    }
}

/// The connection to the Python host.
pub struct Host {
    lines: mpsc::UnboundedSender<String>,
    /// Starts waiting for their answer, by id; `None` once the connection is lost.
    pending: Mutex<Option<Pending>>,
    next_id: AtomicU64,
}

impl Host {
    /// The receiver gets the lines to write to the host.
    pub fn new() -> (Arc<Self>, mpsc::UnboundedReceiver<String>) {
        let (lines, to_write) = mpsc::unbounded_channel();
        let host = Self {
            lines,
            pending: Mutex::new(Some(HashMap::new())),
            next_id: AtomicU64::new(1),
        };
        (Arc::new(host), to_write)
    }

    fn send(&self, msg: &Value) {
        let _ = self.lines.send(format!("{msg}\n")); // connection lost: `lost` drops what waits for an answer
    }

    /// Has the host start a plugin and waits until it has, or could not.
    async fn start(&self, mut msg: Value) -> Result<(), String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        msg["id"] = id.into();
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).as_mut().ok_or(GONE)?.insert(id, tx);
        self.send(&msg);
        rx.await.unwrap_or_else(|_| Err(GONE.into()))
    }

    fn done(&self, msg: &Value) {
        let waiting = msg["id"]
            .as_u64()
            .and_then(|id| lock(&self.pending).as_mut()?.remove(&id));
        if let Some(tx) = waiting {
            let _ = tx.send(msg["error"].as_str().map_or(Ok(()), |e| Err(e.to_owned())));
        }
    }
}

#[derive(Default)]
struct State {
    supervisor: Supervisor,
    /// The process that runs each plugin now: on a reload the old one's end may be reported after the new one's start.
    pids: HashMap<String, i64>,
    /// The start message of each backend that waits for its first call.
    asleep: HashMap<String, Value>,
    /// Crashed plugins waiting for their restart, with the number of the crash. Reloading, disabling or removing the
    /// plugin meanwhile takes it out.
    restarts: HashMap<String, u64>,
    crashes: u64,
    /// When each backend in Rust last asked for its own restart: a second one within `RESTART_AGAIN` is a crash.
    asked_restart: HashMap<String, Instant>,
    /// The host connected now.
    host: Option<Arc<Host>>,
    /// Processes the host was asked to end, and who waits for that.
    ending: HashMap<i64, oneshot::Sender<()>>,
    identity: Option<Identity>,
    /// Loaded plugins in Decky's order, a plugin loaded again last, and whether each is disabled.
    list: Vec<(Plugin, bool)>,
    /// Every plugin was started: the list is complete.
    ready: bool,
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
    /// The folder with `plugins` and `settings`.
    root: PathBuf,
    /// The plugins' files. Installed, a folder only root can change (`DRL_PLUGINS_PATH`, docs/security.md), and
    /// `~/homebrew/plugins` a link to it; else `root/plugins`, as in Decky.
    plugins: PathBuf,
    /// Never held while a plugin is called through `processes`: a call comes in with the frontend's lock held and then takes
    /// this one. Sending events is fine.
    state: Arc<Mutex<State>>,
    /// Held while loader.json is read and written.
    settings: Arc<Mutex<()>>,
    /// Where what decides about root is kept, out of the user's reach: `/var/lib/decky-reloaded` once installed.
    trusted: Arc<OnceLock<PathBuf>>,
    pub states: PluginStates,
    pub processes: Processes,
    pub safe_mode: SafeMode,
}

impl Manager {
    pub fn new(root: PathBuf) -> Self {
        let plugins = std::env::var_os("DRL_PLUGINS_PATH")
            .map_or_else(|| root.join("plugins"), PathBuf::from);
        Self {
            root,
            plugins,
            state: Arc::default(),
            settings: Arc::default(),
            trusted: Arc::default(),
            states: PluginStates::default(),
            processes: Processes::default(),
            safe_mode: SafeMode::default(),
        }
    }

    /// Runs `f` on loader.json, read fresh: plugins and people change it too. `None`: it is not readable.
    pub fn settings<R>(&self, f: impl FnOnce(&mut Settings) -> R) -> Option<R> {
        let dir = self.root.join("settings");
        let _held = lock(&self.settings);
        match Settings::open(&dir, "loader") {
            Ok(mut settings) => Some(f(&mut settings)),
            Err(e) => {
                eprintln!("core: cannot open loader settings: {e}");
                None
            }
        }
    }

    /// Keeps the plugins' origins (where updates may come from) and a waiting backup in `dir`, which only root can
    /// change; origins found in loader.json move there once.
    pub fn keep_trusted_in(&self, dir: PathBuf) {
        if self.trusted.set(dir).is_err() {
            return;
        }
        let Some(Some(origins)) = self.settings(|s| s.get(ORIGINS).cloned()) else {
            return;
        };
        let moved = self.trusted(|t| match t.get(ORIGINS) {
            Some(_) => Ok(()),
            None => t.set(ORIGINS, origins),
        });
        if let Some(Ok(())) = moved {
            let _ = self.settings(|s| s.remove(ORIGINS));
        }
    }

    /// Runs `f` on the loader's trusted settings, read fresh; without a trusted folder (tests, a loader run by hand)
    /// they are in loader.json.
    pub(crate) fn trusted<R>(&self, f: impl FnOnce(&mut Settings) -> R) -> Option<R> {
        let Some(dir) = self.trusted.get() else {
            return self.settings(f);
        };
        let _held = lock(&self.settings);
        match Settings::open(dir, "trusted") {
            Ok(mut settings) => Some(f(&mut settings)),
            Err(e) => {
                eprintln!("core: cannot open the trusted settings: {e}");
                None
            }
        }
    }

    /// The folder of a backup waiting for the next start.
    pub(crate) fn pending_dir(&self) -> PathBuf {
        self.trusted.get().cloned().unwrap_or_else(|| self.home())
    }

    pub(crate) fn identity(&self) -> Option<Identity> {
        lock(&self.state).identity.clone()
    }

    /// The folder with the plugins' `settings`, `data` and `logs`.
    pub(crate) fn home(&self) -> PathBuf {
        host_user::unprivileged_path().unwrap_or_else(|| self.root.clone())
    }

    pub(crate) fn plugins_dir(&self) -> PathBuf {
        self.plugins.clone()
    }

    /// Where earlier versions of plugins are kept: next to the plugins, on their file system and out of their folder.
    pub(crate) fn beside_plugins(&self) -> PathBuf {
        self.plugins
            .parent()
            .map_or_else(|| self.home(), Path::to_path_buf)
    }

    /// Every plugin was started.
    pub(crate) fn ready(&self) -> bool {
        lock(&self.state).ready
    }

    pub(crate) fn is_disabled(&self, name: &str) -> bool {
        self.settings(|s| disabled_plugins(s).iter().any(|n| n == name))
            .unwrap_or(false)
    }

    // ---- routes ----

    /// The answer to a call about the plugins that needs no waiting; `None`: not one, or one to refuse.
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
            ("drl/safe_mode", []) => Some(Ok(self.safe_mode.value())),
            ("drl/about", []) => {
                let identity = self.identity()?;
                let version = identity.version.trim_start_matches('v');
                Some(Ok(json!({"version": version})))
            }
            ("drl/careful", []) => Some(Ok(self.safe_mode.careful().into())),
            ("drl/loading_plugin", [Value::String(_) | Value::Null]) => {
                self.safe_mode.set_loading(args[0].as_str());
                Some(Ok(Value::Null))
            }
            ("drl/leave_safe_mode", [Value::String(_) | Value::Null]) => {
                Some(self.leave_safe_mode(args[0].as_str()).map(|()| Value::Null))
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
                let written = settings_result(self.settings(|s| {
                    let mut disabled = disabled_plugins(s);
                    for name in names {
                        if !disabled.contains(&name) {
                            disabled.push(name);
                        }
                    }
                    s.set("disabled_plugins", disabled.into())
                }));
                Some(written.map(|()| Value::Null))
            }
            _ => None,
        }
    }

    /// The answer comes when the plugin has started or stopped; `None`: no such route, or a call to refuse.
    pub(crate) fn later(&self, route: &str, args: &[Value]) -> Option<Answer> {
        let [Value::String(name)] = args else {
            return None;
        };
        let (me, plugin) = (self.clone(), name.clone());
        match route {
            "utilities/disable_plugin" if self.folder(name).is_some() => {
                Some(self.queued(name, async move { me.disable(&plugin).await }))
            }
            "utilities/enable_plugin" if self.ready() => {
                let folder = installed::find(&self.plugins_dir(), name)?;
                Some(self.queued(name, async move { me.enable(&plugin, &folder).await }))
            }
            _ => None,
        }
    }

    // ---- operations: one at a time per plugin ----

    /// `queue`, and an answer when it is done.
    /// Starts a backend that waits for its first call; nothing to do for any other plugin. `true`: it was started now.
    async fn wake(&self, name: &str) -> Result<bool, String> {
        let (host, msg) = {
            let state = lock(&self.state);
            let Some(msg) = state.asleep.get(name) else {
                return Ok(false);
            };
            (state.host.clone(), msg.clone())
        };
        host.ok_or(GONE)?.start(msg).await?;
        lock(&self.state).asleep.remove(name);
        Ok(true)
    }

    /// A call for a backend that has not started: starts it, then `send` passes the call on. In the plugin's queue, so
    /// calls stay in order. `false`: it does not wait for a call.
    pub(crate) fn wake_for(&self, name: &str, send: impl FnOnce() + Send + 'static) -> bool {
        if !lock(&self.state).asleep.contains_key(name) {
            return false;
        }
        let (me, plugin) = (self.clone(), name.to_owned());
        self.queue(name, async move {
            if let Err(e) = me.wake(&plugin).await {
                eprintln!("core: {plugin} did not start: {e}");
            }
            send();
        });
        true
    }

    pub(crate) fn queued(
        &self,
        name: &str,
        job: impl Future<Output = Result<(), RouteError>> + Send + 'static,
    ) -> Answer {
        let (tx, done) = oneshot::channel();
        self.queue(name, async move {
            let _ = tx.send(job.await);
        });
        let gone = || RouteError::io(std::io::Error::other("it was not finished"));
        Box::pin(async move { done.await.map_err(|_| gone())?.map(|()| Value::Null) })
    }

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

    /// The plugin is gone.
    pub(crate) fn forget(&self, name: &str) {
        lock(&self.state).list.retain(|(p, _)| p.name != name);
        self.forget_crashes(name);
        self.states.running(name);
    }

    pub(crate) fn loaded(&self) -> Vec<Plugin> {
        let state = lock(&self.state);
        state.list.iter().map(|(p, _)| p.clone()).collect()
    }

    /// Every plugin found so far, also before all are started: name, version, and whether it is off.
    pub(crate) fn listed(&self) -> Vec<(String, String, bool)> {
        let state = lock(&self.state);
        let version = |p: &Plugin| p.version.as_str().unwrap_or_default().to_owned();
        let list = state.list.iter();
        list.map(|(p, off)| (p.name.clone(), version(p), *off))
            .collect()
    }

    /// The plugins the panel loads.
    pub(crate) fn turned_on(&self) -> Vec<String> {
        let state = lock(&self.state);
        let on = state.list.iter().filter(|(_, off)| !off);
        on.map(|(p, _)| p.name.clone()).collect()
    }

    /// The name of the plugin loaded from `folder`.
    pub(crate) fn name_of(&self, folder: &str) -> Option<String> {
        let state = lock(&self.state);
        let (plugin, _) = state.list.iter().find(|(p, _)| p.folder == folder)?;
        Some(plugin.name.clone())
    }

    /// Loads the plugin in `folder`, also one that runs already. Problems are only logged, as in Decky.
    async fn load(&self, folder: &str, why: Why) {
        if let Err(e) = self.try_load(folder, why).await {
            eprintln!("core: Could not load {folder}: {e}");
        }
    }

    async fn try_load(&self, folder: &str, why: Why) -> Result<(), String> {
        let plugin = installed::read(&self.plugins_dir(), folder)?;
        let name = plugin.name.clone();
        let disabled = self.is_off(&name);
        let loaded = {
            let state = lock(&self.state);
            let found = state.list.iter().find(|(p, _)| p.name == name);
            found.map(|(p, _)| p.changed)
        };
        if why == Why::FileChanged && loaded == Some(plugin.changed) {
            return Ok(()); // installed or reloaded just now
        }
        if why == Why::FileChanged && !disabled && !plugin.debug && loaded.is_some() {
            eprintln!(
                "core: Plugin {name} is already loaded and has requested to not be re-loaded"
            );
            return Ok(());
        }
        if why != Why::Crashed {
            self.forget_crashes(&name);
        }
        // Changed files may be the work of a program the plugin started to update itself.
        let clean = why != Why::FileChanged;
        self.run(&plugin, !disabled, clean).await?;
        if why == Why::Crashed {
            self.wake(&name).await?; // it had been called before
        }
        let (event, args) = match disabled {
            // it stays off; the panel learns that it is here, and its version
            true => {
                let version = plugin.version.as_str().unwrap_or_default();
                ("loader/disable_plugin", json!([name, version]))
            }
            false => {
                let args = json!([name, plugin.version, plugin.load_type, true, 15000]);
                ("loader/import_plugin", args)
            }
        };
        self.put(plugin, disabled);
        self.event(event, args);
        Ok(())
    }

    pub(crate) async fn disable(&self, name: &str) -> Result<(), RouteError> {
        let changed = self.settings(|s| {
            let mut disabled = disabled_plugins(s);
            if disabled.iter().any(|n| n == name) {
                return Ok(false);
            }
            disabled.push(name.into());
            s.set("disabled_plugins", disabled.into()).map(|()| true)
        });
        let changed = settings_result(changed)?;
        let was_on = {
            let mut state = lock(&self.state);
            let found = state.list.iter_mut().find(|(p, _)| p.name == name);
            found.is_some_and(|(_, disabled)| !std::mem::replace(disabled, true))
        };
        if !changed && !was_on {
            return Ok(());
        }
        self.end(name, true).await;
        self.let_go(name);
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
        self.let_go(name);
        self.load(folder, Why::Asked).await;
        Ok(())
    }

    // ---- safe mode ----

    /// Disabled by the user, or held back by safe mode.
    pub(crate) fn is_off(&self, name: &str) -> bool {
        self.is_disabled(name) || self.safe_mode.holds(name)
    }

    /// Safe mode no longer holds it back: turned on, disabled or uninstalled by the user.
    pub(crate) fn let_go(&self, name: &str) {
        if self.safe_mode.release(name) {
            self.event("drl/safe_mode", json!([null]));
        }
    }

    /// Ends every plugin and holds it back: Steam failed again and again (`steam`), or the user asked (`user`).
    pub async fn enter_safe_mode(&self, reason: &str) {
        let running = self.turned_on();
        if !self.safe_mode.hold(reason, &running) {
            return;
        }
        self.event("drl/safe_mode", json!([self.safe_mode.value()]));
        eprintln!("core: safe mode, the plugins are held back until the user turns them on");
        let mut ended = vec![];
        for name in running {
            let (me, plugin) = (self.clone(), name.clone());
            let (tx, rx) = oneshot::channel::<()>();
            ended.push(rx);
            self.queue(&name, async move {
                let _tx = tx; // dropped at the end
                if !me.safe_mode.holds(&plugin) {
                    return; // turned on again meanwhile
                }
                me.end(&plugin, true).await;
                me.forget_crashes(&plugin);
                me.states.running(&plugin);
                let mut state = lock(&me.state);
                if let Some((_, off)) = state.list.iter_mut().find(|(p, _)| p.name == plugin) {
                    *off = true;
                }
            });
        }
        for ended in ended {
            let _ = ended.await;
        }
    }

    /// Turns on what safe mode held back; `except`: this one is disabled instead.
    pub(crate) fn leave_safe_mode(&self, except: Option<&str>) -> Result<(), RouteError> {
        if let Some(name) = except.filter(|name| !self.is_disabled(name)) {
            settings_result(self.settings(|s| {
                let mut disabled = disabled_plugins(s);
                disabled.push(name.into());
                s.set("disabled_plugins", disabled.into())
            }))?;
        }
        if let Some(name) = except {
            // the user may have turned it on by now
            let (me, plugin) = (self.clone(), name.to_owned());
            self.queue(name, async move {
                let _ = me.disable(&plugin).await;
            });
        }
        for name in self.safe_mode.release_all() {
            if let Some(folder) = self.folder(&name)
                && except != Some(&name)
            {
                let me = self.clone();
                self.queue(&name, async move { me.load(&folder, Why::Asked).await });
            }
        }
        self.event("drl/safe_mode", json!([null]));
        Ok(())
    }

    /// Runs the plugin instead of its process from before; without `start` only that one ends.
    async fn run(&self, plugin: &Plugin, start: bool, clean: bool) -> Result<(), String> {
        let plugins = self.plugins_dir();
        let (dir, folder, home) = (plugins.clone(), plugin.folder.clone(), self.home());
        tokio::task::spawn_blocking(move || owners::prepare(&dir, &folder, &home))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        self.end(&plugin.name, clean).await;
        if !start {
            return Ok(());
        }
        let label = plugin.label();
        if plugin.passive {
            eprintln!("core: Plugin {label} is passive");
        } else {
            let msg = json!({
                "type": "start", "name": plugin.name, "flags": plugin.flags, "file": plugins.join(&plugin.folder).join("main.py"),
                "folder": plugin.folder, "plugins": plugins, "shown": self.home().join("plugins"), "version": plugin.version, "author": plugin.author,
                "api_version": plugin.api_version,
                "backend": plugin.backend.as_ref().map(|b| plugins.join(&plugin.folder).join(b)),
                "protocol": crate::installed::PROTOCOL,
            });
            if plugin.lazy {
                lock(&self.state).asleep.insert(plugin.name.clone(), msg);
                self.states.waiting(&plugin.name);
                eprintln!("core: Plugin {label} starts at its first call");
                return Ok(());
            }
            let host = lock(&self.state).host.clone();
            host.ok_or(GONE)?.start(msg).await?;
        }
        eprintln!("core: Loaded {label}");
        Ok(())
    }

    /// Ends the plugin's process, if it has one, and waits for that; the host kills it after 5 s. With `clean` the
    /// programs it leaves running are asked to end too.
    async fn end(&self, name: &str, clean: bool) {
        let (tx, ended) = oneshot::channel();
        let (host, pid) = {
            let mut state = lock(&self.state);
            if state.asleep.remove(name).is_some() {
                self.states.running(name); // nothing waits any more
            }
            let (Some(host), Some(pid)) = (state.host.clone(), state.pids.get(name).copied())
            else {
                return;
            };
            state.ending.insert(pid, tx);
            (host, pid)
        };
        self.processes.stopped(name);
        host.send(&json!({"type": "stop", "pid": pid, "clean": clean}));
        let _ = ended.await; // an error: the host is gone, and its plugins with it
    }

    /// Ends the plugin for good, so it also runs `_uninstall`.
    pub(crate) async fn end_for_good(&self, name: &str) {
        // `_uninstall` runs also for a backend that was never called
        let woken = self.wake(name).await.unwrap_or_else(|e| {
            eprintln!("core: {name} did not start to be uninstalled: {e}");
            false
        });
        #[cfg(unix)]
        self.processes.announce_uninstall(name, woken).await;
        #[cfg(not(unix))]
        let _ = woken;
        self.end(name, true).await;
    }

    /// Every running plugin and its process, which leads a group of its own.
    pub fn running(&self) -> HashMap<String, i64> {
        lock(&self.state).pids.clone()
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

    pub(crate) fn event(&self, event: &str, args: Value) {
        let text = json!({"type": 5, "event": event, "args": args}).to_string();
        self.processes.events.send(text);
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

    // ---- the host ----

    /// Starts the installed plugins one after another, in the order the folder lists them.
    async fn start_plugins(self) {
        home_unlocked(&self.home(), |home| fs::create_dir(home), LOOK_AGAIN).await;
        let plugins = self.plugins_dir();
        if let Err(e) = owners::plugins_folder(&plugins) {
            eprintln!("core: cannot prepare the plugins folder: {e}");
        }
        owners::link_from_home(&self.home(), &plugins);
        let debugging = self.settings(|s| s.get("cef_forward") == Some(&true.into()));
        let route = match debugging {
            Some(true) => "utilities/allow_remote_debugging",
            _ => "utilities/disallow_remote_debugging",
        };
        if let Some(task) = Task::of(route) {
            tokio::spawn(task.run());
        }
        installer::clean_up(&plugins);
        crate::backup::apply_pending(&self); // before any plugin runs: docs/design/backup.md
        let found = installed::scan(&plugins);
        let names = found.iter().map(|p| p.name.clone());
        self.safe_mode
            .plugins_found(names.filter(|name| !self.is_off(name)).collect());
        for plugin in found {
            let disabled = self.is_off(&plugin.name);
            match self.run(&plugin, !disabled, false).await {
                Ok(()) => self.put(plugin, disabled),
                Err(e) => eprintln!("core: Could not load {}: {e}", plugin.folder),
            }
        }
        let order: Vec<Value> = {
            let mut state = lock(&self.state);
            if state.host.is_none() {
                return; // the core ends too
            }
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
        if let Some(identity) = self.identity() {
            crate::updater::channel(&self, &identity.version);
        }
        let safe_mode = self.safe_mode.clone();
        tokio::spawn(async move {
            tokio::time::sleep(WORKS_AFTER).await;
            safe_mode.starts_well();
        });
        #[cfg(target_os = "linux")]
        tokio::spawn(crate::memory::watch(self.clone()));
        #[cfg(target_os = "linux")]
        if std::env::var("LIVE_RELOAD").map_or(true, |v| v == "1") {
            tokio::spawn(self.reload_changed());
        }
    }

    /// Loads plugins again when their files change, and new ones. Not in the first seconds, as in Decky.
    #[cfg(target_os = "linux")]
    async fn reload_changed(self) {
        const START: Duration = Duration::from_secs(10);
        /// A plugin is copied file by file.
        const QUIET: Duration = Duration::from_millis(500);
        tokio::time::sleep(START).await;
        let plugins = self.plugins_dir();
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

    /// The host is gone; what waits for it goes on.
    pub fn lost(&self, host: &Host) {
        *lock(&host.pending) = None;
        let mut state = lock(&self.state);
        state.host = None;
        state.ending.clear();
    }

    pub fn on_message(&self, host: &Arc<Host>, msg: &Value) {
        let text = |key: &str| msg[key].as_str().unwrap_or_default().to_owned();
        let name = msg["name"].as_str().unwrap_or_default();
        let pid = msg["pid"].as_i64();
        match msg["type"].as_str() {
            Some("hello") => {
                eprintln!("core: the Python host connected");
                {
                    let mut state = lock(&self.state);
                    state.host = Some(host.clone());
                    state.identity = Some(Identity {
                        token: text("token"),
                        user_agent: text("user_agent"),
                        version: text("version"),
                        decky: text("decky"),
                        repo: text("repo"),
                        branch: text("branch"),
                        pr: text("pr"),
                        files: text("files").into(),
                    });
                }
                tokio::spawn(self.clone().start_plugins());
            }
            Some("start_failed") => host.done(msg),
            Some("plugin_started") if !name.is_empty() => {
                if let Some(pid) = pid {
                    lock(&self.state).pids.insert(name.to_owned(), pid);
                }
                #[cfg(unix)]
                if let Some(socket) = msg["socket"].as_str() {
                    let label = msg["label"].as_str().unwrap_or(name);
                    let native = msg["native"].as_bool().unwrap_or(false);
                    self.processes.started(name, label, socket.into(), native);
                }
                self.states.running(name);
                host.done(msg);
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
            _ => {} // unknown types: the host may be newer
        }
    }

    fn exited(&self, name: &str, pid: Option<i64>, expected: bool, code: &Value) {
        let late = {
            let mut state = lock(&self.state);
            let current = state.pids.get(name).copied();
            if pid.is_some() && current.is_some() && current != pid {
                return; // an earlier process of a plugin that runs again
            }
            state.pids.remove(name);
            // `end` may have asked between the message and now: under the same lock as the pid, nobody waits forever
            pid.and_then(|pid| state.ending.remove(&pid))
        };
        if let Some(late) = late {
            let _ = late.send(());
        }
        // a backend in Rust asks for its own restart (docs/design/rust-plugins.md): not a crash
        let asked =
            !expected && code.as_i64() == Some(RESTART_CODE) && self.processes.native(name) && {
                let now = Instant::now();
                let last = lock(&self.state).asked_restart.insert(name.to_owned(), now);
                last.is_none_or(|last| now - last >= RESTART_AGAIN)
            };
        if asked {
            self.processes.stopped(name);
            eprintln!("core: plugin {name} asked to be started again");
            if let Some(folder) = self.folder(name) {
                let me = self.clone();
                self.queue(name, async move { me.load_again(&folder).await });
            }
            return;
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
        let Some(folder) = self.folder(name) else {
            return;
        };
        if let Err(e) = self.try_load(&folder, Why::Crashed).await {
            eprintln!("core: Could not load {folder}: {e}");
            // it is not going to be tried again by itself
            let crashes = lock(&self.state).supervisor.crashes(name);
            self.states.stopped(name, crashes);
        }
    }
}

/// An encrypted home (dirlock on SteamOS) is there before the user unlocks it, but its files cannot be found and none can
/// be made: ENOKEY. Without the wait every plugin would fail to start, and none would show up after that.
async fn home_unlocked(
    home: &Path,
    create: impl Fn(&Path) -> std::io::Result<()>,
    pause: Duration,
) {
    const ENOKEY: i32 = 126; // Linux
    let mut waits = false;
    loop {
        match create(home) {
            Err(e) if e.raw_os_error() == Some(ENOKEY) => {}
            made => {
                if made.is_ok() {
                    let _ = fs::remove_dir(home); // only a question: whoever needs it makes it, with its owner
                }
                if waits {
                    eprintln!("core: the home folder is unlocked, going on");
                }
                return;
            }
        }
        if !std::mem::replace(&mut waits, true) {
            eprintln!(
                "core: the home folder is encrypted and locked, plugins start once it is unlocked"
            );
        }
        tokio::time::sleep(pause).await;
    }
}

fn disabled_plugins(settings: &Settings) -> Vec<Value> {
    match settings.get("disabled_plugins") {
        Some(Value::Array(names)) => names.clone(),
        _ => vec![],
    }
}

pub(crate) fn settings_result<T>(result: Option<std::io::Result<T>>) -> Result<T, RouteError> {
    result
        .unwrap_or_else(|| Err(std::io::Error::other("cannot open loader settings")))
        .map_err(RouteError::io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn plugins_wait_for_a_locked_home_only() {
        for (errors, asked) in [(&[126, 126, 17][..], 3), (&[2], 1), (&[13], 1)] {
            let left = Mutex::new(errors.iter());
            let create = |_: &Path| {
                let code = lock(&left).next().expect("asked once too often");
                Err(std::io::Error::from_raw_os_error(*code))
            };
            home_unlocked(Path::new("home"), create, Duration::from_millis(1)).await;
            assert_eq!(errors.len() - lock(&left).len(), asked);
        }
        let missing = std::env::temp_dir().join(format!("drl-home-{}", std::process::id()));
        home_unlocked(&missing, |home| fs::create_dir(home), LOOK_AGAIN).await;
        assert!(!missing.exists());
    }

    #[test]
    fn origins_move_out_of_the_users_settings_once() {
        let root = std::env::temp_dir().join(format!("drl-trusted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let trusted = root.join("var");
        std::fs::create_dir_all(&trusted).unwrap();
        let manager = Manager::new(root.clone());
        let origins = json!({"P": {"updates": "https://example.com/p.json"}});
        manager
            .settings(|s| s.set(ORIGINS, origins.clone()))
            .unwrap()
            .unwrap();
        // before: one file for all
        assert_eq!(
            manager.trusted(|t| t.get(ORIGINS).cloned()).unwrap(),
            Some(origins.clone())
        );

        manager.keep_trusted_in(trusted.clone());
        assert_eq!(manager.settings(|s| s.get(ORIGINS).cloned()).unwrap(), None);
        assert_eq!(
            manager.trusted(|t| t.get(ORIGINS).cloned()).unwrap(),
            Some(origins.clone())
        );
        assert!(trusted.join("trusted.json").is_file());
        assert_eq!(manager.pending_dir(), trusted);

        // what the user writes into loader.json later is not taken
        let theirs = json!({"P": {"updates": "https://evil.example/p.json"}});
        manager
            .settings(|s| s.set(ORIGINS, theirs))
            .unwrap()
            .unwrap();
        Manager::new(root.clone()).keep_trusted_in(trusted.clone());
        assert_eq!(
            manager.trusted(|t| t.get(ORIGINS).cloned()).unwrap(),
            Some(origins)
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
