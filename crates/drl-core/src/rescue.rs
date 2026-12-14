//! The rescue page (docs/design/rescue.md): a plain web page for when Steam's interface or the panel is broken, opened in
//! Desktop Mode from the shortcut "DeckyReloaded – rescue". No script: every action is a form.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::{BodyExt, Limited};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{Value, json};

use crate::routes::Routes;
use crate::system::run;
use crate::updater::Place;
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
pub(crate) const SHORTCUT: &str = "decky-reloaded-rescue.desktop";
const SHORTCUT_TEXT: &str = include_str!("../../../dist/decky-reloaded-rescue.desktop");
/// The core has written the shortcut once; one the user deleted stays deleted.
const SHORTCUT_WRITTEN: &str = ".shortcut-written";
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
    let texts = Texts::new(routes, headers);
    let path = request.uri().path();
    let response = match (method, path) {
        (Method::GET, "/rescue/style.css") => {
            let mut response = Response::new(full(Bytes::from_static(STYLE.as_bytes())));
            let css = HeaderValue::from_static("text/css; charset=utf-8");
            response.headers_mut().insert(header::CONTENT_TYPE, css);
            response
        }
        (Method::GET, "/rescue") => {
            let result = result_line(&texts, request.uri().query().unwrap_or_default());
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
    fn new(routes: &Routes, headers: &HeaderMap) -> Self {
        let language = language(headers.get(header::ACCEPT_LANGUAGE));
        let file = routes
            .identity()
            .map(|i| i.files.join("locales").join(format!("{language}.json")));
        let own = file.and_then(|file| std::fs::read(file).ok());
        Self {
            language,
            own: own
                .and_then(|text| serde_json::from_slice(&text).ok())
                .unwrap_or_default(),
            english: serde_json::from_str(ENGLISH).unwrap_or_default(),
        }
    }

    /// Escaped; `key` as `Section.name`.
    fn get(&self, key: &str) -> String {
        let pointer = format!("/{}", key.replace('.', "/"));
        let text = [&self.own, &self.english]
            .into_iter()
            .find_map(|t| t.pointer(&pointer)?.as_str());
        escape(text.unwrap_or(key))
    }

    /// With `{{name}}` filled in, escaped.
    fn with(&self, key: &str, name: &str, value: &str) -> String {
        self.get(key)
            .replace(&format!("{{{{{name}}}}}"), &escape(value))
    }
}

/// The first language asked for that the panel has, by its whole tag or by its language (`pl` is `pl-PL`).
fn language(asked: Option<&HeaderValue>) -> &'static str {
    let asked = asked.and_then(|v| v.to_str().ok()).unwrap_or_default();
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

// ---- the page ----

/// What the page says after an action; the URL carries only these codes.
fn result_line(texts: &Texts, query: &str) -> Option<(bool, String)> {
    let (kind, code) = query.split('&').find_map(|part| part.split_once('='))?;
    let message = match (kind, code) {
        ("done", "report") => {
            let file = crate::plugins::lock(&LAST_REPORT)
                .clone()
                .unwrap_or_default();
            texts.with("Rescue.report_saved", "file", &file)
        }
        ("done", "off" | "on" | "all_off" | "all_on" | "safe_on" | "safe_off") => {
            let action = texts.get(&format!("Rescue.{}", button(code)));
            texts.get("Rescue.done").replace("{{action}}", &action)
        }
        ("failed", "busy" | "none" | "parked" | "not_ready" | "no_systemd") => {
            texts.get(&format!("Rescue.{}", refusal_key(code)))
        }
        ("failed", _) => texts.get("Rescue.failed"),
        _ => return None,
    };
    Some((kind == "done", message))
}

/// The text key of the button that does `action`.
fn button(action: &str) -> &'static str {
    match action {
        "off" => "turn_off",
        "on" => "turn_on",
        "all_off" => "all_off",
        "all_on" => "all_on",
        "safe_on" => "safe_on",
        _ => "safe_off",
    }
}

fn refusal_key(code: &str) -> &'static str {
    match code {
        "busy" => "busy",
        "none" => "switch_none",
        "parked" => "parked",
        "not_ready" => "not_ready",
        _ => "no_systemd",
    }
}

fn start_page(texts: &Texts, head: &str) -> String {
    let dir = if texts.language == "ar-AA" {
        "rtl"
    } else {
        "ltr"
    };
    format!(
        "<!DOCTYPE html>\n<html lang=\"{}\" dir=\"{dir}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\">{head}<title>{}</title>\
         <link rel=\"stylesheet\" href=\"/rescue/style.css\"></head><body><main><h1>{}</h1>",
        texts.language,
        texts.get("Rescue.title"),
        texts.get("Rescue.title"),
    )
}

const END: &str = "</main></body></html>\n";

