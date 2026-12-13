//! The public list of harmful plugins (docs/design/install-window.md, "Block list"): one that is on it cannot be installed,
//! and an installed one is turned off once. The list is only read; nothing is sent about the plugins that are here.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use drl_settings::Settings;
use hyper::Method;
use serde_json::{Map, Value, json};

use crate::manager::Manager;
use crate::net::Client;
use crate::plugins::lock;
use crate::requests::Call;

pub const ADDRESS: &str =
    "https://raw.githubusercontent.com/DeckyReloaded/plugin-list/list/blocked.json";
/// In the trusted settings (`Manager::trusted`): where a plugin was installed from, by its name.
pub(crate) const ORIGINS: &str = "drl_plugin_origins";
/// In loader.json: the plugins turned off because of the list, by their name. The user may turn one on again.
pub(crate) const TURNED_OFF: &str = "drl_blocked_plugins";
const FORMAT: &str = "decky-reloaded-blocked";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// A list this young is not read again before an install.
const FRESH: Duration = Duration::from_secs(10 * 60);
/// An install does not wait longer for the list; then the last copy counts.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Entry {
    repo: Option<String>,
    sha256: Option<String>,
    name: Option<String>,
    author: Option<String>,
    /// Why, by language: `{"en": …, "pl": …}`.
    pub(crate) reason: Value,
}

/// What is known about a plugin.
pub(crate) struct Known<'a> {
    pub(crate) name: &'a str,
    pub(crate) author: &'a Value,
    pub(crate) artifact: &'a str,
    pub(crate) sha256: &'a str,
}

impl Entry {
    /// `None`: not one this loader understands. A field it does not know may narrow the entry, so it is not read without it.
    fn read(entry: &Value) -> Option<Self> {
        let mut read = Self::default();
        for (key, value) in entry.as_object()? {
            let field = match key.as_str() {
                "repo" => &mut read.repo,
                "sha256" => &mut read.sha256,
                "name" => &mut read.name,
                "author" => &mut read.author,
                "reason" => {
                    read.reason = value.clone();
                    continue;
                }
                "date" => continue,
                _ => return None,
            };
            *field = Some(value.as_str().filter(|text| !text.is_empty())?.to_owned());
        }
        // a name alone would also hit other people's plugins
        let named = read.name.is_some() && read.author.is_some();
        (read.repo.is_some() || read.sha256.is_some() || named).then_some(read)
    }

    fn matches(&self, plugin: &Known) -> bool {
        let is = |wanted: &Option<String>, given: Option<&str>| match wanted {
            Some(wanted) => given.is_some_and(|given| given.eq_ignore_ascii_case(wanted)),
            None => true,
        };
        is(&self.repo, repo_of(plugin.artifact).as_deref())
            && is(&self.sha256, Some(plugin.sha256))
            && is(&self.name, Some(plugin.name))
            && is(&self.author, plugin.author.as_str())
    }

    /// Says which entry turned a plugin off: another one may do it again.
    fn id(&self) -> Value {
        json!([self.repo, self.sha256, self.name, self.author])
    }

    /// For the log.
    pub(crate) fn text(&self) -> String {
        let reason = self.reason["en"].as_str().unwrap_or("no reason given");
        format!("this plugin is blocked: {reason}")
    }
}

/// `owner/name` of an address on GitHub.
fn repo_of(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let mut parts = rest.split(['/', '?', '#']);
    let host = parts.next()?;
    if !host.eq_ignore_ascii_case("github.com") {
        return None;
    }
    let (owner, name) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !name.is_empty()).then(|| format!("{owner}/{name}"))
}

fn parse(text: &[u8]) -> Result<Vec<Entry>, String> {
    let list: Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
    if list["format"] != FORMAT || list["version"] != 1 {
        return Err("not a list this loader can read".into());
    }
    let entries = list["blocked"].as_array().ok_or("it has no entries")?;
    Ok(entries.iter().filter_map(Entry::read).collect())
}

pub(crate) fn object(settings: &Settings, key: &str) -> Map<String, Value> {
    match settings.get(key) {
        Some(Value::Object(object)) => object.clone(),
        _ => Map::new(),
    }
}

