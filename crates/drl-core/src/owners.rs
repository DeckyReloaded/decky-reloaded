//! Who owns a plugin's files and folders, as Decky sets it (`plugin.py`, `main.py`, `helpers.py`: `mkdir_as_user`).
//! Only root can give files away; without it nothing but missing folders is made.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

/// The folder of all plugins belongs to the loader, so the user cannot put another one in a plugin's place.
pub fn plugins_folder(plugins: &Path) -> io::Result<()> {
    fs::create_dir_all(plugins)?;
    #[cfg(unix)]
    if changes_plugins() && is_root() {
        std::os::unix::fs::chown(plugins, Some(0), Some(nix::unistd::getegid().as_raw()))?;
        set_mode(plugins)?;
    }
    Ok(())
}

/// `~/homebrew/plugins` leads to the plugins' real folder, for the plugins and people who look there; the core itself
/// never goes through it, since the user can change it.
pub fn link_from_home(home: &Path, plugins: &Path) {
    let link = home.join("plugins");
    if link == plugins {
        return;
    }
    match fs::symlink_metadata(&link) {
        Ok(meta) if meta.is_symlink() && fs::read_link(&link).is_ok_and(|to| to == plugins) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            if let Err(e) = std::os::unix::fs::symlink(plugins, &link) {
                eprintln!("core: cannot link {} to the plugins: {e}", link.display());
            }
        }
        _ => eprintln!(
            "core: {} is not a link to {}: what is in it is not loaded",
            link.display(),
            plugins.display()
        ),
    }
}

/// Before a plugin is loaded: its files get their owners if its folder has the wrong one, and its folders in
/// `settings`, `data` and `logs` are made and given to the user.
pub fn prepare(plugins: &Path, folder: &str, home: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let plugin = plugins.join(folder);
        let given = |path: &Path| fs::symlink_metadata(path).is_ok_and(|m| m.uid() == 0);
        if is_root()
            && !(given(&plugin) && given(&plugin.join("plugin.json")))
            && let Err(e) = give_plugin(&plugin)
        {
            eprintln!("core: cannot set the owners of {}: {e}", plugin.display());
        }
    }
    #[cfg(not(unix))]
    let _ = plugins;
    // everything in these once per start, not again for every plugin
    static SHARED: OnceLock<()> = OnceLock::new();
    let first = SHARED.set(()).is_ok();
    for (shared, all) in [("settings", false), ("data", first), ("logs", first)] {
        folder_of_user(home, &home.join(shared), all)?;
    }
    for kind in ["settings", "data", "logs"] {
        folder_of_user(home, &home.join(kind).join(folder), true)?;
    }
    Ok(())
}

