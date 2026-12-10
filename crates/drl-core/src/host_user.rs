//! The Steam user the loader works for, found the way the backend finds it (`localplatformlinux.py`:
//! `get_unprivileged_user`, `get_home_path`). `None` means the backend answers.

use std::path::{Path, PathBuf};

/// `UNPRIVILEGED_PATH`, else the parent of `PLUGIN_PATH`. The backend's last guesses (its own binary's folder,
/// `/home/deck/homebrew`) are left to it.
pub fn unprivileged_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("UNPRIVILEGED_PATH") {
        return Some(p.into());
    }
    let plugins = std::env::var("PLUGIN_PATH").ok()?;
    let plugins = plugins.strip_suffix('/').unwrap_or(&plugins);
    Some(Path::new(plugins).parent()?.to_path_buf())
}

/// `UNPRIVILEGED_USER`, else the user whose home holds the unprivileged path (longest home first), else `deck`.
pub fn name() -> Option<String> {
    if let Ok(user) = std::env::var("UNPRIVILEGED_USER") {
        return Some(user);
    }
    let dir = std::fs::canonicalize(unprivileged_path()?).ok()?;
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    Some(owner_of(&dir.to_string_lossy(), &passwd).unwrap_or_else(|| "deck".into()))
}

/// The passwd entry whose home is a string prefix of `dir`, longest home first, like the backend's
/// `sorted(pwd.getpwall(), reverse=True, key=len(pw_dir))` (a stable sort: equal lengths keep file order).
fn owner_of(dir: &str, passwd: &str) -> Option<String> {
    let mut entries: Vec<(String, String)> = passwd
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(':').collect();
            (f.len() >= 7).then(|| (f[0].to_owned(), f[5].to_owned()))
        })
        .collect();
    entries.sort_by_key(|(_, home)| std::cmp::Reverse(home.len()));
    entries.into_iter().find_map(|(user, home)| {
        let home = std::fs::canonicalize(&home).map_or(home, |p| p.to_string_lossy().into_owned());
        dir.starts_with(&home).then_some(user)
    })
}

/// The user's home from the user database.
#[cfg(unix)]
pub fn home(user: &str) -> Option<String> {
    let user = nix::unistd::User::from_name(user).ok()??;
    Some(user.dir.to_string_lossy().into_owned())
}

/// User and group id of the user the loader works for.
#[cfg(unix)]
pub fn ids() -> Option<(u32, u32)> {
    let user = nix::unistd::User::from_name(&name()?).ok()??;
    Some((user.uid.as_raw(), user.gid.as_raw()))
}

#[cfg(not(unix))]
pub fn home(_user: &str) -> Option<String> {
    None
}

#[cfg(all(test, unix))] // homes are resolved like real paths
mod tests {
    use super::*;

    #[test]
    fn longest_matching_home_wins_and_ties_keep_file_order() {
        let passwd = "root:x:0:0::/root:/bin/sh\n\
                      deck:x:1000:1000::/home/deck:/bin/bash\n\
                      other:x:1001:1001::/home/deck:/bin/bash\n\
                      nobody:x:65534:65534::/:/usr/bin/nologin\n\
                      broken line\n";
        assert_eq!(
            owner_of("/home/deck/homebrew", passwd).as_deref(),
            Some("deck")
        );
        assert_eq!(owner_of("/srv/x", passwd).as_deref(), Some("nobody"));
        assert_eq!(owner_of("/srv/x", "a:x:1:1::/home/a:/bin/sh\n"), None);
    }
}
