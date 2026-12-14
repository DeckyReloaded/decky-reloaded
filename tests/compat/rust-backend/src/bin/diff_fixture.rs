//! diff.py's own test: the port to Rust of `tests/compat/diff-fixture/python/main.py`, answering alike but for `differs`.

use std::io::Write as _;

use drl_plugin::{Map, Plugin, Value, emit, json};

const SYS: &str = "/sys/class/net/value";

fn note(name: &str) {
    let _ = std::fs::write(
        drl_plugin::runtime_dir().unwrap_or_default().join(name),
        format!("{name}\n"),
    );
}

fn save(key: &str, value: Value) -> Result<Value, String> {
    let path = drl_plugin::settings_dir()
        .unwrap_or_default()
        .join("settings.json");
    let text = std::fs::read(&path).map_err(|e| e.to_string())?;
    let mut settings: Map<String, Value> =
        serde_json::from_slice(&text).map_err(|e| e.to_string())?;
    settings.insert(key.to_owned(), value);
    // Python's json.dumps(indent=1, ensure_ascii=False) and a newline
    let mut out = vec![];
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut writer = serde_json::Serializer::with_formatter(&mut out, formatter);
    serde::Serialize::serialize(&settings, &mut writer).map_err(|e| e.to_string())?;
    out.push(b'\n');
    let mut file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    file.write_all(&out).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
    }
    Ok(Value::Object(settings))
}

fn main() {
    Plugin::new()
        .method("add", |args| async move {
            Ok(json!(
                args[0].as_i64().unwrap_or(0) + args[1].as_i64().unwrap_or(0)
            ))
        })
        .method("fail", |_| async { Err("failed on purpose".to_owned()) })
        .method("save", |args| async move {
            save(args[0].as_str().unwrap_or_default(), args[1].clone())
        })
        .method("run", |args| async move {
            let arg = args[0].as_str().unwrap_or_default().to_owned();
            let out = std::process::Command::new("drl-fake-tool")
                .args(["--value", &arg])
                .output()
                .map_err(|e| e.to_string())?;
            Ok(json!(String::from_utf8_lossy(&out.stdout).trim()))
        })
        .method("read_sys", |_| async {
            let text = std::fs::read_to_string(SYS).map_err(|e| e.to_string())?;
            Ok(json!(
                text.trim().parse::<i64>().map_err(|e| e.to_string())?
            ))
        })
        .method("write_sys", |args| async move {
            std::fs::write(SYS, format!("{}\n", args[0])).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        })
        .method("shout", |args| async move {
            let text = args[0].as_str().unwrap_or_default().to_owned();
            emit("shout", vec![json!(text), json!(text.chars().count())]);
            Ok(json!(true))
        })
        .method("differs", |_| async { Ok(json!(2)) })
        .on_main(|| async { note("main.txt") })
        .on_unload(|| async { note("unload.txt") })
        .on_uninstall(|| async { note("uninstall.txt") })
        .run()
}
