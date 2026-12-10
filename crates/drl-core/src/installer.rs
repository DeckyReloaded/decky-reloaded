//! Installs, updates and removes plugins (docs/design/installer.md). A new version is downloaded, checked and unpacked
//! next to the installed ones first; the old one is only touched when that worked.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Cursor};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use drl_settings::Settings;
use graviola::hashing::{Hash, Sha256};
use hyper::Method;
use serde_json::{Map, Value, json};

use crate::host_user;
use crate::installed::{self, Plugin};
use crate::manager::Manager;
use crate::net::{Client, Url};
use crate::plugins::lock;
use crate::requests::{Call, Identity};
use crate::routes::RouteError;
use crate::ws::reply;

const DECKY_STORE: &str = "https://plugins.deckbrew.xyz/plugins";
/// What a plugin's entry in loader.json is removed from when the plugin is.
const NAME_LISTS: [&str; 4] = [
    "frozenPlugins",
    "hiddenPlugins",
    "pluginOrder",
    "disabled_plugins",
];
const ORIGINS: &str = "drl_plugin_origins";
const STAGE: &str = ".drl-install-";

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
    /// `None`: something only the backend understands, also what it refuses.
    fn new(fields: [Option<&Value>; 5]) -> Option<Self> {
        let [artifact, name, version, hash, source] = fields;
        let text = |value: Option<&Value>, default: &str| match value {
            None => Some(default.to_owned()),
            Some(value) => value.as_str().map(str::to_owned),
        };
        let artifact = text(artifact, "")?;
        let reachable = |url: &str| Url::parse(url).is_some_and(|url| !url.needs_system_resolver());
        if !artifact.starts_with("file://") && !reachable(&artifact) {
            return None;
        }
        Some(Self {
            artifact,
            name: text(name, "No name")?,
            version: text(version, "dev")?,
            hash: match hash {
                Some(Value::Null | Value::Bool(false)) => String::new(),
                hash => text(hash, "")?,
            },
            source: source.filter(|s| s.is_string()).cloned().into(),
        })
    }
}

#[derive(Clone)]
pub struct Installer {
    manager: Manager,
    /// Waiting for the user's yes, by the id sent with the question.
    requests: Arc<Mutex<HashMap<String, Vec<Request>>>>,
    stages: Arc<AtomicU64>,
}

impl Installer {
    pub fn new(manager: Manager) -> Self {
        Self {
            manager,
            requests: Arc::default(),
            stages: Arc::default(),
        }
    }

    // ---- routes ----

