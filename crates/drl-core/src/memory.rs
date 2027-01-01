//! Warns about plugins that take far too much memory (docs/design/plugin-host.md, "Memory warnings"), nothing is stopped;
//! and says what everything takes (docs/design/panel.md, "Usage").

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::{Value, json};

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
            manager.event("drl/plugin_memory", json!([name, bytes]));
        }
    }
}

/// Bytes of memory and swap each process group holds that are not files.
fn used(groups: &[i64]) -> HashMap<i64, u64> {
    let mut used: HashMap<i64, u64> = groups.iter().map(|group| (*group, 0)).collect();
    for (pid, process) in processes() {
        if let Some(sum) = used.get_mut(&process.group)
            && let Some(status) = read(pid, "status")
        {
            *sum += held(&status);
        }
    }
    used
}

struct Process {
    parent: i64,
    group: i64,
    /// CPU time it has used, with that of the programs it waited for, in ticks of 1/100 s.
    cpu: u64,
}

fn read(pid: i64, file: &str) -> Option<String> {
    let text = std::fs::read(format!("/proc/{pid}/{file}")).ok()?; // gone when it ended meanwhile
    Some(String::from_utf8_lossy(&text).into_owned())
}

fn processes() -> HashMap<i64, Process> {
    let entries = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let pids = entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
    pids.filter_map(|pid| Some((pid, process(&read(pid, "stat")?)?)))
        .collect()
}

fn process(stat: &str) -> Option<Process> {
    // after the name, which may hold anything: state, parent, group
    let mut rest = stat.rsplit_once(')')?.1.split_whitespace().skip(1);
    Some(Process {
        parent: rest.next()?.parse().ok()?,
        group: rest.next()?.parse().ok()?,
        // utime, stime, cutime and cstime are fields 14 to 17
        cpu: rest
            .skip(8)
            .take(4)
            .filter_map(|n| n.parse::<u64>().ok())
            .sum(),
    })
}

/// Bytes of memory the loader takes with all plugins, and each of `plugins` (name and process) with the programs it
/// started. What processes share counts once. `cpu`: the CPU time each of `plugins` has used so far (`Process::cpu`).
pub fn usage(plugins: &HashMap<String, i64>) -> Value {
    let all = processes();
    let leaders: HashSet<i64> = plugins.values().copied().collect();
    let mut total = 0;
    let mut used: HashMap<i64, u64> = HashMap::new();
    let mut cpu: HashMap<i64, u64> = HashMap::new();
    for (pid, process) in &all {
        let Some(owner) = owner(*pid, &all, &leaders, std::process::id().into()) else {
            continue;
        };
        let bytes = read(*pid, "smaps_rollup").map_or(0, |text| kib(&text, &["Pss:"]));
        total += bytes;
        *used.entry(owner).or_default() += bytes;
        *cpu.entry(owner).or_default() += process.cpu;
    }
    let by_name = |values: &HashMap<i64, u64>| -> serde_json::Map<String, Value> {
        plugins
            .iter()
            .filter_map(|(name, pid)| Some((name.clone(), (*values.get(pid)?).into())))
            .collect()
    };
    json!({"total": total, "plugins": by_name(&used), "cpu": by_name(&cpu)})
}

/// The plugin a process belongs to, else `core` when it comes from there, else `None`. A program with a group of its own
/// is found by what started it.
fn owner(
    mut pid: i64,
    all: &HashMap<i64, Process>,
    leaders: &HashSet<i64>,
    core: i64,
) -> Option<i64> {
    // the numbers were not all read at the same moment, so they might even lead in a circle
    for _ in 0..64 {
        let process = all.get(&pid)?;
        if leaders.contains(&process.group) {
            return Some(process.group);
        }
        if pid == core {
            return Some(core);
        }
        pid = process.parent;
    }
    None
}

fn held(status: &str) -> u64 {
    kib(status, &["RssAnon:", "VmSwap:"])
}

/// The sum of these lines of a file with sizes in kB, in bytes.
fn kib(text: &str, lines: &[&str]) -> u64 {
    let size = |line: &str| line.split_whitespace().nth(1)?.parse::<u64>().ok();
    text.lines()
        .filter(|line| lines.iter().any(|start| line.starts_with(start)))
        .filter_map(size)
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
    fn a_program_belongs_to_the_plugin_that_started_it() {
        let process = |parent, group| Process {
            parent,
            group,
            cpu: 0,
        };
        // 1 core, 2 host, 3 and 4 plugins, 5 a program of 3 in a group of its own with 6 below it, 7 left by 4, 8 a stranger
        let all = HashMap::from([
            (1, process(0, 1)),
            (2, process(1, 2)),
            (3, process(2, 3)),
            (4, process(2, 4)),
            (5, process(3, 5)),
            (6, process(5, 5)),
            (7, process(0, 4)),
            (8, process(0, 8)),
            (9, process(9, 9)),
        ]);
        let leaders = HashSet::from([3, 4]);
        let owners = [1, 2, 3, 4, 5, 6, 7, 8, 9].map(|pid| owner(pid, &all, &leaders, 1));
        let (core, a, b) = (Some(1), Some(3), Some(4));
        assert_eq!(owners, [core, core, a, b, a, a, b, None, None]);
    }

    #[test]
    fn the_name_of_a_process_may_hold_anything() {
        let found = process("12 (a) b (c) S 7 9 9 0 -1").unwrap();
        assert_eq!((found.parent, found.group), (7, 9));
        assert!(process("12 (a").is_none());
        let busy = process("12 (a) S 7 9 9 0 -1 0 0 0 0 0 30 12 3 1 20").unwrap();
        assert_eq!(busy.cpu, 46);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_this_process_takes_is_counted() {
        let usage = usage(&HashMap::from([("Gone".to_owned(), -5)]));
        assert!(usage["total"].as_u64().unwrap() > 100 * 1024, "{usage}");
        assert_eq!(usage["plugins"], json!({}));
    }

    #[test]
    fn a_process_group_is_found() {
        let group = i64::from(nix::unistd::getpgrp().as_raw());
        let used = used(&[group, -5]);
        assert!(used[&group] > 100 * 1024, "{used:?}");
        assert_eq!(used[&-5], 0);
    }
}