/// One form with one button.
fn form(action: &str, label: &str, fields: &[(&str, &str)], disabled: bool) -> String {
    let mut out = String::from("<form method=\"post\" action=\"/rescue\">");
    for (name, value) in fields {
        let _ = write!(
            out,
            "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
            escape(value)
        );
    }
    let off = if disabled { " disabled" } else { "" };
    let _ = write!(
        out,
        "<button name=\"do\" value=\"{action}\"{off}>{label}</button></form>"
    );
    out
}

async fn page(routes: &Routes, texts: &Texts, result: &Option<(bool, String)>) -> String {
    let manager = routes.manager();
    let mut out = start_page(texts, "");
    if let Some((ok, message)) = result {
        let class = if *ok { "done" } else { "failed" };
        let _ = write!(
            out,
            "<p class=\"result {class}\" role=\"status\">{message}</p>"
        );
    }
    let _ = write!(
        out,
        "<p>{}</p><ul class=\"status\">",
        texts.get("Rescue.intro")
    );
    if let Some(identity) = routes.identity() {
        let version = identity.version.trim_start_matches('v');
        let _ = write!(
            out,
            "<li>{}</li>",
            texts.with("Rescue.version", "version", version)
        );
    }
    let panel = match routes.steam().panel_started() {
        Some(true) => "Rescue.panel_started",
        Some(false) => "Rescue.panel_not_started",
        None => "Rescue.panel_not_in_steam",
    };
    let _ = write!(out, "<li>{}</li>", texts.get(panel));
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
        let _ = write!(out, "<li><strong>{title}:</strong> {why}</li>");
    }
    let place = routes.updater().place();
    if let Some(place) = &place {
        if let Ok(version) = std::fs::read_to_string(place.dir.join(crate::updater::FAILED)) {
            let failed = texts.with("Rescue.update_failed", "version", version.trim());
            let _ = write!(out, "<li>{failed}</li>");
        }
        if run(&place.systemctl, &["is-failed", "--quiet", RESCUE_UNIT])
            .await
            .is_ok()
        {
            let _ = write!(out, "<li>{}</li>", texts.get("Rescue.rescue_failed"));
        }
    }
    let _ = write!(out, "</ul><h2>{}</h2>", texts.get("Rescue.plugins"));
    let ready = manager.ready();
    let mut plugins = manager.listed();
    plugins.sort_by_key(|(name, _, _)| name.to_lowercase());
    if !ready {
        let _ = write!(out, "<p>{}</p>", texts.get("Rescue.not_ready"));
    } else if plugins.is_empty() {
        let _ = write!(out, "<p>{}</p>", texts.get("Rescue.no_plugins"));
    }
    if ready {
        out.push_str("<ul class=\"plugins\">");
        for (name, version, off) in &plugins {
            let (action, label) = if *off {
                ("on", "turn_on")
            } else {
                ("off", "turn_off")
            };
            let label = texts.get(&format!("Rescue.{label}"));
            let _ = write!(
                out,
                "<li><span>{} <small>{}</small></span>{}</li>",
                escape(name),
                escape(version),
                form(action, &label, &[("plugin", name)], false)
            );
        }
        out.push_str("</ul><div class=\"row\">");
        for action in ["all_off", "all_on"] {
            out.push_str(&form(
                action,
                &texts.get(&format!("Rescue.{action}")),
                &[],
                false,
            ));
        }
        let safe = if safe_mode.is_null() {
            "safe_on"
        } else {
            "safe_off"
        };
        out.push_str(&form(
            safe,
            &texts.get(&format!("Rescue.{safe}")),
            &[],
            false,
        ));
        out.push_str("</div>");
    }
    let _ = write!(out, "<h2>{}</h2>", texts.get("Rescue.loader"));
    let kept = place.as_ref().and_then(|place| place.kept());
    match (&place, &kept) {
        (None, _) => {
            let _ = write!(
                out,
                "<p class=\"why\">{}</p>",
                texts.get("Rescue.no_systemd")
            );
        }
        (Some(_), None) => {
            let _ = write!(
                out,
                "<p class=\"why\">{}</p>",
                texts.get("Rescue.switch_none")
            );
        }
        (Some(_), Some(version)) => {
            out.push_str(&form(
                "rollback",
                &texts.with("Rescue.switch", "version", version),
                &[],
                false,
            ));
        }
    }
    out.push_str(&form(
        "decky",
        &texts.get("Rescue.decky"),
        &[],
        place.is_none(),
    ));
    out.push_str(&form("report", &texts.get("Rescue.report"), &[], false));
    out.push_str(END);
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
            None => failed("failed"),
        },
        "rollback" | "decky" => {
            let place = routes.updater().place();
            let refused = match &place {
                None => Some("no_systemd"),
                Some(place) => refusal(routes, place, action).await,
            };
            let (Some(place), None) = (place, refused) else {
                return failed(refused.unwrap_or("failed"));
            };
            if field("sure") != Some("1") {
                return html(confirmation(routes, texts, &place, action));
            }
            let command = if action == "rollback" {
                "rollback"
            } else {
                "uninstall"
            };
            tokio::spawn(switch(place, command));
            html(switching(texts, action))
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
        "decky" if beside_homebrew(routes, "homebrew-reloaded").exists() => Some("parked"),
        _ => None,
    }
}

