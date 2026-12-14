//! Looks into a plugin's ZIP before anyone agreed to install it (docs/design/install-window.md). Nothing is unpacked:
//! only the two JSON files are read, and the first bytes of every file, which say whether it is a program.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::Path;

use serde_json::{Value, json};

use crate::installed::{self, Plugin};
use crate::installer::{Refusal, binaries, plugin_folder};
use crate::owners::has_flag;

/// plugin.json and package.json: the largest real one has a few KB.
const JSON_LIMIT: u64 = 1024 * 1024;
/// What `elf_arch` needs of a file.
const HEAD: u64 = 20;

/// What the install window says about the plugin in `zip`. `look` is an empty folder for the few files that takes; `name`
/// and `version` are what was asked for.
pub(crate) fn inspect(
    zip: impl io::Read + io::Seek,
    look: &Path,
    name: &str,
    version: &str,
) -> Result<Value, Refusal> {
    let programs = skeleton(zip, look)?;
    let folder = plugin_folder(look, name, version)?;
    let broken = |e| Refusal("broken", format!("the plugin's files are wrong: {e}"));
    let plugin = installed::read(look, &folder).map_err(|e| match e {
        e if e.starts_with(installed::NEWER) => Refusal("newer_loader", e),
        e if e.starts_with(installed::NO_BACKEND) => Refusal("no_backend", e),
        e => broken(e),
    })?;
    let dir = look.join(&folder);
    let downloads = binaries(&dir).map_err(broken)?;
    let hosts: BTreeSet<&str> = downloads.iter().map(|b| host(&b.url)).collect();
    let own = programs.iter().filter(|(top, _)| *top == folder);
    let mut found = facts(&dir, plugin, own.map(|(_, arch)| *arch).collect()).map_err(broken)?;
    found["downloads"] = json!({"count": downloads.len(), "hosts": hosts});
    found["folder"] = folder.into();
    Ok(found)
}

/// The same about the installed plugin called `name`, without its downloads, which are done.
pub(crate) fn inspect_installed(plugins: &Path, name: &str) -> Result<Value, String> {
    let folder = installed::find(plugins, name).ok_or("it is not installed")?;
    let plugin = installed::read(plugins, &folder)?;
    let dir = plugins.join(folder);
    let mut programs = BTreeSet::new();
    let mut dirs = vec![dir.clone()];
    while let Some(dir) = dirs.pop() {
        // what cannot be read says nothing
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            // a link is neither: it can lead out of the folder or in a circle
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file() {
                let mut head = vec![];
                let file = fs::File::open(entry.path());
                let _ = file.and_then(|file| file.take(HEAD).read_to_end(&mut head));
                programs.extend(elf_arch(&head));
            }
        }
    }
    facts(&dir, plugin, programs)
}

/// What a plugin with a backend in Rust says about itself to this loader, in `decky_reloaded` of its `plugin.json`. Of a
/// Python plugin's block only `updates` counts: Python plugins get Decky's API, and the loader finds their updates
/// (docs/design/rust-plugins.md).
#[derive(Default)]
pub(crate) struct Declared {
    pub(crate) permissions: Option<Vec<String>>,
    arch: Option<Vec<String>>,
    /// Where to look for its updates (docs/design/plugin-updates.md).
    pub(crate) updates: Option<String>,
    /// The oldest DeckyReloaded it is made for; an older one only warns.
    pub(crate) min_version: Option<String>,
    /// What on the device it changes, such as `tdp` or `fan`: two plugins with the same one get a warning.
    pub(crate) resources: Option<Vec<String>>,
    /// Its files outside `~/homebrew`, as `~/…`, deleted with its data; only the ones `cleanup_path` takes.
    pub(crate) cleanup: Vec<String>,
}

