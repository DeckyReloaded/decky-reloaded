//! What is installed in the plugins folder (docs/design/plugin-host.md, "Reading a plugin"), read the way
//! Decky's `PluginWrapper` reads it: a plugin one of them refuses, the other refuses too.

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
    /// No `main.py` and no backend in Rust, so no process.
    pub passive: bool,
    /// Its backend starts at the first call, not with the loader (docs/design/lazy-start.md).
    pub lazy: bool,
    /// A backend in Rust for this device's CPU, its path in the plugin's folder (docs/design/rust-plugins.md).
    pub backend: Option<String>,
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
    if name.is_empty() {
        return Err("\"name\" in plugin.json is empty".into());
    }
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
    let backend = backend(&plugin, &root)?;
    Ok(Plugin {
        folder: folder.to_owned(),
        name: name.to_owned(),
        version,
        load_type,
        debug: has_flag(&flags, "debug"),
        passive: !root.join("main.py").is_file() && backend.is_none(),
        backend,
        lazy: plugin
            .get("decky_reloaded")
            .is_some_and(|own| own["start"] == "on_first_call"),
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

/// The folder of the plugin called `name`, like Decky's `find_plugin_folder`: the first that matches, whatever
/// else is wrong with it.
pub fn find(dir: &Path, name: &str) -> Option<String> {
    folders(dir).into_iter().find(|folder| {
        object(&dir.join(folder).join("plugin.json"))
            .is_ok_and(|p| p.get("name").is_some_and(|n| n == name))
    })
}

/// What is in `<dir>/<folder>`, read as leniently as `find`: None when nothing is there, otherwise the `name` its
/// plugin.json and the `version` its package.json give, each None or null when it cannot be read.
pub fn occupant(dir: &Path, folder: &str) -> Option<(Option<String>, Value)> {
    let root = dir.join(folder);
    fs::symlink_metadata(&root).ok()?;
    if fs::read_dir(&root).is_ok_and(|mut entries| entries.next().is_none()) {
        return None; // an empty folder
    }
    let field = |file: &str, key: &str| object(&root.join(file)).ok()?.remove(key);
    let name = field("plugin.json", "name").and_then(|n| n.as_str().map(str::to_owned));
    let version = field("package.json", "version").filter(Value::is_string);
    Some((name, version.unwrap_or(Value::Null)))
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

/// The protocol with backends in Rust this loader speaks; a plugin states the one it needs in `decky_reloaded.protocol`.
pub const PROTOCOL: u64 = 1;
/// How `read` starts the two errors the install window names in words (`inspect.rs`).
pub(crate) const NEWER: &str = "it needs a newer DeckyReloaded";
pub(crate) const NO_BACKEND: &str = "it has no backend for this device";

/// `decky_reloaded.backend` for this device's CPU. Only a plugin with one is a Rust plugin, and only a Rust plugin's
/// `decky_reloaded` counts: Python plugins get Decky's API and nothing more.
fn backend(plugin: &Map<String, Value>, root: &Path) -> Result<Option<String>, String> {
    let Some(declared) = plugin
        .get("decky_reloaded")
        .filter(|d| d.get("backend").is_some())
    else {
        return Ok(None);
    };
    let protocol = declared
        .get("protocol")
        .and_then(Value::as_u64)
        .unwrap_or(1);
    if protocol > PROTOCOL {
        return Err(format!(
            "{NEWER} (protocol {protocol}, this one has {PROTOCOL})"
        ));
    }
    let cpu = std::env::consts::ARCH;
    let path = declared["backend"]
        .get(cpu)
        .and_then(Value::as_str)
        .ok_or(format!("{NO_BACKEND}'s CPU ({cpu})"))?;
    let wrong = || format!("its backend {path} is not a program in the plugin's folder");
    let parts: Vec<&str> = path.split('/').collect();
    if parts.iter().any(|part| ["", ".", ".."].contains(part)) {
        return Err(wrong());
    }
    // no part may be a link: the host runs it as root for a plugin with the `root` flag
    let mut at = root.to_owned();
    for part in parts {
        at.push(part);
        let meta = fs::symlink_metadata(&at).map_err(|_| wrong())?;
        if meta.file_type().is_symlink() {
            return Err(wrong());
        }
    }
    let mut head = vec![];
    let file = fs::File::open(&at).map_err(|_| wrong())?;
    std::io::Read::read_to_end(&mut std::io::Read::take(file, 20), &mut head)
        .map_err(|_| wrong())?;
    match crate::inspect::elf_arch(&head) {
        Some(arch) if arch == cpu => Ok(Some(path.to_owned())),
        _ => Err(format!("{NO_BACKEND}'s CPU ({cpu}): {path} is not one")),
    }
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
                lazy: false,
                backend: None,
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
    fn occupant_is_read_leniently() {
        let dir = temp_dir("occupant");
        // no author or flags, and a package.json without a version: `read` refuses both
        put(
            &dir,
            "broken",
            &[
                ("plugin.json", r#"{"name": "Broken"}"#),
                ("package.json", "{}"),
            ],
        );
        put(
            &dir,
            "versioned",
            &[
                ("plugin.json", "{"),
                ("package.json", r#"{"version": "2.0"}"#),
            ],
        );
        put(&dir, "junk", &[("x", "")]);
        fs::create_dir_all(dir.join("empty")).unwrap();
        assert!(read(&dir, "broken").is_err());
        assert_eq!(
            occupant(&dir, "broken"),
            Some((Some("Broken".into()), Value::Null))
        );
        assert_eq!(occupant(&dir, "versioned"), Some((None, json!("2.0"))));
        assert_eq!(occupant(&dir, "junk"), Some((None, Value::Null)));
        assert_eq!(occupant(&dir, "empty"), None);
        assert_eq!(occupant(&dir, "missing"), None);
        let _ = fs::remove_dir_all(&dir);
    }

    /// The first 20 bytes of an ELF program for `machine` (62: x86_64, 183: aarch64).
    fn elf(machine: u16) -> Vec<u8> {
        let mut head = vec![0x7f, b'E', b'L', b'F', 2, 1];
        head.resize(18, 0);
        head.extend(machine.to_le_bytes());
        head
    }

    #[test]
    fn a_rust_backend_is_a_program_for_this_cpu_in_the_plugins_folder() {
        let dir = temp_dir("backend");
        let (here, other) = match std::env::consts::ARCH {
            "aarch64" => ("aarch64", "x86_64"),
            _ => ("x86_64", "aarch64"),
        };
        let manifest = |backend: &str, more: &str| {
            format!(
                r#"{{"name": "R", "author": "a", "flags": [], "decky_reloaded": {{"backend": {backend}{more}}}}}"#
            )
        };
        let write = |folder: &str, manifest: &str, program: &[u8]| {
            put(&dir, folder, &[("plugin.json", manifest)]);
            fs::create_dir_all(dir.join(folder).join("bin")).unwrap();
            fs::write(dir.join(folder).join("bin/b"), program).unwrap();
        };
        let ok = manifest(&format!(r#"{{"{here}": "bin/b", "{other}": "bin/o"}}"#), "");
        write("ok", &ok, &elf(if here == "x86_64" { 62 } else { 183 }));
        let plugin = read(&dir, "ok").unwrap();
        assert_eq!(
            (plugin.backend.as_deref(), plugin.passive),
            (Some("bin/b"), false)
        );

        let wrong_cpu = elf(if here == "x86_64" { 183 } else { 62 });
        for (folder, backend, more, program) in [
            (
                "other-cpu",
                format!(r#"{{"{other}": "bin/b"}}"#),
                "",
                elf(62),
            ),
            (
                "outside",
                format!(r#"{{"{here}": "../ok/bin/b"}}"#),
                "",
                elf(62),
            ),
            (
                "absolute",
                format!(r#"{{"{here}": "/bin/b"}}"#),
                "",
                elf(62),
            ),
            (
                "not-elf",
                format!(r#"{{"{here}": "bin/b"}}"#),
                "",
                b"#!/bin/sh\n".to_vec(),
            ),
            (
                "elf-elsewhere",
                format!(r#"{{"{here}": "bin/b"}}"#),
                "",
                wrong_cpu.clone(),
            ),
            (
                "newer",
                format!(r#"{{"{here}": "bin/b"}}"#),
                r#", "protocol": 2"#,
                elf(62),
            ),
        ] {
            write(folder, &manifest(&backend, more), &program);
            assert!(read(&dir, folder).is_err(), "{folder}");
        }
        #[cfg(unix)]
        {
            write(
                "link",
                &manifest(&format!(r#"{{"{here}": "bin/l"}}"#), ""),
                &[],
            );
            std::os::unix::fs::symlink(dir.join("ok/bin/b"), dir.join("link/bin/l")).unwrap();
            assert!(read(&dir, "link").is_err());
        }
        // a Python plugin's decky_reloaded block is not read at all
        put(
            &dir,
            "python",
            &[
                (
                    "plugin.json",
                    r#"{"name": "P", "author": "a", "flags": [], "decky_reloaded": {"protocol": 9}}"#,
                ),
                ("main.py", ""),
            ],
        );
        assert_eq!(read(&dir, "python").unwrap().backend, None);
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
            ("no-name", r#"{"name": "", "author": "a", "flags": []}"#),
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
    fn same_as_decky_on_real_plugins() {
        let dir = PathBuf::from(std::env::var("DRL_METADATA_DIR").expect("DRL_METADATA_DIR"));
        let expected = object(&dir.join("expected.json")).unwrap();
        let mut wrong = 0;
        for (folder, expected) in &expected {
            let got = read(&dir, folder).map_or(Value::Null, |p| {
                json!([p.name, p.version, p.load_type, p.debug, p.passive])
            });
            if got != *expected {
                wrong += 1;
                println!("{folder}: Decky {expected}, core {got}");
            }
        }
        println!("{} plugins compared, {wrong} different", expected.len());
        assert!(wrong == 0 && !expected.is_empty());
    }
}
