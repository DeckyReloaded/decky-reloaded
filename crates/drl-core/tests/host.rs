//! The backend channel: a crashed plugin is restarted after the first delay, an expected exit is not.
#![cfg(unix)]

use std::time::Duration;

use drl_core::supervisor::DELAYS;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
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
        None,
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

async fn read(lines: &mut Lines<BufReader<OwnedReadHalf>>) -> Value {
    let line = timeout(Duration::from_secs(2), lines.next_line()).await;
    serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap()
}

/// The core starts the plugins in order, goes on after a lost connection and writes the default plugin order.
#[tokio::test]
async fn core_starts_the_installed_plugins() {
    let root = std::env::temp_dir().join(format!("drl-host-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (folder, name) in [("a", "A"), ("b", "B"), ("c", "C"), ("broken", "")] {
        let dir = root.join("plugins").join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        let text = match name {
            "" => "{".to_owned(),
            name => json!({"name": name, "author": "x", "flags": []}).to_string(),
        };
        std::fs::write(dir.join("plugin.json"), text).unwrap();
    }
    std::fs::create_dir_all(root.join("settings")).unwrap();
    let loader_json = root.join("settings/loader.json");
    std::fs::write(&loader_json, r#"{"disabled_plugins": ["B"]}"#).unwrap();
    let order: Vec<String> = drl_core::installed::scan(&root.join("plugins"))
        .into_iter()
        .map(|p| p.folder)
        .collect();

    let (listener, path) = drl_core::host::bind(&root).unwrap();
    tokio::spawn(drl_core::host::serve(
        listener,
        drl_core::supervisor::PluginStates::default(),
        drl_core::plugins::Processes::default(),
        Some(root.clone()),
    ));
    let mut left: std::collections::VecDeque<String> = order.clone().into();
    // the first connection is lost while the second plugin loads, so that one is asked for again
    for answers in [1, 2] {
        let (reader, mut write) = UnixStream::connect(&path).await.unwrap().into_split();
        let mut lines = BufReader::new(reader).lines();
        assert_eq!(
            read(&mut lines).await,
            json!({"type": "hello", "protocol": 3})
        );
        write
            .write_all(b"{\"type\": \"hello\", \"protocol\": 3}\n")
            .await
            .unwrap();
        for _ in 0..answers {
            let msg = read(&mut lines).await;
            let folder = left.pop_front().unwrap();
            assert_eq!(
                msg,
                json!({"type": "load_plugin", "id": msg["id"], "folder": folder, "start": folder != "b"})
            );
            let error = (folder == "c").then_some("ValueError: no");
            let done = json!({"type": "done", "id": msg["id"], "error": error});
            write
                .write_all(format!("{done}\n").as_bytes())
                .await
                .unwrap();
        }
        if answers == 1 {
            assert_eq!(read(&mut lines).await["folder"], left[0].as_str());
        } else {
            assert_eq!(read(&mut lines).await, json!({"type": "plugins_started"}));
            // a plugin that failed is not in the order
            let expected: Vec<String> = order
                .iter()
                .filter(|f| *f != "c")
                .map(|f| f.to_uppercase())
                .collect();
            let text = std::fs::read_to_string(&loader_json).unwrap();
            let saved: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(saved["pluginOrder"], json!(expected));
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}
