//! The rescue page (docs/design/rescue.md): a plain web page for when Steam's interface or the panel is broken, opened in
//! Desktop Mode from the shortcut "DeckyReloaded – rescue". No script: every action is a form.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::{BodyExt, Limited};
use hyper::body::Incoming;
use hyper::header::{self, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{Value, json};

use crate::requests::Identity;
use crate::routes::Routes;
use crate::system::run;
use crate::updater::{Fix, Place};
use crate::{Body, full, plain};

const STYLE: &str = include_str!("rescue.css");
/// Built in, so the page has its texts also when the version's files are broken.
const ENGLISH: &str = include_str!("../../../backend/decky_loader/locales/en-US.json");
/// The panel's languages. The page's language is only ever one of these, never a path from the request.
const LANGUAGES: [&str; 25] = [
    "ar-AA", "bg-BG", "cs-CZ", "de-DE", "el-GR", "en-US", "es-ES", "fi-FI", "fr-FR", "it-IT",
    "ja-JP", "ka-DZ", "ko-KR", "nl-NL", "pl-PL", "pt-BR", "pt-PT", "ro-RO", "ru-RU", "sq-AL",
    "sv-SE", "tr-TR", "uk-UA", "zh-CN", "zh-TW",
];
const LONGEST_FORM: usize = 4096;
/// Rollback and going back to Decky Loader stop the service, so they run as a unit of their own.
const RESCUE_UNIT: &str = "decky-reloaded-rescue";
const SCRIPT: &str = "decky-reloaded.sh";
/// A shortcut the core writes once.
struct Shortcut {
    name: &'static str,
    text: &'static str,
    /// Also on the desktop, not only in the application menu.
    on_desktop: bool,
    /// The core has written it: one the user deleted stays deleted.
    written: &'static str,
}
const SHORTCUTS: [Shortcut; 2] = [
    Shortcut {
        name: "decky-reloaded-rescue.desktop",
        text: include_str!("../../../dist/decky-reloaded-rescue.desktop"),
        on_desktop: true,
        written: ".shortcut-written",
    },
    Shortcut {
        name: "io.github.deckyreloaded.installer.desktop",
        text: include_str!("../../../dist/io.github.deckyreloaded.installer.desktop"),
        on_desktop: false,
        written: ".window-shortcut-written",
    },
];
/// More than `decky-reloaded.sh state` needs.
const STATE_LIMIT: Duration = Duration::from_secs(10);
const SECURITY: [(&str, &str); 5] = [
    (
        "content-security-policy",
        "default-src 'none'; style-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
    ),
    ("x-frame-options", "DENY"),
    // not no-referrer: then a browser sends the page's own form posts with `Origin: null`
    ("referrer-policy", "same-origin"),
    ("cache-control", "no-store"),
    ("x-content-type-options", "nosniff"),
];

/// The file of the last report saved from the page, for its result line.
static LAST_REPORT: Mutex<Option<String>> = Mutex::new(None);
/// Why the last check or update from the page did not work.
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// The page asks for this address until an update is over.
const UPDATING: &str = "/rescue?updating=1";

/// Everything under `/rescue`, for trusted peers only.
pub(crate) async fn answer(
    routes: &Routes,
    request: Request<Incoming>,
    port: u16,
) -> Response<Body> {
    let method = request.method().clone();
    if method != Method::GET && method != Method::POST {
        return plain(StatusCode::NOT_FOUND, "404: Not Found"); // as an OPTIONS elsewhere: no CORS
    }
    let headers = request.headers();
    if !ours(headers.get(header::HOST), port) {
        return secured(plain(StatusCode::FORBIDDEN, "Forbidden"));
    }
    let asked = headers.get(header::ACCEPT_LANGUAGE);
    let asked = asked.and_then(|v| v.to_str().ok()).unwrap_or_default();
    let texts = Texts::new(routes.identity().as_ref(), asked);
    let path = request.uri().path();
    let response = match (method, path) {
        (Method::GET, "/rescue/style.css") => {
            let mut response = Response::new(full(Bytes::from_static(STYLE.as_bytes())));
            let css = HeaderValue::from_static("text/css; charset=utf-8");
            response.headers_mut().insert(header::CONTENT_TYPE, css);
            response
        }
        (Method::GET, "/rescue") if request.uri().query() == Some("updating=1") => {
            if routes.updater().is_busy() {
                html(switching(&texts, "update"))
            } else if crate::plugins::lock(&LAST_ERROR).is_some() {
                see_other("failed=update")
            } else {
                see_other("")
            }
        }
        (Method::GET, "/rescue") => {
            let query = request.uri().query().unwrap_or_default();
            let result = result_line(routes, &texts, query);
            html(page(routes, &texts, &result).await)
        }
        (Method::POST, "/rescue") => {
            let origin = request.headers().get(header::ORIGIN);
            let site = request.headers().get("sec-fetch-site");
            let form = request.headers().get(header::CONTENT_TYPE);
            let form = form.and_then(|v| v.to_str().ok()).unwrap_or_default();
            if !ours_origin(origin, port)
                || site.is_some_and(|site| site != "same-origin")
                || !form.starts_with("application/x-www-form-urlencoded")
            {
                return secured(plain(StatusCode::FORBIDDEN, "Forbidden"));
            }
            match Limited::new(request.into_body(), LONGEST_FORM)
                .collect()
                .await
            {
                Ok(body) => act(routes, &texts, &fields(&body.to_bytes())).await,
                Err(_) => plain(StatusCode::BAD_REQUEST, "Bad Request"),
            }
        }
        _ => plain(StatusCode::NOT_FOUND, "404: Not Found"),
    };
    secured(response)
}

/// Exactly the loader's address: a name that a web page's DNS points at this device is not enough (DNS rebinding).
fn ours(host: Option<&HeaderValue>, port: u16) -> bool {
    let host = host.and_then(|h| h.to_str().ok()).unwrap_or_default();
    let host = host.to_ascii_lowercase();
    [format!("127.0.0.1:{port}"), format!("localhost:{port}")].contains(&host)
}

/// Sent by the page's own forms; a missing or `null` origin, as from a sandboxed document, is refused.
fn ours_origin(origin: Option<&HeaderValue>, port: u16) -> bool {
    let origin = origin.and_then(|o| o.to_str().ok()).unwrap_or_default();
    let origin = origin.to_ascii_lowercase();
    [
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ]
    .contains(&origin)
}

fn secured(mut response: Response<Body>) -> Response<Body> {
    for (name, value) in SECURITY {
        let out = response.headers_mut();
        out.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn html(text: String) -> Response<Body> {
    let mut response = Response::new(full(text.into()));
    let kind = HeaderValue::from_static("text/html; charset=utf-8");
    response.headers_mut().insert(header::CONTENT_TYPE, kind);
    response
}

fn see_other(query: &str) -> Response<Body> {
    let mut response = Response::new(full(Bytes::new()));
    *response.status_mut() = StatusCode::SEE_OTHER;
    let to = HeaderValue::from_str(&format!("/rescue?{query}"))
        .unwrap_or(HeaderValue::from_static("/rescue"));
    response.headers_mut().insert(header::LOCATION, to);
    response
}

/// For HTML text and attributes.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// `a=1&b=x+y` as pairs.
fn fields(body: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(body);
    let decoded = |part: &str| String::from_utf8(crate::net::unquote(&part.replace('+', " "))).ok();
    let pairs = text.split('&').filter_map(|pair| pair.split_once('='));
    pairs
        .filter_map(|(k, v)| Some((decoded(k)?, decoded(v)?)))
        .collect()
}

// ---- texts ----

/// The page's texts, from the `Rescue` and `SafeMode` sections of the panel's translations.
struct Texts {
    language: &'static str,
    own: Value,
    english: Value,
}

impl Texts {
    /// `asked`: languages as in `Accept-Language`.
    fn new(identity: Option<&Identity>, asked: &str) -> Self {
        let language = language(asked);
        let file = identity.map(|i| i.files.join("locales").join(format!("{language}.json")));
        let own = file.and_then(|file| std::fs::read(file).ok());
        Self {
            language,
            own: own
                .and_then(|text| serde_json::from_slice(&text).ok())
                .unwrap_or_default(),
            english: serde_json::from_str(ENGLISH).unwrap_or_default(),
        }
    }

    /// `key` as `Section.name`.
    fn raw(&self, key: &str) -> String {
        let pointer = format!("/{}", key.replace('.', "/"));
        let text = [&self.own, &self.english]
            .into_iter()
            .find_map(|t| t.pointer(&pointer)?.as_str());
        text.unwrap_or(key).to_owned()
    }

    /// Escaped.
    fn get(&self, key: &str) -> String {
        escape(&self.raw(key))
    }

    /// With `{{name}}` filled in, escaped.
    fn with(&self, key: &str, name: &str, value: &str) -> String {
        self.get(key)
            .replace(&format!("{{{{{name}}}}}"), &self.value(value))
    }

    /// A name or a version, escaped. Between Arabic words "1.0.0-pre.2" would be shown as "pre.2-1.0.0".
    fn value(&self, value: &str) -> String {
        let value = escape(value);
        if self.right_to_left() {
            format!("<bdi dir=\"ltr\">{value}</bdi>")
        } else {
            value
        }
    }

    fn right_to_left(&self) -> bool {
        self.language == "ar-AA"
    }
}

/// The first language asked for that the panel has, by its whole tag or by its language (`pl` is `pl-PL`).
fn language(asked: &str) -> &'static str {
    for tag in asked.split(',') {
        let tag = tag.split(';').next().unwrap_or_default().trim();
        let primary = tag.split('-').next().unwrap_or_default();
        let whole = LANGUAGES.iter().find(|l| l.eq_ignore_ascii_case(tag));
        let same = || {
            LANGUAGES
                .iter()
                .find(|l| !primary.is_empty() && l[..2].eq_ignore_ascii_case(primary))
        };
        if let Some(found) = whole.or_else(same) {
            return found;
        }
    }
    "en-US"
}

/// The message in Game Mode when the panel does not work with this Steam (message.js), in Steam's language. `fix`: `None`
/// when Steam is too old, and no version of the loader helps.
pub(crate) fn steam_message(
    identity: Option<&Identity>,
    language: &str,
    fix: Option<&Fix>,
) -> Value {
    let texts = Texts::new(identity, language);
    let Some(fix) = fix else {
        return json!({
            "title": texts.raw("SteamUpdate.old_title"),
            "lines": [texts.raw("SteamUpdate.old")],
            "close": texts.raw("PluginFacts.close"),
        });
    };
    let next = match fix {
        Fix::Version(version) => texts
            .raw("SteamUpdate.fix")
            .replace("{{version}}", version.trim_start_matches('v')),
        Fix::NotYet => texts.raw("SteamUpdate.no_fix"),
        Fix::Unknown => texts.raw("SteamUpdate.unknown"),
        Fix::Off => texts.raw("SteamUpdate.off"),
    };
    json!({
        "title": texts.raw("SteamUpdate.title"),
        "lines": [next, texts.raw("SteamUpdate.rescue")],
        "close": texts.raw("PluginFacts.close"),
    })
}

// ---- the page ----

/// What the page says after an action; the URL carries only these codes.
fn result_line(routes: &Routes, texts: &Texts, query: &str) -> Option<(bool, String)> {
    let (kind, code) = query.split('&').find_map(|part| part.split_once('='))?;
    let message = match (kind, code) {
        ("done", "report") => {
            let file = crate::plugins::lock(&LAST_REPORT)
                .clone()
                .unwrap_or_default();
            texts.with("Rescue.report_saved", "file", &file)
        }
        ("done", "check") => match routes.updater().newer() {
            Some(version) => texts.with(
                "PluginLoader.decky_update_available",
                "tag_name",
                version.trim_start_matches('v'),
            ),
            None => {
                let version = routes.identity().map(|i| i.version).unwrap_or_default();
                let version = version.trim_start_matches('v');
                texts.with("Updater.updates.lat_version", "ver", version)
            }
        },
        ("failed", "update") => {
            let reason = crate::plugins::lock(&LAST_ERROR).take()?;
            if reason == crate::updater::GITHUB_LIMIT {
                texts.get("Rescue.github_limit")
            } else {
                texts.with("Rescue.update_error", "reason", &reason)
            }
        }
        (
            "done",
            "off" | "on" | "all_off" | "all_on" | "safe_on" | "safe_off" | "uninstall" | "go_back",
        ) => {
            let action = texts.get(&button(code));
            texts.get("Rescue.done").replace("{{action}}", &action)
        }
        ("failed", "busy" | "none" | "not_ready" | "no_systemd") => {
            texts.get(&format!("Rescue.{}", refusal_key(code)))
        }
        ("failed", "report") => texts.get("SettingsGeneralIndex.report.failed"),
        ("failed", _) => texts.get("Rescue.failed"),
        _ => return None,
    };
    Some((kind == "done", message))
}

/// The text key of the button that does `action`.
fn button(action: &str) -> String {
    let own = match action {
        "uninstall" => return "PluginListIndex.uninstall".into(),
        "go_back" => return "GoBack.button".into(),
        "off" => "turn_off",
        "on" => "turn_on",
        "all_off" => "all_off",
        "all_on" => "all_on",
        "safe_on" => "safe_on",
        _ => "safe_off",
    };
    format!("Rescue.{own}")
}

fn refusal_key(code: &str) -> &'static str {
    match code {
        "busy" => "busy",
        "none" => "switch_none",
        "not_ready" => "not_ready",
        _ => "no_systemd",
    }
}

const LOGO: &str = "<svg class=\"logo\" width=\"80\" height=\"80\" viewBox=\"0 0 256 256\" aria-hidden=\"true\"><path d=\"M54 44A14 14 0 0 1 68 58V198A14 14 0 0 1 40 198V58A14 14 0 0 1 54 44ZM106 44H139A77 77 0 0 1 139 198V205Q139 216 129 211L94 190Q85 184 94 178L129 157Q139 152 139 163V170A49 49 0 0 0 139 72H106A14 14 0 0 1 106 44Z\"/></svg>";

fn start_page(texts: &Texts, head: &str) -> String {
    let dir = if texts.right_to_left() { "rtl" } else { "ltr" };
    format!(
        "<!DOCTYPE html>\n<html lang=\"{}\" dir=\"{dir}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\">{head}<title>{title}</title>\
         <link rel=\"stylesheet\" href=\"/rescue/style.css\"></head><body><main><h1>{title}</h1>",
        texts.language,
        title = texts.get("Rescue.title"),
    )
}

/// `side`: what stands under the name in the bar beside the page. It comes after the page, so in a narrow window the result
/// of an action is on top.
fn end_page(texts: &Texts, side: &str) -> String {
    format!(
        "</main><aside><div class=\"side\">{LOGO}<h2 class=\"name\">{}</h2>{side}</div></aside></body></html>\n",
        texts.get("Rescue.loader")
    )
}

/// The lines of the button's picture, 24 x 24.
fn icon(action: &str) -> &'static str {
    match action {
        "update" => "M12 3v12m-5-5 5 5 5-5M4 21h16",
        "check" => "M20 11A8 8 0 1 0 18 17M20 4v7h-7",
        "rollback" => "M4 8h15m-4-4 4 4-4 4M20 16H5m4-4-4 4 4 4",
        "decky" => "M9 5 4 10l5 5M4 10h11a5 5 0 0 1 0 10h-3",
        _ => "M6 3h8l4 4v14H6ZM9 12h6M9 16h6",
    }
}

