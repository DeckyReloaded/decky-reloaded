//! Installs, updates and removes plugins (docs/design/installer.md). A new version is downloaded, checked and unpacked
//! next to the installed ones first; the old one is only touched when that worked.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use drl_settings::Settings;
use graviola::hashing::{Hash, HashContext, Sha256};
use hyper::Method;
use serde_json::{Value, json};

use crate::blocklist::{Blocklist, Entry, Known, ORIGINS, TURNED_OFF, object};
use crate::inspect::{declared, inspect, inspect_installed};
use crate::installed::{self, Plugin};
use crate::legacy::truthy;
use crate::manager::Manager;
use crate::net::{Client, Url};
use crate::owners::{self, has_flag};
use crate::plugins::lock;
use crate::previous;
use crate::requests::Call;
use crate::routes::{Answer, RouteError, blocking};

/// The folders in the loader's home where every plugin has one of its own, which an update and an uninstall keep.
pub(crate) const DATA: [&str; 3] = ["settings", "data", "logs"];
const DECKY_STORE: &str = "https://plugins.deckbrew.xyz/plugins";
/// What a plugin's entry in loader.json is removed from when the plugin is.
const NAME_LISTS: [&str; 4] = [
    "frozenPlugins",
    "hiddenPlugins",
    "pluginOrder",
    "disabled_plugins",
];
const STAGE: &str = ".drl-install-";
/// The version of each plugin that the user went back from: not offered again (docs/design/go-back.md).
const SKIPPED: &str = "skippedUpdates";
/// How long a checked file waits for the user's answer.
const PATIENCE: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug, PartialEq)]
struct Request {
    artifact: String,
    name: String,
    version: String,
    hash: String,
    /// The list the panel found the plugin in.
    source: Value,
}

impl Request {
    /// `None`: something to refuse.
    fn new(fields: [Option<&Value>; 5]) -> Option<Self> {
        let [artifact, name, version, hash, source] = fields;
        let text = |value: Option<&Value>, default: &str| match value {
            None | Some(Value::Null) => Some(default.to_owned()),
            Some(Value::Number(n)) => Some(n.to_string()),
            Some(value) => value.as_str().map(str::to_owned),
        };
        let artifact = text(artifact, "")?;
        let hash = match hash {
            Some(Value::Null | Value::Bool(false)) => String::new(),
            hash => text(hash, "")?,
        };
        if !artifact.starts_with("file://") {
            let url = Url::parse(&artifact)?;
            // anyone on the way could change a plugin sent in the clear; on this device itself no one can
            let here = url.host == "localhost"
                || (url
                    .host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>())
                .is_ok_and(|ip| ip.is_loopback());
            if !url.tls && !here && hash.is_empty() {
                return None;
            }
        }
        Some(Self {
            artifact,
            name: text(name, "No name")?,
            version: text(version, "dev")?,
            hash,
            source: source.filter(|s| s.is_string()).cloned().into(),
        })
    }
}

/// A request and what came of looking into its file, if anyone asked for that.
#[derive(Clone)]
struct Waiting {
    request: Request,
    checked: Checked,
}

/// Where an install failed, for the panel to say in its language (`PluginLoader.install_problem`).
const EXPIRED: &str = "expired";
const DOWNLOAD: &str = "download";
const CHECKSUM: &str = "checksum";
const UNPACK: &str = "unpack";
const BLOCKED: &str = "blocked";
const REMOTE_BINARY: &str = "remote_binary";
const OTHER: &str = "other";

fn problem(name: &str, step: &str, detail: &str) -> Value {
    json!({"name": name, "step": step, "detail": detail})
}

#[derive(Clone)]
enum Checked {
    No,
    /// The window said why, so the user's yes was not for this one.
    Refused(String),
    /// The file the user is asked about, and since when.
    Ready(Arc<Stage>, Instant),
    Expired,
}

#[derive(Clone)]
pub struct Installer {
    manager: Manager,
    pub(crate) blocklist: Blocklist,
    /// Waiting for the user's yes, by the id sent with the question.
    requests: Arc<Mutex<HashMap<String, Vec<Waiting>>>>,
    stages: Arc<AtomicU64>,
}

impl Installer {
    pub(crate) fn new(manager: Manager, blocklist: Blocklist) -> Self {
        Self {
            manager,
            blocklist,
            requests: Arc::default(),
            stages: Arc::default(),
        }
    }

    // ---- routes ----