    /// Starts a call that is answered later; `false`: not one, or the backend's.
    pub(crate) fn start_call(
        &self,
        network: impl FnOnce() -> Option<(Client, Identity)>,
        route: &str,
        args: &[Value],
        id: i64,
        token: u64,
    ) -> bool {
        if !self.manager.ready() {
            return false;
        }
        let me = self.clone();
        let answer = move |result: Result<(), String>| {
            let result = result.map(|()| Value::Null).map_err(|message| RouteError {
                name: "InstallError",
                message,
            });
            lock(&me.manager.processes.frontend).finish(id, token, reply(id, result));
        };
        let me = self.clone();
        match (route, args) {
            ("utilities/install_plugin", args) if args.len() <= 6 => {
                let fields = [0, 1, 2, 3, 5].map(|i| args.get(i));
                let (Some(request), Some(_)) = (Request::new(fields), network()) else {
                    return false;
                };
                let kind = args.get(4).cloned().unwrap_or(json!(0));
                let hash = args.get(3).cloned().unwrap_or(json!(""));
                let question = json!([request.name, request.version, null, hash, kind]);
                tokio::spawn(async move {
                    me.ask_user(
                        "loader/add_plugin_install_prompt",
                        question,
                        2,
                        vec![request],
                    );
                    answer(Ok(()));
                });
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
                let (Some(requests), Some(_)) = (requests, network()) else {
                    return false;
                };
                let question = json!([null, list]);
                tokio::spawn(async move {
                    let event = "loader/add_multiple_plugins_install_prompt";
                    me.ask_user(event, question, 0, requests);
                    answer(Ok(()));
                });
            }
            ("utilities/confirm_plugin_install", [Value::String(request)]) => {
                if !lock(&self.requests).contains_key(request) {
                    return false;
                }
                let Some((client, identity)) = network() else {
                    return false;
                };
                let requests = lock(&self.requests).remove(request).unwrap_or_default();
                tokio::spawn(async move {
                    let mut failed = vec![];
                    for request in requests {
                        if let Err(e) = me.install(&client, &identity.user_agent, &request).await {
                            eprintln!("core: {} was not installed: {e}", request.name);
                            failed.push(format!("{}: {e}", request.name));
                        }
                    }
                    answer(match failed.is_empty() {
                        true => Ok(()),
                        false => Err(failed.join("\n")),
                    });
                });
            }
            ("utilities/cancel_plugin_install", [Value::String(request)]) => {
                if lock(&self.requests).remove(request).is_none() {
                    return false;
                }
                tokio::spawn(async move { answer(Ok(())) });
            }
            ("utilities/uninstall_plugin", [Value::String(name), rest @ ..]) => {
                let remove_data = match rest {
                    [] => false,
                    [Value::Bool(remove_data)] => *remove_data,
                    _ => return false,
                };
                let dir = self.manager.plugins_dir();
                if dir.and_then(|dir| installed::find(&dir, name)).is_none() {
                    return false; // the backend knows how Decky refuses it
                }
                let plugin = name.clone();
                self.manager.queue(name, async move {
                    if let Err(e) = me.uninstall(&plugin, remove_data).await {
                        eprintln!("core: {plugin} was not uninstalled: {e}");
                    }
                    answer(Ok(())); // as in Decky; the plugin's place in the panel shows it
                });
            }
            _ => return false,
        }
        true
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
        waiting.insert(id, requests);
        drop(waiting);
        self.manager.event(event, args);
    }

    fn progress(&self, percent: u8, step: &str) {
        let step = format!("Store.download_progress_info.{step}");
        let args = json!([percent, step]);
        self.manager.event("loader/plugin_download_info", args);
    }

    // ---- installing ----

    async fn install(&self, client: &Client, agent: &str, request: &Request) -> Result<(), String> {
        let name = &request.name;
        let plugins = self.manager.plugins_dir().ok_or("no plugins folder")?;
        self.manager
            .event("loader/plugin_download_start", json!([name]));
        self.progress(5, "start");
        let zip = match request.artifact.strip_prefix("file://") {
            Some(path) => {
                eprintln!("core: installing {name} {} from a file", request.version);
                self.progress(10, "open_zip");
                let read = tokio::task::spawn_blocking({
                    let path = path.to_owned();
                    move || fs::read(path)
                });
                let read = read.await.map_err(|e| e.to_string())?;
                read.map_err(|e| format!("cannot read {path}: {e}"))?
            }
            None => {
                eprintln!("core: installing {name} {} from its URL", request.version);
                self.progress(10, "download_zip");
                let zip = download(client, &request.artifact, agent).await?;
                self.progress(70, "increment_count");
                let update = installed::find(&plugins, name).is_some();
                self.count_install(client.clone(), agent, request, update);
                zip
            }
        };
        self.progress(75, "parse_zip");
        check_hash(&zip, &request.hash)?;

        let number = self.stages.fetch_add(1, Ordering::Relaxed);
        let stage = Stage::new(&plugins, number).map_err(|e| format!("cannot unpack it: {e}"))?;
        let unpacked = tokio::task::spawn_blocking({
            let new = stage.new_dir();
            move || unpack(&zip, &new)
        });
        let unpacked = unpacked.await.map_err(|e| e.to_string())?;
        unpacked.map_err(|e| e.to_string())?;
        let folder = plugin_folder(&stage.new_dir(), request)?;
        let plugin = installed::read(&stage.new_dir(), &folder)
            .map_err(|e| format!("the plugin's files are wrong: {e}"))?;

        self.progress(78, "download_remote");
        let dir = stage.new_dir().join(&folder);
        remote_binaries(client, agent, &dir)
            .await
            .map_err(|e| format!("Could not download remote binaries: {e}"))?;
        let owned = tokio::task::spawn_blocking(move || give_to_user(&dir));
        let owned = owned.await.map_err(|e| e.to_string())?;
        owned.map_err(|e| format!("cannot set its owner: {e}"))?;

        let (tx, rx) = tokio::sync::oneshot::channel();
        let (me, name, request) = (self.clone(), plugin.name.clone(), request.clone());
        self.manager.queue(&name, async move {
            let _ = tx.send(me.put_in_place(&stage, plugin, &request).await);
        });
        rx.await.map_err(|e| e.to_string())??;
        self.manager
            .event("loader/plugin_download_finish", json!([name]));
        Ok(())
    }

