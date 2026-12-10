//! What is installed in the plugins folder (docs/design/plugin-host.md, "Reading a plugin"), read the way the
//! backend's `PluginWrapper` reads it: a plugin one of them refuses, the other refuses too.

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use serde_json::{Map, Value};

use crate::owners::has_flag;

#[derive(Clone, Debug, PartialEq)]
pub struct Plugin {
    pub folder: String,
    pub name: String,
    /// From `package.json`, as it is written there; null without that file.
    pub version: Value,
    /// 1: an ES module (`"type": "module"`), 0: the older IIFE bundle.
    pub load_type: u8,
    /// The `debug` flag: the plugin is reloaded when its files change.
    pub debug: bool,
    /// No `main.py`, so no process.
    pub passive: bool,
    /// What else the plugin's process is told, from `plugin.json`.
    pub flags: Value,
    pub author: Value,
    pub api_version: Value,
    /// When the files that make the plugin were changed: a change already loaded needs no reload.
    pub changed: [Option<SystemTime>; 3],
}

impl Plugin {
    /// Name and version, as the log and some errors have it.
    pub(crate) fn label(&self) -> String {
        match self.version.as_str() {
            Some(version) if !version.is_empty() => format!("{} (v{version})", self.name),
            _ => self.name.clone(),
        }
    }
}

/// Reads the plugin in `<dir>/<folder>`; the error says what is wrong with it.
pub fn read(dir: &Path, folder: &str) -> Result<Plugin, String> {
    let root = dir.join(folder);
    let plugin = object(&root.join("plugin.json"))?;
    let field = |key: &str| {
        plugin
            .get(key)
            .ok_or(format!("plugin.json has no \"{key}\""))
    };
    let name = field("name")?
        .as_str()
        .ok_or("\"name\" in plugin.json is not a text")?;
    let author = field("author")?.clone();
    let flags = field("flags")?.clone();
    if !flags.is_array() && !flags.is_string() {
        return Err("\"flags\" in plugin.json is not a list".into());
    }
    let package = root.join("package.json");
    let (version, load_type) = if package.is_file() {
        let package = object(&package)?;
        let version = package
            .get("version")
            .ok_or("package.json has no \"version\"")?;
        let module = package.get("type").is_some_and(|t| t == "module");
        (version.clone(), module.into())
    } else {
        (Value::Null, 0)
    };
    Ok(Plugin {
        folder: folder.to_owned(),
        name: name.to_owned(),
        version,
        load_type,
        debug: has_flag(&flags, "debug"),
        passive: !root.join("main.py").is_file(),
        flags,
        author,
        api_version: plugin.get("api_version").cloned().unwrap_or(0.into()),
        changed: ["plugin.json", "main.py", "dist/index.js"].map(|file| {
            fs::metadata(root.join(file))
                .and_then(|meta| meta.modified())
                .ok()
        }),
    })
}

/// Every plugin folder in the order the system lists them (Decky does not sort either). Broken plugins are logged
/// and left out; of two with the same name the later one stays, in the later place.
pub fn scan(dir: &Path) -> Vec<Plugin> {
    let mut plugins: Vec<Plugin> = vec![];
    for folder in folders(dir) {
        match read(dir, &folder) {
            Ok(plugin) => {
                plugins.retain(|p| p.name != plugin.name);
                plugins.push(plugin);
            }
            Err(e) => eprintln!("core: Could not load {folder}: {e}"),
        }
    }
    plugins
}

/// The folder of the plugin called `name`, like the backend's `find_plugin_folder`: the first that matches, whatever
/// else is wrong with it.
pub fn find(dir: &Path, name: &str) -> Option<String> {
    folders(dir).into_iter().find(|folder| {
        object(&dir.join(folder).join("plugin.json"))
            .is_ok_and(|p| p.get("name").is_some_and(|n| n == name))
    })
}

pub(crate) fn folders(dir: &Path) -> Vec<String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("core: cannot read {}: {e}", dir.display());
            return vec![];
        }
    };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("plugin.json").is_file())
        .filter_map(|e| match e.file_name().into_string() {
            Ok(name) => Some(name),
            Err(name) => {
                eprintln!("core: the name of plugin folder {name:?} is not valid UTF-8, left out");
                None
            }
        })
        .collect()
}

