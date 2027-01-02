//! "Save report": the crash screen's file for the author of a plugin (docs/design/crash-screen.md) and the fuller one from the
//! settings, with the logs (docs/design/report.md). Nothing is sent.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use regex_lite::Regex;
use serde_json::{Value, json};

const KEEP: usize = 5;
const LONGEST: usize = 256 * 1024;
const JOURNAL_LINES: &str = "2000";
const TAIL_LINES: usize = 300;
const TAIL_BYTES: u64 = 32 * 1024;

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// From the crash screen: the error, the system and the plugins.
    Crash,
    /// From the settings: also the loader's log since it started and the end of each plugin's log.
    Full,
}

impl Kind {
    fn prefix(self) -> &'static str {
        match self {
            Kind::Crash => "crash",
            Kind::Full => "report",
        }
    }
}

/// Writes `<kind>-<time>.txt` into `logs` and removes the oldest of that kind. `plugins` as `loader/get_plugins` answers.
pub(crate) fn save(
    logs: &Path,
    kind: Kind,
    time: &str,
    text: &str,
    plugins: &Value,
) -> io::Result<PathBuf> {
    let wrong = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_owned());
    let form = Regex::new(r"^\d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d$").expect("a valid pattern");
    if !form.is_match(time) {
        return Err(wrong("not a time"));
    }
    if text.len() > LONGEST {
        return Err(wrong("the report is too long"));
    }
    let prefix = kind.prefix();
    let name = format!("{prefix}-{time}.txt");
    let mut file = vec![];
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
    // the folder is the user's, who can make it a link, also to where only root may write
    let home = logs.parent().unwrap_or(logs);
    let shared = logs.file_name().unwrap_or_default().to_string_lossy();
    crate::owners::in_shared(home, &shared, |logs| {
        if let Kind::Full = kind {
            let logs_text = format!(
                "\nLoader log since it started:\n{}\n{}",
                journal(),
                plugin_logs(logs)
            );
            file.write_all(hidden(&logs_text).as_bytes())?;
        }
        crate::backup::write_new(logs, &[], &name, &file, 0o644)?;

        let names = fs::read_dir(logs)?.flatten().map(|entry| entry.file_name());
        let mut before: Vec<String> = names
            .filter_map(|name| name.into_string().ok())
            .filter(|other| {
                let time = other
                    .strip_prefix(prefix)
                    .and_then(|n| n.strip_prefix('-'))
                    .and_then(|n| n.strip_suffix(".txt"));
                // the new one stays, also when the clock went back since the others
                *other != name && time.is_some_and(|time| form.is_match(time))
            })
            .collect();
        before.sort_unstable();
        for old in before.iter().rev().skip(KEEP - 1) {
            let _ = fs::remove_file(logs.join(old));
        }
        Ok(())
    })?;
    Ok(logs.join(name))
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

/// This start of the service only (with the plugins' output, which goes there too), the newest lines.
fn journal() -> String {
    let id = std::env::var("INVOCATION_ID").unwrap_or_default();
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return "(not started by systemd)\n".into();
    }
    let filter = format!("_SYSTEMD_INVOCATION_ID={id}");
    let args = [
        &filter,
        "-o",
        "short-iso",
        "--no-pager",
        "-q",
        "-n",
        JOURNAL_LINES,
    ];
    match Command::new("journalctl").args(args).output() {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(e) => format!("(journalctl: {e})\n"),
    }
}

/// The end of the newest `.log` in each folder of `logs`, by name.
fn plugin_logs(logs: &Path) -> String {
    let mut folders: Vec<_> = fs::read_dir(logs)
        .into_iter()
        .flatten()
        .flatten()
        // the entry's own kind: a link to a folder is not one
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    folders.sort_unstable();
    let mut text = String::new();
    for folder in folders {
        let Some(path) = newest_log(&folder) else {
            continue;
        };
        let end = open_below(logs, &path).and_then(tail);
        let end = end.unwrap_or_else(|e| format!("({e})"));
        text += &format!(
            "\n{}:\n{end}\n",
            path.strip_prefix(logs).unwrap_or(&path).display()
        );
    }
    text
}

/// The log a plugin wrote last: the one of this start, or its own file if it keeps one.
fn newest_log(folder: &Path) -> Option<PathBuf> {
    let newest = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "log"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    newest.map(|e| e.path())
}