    /// Replaces the old version, if there is one, and loads the new one.
    async fn put_in_place(
        &self,
        stage: &Stage,
        plugin: Plugin,
        request: &Request,
    ) -> Result<(), String> {
        let plugins = self.manager.plugins_dir().ok_or("no plugins folder")?;
        let old = installed::find(&plugins, &plugin.name);
        if old.is_some() {
            self.progress(80, "uninstalling_previous");
            self.stop(&plugin.name).await;
        }
        // another plugin in a folder of the same name makes place, as its files do in Decky
        let other = self.manager.name_of(&plugin.folder);
        let other = other.filter(|other| *other != plugin.name);
        if let Some(other) = &other {
            self.stop(other).await;
        }
        self.progress(90, "installing_plugin");
        if let Err(e) = stage.swap(&plugins, old.as_deref(), &plugin.folder) {
            for folder in old.into_iter().chain(other.map(|_| plugin.folder)) {
                self.manager.load_again(&folder).await;
            }
            return Err(format!("cannot move it into the plugins folder: {e}"));
        }
        let written = self.manager.settings(|s| {
            if old.is_none() {
                let mut order = names(s, "pluginOrder");
                if !order.iter().any(|n| *n == plugin.name) {
                    order.push(plugin.name.clone().into());
                    s.set("pluginOrder", order.into())?;
                }
            }
            let mut origins = origins(s);
            let time = SystemTime::now().duration_since(UNIX_EPOCH);
            let origin = json!({
                "artifact": request.artifact, "source": request.source, "version": plugin.version,
                "time": time.unwrap_or_default().as_secs(),
            });
            origins.insert(plugin.name.clone(), origin);
            s.set(ORIGINS, origins.into())
        });
        if let Some(Err(e)) = written {
            eprintln!("core: cannot write the settings of {}: {e}", plugin.name);
        }
        eprintln!("core: installed {} {}", plugin.name, plugin.version);
        self.manager.load_again(&plugin.folder).await;
        if self.manager.is_disabled(&plugin.name) {
            // it stays disabled; the panel learns the new version
            let args = json!([plugin.name, plugin.version]);
            self.manager.event("loader/disable_plugin", args);
        }
        Ok(())
    }