pub(crate) fn object(path: &Path) -> Result<Map<String, Value>, String> {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    let bytes = fs::read(path).map_err(|e| format!("{file}: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{file}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    const GOOD: &str = r#"{"name": "Good", "author": "a", "flags": []}"#;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drl-installed-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn put(dir: &Path, folder: &str, files: &[(&str, &str)]) {
        fs::create_dir_all(dir.join(folder)).unwrap();
        for (name, text) in files {
            fs::write(dir.join(folder).join(name), text).unwrap();
        }
    }

    #[test]
    fn reads_what_the_panel_and_the_loader_need() {
        let dir = temp_dir("read");
        let new = r#"{"name": "New", "author": "a", "flags": ["root", "debug"], "api_version": 1}"#;
        let package = r#"{"version": "1.2.3", "type": "module"}"#;
        let files = [
            ("plugin.json", new),
            ("package.json", package),
            ("main.py", ""),
        ];
        put(&dir, "new", &files);
        put(&dir, "old", &[("plugin.json", GOOD)]);
        let plugin = read(&dir, "new").unwrap();
        assert!(plugin.changed[0].is_some() && plugin.changed[2].is_none());
        let changed = plugin.changed;
        assert_eq!(
            plugin,
            Plugin {
                changed,
                folder: "new".into(),
                name: "New".into(),
                version: json!("1.2.3"),
                load_type: 1,
                debug: true,
                passive: false,
                flags: json!(["root", "debug"]),
                author: json!("a"),
                api_version: json!(1),
            }
        );
        let old = read(&dir, "old").unwrap();
        assert_eq!(
            (old.version, old.load_type, old.debug, old.passive),
            (Value::Null, 0, false, true)
        );
        assert_eq!(find(&dir, "New").as_deref(), Some("new"));
        assert_eq!(find(&dir, "new"), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_plugins_do_not_take_the_others_with_them() {
        let dir = temp_dir("broken");
        put(&dir, "good", &[("plugin.json", GOOD)]);
        for (folder, plugin) in [
            ("no-flags", r#"{"name": "X", "author": "a"}"#),
            ("no-author", r#"{"name": "X", "flags": []}"#),
            ("not-json", "{"),
            ("a-list", "[]"),
        ] {
            put(&dir, folder, &[("plugin.json", plugin)]);
            assert!(read(&dir, folder).is_err(), "{folder}");
        }
        let files = [("plugin.json", GOOD), ("package.json", "{}")];
        put(&dir, "no-version", &files);
        assert!(read(&dir, "no-version").is_err());
        put(&dir, "not-a-plugin", &[("main.py", "")]);
        fs::write(dir.join("file"), "").unwrap();
        let names: Vec<String> = scan(&dir).into_iter().map(|p| p.folder).collect();
        assert_eq!(names, ["good"]);
        assert!(scan(&dir.join("missing")).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn of_two_plugins_with_one_name_one_stays() {
        let dir = temp_dir("twice");
        put(&dir, "a", &[("plugin.json", GOOD)]);
        put(&dir, "b", &[("plugin.json", GOOD)]);
        assert_eq!(scan(&dir).len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Against `PluginWrapper` on real plugins.
    #[test]
    #[ignore = "needs the folder scripts/dev/metadata.sh prepares"]
    fn same_as_the_backend_on_real_plugins() {
        let dir = PathBuf::from(std::env::var("DRL_METADATA_DIR").expect("DRL_METADATA_DIR"));
        let expected = object(&dir.join("expected.json")).unwrap();
        let mut wrong = 0;
        for (folder, expected) in &expected {
            let got = read(&dir, folder).map_or(Value::Null, |p| {
                json!([p.name, p.version, p.load_type, p.debug, p.passive])
            });
            if got != *expected {
                wrong += 1;
                println!("{folder}: backend {expected}, core {got}");
            }
        }
        println!("{} plugins compared, {wrong} different", expected.len());
        assert!(wrong == 0 && !expected.is_empty());
    }
}
