//! Loader settings files (`<settings dir>/<name>.json`), compatible with Decky Loader's `SettingsManager`
//! (`backend/decky_loader/settings.py`, docs/compat/CONTRACT.md §6.1):
//!
//! - the file is created empty when missing and read on open;
//! - an unreadable file gives empty settings; other than in Decky, the next write keeps it as `<name>.json.broken`;
//! - every `set` rewrites the whole file like Python's `json.dump(indent=4, ensure_ascii=False)`, byte for byte,
//!   keeping key order;
//! - a write keeps the file's owner and mode, as Decky's write in place does: the core runs as root, the file is the
//!   user's.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::ser::{Formatter, PrettyFormatter, Serializer};
pub use serde_json::{Map, Value};

pub struct Settings {
    path: PathBuf,
    values: Map<String, Value>,
    /// What was in the file is not in `values`: it is kept next to it before anything is written.
    broken: bool,
}

impl Settings {
    /// Opens `<dir>/<name>.json`, creating `dir` and an empty file when missing.
    pub fn open(dir: &Path, name: &str) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("{name}.json"));
        let mut settings = Self {
            path,
            values: Map::new(),
            broken: false,
        };
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&settings.path)
        {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => settings.read(),
            Err(e) => return Err(e),
        }
        Ok(settings)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Re-reads the file. Like Decky, a missing or broken file only logs and leaves the settings empty.
    fn read(&mut self) {
        let read = || {
            let bytes = fs::read(&self.path).map_err(|e| e.to_string())?;
            parse(&bytes)
        };
        let mut found = read();
        // empty or cut off: a plugin may be writing it right now
        for _ in 0..3 {
            if found.as_ref().is_ok_and(|values| !values.is_empty()) {
                break;
            }
            if fs::metadata(&self.path).is_ok_and(|meta| !just_changed(&meta)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            found = read();
        }
        self.broken = found.is_err();
        self.values = found.unwrap_or_else(|e| {
            eprintln!("settings: cannot read {}: {e}", self.path.display());
            Map::new()
        });
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }

    pub fn all(&self) -> &Map<String, Value> {
        &self.values
    }

    /// Sets one key and writes the file, unless it already says so: the panel sets some keys at every start.
    pub fn set(&mut self, key: &str, value: Value) -> io::Result<()> {
        if !self.broken && self.values.get(key) == Some(&value) {
            return Ok(());
        }
        self.values.insert(key.to_owned(), value);
        self.commit()
    }

    /// Removes one key and writes the file.
    pub fn remove(&mut self, key: &str) -> io::Result<()> {
        self.values.shift_remove(key);
        self.commit()
    }

    /// Writes the file through a temporary file, so a crash never leaves it half written.
    pub fn commit(&mut self) -> io::Result<()> {
        if self.broken && self.path.exists() {
            let kept = self.path.with_extension("json.broken");
            fs::rename(&self.path, &kept)?;
            eprintln!("settings: the broken file is now {}", kept.display());
            self.broken = false;
        }
        let tmp = self.path.with_extension("json.tmp");
        let _ = fs::remove_file(&tmp); // the folder is the user's, who could have put a link there
        let mut file = fs::File::create_new(&tmp)?;
        // Decky writes in place: the file keeps its owner (the user's, mostly) and mode, also when root writes it
        if let Ok(meta) = fs::metadata(&self.path) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let _ = std::os::unix::fs::fchown(&file, Some(meta.uid()), Some(meta.gid())); // only root can give it away
            }
            file.set_permissions(meta.permissions())?;
        }
        file.write_all(&to_python_json(&Value::Object(self.values.clone())))?;
        file.sync_all()?;
        fs::rename(&tmp, &self.path)
    }
}

fn just_changed(meta: &fs::Metadata) -> bool {
    let age = meta.modified().ok().and_then(|at| at.elapsed().ok());
    age.is_none_or(|age| age < Duration::from_secs(1))
}

fn parse(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    if bytes.is_empty() {
        return Ok(Map::new()); // as `open` makes it: nothing was set yet
    }
    match serde_json::from_slice(bytes).map_err(|e| e.to_string())? {
        Value::Object(map) => Ok(map),
        // shortcut: Python would keep a non-object value and fail on the first get; treating it as empty is enough
        // until a real file like that shows up.
        other => Err(format!("expected an object, found {other}")),
    }
}

