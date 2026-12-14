//! `drl-core`: serves `SERVER_HOST:SERVER_PORT` (defaults 127.0.0.1:1337, like Decky), starts the Python host next to it
//! (scripts/pack.sh; `drl-core -- <command…>`: another one) and stops it on SIGTERM.
//! When the host exits on its own, the core exits with the same code so systemd restarts the service.

use std::process::ExitCode;
use std::time::Duration;

use drl_core::manager::Manager;
use tokio::process::{Child, Command};

/// Below the unit's TimeoutStopSec=15: systemd then kills only the core (KillMode=process), so the core must
/// stop the host itself first.
const HOST_STOP_TIMEOUT: Duration = Duration::from_secs(12);

fn fail(msg: &str) -> ExitCode {
    eprintln!("core: {msg}");
    ExitCode::from(2)
}

// Two workers are plenty for one panel and its plugins; one per CPU (16 on a Legion Go 2) only costs memory.
#[tokio::main(worker_threads = 2)]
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
    let host_cmd = match args.split_first().map(|(a, rest)| (a.as_str(), rest)) {
        Some(("--", command)) => command,
        None => {
            packed = match packed_host() {
                Ok(command) => command,
                Err(e) => return fail(&format!("cannot find the Python host: {e}")),
            };
            &packed
        }
        _ => return fail("usage: drl-core [-- <host command…>]"),
    };
    let Some((program, program_args)) = host_cmd.split_first() else {
        return fail("usage: drl-core -- <host command…>");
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
    let Some(root) = drl_core::routes::privileged_path() else {
        return fail("neither PRIVILEGED_PATH nor UNPRIVILEGED_PATH says where the plugins are");
    };

    let place = drl_core::updater::Place::from_env(&public);
    if let Some(place) = &place {
        drl_core::rescue::write_shortcut_once(&place.dir);
    }
    let copy = place.as_ref().map(|place| place.dir.join("blocked.json"));
    let blocklist = std::env::var("DRL_BLOCKLIST_TEST_URL");
    let blocklist = blocklist.unwrap_or_else(|_| drl_core::blocklist::ADDRESS.into());
    let routes = drl_core::routes::Routes::new(root)
        .with_updates(place)
        .with_blocklist(&blocklist, copy);
    routes.check_for_updates_regularly();
    routes.check_blocklist_regularly();
    routes.steam().keep_panel();
    let mut cmd = Command::new(program);
    cmd.args(program_args).kill_on_drop(true);
    cmd.env_remove("DRL_PLUGINS_PATH"); // the core's own: plugins see `~/homebrew/plugins`, as in Decky
    cmd.env("DRL_FEATURES", drl_core::FEATURES.join(",")); // the host gives it to backends in Rust only
    #[cfg(unix)]
    let channel_dir = match drl_core::host::socket_dir() {
        Ok(dir) => dir,
        Err(e) => return fail(&format!("no folder for the host's socket: {e}")),
    };
    #[cfg(unix)]
    match drl_core::host::bind(&channel_dir) {
        Ok((listener, path)) => {
            cmd.env("DRL_HOST_SOCKET", path); // the host takes it out before plugins start
            tokio::spawn(drl_core::host::serve(listener, routes.manager()));
        }
        Err(e) => return fail(&format!("cannot open the host's socket: {e}")),
    }
    let manager = routes.manager();
    manager.safe_mode.count_start();
    // Its own process group, like every plugin's: a stuck host is killed with its plugins.
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(&format!("cannot start the Python host {program}: {e}")),
    };
    eprintln!(
        "core: listening on {public}, the Python host has pid {}",
        child.id().unwrap_or_default()
    );
    #[cfg(unix)]
    let host_pid = child.id().map(|id| nix::unistd::Pid::from_raw(id as i32));

    let code = tokio::select! {
        never = drl_core::serve(listener, routes) => match never {},
        status = child.wait() => {
            let code = status.ok().and_then(|s| s.code()).unwrap_or(1);
            eprintln!("core: the Python host exited with {code}");
            // Its plugin processes would outlive it and run twice after systemd restarts the service.
            #[cfg(unix)]
            end_groups(groups(host_pid, &manager)).await;
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
        _ = shutdown_signal() => {
            manager.safe_mode.starts_well();
            stop(&mut child, &manager).await;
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
    let python = drl_core::updater::pythons().join(python.trim());
    let host = app.join("backend/drl_host.py");
    Ok(vec![
        python.join("bin/python3.14").to_string_lossy().into_owned(),
        "-BEs".into(),
        host.to_string_lossy().into_owned(),
    ])
}

/// The process groups of the host and of its plugins.
#[cfg(unix)]
fn groups(host: Option<nix::unistd::Pid>, manager: &Manager) -> Vec<nix::unistd::Pid> {
    let plugins = manager.running().into_values().filter_map(|pid| {
        let pid = i32::try_from(pid).ok().filter(|pid| *pid > 1)?;
        Some(nix::unistd::Pid::from_raw(pid))
    });
    host.into_iter().chain(plugins).collect()
}

/// SIGTERM to the host, then SIGKILL to it and its plugins after the timeout.
#[cfg_attr(not(unix), allow(unused_variables))]
async fn stop(child: &mut Child, manager: &Manager) {
    #[cfg(unix)]
    let pid = child.id().map(|id| nix::unistd::Pid::from_raw(id as i32));
    #[cfg(unix)]
    if let Some(pid) = pid {
        let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM);
    }
    #[cfg(not(unix))]
    let _ = child.start_kill();
    if tokio::time::timeout(HOST_STOP_TIMEOUT, child.wait())
        .await
        .is_err()
    {
        eprintln!("core: the Python host did not stop in {HOST_STOP_TIMEOUT:?}, killing it");
        #[cfg(unix)]
        for group in groups(pid, manager) {
            let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
        }
        let _ = child.kill().await;
    }
}

/// What is left in these process groups: SIGTERM (plugins run their `_unload`), SIGKILL after 5 s.
#[cfg(unix)]
async fn end_groups(mut groups: Vec<nix::unistd::Pid>) {
    use nix::sys::signal::{Signal, killpg};
    groups.retain(|group| killpg(*group, Signal::SIGTERM).is_ok());
    let end = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < end {
        groups.retain(|group| killpg(*group, None).is_ok());
        if groups.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    eprintln!("core: plugins still running 5 s after the Python host exited, killing them");
    for group in groups {
        let _ = killpg(group, Signal::SIGKILL);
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