    /// `None`: no such route, or a call to refuse.
    pub(crate) fn later(&self, client: &Client, route: &str, args: &[Value]) -> Option<Answer> {
        if !self.manager.ready() {
            return None;
        }
        let done = || -> Answer { Box::pin(async { Ok(Value::Null) }) };
        let failed = |message| RouteError {
            name: "InstallError",
            message,
        };
        let me = self.clone();
        Some(match (route, args) {
            ("utilities/install_plugin", args) if args.len() <= 6 => {
                let request = Request::new([0, 1, 2, 3, 5].map(|i| args.get(i)))?;
                let kind = args.get(4).cloned().unwrap_or(json!(0));
                let hash = args.get(3).cloned().unwrap_or(json!(""));
                let question = json!([request.name, request.version, null, hash, kind]);
                let event = "loader/add_plugin_install_prompt";
                self.ask_user(event, question, 2, vec![request]);
                done()
            }
            ("utilities/install_plugins", [Value::Array(list)]) => {
                let requests: Option<Vec<Request>> = list
                    .iter()
                    .map(|r| {
                        let field = |key| r.get(key);
                        let needed = ["artifact", "name", "version", "hash"].map(field);
                        let [Some(_), Some(_), Some(_), Some(_)] = needed else {
                            return None;
                        };
                        let [artifact, name, version, hash] = needed;
                        Request::new([artifact, name, version, hash, r.get("source")])
                    })
                    .collect();
                let event = "loader/add_multiple_plugins_install_prompt";
                self.ask_user(event, json!([null, list]), 0, requests?);
                done()
            }
            (
                route @ ("utilities/confirm_plugin_install" | "drl/confirm_install"),
                [Value::String(request), rest @ ..],
            ) => {
                let agreed = route == "drl/confirm_install";
                // the places in the request of the plugins the user left out
                let skipped: Vec<Value> = match (route, rest) {
                    ("drl/confirm_install", [Value::Array(skipped)]) => skipped.clone(),
                    ("utilities/confirm_plugin_install", []) => vec![],
                    _ => return None,
                };
                let identity = self.manager.identity()?;
                let requests = lock(&self.requests).remove(request)?;
                let client = client.clone();
                Box::pin(async move {
                    let (mut problems, mut refused) = (vec![], vec![]);
                    let asked = requests.into_iter().enumerate();
                    let asked = asked.filter(|(i, _)| !skipped.contains(&json!(i)));
                    let asked: Vec<Waiting> = asked.map(|(_, waiting)| waiting).collect();
                    let all = asked.len();
                    for waiting in asked {
                        let name = &waiting.request.name;
                        if let Checked::Refused(e) = &waiting.checked {
                            refused.push(problem(name, OTHER, e));
                            continue;
                        }
                        if let Err((step, e)) = me
                            .install(&client, &identity.user_agent, &waiting, agreed)
                            .await
                        {
                            eprintln!("core: {name} was not installed: {e}");
                            problems.push(problem(name, step, &e));
                        }
                    }
                    if refused.len() == all {
                        problems = refused;
                    }
                    if problems.is_empty() {
                        return Ok(Value::Null);
                    }
                    // the panel says each in its language (`step`); Decky's route, which plugins call, keeps the text
                    Err(failed(match agreed {
                        true => Value::from(problems).to_string(),
                        false => problems
                            .iter()
                            .map(|p| {
                                format!(
                                    "{}: {}",
                                    p["name"].as_str().unwrap_or_default(),
                                    p["detail"].as_str().unwrap_or_default()
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    }))
                })
            }
            // null: not installed, or its files are broken
            ("drl/plugin_info", [Value::String(name)]) => {
                let name = name.clone();
                blocking(move || {
                    let found = inspect_installed(&me.manager.plugins_dir(), &name);
                    let found = found.map(|mut found| {
                        let entry = me.blocklist.find_installed(&name, &found["author"]);
                        found["blocked"] = entry.map_or(Value::Null, |entry| entry.reason);
                        me.compare(&mut found);
                        found["in_decky"] = me.in_decky(&name).into();
                        found
                    });
                    Ok(found.unwrap_or_else(|e| {
                        eprintln!("core: cannot look into {name}: {e}");
                        Value::Null
                    }))
                })
            }
            // the size of what uninstalling keeps; null: there is nothing
            ("drl/plugin_data", [Value::String(name)]) => {
                let name = name.clone();
                blocking(move || {
                    let plugins = me.manager.plugins_dir();
                    let folder = installed::find(&plugins, &name);
                    let home = me.manager.home();
                    let sizes = folder
                        .iter()
                        .flat_map(|folder| DATA.map(|kind| size_of(&home.join(kind).join(folder))));
                    let elsewhere = folder
                        .iter()
                        .flat_map(|folder| me.cleanup(&name, &plugins.join(folder)));
                    let sizes = sizes.chain(elsewhere.map(|path| size_of(&path)));
                    Ok(json!(sizes.flatten().reduce(|a, b| a + b)))
                })
            }
            // the end of its newest log, tokens hidden; null: no log (docs/design/report.md)
            ("drl/plugin_log", [Value::String(name)]) => {
                let name = name.clone();
                blocking(move || {
                    let Some(folder) = installed::find(&me.manager.plugins_dir(), &name) else {
                        return Ok(Value::Null);
                    };
                    let logs = me.manager.home().join("logs");
                    crate::report::plugin_log(&logs, &folder).map_err(RouteError::io)
                })
            }
            ("drl/previous_versions", []) => {
                let beside = self.manager.beside_plugins();
                blocking(move || Ok(previous::all(&beside)))
            }
            // the version it went back to (docs/design/go-back.md)
            ("drl/go_back", [Value::String(name)]) => {
                let name = name.clone();
                Box::pin(async move { me.go_back(&name).await.map(Value::from).map_err(failed) })
            }
            ("drl/update_sources", []) => blocking(move || Ok(me.update_sources())),
            ("drl/check_install", [Value::String(request)]) => {
                let identity = self.manager.identity()?;
                let (client, request) = (client.clone(), request.clone());
                Box::pin(async move { Ok(me.check(&client, &identity.user_agent, &request).await) })
            }
            ("utilities/cancel_plugin_install", [Value::String(request)]) => {
                lock(&self.requests).remove(request)?;
                done()
            }
            ("utilities/uninstall_plugin", [Value::String(name), rest @ ..]) => {
                let remove_data = match rest {
                    [] => false,
                    [remove_data] => truthy(remove_data),
                    _ => return None,
                };
                installed::find(&self.manager.plugins_dir(), name)?;
                let plugin = name.clone();
                self.manager.queued(name, async move {
                    let done = me.uninstall(&plugin, remove_data).await;
                    if let Err(e) = &done {
                        eprintln!("core: {plugin} was not uninstalled completely: {e}");
                    }
                    // without the data as in Decky; the plugin's place in the panel shows it
                    if remove_data {
                        done.map_err(failed)
                    } else {
                        Ok(())
                    }
                })
            }
            _ => return None,
        })
    }

    /// Sends the question with the new request's id at `place` in its arguments.
    fn ask_user(&self, event: &str, mut args: Value, place: usize, requests: Vec<Request>) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let mut waiting = lock(&self.requests);
        let mut micros = now.as_micros();
        let id = loop {
            let id = format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000);
            if !waiting.contains_key(&id) {
                break id;
            }
            micros += 1;
        };
        args[place] = id.clone().into();
        let requests = requests.into_iter().map(|request| Waiting {
            request,
            checked: Checked::No,
        });
        waiting.insert(id, requests.collect());
        drop(waiting);
        self.manager.event(event, args);
    }

    fn progress(&self, percent: u8, step: &str) {
        let step = format!("Store.download_progress_info.{step}");
        let args = json!([percent, step]);
        self.manager.event("loader/plugin_download_info", args);
    }

    // ---- looking into the files before the user agrees ----

    /// What the install window says about every plugin of a waiting request (docs/design/install-window.md). The files are kept
    /// for the install, so what was looked at is what gets installed. Null: nobody waits for that any more.
    async fn check(&self, client: &Client, agent: &str, id: &str) -> Value {
        let requests: Vec<Request> = {
            let mut waiting = lock(&self.requests);
            for old in waiting.values_mut().flatten() {
                if matches!(&old.checked, Checked::Ready(_, since) if since.elapsed() > PATIENCE) {
                    old.checked = Checked::Expired;
                }
            }
            let Some(asked) = waiting.get(id) else {
                return Value::Null;
            };
            asked.iter().map(|w| w.request.clone()).collect()
        };
        self.blocklist.refresh(client).await;
        let (mut answer, mut checked) = (vec![], vec![]);
        for request in &requests {
            let looked = self.look_into(client, agent, request).await;
            let mut reason = Value::Null;
            let looked = looked.and_then(|(found, stage)| {
                let name = found["name"].as_str().unwrap_or_default();
                let sum = found["sha256"].as_str().unwrap_or_default();
                match self.blocked(request, name, &found["author"], sum) {
                    Some(entry) => {
                        reason = entry.reason.clone();
                        Err(Refusal("blocked", entry.text()))
                    }
                    None => Ok((found, stage)),
                }
            });
            let (mut found, state) = match looked {
                Ok((found, stage)) => (found, Checked::Ready(Arc::new(stage), Instant::now())),
                Err(Refusal(code, text)) => {
                    eprintln!("core: {} cannot be installed: {text}", request.name);
                    let error = json!({"code": code, "text": text, "reason": reason});
                    let found = json!({
                        "name": request.name, "version": request.version, "error": error,
                    });
                    (found, Checked::Refused(text))
                }
            };
            found["artifact"] = request.artifact.clone().into();
            found["source"] = request.source.clone();
            answer.push(found);
            checked.push(state);
        }
        match lock(&self.requests).get_mut(id) {
            Some(waiting) => {
                for (waiting, checked) in waiting.iter_mut().zip(checked) {
                    waiting.checked = checked;
                }
                answer.into()
            }
            None => Value::Null, // answered meanwhile; the files go with `checked`
        }
    }

    fn blocked(
        &self,
        request: &Request,
        name: &str,
        author: &Value,
        sha256: &str,
    ) -> Option<Entry> {
        self.blocklist.find(&Known {
            name,
            author,
            artifact: &request.artifact,
            sha256,
        })
    }

    /// What a plugin says against this loader and the other installed plugins: `needs` when this DeckyReloaded is older than
    /// its `min_version`, `shared` with the other plugins that change the same thing (docs/design/install-window.md).
    fn compare(&self, found: &mut Value) {
        let current = self.manager.identity().map(|identity| identity.version);
        found["needs"] = match (found["min_version"].as_str(), current) {
            (Some(min), Some(current)) if crate::updater::is_older(&current, min) => {
                json!({"min": min.trim_start_matches('v'), "current": current.trim_start_matches('v')})
            }
            _ => Value::Null,
        };
        let wanted: Vec<String> =
            serde_json::from_value(found["resources"].clone()).unwrap_or_default();
        let mut shared = serde_json::Map::new();
        if !wanted.is_empty() {
            let plugins = self.manager.plugins_dir();
            for folder in installed::folders(&plugins) {
                let Ok(other) = installed::read(&plugins, &folder) else {
                    continue;
                };
                if found["name"] == other.name.as_str() || found["folder"] == folder.as_str() {
                    continue; // the version it replaces, or the plugin it replaces in the same folder
                }
                let theirs = declared(&plugins.join(&folder))
                    .ok()
                    .and_then(|d| d.resources);
                for resource in theirs
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|r| wanted.contains(r))
                {
                    if let Value::Array(names) = shared.entry(resource).or_insert_with(|| json!([]))
                    {
                        names.push(other.name.clone().into());
                    }
                }
            }
        }
        found["shared"] = shared.into();
    }