pub(crate) fn declared(dir: &Path) -> Result<Declared, String> {
    let manifest = installed::object(&dir.join("plugin.json"))?;
    let Some(declared) = manifest.get("decky_reloaded") else {
        return Ok(Declared::default());
    };
    let updates = declared.get("updates").and_then(|value| {
        let address = value.as_str().and_then(update_source);
        if address.is_none() {
            let name = &manifest["name"];
            eprintln!("core: {name} names {value} for its updates, which is no address this loader can use");
        }
        address
    });
    if declared.get("backend").is_none() {
        return Ok(Declared {
            updates,
            ..Declared::default()
        });
    }
    let texts = |key| declared.get(key).and_then(texts);
    let cleanup = texts("cleanup").unwrap_or_default().into_iter().filter(|path| {
        let taken = cleanup_path(path);
        if !taken {
            let name = &manifest["name"];
            eprintln!("core: {name} wants {path} deleted with it, which is not in a folder this loader deletes in");
        }
        taken
    });
    let resources = texts("resources");
    let mut permissions = texts("permissions");
    // what changes TDP or the fan uses the hardware, so the author need not say it twice (plan §2.7)
    if resources.as_ref().is_some_and(|r| !r.is_empty()) {
        let list = permissions.get_or_insert_with(Vec::new);
        if !list.iter().any(|p| p == "hardware") {
            list.push("hardware".into());
        }
    }
    // the CPUs it has a backend for say more than a list beside them
    let backends = declared["backend"]
        .as_object()
        .map(|b| b.keys().cloned().collect());
    Ok(Declared {
        permissions,
        arch: backends.or_else(|| texts("arch")),
        updates,
        min_version: declared
            .get("min_version")
            .and_then(Value::as_str)
            .map(str::to_owned),
        resources,
        cleanup: cleanup.collect(),
    })
}

/// Folders of the user's home a plugin's own files may be deleted in, as root does it (docs/design/install-window.md).
const CLEANUP_IN: [&str; 4] = [".config", ".cache", ".local/share", ".local/state"];

/// `~/` and one of `CLEANUP_IN`, then at least one more name; no `.`, `..`, patterns or empty parts, and nothing of
/// Steam's own: its library is in `~/.local/share/Steam`.
pub(crate) fn cleanup_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("~/") else {
        return false;
    };
    let steam = rest
        .strip_prefix(".local/share/")
        .and_then(|r| r.split('/').next());
    if steam.is_some_and(|name| name.eq_ignore_ascii_case("steam")) {
        return false;
    }
    let fine = |part: &str| {
        !["", ".", ".."].contains(&part) && !part.contains(['*', '?', '[', '\\', '\0'])
    };
    CLEANUP_IN.iter().any(|base| {
        rest.strip_prefix(base)
            .and_then(|r| r.strip_prefix('/'))
            .is_some_and(|r| r.split('/').all(fine))
    })
}

/// A GitHub repository, always written in the same way, or a list (`….json`).
fn update_source(text: &str) -> Option<String> {
    let rest = text.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    if host.is_empty() || host.contains('@') || !rest.chars().all(|c| c.is_ascii_graphic()) {
        return None;
    }
    if host.eq_ignore_ascii_case("github.com") {
        let path = path.trim_end_matches('/');
        let parts: Vec<&str> = path.trim_end_matches(".git").split('/').collect();
        if let [owner, name] = parts[..] {
            let word = |part: &str| {
                let known = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
                part.chars().all(known) && part.chars().any(|c| c != '.')
            };
            return (word(owner) && word(name))
                .then(|| format!("https://github.com/{owner}/{name}"));
        }
    }
    let file = path.split(['?', '#']).next().unwrap_or_default();
    file.ends_with(".json").then(|| text.to_owned())
}

/// `programs`: the architectures found in the files, for a plugin that does not declare its own.
fn facts(dir: &Path, plugin: Plugin, programs: BTreeSet<&str>) -> Result<Value, String> {
    let declared = declared(dir)?;
    let arch = declared
        .arch
        .unwrap_or_else(|| programs.into_iter().map(str::to_owned).collect());
    let device = std::env::consts::ARCH;
    Ok(json!({
        "name": plugin.name,
        "version": plugin.version,
        "author": plugin.author,
        "root": has_flag(&plugin.flags, "root"),
        "backend": !plugin.passive,
        "arch": arch,
        "fits": fits(&arch, device),
        "device": device,
        "permissions": declared.permissions,
        "updates": declared.updates,
        "min_version": declared.min_version,
        "resources": declared.resources,
        "cleanup": declared.cleanup,
    }))
}

