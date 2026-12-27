//! A backup in one file: the loader's settings, the plugins with where they came from, and their `settings` folders
//! (docs/design/backup.md). Restoring waits for the next start, before any plugin runs, so none writes its settings over
//! the restored ones while it stops.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use regex_lite::Regex;
use serde_json::{Map, Value, json};

use crate::installed;
use crate::installer::flush;
use crate::manager::{Manager, ORIGINS, object};
use crate::report::open_below;

const FORMAT: i64 = 1;
const FOLDER: &str = "drl-backups";
/// Waits in the loader's home for the next start.
const PENDING: &str = ".drl-restore.json";
/// What the panel installs after the start that restored a backup.
pub(crate) const MISSING: &str = "drl_restore_missing";
/// Of this device or of this moment: not taken to another.
const NOT_KEPT: [&str; 3] = ["user_info.user_name", "user_info.user_home", MISSING];
/// All settings folders together; they are small, and a backup is read whole.
const MOST: u64 = 50 * 1024 * 1024;
const LARGEST_FILE: u64 = 2 * MOST;

fn wrong(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what.to_owned())
}

fn time_form() -> Regex {
    Regex::new(r"^\d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d$").expect("a valid pattern")
}

/// `~/drl-backups`: beside the loader's home, so it stays when the homebrew folders are swapped.
pub(crate) fn folder(home: &Path) -> PathBuf {
    home.parent().unwrap_or(home).join(FOLDER)
}

/// A name in a backup that is one plain part of a path.
fn plain(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) && !name.contains(['/', '\0'])
}

// ---- making one ----

/// Writes `drl-backup-<time>.json` into the backups folder; `time` as the panel has it.
pub(crate) fn make(manager: &Manager, time: &str) -> io::Result<Value> {
    make_at_most(manager, time, MOST)
}

fn make_at_most(manager: &Manager, time: &str, most: u64) -> io::Result<Value> {
    if !time_form().is_match(time) {
        return Err(wrong("not a time"));
    }
    let home = manager.home();
    let mut settings = manager
        .settings(|s| s.all().clone())
        .ok_or_else(|| io::Error::other("the loader's settings cannot be read"))?;
    for key in NOT_KEPT {
        settings.shift_remove(key);
    }
    // kept apart from loader.json, but in a backup where they always were
    if let Some(Some(origins)) = manager.trusted(|t| t.get(ORIGINS).cloned()) {
        settings.insert(ORIGINS.into(), origins);
    }
    let origins = object_of(&settings, ORIGINS);
    let mut plugins = vec![];
    let mut files = Map::new();
    let mut skipped = vec![];
    let mut left = most;
    for plugin in installed::scan(&manager.plugins_dir()) {
        let tree = match plugin.folder.starts_with('.') {
            true => Err(wrong("a restore does not take a hidden folder")),
            false => {
                let mut rest = left; // what a plugin that does not fit has used is free again
                let read = |settings: &Path| read_tree(&settings.join(&plugin.folder), &mut rest);
                crate::owners::in_shared(&home, "settings", read).inspect(|_| left = rest)
            }
        };
        match tree {
            Ok(tree) if !tree.is_empty() => {
                files.insert(plugin.folder.clone(), tree.into());
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!(
                    "core: the settings of {} are not in the backup: {e}",
                    plugin.name
                );
                skipped.push(plugin.name.clone());
            }
        }
        let origin = origins.get(&plugin.name).cloned().unwrap_or_default();
        plugins.push(json!({"name": plugin.name, "folder": plugin.folder, "version": plugin.version, "origin": origin}));
    }
    let count = plugins.len();
    let backup = json!({
        "drl_backup": FORMAT, "made": time, "settings": settings, "plugins": plugins, "files": files,
    });
    check(&backup)?; // now, not when it is needed
    let name = format!("drl-backup-{time}.json");
    let data = serde_json::to_vec_pretty(&backup)?;
    if data.len() as u64 > 2 * most {
        return Err(wrong("the settings are too large")); // as `read` finds: LARGEST_FILE
    }
    write_new(
        home.parent().unwrap_or(&home),
        &[FOLDER],
        &name,
        &data,
        0o600,
    )?;
    Ok(
        json!({"file": folder(&home).join(name).to_string_lossy(), "plugins": count, "skipped": skipped}),
    )
}