#[derive(Clone)]
pub(crate) struct Blocklist {
    manager: Manager,
    /// `None`: nothing is blocked.
    url: Option<String>,
    /// The last good copy.
    file: Option<PathBuf>,
    entries: Arc<Mutex<Vec<Entry>>>,
    /// When the list was last asked for; held while it is.
    asked: Arc<tokio::sync::Mutex<Option<Instant>>>,
}

impl Blocklist {
    pub(crate) fn new(manager: Manager, url: Option<String>, file: Option<PathBuf>) -> Self {
        let copy = file.as_ref().and_then(|file| fs::read(file).ok());
        let entries = copy.and_then(|text| parse(&text).ok());
        Self {
            manager,
            url,
            file,
            entries: Arc::new(Mutex::new(entries.unwrap_or_default())),
            asked: Arc::default(),
        }
    }

    /// Once all plugins are started and then every 6 hours: reads the list and turns off what is on it.
    pub(crate) async fn check_regularly(self, client: Client) {
        while !self.manager.ready() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        loop {
            self.read(&client, Duration::ZERO).await;
            self.turn_off_installed();
            tokio::time::sleep(CHECK_EVERY).await;
        }
    }

    /// Reads the list again before an install, unless that was just done.
    pub(crate) async fn refresh(&self, client: &Client) {
        if self.read(client, FRESH).await {
            self.turn_off_installed();
        }
    }

    /// `true`: there is a new list.
    async fn read(&self, client: &Client, fresh: Duration) -> bool {
        let (Some(url), Some(identity)) = (&self.url, self.manager.identity()) else {
            return false;
        };
        let mut asked = self.asked.lock().await;
        if asked.is_some_and(|at| at.elapsed() < fresh) {
            return false;
        }
        let list = async {
            let call = Call::new(Method::GET, url, &identity.user_agent);
            let call = call.ok_or("its address is not supported")?;
            let (status, text) = call.bytes(client).await.map_err(|e| e.message)?;
            if status != 200 {
                return Err(status.to_string());
            }
            Ok::<_, String>((parse(&text)?, text))
        };
        let list = tokio::time::timeout(PATIENCE, list).await;
        *asked = Some(Instant::now());
        let (entries, text) = match list.unwrap_or_else(|_| Err("it took too long".into())) {
            Ok(list) => list,
            Err(e) => {
                eprintln!(
                    "core: cannot read the list of blocked plugins, the last copy counts: {e}"
                );
                return false;
            }
        };
        if *lock(&self.entries) == entries {
            return false;
        }
        eprintln!(
            "core: the list of blocked plugins has {} entries",
            entries.len()
        );
        *lock(&self.entries) = entries;
        if let Some(file) = &self.file {
            let new = file.with_extension("new");
            if let Err(e) = fs::write(&new, text).and_then(|()| fs::rename(&new, file)) {
                eprintln!("core: cannot write {}: {e}", file.display());
            }
        }
        true
    }

    pub(crate) fn find(&self, plugin: &Known) -> Option<Entry> {
        let entries = lock(&self.entries);
        entries.iter().find(|entry| entry.matches(plugin)).cloned()
    }

    pub(crate) fn find_installed(&self, name: &str, author: &Value) -> Option<Entry> {
        if lock(&self.entries).is_empty() {
            return None;
        }
        let origin = self.manager.trusted(|s| object(s, ORIGINS).remove(name));
        let origin = origin.flatten().unwrap_or_default();
        self.find(&Known {
            name,
            author,
            artifact: origin["artifact"].as_str().unwrap_or_default(),
            sha256: origin["sha256"].as_str().unwrap_or_default(),
        })
    }

    fn turn_off_installed(&self) {
        for plugin in self.manager.loaded() {
            if let Some(entry) = self.find_installed(&plugin.name, &plugin.author) {
                let me = self.clone();
                self.manager.queue(&plugin.name.clone(), async move {
                    me.turn_off(&plugin.name, entry).await;
                });
            }
        }
    }

