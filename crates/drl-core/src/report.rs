//! The crash screen's "Save report": a file for the author of a plugin (docs/design/crash-screen.md). Nothing is sent.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use regex_lite::Regex;
use serde_json::Value;

const KEEP: usize = 5;
const LONGEST: usize = 256 * 1024;

/// Writes `crash-<time>.txt` into `logs` and removes the oldest ones. `plugins` as `loader/get_plugins` answers.
pub(crate) fn save(logs: &Path, time: &str, text: &str, plugins: &Value) -> io::Result<PathBuf> {
    let wrong = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_owned());
    let form = Regex::new(r"^\d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d$").expect("a valid pattern");
    if !form.is_match(time) {
        return Err(wrong("not a time"));
    }
    if text.len() > LONGEST {
        return Err(wrong("the report is too long"));
    }
    // the folder is the user's, who could make it a link to where only root may write
    if !fs::symlink_metadata(logs)?.is_dir() {
        return Err(wrong("logs is not a folder"));
    }
    let path = logs.join(format!("crash-{time}.txt"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    writeln!(file, "{text}\n\nSystem: {}\n\nPlugins:", system())?;
    for plugin in plugins.as_array().into_iter().flatten() {
        let text = |key: &str| plugin[key].as_str().unwrap_or("?").to_owned();
        let off = if plugin["disabled"] == true {
            " (off)"
        } else {
            ""
        };
        writeln!(file, "{} {}{off}", text("name"), text("version"))?;
    }

    let names = fs::read_dir(logs)?.flatten().map(|entry| entry.file_name());
    let mut reports: Vec<String> = names
        .filter_map(|name| name.into_string().ok())
        .filter(|name| {
            let time = name
                .strip_prefix("crash-")
                .and_then(|n| n.strip_suffix(".txt"));
            time.is_some_and(|time| form.is_match(time))
        })
        .collect();
    reports.sort_unstable();
    for old in reports.iter().rev().skip(KEEP) {
        let _ = fs::remove_file(logs.join(old));
    }
    Ok(path)
}

fn system() -> String {
    let text = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let value = |key: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(key));
        line.map(|value| value.trim_matches('"').to_owned())
    };
    let found = ["PRETTY_NAME=", "VERSION_ID=", "BUILD_ID="].map(value);
    found.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_the_newest_reports_and_nothing_else_is_touched() {
        let logs = std::env::temp_dir().join(format!("drl-report-{}", std::process::id()));
        let _ = fs::remove_dir_all(&logs);
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("crash-notes.txt"), "mine").unwrap();
        let plugins = json!([
            {"name": "A", "version": "1.0", "disabled": false},
            {"name": "B", "version": null, "disabled": true},
        ]);
        let time = |n: usize| format!("2026-12-11 10.00.0{n}");
        for n in 0..7 {
            save(&logs, &time(n), "Error: x", &plugins).unwrap();
        }
        let mut names: Vec<_> = fs::read_dir(&logs)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort_unstable();
        let mut expected: Vec<_> = (2..7).map(|n| format!("crash-{}.txt", time(n))).collect();
        expected.push("crash-notes.txt".into());
        assert_eq!(names, expected);

        let text = fs::read_to_string(logs.join(&expected[0])).unwrap();
        assert!(text.starts_with("Error: x\n"), "{text}");
        assert!(text.ends_with("Plugins:\nA 1.0\nB ? (off)\n"), "{text}");
        assert!(save(&logs, &time(6), "again", &plugins).is_err()); // never over a file that is there
        assert!(save(&logs, "../../x", "", &plugins).is_err());
        assert!(save(&logs, &time(8), &"x".repeat(LONGEST + 1), &plugins).is_err());
        fs::remove_dir_all(&logs).unwrap();
    }
}
