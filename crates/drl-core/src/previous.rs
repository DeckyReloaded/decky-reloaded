//! One version back: the files a plugin had before its last update and a copy of its settings from then
//! (docs/design/go-back.md). Kept in `.drl-previous/<folder>` next to the plugins folder (installed:
//! `/home/.decky-reloaded`): on the plugins' file system, so moving is one step, but not in the plugins folder, which
//! some plugins read. Only folders that root owns count, also where the parent is the user's (`~/homebrew` without the
//! installer).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::report::open_below;

pub(crate) const PREVIOUS: &str = ".drl-previous";
const ABOUT: &str = "kept.json";
/// Settings are small; a folder larger than this is not copied, and going back keeps the settings of now.
const MAX_SETTINGS: u64 = 50 * 1024 * 1024;

/// A folder, not a link, and root's when the core runs as root.
fn is_ours(path: &Path) -> bool {
    let Ok(found) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    if crate::owners::is_root() {
        use std::os::unix::fs::MetadataExt;
        return found.is_dir() && found.uid() == 0;
    }
    found.is_dir()
}

fn private_dir(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path).is_ok() && !is_ours(path) {
        remove(path)?; // the user's or a link: not trusted
    }
    match fs::create_dir(path) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        other => other?,
    }
    if !is_ours(path) {
        let path = path.display();
        return Err(io::Error::other(format!(
            "{path} is not the loader's folder"
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Removes a folder or a link to one, never what the link points to.
fn remove(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// The folders kept now, each with what its `kept.json` says (`name`, `folder`, `version`, `replaced_by`, `origin`).
fn kept(home: &Path) -> Vec<(PathBuf, Value)> {
    let root = home.join(PREVIOUS);
    if !is_ours(&root) {
        return vec![];
    }
    let entries = fs::read_dir(root).into_iter().flatten().flatten();
    entries
        .map(|entry| entry.path())
        .filter(|dir| is_ours(dir))
        .filter_map(|dir| {
            let about = fs::read_to_string(dir.join(ABOUT)).ok()?;
            Some((dir, serde_json::from_str(&about).ok()?))
        })
        .collect()
}

/// Whether the files are there: a power cut while going back can leave only the rest.
fn whole(dir: &Path) -> bool {
    dir.join("plugin").is_dir()
}

/// What is kept for `name`.
pub(crate) fn find(home: &Path, name: &str) -> Option<(PathBuf, Value)> {
    kept(home)
        .into_iter()
        .find(|(dir, about)| about["name"] == name && whole(dir))
}

/// Whether going back to what is kept for `name` also puts back its settings from then.
pub(crate) fn keeps_settings(home: &Path, name: &str) -> bool {
    find(home, name).is_some_and(|(dir, _)| dir.join("settings").is_dir())
}

/// The kept version of each plugin that has one.
pub(crate) fn all(home: &Path) -> Value {
    let mut found = Map::new();
    for (dir, about) in kept(home) {
        if let (Some(name), Some(version)) = (about["name"].as_str(), about["version"].as_str())
            && whole(&dir)
        {
            found.insert(name.to_owned(), version.into());
        }
    }
    found.into()
}

pub(crate) fn forget(home: &Path, name: &str) {
    for (dir, _) in kept(home).iter().filter(|(_, about)| about["name"] == name) {
        if let Err(e) = remove(dir) {
            eprintln!("core: cannot remove the kept version of {name}: {e}");
        }
    }
}

/// Keeps `old`, a plugin's folder already out of the plugins folder, and a copy of its settings from `settings`, in place
/// of what was kept for it before. `about` must have `name` and `folder`.
pub(crate) fn keep(home: &Path, settings: &Path, old: &Path, about: &Value) -> io::Result<()> {
    let (Some(name), Some(folder)) = (about["name"].as_str(), about["folder"].as_str()) else {
        return Err(io::Error::other("nothing says which plugin it is"));
    };
    forget(home, name);
    let root = home.join(PREVIOUS);
    private_dir(&root)?;
    let dir = root.join(folder);
    remove(&dir)?;
    private_dir(&dir)?;
    fs::rename(old, dir.join("plugin"))?;
    let mut about = about.clone();
    let copied = copy_settings(&settings.join(folder), &dir.join("settings"));
    about["settings"] = copied.is_ok().into();
    if let Err(e) = copied {
        eprintln!("core: the settings of {name} are not kept: {e}");
        let _ = remove(&dir.join("settings"));
    }
    fs::write(dir.join(ABOUT), serde_json::to_vec_pretty(&about)?)
}

/// Copies a plugin's settings folder, which is the user's: no link is followed (it is copied as a link), every file must
/// still be below `from` once open, and the copies get the owners and modes of the files.
fn copy_settings(from: &Path, to: &Path) -> io::Result<()> {
    let found = match fs::symlink_metadata(from) {
        Ok(found) => found,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !found.is_dir() {
        return Err(io::Error::other("not a folder"));
    }
    let mut left = MAX_SETTINGS;
    let mut folders = vec![(from.to_owned(), to.to_owned(), found)];
    while let Some((source, target, meta)) = folders.pop() {
        fs::create_dir(&target)?;
        for entry in fs::read_dir(&source)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let (path, copy) = (entry.path(), target.join(entry.file_name()));
            if kind.is_dir() {
                folders.push((path, copy, entry.metadata()?));
            } else if kind.is_file() {
                let mut file = open_below(from, &path)?;
                let size = file.metadata()?.len();
                left = left
                    .checked_sub(size)
                    .ok_or_else(|| io::Error::other("too large"))?;
                let mut out = fs::File::create_new(&copy)?;
                io::copy(&mut file, &mut out)?;
                same_owner(&copy, &file.metadata()?)?;
            } else if kind.is_symlink() {
                copy_link(&path, &copy)?;
            }
        }
        same_owner(&target, &meta)?;
    }
    Ok(())
}

/// The link itself: going back replaces the whole folder, so one that is left out would be gone.
#[cfg(unix)]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
    if crate::owners::is_root() {
        let like = fs::symlink_metadata(from)?;
        std::os::unix::fs::lchown(to, Some(like.uid()), Some(like.gid()))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn copy_link(_from: &Path, _to: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn same_owner(path: &Path, like: &fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    fs::set_permissions(path, fs::Permissions::from_mode(like.mode() & 0o777))?;
    if crate::owners::is_root() {
        std::os::unix::fs::lchown(path, Some(like.uid()), Some(like.gid()))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn same_owner(_path: &Path, _like: &fs::Metadata) -> io::Result<()> {
    Ok(())
}

/// Puts the kept settings in place of those of now; false: none were kept, so those of now stay. `away`: a folder for
/// those of now, deleted by the caller.
pub(crate) fn restore_settings(
    kept: &Path,
    settings: &Path,
    folder: &str,
    away: &Path,
) -> io::Result<bool> {
    let copy = kept.join("settings");
    if !fs::symlink_metadata(&copy).is_ok_and(|m| m.is_dir()) {
        return Ok(false);
    }
    let now = settings.join(folder);
    let there = fs::symlink_metadata(&now).is_ok();
    let moved = there && fs::rename(&now, away).is_ok();
    if (moved || !there) && fs::rename(&copy, &now).is_ok() {
        return Ok(true);
    }
    // another file system, or an encrypted home, which takes nothing in from outside: those of now go only once the kept
    // ones are there and on the disk, as it may be full
    if moved {
        fs::rename(away, &now)?;
    }
    let [new, old] = ["new", "old"].map(|what| settings.join(format!(".drl-{what}-{folder}")));
    remove(&new)?;
    let _ = remove(&old);
    let put = copy_settings(&copy, &new)
        .and_then(|()| crate::installer::flush(settings))
        .and_then(|()| match there {
            true => fs::rename(&now, &old),
            false => Ok(()),
        })
        .and_then(|()| {
            fs::rename(&new, &now).inspect_err(|_| {
                let _ = fs::rename(&old, &now);
            })
        });
    let _ = remove(if put.is_ok() { &old } else { &new });
    put.map(|()| true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drl-previous-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn keeps_one_version_with_its_settings_and_puts_them_back() {
        let home = folder("keep");
        let (plugins, settings) = (home.join("plugins"), home.join("settings"));
        fs::create_dir_all(plugins.join("old-a")).unwrap();
        fs::write(plugins.join("old-a/plugin.json"), "{}").unwrap();
        fs::create_dir_all(settings.join("a/deep")).unwrap();
        fs::write(settings.join("a/deep/s.json"), "before").unwrap();
        let about = json!({"name": "A", "folder": "a", "version": "1.0", "replaced_by": "2.0"});
        keep(&plugins, &settings, &plugins.join("old-a"), &about).unwrap();
        assert_eq!(all(&plugins), json!({"A": "1.0"}));
        fs::write(settings.join("a/deep/s.json"), "after").unwrap();

        // a second update keeps only the newer old version
        fs::create_dir_all(plugins.join("old-a2")).unwrap();
        let about = json!({"name": "A", "folder": "a", "version": "2.0", "replaced_by": "3.0"});
        keep(&plugins, &settings, &plugins.join("old-a2"), &about).unwrap();
        assert_eq!(all(&plugins), json!({"A": "2.0"}));
        let (dir, about) = find(&plugins, "A").unwrap();
        assert_eq!(about["settings"], true);
        assert!(keeps_settings(&plugins, "A"));

        let away = home.join("away");
        assert!(restore_settings(&dir, &settings, "a", &away).unwrap());
        assert_eq!(
            fs::read_to_string(settings.join("a/deep/s.json")).unwrap(),
            "after"
        );
        // cut off while going back: the files are gone, the rest is not offered but still removed
        fs::remove_dir_all(dir.join("plugin")).unwrap();
        assert_eq!(all(&plugins), json!({}));
        assert!(find(&plugins, "A").is_none());
        forget(&plugins, "A");
        assert!(!dir.exists());
        fs::remove_dir_all(&home).unwrap();
    }

    /// Settings on a card: the kept ones are copied there, which a full card stops.
    #[cfg(target_os = "linux")]
    #[test]
    fn settings_on_another_file_system_stay_when_the_kept_ones_do_not_fit() {
        use std::os::unix::fs::MetadataExt;
        let home = folder("card");
        let card = Path::new("/dev/shm").join(home.file_name().unwrap());
        let _ = fs::remove_dir_all(&card);
        fs::create_dir_all(card.join("a")).unwrap();
        let device = |path: &Path| fs::metadata(path).unwrap().dev();
        assert_ne!(device(&home), device(&card), "not two file systems");
        fs::write(card.join("a/s.json"), "now").unwrap();
        fs::create_dir_all(home.join("settings")).unwrap();
        fs::write(home.join("settings/s.json"), "kept").unwrap();
        let large = fs::File::create(home.join("settings/z")).unwrap();
        large.set_len(MAX_SETTINGS).unwrap(); // with the other file too large
        let now = || fs::read_to_string(card.join("a/s.json")).unwrap();
        let restore = |away: &Path| restore_settings(&home, &card, "a", &away.join("away"));
        // the second: those of now can be moved out, but the kept ones not in, as with an encrypted home
        for away in [&home, &card] {
            assert!(restore(away).is_err());
            assert_eq!(now(), "now");
            assert_eq!(fs::read_dir(&card).unwrap().count(), 1); // no half copy
        }

        fs::remove_file(home.join("settings/z")).unwrap();
        assert!(restore(&card).unwrap());
        assert_eq!(now(), "kept");
        assert_eq!(fs::read_dir(&card).unwrap().count(), 1);
        fs::remove_dir_all(&card).unwrap();
        fs::remove_dir_all(&home).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_settings_is_not_followed() {
        use std::os::unix::fs::symlink;
        let home = folder("links");
        let (plugins, settings) = (home.join("plugins"), home.join("settings"));
        let secret = home.join("secret");
        fs::write(&secret, "secret").unwrap();
        fs::create_dir_all(settings.join("a")).unwrap();
        symlink(&secret, settings.join("a/s.json")).unwrap();
        fs::write(settings.join("a/ok.json"), "ok").unwrap();
        fs::create_dir_all(plugins.join("old")).unwrap();
        keep(
            &plugins,
            &settings,
            &plugins.join("old"),
            &json!({"name": "A", "folder": "a"}),
        )
        .unwrap();
        let (dir, _) = find(&plugins, "A").unwrap();
        assert_eq!(fs::read_link(dir.join("settings/s.json")).unwrap(), secret);
        // going back keeps the link
        assert!(restore_settings(&dir, &settings, "a", &home.join("away")).unwrap());
        assert_eq!(fs::read_link(settings.join("a/s.json")).unwrap(), secret);
        assert_eq!(
            fs::read_to_string(settings.join("a/ok.json")).unwrap(),
            "ok"
        );

        // the whole folder as a link: no settings kept
        fs::remove_dir_all(settings.join("a")).unwrap();
        symlink(home.join("plugins"), settings.join("a")).unwrap();
        fs::create_dir_all(plugins.join("old")).unwrap();
        keep(
            &plugins,
            &settings,
            &plugins.join("old"),
            &json!({"name": "A", "folder": "a"}),
        )
        .unwrap();
        assert_eq!(find(&plugins, "A").unwrap().1["settings"], false);
        assert!(!keeps_settings(&plugins, "A"));
        fs::remove_dir_all(&home).unwrap();
    }
}
