//! `drl-core -- <backend command…>`: starts the Python backend on a free local port, serves
//! `SERVER_HOST:SERVER_PORT` (defaults 127.0.0.1:1337, like Decky) in front of it and stops it on SIGTERM.
//! When the backend exits on its own, the core exits with the same code so systemd restarts the service.

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

use tokio::process::{Child, Command};

/// Below the unit's TimeoutStopSec=15: systemd then kills only the core (KillMode=process), so the core must
/// stop the backend itself first.
const BACKEND_STOP_TIMEOUT: Duration = Duration::from_secs(12);

fn fail(msg: &str) -> ExitCode {
    eprintln!("core: {msg}");
    ExitCode::from(2)
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(("--", backend_cmd)) = args.split_first().map(|(a, rest)| (a.as_str(), rest)) else {
        return fail("usage: drl-core -- <backend command…>");
    };
    let Some((program, program_args)) = backend_cmd.split_first() else {
        return fail("usage: drl-core -- <backend command…>");
    };

    let host = std::env::var("SERVER_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port = match std::env::var("SERVER_PORT").map(|v| v.parse::<u16>()) {
        Err(_) => 1337,
        Ok(Ok(p)) => p,
        Ok(Err(_)) => return fail("SERVER_PORT is not a port"),
    };
    let public = format!("{host}:{port}");
    let listener = match tokio::net::TcpListener::bind(&public).await {
        Ok(l) => l,
        Err(e) => return fail(&format!("cannot listen on {public}: {e}")),
    };
    let backend = match free_local_port() {
        Ok(addr) => addr,
        Err(e) => return fail(&format!("no free local port for the backend: {e}")),
    };

    // The backend sees the same environment as under Decky, except its own port.
    let mut child = match Command::new(program)
        .args(program_args)
        .env("SERVER_HOST", "127.0.0.1")
        .env("SERVER_PORT", backend.port().to_string())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return fail(&format!("cannot start the backend {program}: {e}")),
    };
    eprintln!(
        "core: listening on {public}, backend {backend} (pid {:?})",
        child.id()
    );

    tokio::select! {
        res = drl_core::serve(listener, backend) => {
            stop(&mut child).await;
            fail(&format!("server stopped: {}", res.err().map_or_else(String::new, |e| e.to_string())))
        }
        status = child.wait() => {
            let code = status.ok().and_then(|s| s.code()).unwrap_or(1);
            eprintln!("core: backend exited with {code}");
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
        _ = shutdown_signal() => {
            stop(&mut child).await;
            ExitCode::SUCCESS
        }
    }
}

/// A port nobody listens on right now. shortcut: another process could take it before the backend binds it;
/// passing the bound socket to the backend instead needs backend changes, worth it once startup races show up.
fn free_local_port() -> std::io::Result<SocketAddr> {
    std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()
}

/// SIGTERM to the backend, then SIGKILL after the timeout.
async fn stop(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(pid as i32),
            nix::sys::signal::Signal::SIGTERM,
        );
    }
    #[cfg(not(unix))]
    let _ = child.start_kill();
    if tokio::time::timeout(BACKEND_STOP_TIMEOUT, child.wait())
        .await
        .is_err()
    {
        eprintln!("core: backend did not stop in {BACKEND_STOP_TIMEOUT:?}, killing it");
        let _ = child.kill().await;
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        let mut int = signal(SignalKind::interrupt()).expect("SIGINT handler");
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
