//! What to do when a plugin process ends (docs/design/plugin-host.md, "Supervisor policy").

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::sync::broadcast;

/// Unexpected exits counted for the limit.
pub const WINDOW: Duration = Duration::from_secs(10 * 60);
/// Waits before the 1st, 2nd and 3rd restart within the window; one more exit and the plugin stays stopped.
pub const DELAYS: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(10),
    Duration::from_secs(30),
];

#[derive(Debug, PartialEq)]
pub enum Decision {
    RestartAfter(Duration),
    GiveUp,
}

#[derive(Default)]
pub struct Supervisor {
    exits: HashMap<String, Vec<Instant>>,
}

impl Supervisor {
    /// `None` for an expected exit (stop, reload, uninstall): nothing to do.
    pub fn on_exit(&mut self, name: &str, expected: bool, now: Instant) -> Option<Decision> {
        if expected {
            return None;
        }
        let exits = self.exits.entry(name.to_owned()).or_default();
        exits.retain(|t| now.duration_since(*t) < WINDOW);
        exits.push(now);
        Some(match DELAYS.get(exits.len() - 1) {
            Some(delay) => Decision::RestartAfter(*delay),
            None => Decision::GiveUp,
        })
    }

    /// How often the plugin crashed within the window.
    pub fn crashes(&self, name: &str) -> usize {
        self.exits.get(name).map_or(0, Vec::len)
    }

    /// The user reloaded the plugin or turned it back on: count from zero.
    pub fn forget(&mut self, name: &str) {
        self.exits.remove(name);
    }
}

/// What the panel shows for plugins that are not running normally (`drl/plugin_states`, event
/// `drl/plugin_state`). A running plugin has no entry.
#[derive(Clone)]
pub struct PluginStates {
    states: Arc<Mutex<BTreeMap<String, Value>>>,
    events: broadcast::Sender<String>,
}

impl Default for PluginStates {
    fn default() -> Self {
        Self {
            states: Arc::default(),
            events: broadcast::channel(64).0,
        }
    }
}

impl PluginStates {
    pub fn restarting(&self, name: &str, delay: Duration) {
        let at = (SystemTime::now() + delay)
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        self.set(name, Some(json!({"state": "restarting", "at": at})));
    }

    pub fn stopped(&self, name: &str, crashes: usize) {
        self.set(name, Some(json!({"state": "stopped", "crashes": crashes})));
    }

    /// Its backend starts at the first call.
    pub fn waiting(&self, name: &str) {
        self.set(name, Some(json!({"state": "waiting"})));
    }

    pub fn running(&self, name: &str) {
        self.set(name, None);
    }

    /// `{name: state}` for every plugin that is not running normally.
    pub fn all(&self) -> Value {
        let states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        json!(*states)
    }

    /// The protocol's EVENT messages for the frontend, one per change.
    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.events.subscribe()
    }

    fn set(&self, name: &str, state: Option<Value>) {
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        let changed = match &state {
            Some(s) => states.insert(name.to_owned(), s.clone()).as_ref() != Some(s),
            None => states.remove(name).is_some(),
        };
        if changed {
            let event = json!({"type": 5, "event": "drl/plugin_state", "args": [name, state]});
            let _ = self.events.send(event.to_string()); // nobody listening: no panel open
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_and_their_events() {
        let p = PluginStates::default();
        let mut events = p.subscribe();
        p.running("A"); // already running: no event
        p.stopped("A", 4);
        p.stopped("A", 4); // no change: no event
        p.restarting("B", Duration::from_secs(10));
        assert_eq!(p.all()["A"], json!({"state": "stopped", "crashes": 4}));
        assert_eq!(p.all()["B"]["state"], "restarting");
        p.running("A");
        assert!(p.all().get("A").is_none());
        let got: Vec<Value> = std::iter::from_fn(|| events.try_recv().ok())
            .map(|e| serde_json::from_str(&e).unwrap())
            .collect();
        assert_eq!(got.len(), 3);
        assert_eq!(
            got[0],
            json!({"type": 5, "event": "drl/plugin_state", "args": ["A", {"state": "stopped", "crashes": 4}]})
        );
        assert_eq!(
            got[2],
            json!({"type": 5, "event": "drl/plugin_state", "args": ["A", null]})
        );
    }

    #[test]
    fn restarts_three_times_then_gives_up() {
        let mut s = Supervisor::default();
        let t = Instant::now();
        assert_eq!(
            s.on_exit("A", false, t),
            Some(Decision::RestartAfter(DELAYS[0]))
        );
        assert_eq!(
            s.on_exit("A", false, t),
            Some(Decision::RestartAfter(DELAYS[1]))
        );
        assert_eq!(
            s.on_exit("A", false, t),
            Some(Decision::RestartAfter(DELAYS[2]))
        );
        assert_eq!(s.on_exit("A", false, t), Some(Decision::GiveUp));
        // other plugins have their own count
        assert_eq!(
            s.on_exit("B", false, t),
            Some(Decision::RestartAfter(DELAYS[0]))
        );
    }

    #[test]
    fn expected_exits_and_old_crashes_do_not_count() {
        let mut s = Supervisor::default();
        let t = Instant::now();
        assert_eq!(s.on_exit("A", true, t), None);
        s.on_exit("A", false, t);
        s.on_exit("A", false, t);
        s.on_exit("A", false, t);
        let later = t + WINDOW;
        assert_eq!(
            s.on_exit("A", false, later),
            Some(Decision::RestartAfter(DELAYS[0]))
        );
        s.forget("A");
        assert_eq!(
            s.on_exit("A", false, later),
            Some(Decision::RestartAfter(DELAYS[0]))
        );
    }
}
