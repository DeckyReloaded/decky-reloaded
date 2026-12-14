//! The panel's and the plugins' files over HTTP (CONTRACT.md §3.1), as aiohttp's `FileResponse` sends them. Other
//! than in Decky, a request cannot leave the folder it names: there `/plugins/<name>/data//etc/shadow` is answered, by root and without the token.

use std::fs::{self, File, Metadata};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::Frame;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use tokio::sync::mpsc;

use crate::net::unquote;
use crate::requests::allow_steam;
use crate::routes::Routes;
use crate::{Body, full};

/// Read at once from a file.
const CHUNK: usize = 256 * 1024;

/// A file someone asks for.
#[derive(Debug, PartialEq)]
struct Wanted {
    folder: PathBuf,
    /// Below `folder`, not checked yet.
    path: String,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Normal,
    /// The type does not come from the name, and a missing one is an empty translation.
    Locale,
    /// Sent without CORS and without `Cache-Control`.
    Static,
    /// The whole plugin in one script.
    Bundle,
    /// A plugin's `assets` (also as `dist/assets`) or `data`, which may hold what it downloaded: a document from there
    /// runs sandboxed, in an origin of its own, so it cannot use the rescue page (docs/design/rescue.md). Steam's imports
    /// ignore this.
    Sandboxed,
}

/// `None`: no such file here, `refusals.rs` answers.
pub(crate) async fn answer<B>(routes: &Routes, request: &Request<B>) -> Option<Response<Body>> {
    if ![Method::GET, Method::HEAD].contains(request.method()) {
        return None;
    }
    let headers = request.headers();
    let wanted = wanted(routes, request.uri().path(), headers)?;
    let (method, headers) = (request.method().clone(), headers.clone());
    let origin = headers.get(header::ORIGIN).cloned();
    let kind = wanted.kind;
    let reading = move || respond(&wanted, &method, &headers);
    let mut response = tokio::task::spawn_blocking(reading).await.ok()??;
    if !matches!(kind, Kind::Static | Kind::Bundle) {
        let value = HeaderValue::from_static("no-cache");
        response.headers_mut().insert(header::CACHE_CONTROL, value);
    }
    if kind != Kind::Static {
        allow_steam(response.headers_mut(), origin);
    }
    if kind == Kind::Sandboxed {
        let out = response.headers_mut();
        out.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox"),
        );
        out.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
    }
    Some(response)
}

fn wanted(routes: &Routes, path: &str, headers: &HeaderMap) -> Option<Wanted> {
    let mut parts = path.strip_prefix('/')?.splitn(2, '/');
    let (first, rest) = (parts.next()?, parts.next()?);
    let bundled = |name: &str, kind| {
        Some(Wanted {
            folder: routes.identity()?.files.join(name),
            path: decoded(rest)?,
            kind,
        })
    };
    match first {
        "frontend" => bundled("static", Kind::Normal),
        "static" => bundled("static", Kind::Static),
        "locales" if routes.is_authorized(headers) => bundled("locales", Kind::Locale),
        "plugins" => {
            let (name, rest) = rest.split_once('/')?;
            let folder = routes.manager().folder(&decoded(name)?)?;
            let in_plugin = routes.manager().plugins_dir().join(&folder);
            if rest == "frontend_bundle" {
                return routes.is_authorized(headers).then_some(Wanted {
                    folder: in_plugin.join("dist"),
                    path: "index.js".into(),
                    kind: Kind::Bundle,
                });
            }
            let (kind, path) = rest.split_once('/')?;
            let path = decoded(path)?;
            let (folder, kind) = match kind {
                // `dist/assets/…` is the same file as `assets/…`, so it is sent the same way
                "dist" if below(Path::new(""), &path).is_some_and(|p| p.starts_with("assets")) => {
                    (in_plugin.join("dist"), Kind::Sandboxed)
                }
                "dist" => (in_plugin.join("dist"), Kind::Normal),
                "assets" => (in_plugin.join("dist/assets"), Kind::Sandboxed),
                "data" => {
                    let data = routes.manager().home().join("data").join(&folder);
                    (data, Kind::Sandboxed)
                }
                _ => return None,
            };
            Some(Wanted { folder, path, kind })
        }
        _ => None,
    }
}

