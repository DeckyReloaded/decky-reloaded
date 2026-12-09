//! What to do when a plugin process ends (docs/design/plugin-host.md, "Supervisor policy").

use std::collections::HashMap;
use std::time::{Duration, Instant};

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

    /// The user reloaded the plugin or turned it back on: count from zero.
    pub fn forget(&mut self, name: &str) {
        self.exits.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
