//! Behaviour shared with Decky Loader's `SettingsManager`. The fixtures were written by Python 3.14's
//! `json.dump(indent=4, ensure_ascii=False)`.

use std::fs;
use std::path::PathBuf;

use drl_settings::{Settings, Value, migrate_root_json, to_python_json};

const PYTHON_DUMP: &[u8] = include_bytes!("fixtures/python_dump.json");
const COMPACT_INPUT: &[u8] = include_bytes!("fixtures/compact_input.json");

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("drl-settings-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn writes_the_same_bytes_as_python() {
    let value: Value = serde_json::from_slice(COMPACT_INPUT).unwrap();
    assert_eq!(
        String::from_utf8(to_python_json(&value)).unwrap(),
        String::from_utf8_lossy(PYTHON_DUMP)
    );
}

#[test]
fn rewrites_a_python_file_unchanged_and_keeps_key_order() {
    let dir = temp_dir("roundtrip");
    fs::write(dir.join("loader.json"), PYTHON_DUMP).unwrap();
    let mut settings = Settings::open(&dir, "loader").unwrap();
    assert_eq!(
        settings.all().keys().next().map(String::as_str),
        Some("pluginOrder")
    );
    settings.commit().unwrap();
    assert_eq!(fs::read(dir.join("loader.json")).unwrap(), PYTHON_DUMP);
}

#[test]
fn creates_an_empty_file_and_dir_when_missing() {
    let dir = temp_dir("create").join("settings");
    let settings = Settings::open(&dir, "loader").unwrap();
    assert!(settings.all().is_empty());
    assert_eq!(fs::read(dir.join("loader.json")).unwrap(), b"");
}

#[test]
fn set_writes_the_file_and_get_reads_it_back() {
    let dir = temp_dir("set");
    let mut settings = Settings::open(&dir, "loader").unwrap();
    settings.set("store", Value::from(2)).unwrap();
    settings
        .set("hiddenPlugins", serde_json::json!(["Ćma"]))
        .unwrap();
    settings.set("store", Value::from(0)).unwrap(); // existing key keeps its place
    assert_eq!(
        fs::read_to_string(dir.join("loader.json")).unwrap(),
        "{\n    \"store\": 0,\n    \"hiddenPlugins\": [\n        \"Ćma\"\n    ]\n}"
    );
    let reopened = Settings::open(&dir, "loader").unwrap();
    assert_eq!(
        reopened.get("hiddenPlugins"),
        Some(&serde_json::json!(["Ćma"]))
    );
    assert_eq!(reopened.get("missing"), None);
    assert!(!dir.join("loader.json.tmp").exists());
}

#[test]
fn broken_file_gives_empty_settings_and_is_kept_on_write() {
    let dir = temp_dir("broken");
    fs::write(dir.join("loader.json"), b"{\"store\": 2,").unwrap();
    let mut settings = Settings::open(&dir, "loader").unwrap();
    assert!(settings.all().is_empty());
    settings.set("a", Value::Bool(true)).unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("loader.json")).unwrap(),
        "{\n    \"a\": true\n}"
    );
    let kept = fs::read(dir.join("loader.json.broken")).unwrap();
    assert_eq!(kept, b"{\"store\": 2,");
}

/// Plugins write the file as Python does: emptied first, then filled.
#[test]
fn a_file_being_written_is_not_taken_for_an_empty_one() {
    let dir = temp_dir("written");
    let path = dir.join("loader.json");
    fs::write(&path, "").unwrap();
    let writing = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(5));
        fs::write(path, "{\"store\": 2}").unwrap();
    });
    let settings = Settings::open(&dir, "loader").unwrap();
    writing.join().unwrap();
    assert_eq!(settings.get("store"), Some(&Value::from(2)));
}

#[test]
fn moves_json_files_from_the_homebrew_root() {
    let home = temp_dir("migrate");
    fs::write(home.join("loader.json"), b"{}").unwrap();
    fs::write(home.join("notes.txt"), b"x").unwrap();
    migrate_root_json(&home, &home.join("settings")).unwrap();
    assert!(home.join("settings/loader.json").exists());
    assert!(!home.join("loader.json").exists());
    assert!(home.join("notes.txt").exists());
}