/// One form with one button, with the attributes and the content of the button.
fn form(action: &str, fields: &[(&str, &str)], attributes: &str, content: &str) -> String {
    let mut out = String::from("<form method=\"post\" action=\"/rescue\">");
    for (name, value) in fields {
        let _ = write!(
            out,
            "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
            escape(value)
        );
    }
    let _ = write!(
        out,
        "<button name=\"do\" value=\"{action}\"{attributes}>{content}</button></form>"
    );
    out
}

/// A button of the bar beside the page, with its picture.
fn side_button(action: &str, label: &str, disabled: bool) -> String {
    let attributes = match action {
        _ if disabled => " disabled",
        "update" => " class=\"primary\"",
        _ => "",
    };
    let content = format!(
        "<svg width=\"20\" height=\"20\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" \
         aria-hidden=\"true\"><path d=\"{}\"/></svg><span>{label}</span>",
        icon(action)
    );
    form(action, &[], attributes, &content)
}

/// The version, whether the panel started, and what can be done with DeckyReloaded itself.
fn side(routes: &Routes, texts: &Texts, place: Option<&Place>) -> String {
    let mut out = String::from("<ul class=\"status\">");
    let (panel, dot) = match routes.steam().panel_started() {
        Some(true) => ("Rescue.panel_started", " good"),
        Some(false) => ("Rescue.panel_not_started", " bad"),
        None => ("Rescue.panel_not_in_steam", ""),
    };
    if let Some(identity) = routes.identity() {
        let version = identity.version.trim_start_matches('v');
        let version = texts.with("Rescue.version", "version", version);
        let _ = write!(out, "<li><span class=\"dot good\"></span>{version}</li>");
    }
    let _ = write!(
        out,
        "<li><span class=\"dot{dot}\"></span>{}</li></ul><div class=\"actions\">",
        texts.get(panel)
    );
    if let Some(version) = routes.updater().newer() {
        let version = version.trim_start_matches('v');
        let label = texts.with("PluginListIndex.update_to", "name", version);
        out.push_str(&side_button("update", &label, place.is_none()));
    }
    let label = texts.get("Updater.updates.check_button");
    out.push_str(&side_button("check", &label, place.is_none()));
    let why = match place.map(Place::kept) {
        None => Some("Rescue.no_systemd"),
        Some(None) => Some("Rescue.switch_none"),
        Some(Some(version)) => {
            let label = texts.with("Rescue.switch", "version", &version);
            out.push_str(&side_button("rollback", &label, false));
            None
        }
    };
    out.push_str(&side_button(
        "decky",
        &texts.get("Rescue.decky"),
        place.is_none(),
    ));
    out.push_str(&side_button("report", &texts.get("Rescue.report"), false));
    if let Some(why) = why {
        let _ = write!(out, "<p class=\"why\">{}</p>", texts.get(why));
    }
    out.push_str("</div>");
    out
}