fn object_of(settings: &Map<String, Value>, key: &str) -> Map<String, Value> {
    match settings.get(key) {
        Some(Value::Object(found)) => found.clone(),
        _ => Map::new(),
    }
}

/// The files of a plugin's settings folder, which is the user's: no link is followed and each file must still be below
/// `dir` once open. Text as it is, anything else in hex.
fn read_tree(dir: &Path, left: &mut u64) -> io::Result<Map<String, Value>> {
    let mut tree = Map::new();
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return Ok(tree);
    }
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() {
                let mut data = vec![];
                let file = open_below(dir, &entry.path())?;
                let found = file.metadata()?;
                let size = found.len();
                *left = left
                    .checked_sub(size)
                    .ok_or_else(|| wrong("the settings are too large"))?;
                file.take(size).read_to_end(&mut data)?;
                let path = entry.path();
                let relative = path.strip_prefix(dir).map_err(io::Error::other)?;
                let parts: Option<Vec<&str>> = relative
                    .components()
                    .map(|c| c.as_os_str().to_str())
                    .collect();
                let Some(parts) = parts else { continue }; // a name that is not text
                #[allow(unused_mut)] // the mode only on Linux
                let mut content = match String::from_utf8(data) {
                    Ok(text) => json!({"text": text}),
                    Err(e) => json!({"hex": hex(e.as_bytes())}),
                };
                // some plugins keep a token where only the user may read it
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    content["mode"] = (found.permissions().mode() & 0o777).into();
                }
                tree.insert(parts.join("/"), content);
            }
        }
    }
    Ok(tree)
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let pairs = text.as_bytes().chunks(2);
    pairs
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

// ---- reading one ----

/// The backups in the backups folder, newest first: their file names.
pub(crate) fn list(home: &Path) -> Value {
    let form = Regex::new(r"^drl-backup-\d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d\.json$")
        .expect("a valid pattern");
    let names = fs::read_dir(folder(home)).into_iter().flatten().flatten();
    let mut names: Vec<String> = names
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| form.is_match(name))
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    names.into()
}

/// A backup, checked: a name from `list` or the path of a file the user picked.
pub(crate) fn read(home: &Path, path: &str) -> io::Result<Value> {
    let path = match plain(path) {
        true => folder(home).join(path),
        false => PathBuf::from(path),
    };
    let file = File::open(&path)?;
    let found = file.metadata()?;
    if !found.is_file() || found.len() > LARGEST_FILE {
        return Err(wrong("not a backup"));
    }
    let backup: Value =
        serde_json::from_reader(io::BufReader::new(file)).map_err(|_| wrong("not a backup"))?;
    check(&backup)?;
    Ok(backup)
}

fn check(backup: &Value) -> io::Result<()> {
    let fits = backup["drl_backup"] == FORMAT
        && backup["made"].is_string()
        && backup["settings"].is_object()
        && backup["plugins"]
            .as_array()
            .is_some_and(|plugins| plugins.iter().all(|p| p["name"].is_string()))
        && backup["files"].as_object().is_some_and(|files| {
            files.iter().all(|(folder, tree)| {
                plain(folder)
                    && !folder.starts_with('.')
                    && tree.as_object().is_some_and(|tree| {
                        tree.iter().all(|(path, content)| {
                            path.split('/').all(plain)
                                && (content["text"].is_string()
                                    || content["hex"]
                                        .as_str()
                                        .is_some_and(|hex| unhex(hex).is_some()))
                        })
                    })
            })
        });
    match fits {
        true => Ok(()),
        false => Err(wrong("not a backup of DeckyReloaded")),
    }
}

/// Where a plugin of a backup can be installed from here; null: nowhere. A file may have stayed on another device.
fn artifact(plugin: &Value) -> Value {
    let artifact = &plugin["origin"]["artifact"];
    let file = artifact.as_str().and_then(|a| a.strip_prefix("file://"));
    let lost = file.is_some_and(|path| !Path::new(path).is_file());
    // of a plugin that updated itself no checksum is known, and without one the installer refuses such an address
    let unsafe_address = plugin["origin"]["other_file"] == true
        && artifact.as_str().is_some_and(|a| a.starts_with("http://"));
    match lost || unsafe_address {
        true => Value::Null,
        false => artifact.clone(),
    }
}