    /// Whether the plugin called `name` also waits in Decky Loader's parked folder (`~/homebrew-decky`, dist/decky-reloaded.sh).
    fn in_decky(&self, name: &str) -> bool {
        let home = self.manager.home();
        let parked = home.with_file_name("homebrew-decky").join("plugins");
        parked.is_dir() && installed::find(&parked, name).is_some()
    }

    /// The files outside `~/homebrew` the plugin in `dir` wants deleted with its data, in the user's home. None while the same
    /// plugin waits in Decky: those files are outside the swapped folders, so Decky's copy uses them too.
    fn cleanup(&self, name: &str, dir: &Path) -> Vec<PathBuf> {
        let home = self.manager.home(); // ~/homebrew, so its parent is the user's home
        let Some(home) = home.parent() else {
            return vec![];
        };
        if self.in_decky(name) {
            return vec![];
        }
        let paths = declared(dir).map(|d| d.cleanup).unwrap_or_default();
        paths.iter().map(|path| home.join(&path[2..])).collect()
    }

    /// Where the loader may look for updates of the plugin in `dir`, besides the lists: what it declared when the user agreed
    /// to install it. One without an origin was there before this loader, so what it declares counts.
    fn agreed_updates(&self, name: &str, dir: &Path) -> Option<String> {
        let origin = self.manager.trusted(|s| object(s, ORIGINS).remove(name));
        match origin.flatten() {
            Some(origin) => origin["updates"].as_str().map(str::to_owned),
            None => declared(dir).ok()?.updates,
        }
    }

    /// The update source every plugin names, and whether the user agreed to it.
    fn update_sources(&self) -> Value {
        let plugins = self.manager.plugins_dir();
        let mut sources = serde_json::Map::new();
        for plugin in self.manager.loaded() {
            let dir = plugins.join(&plugin.folder);
            if let Some(url) = declared(&dir).ok().and_then(|d| d.updates) {
                let agreed = self.agreed_updates(&plugin.name, &dir).as_ref() == Some(&url);
                sources.insert(plugin.name, json!({"url": url, "agreed": agreed}));
            }
        }
        sources.into()
    }

    async fn look_into(
        &self,
        client: &Client,
        agent: &str,
        request: &Request,
    ) -> Result<(Value, Stage), Refusal> {
        let plugins = self.manager.plugins_dir();
        let number = self.stages.fetch_add(1, Ordering::Relaxed);
        let disk = |e: io::Error| Refusal("disk", format!("cannot save the file: {e}"));
        let stage = Stage::new(&plugins, number).map_err(disk)?;
        let sum = fetch_zip(client, agent, &request.artifact, &stage.zip()).await;
        let sum = sum.map_err(|e| Refusal("download", e))?;
        let sum = check_sum(sum, &request.hash).map_err(|e| Refusal("checksum", e))?;
        let (name, version) = (request.name.clone(), request.version.clone());
        let checksum = if request.hash.is_empty() {
            "missing"
        } else {
            "ok"
        };
        let me = self.clone();
        let looked = tokio::task::spawn_blocking(move || {
            let disk = |e: io::Error| Refusal("disk", format!("cannot save the file: {e}"));
            let look = stage.0.join("look");
            fs::create_dir(&look).map_err(disk)?;
            let zip = fs::File::open(stage.zip()).map_err(disk)?;
            let mut found = inspect(io::BufReader::new(zip), &look, &name, &version)?;
            let _ = fs::remove_dir_all(&look);
            let installed = found["name"]
                .as_str()
                .and_then(|name| installed::find(&plugins, name))
                .and_then(|folder| installed::read(&plugins, &folder).ok());
            found["installed"] = installed.map_or(Value::Null, |plugin| {
                let dir = plugins.join(&plugin.folder);
                json!({
                    "version": plugin.version, "root": has_flag(&plugin.flags, "root"),
                    "permissions": declared(&dir).ok().and_then(|d| d.permissions),
                    "updates": me.agreed_updates(&plugin.name, &dir),
                })
            });
            // another plugin in the folder it unpacks into, which the install replaces (put_in_place)
            // read leniently: a broken or unloadable plugin there is replaced all the same
            let other = found["folder"]
                .as_str()
                .and_then(|folder| installed::occupant(&plugins, folder))
                .filter(|(name, _)| name.as_deref() != found["name"].as_str());
            found["same_folder"] = other.map_or(
                Value::Null,
                |(name, version)| json!({"name": name, "version": version}),
            );
            me.compare(&mut found);
            found["checksum"] = checksum.into();
            found["sha256"] = sum.into();
            Ok((found, stage))
        });
        looked.await.map_err(|e| Refusal("broken", e.to_string()))?
    }

    // ---- installing ----

    /// `agreed`: the answer came from the window; a plugin can confirm its own update without the user.
    async fn install(
        &self,
        client: &Client,
        agent: &str,
        waiting: &Waiting,
        agreed: bool,
    ) -> Result<(), (&'static str, String)> {
        let at = |step: &'static str| move |e: String| (step, e);
        let request = &waiting.request;
        let name = &request.name;
        let plugins = self.manager.plugins_dir();
        self.manager
            .event("loader/plugin_download_start", json!([name]));
        self.progress(5, "start");
        let too_old = || Err((EXPIRED, "the question is too old, start again".into()));
        // the file the window looked into, kept in its stage
        let checked = match &waiting.checked {
            Checked::Ready(_, since) if since.elapsed() > PATIENCE => return too_old(),
            Checked::Ready(stage, _) => Some(stage.zip()),
            Checked::Expired => return too_old(),
            Checked::No | Checked::Refused(_) => None,
        };
        let number = self.stages.fetch_add(1, Ordering::Relaxed);
        let stage =
            Stage::new(&plugins, number).map_err(|e| (UNPACK, format!("cannot unpack it: {e}")))?;
        let (zip, sum) = match request.artifact.strip_prefix("file://") {
            Some(path) => {
                eprintln!("core: installing {name} {} from a file", request.version);
                self.progress(10, "open_zip");
                (checked.unwrap_or_else(|| PathBuf::from(path)), None)
            }
            None => {
                eprintln!("core: installing {name} {} from its URL", request.version);
                self.progress(10, "download_zip");
                let zip = match checked {
                    Some(zip) => (zip, None),
                    None => {
                        let sum = fetch_zip(client, agent, &request.artifact, &stage.zip()).await;
                        (stage.zip(), Some(sum.map_err(at(DOWNLOAD))?))
                    }
                };
                self.progress(70, "increment_count");
                let update = installed::find(&plugins, name).is_some();
                self.count_install(client.clone(), agent, request, update);
                zip
            }
        };
        self.progress(75, "parse_zip");
        let sum = match sum {
            Some(sum) => sum,
            None => {
                let read = tokio::task::spawn_blocking({
                    let zip = zip.clone();
                    move || copy_summed(&zip, None)
                });
                let read = read.await.map_err(|e| (DOWNLOAD, e.to_string()))?;
                read.map_err(|e| (DOWNLOAD, format!("cannot read {}: {e}", zip.display())))?
            }
        };
        let sum = check_sum(sum, &request.hash).map_err(at(CHECKSUM))?;

        let unpacked = tokio::task::spawn_blocking({
            let new = stage.new_dir();
            move || unpack_from(io::BufReader::new(fs::File::open(&zip)?), &new)
        });
        let unpacked = unpacked.await.map_err(|e| (UNPACK, e.to_string()))?;
        unpacked.map_err(|e| (UNPACK, e.to_string()))?;
        let folder =
            plugin_folder(&stage.new_dir(), name, &request.version).map_err(|e| (UNPACK, e.1))?;
        let plugin = installed::read(&stage.new_dir(), &folder)
            .map_err(|e| (UNPACK, format!("the plugin's files are wrong: {e}")))?;
        // also without the window: some plugins confirm their own update
        self.blocklist.refresh(client).await;
        if let Some(entry) = self.blocked(request, &plugin.name, &plugin.author, &sum) {
            return Err((BLOCKED, entry.text()));
        }

        self.progress(78, "download_remote");
        let dir = stage.new_dir().join(&folder);
        remote_binaries(client, agent, &dir).await.map_err(|e| {
            (
                REMOTE_BINARY,
                format!("Could not download remote binaries: {e}"),
            )
        })?;
        let owned = tokio::task::spawn_blocking(move || owners::give_plugin(&dir));
        let owned = owned.await.map_err(|e| (OTHER, e.to_string()))?;
        owned.map_err(|e| (OTHER, format!("cannot set its owner: {e}")))?;

        let (tx, rx) = tokio::sync::oneshot::channel();
        let (me, name, request) = (self.clone(), plugin.name.clone(), request.clone());
        let agreed = agreed && matches!(waiting.checked, Checked::Ready(..));
        self.manager.queue(&name, async move {
            let _ = tx.send(
                me.put_in_place(&stage, plugin, &request, &sum, agreed)
                    .await,
            );
        });
        rx.await
            .map_err(|e| (OTHER, e.to_string()))?
            .map_err(at(OTHER))?;
        self.manager
            .event("loader/plugin_download_finish", json!([name]));
        Ok(())
    }