async fn page(routes: &Routes, texts: &Texts, result: &Option<(bool, String)>) -> String {
    let manager = routes.manager();
    let place = routes.updater().place();
    let mut out = start_page(texts, "");
    let end = end_page(texts, &side(routes, texts, place.as_deref()));
    if let Some((ok, message)) = result {
        let class = if *ok { "done" } else { "failed" };
        let _ = write!(
            out,
            "<p class=\"result {class}\" role=\"status\">{message}</p>"
        );
    }
    let _ = write!(out, "<p class=\"lead\">{}</p>", texts.get("Rescue.intro"));
    let warn = |out: &mut String, text: &str| {
        let _ = write!(out, "<p class=\"result warning\">{text}</p>");
    };
    let safe_mode = manager.safe_mode.value();
    if let Some(reason) = safe_mode["reason"].as_str() {
        let why = match reason {
            "steam" | "user" => reason,
            _ => "loader",
        };
        let (title, why) = (
            texts.get("SafeMode.title"),
            texts.get(&format!("SafeMode.{why}")),
        );
        let plugin = safe_mode["plugin"].as_str();
        let plugin = plugin.map(|name| texts.with("SafeMode.plugin", "name", name));
        let plugin = plugin.unwrap_or_default();
        warn(
            &mut out,
            &format!("<strong>{title}:</strong> {why} {plugin}"),
        );
    }
    if let Some(port) = routes.steam().port_taken() {
        let taken = texts.with("Rescue.port_taken", "port", &port.to_string());
        warn(&mut out, &taken);
    }
    if let Some(place) = &place {
        if let Ok(version) = std::fs::read_to_string(place.dir.join(crate::updater::FAILED)) {
            let failed = texts.with("Rescue.update_failed", "version", version.trim());
            warn(&mut out, &failed);
        }
        if run(&place.systemctl, &["is-failed", "--quiet", RESCUE_UNIT])
            .await
            .is_ok()
        {
            warn(&mut out, &texts.get("Rescue.rescue_failed"));
        }
    }
    let _ = write!(
        out,
        "<div class=\"row\"><h2>{}</h2>",
        texts.get("Rescue.plugins")
    );
    if !manager.ready() {
        let _ = write!(out, "</div><p>{}</p>{end}", texts.get("Rescue.not_ready"));
        return out;
    }
    let safe = if safe_mode.is_null() {
        "safe_on"
    } else {
        "safe_off"
    };
    for action in ["all_off", "all_on", safe] {
        let label = texts.get(&format!("Rescue.{action}"));
        out.push_str(&form(action, &[], "", &label));
    }
    out.push_str("</div>");
    let mut plugins = manager.listed();
    plugins.sort_by_key(|(name, _, _)| name.to_lowercase());
    if plugins.is_empty() {
        let _ = write!(out, "<p>{}</p>", texts.get("Rescue.no_plugins"));
    }
    let kept = crate::previous::all(&manager.beside_plugins());
    out.push_str("<ul class=\"plugins\">");
    for (name, version, off) in &plugins {
        let (action, label, class) = if *off {
            ("on", "turn_on", " class=\"off\"")
        } else {
            ("off", "turn_off", "")
        };
        let label = texts.get(&format!("Rescue.{label}"));
        let shown = escape(name);
        let switch = format!(
            " class=\"switch\" role=\"switch\" aria-checked=\"{}\" aria-label=\"{shown}\" title=\"{label}\"",
            !off
        );
        let more = |action: &str, label: String| {
            form(action, &[("plugin", name)], " class=\"quiet\"", &label)
        };
        let back = kept[name].as_str().map(|version| {
            let label = texts.with("GoBack.menu", "version", version);
            more("go_back", label)
        });
        let _ = write!(
            out,
            "<li{class}><span>{shown} <small>{}</small></span><div class=\"row\">{}{}{}</div></li>",
            texts.value(version),
            back.unwrap_or_default(),
            more("uninstall", texts.get("PluginListIndex.uninstall")),
            form(
                action,
                &[("plugin", name)],
                &switch,
                &format!("<span>{label}</span>")
            )
        );
    }
    let _ = write!(out, "</ul>{end}");
    out
}