/// What the panel shows before restoring: when it was made and its plugins, each with whether it is here now.
pub(crate) fn summary(manager: &Manager, backup: &Value) -> Value {
    let here: Vec<String> = installed::scan(&manager.plugins_dir())
        .into_iter()
        .map(|p| p.name)
        .collect();
    let plugins: Vec<Value> = (backup["plugins"].as_array().into_iter().flatten())
        .map(|plugin| {
            let installed = here.iter().any(|name| plugin["name"] == name.as_str());
            json!({
                "name": plugin["name"], "version": plugin["version"], "installed": installed,
                "can_install": artifact(plugin).is_string(),
            })
        })
        .collect();
    json!({"made": backup["made"], "plugins": plugins})
}

/// Keeps the backup for the next start; the panel then restarts the loader.
pub(crate) fn restore(manager: &Manager, path: &str) -> io::Result<()> {
    let home = manager.home();
    let backup = serde_json::to_vec(&read(&home, path)?)?;
    let dir = manager.pending_dir();
    let _ = fs::remove_file(dir.join(PENDING));
    if dir == home {
        return write_new(&home, &[], PENDING, &backup, 0o600);
    }
    // the trusted folder is root's: only the user may not read it
    let mut file = fs::OpenOptions::new();
    file.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut file, 0o600);
    let mut file = file.open(dir.join(PENDING))?;
    io::Write::write_all(&mut file, &backup).inspect_err(|_| {
        let _ = fs::remove_file(dir.join(PENDING)); // half of it would only keep a full disk full
    })
}

// ---- at the start ----

/// Puts in place a backup that waits, before the plugins start. Nothing in it is more than the user could do: the
/// settings folders and the loader's settings are the user's.
pub(crate) fn apply_pending(manager: &Manager) {
    let home = manager.home();
    let path = manager.pending_dir().join(PENDING);
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return;
    }
    let backup = fs::read(&path)
        .ok()
        .and_then(|data| serde_json::from_slice::<Value>(&data).ok());
    // once, even when it fails half-way: a start must not fail again for the same reason
    if let Err(e) = fs::remove_file(&path) {
        return eprintln!(
            "core: a backup waits, but cannot be removed, so it is not restored: {e}"
        );
    }
    let Some(backup) = backup.filter(|backup| check(backup).is_ok()) else {
        return eprintln!("core: the backup that waited is broken");
    };
    let mut whole = true;
    for (folder, tree) in backup["files"].as_object().into_iter().flatten() {
        let put = |settings: &Path| put_tree(settings, folder, tree);
        if let Err(e) = crate::owners::in_shared(&home, "settings", put) {
            eprintln!("core: the settings in {folder} are not restored: {e}");
            whole = false;
        }
    }
    let here: Vec<String> = installed::scan(&manager.plugins_dir())
        .into_iter()
        .map(|p| p.name)
        .collect();
    let missing: Vec<Value> = (backup["plugins"].as_array().into_iter().flatten())
        .filter(|plugin| !here.iter().any(|name| plugin["name"] == name.as_str()))
        .map(|plugin| {
            let origin = &plugin["origin"];
            let sha256 = match origin["other_file"] == true {
                true => &Value::Null, // of a file the plugin updated itself from, not of the one at the address
                false => &origin["sha256"],
            };
            json!({
                "name": plugin["name"], "version": plugin["version"], "artifact": artifact(plugin),
                "sha256": sha256, "source": origin["source"],
            })
        })
        .collect();
    let mut origins = object_of(
        backup["settings"].as_object().unwrap_or(&Map::new()),
        ORIGINS,
    );
    // the origins of the plugins here stay as they are: the files are these, not those of the backup
    origins.retain(|name, _| !here.contains(name));
    let now = manager.trusted(|t| object(t, ORIGINS)).unwrap_or_default();
    for (name, origin) in now {
        if here.contains(&name) {
            origins.insert(name, origin);
        }
    }
    let written = manager.settings(|s| -> io::Result<()> {
        for (key, value) in backup["settings"].as_object().into_iter().flatten() {
            if !NOT_KEPT.contains(&key.as_str()) && key != ORIGINS {
                s.set(key, value.clone())?;
            }
        }
        // an empty list too: the panel says that the backup is restored, which is not so when a folder failed
        let told = whole || !missing.is_empty();
        s.set(MISSING, told.then(|| missing.clone()).into())
    });
    let kept = manager.trusted(|t| t.set(ORIGINS, origins.into()));
    let written = match (written, kept) {
        (Some(Ok(())), Some(kept)) => Some(kept),
        (written, _) => written,
    };
    match written {
        Some(Ok(())) => eprintln!(
            "core: restored the backup from {}",
            backup["made"].as_str().unwrap_or("?")
        ),
        Some(Err(e)) => eprintln!("core: the loader's settings are not restored: {e}"),
        None => {}
    }
}

