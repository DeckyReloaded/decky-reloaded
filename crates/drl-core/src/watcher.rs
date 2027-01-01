//! Notices plugins that are copied into the plugins folder or changed there (`FileChangeHandler` in Decky's `loader.py`).
//! Only the files that make a plugin: `plugin.json`, `main.py` and `dist/index.js`. And a plugin's folder taken away.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify, WatchDescriptor};
use tokio::sync::mpsc::UnboundedSender;

/// Sends the name of a plugin's folder whenever one of its files may have changed, until `changed` is closed.
pub(crate) fn start(plugins: &Path, changed: UnboundedSender<String>) -> nix::Result<()> {
    let mut watcher = Watcher {
        inotify: Inotify::init(InitFlags::IN_CLOEXEC)?,
        plugins: plugins.to_owned(),
        places: HashMap::new(),
    };
    watcher.add(Place::All)?;
    for entry in std::fs::read_dir(plugins).into_iter().flatten().flatten() {
        watcher.add_plugin(&entry.file_name());
    }
    std::thread::spawn(move || {
        while let Ok(folders) = watcher.changes() {
            for folder in folders {
                if changed.send(folder).is_err() {
                    return;
                }
            }
        }
        eprintln!("core: changes of plugin files are no longer noticed");
    });
    Ok(())
}

/// A watched folder.
#[derive(Clone)]
enum Place {
    /// The folder of all plugins.
    All,
    Plugin(OsString),
    Dist(OsString),
}

struct Watcher {
    inotify: Inotify,
    plugins: PathBuf,
    places: HashMap<WatchDescriptor, Place>,
}

impl Watcher {
    fn path(&self, place: &Place) -> PathBuf {
        match place {
            Place::All => self.plugins.clone(),
            Place::Plugin(folder) => self.plugins.join(folder),
            Place::Dist(folder) => self.plugins.join(folder).join("dist"),
        }
    }

    fn add(&mut self, place: Place) -> nix::Result<()> {
        let events = AddWatchFlags::IN_CREATE
            | AddWatchFlags::IN_CLOSE_WRITE
            | AddWatchFlags::IN_MOVED_TO
            | AddWatchFlags::IN_MOVED_FROM
            | AddWatchFlags::IN_DELETE
            | AddWatchFlags::IN_ONLYDIR;
        let watch = self.inotify.add_watch(&self.path(&place), events)?;
        self.places.insert(watch, place);
        Ok(())
    }

    /// Whatever cannot be watched, a file for one, is no plugin.
    fn add_plugin(&mut self, folder: &OsStr) {
        if self.add(Place::Plugin(folder.to_owned())).is_ok() {
            let _ = self.add(Place::Dist(folder.to_owned()));
        }
    }

    /// Waits for changes.
    fn changes(&mut self) -> nix::Result<Vec<String>> {
        let mut folders = vec![];
        for event in self.inotify.read_events()? {
            if event.mask.contains(AddWatchFlags::IN_IGNORED) {
                self.places.remove(&event.wd); // the folder is gone
                continue;
            }
            let (Some(place), Some(name)) = (self.places.get(&event.wd).cloned(), event.name)
            else {
                continue;
            };
            let gone = AddWatchFlags::IN_DELETE | AddWatchFlags::IN_MOVED_FROM;
            if event.mask.intersects(gone) {
                // inside a plugin, files come and go while it is updated
                if matches!(place, Place::All) {
                    folders.extend(name.into_string());
                }
                continue;
            }
            let folder = match place {
                // the files in a new folder may be there already
                Place::All => {
                    self.add_plugin(&name);
                    name
                }
                Place::Plugin(folder) if name == "dist" => {
                    let _ = self.add(Place::Dist(folder.clone()));
                    folder
                }
                Place::Plugin(folder) if name == "main.py" || name == "plugin.json" => folder,
                Place::Dist(folder) if name == "index.js" => folder,
                _ => continue,
            };
            folders.extend(folder.into_string()); // not UTF-8: such a plugin is never loaded
        }
        Ok(folders)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;

    #[tokio::test]
    async fn sees_new_and_changed_plugins() {
        let dir = std::env::temp_dir().join(format!("drl-watcher-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let plugins = dir.join("plugins");
        fs::create_dir_all(plugins.join("old/dist")).unwrap();
        fs::create_dir_all(dir.join("moved/dist")).unwrap();
        let (send, mut changed) = tokio::sync::mpsc::unbounded_channel();
        start(&plugins, send).unwrap();
        let mut seen = async || {
            let mut folders = std::collections::BTreeSet::new();
            while let Ok(Some(folder)) =
                tokio::time::timeout(Duration::from_millis(300), changed.recv()).await
            {
                folders.insert(folder);
            }
            folders.into_iter().collect::<Vec<_>>().join(" ")
        };
        fs::write(plugins.join("old/readme.md"), "").unwrap();
        fs::write(plugins.join("old/dist/index.js.map"), "").unwrap();
        assert_eq!(seen().await, "");
        fs::write(plugins.join("old/main.py"), "").unwrap();
        assert_eq!(seen().await, "old");
        fs::write(plugins.join("old/dist/index.js"), "").unwrap();
        assert_eq!(seen().await, "old");
        // replaced in one step, as editors and rsync do
        fs::write(dir.join("new.py"), "").unwrap();
        fs::rename(dir.join("new.py"), plugins.join("old/main.py")).unwrap();
        assert_eq!(seen().await, "old");
        // a whole folder moved in, and one built again
        fs::rename(dir.join("moved"), plugins.join("moved")).unwrap();
        assert_eq!(seen().await, "moved");
        fs::remove_dir_all(plugins.join("moved/dist")).unwrap();
        assert_eq!(seen().await, "");
        fs::create_dir(plugins.join("moved/dist")).unwrap();
        assert_eq!(seen().await, "moved");
        fs::write(plugins.join("moved/dist/index.js"), "").unwrap();
        assert_eq!(seen().await, "moved");
        // a plugin taken away, moved out or deleted
        fs::rename(plugins.join("moved"), dir.join("moved")).unwrap();
        assert_eq!(seen().await, "moved");
        fs::remove_dir_all(plugins.join("old")).unwrap();
        assert_eq!(seen().await, "old");
        let _ = fs::remove_dir_all(&dir);
    }
}