// ---- actions ----

async fn act(routes: &Routes, texts: &Texts, fields: &[(String, String)]) -> Response<Body> {
    let field = |name: &str| {
        fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    let Some(action) = field("do") else {
        return see_other("failed=failed");
    };
    let manager = routes.manager();
    let done = |code: &str| see_other(&format!("done={code}"));
    let failed = |code: &str| see_other(&format!("failed={code}"));
    match action {
        "off" | "on" => {
            let Some(name) = field("plugin") else {
                return failed("failed");
            };
            let route = match action {
                "off" => "utilities/disable_plugin",
                _ => "utilities/enable_plugin",
            };
            if !manager.ready() {
                return failed("not_ready");
            }
            let answer = manager.later(route, &[name.into()]);
            match answer {
                Some(answer) => match answer.await {
                    Ok(_) => done(action),
                    Err(_) => failed("failed"),
                },
                None => failed("failed"),
            }
        }
        "uninstall" | "go_back" => {
            if !manager.ready() {
                return failed("not_ready");
            }
            let Some(name) = field("plugin") else {
                return failed("failed");
            };
            let listed = manager.listed().into_iter().any(|(n, _, _)| n == name);
            let kept = crate::previous::all(&manager.beside_plugins());
            let version = kept[name].as_str();
            if !listed || (action == "go_back" && version.is_none()) {
                return failed("failed");
            }
            if field("sure") != Some("1") {
                return html(plugin_confirmation(texts, action, name, version));
            }
            let route = match action {
                "uninstall" => "utilities/uninstall_plugin",
                _ => "drl/go_back",
            };
            match routes.later(route, &[name.into()]) {
                Some(answer) => match answer.await {
                    Ok(_) => done(action),
                    Err(_) => failed("failed"),
                },
                None => failed("failed"),
            }
        }
        "all_off" | "all_on" => {
            if !manager.ready() {
                return failed("not_ready");
            }
            let on = action == "all_on";
            let route = if on {
                "utilities/enable_plugin"
            } else {
                "utilities/disable_plugin"
            };
            // queued at once, one queue per plugin, so they stop or start side by side
            let answers: Vec<_> = (manager.listed().into_iter())
                .filter(|(_, _, off)| *off == on)
                .filter_map(|(name, _, _)| manager.later(route, &[name.into()]))
                .collect();
            let mut worked = true;
            for answer in answers {
                worked &= answer.await.is_ok();
            }
            if worked {
                done(action)
            } else {
                failed("failed")
            }
        }
        "safe_on" if !manager.ready() => failed("not_ready"),
        "safe_on" => {
            manager.enter_safe_mode("user").await;
            done(action)
        }
        "safe_off" => match manager.leave_safe_mode(None) {
            Ok(()) => done(action),
            Err(_) => failed("failed"),
        },
        "report" => match report(routes).await {
            Some(file) => {
                *crate::plugins::lock(&LAST_REPORT) = Some(file);
                done("report")
            }
            None => failed("report"),
        },
        "check" => {
            let checking = routes.later("updater/check_for_updates", &[]);
            match (routes.updater().place(), checking) {
                (Some(_), Some(checking)) => match checking.await {
                    Ok(_) => done("check"),
                    Err(e) => {
                        *crate::plugins::lock(&LAST_ERROR) = Some(e.message);
                        failed("update")
                    }
                },
                (Some(_), None) => failed("not_ready"),
                (None, _) => failed("no_systemd"),
            }
        }
        "rollback" | "decky" | "update" => {
            let place = routes.updater().place();
            let refused = match &place {
                None => Some("no_systemd"),
                Some(place) => refusal(routes, place, action).await,
            };
            let (Some(place), None) = (place, refused) else {
                return failed(refused.unwrap_or("failed"));
            };
            if action == "update" {
                let updating = routes.later("updater/do_update", &[]);
                let (Some(_), Some(updating)) = (routes.updater().newer(), updating) else {
                    return failed("failed");
                };
                tokio::spawn(async move {
                    let result = updating.await;
                    *crate::plugins::lock(&LAST_ERROR) = result.err().map(|e| e.message);
                });
                return html(switching(texts, action));
            }
            if field("sure") != Some("1") {
                return html(confirmation(routes, texts, &place, action).await);
            }
            let command = if action == "rollback" {
                "rollback"
            } else {
                "uninstall"
            };
            tokio::spawn(switch(place, command));
            let removed = field("remove") == Some("1");
            html(switching(texts, if removed { "remove" } else { action }))
        }
        _ => failed("failed"),
    }
}

/// Why the version cannot be switched now, checked again by the script itself.
async fn refusal(routes: &Routes, place: &Place, action: &str) -> Option<&'static str> {
    let watching = run(
        &place.systemctl,
        &["is-active", "--quiet", "decky-reloaded-update"],
    )
    .await;
    if routes.updater().is_updating() || watching.is_ok() || place.lock_slots(false).is_none() {
        return Some("busy");
    }
    match action {
        "rollback" if place.kept().is_none() => Some("none"),
        _ => None,
    }
}

