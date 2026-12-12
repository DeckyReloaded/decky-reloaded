//! Suspend and resume, for plugins (docs/design/events.md). logind says when the device goes to sleep and wakes up;
//! a delay lock taken with `systemd-inhibit` gives the plugins up to `SUSPEND_WAIT` to get ready first. Both are
//! systemd's own programs, so nothing is added to the core for D-Bus.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::manager::Manager;

/// How long sleep waits for the plugins' `_drl_suspend` (owner's decision; logind allows 5 s).
const SUSPEND_WAIT: Duration = Duration::from_secs(3);
/// How long a plugin may take with `_drl_resume` before nobody waits for it any more.
const RESUME_WAIT: Duration = Duration::from_secs(30);
/// Only logind's own signal: another program cannot make plugins think the device sleeps.
const MATCH: &str = "type='signal',sender='org.freedesktop.login1',path='/org/freedesktop/login1',\
                     interface='org.freedesktop.login1.Manager',member='PrepareForSleep'";

/// Watches for as long as the core runs; starts again when `busctl` ends.
pub fn watch(manager: Manager) {
    tokio::spawn(async move {
        loop {
            let ended = follow(&manager).await;
            eprintln!(
                "core: no longer hears of suspend and resume ({ended:?}); trying again in 30 s"
            );
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

async fn follow(manager: &Manager) -> std::io::Result<()> {
    let mut monitor = Command::new("busctl")
        .args(["monitor", "--system", "--json=short", "--match", MATCH])
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let output = monitor
        .stdout
        .take()
        .ok_or(std::io::ErrorKind::BrokenPipe)?;
    let mut lines = BufReader::new(output).lines();
    let mut lock = hold();
    while let Some(line) = lines.next_line().await? {
        match sleeping(&line) {
            Some(true) => {
                manager.event("drl/suspend", json!([]));
                manager
                    .processes
                    .tell_all("suspend", json!([]), SUSPEND_WAIT)
                    .await;
                lock = None; // sleep may go on
            }
            Some(false) => {
                lock = lock.or_else(hold);
                manager.event("drl/resume", json!([]));
                let processes = manager.processes.clone();
                tokio::spawn(
                    async move { processes.tell_all("resume", json!([]), RESUME_WAIT).await },
                );
            }
            None => {}
        }
    }
    drop(lock);
    Err(std::io::ErrorKind::UnexpectedEof.into())
}

/// The delay lock: held while this process runs, let go when it is killed.
fn hold() -> Option<Child> {
    let lock = Command::new("systemd-inhibit")
        .args(["--what=sleep", "--mode=delay", "--who=DeckyReloaded"])
        .args(["--why=Plugins get ready for sleep", "sleep", "infinity"])
        .kill_on_drop(true)
        .spawn();
    lock.map_err(|e| eprintln!("core: cannot delay sleep for plugins: {e}"))
        .ok()
}

/// `PrepareForSleep(true)`: going to sleep, `false`: awake again; `None`: anything else.
fn sleeping(line: &str) -> Option<bool> {
    let signal: Value = serde_json::from_str(line).ok()?;
    if signal["member"] != "PrepareForSleep" {
        return None;
    }
    signal["payload"]["data"][0].as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_logind_as_busctl_writes_it() {
        let signal = |data: &str| {
            format!(
                r#"{{"type":"signal","sender":":1.2","path":"/org/freedesktop/login1","interface":"org.freedesktop.login1.Manager","member":"PrepareForSleep","payload":{{"type":"b","data":[{data}]}}}}"#
            )
        };
        assert_eq!(sleeping(&signal("true")), Some(true));
        assert_eq!(sleeping(&signal("false")), Some(false));
        assert_eq!(sleeping(&signal("1")), None);
        assert_eq!(
            sleeping(&signal("true").replace("PrepareForSleep", "Other")),
            None
        );
        assert_eq!(sleeping("Monitoring bus message stream."), None);
    }
}