/// The files `plugin_folder` and `installed::read` ask about, put where `unpack` would put them: the JSON files with their
/// content, programs with their first bytes, the others empty. Returns the architectures of programs, each with the folder at the top it is in.
fn skeleton(
    zip: impl io::Read + io::Seek,
    look: &Path,
) -> Result<BTreeSet<(String, &'static str)>, Refusal> {
    let not_zip = |e| {
        let text = format!("this is not a ZIP file, or it is damaged ({e})");
        Refusal("not_zip", text)
    };
    let broken = |e: String| Refusal("broken", format!("the ZIP file is damaged: {e}"));
    let mut archive = zip::ZipArchive::new(zip).map_err(not_zip)?;
    if archive.len() > crate::installer::MOST_ENTRIES {
        return Err(broken("it has too many files".into()));
    }
    let mut programs = BTreeSet::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| broken(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| broken(e.to_string()))?
            .into_owned();
        // as in `unpack`
        let name = name.split('\0').next().unwrap_or_default();
        let parts = name.split('/').filter(|p| !["", ".", ".."].contains(p));
        let parts: Vec<&str> = parts.collect();
        let file = !name.ends_with('/');
        let put = |path: &[&str], data: &[u8]| {
            let path = path
                .iter()
                .fold(look.to_owned(), |dir, part| dir.join(part));
            path.parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| fs::write(path, data))
                .map_err(|e| broken(format!("{name}: {e}")))
        };
        match parts[..] {
            [_, "plugin.json" | "package.json"] if file => {
                let mut data = vec![];
                let read = entry.take(JSON_LIMIT + 1).read_to_end(&mut data);
                read.map_err(|e| broken(format!("{name}: {e}")))?;
                if data.len() as u64 > JSON_LIMIT {
                    return Err(broken(format!("{name} is too large")));
                }
                put(&parts, &data)?;
                continue;
            }
            // packed wrong: at the top, or one folder too deep
            ["plugin.json"] | [_, _, "plugin.json"] | [_, "main.py"] | [_, "dist", "index.js"]
                if file =>
            {
                put(&parts, b"")?;
            }
            [top, "src", ..] if parts.len() > 2 || !file => {
                let _ = fs::create_dir_all(look.join(top).join("src"));
            }
            _ => {}
        }
        if let (Some(top), true) = (parts.first(), file && parts.len() > 1) {
            let mut head = vec![];
            let read = entry.take(HEAD).read_to_end(&mut head);
            read.map_err(|e: io::Error| broken(format!("{name}: {e}")))?;
            if let Some(arch) = elf_arch(&head) {
                programs.insert(((*top).to_owned(), arch));
                put(&parts, &head)?; // `installed::read` checks a Rust backend's head
            }
        }
    }
    Ok(programs)
}

/// The architecture of a Linux program or library, from its first 20 bytes. The names are those of Rust and `uname -m`.
pub(crate) fn elf_arch(head: &[u8]) -> Option<&'static str> {
    let [0x7f, b'E', b'L', b'F', _, order, .., low, high] = head else {
        return None;
    };
    let machine = match order {
        2 => u16::from_be_bytes([*low, *high]),
        _ => u16::from_le_bytes([*low, *high]),
    };
    match machine {
        3 => Some("i386"),
        40 => Some("arm"),
        62 => Some("x86_64"),
        183 => Some("aarch64"),
        _ => None, // eBPF (247) and firmware for other chips run elsewhere
    }
}

/// Whether one of the programs runs on `device`; a plugin without programs does. SteamOS on x86_64 runs i386 too.
fn fits(arch: &[String], device: &str) -> bool {
    arch.is_empty()
        || arch
            .iter()
            .any(|a| a == device || (a == "i386" && device == "x86_64"))
}

