//! Starting, replacing and ending the installed plugins through the Python host.
#![cfg(unix)]

use std::time::Duration;

use drl_core::manager::Manager;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::timeout;

async fn read(lines: &mut Lines<BufReader<OwnedReadHalf>>) -> Value {
    let line = timeout(Duration::from_secs(2), lines.next_line()).await;
    serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap()
}

async fn send(write: &mut OwnedWriteHalf, msg: Value) {
    let line = format!("{msg}\n");
    write.write_all(line.as_bytes()).await.unwrap();
}

type Connection = (Manager, Lines<BufReader<OwnedReadHalf>>, OwnedWriteHalf);

/// The core's side for the plugins in `root`, and the connection of a host that said hello.
async fn connected(root: &std::path::Path) -> Connection {
    let (listener, path) = drl_core::host::bind(root).unwrap();
    let manager = Manager::new(root.into());
    tokio::spawn(drl_core::host::serve(listener, manager.clone()));
    let (reader, mut write) = UnixStream::connect(&path).await.unwrap().into_split();
    let hello = json!({"type": "hello", "protocol": 4, "token": "t", "user_agent": "u", "version": "v1.0.0-pre2"});
    send(&mut write, hello).await;
    (manager, BufReader::new(reader).lines(), write)
}

/// The list of plugins once all are started, and the settings written then.
async fn started(manager: &Manager) -> Vec<Value> {
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Some(Ok(Value::Array(list))) = manager.call("loader/get_plugins", &[]) {
            tokio::time::sleep(Duration::from_millis(50)).await;
            return list;
        }
    }
    panic!("not started");
}

/// The core starts the plugins in order, also after one that fails, and writes the default plugin order.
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
        std::fs::write(dir.join("main.py"), "").unwrap();
    }
    std::fs::create_dir_all(root.join("settings")).unwrap();
    let loader_json = root.join("settings/loader.json");
    std::fs::write(&loader_json, r#"{"disabled_plugins": ["B"]}"#).unwrap();
    let order: Vec<String> = drl_core::installed::scan(&root.join("plugins"))
        .into_iter()
        .map(|p| p.folder)
        .collect();

    let (manager, mut lines, mut write) = connected(&root).await;
    for folder in order.iter().filter(|f| *f != "b") {
        assert!(manager.call("loader/get_plugins", &[]).is_none()); // not half of it
        let start = read(&mut lines).await;
        assert_eq!(
            (&start["type"], &start["folder"]),
            (&json!("start"), &json!(folder))
        );
        let (id, name) = (&start["id"], &start["name"]);
        let answer = match folder.as_str() {
            "c" => {
                json!({"type": "start_failed", "id": id, "name": name, "error": "ValueError: no"})
            }
            _ => {
                json!({"type": "plugin_started", "id": id, "name": name, "pid": 7, "socket": "/nothing", "label": name})
            }
        };
        send(&mut write, answer).await;
    }
    let list = started(&manager).await;
    // a plugin that failed is not in the order
    let expected: Vec<String> = order
        .iter()
        .filter(|f| *f != "c")
        .map(|f| f.to_uppercase())
        .collect();
    let names: Vec<&Value> = list.iter().map(|p| &p["name"]).collect();
    assert_eq!(names, expected.iter().collect::<Vec<_>>());
    assert!(
        list.iter()
            .all(|p| p["disabled"] == json!(p["name"] == "B"))
    );
    let saved: Value = serde_json::from_slice(&std::fs::read(&loader_json).unwrap()).unwrap();
    assert_eq!(saved["pluginOrder"], json!(expected));
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn core_runs_plugins_through_the_host() {
    let root = std::env::temp_dir().join(format!("drl-host-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (folder, name, backend) in [("a", "A", true), ("b", "B", false)] {
        let dir = root.join("plugins").join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        let text = json!({"name": name, "author": "x", "flags": ["debug"], "api_version": 1});
        std::fs::write(dir.join("plugin.json"), text.to_string()).unwrap();
        if backend {
            std::fs::write(dir.join("main.py"), "").unwrap();
        }
    }
    let (manager, mut lines, mut write) = connected(&root).await;
    let mut send = async |msg: Value| send(&mut write, msg).await;

    // only the one with a main.py gets a process
    let start = read(&mut lines).await;
    let plugins = root.join("plugins");
    assert_eq!(
        start,
        json!({
            "type": "start", "id": start["id"], "name": "A", "flags": ["debug"], "file": plugins.join("a/main.py"),
            "folder": "a", "plugins": plugins, "shown": plugins, "version": null, "author": "x", "api_version": 1,
            "backend": null, "protocol": 1,
        })
    );
    let running = |start: &Value, pid: i64| json!({"type": "plugin_started", "id": start["id"], "name": "A", "pid": pid, "socket": "/nothing", "label": "A"});
    send(running(&start, 7)).await;
    started(&manager).await;
    for kind in ["settings", "data", "logs"] {
        assert!(root.join(kind).join("b").is_dir());
    }
    let settings = std::fs::read(root.join("settings/loader.json")).unwrap();
    let settings: Value = serde_json::from_slice(&settings).unwrap();
    assert_eq!(settings["branch"], 1); // a test version

    // reloaded: the new process only after the old one ended, also when that one crashed just then
    let _ = manager.call("loader/reload_plugin", &[json!("A")]);
    assert_eq!(
        read(&mut lines).await,
        json!({"type": "stop", "pid": 7, "clean": true})
    );
    send(json!({"type": "plugin_exited", "name": "A", "pid": 7, "code": 1, "expected": false}))
        .await;
    let start = read(&mut lines).await;
    assert_eq!(start["type"], "start");
    assert_eq!(manager.states.all(), json!({}));
    send(running(&start, 8)).await;

    // a crash is restarted
    send(json!({"type": "plugin_exited", "name": "A", "pid": 8, "code": 1, "expected": false}))
        .await;
    let line = timeout(Duration::from_secs(5), lines.next_line()).await;
    let start: Value = serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap();
    assert_eq!(start["type"], "start");
    assert_eq!(manager.states.all()["A"]["state"], "restarting");
    send(json!({"type": "start_failed", "id": start["id"], "name": "A", "error": "OSError: no"}))
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let stopped = json!({"A": {"state": "stopped", "crashes": 1}});
    assert_eq!(manager.states.all(), stopped);
    let _ = std::fs::remove_dir_all(&root);
}