    /// Replaces the old version, if there is one, and loads the new one. `agreed`: the user saw what the window says about it.
    async fn put_in_place(
        &self,
        stage: &Stage,
        plugin: Plugin,
        request: &Request,
        sha256: &str,
        agreed: bool,
    ) -> Result<(), String> {
        let plugins = self.manager.plugins_dir();
        let old = installed::find(&plugins, &plugin.name);
        let before = old
            .as_ref()
            .and_then(|old| installed::read(&plugins, old).ok());
        let origin = self
            .manager
            .trusted(|s| object(s, ORIGINS).get(&plugin.name).cloned());
        // root only with the user's yes in the window, never because the plugin confirmed its own update
        let rooted = |flags: &Value| owners::has_flag(flags, "root");
        if !agreed && rooted(&plugin.flags) && before.as_ref().is_some_and(|b| !rooted(&b.flags)) {
            return Err(format!(
                "{} {} wants to run as root: install it from the loader's window",
                plugin.name, plugin.version
            ));
        }
        let updates = match (agreed, &old) {
            (true, _) => declared(&stage.new_dir().join(&plugin.folder))?.updates,
            (false, Some(old)) => self.agreed_updates(&plugin.name, &plugins.join(old)),
            (false, None) => None,
        };
        if old.is_some() {
            self.progress(80, "uninstalling_previous");
            self.stop(&plugin.name).await;
        }
        // another plugin in a folder of the same name makes place, as its files do in Decky
        let other = self.manager.name_of(&plugin.folder);
        let other = other.filter(|other| *other != plugin.name);
        if let Some(other) = &other {
            self.stop(other).await;
            self.manager.let_go(other);
        }
        self.progress(90, "installing_plugin");
        if let Err(e) = stage.swap(&plugins, old.as_deref(), &plugin.folder) {
            for folder in old.into_iter().chain(other.map(|_| plugin.folder)) {
                self.manager.load_again(&folder).await;
            }
            return Err(format!("cannot move it into the plugins folder: {e}"));
        }
        // the old version stays one step back, unless it is the same one again
        if let (Some(old), Some(before)) = (&old, &before)
            && before.version != plugin.version
        {
            let about = json!({
                "name": plugin.name, "folder": old, "version": before.version,
                "replaced_by": plugin.version, "origin": origin.flatten(),
            });
            let settings = self.manager.home().join("settings");
            let kept = previous::keep(
                &self.manager.beside_plugins(),
                &settings,
                &stage.old_dir().join(old),
                &about,
            );
            if let Err(e) = kept {
                eprintln!("core: the old version of {} is not kept: {e}", plugin.name);
            }
        }
        let written = self.manager.settings(|s| -> io::Result<()> {
            let mut skipped = object(s, SKIPPED);
            if skipped.shift_remove(&plugin.name).is_some() {
                s.set(SKIPPED, skipped.into())?;
            }
            if old.is_none() {
                let mut order = names(s, "pluginOrder");
                if !order.iter().any(|n| *n == plugin.name) {
                    order.push(plugin.name.clone().into());
                    s.set("pluginOrder", order.into())?;
                }
            }
            Ok(())
        });
        if let Some(Err(e)) = written {
            eprintln!("core: cannot write the settings of {}: {e}", plugin.name);
        }
        let written = self.manager.trusted(|s| {
            let mut origins = object(s, ORIGINS);
            let time = SystemTime::now().duration_since(UNIX_EPOCH);
            let before = origins.get(&plugin.name);
            let Some((artifact, source)) = came_from(request, before) else {
                return Ok(());
            };
            let origin = json!({
                "artifact": artifact, "source": source, "version": plugin.version,
                "time": time.unwrap_or_default().as_secs(), "sha256": sha256,
                "updates": updates,
            });
            origins.insert(plugin.name.clone(), origin);
            s.set(ORIGINS, origins.into())
        });
        if let Some(Err(e)) = written {
            eprintln!("core: cannot write the settings of {}: {e}", plugin.name);
        }
        eprintln!("core: installed {} {}", plugin.name, plugin.version);
        self.manager.load_again(&plugin.folder).await;
        if self.manager.is_off(&plugin.name) {
            // it stays off; the panel learns the new version
            let args = json!([plugin.name, plugin.version]);
            self.manager.event("loader/disable_plugin", args);
        }
        Ok(())
    }

    /// Ends the plugin for good: `_unload` and `_uninstall` run while its files are still there.
    async fn stop(&self, name: &str) {
        self.manager.event("loader/unload_plugin", json!([name]));
        self.manager.end_for_good(name).await;
        self.manager.forget(name);
    }

    /// The store's own counter of downloads, as Decky does it; nothing waits for it.
    fn count_install(&self, client: Client, agent: &str, request: &Request, update: bool) {
        let Some(url) = counter(request, update) else {
            return;
        };
        let Some(call) = Call::new(Method::POST, &url, agent) else {
            return eprintln!("core: the store's address is not one the core can use");
        };
        tokio::spawn(async move {
            match call.bytes(&client).await {
                Ok((status, _)) if status == 200 => {}
                Ok((status, _)) => eprintln!("core: the store did not count the install: {status}"),
                Err(e) => eprintln!("core: the store did not count the install: {}", e.message),
            }
        });
    }

    // ---- going back ----

    /// Puts the kept version back with its settings, and the version it replaced is not offered again.
    async fn go_back(&self, name: &str) -> Result<String, String> {
        let (kept, about) = previous::find(&self.manager.beside_plugins(), name)
            .ok_or("no older version is kept")?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let (me, plugin) = (self.clone(), name.to_owned());
        self.manager.queue(name, async move {
            let _ = tx.send(me.put_back_kept(&plugin, &kept, &about).await);
        });
        rx.await.map_err(|e| e.to_string())?
    }

