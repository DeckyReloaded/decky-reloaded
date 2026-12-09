//! The core as the backend's parent: start, SIGTERM forwarding, exit codes. Linux only.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The core binary next to this test (target/<profile>/drl-core); found at run time so the test can also run on
/// another machine than the one that built it.
fn core_bin() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.parent().unwrap().parent().unwrap().join("drl-core")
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
fn backend_gets_its_own_port_and_sigterm_is_forwarded() {
    let dir = std::env::temp_dir().join(format!("drl-core-proc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (started, stopped) = (dir.join("started"), dir.join("stopped"));
    let _ = std::fs::remove_file(&stopped);
    let script = format!(
        "trap 'echo term > {s}; exit 0' TERM; echo \"$SERVER_HOST:$SERVER_PORT\" > {r}; while :; do sleep 0.05; done",
        s = stopped.display(),
        r = started.display()
    );
    let public = free_port();
    let mut core = Command::new(core_bin())
        .args(["--", "sh", "-c", &script])
        .env("SERVER_PORT", public.to_string())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();

    let backend = wait_for(&started);
    assert!(backend.starts_with("127.0.0.1:"), "{backend}");
    assert_ne!(backend.trim(), format!("127.0.0.1:{public}"));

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
fn backend_exit_code_becomes_the_core_exit_code() {
    let status = Command::new(core_bin())
        .args(["--", "sh", "-c", "exit 7"])
        .env("SERVER_PORT", free_port().to_string())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(7));
}

#[test]
fn needs_a_backend_command() {
    let status = Command::new(core_bin())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(2));
}