/// For the installer: the user the plugins run as, whose ~/homebrew it works on.
fn for_user() -> Option<String> {
    crate::host_user::name().map(|user| format!("SUDO_USER={user}"))
}

/// Why no loader would run after going back, for the page; `None`: Decky Loader can start again.
async fn why_not_decky(routes: &Routes, texts: &Texts, place: &Place) -> Option<String> {
    let script = place.dir.join("app").join(SCRIPT);
    let script = script.to_string_lossy();
    let user = for_user();
    let mut args: Vec<&str> = user.iter().map(String::as_str).collect();
    args.extend(["/bin/bash", &script, "state"]);
    let state = tokio::time::timeout(STATE_LIMIT, run("env", &args)).await;
    let state = state.unwrap_or_else(|_| Err("no answer".into()));
    let state = state.unwrap_or_else(|e| {
        eprintln!("core: the installer does not say whether Decky Loader can start again: {e}");
        String::new()
    });
    let value = |key: &str| {
        let mut lines = state.lines().filter_map(|line| line.split_once('='));
        lines.find(|(k, _)| *k == key).map(|(_, v)| v)
    };
    match (value("can_go_back"), value("decky"), value("why_not")) {
        (Some("yes"), _, _) => None,
        (_, Some("none"), _) => Some(texts.get("Rescue.no_decky")),
        (Some(_), _, Some(why)) => Some(escape(why)),
        _ => {
            let home = routes.manager().home();
            let beside = home.parent().unwrap_or(&home);
            let decky = beside.join("homebrew-decky/services/PluginLoader");
            (!decky.exists()).then(|| texts.get("Rescue.no_decky"))
        }
    }
}

