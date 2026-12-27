//! `utilities/filepicker_ls`, as Decky does it (`Utilities.filepicker_ls` in its `utilities.py`; CONTRACT.md §3.3).
//! `parse` returns `None` for arguments it does not take on (unusual types): they are refused.

use std::cmp::Ordering;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{Value, json};

use crate::legacy::{python_repr, truthy};
use crate::routes::RouteError;

pub struct Query {
    /// `None`: the user's home folder. A file: the folder it is in.
    pub path: Option<String>,
    include_files: bool,
    include_folders: bool,
    include_ext: Option<Vec<String>>,
    include_hidden: bool,
    order: String,
    ascending_flag: bool,
    filter_for: Option<String>,
    page: u64,
    max: u64,
}

/// Positional arguments, with Decky's defaults.
pub fn parse(args: &[Value]) -> Option<Query> {
    if args.len() > 9 {
        return None;
    }
    let arg = |i: usize| args.get(i).unwrap_or(&Value::Null);
    let opt_str = |v: &Value| match v {
        Value::Null => Some(None),
        Value::String(s) => Some(Some(s.clone())),
        _ => None,
    };
    let flag = |i: usize, default: bool| args.get(i).map_or(default, truthy);
    let int = |i: usize, default: u64, min: u64| match args.get(i) {
        None => Some(default),
        Some(v) => v.as_u64().filter(|n| *n >= min),
    };
    let include_ext = match arg(3) {
        Value::Null => None,
        Value::Array(a) => Some(
            a.iter()
                .map(|e| e.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
        ),
        _ => return None,
    };
    let order_by = match args.get(5) {
        None => "name_desc".to_owned(),
        Some(Value::String(s)) => s.clone(),
        _ => return None,
    };
    let mut parts = order_by.split('_');
    let order = parts.next()?.to_owned();
    let ascending_flag = parts.next()? == "asc";
    let filter_for = opt_str(arg(6))?;
    Some(Query {
        path: opt_str(arg(0))?.filter(|path| !path.is_empty()),
        include_files: flag(1, true),
        include_folders: flag(2, true),
        include_ext,
        include_hidden: flag(4, false),
        order,
        ascending_flag,
        filter_for,
        page: int(7, 1, 1)?,
        max: int(8, 1000, 0)?,
    })
}

struct Entry {
    name: String,
    path: PathBuf,
    is_dir: bool,
    size: u64,
    modified: f64,
    created: f64,
}

pub fn list(q: &Query, path: &str) -> Result<Value, RouteError> {
    let path = match Path::new(path).parent().and_then(Path::to_str) {
        Some(folder) if Path::new(path).is_file() => folder,
        _ => path,
    };
    let dir = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let mut files = vec![];
    let mut folders = vec![];
    let items = std::fs::read_dir(&dir).map_err(|e| python_error(&e, &dir))?;
    for item in items {
        let Ok(item) = item else { continue };
        let full = item.path();
        // shortcut: a file whose name is not UTF-8 is shown but cannot be picked; Decky could, worth it if one shows up
        let name = item.file_name().to_string_lossy().into_owned();
        let Ok(meta) = std::fs::metadata(&full) else {
            continue; // missing (a broken link) or inaccessible
        };
        let hidden = name.starts_with('.');
        if hidden && !q.include_hidden {
            continue;
        }
        let entry = |is_dir| Entry {
            is_dir,
            size: meta.len(),
            modified: seconds(meta.modified()),
            created: changed(&meta),
            name: name.clone(),
            path: full.clone(),
        };
        if q.include_folders && meta.is_dir() {
            folders.push(entry(true));
        } else if q.include_files && wanted_ext(&name, q.include_ext.as_deref()) {
            files.push(entry(false));
        }
    }
    if let Some(f) = &q.filter_for {
        match regex_lite::Regex::new(f) {
            Ok(pattern) => files.retain(|e| pattern.is_match(&e.name)),
            Err(_) => files.retain(|e| e.name.contains(f.as_str())), // as Decky does with one Python cannot read
        }
    }
    sort(&q.order, q.ascending_flag, &mut files, &mut folders);
    let all: Vec<Value> = folders
        .iter()
        .chain(&files)
        .map(|e| {
            json!({
                "isdir": e.is_dir,
                "name": e.name,
                "realpath": e.path.to_string_lossy(),
                "size": e.size,
                "modified": e.modified,
                "created": e.created,
            })
        })
        .collect();
    let start = ((q.page - 1).saturating_mul(q.max)).min(all.len() as u64) as usize;
    let end = (q.page.saturating_mul(q.max)).min(all.len() as u64) as usize;
    Ok(json!({"realpath": path, "files": all[start..end.max(start)], "total": all.len()}))
}

/// The error as Python names and words it.
fn python_error(e: &std::io::Error, path: &Path) -> RouteError {
    let name = match e.kind() {
        ErrorKind::NotFound => "FileNotFoundError",
        ErrorKind::PermissionDenied => "PermissionError",
        ErrorKind::NotADirectory => "NotADirectoryError",
        _ => "OSError",
    };
    let (text, code) = (e.to_string(), e.raw_os_error().unwrap_or_default());
    let text = text.split(" (os error").next().unwrap_or_default();
    let path = python_repr(&path.to_string_lossy());
    RouteError {
        name,
        message: format!("[Errno {code}] {text}: {path}"),
    }
}

/// Python's `splitext(name)[1].lstrip('.').upper() in [e.upper() for e in include_ext]`, or no filter.
fn wanted_ext(name: &str, include_ext: Option<&[String]>) -> bool {
    let Some(exts) = include_ext.filter(|e| !e.is_empty() && !e.iter().any(|x| x == "all_files"))
    else {
        return true;
    };
    let ext = splitext(name).trim_start_matches('.').to_uppercase();
    exts.iter().any(|e| e.to_uppercase() == ext)
}

/// `os.path.splitext(name)[1]`: from the last dot, unless the name is only leading dots before it.
fn splitext(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if name[..i].chars().any(|c| c != '.') => &name[i..],
        _ => "",
    }
}

