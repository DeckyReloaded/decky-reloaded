//! `drl-core`: listens on `SERVER_HOST:SERVER_PORT` (defaults 127.0.0.1:1337, like Decky) and forwards to the
//! Python backend on `127.0.0.1:DRL_BACKEND_PORT`.

use std::net::SocketAddr;

fn port(var: &str, default: Option<u16>) -> u16 {
    match std::env::var(var) {
        Ok(v) => v
            .parse()
            .unwrap_or_else(|_| exit(&format!("{var} is not a port: {v}"))),
        Err(_) => default.unwrap_or_else(|| exit(&format!("{var} is not set"))),
    }
}

fn exit(msg: &str) -> ! {
    eprintln!("core: {msg}");
    std::process::exit(2)
}

#[tokio::main]
async fn main() {
    let host = std::env::var("SERVER_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let public = format!("{host}:{}", port("SERVER_PORT", Some(1337)));
    let backend = SocketAddr::from(([127, 0, 0, 1], port("DRL_BACKEND_PORT", None)));

    let listener = tokio::net::TcpListener::bind(&public)
        .await
        .unwrap_or_else(|e| exit(&format!("cannot listen on {public}: {e}")));
    eprintln!("core: listening on {public}, backend {backend}");
    tokio::select! {
        res = drl_core::serve(listener, backend) => if let Err(e) = res { exit(&format!("server stopped: {e}")) },
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate() => {}
    }
}

#[cfg(unix)]
async fn terminate() {
    let mut sig = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("SIGTERM handler");
    sig.recv().await;
}

#[cfg(not(unix))]
async fn terminate() {
    std::future::pending::<()>().await
}