fn plugin_confirmation(texts: &Texts, action: &str, name: &str, version: Option<&str>) -> String {
    let (question, why, label) = if action == "uninstall" {
        (
            texts.with("PluginLoader.plugin_uninstall.desc", "name", name),
            texts.get("CrashScreen.plugin_desc"),
            texts.get("PluginListIndex.uninstall"),
        )
    } else {
        let version = version.unwrap_or_default();
        let title = texts.with("GoBack.title", "name", name);
        (
            title.replace("{{version}}", &texts.value(version)),
            texts.with("GoBack.desc", "version", version),
            texts.get("GoBack.button"),
        )
    };
    let fields = [("plugin", name), ("sure", "1")];
    ask(
        texts,
        &question,
        Some(("why", why)),
        &form(action, &fields, " class=\"primary\"", &label),
    )
}

/// A page that asks before `yes` is done. `why`: a class and a line under the question.
fn ask(texts: &Texts, question: &str, why: Option<(&str, String)>, yes: &str) -> String {
    let mut out = start_page(texts, "");
    let _ = write!(out, "<p class=\"lead\">{question}</p>");
    if let Some((class, why)) = why {
        let _ = write!(out, "<p class=\"{class}\">{why}</p>");
    }
    let _ = write!(
        out,
        "<div class=\"row\">{yes}<a class=\"button quiet\" href=\"/rescue\">{}</a></div>{}",
        texts.get("Rescue.cancel"),
        end_page(texts, "")
    );
    out
}

async fn confirmation(routes: &Routes, texts: &Texts, place: &Place, action: &str) -> String {
    let mut fields = vec![("sure", "1")];
    let (question, label, why) = if action == "rollback" {
        let version = place.kept().unwrap_or_default();
        (
            texts.with("Rescue.confirm_switch", "version", &version),
            texts.with("Rescue.switch", "version", &version),
            None,
        )
    } else {
        let why = why_not_decky(routes, texts, place).await;
        if why.as_ref() == Some(&texts.get("Rescue.no_decky")) {
            fields.push(("remove", "1")); // for the words of the next page
            (
                texts.get("Rescue.confirm_remove"),
                texts.get("Rescue.remove"),
                why,
            )
        } else {
            (
                texts.get("Rescue.confirm_decky"),
                texts.get("Rescue.decky"),
                why,
            )
        }
    };
    let why = why.map(|why| ("result failed", why));
    let yes = form(action, &fields, " class=\"primary\"", &label);
    ask(texts, &question, why, &yes)
}

