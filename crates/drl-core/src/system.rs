//! What the panel asks of the system: remote debugging, Steam's web helper, and Steam's debugger port
//! (`localplatformlinux.py`).

use tokio::process::Command;
use tokio::sync::Mutex;

/// Forwards Steam's debugger port to the network.
const REMOTE_DEBUGGER: &str = "steam-web-debug-portforward.service";
const SSH: &str = "sshd.service";

pub(crate) async fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program).args(args).output().await;
    let output = output.map_err(|e| format!("{program}: {e}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    let error = String::from_utf8_lossy(&output.stderr);
    Err(format!("{program} {}: {}", args.join(" "), error.trim()))
}

/// Without systemd the backend, which also knows OpenRC, does what needs a service.
pub(crate) fn has_systemd() -> bool {
    let manager = std::env::var("LINUX_SERVICE_MANAGER").ok().or_else(|| {
        let init = std::fs::canonicalize("/sbin/init").ok()?;
        Some(init.file_name()?.to_string_lossy().into_owned())
    });
    cfg!(target_os = "linux") && manager.is_some_and(|m| m == "systemd")
}

#[derive(Debug, PartialEq)]
pub(crate) enum Task {
    /// Until the next boot.
    Start(&'static str),
    Stop(&'static str),
    RestartWebhelper,
    CloseDebuggerPort,
}

impl Task {
    /// `None`: not one of these, or the backend's.
    pub(crate) fn of(route: &str) -> Option<Self> {
        Self::named(route).filter(|_| has_systemd())
    }

    fn named(route: &str) -> Option<Self> {
        Some(match route {
            "utilities/allow_remote_debugging" => Self::Start(REMOTE_DEBUGGER),
            "utilities/disallow_remote_debugging" => Self::Stop(REMOTE_DEBUGGER),
            // in Decky both start remote debugging instead (CONTRACT.md, Q12)
            "utilities/start_ssh" => Self::Start(SSH),
            "utilities/stop_ssh" => Self::Stop(SSH),
            "utilities/restart_webhelper" => Self::RestartWebhelper,
            "utilities/close_cef_socket" => Self::CloseDebuggerPort,
            _ => return None,
        })
    }

    /// The route's answer; a failure is only in the log, as in Decky.
    pub(crate) async fn run(self) -> serde_json::Value {
        let (done, answer) = match self {
            Self::Start(unit) => (service("start", unit, true).await, true.into()),
            Self::Stop(unit) => (service("stop", unit, false).await, true.into()),
            Self::RestartWebhelper => {
                let args = ["-s", "SIGTERM", "steamwebhelper"];
                (run("killall", &args).await.map(drop), ().into())
            }
            Self::CloseDebuggerPort => (close_debugger_port().await, ().into()),
        };
        if let Err(e) = done {
            eprintln!("core: {e}");
        }
        answer
    }
}

async fn service(verb: &str, unit: &str, unless_active: bool) -> Result<(), String> {
    let active = run("systemctl", &["is-active", unit]).await;
    if active.is_ok() == unless_active {
        return Ok(());
    }
    run("systemctl", &[verb, unit]).await.map(drop)
}

/// Steam does not close its debugger port when it restarts, so the next one could not open it: closes it from within
/// Steam's process.
async fn close_debugger_port() -> Result<(), String> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::const_new(());
    if std::env::var("USE_CEF_CLOSE_WORKAROUND").is_ok_and(|v| v != "1") {
        return Ok(());
    }
    let _one = ONE_AT_A_TIME.lock().await;
    #[cfg(unix)]
    if !nix::unistd::geteuid().is_root() {
        return Err("only root can close Steam's debugger port".into());
    }
    let open = run("lsof", &["-F", "-iTCP:8080", "-sTCP:LISTEN"]).await?;
    let (pid, fd) = listening(&open).ok_or("Steam does not listen on its debugger port")?;
    let close = format!("call (int)close({fd})");
    let args = ["--nx", "-p", pid, "--batch", "--eval-command", &close];
    run("gdb", &args).await?;
    eprintln!("core: Steam's debugger port closed");
    Ok(())
}

/// Process and file number of `steamwebhelper` in `lsof -F`: a line per field, which starts with the field's letter.
fn listening(lsof: &str) -> Option<(&str, &str)> {
    let (mut pid, mut command, mut fd) = (None, "", None);
    for line in lsof.lines() {
        let (Some(kind), Some(value)) = (line.get(..1), line.get(1..)) else {
            continue;
        };
        match kind {
            "p" => (pid, command, fd) = (Some(value), "", None),
            "c" => command = value,
            "f" => fd = Some(value),
            "T" if value == "ST=LISTEN" && command == "steamwebhelper" => {
                let number = |v: &&str| v.bytes().all(|b| b.is_ascii_digit());
                return pid.filter(number).zip(fd.filter(number));
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_is_not_remote_debugging() {
        let named = |name: &str| Task::named(&format!("utilities/{name}"));
        assert_eq!(named("start_ssh"), Some(Task::Start("sshd.service")));
        assert_eq!(named("stop_ssh"), Some(Task::Stop("sshd.service")));
        assert_eq!(
            named("allow_remote_debugging"),
            Some(Task::Start(REMOTE_DEBUGGER))
        );
        assert_eq!(named("http_request"), None);
    }

    #[test]
    fn finds_the_debugger_port_of_steam() {
        let other =
            "p12\ng12\nR1\ncnginx\nu0\nLroot\nf6\nau\ntIPv4\nPTCP\nn*:8080\nTST=LISTEN\nTQR=0\n";
        let steam = "p345\ng300\nR300\ncsteamwebhelper\nu1000\nLdeck\nf40\nau\nl \ntIPv4\nG0x2;0x0\nd123\no0t0\n\
            PTCP\nnlocalhost:8080\nTST=LISTEN\nTQR=0\nTQS=0\n";
        assert_eq!(listening(steam), Some(("345", "40")));
        assert_eq!(listening(&format!("{other}{steam}")), Some(("345", "40")));
        assert_eq!(listening(other), None);
        assert_eq!(listening(""), None);
    }
}
