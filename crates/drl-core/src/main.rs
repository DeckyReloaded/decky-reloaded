//! `drl-core`: starts the Python host next to it (scripts/pack.sh), or `drl-core -- <command…>` that one or Decky's backend,
//! serves `SERVER_HOST:SERVER_PORT` (defaults 127.0.0.1:1337, like Decky) and stops it on SIGTERM.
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
    if let Some((first, args)) = args.split_first()
        && first == "--watch-update"
    {
        return match drl_core::updater::watch(args).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        };
    }
    if !drl_core::net::cpu_supported() {
        return fail("this CPU is too old: DeckyReloaded needs one with AVX2 and ADX");
    }
    let packed;
    let backend_cmd = match args.split_first().map(|(a, rest)| (a.as_str(), rest)) {
        Some(("--", command)) => command,
        None => {
            packed = match packed_host() {
                Ok(command) => command,
                Err(e) => return fail(&format!("cannot find the Python host: {e}")),
            };
            &packed
        }
        _ => return fail("usage: drl-core [-- <backend command…>]"),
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

    let place = drl_core::updater::Place::from_env(&public);
    let routes = drl_core::routes::Routes::from_env().with_updates(place);
    routes.check_for_updates_regularly();
    routes.steam().keep_panel(backend);
    // The backend sees the same environment as under Decky, except its own port (and the core channel, which it
    // takes out before plugins start).
    let mut cmd = Command::new(program);
    cmd.args(program_args)
        .env("SERVER_HOST", "127.0.0.1")
        .env("SERVER_PORT", backend.port().to_string())
        .kill_on_drop(true);
    #[cfg(unix)]
    let channel_dir = match drl_core::host::socket_dir() {
        Ok(dir) => dir,
        Err(e) => return fail(&format!("no folder for the backend channel: {e}")),
    };
    #[cfg(unix)]
    match drl_core::host::bind(&channel_dir) {
        Ok((listener, path)) => {
            cmd.env("DRL_HOST_SOCKET", path);
            tokio::spawn(drl_core::host::serve(listener, routes.manager()));
        }
        Err(e) => return fail(&format!("cannot open the backend channel: {e}")),
    }
    // Its own process group: the packaged backend is a launcher with Python as its child, so killing only the
    // launcher would leave a stuck Python running after the service stops.
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(&format!("cannot start the backend {program}: {e}")),
    };
    eprintln!(
        "core: listening on {public}, backend {backend} (pid {:?})",
        child.id()
    );
    #[cfg(unix)]
    let backend_pid = child.id().map(|id| nix::unistd::Pid::from_raw(id as i32));

    let code = tokio::select! {
        res = drl_core::serve_with(listener, backend, routes) => {
            stop(&mut child).await;
            fail(&format!("server stopped: {}", res.err().map_or_else(String::new, |e| e.to_string())))
        }
        status = child.wait() => {
            let code = status.ok().and_then(|s| s.code()).unwrap_or(1);
            eprintln!("core: backend exited with {code}");
            // Its plugin processes would outlive it and run twice after systemd restarts the service.
            #[cfg(unix)]
            if let Some(pid) = backend_pid {
                end_group(pid).await;
            }
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
        _ = shutdown_signal() => {
            stop(&mut child).await;
            ExitCode::SUCCESS
        }
    };
    #[cfg(unix)]
    if std::env::var_os("RUNTIME_DIRECTORY").is_none() {
        let _ = std::fs::remove_dir_all(&channel_dir);
    }
    code
}

/// What the program is packed with: its own code, and the name of its Python. As PyInstaller in Decky, that one ignores
/// Python's environment variables and the user's packages, and writes no `.pyc` files.
fn packed_host() -> std::io::Result<Vec<String>> {
    let app = std::env::current_exe()?; // /proc's answer: where `app` leads to
    let app = app.parent().unwrap_or(&app);
    let python = std::fs::read_to_string(app.join("python"))?;
    let python = std::path::Path::new(drl_core::updater::PYTHONS).join(python.trim());
    let host = app.join("backend/host.py");
    Ok(vec![
        python.join("bin/python3.14").to_string_lossy().into_owned(),
        "-BEs".into(),
        host.to_string_lossy().into_owned(),
    ])
}

/// A port nobody listens on right now. shortcut: another process could take it before the backend binds it;
/// passing the bound socket to the backend instead needs backend changes, worth it once startup races show up.
fn free_local_port() -> std::io::Result<SocketAddr> {
    std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()
}

/// SIGTERM to the backend, then SIGKILL to its whole process group after the timeout.
async fn stop(child: &mut Child) {
    #[cfg(unix)]
    let pid = child.id().map(|id| nix::unistd::Pid::from_raw(id as i32));
    #[cfg(unix)]
    if let Some(pid) = pid {
        let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM);
    }
    #[cfg(not(unix))]
    let _ = child.start_kill();
    if tokio::time::timeout(BACKEND_STOP_TIMEOUT, child.wait())
        .await
        .is_err()
    {
        eprintln!("core: backend did not stop in {BACKEND_STOP_TIMEOUT:?}, killing it");
        #[cfg(unix)]
        if let Some(pid) = pid {
            let _ = nix::sys::signal::killpg(pid, nix::sys::signal::Signal::SIGKILL);
        }
        let _ = child.kill().await;
    }
}

/// What is left in the backend's process group: SIGTERM (plugins run their `_unload`), SIGKILL after 5 s.
#[cfg(unix)]
async fn end_group(pgid: nix::unistd::Pid) {
    use nix::sys::signal::{Signal, killpg};
    if killpg(pgid, Signal::SIGTERM).is_err() {
        return; // nothing left
    }
    let end = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < end {
        if killpg(pgid, None).is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    eprintln!("core: backend's processes still running 5 s after it exited, killing them");
    let _ = killpg(pgid, Signal::SIGKILL);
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