fn switching(texts: &Texts, action: &str) -> String {
    let (next, text) = match action {
        "update" => (Some(UPDATING), "Rescue.switching"),
        "rollback" => (Some("/rescue"), "Rescue.switching"),
        "remove" => (None, "Rescue.removing"),
        _ => (None, "Rescue.to_decky"),
    };
    let refresh = next
        .map(|next| format!("<meta http-equiv=\"refresh\" content=\"20;url={next}\">"))
        .unwrap_or_default();
    // no spinner on the page that does not come back
    let wait = next.map_or("", |_| "<div class=\"wait\"></div>");
    let mut out = start_page(texts, &refresh);
    let _ = write!(
        out,
        "<p class=\"lead\" role=\"status\">{}</p>{wait}{}",
        texts.get(text),
        end_page(texts, "")
    );
    out
}

/// Runs the installer of the version in use outside the loader's service, which it stops: as root, offline (it does not
/// replace itself with a downloaded one), its output in the journal under `decky-reloaded-rescue`.
async fn switch(place: Arc<Place>, command: &'static str) {
    tokio::time::sleep(Duration::from_secs(1)).await; // the page is sent first
    let _ = run(&place.systemctl, &["reset-failed", RESCUE_UNIT]).await; // a failed one from before keeps its name
    let script = place.dir.join("app").join(SCRIPT);
    let mut args = vec![
        format!("--unit={RESCUE_UNIT}"),
        "--description=DeckyReloaded rescue".into(),
        "--setenv=DRL_INSTALLER_UPDATED=1".into(), // offline: the version's own installer, not a downloaded one
    ];
    args.extend(for_user().map(|user| format!("--setenv={user}")));
    args.extend([
        "/bin/bash".into(),
        script.to_string_lossy().into_owned(),
        command.into(),
    ]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Err(e) = run(&place.systemd_run, &args).await {
        eprintln!("core: the rescue page cannot run {command}: {e}");
    }
}

/// Saves a full report; its file.
async fn report(routes: &Routes) -> Option<String> {
    let manager = routes.manager();
    let identity = routes.identity();
    let version = identity.map(|i| i.version).unwrap_or_default();
    let time = now().await;
    let safe_mode = match manager.safe_mode.value() {
        Value::Null => "off".to_string(),
        on => format!("on, {on}"),
    };
    let text = format!(
        "DeckyReloaded problem report from the rescue page, {time}\nVersion: {version}\nSafe mode: {safe_mode}\n\nSteam's window: {}",
        routes.steam().health(),
    );
    let plugins: Vec<Value> = (manager.listed().into_iter())
        .map(|(name, version, off)| json!({"name": name, "version": version, "disabled": off}))
        .collect();
    let logs = manager.home().join("logs");
    let saving = move || {
        crate::report::save(
            &logs,
            crate::report::Kind::Full,
            &time,
            &text,
            &plugins.into(),
        )
    };
    let saved = tokio::task::spawn_blocking(saving).await.ok()?;
    match saved {
        Ok(path) => Some(path.to_string_lossy().into_owned()),
        Err(e) => {
            eprintln!("core: the rescue page cannot save a report: {e}");
            None
        }
    }
}

/// `YYYY-MM-DD HH.MM.SS`, local time as the panel's reports have it; in UTC when `date` cannot tell.
async fn now() -> String {
    if let Ok(time) = run("date", &["+%Y-%m-%d %H.%M.%S"]).await {
        return time;
    }
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    utc(seconds.as_secs())
}

fn utc(seconds: u64) -> String {
    let (days, day) = (seconds / 86400, seconds % 86400);
    // days to a date in the Gregorian calendar (H. Hinnant's `civil_from_days`)
    let z = days + 719_468;
    let (era, of_era) = (z / 146_097, z % 146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * of_year + 2) / 153;
    let d = of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let (h, min, s) = (day / 3600, day % 3600 / 60, day % 60);
    format!("{year:04}-{month:02}-{d:02} {h:02}.{min:02}.{s:02}")
}

// ---- the shortcuts ----

/// Writes the shortcuts once for a loader updated by the panel, which the installer never ran for, as the Steam user. One
/// the user deleted later stays deleted.
pub fn write_shortcuts_once(dir: &Path) {
    let user = crate::host_user::name();
    if let Some(home) = user.and_then(|user| crate::host_user::home(&user)) {
        write_shortcuts_into(dir, Path::new(&home));
    }
}

fn write_shortcuts_into(dir: &Path, home: &Path) {
    if !dir.join("app").join(SCRIPT).is_file() {
        return;
    }
    let desktop = desktop(home);
    for shortcut in SHORTCUTS {
        let marker = dir.join(shortcut.written);
        if marker.exists() {
            continue;
        }
        let mut places = vec![vec![".local", "share", "applications"]];
        if shortcut.on_desktop && home.join(desktop.join("/")).is_dir() {
            places.push(desktop.iter().map(String::as_str).collect());
        }
        for within in places {
            let (name, text) = (shortcut.name, shortcut.text.as_bytes());
            let written = crate::backup::write_new(home, &within, name, text, 0o755);
            if let Err(e) = written
                && e.kind() != std::io::ErrorKind::AlreadyExists
            {
                eprintln!("core: cannot write {name} into ~/{}: {e}", within.join("/"));
            }
        }
        if let Err(e) = std::fs::write(&marker, "") {
            eprintln!("core: cannot write {}: {e}", marker.display());
        }
    }
}

/// The desktop folder below `home`, as its parts: `XDG_DESKTOP_DIR` from `~/.config/user-dirs.dirs`, else `Desktop`.
fn desktop(home: &Path) -> Vec<String> {
    let dirs = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    let set = dirs
        .lines()
        .find_map(|line| line.trim().strip_prefix("XDG_DESKTOP_DIR="));
    let below = set
        .map(|v| v.trim_matches('"'))
        .and_then(|v| v.strip_prefix("$HOME/"));
    let parts = below.unwrap_or("Desktop").split('/');
    let parts: Vec<String> = parts
        .filter(|p| !["", ".", ".."].contains(p))
        .map(str::to_owned)
        .collect();
    if parts.is_empty() {
        vec!["Desktop".into()]
    } else {
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_is_only_ever_a_known_one() {
        let pick = language;
        assert_eq!(pick("pl,en;q=0.5"), "pl-PL");
        assert_eq!(pick("pt-PT"), "pt-PT");
        assert_eq!(pick("pt"), "pt-BR");
        assert_eq!(pick("xx, de-AT;q=0.8"), "de-DE");
        assert_eq!(pick("../../etc/passwd"), "en-US");
        assert_eq!(pick(""), "en-US");
    }

    #[test]
    fn only_the_loaders_own_address() {
        let host = |h: &'static str| ours(Some(&HeaderValue::from_static(h)), 1337);
        assert!(host("127.0.0.1:1337") && host("localhost:1337") && host("LOCALHOST:1337"));
        assert!(!host("127.0.0.2:1337") && !host("127.0.0.1") && !host("evil.example:1337"));
        assert!(!ours(None, 1337));
        let origin = |o: &'static str| ours_origin(Some(&HeaderValue::from_static(o)), 1337);
        assert!(origin("http://127.0.0.1:1337") && origin("http://localhost:1337"));
        assert!(
            !origin("null") && !origin("https://127.0.0.1:1337") && !origin("http://evil.example")
        );
        assert!(!ours_origin(None, 1337));
    }

    #[test]
    fn forms_and_escaping() {
        let parsed = fields(b"do=off&plugin=A+b%26c&broken");
        assert_eq!(
            parsed,
            [
                ("do".into(), "off".into()),
                ("plugin".into(), "A b&c".into())
            ]
        );
        assert_eq!(escape("<script>\"'&"), "&lt;script&gt;&quot;&#39;&amp;");
    }

    #[test]
    fn the_desktop_folder_stays_in_home() {
        let home = std::env::temp_dir().join(format!("drl-rescue-desktop-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".config")).unwrap();
        assert_eq!(desktop(&home), ["Desktop"]);
        let dirs = home.join(".config/user-dirs.dirs");
        std::fs::write(&dirs, "XDG_DESKTOP_DIR=\"$HOME/Pulpit\"\n").unwrap();
        assert_eq!(desktop(&home), ["Pulpit"]);
        std::fs::write(&dirs, "XDG_DESKTOP_DIR=\"$HOME/../../etc\"\n").unwrap();
        assert_eq!(desktop(&home), ["etc"]);
        std::fs::write(&dirs, "XDG_DESKTOP_DIR=\"/etc\"\n").unwrap();
        assert_eq!(desktop(&home), ["Desktop"]);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn each_shortcut_is_written_once() {
        let home =
            std::env::temp_dir().join(format!("drl-rescue-shortcuts-{}", std::process::id()));
        let dir = home.join("var");
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::create_dir_all(home.join("Desktop")).unwrap();
        let [rescue, window] =
            SHORTCUTS.map(|s| home.join(".local/share/applications").join(s.name));
        write_shortcuts_into(&dir, &home);
        assert!(
            !rescue.exists() && !window.exists(),
            "a version without the installer"
        );
        std::fs::write(dir.join("app").join(SCRIPT), "").unwrap();
        // a version before this one wrote the rescue one, and the user deleted it
        std::fs::write(dir.join(".shortcut-written"), "").unwrap();
        write_shortcuts_into(&dir, &home);
        assert!(!rescue.exists());
        assert_eq!(std::fs::read_to_string(&window).unwrap(), SHORTCUTS[1].text);
        std::fs::remove_file(&window).unwrap();
        std::fs::remove_file(dir.join(".shortcut-written")).unwrap();
        write_shortcuts_into(&dir, &home);
        assert!(rescue.exists() && !window.exists());
        let on_desktop: Vec<_> = std::fs::read_dir(home.join("Desktop"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(on_desktop.len(), 1);
        assert_eq!(on_desktop[0].file_name(), SHORTCUTS[0].name);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn the_time_without_date() {
        assert_eq!(utc(0), "1970-01-01 00.00.00");
        assert_eq!(utc(1_765_000_000), "2025-12-06 05.46.40");
        assert_eq!(utc(951_782_400), "2000-02-29 00.00.00");
    }
}