/// Serializes like Python's `json.dump(value, indent=4, ensure_ascii=False)`.
pub fn to_python_json(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    let mut ser = Serializer::with_formatter(
        &mut out,
        PythonFormatter(PrettyFormatter::with_indent(b"    ")),
    );
    serde::Serialize::serialize(value, &mut ser).expect("writing to a Vec cannot fail");
    out
}

struct PythonFormatter<'a>(PrettyFormatter<'a>);

impl Formatter for PythonFormatter<'_> {
    fn write_f64<W: ?Sized + Write>(&mut self, w: &mut W, v: f64) -> io::Result<()> {
        w.write_all(python_float_repr(v).as_bytes())
    }
    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_array(w)
    }
    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array(w)
    }
    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_array_value(w, first)
    }
    fn end_array_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array_value(w)
    }
    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object(w)
    }
    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object(w)
    }
    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_object_key(w, first)
    }
    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object_value(w)
    }
    fn end_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object_value(w)
    }
}

/// Python's `repr(float)`: shortest round-trip digits, positional for exponents -4..16, else `1e+16` style.
fn python_float_repr(v: f64) -> String {
    let sci = format!("{v:e}"); // shortest round-trip digits, e.g. "-1.2345e20", "1e-5"
    let (mantissa, exp) = sci.split_once('e').expect("{:e} always has an exponent");
    let exp: i32 = exp.parse().expect("integer exponent");
    let (sign, mantissa) = mantissa
        .strip_prefix('-')
        .map_or(("", mantissa), |m| ("-", m));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    if (-4..16).contains(&exp) {
        let point = exp + 1; // digits before the decimal point
        let body = if point <= 0 {
            format!("0.{}{digits}", "0".repeat((-point) as usize))
        } else if point as usize >= digits.len() {
            format!("{digits}{}.0", "0".repeat(point as usize - digits.len()))
        } else {
            format!(
                "{}.{}",
                &digits[..point as usize],
                &digits[point as usize..]
            )
        };
        format!("{sign}{body}")
    } else {
        let frac = if digits.len() > 1 {
            format!(".{}", &digits[1..])
        } else {
            String::new()
        };
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{sign}{}{frac}e{esign}{:02}", &digits[..1], exp.abs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_write_keeps_the_files_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("drl-settings-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut settings = Settings::open(&dir, "loader").unwrap();
        fs::set_permissions(settings.path(), fs::Permissions::from_mode(0o600)).unwrap();
        settings.set("a", Value::from(1)).unwrap();
        let mode = fs::metadata(settings.path()).unwrap().permissions().mode();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(mode & 0o777, 0o600);
    }

    /// A write puts a new file in place, so the old one does not stay.
    #[cfg(unix)]
    #[test]
    fn a_value_that_is_there_already_is_not_written_again() {
        use std::os::unix::fs::MetadataExt;
        let dir = std::env::temp_dir().join(format!("drl-settings-same-{}", std::process::id()));
        let mut settings = Settings::open(&dir, "loader").unwrap();
        settings.set("a", Value::from("x")).unwrap();
        let file = fs::File::open(settings.path()).unwrap(); // held, so its number is not used again
        let inode = || fs::metadata(dir.join("loader.json")).unwrap().ino();
        let before = file.metadata().unwrap().ino();
        let mut settings = Settings::open(&dir, "loader").unwrap();
        settings.set("a", Value::from("x")).unwrap();
        let same = inode();
        settings.set("a", Value::Null).unwrap();
        let changed = inode();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(same, before);
        assert_ne!(changed, before);
    }

    #[test]
    fn float_repr_matches_python() {
        for (v, want) in [
            (0.1, "0.1"),
            (1.0, "1.0"),
            (-2.5, "-2.5"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (1e16, "1e+16"),
            (3.0e15, "3000000000000000.0"),
            (123456789012345.6, "123456789012345.6"),
            (1.2345678901234568e20, "1.2345678901234568e+20"),
            (5e-324, "5e-324"),
            (-0.0, "-0.0"),
            (0.0, "0.0"),
        ] {
            assert_eq!(python_float_repr(v), want, "{v}");
        }
    }
}
