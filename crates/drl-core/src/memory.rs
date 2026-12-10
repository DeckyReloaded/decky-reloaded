//! Warns about plugins that take far too much memory (docs/design/plugin-host.md, "Memory warnings"). Nothing is stopped.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(5 * 60);
/// A plugin's own process takes 15 to 40 MiB.
const LIMIT: u64 = 1 << 30;

/// Which plugin processes were over the limit at the last look, and which were warned about.
#[derive(Default)]
struct Watch {
    over: HashSet<i64>,
    warned: HashSet<i64>,
}

impl Watch {
    /// The processes to warn about: over the limit twice in a row, and each only once.
    fn look(&mut self, used: &HashMap<i64, u64>) -> Vec<i64> {
        let over: HashSet<i64> = used
            .iter()
            .filter(|(_, bytes)| **bytes > LIMIT)
            .map(|(pid, _)| *pid)
            .collect();
        self.warned.retain(|pid| used.contains_key(pid));
        let new = over
            .intersection(&self.over)
            .filter(|pid| !self.warned.contains(pid))
            .copied()
            .collect::<Vec<_>>();
        self.warned.extend(&new);
        self.over = over;
        new
    }
}

/// Every plugin with the programs in its process group, for as long as the core runs.
pub async fn watch(manager: crate::manager::Manager) {
    let mut watch = Watch::default();
    loop {
        tokio::time::sleep(EVERY).await;
        let plugins = manager.running();
        let pids: Vec<i64> = plugins.values().copied().collect();
        let Ok(used) = tokio::task::spawn_blocking(move || used(&pids)).await else {
            continue;
        };
        let new = watch.look(&used);
        for (name, pid) in plugins.iter().filter(|(_, pid)| new.contains(pid)) {
            let bytes = used[pid];
            eprintln!(
                "core: plugin {name} takes {} MiB of memory, with the programs it started",
                bytes >> 20
            );
            manager.event("drl/plugin_memory", serde_json::json!([name, bytes]));
        }
    }
}

/// Bytes of memory and swap each process group holds that are not files.
fn used(groups: &[i64]) -> HashMap<i64, u64> {
    let mut used: HashMap<i64, u64> = groups.iter().map(|group| (*group, 0)).collect();
    for process in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let read = |file: &str| std::fs::read(process.path().join(file)).ok();
        let Some(stat) = read("stat") else { continue }; // not a process, or ended meanwhile
        let stat = String::from_utf8_lossy(&stat);
        // after the name, which may hold anything: state, parent, group
        let group = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(2)?.parse().ok());
        if let Some(sum) = group.and_then(|group: i64| used.get_mut(&group))
            && let Some(status) = read("status")
        {
            *sum += held(&String::from_utf8_lossy(&status));
        }
    }
    used
}

fn held(status: &str) -> u64 {
    let kib = |line: &str| line.split_whitespace().nth(1)?.parse::<u64>().ok();
    status
        .lines()
        .filter(|line| line.starts_with("RssAnon:") || line.starts_with("VmSwap:"))
        .filter_map(kib)
        .sum::<u64>()
        * 1024
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_once_and_only_when_it_lasts() {
        let mut watch = Watch::default();
        let mut look = |used: &[(i64, u64)]| {
            let mut new = watch.look(&used.iter().copied().collect());
            new.sort_unstable();
            new
        };
        let (much, little) = (LIMIT + 1, LIMIT);
        assert!(look(&[(1, much), (2, much), (3, little)]).is_empty());
        assert_eq!(look(&[(1, much), (2, little), (3, much)]), [1]);
        assert_eq!(look(&[(1, much), (2, much), (3, much)]), [3]);
        assert_eq!(look(&[(2, much), (3, much)]), [2]);
        assert!(look(&[(1, much), (2, much), (3, much)]).is_empty()); // 1: another process with that number
        assert_eq!(look(&[(1, much), (2, much), (3, much)]), [1]);
    }

    #[test]
    fn memory_and_swap_are_counted() {
        let status = "Name:\tVmSwap: x\nVmRSS:\t 900 kB\nRssAnon:\t 100 kB\nRssFile:\t 800 kB\nVmSwap:\t 20 kB\n";
        assert_eq!(held(status), 120 * 1024);
    }

    #[test]
    fn a_process_group_is_found() {
        let group = i64::from(nix::unistd::getpgrp().as_raw());
        let used = used(&[group, -5]);
        assert!(used[&group] > 100 * 1024, "{used:?}");
        assert_eq!(used[&-5], 0);
    }
}
