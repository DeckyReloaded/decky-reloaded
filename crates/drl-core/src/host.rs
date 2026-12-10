//! The connection to the Python host (docs/design/python-host.md, "Protocol"): a Unix socket with one JSON message per
//! line. What the messages do is in `manager.rs`.

use std::path::{Path, PathBuf};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

use crate::manager::{Host, Manager};

/// A folder only the core's user can open, for the socket: `$RUNTIME_DIRECTORY` from systemd, else a new
/// `drl-core-<pid>` in the temporary directory.
pub fn socket_dir() -> std::io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("RUNTIME_DIRECTORY") {
        return Ok(PathBuf::from(dir));
    }
    let dir = std::env::temp_dir().join(format!("drl-core-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // left by an earlier process with the same pid
    let mut builder = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir)?;
    Ok(dir)
}

pub fn bind(dir: &Path) -> std::io::Result<(UnixListener, PathBuf)> {
    let path = dir.join("host.sock");
    let _ = std::fs::remove_file(&path);
    Ok((UnixListener::bind(&path)?, path))
}

/// Waits for the host, which connects once, and serves it until it is gone.
pub async fn serve(listener: UnixListener, manager: Manager) -> std::io::Result<()> {
    let (stream, _) = listener.accept().await?;
    let (read, mut write) = stream.into_split();
    let (host, mut to_write) = Host::new();
    tokio::spawn(async move {
        while let Some(line) = to_write.recv().await {
            if write.write_all(line.as_bytes()).await.is_err() {
                return; // the reading side ends too
            }
        }
    });
    let mut lines = BufReader::new(read).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Ok(msg) = serde_json::from_str::<Value>(&line) {
            manager.on_message(&host, &msg);
        }
    }
    manager.lost(&host);
    Ok(())
}