/// Owners and modes of a plugin's files: its own folder and its plugin.json belong to the loader, so the user cannot
/// turn the plugin into a root one, the rest to the user the plugin runs as.
#[cfg(unix)]
pub fn give_plugin(plugin: &Path) -> io::Result<()> {
    use std::os::unix::fs::lchown;
    if !changes_plugins() || !is_root() {
        return Ok(());
    }
    let own = (Some(0), Some(nix::unistd::getegid().as_raw()));
    let json = plugin.join("plugin.json");
    let data = crate::installed::object(&json).map_err(io::Error::other)?;
    let (uid, gid) = match data.get("flags").is_some_and(|f| has_flag(f, "root")) {
        true => own,
        false => user()?,
    };
    // First everything is taken, from the top: then the user can no longer put a link in the place of a file.
    let mut files = vec![];
    let mut folders = vec![plugin.to_owned()];
    while let Some(folder) = folders.pop() {
        lchown(&folder, own.0, own.1)?;
        set_mode(&folder)?;
        for entry in fs::read_dir(&folder)? {
            let path = entry?.path();
            let kind = fs::symlink_metadata(&path)?.file_type();
            if kind.is_dir() {
                folders.push(path.clone());
            } else if !kind.is_symlink() {
                lchown(&path, own.0, own.1)?;
                set_mode(&path)?;
            }
            files.push(path);
        }
    }
    // Then given away, from the bottom.
    for path in files.iter().rev().filter(|path| **path != json) {
        lchown(path, uid, gid)?;
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn give_plugin(_plugin: &Path) -> io::Result<()> {
    Ok(())
}

/// Whether `flags` of a plugin.json has `flag`; Python's `in` also finds it in a text.
pub(crate) fn has_flag(flags: &serde_json::Value, flag: &str) -> bool {
    match flags {
        serde_json::Value::Array(flags) => flags.iter().any(|f| f == flag),
        serde_json::Value::String(flags) => flags.contains(flag),
        _ => false,
    }
}

/// Makes the folder, also where a link points to, and gives it to the user, with everything in it when `all`. Out of
/// the loader's folder a missing one is made with the user's rights, so a link cannot make root put a folder where the
/// user could not. The link may be `path` or the folder it is in, and lead to a drive that is not there: a plugin then
/// starts without the folder.
fn folder_of_user(home: &Path, path: &Path, all: bool) -> io::Result<()> {
    let led = |link: &Path| fs::read_link(link).map(|to| link.parent().unwrap_or(link).join(to));
    let above = || led(path.parent()?).ok()?.join(path.file_name()?).into();
    let real = fs::canonicalize(path)
        .or_else(|_| led(path))
        .ok()
        .or_else(above)
        .unwrap_or_else(|| path.to_owned());
    let context = |e| io::Error::other(format!("{}: {e}", path.display()));
    #[cfg(unix)]
    if is_root() && !real.exists() && !in_loader_folder(home, &real) {
        if let Err(e) = make_as_user(&real) {
            eprintln!("core: cannot make {} as the user: {e}", real.display());
        }
        return Ok(());
    }
    fs::create_dir_all(&real).map_err(context)?;
    #[cfg(unix)]
    if is_root()
        && let Err(e) = give_folder(home, &real, all)
    {
        eprintln!("core: cannot set the owners in {}: {e}", real.display());
    }
    #[cfg(not(unix))]
    let _ = (home, all);
    Ok(())
}

/// In `home` and not in its `plugins`, where the path really leads; for a missing path, where its first existing
/// folder does.
#[cfg(unix)]
fn in_loader_folder(home: &Path, path: &Path) -> bool {
    let Ok(home) = fs::canonicalize(home) else {
        return false;
    };
    let place = path
        .ancestors()
        .find_map(|up| Some(fs::canonicalize(up).ok()?.join(path.strip_prefix(up).ok()?)));
    place.is_some_and(|place| ours(&home, &place))
}

#[cfg(unix)]
fn ours(home: &Path, place: &Path) -> bool {
    place.starts_with(home) && !place.starts_with(home.join("plugins"))
}

#[cfg(unix)]
fn make_as_user(path: &Path) -> io::Result<()> {
    let (uid, gid) =
        crate::host_user::ids().ok_or_else(|| io::Error::other("the Steam user is unknown"))?;
    let output = std::process::Command::new("setpriv")
        .args([
            format!("--reuid={uid}"),
            format!("--regid={gid}"),
            "--init-groups".into(),
        ])
        .args(["--", "mkdir", "-p", "--"])
        .arg(path)
        .output()?;
    match output.status.success() {
        true => Ok(()),
        false => Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        )),
    }
}

/// The user can put a link to any folder in place of `settings`, `data` or `logs`, or of one in them, so root only
/// changes an open `folder` that is the user's already or in the loader's own folder and not a plugin's.
#[cfg(unix)]
fn may_change(home: &Path, folder: &impl std::os::fd::AsFd, uid: Option<u32>) -> io::Result<()> {
    if Some(nix::sys::stat::fstat(folder)?.st_uid) == uid {
        return Ok(());
    }
    // where it really is: the path may lead elsewhere by now
    match ours(&fs::canonicalize(home)?, &fs::read_link(open_path(folder))?) {
        true => Ok(()),
        false => Err(io::Error::other(
            "it belongs to someone else, left as it is",
        )),
    }
}

/// Leads to an open folder, wherever the path it was opened by leads now.
#[cfg(unix)]
fn open_path(folder: &impl std::os::fd::AsFd) -> std::path::PathBuf {
    use std::os::fd::AsRawFd;
    format!("/proc/self/fd/{}", folder.as_fd().as_raw_fd()).into()
}

/// Runs `work` on the loader's folder `kind` (`settings`, `data` or `logs`), in which root moves and removes the
/// folders of plugins; see `may_change`. One that everybody may change is fine too: a drive without owners can be mounted
/// so.
pub(crate) fn in_shared<T>(
    home: &Path,
    kind: &str,
    work: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    #[cfg(unix)]
    if is_root() {
        use nix::fcntl::{OFlag, open};
        let flags = OFlag::O_DIRECTORY | OFlag::O_CLOEXEC;
        let folder = open(&home.join(kind), flags, nix::sys::stat::Mode::empty())?;
        let everybodys = nix::sys::stat::fstat(&folder)?.st_mode & 0o1002 == 0o002; // without the sticky bit
        if !everybodys {
            may_change(home, &folder, user().ok().and_then(|(uid, _)| uid))?;
        }
        return work(&open_path(&folder).join(".")); // the folder, not the link to it
    }
    work(&home.join(kind).join("."))
}