    /// Ends the plugin for good: `_unload` and `_uninstall` run while its files are still there.
    async fn stop(&self, name: &str) {
        self.manager.event("loader/unload_plugin", json!([name]));
        let msg = json!({"type": "remove_plugin", "name": name});
        if let Err(e) = self.manager.ask(msg).await {
            eprintln!("core: could not stop {name}: {e}");
        }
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

    // ---- uninstalling ----

    async fn uninstall(&self, name: &str, remove_data: bool) -> Result<(), String> {
        let plugins = self.manager.plugins_dir().ok_or("no plugins folder")?;
        let Some(folder) = installed::find(&plugins, name) else {
            return Ok(()); // removed by the operation before
        };
        eprintln!("core: uninstalling {name}");
        let number = self.stages.fetch_add(1, Ordering::Relaxed);
        let stage = Stage::new(&plugins, number).map_err(|e| e.to_string())?;
        self.stop(name).await;
        // out of the way in one step; `stage` then deletes it
        if let Err(e) = fs::rename(plugins.join(&folder), stage.new_dir().join(&folder)) {
            self.manager.load_again(&folder).await; // still installed, so the panel must show it
            return Err(e.to_string());
        }
        let written = self.manager.settings(|s| {
            for key in NAME_LISTS {
                let mut list = names(s, key);
                let before = list.len();
                list.retain(|n| n != name); // Decky's reinstalls leave some twice in `pluginOrder`
                if list.len() != before {
                    s.set(key, list.into())?;
                }
            }
            let mut origins = origins(s);
            match origins.shift_remove(name) {
                Some(_) => s.set(ORIGINS, origins.into()),
                None => Ok(()),
            }
        });
        if let Some(Err(e)) = written {
            eprintln!("core: cannot write the settings of {name}: {e}");
        }
        let home = host_user::unprivileged_path().or_else(|| self.manager.root());
        if let Some(home) = home {
            for kind in ["settings", "data", "logs"] {
                let dir = home.join(kind).join(&folder);
                let removed = match remove_data {
                    true => remove(&dir),
                    false => fs::remove_dir(&dir).or(Ok(())), // only an empty one
                };
                if let Err(e) = removed
                    && e.kind() != io::ErrorKind::NotFound
                {
                    eprintln!("core: cannot remove {}: {e}", dir.display());
                }
            }
        }
        Ok(())
    }
}

fn names(settings: &Settings, key: &str) -> Vec<Value> {
    match settings.get(key) {
        Some(Value::Array(names)) => names.clone(),
        _ => vec![],
    }
}

fn origins(settings: &Settings) -> Map<String, Value> {
    match settings.get(ORIGINS) {
        Some(Value::Object(origins)) => origins.clone(),
        _ => Map::new(),
    }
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

async fn download(client: &Client, url: &str, agent: &str) -> Result<Vec<u8>, String> {
    let call = Call::new(Method::GET, url, agent).ok_or("its address is not supported")?;
    match call.bytes(client).await {
        Ok((status, data)) if status == 200 => Ok(data),
        Ok((status, _)) => Err(format!("the download failed: {status}")),
        Err(e) => Err(format!("the download failed: {}", e.message)),
    }
}

pub(crate) fn check_hash(data: &[u8], expected: &str) -> Result<(), String> {
    let sum: String = Sha256::hash(data)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if expected.is_empty() || expected.eq_ignore_ascii_case(&sum) {
        return Ok(());
    }
    Err("SHA-256 Mismatch, the file is not the one that was published".into())
}

/// The folder of the plugin that was asked for. Version "dev": the only plugin there is, whatever its name. The errors
/// are for someone who picked a wrong or badly packed ZIP.
fn plugin_folder(dir: &Path, request: &Request) -> Result<String, String> {
    let mut folders = installed::folders(dir);
    if folders.is_empty() {
        let deeper = || {
            let tops = fs::read_dir(dir).into_iter().flatten().flatten();
            let mut tops = tops.map(|top| top.path()).filter(|top| top.is_dir());
            tops.any(|top| !installed::folders(&top).is_empty())
        };
        return Err(if dir.join("plugin.json").is_file() {
            "the ZIP is packed wrong: the plugin's files must be inside a folder, not at the top"
        } else if deeper() {
            "the ZIP is packed wrong: the plugin's folder must be at the top, not inside another one"
        } else {
            "this is not a Decky plugin: there is no plugin.json in the ZIP"
        }
        .into());
    }
    let folder = if request.version != "dev" {
        installed::find(dir, &request.name)
            .ok_or_else(|| format!("there is no plugin called \"{}\" in the ZIP", request.name))?
    } else if folders.len() == 1 {
        folders.remove(0)
    } else {
        return Err("there is more than one plugin in the ZIP".into());
    };
    // GitHub offers the source code next to the real download
    let plugin = dir.join(&folder);
    if plugin.join("src").is_dir() && !plugin.join("dist/index.js").is_file() {
        return Err(
            "this is the plugin's source code, not a plugin ready to install: dist/index.js is missing"
                .into(),
        );
    }
    Ok(folder)
}

/// Downloads the files `package.json` lists in `remote_binary` into the plugin's `bin`.
async fn remote_binaries(client: &Client, agent: &str, plugin: &Path) -> Result<(), String> {
    let package = plugin.join("package.json");
    if !package.is_file() {
        return Ok(());
    }
    let package = installed::object(&package)?;
    let binaries = match package.get("remote_binary") {
        Some(Value::Array(binaries)) => binaries.as_slice(),
        None => &[],
        Some(_) => return Err("\"remote_binary\" in package.json is not a list".into()),
    };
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
        eprintln!("core: downloading {name} from {url}");
        let data = download(client, url, agent)
            .await
            .and_then(|data| check_hash(&data, hash).map(|()| data))
            .map_err(|e| format!("{name}: {e}"))?;
        let path = plugin.join("bin").join(name);
        let written = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&path, data));
        written.map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

/// Unpacks every entry the way Python's `ZipFile.extractall` does: a link becomes a small text file, a backslash is
/// part of the name, and `..` and absolute paths cannot lead out of `dir`.
fn unpack(zip: &[u8], dir: &Path) -> io::Result<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip))
        .map_err(|e| io::Error::other(format!("this is not a ZIP file, or it is damaged ({e})")))?;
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
        io::copy(&mut entry, &mut file).map_err(context)?;
    }
    Ok(())
}