/// `~/<name>`, next to `~/homebrew`.
fn beside_homebrew(routes: &Routes, name: &str) -> std::path::PathBuf {
    let home = routes.manager().home();
    home.parent().unwrap_or(&home).join(name)
}

fn confirmation(routes: &Routes, texts: &Texts, place: &Place, action: &str) -> String {
    let mut out = start_page(texts, "");
    if action == "rollback" {
        let version = place.kept().unwrap_or_default();
        let _ = write!(
            out,
            "<p>{}</p>",
            texts.with("Rescue.confirm_switch", "version", &version)
        );
        out.push_str(&form(
            action,
            &texts.with("Rescue.switch", "version", &version),
            &[("sure", "1")],
            false,
        ));
    } else {
        let _ = write!(out, "<p>{}</p>", texts.get("Rescue.confirm_decky"));
        let decky = beside_homebrew(routes, "homebrew-decky").join("services/PluginLoader");
        if !decky.exists() {
            let _ = write!(
                out,
                "<p class=\"result failed\">{}</p>",
                texts.get("Rescue.no_decky")
            );
        }
        out.push_str(&form(
            action,
            &texts.get("Rescue.decky"),
            &[("sure", "1")],
            false,
        ));
    }
    let _ = write!(
        out,
        "<p><a href=\"/rescue\">{}</a></p>{END}",
        texts.get("Rescue.cancel")
    );
    out
}

fn switching(texts: &Texts, action: &str) -> String {
    match action {
        "rollback" => {
            let mut out = start_page(
                texts,
                "<meta http-equiv=\"refresh\" content=\"20;url=/rescue\">",
            );
            let _ = write!(
                out,
                "<p role=\"status\">{}</p>{END}",
                texts.get("Rescue.switching")
            );
            out
        }
        _ => {
            let mut out = start_page(texts, "");
            let _ = write!(
                out,
                "<p role=\"status\">{}</p>{END}",
                texts.get("Rescue.to_decky")
            );
            out
        }
    }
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
    // the user the plugins run as, whose ~/homebrew the installer works on
    args.extend(crate::host_user::name().map(|user| format!("--setenv=SUDO_USER={user}")));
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

// ---- the shortcut ----

/// Writes the shortcut once for a loader updated by the panel, which the installer never ran for: into the application
/// menu and onto the desktop, as the Steam user. A shortcut the user deleted later stays deleted.
pub fn write_shortcut_once(dir: &Path) {
    let marker = dir.join(SHORTCUT_WRITTEN);
    if marker.exists() || !dir.join("app").join(SCRIPT).is_file() {
        return;
    }
    let Some(home) = crate::host_user::name().and_then(|user| crate::host_user::home(&user)) else {
        return;
    };
    let home = Path::new(&home);
    let desktop = desktop(home);
    let mut places = vec![vec![".local", "share", "applications"]];
    if home.join(desktop.join("/")).is_dir() {
        places.push(desktop.iter().map(String::as_str).collect());
    }
    for within in places {
        let written =
            crate::backup::write_new(home, &within, SHORTCUT, SHORTCUT_TEXT.as_bytes(), 0o755);
        if let Err(e) = written.or_else(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => Ok(()),
            _ => Err(e),
        }) {
            eprintln!(
                "core: cannot write the rescue shortcut into ~/{}: {e}",
                within.join("/")
            );
        }
    }
    if let Err(e) = std::fs::write(&marker, "") {
        eprintln!("core: cannot write {}: {e}", marker.display());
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
        let pick = |asked: &'static str| language(Some(&HeaderValue::from_static(asked)));
        assert_eq!(pick("pl,en;q=0.5"), "pl-PL");
        assert_eq!(pick("pt-PT"), "pt-PT");
        assert_eq!(pick("pt"), "pt-BR");
        assert_eq!(pick("xx, de-AT;q=0.8"), "de-DE");
        assert_eq!(pick("../../etc/passwd"), "en-US");
        assert_eq!(pick(""), "en-US");
        assert_eq!(language(None), "en-US");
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
    fn the_time_without_date() {
        assert_eq!(utc(0), "1970-01-01 00.00.00");
        assert_eq!(utc(1_765_000_000), "2025-12-06 05.46.40");
        assert_eq!(utc(951_782_400), "2000-02-29 00.00.00");
    }
}
