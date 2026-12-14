//! Safe mode (docs/design/plugin-host.md): after three failures in a row the loader runs with all plugins held back, until
//! the user turns them on again. This module remembers it; `manager.rs` starts and ends the plugins.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::plugins::lock;

/// The plugins held back and why, for as long as there are any.
const HELD: &str = ".safe-mode";
/// How many starts in a row have not worked yet.
const STARTS: &str = ".starts";
const FAILURES: u32 = 3;

#[derive(Clone, Default)]
pub struct SafeMode(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    /// Where the loader is installed; `None`: it is not, and there is no safe mode.
    dir: Option<PathBuf>,
    on_trial: bool,
    mode: Option<Mode>,
    /// The loader failed to start too often, so this time every plugin is held back.
    hold_all: bool,
    /// Steam's window closed soon after the last time: the panel loads the plugins one by one and says which.
    careful: bool,
    loading: Option<String>,
}

struct Mode {
    /// Why: `steam` or `loader` failed, or the `user` turned it on (the rescue page).
    reason: String,
    /// The plugin that was loading then, if known.
    plugin: Option<String>,
    held: Vec<String>,
}

impl State {
    fn save(&self) {
        let Some(dir) = &self.dir else { return };
        let file = dir.join(HELD);
        let done = match &self.mode {
            Some(mode) => {
                let text = json!({"reason": mode.reason, "plugin": mode.plugin, "held": mode.held});
                fs::write(&file, text.to_string())
            }
            None if file.exists() => fs::remove_file(&file),
            None => Ok(()),
        };
        if let Err(e) = done {
            eprintln!("core: cannot write {}: {e}", file.display());
        }
    }

    fn hold(&mut self, reason: &str, plugins: Vec<String>) {
        let mut held = self.mode.take().map_or_else(Vec::new, |mode| mode.held);
        held.extend(plugins);
        self.mode = Some(Mode {
            reason: reason.into(),
            plugin: self.loading.take(),
            held,
        });
        self.save();
    }
}

impl SafeMode {
    /// Makes safe mode possible, and goes on with the one from before. `on_trial`: a new version that fails is replaced by
    /// the one before, so its starts are not counted.
    pub fn allow(&self, dir: PathBuf, on_trial: bool) {
        let saved = fs::read(dir.join(HELD)).ok();
        let saved: Option<Value> = saved.and_then(|text| serde_json::from_slice(&text).ok());
        let mut state = lock(&self.0);
        state.dir = Some(dir);
        state.on_trial = on_trial;
        state.mode = saved.and_then(|saved| {
            let names = saved["held"].as_array()?.iter();
            let text = |v: &Value| v.as_str().map(str::to_owned);
            Some(Mode {
                reason: text(&saved["reason"])?,
                plugin: text(&saved["plugin"]),
                held: names.filter_map(text).collect(),
            })
        });
    }

    /// The loader starts; unless `starts_well` is called, that counts as a failure.
    pub fn count_start(&self) {
        let mut state = lock(&self.0);
        let Some(file) = state.dir.as_ref().map(|dir| dir.join(STARTS)) else {
            return;
        };
        if state.on_trial {
            return;
        }
        let failed = fs::read_to_string(&file).map_or(0, |n| n.trim().parse().unwrap_or(0));
        state.hold_all = failed >= FAILURES;
        if let Err(e) = fs::write(&file, (failed.saturating_add(1)).to_string()) {
            eprintln!("core: cannot write {}: {e}", file.display());
        }
    }

    /// The loader works, or was asked to stop.
    pub fn starts_well(&self) {
        if let Some(dir) = &lock(&self.0).dir {
            let _ = fs::remove_file(dir.join(STARTS)); // not there: fine too
        }
    }

    /// Before the first plugin starts; `enabled`: those that would.
    pub(crate) fn plugins_found(&self, enabled: Vec<String>) {
        let mut state = lock(&self.0);
        if state.hold_all && !enabled.is_empty() {
            eprintln!(
                "core: the loader failed {FAILURES} times in a row, starting without plugins"
            );
            state.hold("loader", enabled);
        }
    }

    /// Holds `running` back for `reason`; `false`: there is nothing to hold back, or no safe mode.
    pub(crate) fn hold(&self, reason: &str, running: &[String]) -> bool {
        let mut state = lock(&self.0);
        if state.dir.is_none() || running.is_empty() {
            return false;
        }
        state.hold(reason, running.to_vec());
        true
    }

