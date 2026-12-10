//! The start of the installed plugins through the backend channel.
#![cfg(unix)]

use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
use tokio::time::timeout;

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
    let manager = drl_core::manager::Manager::new(Some(root.clone()));
    tokio::spawn(drl_core::host::serve(listener, manager.clone()));
    let mut left: std::collections::VecDeque<String> = order.clone().into();
    // the first connection is lost while the second plugin loads, so that one is asked for again
    for answers in [1, 2] {
        let (reader, mut write) = UnixStream::connect(&path).await.unwrap().into_split();
        let mut lines = BufReader::new(reader).lines();
        assert_eq!(
            read(&mut lines).await,
            json!({"type": "hello", "protocol": 3, "updates": false, "steam": false})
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
            assert!(manager.call("loader/get_plugins", &[]).is_none()); // not half of it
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
            let list = manager.call("loader/get_plugins", &[]);
            let Some(Ok(Value::Array(list))) = list else {
                panic!("no list")
            };
            let names: Vec<&Value> = list.iter().map(|p| &p["name"]).collect();
            assert_eq!(names, expected.iter().collect::<Vec<_>>());
            assert!(
                list.iter()
                    .all(|p| p["disabled"] == json!(p["name"] == "B"))
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}