/// The end of one plugin's newest log, tokens hidden: `{file, text}`, or null when it has none. `folder` is the
/// plugin's folder name, as `installed::find` gives it.
pub(crate) fn plugin_log(logs: &Path, folder: &str) -> io::Result<Value> {
    let dir = logs.join(folder);
    // a link in place of the folder would lead out of the logs
    if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Ok(Value::Null);
    }
    let Some(path) = newest_log(&dir) else {
        return Ok(Value::Null);
    };
    let text = hidden(&tail(open_below(logs, &path)?)?);
    let file = path
        .strip_prefix(logs)
        .unwrap_or(&path)
        .to_string_lossy()
        .into_owned();
    Ok(json!({"file": file, "text": text}))
}

/// The folder is the user's: a folder in it may become a link to where only root may read a moment later, so the file
/// must still be below `logs` once open. A FIFO in place of the file must not hold the core up.
pub(crate) fn open_below(logs: &Path, path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK,
    );
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a file"));
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let real = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        if !real.starts_with(fs::canonicalize(logs)?) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = logs;
    Ok(file)
}

fn tail(mut file: File) -> io::Result<String> {
    let start = file.metadata()?.len().saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().skip(usize::from(start > 0)).collect(); // the first may be cut
    Ok(lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n"))
}

/// The end of the loader's log of this start, tokens hidden, as `plugin_log` gives a plugin's.
pub(crate) fn loader_log() -> Value {
    let journal = journal();
    let lines: Vec<&str> = journal.lines().collect();
    let end = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    json!({"file": "journalctl -u decky-reloaded", "text": hidden(&end)})
}

/// Tokens a log may show: GitHub's and any sent as `Bearer`.
fn hidden(text: &str) -> String {
    let tokens = Regex::new(r"gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|(?i:bearer)\s+[A-Za-z0-9._~+/=-]{16,}")
        .expect("a valid pattern");
    tokens.replace_all(text, "[hidden]").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folder(name: &str) -> PathBuf {
        let logs = std::env::temp_dir().join(format!("drl-report-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&logs);
        fs::create_dir_all(&logs).unwrap();
        logs
    }

    fn names(logs: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(logs)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn keeps_the_newest_reports_and_nothing_else_is_touched() {
        let logs = folder("crash");
        fs::write(logs.join("crash-notes.txt"), "mine").unwrap();
        fs::write(
            logs.join("report-2026-01-01 00.00.00.txt"),
            "the other kind",
        )
        .unwrap();
        let plugins = json!([
            {"name": "A", "version": "1.0", "disabled": false},
            {"name": "B", "version": null, "disabled": true},
        ]);
        let time = |n: usize| format!("2026-12-11 10.00.0{n}");
        for n in 0..7 {
            save(&logs, Kind::Crash, &time(n), "Error: x", &plugins).unwrap();
        }
        let mut expected: Vec<_> = (2..7).map(|n| format!("crash-{}.txt", time(n))).collect();
        expected.push("crash-notes.txt".into());
        expected.push("report-2026-01-01 00.00.00.txt".into());
        assert_eq!(names(&logs), expected);

        let text = fs::read_to_string(logs.join(&expected[0])).unwrap();
        assert!(text.starts_with("Error: x\n"), "{text}");
        assert!(text.ends_with("Plugins:\nA 1.0\nB ? (off)\n"), "{text}");
        let again = save(&logs, Kind::Crash, &time(6), "again", &plugins);
        assert!(again.is_err()); // never over a file that is there
        assert!(save(&logs, Kind::Crash, "../../x", "", &plugins).is_err());
        let long = "x".repeat(LONGEST + 1);
        assert!(save(&logs, Kind::Crash, &time(8), &long, &plugins).is_err());
        // the clock went back
        let early = save(&logs, Kind::Crash, "2026-12-10 10.00.00", "early", &plugins);
        assert!(early.unwrap().is_file());
        assert_eq!(names(&logs).len(), 5 + 2);
        fs::remove_dir_all(&logs).unwrap();
    }

    /// `logs` on another drive.
    #[cfg(unix)]
    #[test]
    fn a_report_goes_through_a_link_in_place_of_the_logs() {
        let drive = folder("drive");
        fs::create_dir(drive.join("A")).unwrap();
        fs::write(drive.join("A/a.log"), "from the plugin").unwrap();
        let logs = drive.with_extension("link");
        let _ = fs::remove_file(&logs);
        std::os::unix::fs::symlink(&drive, &logs).unwrap();
        let saved = save(&logs, Kind::Full, "2026-12-11 10.00.00", "x", &json!([])).unwrap();
        assert_eq!(saved, logs.join("report-2026-12-11 10.00.00.txt"));
        let text = fs::read_to_string(saved).unwrap();
        assert!(text.contains("\nA/a.log:\nfrom the plugin\n"), "{text}");
        fs::remove_file(&logs).unwrap();
        fs::remove_dir_all(&drive).unwrap();
    }

    #[test]
    fn the_full_report_has_the_end_of_each_plugin_log_without_tokens() {
        let logs = folder("full");
        fs::create_dir_all(logs.join("Quiet")).unwrap();
        fs::create_dir_all(logs.join("Talks")).unwrap();
        let lines: Vec<String> = (0..400).map(|n| format!("line {n}")).collect();
        fs::write(logs.join("Talks/old.log"), "old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let token = format!("ghp_{}", "a".repeat(36));
        let text = format!(
            "{}\nsent Bearer {}\ntoken {token}",
            lines.join("\n"),
            "b".repeat(20)
        );
        fs::write(logs.join("Talks/plugin.log"), text).unwrap();
        fs::write(logs.join("Talks/notes.txt"), "not a log").unwrap();

        let path = save(
            &logs,
            Kind::Full,
            "2026-12-11 10.00.00",
            "DRL 0.1",
            &json!([]),
        )
        .unwrap();
        let saved = fs::read_to_string(path).unwrap();
        assert!(saved.contains("Loader log since it started:\n"), "{saved}");
        assert!(
            saved.contains("line 399") && !saved.contains(&token),
            "{saved}"
        );
        // the journal is the machine's own under systemd, as in CI: the rest is checked without it
        let text = hidden(&plugin_logs(&logs));
        let talks = text.split("Talks").nth(1).expect("the plugin's log");
        assert!(
            talks.contains("line 399") && !talks.contains("line 101\n"),
            "{talks}"
        );
        assert!(talks.contains("line 102\n"), "300 lines: {talks}");
        assert!(
            !text.contains("old") && !text.contains("not a log"),
            "{text}"
        );
        assert!(!text.contains(&token) && !text.contains("bbbb"), "{text}");
        assert_eq!(text.matches("[hidden]").count(), 2, "{text}");
        assert!(!text.contains("Quiet"), "a folder without a log: {text}");
        fs::remove_dir_all(&logs).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn links_and_pipes_are_not_read() {
        use std::os::unix::fs::symlink;
        let logs = folder("links");
        let elsewhere = folder("elsewhere");
        fs::write(elsewhere.join("secret.log"), "secret").unwrap();
        symlink(&elsewhere, logs.join("Linked")).unwrap();
        fs::create_dir_all(logs.join("Plugin")).unwrap();
        symlink(elsewhere.join("secret.log"), logs.join("Plugin/plugin.log")).unwrap();
        nix::unistd::mkfifo(&logs.join("Plugin/pipe.log"), nix::sys::stat::Mode::S_IRWXU).unwrap();

        assert!(open_below(&logs, &logs.join("Linked/secret.log")).is_err());
        assert!(open_below(&logs, &logs.join("Plugin/plugin.log")).is_err());
        assert!(open_below(&logs, &logs.join("Plugin/pipe.log")).is_err());
        let path = save(&logs, Kind::Full, "2026-12-11 10.00.00", "", &json!([])).unwrap();
        assert!(!fs::read_to_string(path).unwrap().contains("secret"));
        assert_eq!(plugin_log(&logs, "Linked").unwrap(), Value::Null);
        fs::remove_dir_all(&logs).unwrap();
        fs::remove_dir_all(&elsewhere).unwrap();
    }

    #[test]
    fn one_plugin_log_is_its_newest_without_tokens() {
        let logs = folder("one");
        fs::create_dir_all(logs.join("Plugin")).unwrap();
        fs::write(logs.join("Plugin/2026-01-01 00.00.00.log"), "old start").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let token = format!("ghp_{}", "a".repeat(30));
        fs::write(
            logs.join("Plugin/2026-01-02 00.00.00.log"),
            format!("new start {token}"),
        )
        .unwrap();
        let log = plugin_log(&logs, "Plugin").unwrap();
        assert_eq!(
            log["file"],
            format!("Plugin{}2026-01-02 00.00.00.log", std::path::MAIN_SEPARATOR)
        );
        assert_eq!(log["text"], "new start [hidden]");
        fs::create_dir_all(logs.join("Quiet")).unwrap();
        assert_eq!(plugin_log(&logs, "Quiet").unwrap(), Value::Null);
        assert_eq!(plugin_log(&logs, "Missing").unwrap(), Value::Null);
        fs::remove_dir_all(&logs).unwrap();
    }
}