    async fn put_back_kept(
        &self,
        name: &str,
        kept: &Path,
        about: &Value,
    ) -> Result<String, String> {
        let plugins = self.manager.plugins_dir();
        let folder = about["folder"]
            .as_str()
            .ok_or("the kept version says no folder")?
            .to_owned();
        let number = self.stages.fetch_add(1, Ordering::Relaxed);
        let stage = Stage::new(&plugins, number).map_err(|e| e.to_string())?;
        let files = stage.new_dir().join(&folder);
        fs::rename(kept.join("plugin"), &files).map_err(|e| e.to_string())?;
        let back = || {
            if let Err(e) = fs::rename(&files, kept.join("plugin")) {
                eprintln!("core: cannot keep the old version of {name} again: {e}");
            }
        };
        let plugin = match installed::read(&stage.new_dir(), &folder) {
            Ok(plugin) if plugin.name == name => plugin,
            _ => {
                back();
                return Err("the kept version is broken".into());
            }
        };
        // going back is an install of the kept files: the block list counts as for any other
        let origin = &about["origin"];
        let entry = self.blocklist.find(&Known {
            name,
            author: &plugin.author,
            artifact: origin["artifact"].as_str().unwrap_or_default(),
            sha256: origin["sha256"].as_str().unwrap_or_default(),
        });
        if let Some(entry) = entry {
            back();
            return Err(format!(
                "the kept version is on the block list: {}",
                entry.text()
            ));
        }
        let now = installed::find(&plugins, name);
        if now.is_some() {
            self.stop(name).await;
        }
        let other = self.manager.name_of(&folder).filter(|other| other != name);
        if let Some(other) = &other {
            self.stop(other).await;
            self.manager.let_go(other);
        }
        if let Err(e) = stage.swap(&plugins, now.as_deref(), &folder) {
            back();
            for folder in now.into_iter().chain(other.map(|_| folder.clone())) {
                self.manager.load_again(&folder).await;
            }
            return Err(format!("cannot move it into the plugins folder: {e}"));
        }
        let settings = self.manager.home().join("settings");
        let away = stage.old_dir().join(format!("{folder}.settings"));
        if let Err(e) = previous::restore_settings(kept, &settings, &folder, &away) {
            eprintln!("core: the settings of {name} from before are not back: {e}");
        }
        let version = about["version"].as_str().unwrap_or_default().to_owned();
        if about["origin"].is_object() {
            let written = self.manager.trusted(|s| {
                let mut origins = object(s, ORIGINS);
                origins.insert(name.to_owned(), about["origin"].clone());
                s.set(ORIGINS, origins.into())
            });
            if let Some(Err(e)) = written {
                eprintln!("core: cannot write the origin of {name}: {e}");
            }
        }
        let written = self.manager.settings(|s| {
            let mut skipped = object(s, SKIPPED);
            skipped.insert(name.to_owned(), about["replaced_by"].clone());
            s.set(SKIPPED, skipped.into())
        });
        if let Some(Err(e)) = written {
            eprintln!("core: cannot write the settings of {name}: {e}");
        }
        previous::forget(&self.manager.beside_plugins(), name);
        eprintln!("core: {name} went back to {version}");
        self.manager.load_again(&folder).await;
        if self.manager.is_off(name) {
            self.manager
                .event("loader/disable_plugin", json!([name, version]));
        }
        Ok(version)
    }

    // ---- uninstalling ----

    async fn uninstall(&self, name: &str, remove_data: bool) -> Result<(), String> {
        let plugins = self.manager.plugins_dir();
        let Some(folder) = installed::find(&plugins, name) else {
            return Ok(()); // removed by the operation before
        };
        eprintln!("core: uninstalling {name}");
        let number = self.stages.fetch_add(1, Ordering::Relaxed);
        let stage = Stage::new(&plugins, number).map_err(|e| e.to_string())?;
        self.stop(name).await;
        self.manager.let_go(name);
        let elsewhere = self.cleanup(name, &plugins.join(&folder));
        // out of the way in one step; `stage` then deletes it
        if let Err(e) = fs::rename(plugins.join(&folder), stage.new_dir().join(&folder)) {
            self.manager.load_again(&folder).await; // still installed, so the panel must show it
            return Err(e.to_string());
        }
        let written = self.manager.settings(|s| -> io::Result<()> {
            for key in NAME_LISTS {
                let mut list = names(s, key);
                let before = list.len();
                list.retain(|n| n != name); // Decky's reinstalls leave some twice in `pluginOrder`
                if list.len() != before {
                    s.set(key, list.into())?;
                }
            }
            for key in [TURNED_OFF, SKIPPED] {
                let mut plugins = object(s, key);
                if plugins.shift_remove(name).is_some() {
                    s.set(key, plugins.into())?;
                }
            }
            Ok(())
        });
        if let Some(Err(e)) = written {
            eprintln!("core: cannot write the settings of {name}: {e}");
        }
        let forgotten = self.manager.trusted(|s| {
            let mut origins = object(s, ORIGINS);
            match origins.shift_remove(name) {
                Some(_) => s.set(ORIGINS, origins.into()),
                None => Ok(()),
            }
        });
        if let Some(Err(e)) = forgotten {
            eprintln!("core: cannot forget the origin of {name}: {e}");
        }
        previous::forget(&self.manager.beside_plugins(), name);
        let home = self.manager.home();
        let mut left = vec![];
        for kind in DATA {
            let dir = home.join(kind).join(&folder);
            let removed = match remove_data {
                true => remove(&dir),
                false => fs::remove_dir(&dir).or(Ok(())), // only an empty one
            };
            if let Err(e) = removed
                && e.kind() != io::ErrorKind::NotFound
            {
                left.push(format!("cannot remove {}: {e}", dir.display()));
            }
        }
        if remove_data {
            for path in elsewhere {
                if let Err(e) = remove_as_user(&path).await {
                    left.push(format!("cannot remove {}: {e}", path.display()));
                }
            }
        }
        match left.is_empty() {
            true => Ok(()),
            false => Err(left.join("; ")),
        }
    }
}

/// Deletes a plugin's file in the user's home with the user's rights, so a link in the way cannot make root delete
/// anything the user could not.
async fn remove_as_user(path: &Path) -> Result<(), String> {
    let mut command = tokio::process::Command::new("rm");
    #[cfg(unix)]
    if nix::unistd::geteuid().is_root() {
        let (uid, gid) = crate::host_user::ids().ok_or("the user is not known")?;
        command = tokio::process::Command::new("setpriv");
        command.args([
            format!("--reuid={uid}"),
            format!("--regid={gid}"),
            "--init-groups".into(),
        ]);
        command.args(["--", "rm"]);
    }
    command.args(["-rf", "--one-file-system", "--"]).arg(path);
    let output = command.output().await.map_err(|e| e.to_string())?;
    match output.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
    }
}

fn names(settings: &Settings, key: &str) -> Vec<Value> {
    match settings.get(key) {
        Some(Value::Array(names)) => names.clone(),
        _ => vec![],
    }
}

/// The address and the list to remember. Many plugins update themselves, often from a file they downloaded: that does
/// not change where they came from. `None`: such a file, and nothing is known about the plugin.
fn came_from(request: &Request, before: Option<&Value>) -> Option<(Value, Value)> {
    let artifact = Value::from(request.artifact.clone());
    // version "dev": the user picked the file or typed the address
    if !request.source.is_null() || request.version == "dev" {
        return Some((artifact, request.source.clone()));
    }
    let file = request.artifact.starts_with("file://");
    match before {
        Some(before) if file => Some((before["artifact"].clone(), before["source"].clone())),
        Some(before) => Some((artifact, before["source"].clone())),
        None => (!file).then_some((artifact, Value::Null)),
    }
}