#[cfg(unix)]
fn give_folder(home: &Path, real: &Path, all: bool) -> io::Result<()> {
    use nix::dir::Dir;
    use nix::fcntl::OFlag;
    use nix::sys::stat::Mode;

    let (uid, gid) = user()?;
    let flags = OFlag::O_DIRECTORY | OFlag::O_CLOEXEC;
    let mut folder = Dir::open(real, flags, Mode::empty())?;
    may_change(home, &folder, uid)?;
    std::os::unix::fs::fchown(&folder, uid, gid)?;
    match all {
        true => give_contents(&mut folder, uid, gid),
        false => Ok(()),
    }
}

/// Everything below a folder the user can write to, so by descriptors of its folders: a path could lead elsewhere a
/// moment later. Links are changed, not followed. Goes on after an error and returns the first.
#[cfg(unix)]
fn give_contents(folder: &mut nix::dir::Dir, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
    use nix::dir::Dir;
    use nix::fcntl::{AtFlags, OFlag};
    use nix::sys::stat::{Mode, fstatat};
    use nix::unistd::{Gid, Uid, fchownat};

    fn walk(folder: &mut Dir, uid: Option<Uid>, gid: Option<Gid>, first: &mut Option<nix::Error>) {
        let names: Vec<_> = folder
            .iter()
            .flatten()
            .map(|e| (e.file_name().to_owned(), e.file_type()))
            .collect();
        for (name, kind) in names {
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            // a running plugin may have removed it
            let mut note = |e: nix::Error| {
                if e != nix::Error::ENOENT {
                    first.get_or_insert(e);
                }
            };
            // no write to the disk for the many that are right already
            let itself = AtFlags::AT_SYMLINK_NOFOLLOW;
            let right = fstatat(&*folder, name.as_c_str(), itself).is_ok_and(|meta| {
                uid.is_none_or(|uid| uid.as_raw() == meta.st_uid)
                    && gid.is_none_or(|gid| gid.as_raw() == meta.st_gid)
            });
            if !right && let Err(e) = fchownat(&*folder, name.as_c_str(), uid, gid, itself) {
                note(e);
            }
            if matches!(kind, Some(nix::dir::Type::Directory) | None) {
                let flags = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
                match Dir::openat(&*folder, name.as_c_str(), flags, Mode::empty()) {
                    Ok(mut below) => walk(&mut below, uid, gid, first),
                    Err(nix::Error::ENOTDIR | nix::Error::ELOOP) => {} // of a kind the file system did not tell
                    Err(e) => note(e),
                }
            }
        }
    }
    let mut first = None;
    walk(
        folder,
        uid.map(Uid::from_raw),
        gid.map(Gid::from_raw),
        &mut first,
    );
    first.map_or(Ok(()), |e| Err(e.into()))
}

#[cfg(unix)]
pub(crate) fn is_root() -> bool {
    nix::unistd::geteuid().is_root()
}

#[cfg(unix)]
fn changes_plugins() -> bool {
    std::env::var("CHOWN_PLUGIN_PATH").map_or(true, |v| v == "1")
}

#[cfg(unix)]
fn user() -> io::Result<(Option<u32>, Option<u32>)> {
    let ids = crate::host_user::ids();
    let (uid, gid) = ids.ok_or_else(|| io::Error::other("the Steam user is unknown"))?;
    Ok((Some(uid), Some(gid)))
}

