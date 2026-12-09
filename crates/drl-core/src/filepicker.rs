//! `utilities/filepicker_ls`, as the backend does it (`utilities.py`, `Utilities.filepicker_ls`; CONTRACT.md §3.3).
//! `parse` returns `None` for arguments it does not take on (a regex filter, unusual types): the backend answers.

use std::cmp::Ordering;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use serde_json::{Value, json};

pub struct Query {
    path: Option<String>,
    include_files: bool,
    include_folders: bool,
    include_ext: Option<Vec<String>>,
    include_hidden: bool,
    order: String,
    ascending_flag: bool,
    /// Literal text: Python's `re.search` of a pattern without special characters is a substring search.
    filter_for: Option<String>,
    page: u64,
    max: u64,
}

/// Positional arguments, with the backend's defaults.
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
    let flag = |i: usize, default: bool| match args.get(i) {
        None => Some(default),
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    };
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
    const SPECIAL: &[char] = &[
        '.', '^', '$', '*', '+', '?', '{', '}', '[', ']', '\\', '|', '(', ')',
    ];
    if filter_for.as_deref().is_some_and(|f| f.contains(SPECIAL)) {
        return None;
    }
    Some(Query {
        path: opt_str(arg(0))?,
        include_files: flag(1, true)?,
        include_folders: flag(2, true)?,
        include_ext,
        include_hidden: flag(4, false)?,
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

/// `None` when the folder cannot be listed: the backend answers with its own error.
pub fn list(q: &Query, home: impl FnOnce() -> Option<String>) -> Option<Value> {
    let path = match &q.path {
        Some(p) => p.clone(),
        None => home()?,
    };
    let dir = std::fs::canonicalize(&path).ok()?;
    let mut files = vec![];
    let mut folders = vec![];
    for item in std::fs::read_dir(&dir).ok()? {
        let Ok(item) = item else { continue };
        // a name that is not UTF-8 reaches the frontend differently from the backend's JSON: leave the folder to it
        let name = item.file_name().into_string().ok()?;
        let full = dir.join(&name);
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
        files.retain(|e| e.name.contains(f.as_str()));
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
    Some(json!({"realpath": path, "files": all[start..end.max(start)], "total": all.len()}))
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

/// The backend's ordering: stable sorts, where `reverse=True` keeps equal entries in their original order.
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

    /// `nulls` default arguments, then `last`.
    fn after(nulls: usize, last: Value) -> Vec<Value> {
        let mut v = vec![Value::Null; nulls];
        v.push(last);
        v
    }

    #[test]
    fn arguments_the_backend_must_handle() {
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
        assert!(parse(&after(1, json!(1))).is_none()); // a number for a flag
        assert!(parse(&after(6, json!("a.*"))).is_none()); // a regex filter
        assert!(parse(&after(5, json!("name"))).is_none()); // no "_" in order_by
        assert!(parse(&after(7, json!(0))).is_none()); // page 0
    }

    #[test]
    fn lists_a_folder_like_the_backend() {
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
        let out = list(&q, || None).unwrap();
        let names: Vec<&str> = out["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        // folders first; "name_asc" sorts descending in the backend (reverse=True)
        assert_eq!(names, ["Zeta", "alpha", "b.ISO", "a.txt"]);
        assert_eq!(out["total"], 4);
        assert_eq!(out["realpath"], json!(dir.to_string_lossy()));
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
        let out = list(&q, || None).unwrap();
        assert_eq!(out["total"], 3); // "Zeta", "alpha", "a.txt" contain "a"
        assert_eq!(out["files"].as_array().unwrap().len(), 1);
        assert_eq!(out["files"][0]["isdir"], json!(false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