fn seconds(time: std::io::Result<std::time::SystemTime>) -> f64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |d| {
            d.as_secs() as f64 + f64::from(d.subsec_nanos()) * 1e-9
        })
}

/// `st_ctime` on Linux: the last status change, as `sec + nsec * 1e-9` like CPython.
#[cfg(unix)]
fn changed(meta: &std::fs::Metadata) -> f64 {
    use std::os::unix::fs::MetadataExt;
    meta.ctime() as f64 + meta.ctime_nsec() as f64 * 1e-9
}

#[cfg(not(unix))]
fn changed(meta: &std::fs::Metadata) -> f64 {
    seconds(meta.created())
}

fn fold(name: &str) -> String {
    caseless::default_case_fold_str(name)
}

/// Decky's ordering: stable sorts, where `reverse=True` keeps equal entries in their original order.
fn sort(order: &str, ascending_flag: bool, files: &mut [Entry], folders: &mut [Entry]) {
    fn by<K: PartialOrd>(list: &mut [Entry], key: impl Fn(&Entry) -> K, reverse: bool) {
        list.sort_by(|a, b| {
            let o = key(a).partial_cmp(&key(b)).unwrap_or(Ordering::Equal);
            if reverse { o.reverse() } else { o }
        });
    }
    let name = |e: &Entry| fold(&e.name);
    match order {
        "modified" => {
            by(files, |e| e.modified, !ascending_flag);
            by(folders, |e| e.modified, !ascending_flag);
        }
        "created" => {
            by(files, |e| e.created, !ascending_flag);
            by(folders, |e| e.created, !ascending_flag);
        }
        "size" => {
            by(files, |e| e.size, !ascending_flag);
            by(folders, name, false);
        }
        _ => {
            by(files, name, ascending_flag);
            by(folders, name, ascending_flag);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn splitext_like_python() {
        for (name, ext) in [
            ("a.txt", ".txt"),
            ("a.tar.gz", ".gz"),
            (".bashrc", ""),
            ("..x", ""),
            ("noext", ""),
            ("a.", "."),
            ("..a.b", ".b"),
        ] {
            assert_eq!(splitext(name), ext, "{name}");
        }
    }

    fn listed(q: &Query) -> Value {
        let Ok(list) = list(q, q.path.as_deref().unwrap()) else {
            panic!("not listed")
        };
        list
    }

    /// `nulls` default arguments, then `last`.
    fn after(nulls: usize, last: Value) -> Vec<Value> {
        let mut v = vec![Value::Null; nulls];
        v.push(last);
        v
    }

    #[test]
    fn other_arguments_are_not_taken() {
        assert!(parse(&[]).is_some());
        let all = [
            json!("/x"),
            json!(true),
            json!(true),
            json!(["iso"]),
            json!(false),
            json!("name_asc"),
            json!("game"),
            json!(2),
            json!(50),
        ];
        assert!(parse(&all).is_some());
        assert!(parse(&[json!(1)]).is_none()); // path of another type
        assert_eq!(parse(&[json!("")]).unwrap().path, None); // home, as without one
        assert!(!parse(&after(1, json!(0))).unwrap().include_files); // as in Python
        assert!(parse(&after(1, json!(1))).unwrap().include_files);
        assert!(parse(&after(5, json!("name"))).is_none()); // no "_" in order_by
        assert!(parse(&after(7, json!(0))).is_none()); // page 0
    }

    #[test]
    fn lists_a_folder_like_decky() {
        let dir = std::env::temp_dir().join(format!("drl-fp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Zeta")).unwrap();
        std::fs::create_dir_all(dir.join("alpha")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join("b.ISO"), "12345").unwrap();
        std::fs::write(dir.join("a.txt"), "1").unwrap();
        let q = parse(&[
            json!(dir.to_string_lossy()),
            json!(true),
            json!(true),
            json!(["iso", "txt"]),
            json!(false),
            json!("name_asc"),
        ])
        .unwrap();
        let out = listed(&q);
        let names: Vec<&str> = out["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        // folders first; "name_asc" sorts descending in Decky (reverse=True)
        assert_eq!(names, ["Zeta", "alpha", "b.ISO", "a.txt"]);
        assert_eq!(out["total"], 4);
        assert_eq!(out["realpath"], json!(dir.to_string_lossy()));
        // a file stands for the folder it is in
        let Ok(same) = list(&q, &dir.join("b.ISO").to_string_lossy()) else {
            panic!("not listed")
        };
        assert_eq!(same, out);
        let b = &out["files"][2];
        assert_eq!(
            (b["isdir"].clone(), b["size"].clone()),
            (json!(false), json!(5))
        );

        // folders switched off: they count as files, filtered by extension (none here)
        let q = parse(&[
            json!(dir.to_string_lossy()),
            json!(true),
            json!(false),
            Value::Null,
            json!(true),
            json!("name_desc"),
            json!("a"),
            json!(1),
            json!(1),
        ])
        .unwrap();
        let out = listed(&q);
        assert_eq!(out["total"], 3); // "Zeta", "alpha", "a.txt" contain "a"
        assert_eq!(out["files"].as_array().unwrap().len(), 1);
        assert_eq!(out["files"][0]["isdir"], json!(false));

        // the filter is a regular expression, or else plain text
        for (filter, total) in [("^[ab]\\.", 2), ("(a", 0), ("\\.(?i:iso)$", 1)] {
            let mut args = after(6, json!(filter));
            args[0] = json!(dir.to_string_lossy());
            (args[1], args[2], args[4]) = (json!(true), json!(true), json!(false));
            args[5] = json!("name_desc");
            let files = listed(&parse(&args).unwrap())["files"].clone();
            let files = files.as_array().unwrap().iter();
            assert_eq!(
                files.filter(|f| f["isdir"] == false).count(),
                total,
                "{filter}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
        let Err(e) = list(&q, &dir.to_string_lossy()) else {
            panic!("the folder is gone")
        };
        assert_eq!(e.name, "FileNotFoundError");
    }
}