#[cfg(unix)]
fn set_mode(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};

    #[test]
    fn home_leads_to_the_plugins_but_is_never_trusted() {
        let base = std::env::temp_dir().join(format!("drl-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (home, plugins) = (base.join("homebrew"), base.join("real/plugins"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&plugins).unwrap();
        link_from_home(&home, &plugins);
        assert_eq!(fs::read_link(home.join("plugins")).unwrap(), plugins);
        link_from_home(&home, &plugins); // again: nothing to do
        // the user's own folder in its place stays as it is, and is not loaded
        fs::remove_file(home.join("plugins")).unwrap();
        fs::create_dir(home.join("plugins")).unwrap();
        link_from_home(&home, &plugins);
        assert!(fs::symlink_metadata(home.join("plugins")).unwrap().is_dir());
        let _ = fs::remove_dir_all(&base);
    }

    /// With `UNPRIVILEGED_USER`, the user the files go to (scripts/dev/check-rust.sh).
    #[test]
    #[ignore = "needs root"]
    fn files_get_their_owners_and_links_lead_nowhere() {
        assert!(is_root());
        let user = user().unwrap().0.unwrap();
        let home = std::env::temp_dir().join(format!("drl-owners-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let plugins = home.join("plugins");
        let outside = home.join("secret");
        let put = |path: &Path, mode: u32| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        put(&outside, 0o600);
        let state = |path: &Path| {
            let meta = fs::symlink_metadata(path).unwrap();
            (meta.uid(), meta.mode() & 0o777)
        };
        for (folder, flags) in [("plain", "[]"), ("rooted", r#"["root"]"#)] {
            let plugin = plugins.join(folder);
            put(&plugin.join("bin/tool"), 0o644);
            let json = plugin.join("plugin.json");
            fs::write(&json, format!(r#"{{"flags": {flags}}}"#)).unwrap();
            symlink(&outside, plugin.join("link")).unwrap();
            for path in [&plugin, &plugin.join("bin"), &json] {
                chown(path, Some(user), Some(user)).unwrap();
            }
        }
        // a link in the data folder, and one in place of it
        put(&home.join("data/plain/deep/file"), 0o644);
        symlink(&outside, home.join("data/plain/deep/link")).unwrap();
        symlink(home.join("card"), home.join("data/rooted")).unwrap();
        // links to folders of root's: outside, and a plugin's own
        let elsewhere = home.with_extension("elsewhere");
        put(&elsewhere.join("file"), 0o600);
        symlink(&elsewhere, home.join("logs-rooted")).unwrap();
        fs::create_dir_all(home.join("logs")).unwrap();
        fs::rename(home.join("logs-rooted"), home.join("logs/rooted")).unwrap();
        fs::create_dir_all(home.join("settings")).unwrap();
        symlink(plugins.join("rooted"), home.join("settings/plain")).unwrap();
        // a link to a missing folder where only root may make one, and one to someone else's folder
        symlink(elsewhere.join("made"), home.join("settings/rooted")).unwrap();
        let other = home.with_extension("other");
        fs::create_dir_all(&other).unwrap();
        chown(&other, Some(65534), Some(65534)).unwrap();
        symlink(&other, home.join("logs/plain")).unwrap();

        plugins_folder(&plugins).unwrap();
        prepare(&plugins, "plain", &home).unwrap();
        prepare(&plugins, "rooted", &home).unwrap();

        assert_eq!(state(&plugins), (0, 0o755));
        for path in ["file", "link"] {
            assert_eq!(state(&home.join("data/plain/deep").join(path)).0, user);
        }
        for (folder, owner) in [("plain", user), ("rooted", 0)] {
            let plugin = plugins.join(folder);
            assert_eq!(state(&plugin), (0, 0o755));
            assert_eq!(state(&plugin.join("plugin.json")), (0, 0o755));
            assert_eq!(state(&plugin.join("bin/tool")), (owner, 0o755));
            assert_eq!(state(&plugin.join("link")).0, owner);
        }
        // moving and removing in a shared folder: the loader's own and the user's elsewhere, never root's by a link
        let card = home.with_extension("card");
        fs::create_dir_all(&card).unwrap();
        chown(&card, Some(user), Some(user)).unwrap();
        let (open, sticky) = (home.with_extension("open"), home.with_extension("sticky"));
        for (dir, mode) in [(&open, 0o777), (&sticky, 0o1777)] {
            fs::create_dir_all(dir).unwrap();
            fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
        }
        for (to, allowed) in [
            (&card, true),
            (&open, true),
            (&sticky, false),
            (&elsewhere, false),
            (&plugins, false),
        ] {
            symlink(to, home.join("shared")).unwrap();
            let made = in_shared(&home, "shared", |dir| {
                crate::backup::write_new(dir, &["made"], "new", b"", 0o600)
            });
            assert_eq!(made.is_ok(), allowed, "{}", to.display());
            assert_eq!(to.join("made/new").exists(), allowed, "{}", to.display());
            fs::remove_file(home.join("shared")).unwrap();
        }
        in_shared(&home, "data", |dir| {
            fs::remove_dir_all(dir.join("plain/deep"))
        })
        .unwrap();
        assert!(!home.join("data/plain/deep").exists());
        for dir in [&card, &open, &sticky] {
            let _ = fs::remove_dir_all(dir);
        }
        // `data` on a drive that is not there: the plugin starts, and root makes nothing in its place
        fs::rename(home.join("data"), home.join("data-before")).unwrap();
        symlink(elsewhere.join("drive"), home.join("data")).unwrap();
        prepare(&plugins, "plain", &home).unwrap();
        assert!(!elsewhere.join("drive").exists());
        fs::remove_file(home.join("data")).unwrap();
        fs::rename(home.join("data-before"), home.join("data")).unwrap();
        assert_eq!(state(&outside), (0, 0o600));
        for path in ["data", "settings"] {
            assert_eq!(state(&home.join(path)).0, user, "{path}");
        }
        assert_eq!(state(&home.join("card")).0, user);
        assert_eq!(state(&elsewhere).0, 0);
        assert_eq!(state(&elsewhere.join("file")), (0, 0o600));
        assert!(!elsewhere.join("made").exists());
        assert_eq!(state(&other).0, 65534);
        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(&elsewhere);
        let _ = fs::remove_dir_all(&other);
    }
}