/// Owners and modes as Decky sets them: the plugin's own folder and its plugin.json belong to the loader, so the user
/// cannot turn the plugin into a root one, the rest to the user the plugin runs as.
#[cfg(unix)]
fn give_to_user(plugin: &Path) -> io::Result<()> {
    use std::os::unix::fs::{PermissionsExt, lchown};
    if std::env::var("CHOWN_PLUGIN_PATH").is_ok_and(|v| v != "1") {
        return Ok(());
    }
    let (uid, gid) = (nix::unistd::geteuid(), nix::unistd::getegid());
    let own = (uid.as_raw(), gid.as_raw());
    let json = plugin.join("plugin.json");
    let root = match installed::object(&json)
        .map_err(io::Error::other)?
        .get("flags")
    {
        Some(Value::Array(flags)) => flags.iter().any(|f| f == "root"),
        Some(Value::String(flags)) => flags.contains("root"),
        _ => false,
    };
    let user = match root || !uid.is_root() {
        true => own, // only root can give files away
        false => host_user::ids().ok_or_else(|| io::Error::other("the Steam user is unknown"))?,
    };
    let mut files = vec![];
    let mut folders = vec![plugin.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            files.push(entry.path());
            if entry.file_type()?.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    // Modes first, while nobody but the loader can reach the files: `chmod` follows links.
    if uid.is_root() {
        for path in files.iter().chain([&plugin.to_owned()]) {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
    }
    for path in files.iter().filter(|path| **path != json) {
        lchown(path, Some(user.0), Some(user.1))?;
    }
    lchown(&json, Some(own.0), Some(own.1))?;
    lchown(plugin, Some(own.0), Some(own.1))
}

#[cfg(not(unix))]
fn give_to_user(_plugin: &Path) -> io::Result<()> {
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
            put_back(&entry.path().join("old"), plugins);
            drop(Stage(entry.path()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drl-installer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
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
        let find = |name, version| plugin_folder(&dir, &request(name, version));
        assert_eq!(find("Real Name", "1.0").as_deref(), Ok("p"));
        assert!(find("file name", "1.0").is_err());
        assert_eq!(find("file name", "dev").as_deref(), Ok("p"));
        unpack(&zip_of(&[("q/plugin.json", plugin)]), &dir).unwrap();
        assert!(find("file name", "dev").is_err());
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
                let error = plugin_folder(&dir, &request("X", version)).unwrap_err();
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
        std::mem::forget(stage);
        clean_up(&dir);
        assert_eq!(
            files(&dir),
            ["extra/file", "new-name/plugin.json", "other/plugin.json"]
        );
        assert!(!dir.join(".drl-install-7").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn requests_the_backend_must_handle() {
        let new = |artifact: Value, hash: Value| {
            Request::new([Some(&artifact), None, None, Some(&hash), None])
        };
        let ok = new(json!("https://a.b/x.zip"), Value::Null).unwrap();
        assert_eq!((ok.name.as_str(), ok.version.as_str()), ("No name", "dev"));
        assert_eq!((ok.hash.as_str(), ok.source), ("", Value::Null));
        assert!(new(json!(""), json!("")).is_none());
        assert!(new(json!("https://nas.local/x.zip"), json!("")).is_none());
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
                    .collect::<Map<String, Value>>()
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