/// `None`: not UTF-8.
fn decoded(path: &str) -> Option<String> {
    String::from_utf8(unquote(path)).ok()
}

/// `None`: the path leaves the folder. A link in the folder may lead out of it: plugins link files there.
fn below(folder: &Path, path: &str) -> Option<PathBuf> {
    if path.contains('\0') {
        return None;
    }
    let mut inside = PathBuf::new();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(name) => inside.push(name),
            Component::CurDir => {}
            Component::ParentDir if inside.pop() => {}
            _ => return None,
        }
    }
    Some(folder.join(inside))
}

/// `None`: a bundle that cannot be read.
fn respond(wanted: &Wanted, method: &Method, headers: &HeaderMap) -> Option<Response<Body>> {
    let status = |status: StatusCode| {
        let mut response = Response::new(full(Bytes::new()));
        *response.status_mut() = status;
        Some(response)
    };
    let Some(path) = below(&wanted.folder, &wanted.path) else {
        return status(StatusCode::NOT_FOUND);
    };
    match wanted.kind {
        Kind::Locale if !path.exists() => {
            let mut response = Response::new(full("{}".into()));
            let json = HeaderValue::from_static("application/json; charset=utf-8");
            response.headers_mut().insert(header::CONTENT_TYPE, json);
            return Some(response);
        }
        Kind::Bundle => {
            // Python opens it as text, which makes every line end `\n`
            let mut text = String::new();
            let mut file = open(&wanted.folder, &path).ok()?;
            file.read_to_string(&mut text).ok()?;
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            let mut response = Response::new(full(text.into()));
            let script = HeaderValue::from_static("application/javascript; charset=utf-8");
            response.headers_mut().insert(header::CONTENT_TYPE, script);
            return Some(response);
        }
        _ => {}
    }
    let opened = match packed(&path, headers) {
        Some((file, encoding)) => fs::metadata(&file).map(|meta| (file, meta, Some(encoding))),
        None => fs::metadata(&path).map(|meta| (path.clone(), meta, None)),
    };
    let (file, meta, encoding) = match opened {
        Ok((_, meta, _)) if !meta.is_file() => return status(StatusCode::FORBIDDEN),
        Ok(found) => found,
        Err(e) => return status(refusal(&e)),
    };
    let size = meta.len();
    let (etag, modified) = version(&meta);
    if changed(headers, &etag, modified) {
        return status(StatusCode::PRECONDITION_FAILED);
    }
    let mut response = Response::new(full(Bytes::new()));
    let out = response.headers_mut();
    out.insert(header::ETAG, HeaderValue::from_str(&etag).ok()?);
    let date = HeaderValue::from_str(&httpdate::fmt_http_date(modified)).ok()?;
    out.insert(header::LAST_MODIFIED, date);
    if unchanged(headers, &etag, modified) {
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        return Some(response);
    }
    let (start, length) = match range(headers, &etag, modified, size) {
        Range::Whole => (0, size),
        Range::Part(start, length) => {
            let value = format!("bytes {start}-{}/{size}", start + length - 1);
            let value = HeaderValue::from_str(&value).ok()?;
            out.insert(header::CONTENT_RANGE, value);
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            (start, length)
        }
        Range::Wrong => {
            let mut response = status(StatusCode::RANGE_NOT_SATISFIABLE)?;
            let value = HeaderValue::from_str(&format!("bytes */{size}")).ok()?;
            response.headers_mut().insert(header::CONTENT_RANGE, value);
            return Some(response);
        }
    };
    let mut opened = match open(&wanted.folder, &file) {
        Ok(file) => file,
        Err(e) => return status(refusal(&e)),
    };
    let out = response.headers_mut();
    let kind = match wanted.kind {
        Kind::Locale => "application/json",
        _ => content_type(&path),
    };
    out.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    out.insert(header::CONTENT_LENGTH, length.into());
    if let Some(encoding) = encoding {
        let encoding = HeaderValue::from_static(encoding);
        out.insert(header::CONTENT_ENCODING, encoding);
        let vary = HeaderValue::from_static("Accept-Encoding");
        out.insert(header::VARY, vary);
    }
    if method == Method::GET && length > 0 {
        opened.seek(SeekFrom::Start(start)).ok()?;
        *response.body_mut() = streamed(opened, length);
    }
    Some(response)
}