    pub(crate) fn holds(&self, plugin: &str) -> bool {
        let state = lock(&self.0);
        let mode = state.mode.as_ref();
        mode.is_some_and(|mode| mode.held.iter().any(|held| held == plugin))
    }

    /// Lets one plugin go; `true`: it was the last, safe mode is over.
    pub(crate) fn release(&self, plugin: &str) -> bool {
        let mut state = lock(&self.0);
        let Some(mode) = &mut state.mode else {
            return false;
        };
        let before = mode.held.len();
        mode.held.retain(|held| held != plugin);
        let (changed, over) = (mode.held.len() < before, mode.held.is_empty());
        if over {
            state.mode = None;
        }
        if changed {
            state.save();
        }
        changed && over
    }

    /// Ends safe mode; the plugins it held back.
    pub(crate) fn release_all(&self) -> Vec<String> {
        let mut state = lock(&self.0);
        let held = state.mode.take().map_or_else(Vec::new, |mode| mode.held);
        state.save();
        held
    }

    /// For the panel; null: no safe mode.
    pub(crate) fn value(&self) -> Value {
        let state = lock(&self.0);
        state.mode.as_ref().map_or(
            Value::Null,
            |mode| json!({"reason": mode.reason, "plugin": mode.plugin}),
        )
    }

    pub(crate) fn careful(&self) -> bool {
        lock(&self.0).careful
    }

    pub(crate) fn set_careful(&self, careful: bool) {
        lock(&self.0).careful = careful;
    }

    /// What the panel loads now.
    pub(crate) fn set_loading(&self, plugin: Option<&str>) {
        lock(&self.0).loading = plugin.map(str::to_owned);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drl-safe-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn start(dir: &std::path::Path) -> SafeMode {
        let safe = SafeMode::default();
        safe.allow(dir.into(), false);
        safe.count_start();
        let off = |name: &&str| !safe.holds(name);
        let enabled = ["A", "B"].iter().copied().filter(|name| off(name));
        safe.plugins_found(enabled.map(str::to_owned).collect());
        safe
    }

    #[test]
    fn the_fourth_start_after_three_failures_holds_the_plugins_back() {
        let dir = dir("starts");
        for _ in 0..3 {
            assert!(!start(&dir).holds("A"));
        }
        let safe = start(&dir);
        assert!(safe.holds("A") && safe.holds("B"));
        assert_eq!(safe.value(), json!({"reason": "loader", "plugin": null}));
        safe.starts_well();
        // until the user says otherwise, also after it works
        let safe = start(&dir);
        safe.starts_well();
        assert!(safe.holds("A"));
        assert_eq!(safe.release_all(), ["A", "B"]);
        let safe = start(&dir);
        assert!(!safe.holds("A") && safe.value().is_null());
    }

    #[test]
    fn plugins_are_let_go_one_by_one() {
        let dir = dir("one");
        let safe = start(&dir);
        safe.set_loading(Some("B"));
        assert!(!safe.hold("steam", &[]));
        assert!(safe.hold("steam", &["A".into(), "B".into()]));
        assert_eq!(safe.value(), json!({"reason": "steam", "plugin": "B"}));
        assert!(!safe.release("A") && !safe.release("other"));
        let safe = start(&dir);
        assert!(!safe.holds("A") && safe.holds("B"));
        // it fails again with A on
        assert!(safe.hold("steam", &["A".into()]));
        assert!(safe.holds("A") && safe.holds("B"));
        assert!(!safe.release("A") && safe.release("B"));
        assert!(start(&dir).value().is_null());
    }

    #[test]
    fn a_new_version_on_trial_is_not_counted() {
        let dir = dir("trial");
        let safe = SafeMode::default();
        safe.allow(dir.clone(), true);
        (0..5).for_each(|_| safe.count_start());
        assert!(safe.hold("steam", &["A".into()]));
        assert!(!dir.join(STARTS).exists());
        assert!(start(&dir).holds("A"));
    }

    #[test]
    fn without_an_installed_loader_there_is_none() {
        let safe = SafeMode::default();
        safe.count_start();
        assert!(!safe.hold("steam", &["A".into()]));
        assert!(safe.value().is_null());
    }
}