/// Replaces `<settings>/<folder>` with the files of `tree`, all made new: nothing that is there now is followed.
fn put_tree(settings: &Path, folder: &str, tree: &Value) -> io::Result<()> {
    let old = format!(".drl-old-{folder}");
    let _ = remove(&settings.join(&old));
    match fs::rename(settings.join(folder), settings.join(&old)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let written = tree
        .as_object()
        .into_iter()
        .flatten()
        .try_for_each(|(path, content)| {
            let data = match &content["text"] {
                Value::String(text) => text.clone().into_bytes(),
                _ => content["hex"].as_str().and_then(unhex).unwrap_or_default(),
            };
            let mut parts: Vec<&str> = std::iter::once(folder).chain(path.split('/')).collect();
            let name = parts.pop().unwrap_or_default();
            let mode = content["mode"]
                .as_u64()
                .map_or(0o600, |mode| mode as u32 & 0o777);
            write_new(settings, &parts, name, &data, mode)
        })
        .and_then(|()| flush(settings));
    if let Err(e) = written {
        // half a restore is worse than none: the settings from before come back
        let _ = remove(&settings.join(folder));
        match fs::rename(settings.join(&old), settings.join(folder)) {
            Err(back) if back.kind() != io::ErrorKind::NotFound => {
                eprintln!("core: the settings of {folder} from before stay in {old}: {back}")
            }
            _ => {}
        }
        return Err(e);
    }
    remove(&settings.join(old))
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Makes a new file `name` in `<base>/<within…>`, for the user, with the folders of `within` that are missing. Each
/// folder is opened from the one above without following a link, and the file must not exist yet: a link the user puts
/// in the way, even while this runs, cannot lead a write of root's somewhere else.
#[cfg(unix)]
pub(crate) fn write_new(
    base: &Path,
    within: &[&str],
    name: &str,
    data: &[u8],
    mode: u32,
) -> io::Result<()> {
    use std::io::Write;
    use std::os::fd::OwnedFd;

    use nix::fcntl::{OFlag, open, openat};
    use nix::sys::stat::{Mode, fchmod, mkdirat};
    use nix::unistd::{UnlinkatFlags, unlinkat};

    let user = crate::owners::is_root()
        .then(crate::host_user::ids)
        .flatten();
    let give = |fd: &OwnedFd| -> io::Result<()> {
        if let Some((uid, gid)) = user {
            match nix::unistd::fchown(fd, Some(uid.into()), Some(gid.into())) {
                Err(nix::errno::Errno::EPERM) => {} // root may not: a drive without owners
                given => given?,
            }
        }
        Ok(())
    };
    let folder = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_CLOEXEC;
    let mut fd: OwnedFd = open(base, folder, Mode::empty())?;
    for part in within {
        let made = match mkdirat(&fd, *part, Mode::from_bits_truncate(0o700)) {
            Ok(()) => true,
            Err(nix::errno::Errno::EEXIST) => false,
            Err(e) => return Err(e.into()),
        };
        let next = openat(&fd, *part, folder, Mode::empty())?;
        if made {
            give(&next)?;
            fchmod(&next, Mode::from_bits_truncate(0o755))?;
        }
        fd = next;
    }
    let file =
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let created = openat(&fd, name, file, Mode::from_bits_truncate(mode))?;
    let written = give(&created).and_then(|()| File::from(created).write_all(data));
    if written.is_err() {
        let _ = unlinkat(&fd, name, UnlinkatFlags::NoRemoveDir); // half a file, as on a full disk
    }
    written
}

#[cfg(not(unix))]
pub(crate) fn write_new(
    base: &Path,
    within: &[&str],
    name: &str,
    data: &[u8],
    _mode: u32,
) -> io::Result<()> {
    use std::io::Write;
    let dir: PathBuf = std::iter::once(base.as_os_str())
        .chain(within.iter().map(|p| p.as_ref()))
        .collect();
    fs::create_dir_all(&dir)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(name))?;
    file.write_all(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_and_hex() {
        assert!(plain("a.json") && plain("Launch Options"));
        for name in ["", ".", "..", "a/b", "/a", "a\0"] {
            assert!(!plain(name), "{name:?}");
        }
        assert_eq!(plain("a\\b"), cfg!(unix), "only on Windows a path");
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])).unwrap(), [0, 1, 254, 255]);
        assert_eq!(unhex("zz"), None);
    }

    #[test]
    fn a_backup_with_a_way_out_is_refused() {
        let good = json!({"drl_backup": 1, "made": "x", "settings": {}, "plugins": [{"name": "A"}],
            "files": {"a": {"s.json": {"text": "{}"}, "deep/b.bin": {"hex": "00ff"}}}});
        assert!(check(&good).is_ok());
        for (folder, path) in [
            ("..", "s"),
            (".drl-old-a", "s"),
            ("a", "../s"),
            ("a", "/s"),
            ("a", "b//s"),
            ("a/b", "s"),
        ] {
            let mut bad = good.clone();
            bad["files"] = json!({folder: {path: {"text": ""}}});
            assert!(check(&bad).is_err(), "{folder} {path}");
        }
        let mut bad = good.clone();
        bad["files"]["a"]["s.json"] = json!({"hex": "0"});
        assert!(check(&bad).is_err());
    }

    #[test]
    fn settings_are_read_and_put_back_whole() {
        let dir = std::env::temp_dir().join(format!("drl-backup-tree-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let settings = dir.join("settings");
        fs::create_dir_all(settings.join("a/deep")).unwrap();
        fs::write(settings.join("a/s.json"), "{}").unwrap();
        fs::write(settings.join("a/deep/b.bin"), [0u8, 255]).unwrap();
        #[allow(unused_mut)] // the modes only on Linux
        let mut expected = json!({"s.json": {"text": "{}"}, "deep/b.bin": {"hex": "00ff"}});
        #[cfg(unix)]
        for (path, mode) in [("s.json", 0o600), ("deep/b.bin", 0o644)] {
            use std::os::unix::fs::PermissionsExt;
            let file = settings.join("a").join(path);
            fs::set_permissions(file, fs::Permissions::from_mode(mode)).unwrap();
            expected[path]["mode"] = mode.into();
        }
        let mut left = MOST;
        let tree = Value::from(read_tree(&settings.join("a"), &mut left).unwrap());
        assert_eq!(tree, expected);
        fs::write(settings.join("a/new.json"), "after").unwrap();
        put_tree(&settings, "a", &tree).unwrap();
        assert!(!settings.join("a/new.json").exists());
        assert_eq!(fs::read(settings.join("a/deep/b.bin")).unwrap(), [0, 255]);
        let tree = Value::from(read_tree(&settings.join("a"), &mut left).unwrap());
        assert_eq!(tree, expected, "the same files and modes again");
        let count = fs::read_dir(&settings).unwrap().count();
        assert_eq!(count, 1, "the old folder is gone");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Some plugins' ZIPs are packed on Windows, and there a file's name has the whole path.
    #[cfg(unix)]
    #[test]
    fn a_name_with_a_backslash_comes_back_and_a_hidden_folder_is_named() {
        let dir = std::env::temp_dir().join(format!("drl-backup-names-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let home = dir.join("homebrew");
        for folder in ["a", ".b"] {
            for kind in ["plugins", "settings"] {
                fs::create_dir_all(home.join(kind).join(folder)).unwrap();
            }
            let about = json!({"name": folder, "author": "x", "flags": []}).to_string();
            fs::write(home.join("plugins").join(folder).join("plugin.json"), about).unwrap();
            fs::write(home.join("settings").join(folder).join("d\\s.json"), "{}").unwrap();
        }
        let manager = Manager::new(home.clone());
        let time = "2026-01-02 03.04.05";
        let made = make(&manager, time).unwrap();
        assert_eq!(made["skipped"], json!([".b"]));
        assert_eq!(made["plugins"], 2);
        let backup = read(&home, &format!("drl-backup-{time}.json")).unwrap();
        fs::remove_dir_all(home.join("settings/a")).unwrap();
        put_tree(&home.join("settings"), "a", &backup["files"]["a"]).unwrap();
        let back = fs::read_to_string(home.join("settings/a/d\\s.json"));
        assert_eq!(back.unwrap(), "{}");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A home with these plugins installed, each called as its folder.
    fn with_plugins(test: &str, folders: &[&str]) -> (PathBuf, Manager) {
        let dir = std::env::temp_dir().join(format!("drl-backup-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let home = dir.join("homebrew");
        for folder in folders {
            fs::create_dir_all(home.join("settings").join(folder)).unwrap();
            fs::create_dir_all(home.join("plugins").join(folder)).unwrap();
            let about = json!({"name": folder, "author": "x", "flags": []}).to_string();
            fs::write(home.join("plugins").join(folder).join("plugin.json"), about).unwrap();
        }
        (dir, Manager::new(home))
    }

    #[test]
    fn a_plugin_with_too_large_settings_takes_no_room_from_the_others() {
        let names = ["a", "b", "c"];
        let (dir, manager) = with_plugins("room", &names);
        let home = manager.home();
        // the first one read is the large one
        let large = installed::scan(&manager.plugins_dir()).remove(0).name;
        for name in names {
            let settings = home.join("settings").join(name);
            let (files, size) = if name == large {
                (60, 2_000)
            } else {
                (1, 5_000)
            };
            for i in 0..files {
                fs::write(settings.join(format!("{i}")), "x".repeat(size)).unwrap();
            }
        }
        let made = make_at_most(&manager, "2026-01-02 03.04.05", 100_000).unwrap();
        assert_eq!(made["skipped"], json!([large]));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_backup_too_large_to_restore_is_not_saved() {
        let (dir, manager) = with_plugins("large", &["a"]);
        // every zero is written as \u0000
        fs::write(manager.home().join("settings/a/cache.db"), [0; 5_000]).unwrap();
        assert!(make_at_most(&manager, "2026-01-02 03.04.05", 10_000).is_err());
        assert_eq!(list(&manager.home()), json!([]));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Runs itself again where no file may be larger than 32 or 64 kB, which fails like a full disk.
    #[cfg(unix)]
    #[test]
    fn a_full_disk_keeps_no_half_files() {
        const DIR: &str = "DRL_TEST_FULL_DISK";
        let time = "2026-01-02 03.04.05";
        let name = format!("drl-backup-{time}.json");
        if let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) {
            let manager = Manager::new(dir.join("homebrew"));
            assert!(make(&manager, "2026-01-02 03.04.06").is_err());
            assert!(restore(&manager, &name).is_err());
            manager.keep_trusted_in(dir.join("trusted"));
            assert!(restore(&manager, &name).is_err());
            return;
        }
        let (dir, manager) = with_plugins("full", &["a"]);
        let home = manager.home();
        fs::create_dir(dir.join("trusted")).unwrap();
        fs::write(home.join("settings/a/s"), "x".repeat(200_000)).unwrap();
        make(&manager, time).unwrap();
        let again = std::process::Command::new("sh")
            .args(["-c", "trap '' XFSZ; ulimit -f 64; exec \"$0\" a_full_disk"])
            .arg(std::env::current_exe().unwrap())
            .env(DIR, &dir)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&again.stdout);
        assert!(
            again.status.success() && said.contains("1 passed"),
            "{said}"
        );
        assert_eq!(list(&home), json!([name]));
        assert!(!home.join(PENDING).exists());
        assert!(!dir.join("trusted").join(PENDING).exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn origins_come_back_only_for_plugins_that_are_not_here() {
        let (dir, manager) = with_plugins("origins", &["here"]);
        let zip = dir.join("p.zip");
        fs::write(&zip, "").unwrap();
        let file = format!("file://{}", zip.display());
        let lost = format!("file://{}/lost.zip", dir.display());
        let origin = |artifact: &str| json!({"artifact": artifact, "source": null, "sha256": "ab"});
        let mut updated = origin("https://example.org/1.0.zip");
        updated["other_file"] = true.into();
        let mut plain = origin("http://192.168.1.5/1.0.zip");
        plain["other_file"] = true.into();
        let origins = json!({"here": origin("https://fork.example/p.zip"), "file": origin(&file),
            "lost": origin(&lost), "updated": updated, "plain": plain});
        let plugins: Vec<Value> = (origins.as_object().unwrap().iter())
            .map(|(name, origin)| json!({"name": name, "version": "1.1", "origin": origin}))
            .collect();
        let backup = json!({"drl_backup": FORMAT, "made": "2026-01-02 03.04.05", "plugins": plugins,
            "settings": {ORIGINS: origins}, "files": {}});
        let can: Vec<Value> = (summary(&manager, &backup)["plugins"]
            .as_array()
            .unwrap()
            .iter())
        .map(|p| json!([p["name"], p["can_install"]]))
        .collect();
        let expected = [
            ("here", true),
            ("file", true),
            ("lost", false),
            ("updated", true),
            ("plain", false),
        ];
        assert_eq!(can, expected.map(|(name, can)| json!([name, can])));

        fs::write(manager.home().join(PENDING), backup.to_string()).unwrap();
        apply_pending(&manager);
        let kept = manager.trusted(|t| object(t, ORIGINS)).unwrap();
        assert!(
            !kept.contains_key("here") && kept.contains_key("file"),
            "{kept:?}"
        );
        let missing = manager
            .settings(|s| s.get(MISSING).cloned())
            .unwrap()
            .unwrap();
        let asked: Vec<Value> = (missing.as_array().unwrap().iter())
            .map(|p| json!([p["name"], p["version"], p["artifact"], p["sha256"]]))
            .collect();
        let expected = [
            json!(["file", "1.1", file, "ab"]),
            json!(["lost", "1.1", null, "ab"]),
            // the file at the address is not the one it had updated itself from
            json!(["updated", "1.1", "https://example.org/1.0.zip", null]),
            json!(["plain", "1.1", null, null]),
        ];
        assert_eq!(asked, expected);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_panel_hears_of_a_restore_unless_a_folder_failed() {
        let dir = std::env::temp_dir().join(format!("drl-backup-told-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let home = dir.join("homebrew");
        fs::create_dir_all(home.join("settings")).unwrap();
        let manager = Manager::new(home.clone());
        let half = json!({"f": {"text": "1"}, "f/x": {"text": "2"}});
        for (files, told) in [
            (json!({"a": {"f": {"text": "1"}}}), json!([])),
            (json!({"a": half}), Value::Null),
        ] {
            let backup = json!({"drl_backup": FORMAT, "made": "2026-01-02 03.04.05", "settings": {}, "plugins": [], "files": files});
            fs::write(home.join(PENDING), backup.to_string()).unwrap();
            apply_pending(&manager);
            assert!(!home.join(PENDING).exists());
            assert_eq!(
                manager.settings(|s| s.get(MISSING).cloned()),
                Some(Some(told))
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_restore_that_fails_halfway_leaves_the_settings_from_before() {
        let dir = std::env::temp_dir().join(format!("drl-backup-half-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::write(dir.join("a/keep.json"), "old").unwrap();
        // "f" as a file and as a folder: the second write fails
        let tree = json!({"f": {"text": "1"}, "f/x": {"text": "2"}});
        assert!(put_tree(&dir, "a", &tree).is_err());
        assert_eq!(fs::read_to_string(dir.join("a/keep.json")).unwrap(), "old");
        assert!(!dir.join("a/f").exists());
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "no half folder or old copy left"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_way_is_not_followed() {
        let dir = std::env::temp_dir().join(format!("drl-backup-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(dir.join("elsewhere"), dir.join("folder")).unwrap();
        assert!(write_new(&dir.join("folder"), &[], "x", b"x", 0o600).is_err());
        assert!(write_new(&dir, &["folder"], "x", b"x", 0o600).is_err());
        assert!(write_new(&dir, &["folder", "deeper"], "x", b"x", 0o600).is_err());
        std::os::unix::fs::symlink(dir.join("elsewhere/target"), dir.join("file")).unwrap();
        assert!(write_new(&dir, &[], "file", b"x", 0o600).is_err());
        write_new(&dir, &["new", "deeper"], "x", b"x", 0o600).unwrap();
        assert_eq!(fs::read(dir.join("new/deeper/x")).unwrap(), b"x");
        assert_eq!(fs::read_dir(dir.join("elsewhere")).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