/// A declared list; `None` when it is something else.
fn texts(value: &Value) -> Option<Vec<String>> {
    let list = value.as_array()?;
    list.iter()
        .map(|text| text.as_str().map(str::to_owned))
        .collect()
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn deletes_only_in_a_folder_of_its_own_under_the_users_settings_and_caches() {
        for taken in [
            "~/.config/a",
            "~/.cache/a/b",
            "~/.local/share/a",
            "~/.local/state/a.json",
        ] {
            assert!(cleanup_path(taken), "{taken}");
        }
        for refused in [
            "~/.config",
            "~/.config/",
            "~/.local",
            "~/.local/share/",
            "~/.ssh/x",
            "~/a",
            "/etc/a",
            "~/.config/../x",
            "~/.config/a/../../x",
            "~/.config/./a",
            "~/.config//a",
            "~/.config/*",
            "~/.config/a?",
            "~/.config/a\\b",
            ".config/a",
            "~/.config2/a",
            "~/.local/shared/a",
            "~/.local/share/Steam",
            "~/.local/share/Steam/steamapps",
            "~/.local/share/steam/x",
        ] {
            assert!(!cleanup_path(refused), "{refused}");
        }
    }

    #[test]
    fn update_sources_are_repositories_or_lists() {
        for same in [
            "https://github.com/a/b",
            "https://github.com/a/b/",
            "https://GitHub.com/a/b.git",
        ] {
            assert_eq!(
                update_source(same).as_deref(),
                Some("https://github.com/a/b"),
                "{same}"
            );
        }
        for list in [
            "https://example.org/plugins.json",
            "https://example.org/x.json?y=1",
        ] {
            assert_eq!(update_source(list).as_deref(), Some(list));
        }
        for wrong in [
            "",
            "a/b",
            "http://github.com/a/b",
            "https://github.com/a",
            "https://github.com/a/b/releases",
            "https://github.com/../b",
            "https://example.org/",
            "https://me@example.org/x.json",
            "https://example.org/a b.json",
            "file:///x.json",
        ] {
            assert_eq!(update_source(wrong), None, "{wrong}");
        }
    }
    use std::io::Write;
    use std::path::PathBuf;

    const PLUGIN: &str = r#"{"name": "A", "author": "me", "flags": ["root"]}"#;
    const PACKAGE: &str = r#"{"version": "1.0", "type": "module"}"#;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
        for (name, data) in files {
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn look(zip: &[u8], name: &str, version: &str) -> Result<Value, &'static str> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let dir: PathBuf =
            std::env::temp_dir().join(format!("drl-inspect-{}-{number}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let result = inspect(Cursor::new(zip), &dir, name, version).map_err(|e| e.0);
        let _ = fs::remove_dir_all(&dir);
        result
    }

    fn elf(machine: u8) -> Vec<u8> {
        let mut head = b"\x7fELF\x02\x01\x01".to_vec();
        head.resize(18, 0);
        head.extend([machine, 0, 1, 0]);
        head
    }

    /// Fuzzing without a toolchain of its own, in every test run: the window and the unpacking get thousands of damaged
    /// ZIPs, the same ones each time. Neither may panic, and nothing may land outside the folder each was given.
    #[test]
    fn damaged_zips_are_refused_not_followed() {
        let seeds = [
            zip_of(&[
                ("a/plugin.json", PLUGIN.as_bytes()),
                ("a/package.json", PACKAGE.as_bytes()),
                ("a/bin/x", &elf(62)),
                ("a/../../up", b"x"),
                ("/abs", b"y"),
                ("a\\b", b"z"),
            ]),
            zip_of(&[
                ("b/plugin.json", PLUGIN.as_bytes()),
                ("b/package.json", PACKAGE.as_bytes()),
                ("b/main.py", b""),
            ]),
        ];
        let mut state: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let base = std::env::temp_dir().join(format!("drl-fuzz-{}", std::process::id()));
        let (mut looked, mut unpacked) = (0, 0);
        for case in 0..2000 {
            let mut zip = seeds[case % seeds.len()].clone();
            for _ in 0..=next() % 2 {
                let at = next() as usize % zip.len();
                zip[at] = next() as u8;
            }
            if next() % 16 == 0 {
                zip.truncate(next() as usize % zip.len());
            }
            let dir = base.join("in/case");
            let _ = fs::remove_dir_all(&base);
            fs::create_dir_all(&dir).unwrap();
            looked += u32::from(inspect(Cursor::new(&zip), &dir.join("look"), "A", "1.0").is_ok());
            unpacked += u32::from(crate::installer::unpack(&zip, &dir.join("new")).is_ok());
            let names = |d: &Path| -> Vec<String> {
                let read = fs::read_dir(d).unwrap();
                read.map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect()
            };
            assert_eq!(names(&base), ["in"], "case {case}");
            assert_eq!(names(&base.join("in")), ["case"], "case {case}");
            for name in names(&dir) {
                assert!(
                    ["look", "new"].contains(&name.as_str()),
                    "case {case}: {name}"
                );
            }
        }
        let _ = fs::remove_dir_all(&base);
        // most damage must get past the first check, or this tests nothing
        eprintln!("looked {looked}, unpacked {unpacked}");
        assert!(
            looked > 400 && unpacked > 400,
            "looked {looked}, unpacked {unpacked}"
        );
    }

    #[test]
    fn tells_what_is_in_a_plugin() {
        let manifest = r#"{"name": "A", "author": "me", "flags": ["root"],
            "decky_reloaded": {"permissions": ["network", "later"], "backend": {"aarch64": "bin/one", "x86_64": "bin/two"}}}"#;
        let package = r#"{"version": "1.0", "remote_binary": [
            {"name": "b", "url": "https://github.com/o/r/b", "sha256hash": "00"},
            {"name": "c", "url": "https://github.com/o/r/c", "sha256hash": "00"}]}"#;
        let (arm, intel) = (elf(183), elf(62));
        let zip = zip_of(&[
            ("a/plugin.json", manifest.as_bytes()),
            ("a/package.json", package.as_bytes()),
            ("a/main.py", b"import os"),
            ("a/dist/index.js", b""),
            ("a/bin/one", &arm),
            ("a/bin/two", &intel),
            ("a/bin/cut", b"\x7fELF"),
            ("other/three", &elf(40)),
        ]);
        let expected = json!({
            "name": "A", "version": "1.0", "author": "me", "root": true, "backend": true,
            "arch": ["aarch64", "x86_64"], "fits": true, "permissions": ["network", "later"], "updates": null,
            "min_version": null, "resources": null, "cleanup": [],
            "downloads": {"count": 2, "hosts": ["github.com"]}, "device": std::env::consts::ARCH,
            "folder": "a",
        });
        assert_eq!(look(&zip, "A", "1.0"), Ok(expected.clone()));
        assert_eq!(look(&zip, "some-file", "dev"), Ok(expected));
        assert_eq!(look(&zip, "B", "1.0"), Err("other_plugin"));
    }

    #[test]
    fn tells_the_same_about_an_installed_plugin() {
        let dir = std::env::temp_dir().join(format!("drl-inspect-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/bin/deep")).unwrap();
        fs::write(dir.join("a/plugin.json"), PLUGIN).unwrap();
        fs::write(dir.join("a/package.json"), PACKAGE).unwrap();
        fs::write(dir.join("a/bin/deep/one"), elf(183)).unwrap();
        fs::write(dir.join("a/bin/empty"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, dir.join("a/circle")).unwrap();
        let found = inspect_installed(&dir, "A").unwrap();
        assert_eq!(found["arch"], json!(["aarch64"]));
        assert_eq!(
            (&found["root"], &found["backend"]),
            (&json!(true), &json!(false))
        );
        assert!(inspect_installed(&dir, "B").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn changing_something_means_the_hardware() {
        let cpu = std::env::consts::ARCH;
        let program = elf(if cpu == "aarch64" { 183 } else { 62 });
        let with = |more: &str| {
            let manifest = format!(
                r#"{{"name": "A", "author": "me", "flags": [], "decky_reloaded": {{"backend": {{"{cpu}": "b"}}, {more}}}}}"#
            );
            let files = [
                ("a/plugin.json", manifest.as_bytes()),
                ("a/b", program.as_slice()),
            ];
            look(&zip_of(&files), "A", "").unwrap()["permissions"].clone()
        };
        assert_eq!(with(r#""resources": ["tdp"]"#), json!(["hardware"]));
        assert_eq!(
            with(r#""resources": ["fan"], "permissions": ["network"]"#),
            json!(["network", "hardware"])
        );
        assert_eq!(
            with(r#""resources": ["fan"], "permissions": ["hardware"]"#),
            json!(["hardware"])
        );
        assert_eq!(with(r#""resources": []"#), Value::Null);
    }

    #[test]
    fn only_a_rust_plugin_with_a_backend_for_this_cpu_is_taken() {
        let cpu = std::env::consts::ARCH;
        let other = if cpu == "aarch64" {
            "x86_64"
        } else {
            "aarch64"
        };
        let program = elf(if cpu == "aarch64" { 183 } else { 62 });
        let with = |block: &str| {
            let manifest = format!(
                r#"{{"name": "A", "author": "me", "flags": [], "decky_reloaded": {block}}}"#
            );
            let files = [
                ("a/plugin.json", manifest.as_bytes()),
                ("a/b", program.as_slice()),
            ];
            look(&zip_of(&files), "A", "")
        };
        // Python plugins get Decky's API: of their block only their own source of updates counts
        let python = with(
            r#"{"permissions": ["network"], "resources": ["tdp"], "min_version": "9",
                "updates": "https://github.com/me/a"}"#,
        )
        .unwrap();
        assert_eq!(
            (
                &python["permissions"],
                &python["resources"],
                &python["min_version"],
                &python["updates"]
            ),
            (
                &Value::Null,
                &Value::Null,
                &Value::Null,
                &json!("https://github.com/me/a")
            )
        );
        assert_eq!(
            with(&format!(r#"{{"backend": {{"{other}": "b"}}}}"#)),
            Err("no_backend")
        );
        assert_eq!(
            with(&format!(
                r#"{{"backend": {{"{cpu}": "b"}}, "protocol": 2}}"#
            )),
            Err("newer_loader")
        );
        let rust = with(&format!(
            r#"{{"backend": {{"{cpu}": "b"}}, "min_version": "9"}}"#
        ))
        .unwrap();
        assert_eq!(
            (&rust["min_version"], &rust["backend"], &rust["arch"]),
            (&json!("9"), &json!(true), &json!([cpu]))
        );
    }

    #[test]
    fn a_wrong_declaration_is_none() {
        for wrong in ["1", "[]", r#"{"permissions": "all", "arch": [1]}"#] {
            let manifest = PLUGIN.replace("[\"root\"]", "[]");
            let manifest = manifest.replace('}', &format!(r#", "decky_reloaded": {wrong}}}"#));
            let found = look(&zip_of(&[("a/plugin.json", manifest.as_bytes())]), "A", "").unwrap();
            assert_eq!(found["permissions"], Value::Null, "{wrong}");
            assert_eq!(found["arch"], json!([]), "{wrong}");
            assert_eq!(found["backend"], false);
        }
    }

    #[test]
    fn says_what_is_wrong() {
        let (plugin, package) = (PLUGIN.as_bytes(), PACKAGE.as_bytes());
        let large = vec![b' '; JSON_LIMIT as usize + 1];
        type Files<'a> = &'a [(&'a str, &'a [u8])];
        let cases: [(Files, &str); 9] = [
            (&[("a/readme.txt", b"")], "not_plugin"),
            (&[("plugin.json", plugin)], "packed_wrong"),
            (&[("x/a/plugin.json", plugin)], "packed_wrong"),
            (
                &[("a/plugin.json", plugin), ("a/src/index.tsx", b"")],
                "source_code",
            ),
            (
                &[("a/plugin.json", plugin), ("b/plugin.json", plugin)],
                "several_plugins",
            ),
            (&[("a/plugin.json", b"{")], "broken"),
            (&[("a/plugin.json", &large)], "broken"),
            (
                &[("a/plugin.json", plugin), ("a/package.json", b"{}")],
                "broken",
            ),
            (
                &[
                    ("a/plugin.json", plugin),
                    ("a/package.json", br#"{"version": "1", "remote_binary": 5}"#),
                ],
                "broken",
            ),
        ];
        for (files, code) in cases {
            assert_eq!(look(&zip_of(files), "A", "dev"), Err(code), "{code}");
        }
        assert_eq!(look(b"<html>not found</html>", "A", "dev"), Err("not_zip"));
        let whole = zip_of(&[("a/plugin.json", plugin), ("a/package.json", package)]);
        assert_eq!(look(&whole[..60], "A", "dev"), Err("not_zip"));
    }

    /// Every plugin.zip under DRL_PLUGINS_DIR: looking must say what unpacking says.
    #[test]
    #[ignore = "needs the plugins of the full test, see scripts/dev/README.md"]
    fn same_as_unpacking_on_real_plugins() {
        use std::collections::BTreeMap;
        let root = std::env::var("DRL_PLUGINS_DIR").expect("DRL_PLUGINS_DIR");
        let out = std::env::temp_dir().join(format!("drl-unpacked-{}", std::process::id()));
        let (mut counts, mut wrong) = (BTreeMap::<String, u32>::new(), 0);
        let mut slowest = (std::time::Duration::ZERO, String::new());
        for list in fs::read_dir(root).unwrap().flatten() {
            for plugin in fs::read_dir(list.path()).unwrap().flatten() {
                let Ok(zip) = fs::read(plugin.path().join("plugin.zip")) else {
                    continue;
                };
                let name = plugin.path().display().to_string();
                let start = std::time::Instant::now();
                let looked = look(&zip, "", "dev");
                slowest = slowest.max((start.elapsed(), name.clone()));
                let _ = fs::remove_dir_all(&out);
                fs::create_dir_all(&out).unwrap();
                let unpacked = match crate::installer::unpack(&zip, &out) {
                    Err(_) => Err("unpack"),
                    Ok(()) => plugin_folder(&out, "", "dev")
                        .map_err(|e| e.0)
                        .and_then(|f| {
                            binaries(&out.join(&f))
                                .and_then(|_| installed::read(&out, &f))
                                .map(|p| (p.name, p.version, !p.passive))
                                .map_err(|_| "broken")
                        }),
                };
                let same = match (&looked, &unpacked) {
                    (Ok(l), Ok((name, version, backend))) => {
                        l["name"] == *name && l["version"] == *version && l["backend"] == *backend
                    }
                    (Err(l), Err(u)) => {
                        l == u || (*u == "unpack" && ["not_zip", "broken"].contains(l))
                    }
                    _ => false,
                };
                if !same {
                    wrong += 1;
                    println!("{name}: {looked:?} but {unpacked:?}");
                }
                let mut count = |what: String| *counts.entry(what).or_default() += 1;
                match looked {
                    Err(code) => {
                        println!("{name}: {code}");
                        count(format!("error {code}"));
                    }
                    Ok(found) => {
                        count("fine".into());
                        count(format!("root {}", found["root"]));
                        count(format!("arch {}", found["arch"]));
                        count(format!("downloads {}", found["downloads"]["count"] != 0));
                    }
                }
            }
        }
        let _ = fs::remove_dir_all(&out);
        println!("{counts:#?}\nslowest: {slowest:?}\n{wrong} different");
        assert!(wrong == 0 && counts.contains_key("fine"));
    }

    #[test]
    fn programs_for_this_device() {
        let list = |arch: &[&str]| arch.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        assert!(fits(&[], "aarch64"));
        assert!(fits(&list(&["aarch64", "x86_64"]), "aarch64"));
        assert!(fits(&list(&["i386"]), "x86_64"));
        assert!(!fits(&list(&["i386", "x86_64"]), "aarch64"));
    }
}