    /// Only the first time: after that the user decides.
    async fn turn_off(&self, name: &str, entry: Entry) {
        let known = self
            .manager
            .settings(|s| object(s, TURNED_OFF).remove(name));
        let known = known.flatten().unwrap_or_default();
        if known["entry"] == entry.id() || self.manager.folder(name).is_none() {
            return;
        }
        eprintln!("core: turning off {name}: {}", entry.text());
        if let Err(e) = self.manager.disable(name).await {
            return eprintln!("core: {name} was not turned off: {}", e.message);
        }
        let written = self.manager.settings(|s| {
            let mut off = object(s, TURNED_OFF);
            let this = json!({"entry": entry.id(), "reason": entry.reason, "told": false});
            off.insert(name.to_owned(), this);
            s.set(TURNED_OFF, off.into())
        });
        if let Some(Err(e)) = written {
            eprintln!("core: cannot write that {name} was turned off: {e}");
        }
        self.manager.event("drl/plugins_blocked", json!([]));
    }

    /// The plugins turned off that the user was not told about yet, each once: the panel may not have been there.
    pub(crate) fn news(&self) -> Value {
        let news = self.manager.settings(|s| {
            let mut off = object(s, TURNED_OFF);
            let mut news = vec![];
            for (name, this) in &mut off {
                if this["told"] == false {
                    this["told"] = true.into();
                    news.push(json!({"name": name, "reason": this["reason"]}));
                }
            }
            if !news.is_empty()
                && let Err(e) = s.set(TURNED_OFF, off.into())
            {
                eprintln!("core: cannot write which blocked plugins the user knows about: {e}");
            }
            news
        });
        news.unwrap_or_default().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(entries: Value) -> Vec<Entry> {
        let list = json!({"format": FORMAT, "version": 1, "blocked": entries});
        parse(list.to_string().as_bytes()).unwrap()
    }

    fn blocks(entries: &[Entry], plugin: [&str; 4]) -> bool {
        let [name, author, artifact, sha256] = plugin;
        let author = &author.into();
        let plugin = Known {
            name,
            author,
            artifact,
            sha256,
        };
        entries.iter().any(|entry| entry.matches(&plugin))
    }

    const FILE: &str = "https://github.com/Bad/Plugin/releases/download/v1/p.zip";

    #[test]
    fn all_fields_of_an_entry_must_match() {
        let repo =
            list(json!([{"repo": "bad/plugin", "reason": {"en": "x"}, "date": "2026-12-11"}]));
        assert!(blocks(&repo, ["A", "B", FILE, ""]));
        assert!(!blocks(
            &repo,
            ["A", "B", "https://github.com/bad/plugin2/x", ""]
        ));
        assert!(!blocks(
            &repo,
            ["A", "B", "https://evil.example/bad/plugin/x", ""]
        ));
        assert!(!blocks(&repo, ["A", "B", "file:///bad/plugin", ""]));

        let file = list(json!([{"sha256": "AB12"}]));
        assert!(blocks(&file, ["A", "B", "", "ab12"]));
        assert!(!blocks(&file, ["A", "B", "", ""]));

        let name = list(json!([{"name": "A", "author": "B"}]));
        assert!(blocks(&name, ["A", "B", "", ""]));
        assert!(!blocks(&name, ["A", "C", "", ""]));

        let both = list(json!([{"repo": "bad/plugin", "name": "A"}]));
        assert!(blocks(&both, ["A", "B", FILE, ""]));
        assert!(!blocks(&both, ["C", "B", FILE, ""]));
    }

    #[test]
    fn entries_that_say_too_little_are_left_out() {
        let entries = json!([
            {"name": "A"}, {"author": "B"}, {"reason": {}}, {}, 1, {"repo": ""}, {"repo": 1},
            {"repo": "a/b", "versions": ["1.0"]}, {"repo": "good/entry"},
        ]);
        assert_eq!(list(entries).len(), 1);
    }

    #[test]
    fn other_files_are_not_a_list() {
        for text in ["", "404: Not Found", "[]", "{}"] {
            assert!(parse(text.as_bytes()).is_err(), "{text}");
        }
        let newer = json!({"format": FORMAT, "version": 2, "blocked": []});
        assert!(parse(newer.to_string().as_bytes()).is_err());
        let other = json!({"format": "decky-reloaded-list", "version": 1, "blocked": []});
        assert!(parse(other.to_string().as_bytes()).is_err());
    }
}
