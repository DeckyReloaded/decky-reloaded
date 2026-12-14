//! The contract test's plugin with a backend in Rust: the same answers, events and steps on Decky Loader (through the
//! shim) as on DeckyReloaded, as `compat_probe.py` records them for the Python plugins.

use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

use drl_plugin::{Plugin, emit, json};

/// One line in `lifecycle.log` of the plugin's settings folder, as `compat_probe.lifecycle` writes it.
fn lifecycle(event: &str) {
    let dir = drl_plugin::settings_dir().unwrap_or_default();
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("lifecycle.log"));
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{event}");
    }
}

/// How long the unload step takes, for test_shim.py: a stop that lands while it runs.
static UNLOAD_MS: AtomicU64 = AtomicU64::new(0);

fn main() {
    Plugin::new()
        .method("add", |args| async move {
            Ok(json!(
                args[0].as_i64().unwrap_or(0) + args[1].as_i64().unwrap_or(0)
            ))
        })
        .method("emit", |args| async move {
            emit("rust_event", vec![args[0].clone(), json!("from Rust")]);
            Ok(json!(true))
        })
        .method("fail", |_| async { Err("failed on purpose".to_owned()) })
        .method("slow_unload", |args| async move {
            UNLOAD_MS.store(args[0].as_u64().unwrap_or(0), Ordering::Relaxed);
            Ok(json!(true))
        })
        .on_main(|| async { lifecycle("main") })
        .on_unload(|| async {
            let ms = UNLOAD_MS.load(Ordering::Relaxed);
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            lifecycle("unload")
        })
        .on_uninstall(|| async { lifecycle("uninstall") })
        .run()
}
