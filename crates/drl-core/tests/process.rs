//! The core as the Python host's parent: start, SIGTERM forwarding, exit codes. Linux only.
#![cfg(unix)]

use std::io::Write;
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The core binary next to this test (target/<profile>/drl-core); found at run time so the test can also run on
/// another machine than the one that built it.
fn core_bin() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.parent().unwrap().parent().unwrap().join("drl-core")
}

fn core() -> Command {
    let mut command = Command::new(core_bin());
    command.env(
        "PRIVILEGED_PATH",
        std::env::temp_dir().join("drl-core-nothing"),
    );
    command
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn wait_for(path: &std::path::Path) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if let Ok(s) = std::fs::read_to_string(path)
            && s.ends_with('\n')
        {
            return s;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("{} not written in 10 s", path.display());
}

#[test]
fn the_host_gets_its_socket_and_sigterm_is_forwarded() {
    let dir = std::env::temp_dir().join(format!("drl-core-proc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (started, stopped) = (dir.join("started"), dir.join("stopped"));
    let _ = std::fs::remove_file(&stopped);
    let script = format!(
        "trap 'echo term > {s}; exit 0' TERM; echo \"$DRL_HOST_SOCKET\" > {r}; while :; do sleep 0.05; done",
        s = stopped.display(),
        r = started.display()
    );
    let mut core = core()
        .args(["--", "sh", "-c", &script])
        .env("SERVER_PORT", free_port().to_string())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();

    let socket = wait_for(&started);
    assert!(std::path::Path::new(socket.trim()).exists(), "{socket}");

    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(core.id() as i32),
        nix::sys::signal::Signal::SIGTERM,
    )
    .unwrap();
    let status = core.wait().unwrap();
    assert_eq!(wait_for(&stopped), "term\n");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn a_stuck_host_is_killed_with_its_children() {
    // a host and a plugin, both deaf to SIGTERM (a busy loop)
    let dir = std::env::temp_dir().join(format!("drl-core-stuck-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let inner = dir.join("inner");
    let _ = std::fs::remove_file(&inner);
    let script = format!(
        "trap '' TERM; sh -c 'echo $$ > {i}; while :; do sleep 0.05; done' & wait",
        i = inner.display()
    );
    let mut core = core()
        .args(["--", "sh", "-c", &script])
        .env("SERVER_PORT", free_port().to_string())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let inner_pid = nix::unistd::Pid::from_raw(wait_for(&inner).trim().parse().unwrap());

    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(core.id() as i32),
        nix::sys::signal::Signal::SIGTERM,
    )
    .unwrap();
    assert_eq!(core.wait().unwrap().code(), Some(0));
    let end = Instant::now() + Duration::from_secs(5);
    while nix::sys::signal::kill(inner_pid, None).is_ok() {
        assert!(Instant::now() < end, "the host's child survived the core");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn processes_left_by_a_crashed_host_are_stopped() {
    // the host dies and leaves a plugin behind
    let dir = std::env::temp_dir().join(format!("drl-core-left-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let left = dir.join("left");
    let _ = std::fs::remove_file(&left);
    let script = format!(
        "sh -c 'echo $$ > {l}; while :; do sleep 0.05; done' & while [ ! -s {l} ]; do sleep 0.05; done; exit 3",
        l = left.display()
    );
    let status = core()
        .args(["--", "sh", "-c", &script])
        .env("SERVER_PORT", free_port().to_string())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(3));
    let pid = nix::unistd::Pid::from_raw(wait_for(&left).trim().parse().unwrap());
    let end = Instant::now() + Duration::from_secs(5);
    while nix::sys::signal::kill(pid, None).is_ok() {
        assert!(
            Instant::now() < end,
            "a process of the crashed host survived"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn plugins_end_with_a_crashed_host() {
    // the plugin's process leads a group of its own, the core knows it from the host
    let dir = std::env::temp_dir().join(format!("drl-core-plugin-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (started, go) = (dir.join("started"), dir.join("go"));
    let _ = std::fs::remove_file(&go);
    let script = format!(
        "echo \"$DRL_HOST_SOCKET\" > {s}; while [ ! -e {g} ]; do sleep 0.05; done; exit 3",
        s = started.display(),
        g = go.display()
    );
    let mut core = core()
        .args(["--", "sh", "-c", &script])
        .env("SERVER_PORT", free_port().to_string())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let socket = wait_for(&started);
    let mut host = UnixStream::connect(socket.trim()).unwrap();
    let mut plugin = Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    writeln!(
        host,
        r#"{{"type": "plugin_started", "name": "A", "pid": {}, "label": "A"}}"#,
        plugin.id()
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300)); // the core reads it
    std::fs::write(&go, "").unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(plugin.wait().unwrap().signal(), Some(15));
    assert_eq!(core.wait().unwrap().code(), Some(3));
}

#[test]
fn the_hosts_exit_code_becomes_the_cores() {
    let status = core()
        .args(["--", "sh", "-c", "exit 7"])
        .env("SERVER_PORT", free_port().to_string())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(7));
}

#[test]
fn without_a_packed_host_it_does_not_start() {
    let status = core().stderr(Stdio::null()).status().unwrap();
    assert_eq!(status.code(), Some(2));
}
