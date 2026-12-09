//! The backend channel: a crashed plugin is restarted after the first delay, an expected exit is not.
#![cfg(unix)]

use std::time::Duration;

use drl_core::supervisor::DELAYS;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::timeout;

#[tokio::test]
async fn crashed_plugin_is_restarted_and_expected_exits_are_left_alone() {
    let dir = std::env::temp_dir().join(format!("drl-host-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (listener, path) = drl_core::host::bind(&dir).unwrap();
    let plugins = drl_core::supervisor::PluginStates::default();
    tokio::spawn(drl_core::host::serve(
        listener,
        plugins.clone(),
        drl_core::plugins::Processes::default(),
    ));

    let (read, mut write) = UnixStream::connect(&path).await.unwrap().into_split();
    let mut lines = BufReader::new(read).lines();
    let hello = lines.next_line().await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&hello).unwrap(),
        json!({"type": "hello", "protocol": 2})
    );
    for msg in [
        json!({"type": "hello", "protocol": 1}),
        json!({"type": "something_newer"}),
        json!({"type": "plugin_started", "name": "A", "pid": 10}),
        json!({"type": "plugin_exited", "name": "B", "code": 0, "expected": true}),
        json!({"type": "plugin_exited", "name": "A", "code": -11, "expected": false}),
    ] {
        write
            .write_all(format!("{msg}\n").as_bytes())
            .await
            .unwrap();
    }
    write.write_all(b"not json\n").await.unwrap();

    let early = timeout(DELAYS[0] - Duration::from_millis(500), lines.next_line()).await;
    assert!(early.is_err(), "restarted before the delay: {early:?}");
    let line = timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap(),
        json!({"type": "restart_plugin", "name": "A"})
    );
    assert_eq!(plugins.all()["A"]["state"], "restarting");
    assert!(plugins.all().get("B").is_none());
    write
        .write_all(
            b"{\"type\": \"plugin_started\", \"name\": \"A\", \"pid\": 11}
",
        )
        .await
        .unwrap();
    // nothing for B
    assert!(
        timeout(Duration::from_millis(500), lines.next_line())
            .await
            .is_err()
    );
    assert_eq!(plugins.all(), json!({})); // A runs again
    let _ = std::fs::remove_dir_all(&dir);
}