/// Of all files in `path`, without following links; `None`: there are none.
pub(crate) fn size_of(path: &Path) -> Option<u64> {
    let found = fs::symlink_metadata(path).ok()?;
    if !found.is_dir() {
        return Some(found.len());
    }
    let entries = fs::read_dir(path).ok()?.flatten();
    let sizes = entries.filter_map(|entry| size_of(&entry.path()));
    sizes.reduce(|a, b| a + b)
}

/// Removes a folder or a link to one, never what the link points to.
fn remove(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Where Decky's store counts the install; `None`: the plugin is not from there, so the store does not hear of it.
/// Sent without Decky's `X-Decky-Version`: the store refuses DeckyReloaded's 0.x.
fn counter(request: &Request, update: bool) -> Option<String> {
    let (name, version) = (&request.name, &request.version);
    let update = if update { "True" } else { "False" };
    (request.source == DECKY_STORE)
        .then(|| format!("{DECKY_STORE}/{name}/versions/{version}/increment?isUpdate={update}"))
}

/// The plugin's ZIP in `to`, and its SHA-256: downloaded, or copied from a file on the device, a piece at a time.
async fn fetch_zip(
    client: &Client,
    agent: &str,
    artifact: &str,
    to: &Path,
) -> Result<String, String> {
    if let Some(path) = artifact.strip_prefix("file://") {
        let (from, to) = (PathBuf::from(path), to.to_owned());
        let copied = tokio::task::spawn_blocking(move || copy_summed(&from, Some(&to)));
        let copied = copied.await.map_err(|e| e.to_string())?;
        return copied.map_err(|e| format!("cannot read {path}: {e}"));
    }
    let call = Call::new(Method::GET, artifact, agent).ok_or("its address is not supported")?;
    match call.save(client, to).await {
        Ok((status, sum)) if status == 200 => Ok(sum),
        Ok((status, _)) => Err(format!("the download failed: {status}")),
        Err(e) => Err(format!("the download failed: {}", e.message)),
    }
}

/// The SHA-256 of the file `from`, read a piece at a time; with `to`, copied there on the way.
fn copy_summed(from: &Path, to: Option<&Path>) -> io::Result<String> {
    use std::io::{Read, Write};
    let mut file = fs::File::open(from)?;
    let mut out = to.map(fs::File::create).transpose()?;
    let (mut sum, mut piece) = (Sha256::new(), vec![0; 64 * 1024]);
    loop {
        let read = file.read(&mut piece)?;
        if read == 0 {
            return Ok(hex(sum.finish().as_ref()));
        }
        sum.update(&piece[..read]);
        if let Some(out) = &mut out {
            out.write_all(&piece[..read])?;
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn download(client: &Client, url: &str, agent: &str) -> Result<Vec<u8>, String> {
    let call = Call::new(Method::GET, url, agent).ok_or("its address is not supported")?;
    match call.bytes(client).await {
        Ok((status, data)) if status == 200 => Ok(data),
        Ok((status, _)) => Err(format!("the download failed: {status}")),
        Err(e) => Err(format!("the download failed: {}", e.message)),
    }
}

/// The SHA-256 of `data`, which must be `expected` unless that is empty.
pub(crate) fn check_hash(data: &[u8], expected: &str) -> Result<String, String> {
    check_sum(hex(Sha256::hash(data).as_ref()), expected)
}

/// `sum`, which must be `expected` unless that is empty.
fn check_sum(sum: String, expected: &str) -> Result<String, String> {
    if expected.is_empty() || expected.eq_ignore_ascii_case(&sum) {
        return Ok(sum);
    }
    Err("SHA-256 Mismatch, the file is not the one that was published".into())
}

/// Why a file cannot be installed: a code for the panel, which has it in the user's language, and the text for the log.
#[derive(Debug)]
pub(crate) struct Refusal(pub(crate) &'static str, pub(crate) String);

/// The folder of the only plugin in `dir`, which must be the one asked for unless the version is "dev". The errors
/// are for someone who picked a wrong or badly packed ZIP.
pub(crate) fn plugin_folder(dir: &Path, name: &str, version: &str) -> Result<String, Refusal> {
    let mut folders = installed::folders(dir);
    if folders.is_empty() {
        let deeper = || {
            let tops = fs::read_dir(dir).into_iter().flatten().flatten();
            let mut tops = tops.map(|top| top.path()).filter(|top| top.is_dir());
            tops.any(|top| !installed::folders(&top).is_empty())
        };
        let (code, text) = if dir.join("plugin.json").is_file() {
            let text = "the ZIP is packed wrong: the plugin's files must be inside a folder, not at the top";
            ("packed_wrong", text)
        } else if deeper() {
            let text = "the ZIP is packed wrong: the plugin's folder must be at the top, not inside another one";
            ("packed_wrong", text)
        } else {
            let text = "this is not a Decky plugin: there is no plugin.json in the ZIP";
            ("not_plugin", text)
        };
        return Err(Refusal(code, text.into()));
    }
    // the window tells about one plugin, so no other may come with it
    if folders.len() > 1 {
        let text = "there is more than one plugin in the ZIP";
        return Err(Refusal("several_plugins", text.into()));
    }
    if version != "dev" && installed::find(dir, name).is_none() {
        let text = format!("there is no plugin called \"{name}\" in the ZIP");
        return Err(Refusal("other_plugin", text));
    }
    let folder = folders.remove(0);
    // GitHub offers the source code next to the real download
    let plugin = dir.join(&folder);
    if plugin.join("src").is_dir() && !plugin.join("dist/index.js").is_file() {
        let text = "this is the plugin's source code, not a plugin ready to install: dist/index.js is missing";
        return Err(Refusal("source_code", text.into()));
    }
    Ok(folder)
}

/// Downloads the files `package.json` lists in `remote_binary` into the plugin's `bin`.
async fn remote_binaries(client: &Client, agent: &str, plugin: &Path) -> Result<(), String> {
    for Binary { name, url, hash } in binaries(plugin)? {
        eprintln!("core: downloading {name} from {url}");
        let data = download(client, &url, agent)
            .await
            .and_then(|data| check_hash(&data, &hash).map(|_| data))
            .map_err(|e| format!("{name}: {e}"))?;
        let path = plugin.join("bin").join(&name);
        let written = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&path, data));
        written.map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

pub(crate) struct Binary {
    name: String,
    pub(crate) url: String,
    hash: String,
}

/// What `package.json` of the plugin in `plugin` lists in `remote_binary`.
pub(crate) fn binaries(plugin: &Path) -> Result<Vec<Binary>, String> {
    let package = plugin.join("package.json");
    if !package.is_file() {
        return Ok(vec![]);
    }
    let package = installed::object(&package)?;
    let binaries = match package.get("remote_binary") {
        Some(Value::Array(binaries)) => binaries.as_slice(),
        None => &[],
        Some(_) => return Err("\"remote_binary\" in package.json is not a list".into()),
    };
    let mut found = vec![];
    for binary in binaries {
        let field = |key: &str| {
            let text = binary.get(key).and_then(Value::as_str);
            text.ok_or(format!("a remote binary has no \"{key}\""))
        };
        let (name, url, hash) = (field("name")?, field("url")?, field("sha256hash")?);
        let mut parts = Path::new(name).components();
        if name.is_empty() || !parts.all(|c| matches!(c, Component::Normal(_))) {
            return Err(format!("\"{name}\" is not a file name"));
        }
        if hash.is_empty() {
            return Err(format!("{name} has no SHA-256"));
        }
        found.push(Binary {
            name: name.to_owned(),
            url: url.to_owned(),
            hash: hash.to_owned(),
        });
    }
    Ok(found)
}

#[cfg(test)]
pub(crate) fn unpack(zip: &[u8], dir: &Path) -> io::Result<()> {
    unpack_from(io::Cursor::new(zip), dir)
}

/// Most files and bytes one plugin's ZIP may unpack to: far above any real plugin, below filling the disk as root.
pub(crate) const MOST_ENTRIES: usize = 100_000;
const MOST_BYTES: u64 = 4 << 30;

/// Unpacks every entry the way Python's `ZipFile.extractall` does: a link becomes a small text file, a backslash is
/// part of the name, and `..` and absolute paths cannot lead out of `dir`.
fn unpack_from(zip: impl io::Read + io::Seek, dir: &Path) -> io::Result<()> {
    unpack_at_most(zip, dir, MOST_BYTES)
}

fn unpack_at_most(zip: impl io::Read + io::Seek, dir: &Path, most: u64) -> io::Result<()> {
    use io::Read as _;
    let mut archive = zip::ZipArchive::new(zip)
        .map_err(|e| io::Error::other(format!("this is not a ZIP file, or it is damaged ({e})")))?;
    if archive.len() > MOST_ENTRIES {
        return Err(io::Error::other("the ZIP file has too many files"));
    }
    let mut left = most;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?.into_owned();
        let name = name.split('\0').next().unwrap_or_default();
        let parts = name.split('/').filter(|p| !["", ".", ".."].contains(p));
        let path = dir.join(parts.collect::<PathBuf>());
        let context = |e: io::Error| io::Error::new(e.kind(), format!("{name}: {e}"));
        if name.ends_with('/') {
            fs::create_dir_all(&path).map_err(context)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(context)?;
        }
        let mut file = fs::File::create(&path).map_err(context)?;
        let copied = io::copy(&mut (&mut entry).take(left + 1), &mut file).map_err(context)?;
        left = left
            .checked_sub(copied)
            .ok_or_else(|| io::Error::other("the ZIP file unpacks to too much"))?;
    }
    Ok(())
}

/// A folder next to the plugins, so moving between them is one step. `new`: what is being installed; `old`: what it
/// replaces. It has no `plugin.json`, so nothing takes it for a plugin. Deleted with everything in it when dropped.
struct Stage(PathBuf);

impl Stage {
    fn new(plugins: &Path, number: u64) -> io::Result<Self> {
        let stage = Self(plugins.join(format!("{STAGE}{number}")));
        fs::create_dir(&stage.0)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&stage.0, fs::Permissions::from_mode(0o700))?;
        }
        fs::create_dir(stage.new_dir())?;
        fs::create_dir(stage.old_dir())?;
        Ok(stage)
    }

    fn new_dir(&self) -> PathBuf {
        self.0.join("new")
    }

    fn old_dir(&self) -> PathBuf {
        self.0.join("old")
    }

    /// The file itself, while the user is asked about it.
    fn zip(&self) -> PathBuf {
        self.0.join("plugin.zip")
    }

    /// Takes `old` and whatever else is called `folder` out of the plugins folder and puts the new files there; when
    /// that fails, the old ones are back.
    fn swap(&self, plugins: &Path, old: Option<&str>, folder: &str) -> io::Result<()> {
        let mut away = vec![folder];
        away.extend(old.filter(|old| *old != folder));
        let moved = away.iter().try_for_each(|name| {
            let path = plugins.join(name);
            match fs::symlink_metadata(&path) {
                Ok(_) => fs::rename(&path, self.old_dir().join(name)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        });
        let moved =
            moved.and_then(|()| fs::rename(self.new_dir().join(folder), plugins.join(folder)));
        if let Err(e) = moved {
            put_back(&self.old_dir(), plugins);
            return Err(e);
        }
        // What else was in the ZIP, as in Decky, but never over another plugin.
        let rest = fs::read_dir(self.new_dir());
        for entry in rest.into_iter().flatten().flatten() {
            let target = plugins.join(entry.file_name());
            if target.join("plugin.json").exists() {
                continue;
            }
            let _ = remove(&target);
            if let Err(e) = fs::rename(entry.path(), &target) {
                eprintln!("core: cannot put {} in place: {e}", target.display());
            }
        }
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0) {
            eprintln!("core: cannot remove {}: {e}", self.0.display());
        }
    }
}

fn put_back(old: &Path, plugins: &Path) {
    for entry in fs::read_dir(old).into_iter().flatten().flatten() {
        let target = plugins.join(entry.file_name());
        if fs::symlink_metadata(&target).is_err()
            && let Err(e) = fs::rename(entry.path(), &target)
        {
            eprintln!("core: cannot put {} back: {e}", target.display());
        }
    }
}

/// Removes what an install left behind when the loader was killed in the middle; a plugin that was just being
/// replaced comes back.
pub fn clean_up(plugins: &Path) {
    for entry in fs::read_dir(plugins).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(STAGE) {
            let stage = Stage(entry.path());
            // else the new version is in its place, maybe in a folder of another name
            if stage.new_dir().is_dir() && !installed::folders(&stage.new_dir()).is_empty() {
                put_back(&stage.old_dir(), plugins);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn plugins_that_update_themselves_keep_their_origin() {
        let request = |artifact: &str, version: &str, source: Value| {
            let [a, n, v] = [artifact, "A", version].map(Value::from);
            Request::new([Some(&a), Some(&n), Some(&v), None, Some(&source)]).unwrap()
        };
        let (list, github) = ("https://list.example", "https://github.com/o/r/b.zip");
        let before = json!({"artifact": "https://github.com/o/r/a.zip", "source": list});
        let after = |r: &Request, before| came_from(r, before).map(|(a, s)| json!([a, s]));
        let file = request("file:///tmp/a.zip", "1.1", Value::Null);
        let kept = json!(["https://github.com/o/r/a.zip", list]);
        assert_eq!(after(&file, Some(&before)), Some(kept));
        assert_eq!(after(&file, None), None);
        let url = request(github, "1.1", Value::Null);
        assert_eq!(after(&url, Some(&before)), Some(json!([github, list])));
        assert_eq!(after(&url, None), Some(json!([github, null])));
        // the user's own file, and an update from a list
        let own = request("file:///tmp/a.zip", "dev", Value::Null);
        let expected = json!(["file:///tmp/a.zip", null]);
        assert_eq!(after(&own, Some(&before)), Some(expected));
        let other = request(github, "1.1", "https://other.example".into());
        let expected = json!([github, "https://other.example"]);
        assert_eq!(after(&other, Some(&before)), Some(expected));
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drl-installer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(vec![]));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, text) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut found = vec![];
        let mut folders = vec![dir.to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let name = path.strip_prefix(dir).unwrap().to_string_lossy();
                    found.push(name.replace(std::path::MAIN_SEPARATOR, "/"));
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn a_zip_unpacks_to_so_much_at_most() {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(vec![]));
        zip.start_file("p/big", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&[0; 100]).unwrap();
        let zip = zip.finish().unwrap().into_inner();
        let dir = std::env::temp_dir().join(format!("drl-most-{}", std::process::id()));
        assert!(unpack_at_most(io::Cursor::new(&zip), &dir, 99).is_err());
        assert!(unpack_at_most(io::Cursor::new(&zip), &dir, 100).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plugin_sent_in_the_clear_needs_its_sha256() {
        let asked = |artifact: &str, hash: &str| {
            let (a, h) = (json!(artifact), json!(hash));
            Request::new([Some(&a), None, None, Some(&h), None]).is_some()
        };
        assert!(!asked("http://example.com/p.zip", ""));
        assert!(asked("http://example.com/p.zip", "ab12"));
        assert!(asked("https://example.com/p.zip", ""));
        assert!(asked("http://127.0.0.1:8765/p.zip", ""));
        assert!(asked("http://localhost/p.zip", ""));
        assert!(asked("http://[::1]:8765/p.zip", ""));
        assert!(asked("file:///home/deck/p.zip", ""));
    }

    fn request(name: &str, version: &str) -> Request {
        Request::new([
            Some(&json!("file:///x.zip")),
            Some(&json!(name)),
            Some(&json!(version)),
            None,
            None,
        ])
        .unwrap()
    }

    #[test]
    fn nothing_is_unpacked_outside_the_folder() {
        let dir = temp_dir("unpack");
        let zip = zip_of(&[
            ("p/plugin.json", "{}"),
            ("../../up", "1"),
            ("/etc/abs", "2"),
            ("p/./a/../b", "3"),
        ]);
        unpack(&zip, &dir.join("new")).unwrap();
        assert_eq!(
            files(&dir),
            ["new/etc/abs", "new/p/a/b", "new/p/plugin.json", "new/up"]
        );
        assert!(unpack(b"not a zip", &dir).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_the_plugin_that_was_asked_for() {
        let dir = temp_dir("find");
        let plugin = r#"{"name": "Real Name", "author": "a", "flags": []}"#;
        let zip = zip_of(&[("p/plugin.json", plugin), ("p/x/plugin.json", "{}")]);
        unpack(&zip, &dir).unwrap();
        let find = |name, version| plugin_folder(&dir, name, version).map_err(|e| e.1);
        assert_eq!(find("Real Name", "1.0").as_deref(), Ok("p"));
        assert!(find("file name", "1.0").is_err());
        assert_eq!(find("file name", "dev").as_deref(), Ok("p"));
        unpack(&zip_of(&[("q/plugin.json", plugin)]), &dir).unwrap();
        assert!(find("file name", "dev").is_err());
        assert!(find("Real Name", "1.0").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_store_hears_of_its_plugins() {
        let mut from = request("X", "1.0");
        assert_eq!(counter(&from, false), None);
        from.source = "https://example.invalid/plugins.json".into();
        assert_eq!(counter(&from, false), None);
        from.source = DECKY_STORE.into();
        let url = "https://plugins.deckbrew.xyz/plugins/X/versions/1.0/increment?isUpdate=True";
        assert_eq!(counter(&from, true).as_deref(), Some(url));
    }

    #[test]
    fn says_what_is_wrong_with_a_zip() {
        let plugin = r#"{"name": "X", "author": "a", "flags": []}"#;
        for (files, expected) in [
            (
                vec![("plugin.json", plugin), ("main.py", "")],
                "inside a folder",
            ),
            (vec![("a/b/plugin.json", plugin)], "not inside another"),
            (vec![("a/readme.txt", "")], "not a Decky plugin"),
            (vec![], "not a Decky plugin"),
            (
                vec![("x-main/plugin.json", plugin), ("x-main/src/index.tsx", "")],
                "source code",
            ),
        ] {
            let dir = temp_dir("wrong");
            unpack(&zip_of(&files), &dir).unwrap();
            for version in ["dev", "1.0"] {
                let error = plugin_folder(&dir, "X", version).unwrap_err().1;
                assert!(error.contains(expected), "{files:?}: {error}");
            }
            let _ = fs::remove_dir_all(&dir);
        }
        let error = unpack(b"<html>", Path::new("unused")).unwrap_err();
        assert!(error.to_string().contains("not a ZIP"), "{error}");
    }

    #[test]
    fn checksums() {
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(check_hash(b"abc", sum).is_ok());
        assert!(check_hash(b"abc", "").is_ok());
        assert!(check_hash(b"abd", sum).is_err());
        assert!(check_hash(b"abc", "False").is_err());
    }

    #[test]
    fn a_file_is_summed_and_copied_a_piece_at_a_time() {
        let dir = temp_dir("summed");
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect(); // over three pieces
        fs::write(dir.join("a"), &data).unwrap();
        let sum = copy_summed(&dir.join("a"), Some(&dir.join("b"))).unwrap();
        assert_eq!(fs::read(dir.join("b")).unwrap(), data);
        assert_eq!(check_hash(&data, &sum), Ok(sum.clone()));
        assert_eq!(copy_summed(&dir.join("a"), None).unwrap(), sum);
        assert!(copy_summed(&dir.join("missing"), None).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_swap_and_a_killed_install_leave_the_old_version() {
        let dir = temp_dir("swap");
        let put = |path: &str| {
            fs::create_dir_all(dir.join(path)).unwrap();
            fs::write(dir.join(path).join("plugin.json"), path).unwrap();
        };
        put("old-name");
        put("other");
        let stage = Stage::new(&dir, 0).unwrap();
        // the new version is missing, so the last step fails
        assert!(stage.swap(&dir, Some("old-name"), "new-name").is_err());
        assert_eq!(files(&dir), ["old-name/plugin.json", "other/plugin.json"]);

        put(".drl-install-0/new/new-name");
        put(".drl-install-0/new/other");
        fs::create_dir(stage.new_dir().join("extra")).unwrap();
        fs::write(stage.new_dir().join("extra/file"), "").unwrap();
        stage.swap(&dir, Some("old-name"), "new-name").unwrap();
        drop(stage);
        assert_eq!(
            files(&dir),
            ["extra/file", "new-name/plugin.json", "other/plugin.json"]
        );
        let kept = fs::read_to_string(dir.join("other/plugin.json")).unwrap();
        assert_eq!(kept, "other");

        // killed between the two steps
        let stage = Stage::new(&dir, 7).unwrap();
        fs::rename(dir.join("new-name"), stage.old_dir().join("new-name")).unwrap();
        put(".drl-install-7/new/newer-name");
        std::mem::forget(stage);
        clean_up(&dir);
        assert_eq!(
            files(&dir),
            ["extra/file", "new-name/plugin.json", "other/plugin.json"]
        );
        assert!(!dir.join(".drl-install-7").exists());

        // killed after the second
        let stage = Stage::new(&dir, 8).unwrap();
        put(".drl-install-8/old/older-name");
        std::mem::forget(stage);
        clean_up(&dir);
        assert!(!dir.join("older-name").exists() && !dir.join(".drl-install-8").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_can_be_installed() {
        let new = |artifact: Value, hash: Value| {
            Request::new([Some(&artifact), None, None, Some(&hash), None])
        };
        let ok = new(json!("https://a.b/x.zip"), Value::Null).unwrap();
        assert_eq!((ok.name.as_str(), ok.version.as_str()), ("No name", "dev"));
        assert_eq!((ok.hash.as_str(), ok.source), ("", Value::Null));
        assert!(new(json!(""), json!("")).is_none());
        assert!(new(json!("https://nas.local/x.zip"), json!("")).is_some());
        assert!(new(json!(1), json!("")).is_none());
        assert!(new(json!("file:///x"), json!(true)).is_none());
    }

    /// Against Python's `ZipFile.extractall` on real plugins: prints nothing but what differs.
    #[test]
    #[ignore = "needs the folder scripts/dev/metadata.sh prepares"]
    fn same_files_as_python_on_real_plugins() {
        let dir = PathBuf::from(std::env::var("DRL_ZIPS_DIR").expect("DRL_ZIPS_DIR"));
        let expected = installed::object(&dir.join("expected.json")).unwrap();
        let out = temp_dir("python");
        let mut wrong = 0;
        for (path, expected) in &expected {
            let _ = fs::remove_dir_all(&out);
            fs::create_dir_all(&out).unwrap();
            let got = match unpack(&fs::read(path).unwrap(), &out) {
                Err(_) => Value::Null,
                Ok(()) => files(&out)
                    .into_iter()
                    .map(|name| {
                        let sum = Sha256::hash(&fs::read(out.join(&name)).unwrap());
                        let sum = sum.as_ref()[..8].iter().map(|b| format!("{b:02x}"));
                        (name, sum.collect::<String>().into())
                    })
                    .collect::<serde_json::Map<String, Value>>()
                    .into(),
            };
            if got != *expected {
                wrong += 1;
                println!("{path}: different");
            }
        }
        println!("{} files compared, {wrong} different", expected.len());
        let _ = fs::remove_dir_all(&out);
        assert!(wrong == 0 && !expected.is_empty());
    }
}