/// A link may lead out of the folder, but only to what everyone may read or the Steam user's own files: `data` is the
/// user's, and these files are sent to everyone on this device.
fn open(folder: &Path, path: &Path) -> std::io::Result<File> {
    let file = File::open(path)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        let users = crate::host_user::ids().is_some_and(|(uid, _)| uid == meta.uid());
        if meta.mode() & 0o004 == 0 && !users {
            let real = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
            if !real.starts_with(fs::canonicalize(folder)?) {
                return Err(ErrorKind::PermissionDenied.into());
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = folder;
    Ok(file)
}

fn refusal(e: &std::io::Error) -> StatusCode {
    match e.kind() {
        ErrorKind::PermissionDenied => StatusCode::FORBIDDEN,
        _ => StatusCode::NOT_FOUND,
    }
}

/// `<file>.br` or `<file>.gz` next to the file, for who can read it.
fn packed(path: &Path, headers: &HeaderMap) -> Option<(PathBuf, &'static str)> {
    let accepted = headers.get(header::ACCEPT_ENCODING)?.to_str().ok()?;
    let accepted = accepted.to_ascii_lowercase();
    let mut kinds = [("br", "br"), ("gzip", "gz")].into_iter();
    kinds.find_map(|(encoding, extension)| {
        let mut file = path.as_os_str().to_owned();
        file.push(format!(".{extension}"));
        let is_file = fs::symlink_metadata(&file).is_ok_and(|meta| meta.is_file());
        (accepted.contains(encoding) && is_file).then_some((file.into(), encoding))
    })
}

/// `ETag` and `Last-Modified`, in whole seconds, rounded up as aiohttp does.
fn version(meta: &Metadata) -> (String, SystemTime) {
    let changed = meta.modified().ok();
    let changed = changed.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    let changed = changed.unwrap_or_default();
    let etag = format!("\"{:x}-{:x}\"", changed.as_nanos(), meta.len());
    let up = u64::from(changed.subsec_nanos() > 0);
    let seconds = Duration::from_secs(changed.as_secs() + up);
    (etag, UNIX_EPOCH + seconds)
}

fn text(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

/// Not the version the request was made for.
fn changed(headers: &HeaderMap, etag: &str, modified: SystemTime) -> bool {
    if let Some(known) = text(headers, header::IF_MATCH) {
        return !known.split(',').any(|e| ["*", etag].contains(&e.trim()));
    }
    let since = text(headers, header::IF_UNMODIFIED_SINCE);
    let since = since.and_then(|date| httpdate::parse_http_date(date).ok());
    since.is_some_and(|since| modified > since)
}

fn unchanged(headers: &HeaderMap, etag: &str, modified: SystemTime) -> bool {
    if let Some(known) = text(headers, header::IF_NONE_MATCH) {
        let mut known = known.split(',').map(str::trim);
        return known.any(|e| e == "*" || e.strip_prefix("W/").unwrap_or(e) == etag);
    }
    let since = text(headers, header::IF_MODIFIED_SINCE);
    let since = since.and_then(|date| httpdate::parse_http_date(date).ok());
    since.is_some_and(|since| modified <= since)
}

#[derive(Debug, PartialEq)]
enum Range {
    Whole,
    /// Start and length.
    Part(u64, u64),
    Wrong,
}

/// One range, as players of music and video ask; several at once are refused, as in aiohttp.
fn range(headers: &HeaderMap, etag: &str, modified: SystemTime, size: u64) -> Range {
    let Some(asked) = text(headers, header::RANGE) else {
        return Range::Whole;
    };
    if let Some(of) = text(headers, header::IF_RANGE)
        && of != etag
        && (of.starts_with('"') || httpdate::parse_http_date(of).is_ok_and(|date| date < modified))
    {
        return Range::Whole; // the file has changed since
    }
    let ends = asked.strip_prefix("bytes=").and_then(|r| r.split_once('-'));
    let (start, end) = match ends {
        Some(("", last)) => match last.parse::<u64>() {
            Ok(last) => (size.saturating_sub(last), size),
            Err(_) => return Range::Wrong,
        },
        Some((start, "")) => match start.parse::<u64>() {
            Ok(start) => (start, size),
            Err(_) => return Range::Wrong,
        },
        Some((start, end)) => match (start.parse::<u64>(), end.parse::<u64>()) {
            (Ok(start), Ok(end)) => (start, end.saturating_add(1).min(size)),
            _ => return Range::Wrong,
        },
        None => return Range::Wrong,
    };
    match start < end {
        true => Range::Part(start, end - start),
        false => Range::Wrong,
    }
}

// ---- the body ----

/// A file's part, read on its own thread as fast as the other side takes it. When reading fails the body ends too
/// early, which hyper tells the other side by closing the connection.
fn streamed(mut file: File, mut left: u64) -> Body {
    let (tx, parts) = mpsc::channel(2);
    tokio::task::spawn_blocking(move || {
        while left > 0 {
            let mut part = vec![0; left.min(CHUNK as u64) as usize];
            match file.read(&mut part) {
                Ok(read @ 1..) => part.truncate(read),
                _ => break,
            }
            left -= part.len() as u64;
            if tx.blocking_send(part.into()).is_err() {
                break; // nobody listens any more
            }
        }
    });
    Parts(parts).map_err(|never| match never {}).boxed()
}

struct Parts(mpsc::Receiver<Bytes>);

impl hyper::body::Body for Parts {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let part = std::task::ready!(self.0.poll_recv(cx));
        Poll::Ready(part.map(|part| Ok(Frame::data(part))))
    }
}

/// By the name's extension, as Python's `mimetypes` without the system's files.
fn content_type(path: &Path) -> &'static str {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let extension = match name.trim_start_matches('.').rsplit_once('.') {
        Some((_, extension)) => extension.to_ascii_lowercase(),
        None => String::new(),
    };
    let mut types = TYPES.iter();
    let found = types.find(|(_, extensions)| extensions.split(' ').any(|e| e == extension));
    found.map_or("application/octet-stream", |(kind, _)| kind)
}

#[rustfmt::skip]
const TYPES: &[(&str, &str)] = &[
    ("application/epub+zip", "epub"),
    ("application/gzip", "gz svgz tgz taz tz"),
    ("application/json", "json"),
    ("application/manifest+json", "webmanifest"),
    ("application/msword", "doc dot wiz"),
    ("application/n-quads", "nq"),
    ("application/n-triples", "nt"),
    ("application/oda", "oda"),
    ("application/ogg", "ogx"),
    ("application/pdf", "pdf"),
    ("application/pkcs7-mime", "p7c"),
    ("application/postscript", "ps ai eps"),
    ("application/trig", "trig"),
    ("application/vnd.apple.mpegurl", "m3u m3u8"),
    ("application/vnd.ms-excel", "xls xlb"),
    ("application/vnd.ms-fontobject", "eot"),
    ("application/vnd.ms-powerpoint", "ppt pot ppa pps pwz"),
    ("application/vnd.oasis.opendocument.graphics", "odg"),
    ("application/vnd.oasis.opendocument.presentation", "odp"),
    ("application/vnd.oasis.opendocument.spreadsheet", "ods"),
    ("application/vnd.oasis.opendocument.text", "odt"),
    ("application/vnd.openxmlformats-officedocument.presentationml.presentation", "pptx"),
    ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx"),
    ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "docx"),
    ("application/vnd.rar", "rar"),
    ("application/wasm", "wasm"),
    ("application/x-7z-compressed", "7z"),
    ("application/x-bcpio", "bcpio"),
    ("application/x-brotli", "br"),
    ("application/x-bzip2", "bz2 tbz2"),
    ("application/x-cpio", "cpio"),
    ("application/x-csh", "csh"),
    ("application/x-debian-package", "deb"),
    ("application/x-dvi", "dvi"),
    ("application/x-gtar", "gtar"),
    ("application/x-hdf", "hdf"),
    ("application/x-hdf5", "h5"),
    ("application/x-httpd-php", "php"),
    ("application/x-latex", "latex"),
    ("application/x-mif", "mif"),
    ("application/x-netcdf", "cdf nc"),
    ("application/x-pkcs12", "p12 pfx"),
    ("application/x-pn-realaudio", "ram"),
    ("application/x-python-code", "pyc pyo"),
    ("application/x-rpm", "rpm"),
    ("application/x-sh", "sh"),
    ("application/x-shar", "shar"),
    ("application/x-shockwave-flash", "swf"),
    ("application/x-sv4cpio", "sv4cpio"),
    ("application/x-sv4crc", "sv4crc"),
    ("application/x-tar", "tar"),
    ("application/x-tcl", "tcl"),
    ("application/x-tex", "tex"),
    ("application/x-texinfo", "texi texinfo"),
    ("application/x-troff", "roff t tr"),
    ("application/x-troff-man", "man"),
    ("application/x-troff-me", "me"),
    ("application/x-troff-ms", "ms"),
    ("application/x-ustar", "ustar"),
    ("application/x-wais-source", "src"),
    ("application/x-xz", "xz txz"),
    ("application/xml", "xsl rdf wsdl xpdl"),
    ("application/yaml", "yaml yml"),
    ("application/zip", "zip"),
    ("audio/3gpp", "3gp 3gpp"),
    ("audio/3gpp2", "3g2 3gpp2"),
    ("audio/aac", "aac adts loas ass"),
    ("audio/basic", "au snd"),
    ("audio/flac", "flac"),
    ("audio/matroska", "mka"),
    ("audio/mp4", "m4a"),
    ("audio/mpeg", "mp3 mp2"),
    ("audio/ogg", "ogg"),
    ("audio/opus", "opus"),
    ("audio/vnd.wave", "wav"),
    ("audio/webm", "weba"),
    ("audio/x-aiff", "aif aifc aiff"),
    ("audio/x-pn-realaudio", "ra"),
    ("font/otf", "otf"),
    ("font/ttf", "ttf"),
    ("font/woff", "woff"),
    ("font/woff2", "woff2"),
    ("image/avif", "avif"),
    ("image/bmp", "bmp"),
    ("image/emf", "emf"),
    ("image/fits", "fits"),
    ("image/g3fax", "g3"),
    ("image/gif", "gif"),
    ("image/heic", "heic"),
    ("image/heif", "heif"),
    ("image/ief", "ief"),
    ("image/jp2", "jp2"),
    ("image/jpeg", "jpg jpe jpeg"),
    ("image/jpm", "jpm"),
    ("image/jpx", "jpx"),
    ("image/png", "png"),
    ("image/svg+xml", "svg"),
    ("image/t38", "t38"),
    ("image/tiff", "tiff tif"),
    ("image/tiff-fx", "tfx"),
    ("image/vnd.microsoft.icon", "ico"),
    ("image/webp", "webp"),
    ("image/wmf", "wmf"),
    ("image/x-cmu-raster", "ras"),
    ("image/x-portable-anymap", "pnm"),
    ("image/x-portable-bitmap", "pbm"),
    ("image/x-portable-graymap", "pgm"),
    ("image/x-portable-pixmap", "ppm"),
    ("image/x-rgb", "rgb"),
    ("image/x-xbitmap", "xbm"),
    ("image/x-xpixmap", "xpm"),
    ("image/x-xwindowdump", "xwd"),
    ("message/rfc822", "eml mht mhtml nws"),
    ("model/gltf+json", "gltf"),
    ("model/gltf-binary", "glb"),
    ("model/stl", "stl"),
    ("text/css", "css"),
    ("text/csv", "csv"),
    ("text/html", "html htm"),
    ("text/javascript", "js mjs"),
    ("text/markdown", "md markdown"),
    ("text/n3", "n3"),
    ("text/plain", "txt bat c h ksh pl srt"),
    ("text/richtext", "rtx"),
    ("text/rtf", "rtf"),
    ("text/tab-separated-values", "tsv"),
    ("text/vtt", "vtt"),
    ("text/x-python", "py"),
    ("text/x-rst", "rst"),
    ("text/x-setext", "etx"),
    ("text/x-sgml", "sgm sgml"),
    ("text/x-vcard", "vcf"),
    ("text/xml", "xml"),
    ("video/matroska", "mkv"),
    ("video/matroska-3d", "mk3d"),
    ("video/mp4", "mp4"),
    ("video/mpeg", "mpeg m1v mpa mpe mpg"),
    ("video/ogg", "ogv"),
    ("video/quicktime", "mov qt"),
    ("video/vnd.avi", "avi"),
    ("video/webm", "webm"),
    ("video/x-m4v", "m4v"),
    ("video/x-ms-wmv", "wmv"),
    ("video/x-sgi-movie", "movie"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_request_leaves_its_folder() {
        let folder = Path::new("/data/a");
        let in_folder =
            |path: &str| below(folder, path).map(|p| p.strip_prefix(folder).unwrap().to_owned());
        assert_eq!(in_folder("x/../y.png"), Some("y.png".into()));
        assert_eq!(in_folder("./x//y..png"), Some("x/y..png".into()));
        for path in ["/etc/passwd", "../b/x", "x/../../b", "..", "a\0b"] {
            assert_eq!(in_folder(path), None, "{path}");
        }
        assert_eq!(
            decoded("..%2f%2Fetc/%C5%BC%zz").as_deref(),
            Some("..//etc/ż%zz")
        );
        assert_eq!(decoded("%ff"), None);
    }

    /// Run with `owners.rs`'s by scripts/dev/check-rust.sh.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root"]
    fn links_to_files_only_their_owners_may_read_are_refused() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = std::env::temp_dir().join(format!("drl-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let folder = root.join("data");
        fs::create_dir_all(&folder).unwrap();
        for (name, mode) in [("secret", 0o600), ("public", 0o644), ("data/own", 0o600)] {
            fs::write(root.join(name), name).unwrap();
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(mode)).unwrap();
        }
        symlink(root.join("secret"), folder.join("a")).unwrap();
        symlink(root.join("public"), folder.join("b")).unwrap();
        let opened = ["a", "b", "own"].map(|name| open(&folder, &folder.join(name)).is_ok());
        assert_eq!(opened, [false, true, true]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ranges() {
        let modified = UNIX_EPOCH + Duration::from_secs(1000);
        let ask = |value: &str, of: Option<&str>| {
            let mut headers = HeaderMap::new();
            headers.insert(header::RANGE, value.parse().unwrap());
            if let Some(of) = of {
                headers.insert(header::IF_RANGE, of.parse().unwrap());
            }
            range(&headers, "\"tag\"", modified, 100)
        };
        assert_eq!(ask("bytes=0-", None), Range::Part(0, 100));
        assert_eq!(ask("bytes=-200", None), Range::Part(0, 100));
        assert_eq!(
            ask("bytes=99-18446744073709551615", None),
            Range::Part(99, 1)
        );
        for wrong in [
            "bytes=100-",
            "bytes=-0",
            "bytes=-",
            "bytes=a-b",
            "lines=0-1",
            "bytes=5-4",
        ] {
            assert_eq!(ask(wrong, None), Range::Wrong, "{wrong}");
        }
        assert_eq!(ask("bytes=0-0", Some("\"tag\"")), Range::Part(0, 1));
        assert_eq!(ask("bytes=0-0", Some("\"old\"")), Range::Whole);
    }

    #[test]
    fn types_by_extension() {
        for (name, kind) in [
            ("a.JS", "text/javascript"),
            ("a.b.webm", "video/webm"),
            (".png", "application/octet-stream"),
            ("png", "application/octet-stream"),
            ("a.woff2", "font/woff2"),
        ] {
            assert_eq!(content_type(Path::new(name)), kind, "{name}");
        }
    }
}
