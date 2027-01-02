//! Steam's interface over the Chrome DevTools Protocol (docs/design/steam.md): puts the panel into Steam's window, again
//! when that reloads, and runs what the panel and plugins ask for in its tabs (`injector.py`).

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use hyper::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio_tungstenite::tungstenite::Message;

use crate::legacy::truthy;
use crate::manager::Manager;
use crate::net::{self, Client};
use crate::plugins::lock;
use crate::requests::Call;
use crate::rescue::steam_message;
use crate::routes::RouteError;
use crate::system::{Task, run};
use crate::updater::{Failure, Fix, Updater};
use crate::ws;

/// What the core knows of Steam's browser: where it answers (opened by `.cef-enable-remote-debugging`), the origin of its
/// page and the tab the panel goes into. A copy of `steam.json` in the service's working folder may change it
/// (docs/design/steam.md, "What the core looks for").
const BUNDLED: &str = include_str!("steam.json");
const OVERRIDE: &str = "steam.json";
/// Steam's window ending again within this time is one more crash in a row.
const CRASH_LOOP: Duration = Duration::from_secs(60);
/// How long the panel may take for each plugin when it loads them one by one: a second of waiting and the loading.
const ONE_BY_ONE: Duration = Duration::from_secs(3);
/// After this many more crashes in a row the plugins are held back (safe mode); one more gets the loader's fallback script,
/// the last before it gives up.
const CRASHES_BEFORE_FALLBACK: u32 = 2;
const CRASHES_BEFORE_GIVING_UP: u32 = 4;
/// How often Steam's window is asked whether it still runs, and how long it may take to answer. Time the device was
/// asleep does not count.
const ASK_EVERY: Duration = Duration::from_secs(5);
const HANGS_AFTER: Duration = Duration::from_secs(60);
const DEVTOOLS_PORT: u16 = 8097;
/// How long a call of the panel or a plugin waits for Steam's browser to list its tabs; Decky waits for ever.
const PATIENCE: Duration = Duration::from_secs(30);
/// How long connecting to a tab, and a question to it, may take; not a script the caller waits for.
const OPEN_LIMIT: Duration = Duration::from_secs(10);
const ASK_LIMIT: Duration = Duration::from_secs(30);
/// Steam answering without the panel's tab for this long is logged again and again at most this often, and another tab
/// of Steam's page with Steam's interface is tried.
const NO_TAB_AFTER: Duration = Duration::from_secs(30);
const NO_TAB_LOG_EVERY: Duration = Duration::from_secs(10 * 60);
/// The panel says it started (`drl/panel_ready`) within this time of being put in, or it is logged and `without_panel`
/// looks for the reason.
const PANEL_STARTS_IN: Duration = Duration::from_secs(60);
const STATE: &str = include_str!("steam_state.js");
const MESSAGE: &str = include_str!("message.js");

pub(crate) struct Known {
    port: u16,
    pub(crate) origin: String,
    titles: Vec<String>,
    urls: Vec<String>,
}

/// The bundled table, with what the override changes if the result is valid.
pub(crate) fn known() -> &'static Known {
    static KNOWN: OnceLock<Known> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let bundled: Value = serde_json::from_str(BUNDLED).expect("the bundled steam.json is JSON");
        let changed = read_override(Path::new(OVERRIDE));
        let known = changed.map(|changed| Known::merged(&bundled, &changed));
        match known {
            Some(Ok(known)) => {
                eprintln!("core: what the core knows of Steam comes from {OVERRIDE}");
                known
            }
            Some(Err(e)) => {
                eprintln!("core: {OVERRIDE} is ignored: {e}");
                Known::parse(&bundled).expect("the bundled steam.json is valid")
            }
            None => Known::parse(&bundled).expect("the bundled steam.json is valid"),
        }
    })
}

/// `None`: there is none, or one anybody but the service's own user could have written.
fn read_override(path: &Path) -> Option<Value> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let refuse = |why: &str| {
        eprintln!("core: {OVERRIDE} is ignored: {why}");
        None
    };
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return refuse("not a small file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != nix::unistd::geteuid().as_raw() || meta.mode() & 0o022 != 0 {
            return refuse("others than the service's user may change it");
        }
    }
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<Value>(&text) {
        Ok(value) if value.is_object() => Some(value),
        _ => refuse("not a JSON object"),
    }
}

impl Known {
    fn merged(bundled: &Value, changed: &Value) -> Result<Self, String> {
        let mut merged = bundled.clone();
        for (key, value) in changed.as_object().into_iter().flatten() {
            merged[key] = value.clone();
        }
        Self::parse(&merged)
    }

    fn parse(data: &Value) -> Result<Self, String> {
        if data["format"] != 1 {
            return Err("not format 1".into());
        }
        let port = data["cdp_port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok());
        let port = port.filter(|p| *p > 0).ok_or("cdp_port is not a port")?;
        let origin = data["origin"].as_str().unwrap_or_default();
        let host = origin.strip_prefix("https://").unwrap_or_default();
        let plain = |c: char| c.is_ascii_alphanumeric() || ".-:".contains(c);
        if host.is_empty() || !host.chars().all(plain) {
            return Err("origin is not https://<host>".into());
        }
        let texts = |key: &str, valid: &dyn Fn(&str) -> bool| -> Result<Vec<String>, String> {
            let all = data[key].as_array().filter(|all| !all.is_empty());
            let all = all.ok_or(format!("{key} is not a list"))?;
            let texts = all.iter().filter_map(Value::as_str).filter(|t| valid(t));
            let texts: Vec<String> = texts.map(str::to_owned).collect();
            match texts.len() == all.len() {
                true => Ok(texts),
                false => Err(format!("{key} has a wrong entry")),
            }
        };
        Ok(Self {
            port,
            origin: origin.to_owned(),
            titles: texts("panel_titles", &|t| !t.is_empty())?,
            urls: texts("panel_urls", &|u| u.starts_with("https://"))?,
        })
    }
}

#[derive(Clone, Debug)]
struct Tab {
    title: String,
    id: String,
    url: String,
    socket: String,
}

impl Tab {
    /// The one the panel lives in.
    fn is_steam(&self) -> bool {
        let known = known();
        known
            .urls
            .iter()
            .any(|page| self.url.contains(page.as_str()))
            && known.titles.contains(&self.title)
    }

    /// An empty leftover. Closing anything else tends to crash Steam.
    fn is_leftover(&self) -> bool {
        let empty = ["about:blank", "data:text/html,%3Cbody%3E%3C%2Fbody%3E"];
        let big_picture = ["Valve Steam Gamepad/default", "Valve%20Steam%20Gamepad"];
        self.title.is_empty()
            || !known().titles.contains(&self.title)
                && empty.iter().any(|url| self.url.contains(url))
                && !big_picture.iter().any(|url| self.url.contains(url))
    }
}

#[derive(Clone)]
pub struct Steam {
    address: Arc<str>,
    manager: Manager,
    /// The connection to the panel's tab, while there is one.
    main: Arc<Mutex<Option<Session>>>,
    devtools: Arc<Mutex<Option<AbortHandle>>>,
    health: Arc<Mutex<Health>>,
    updater: Updater,
    client: Client,
    /// `PANEL_STARTS_IN`, except in tests.
    starts_in: Duration,
    /// The start of Steam that got the message about a panel that does not work.
    told: Arc<Mutex<Option<SteamStart>>>,
}

/// Steam's process; `None` when it cannot be told, then the loader's own start counts.
type SteamStart = Option<String>;

impl Steam {
    pub(crate) fn new(manager: Manager, updater: Updater, client: Client) -> Self {
        Self {
            address: format!("localhost:{}", known().port).into(),
            manager,
            main: Arc::default(),
            devtools: Arc::default(),
            health: Arc::default(),
            updater,
            client,
            starts_in: PANEL_STARTS_IN,
            told: Arc::default(),
        }
    }

    pub(crate) fn at(self, address: &str, starts_in: Duration) -> Self {
        Self {
            address: address.into(),
            starts_in,
            ..self
        }
    }

    // ---- routes ----

    /// `None`: not one of these, or with other arguments.
    pub(crate) fn call(
        &self,
        client: &Client,
        route: &str,
        args: &[Value],
    ) -> Option<impl Future<Output = Result<Value, RouteError>> + Send + 'static + use<>> {
        let call = match (route, args) {
            ("utilities/execute_in_tab", [Value::String(tab), wait, Value::String(code)]) => {
                Ask::Execute(tab.clone(), truthy(wait), code.clone())
            }
            ("utilities/inject_css_into_tab", [Value::String(tab), Value::String(css)]) => {
                Ask::AddCss(tab.clone(), css.clone())
            }
            ("utilities/remove_css_from_tab", [Value::String(tab), Value::String(id)]) => {
                Ask::RemoveCss(tab.clone(), id.clone())
            }
            ("utilities/get_tab_id", [Value::String(tab)]) => Ask::Id(tab.clone()),
            ("instrumentation/resolve_scope", [key]) if key.is_i64() => {
                Ask::Scope(lock(&self.main).clone()?, key.as_i64()?)
            }
            ("utilities/enable_rdt", []) => Ask::DevTools(client.clone()),
            ("utilities/disable_rdt", []) => Ask::NoDevTools,
            _ => return None,
        };
        let me = self.clone();
        Some(async move {
            me.answer(call).await.map_err(|message| RouteError {
                name: "SteamError",
                message,
            })
        })
    }

    async fn answer(&self, call: Ask) -> Result<Value, String> {
        match call {
            Ask::Execute(tab, wait, code) => {
                let result = match self.tab(&tab).await {
                    Ok(tab) => evaluate_once(&tab, &code, wait).await,
                    Err(e) => Err(e),
                };
                Ok(match result {
                    Ok(result) if result.get("exceptionDetails").is_some() => {
                        json!({"success": false, "result": result})
                    }
                    Ok(result) => json!({"success": true, "result": result["result"]["value"]}),
                    // Decky tries to send the exception itself, so there the call never ends
                    Err(e) => json!({"success": false, "result": e}),
                })
            }
            Ask::AddCss(tab, css) => {
                let id = random_id();
                // as in Decky the text is put in as it is, so a plugin's `${…}` and `\` keep their meaning
                let code = format!(
                    "(function() {{\n    const style = document.createElement('style');\n    \
                     style.id = \"{id}\";\n    document.head.append(style);\n    \
                     style.textContent = `{css}`;\n}})()"
                );
                self.change(&tab, &code).await?;
                Ok(id.into())
            }
            Ask::RemoveCss(tab, id) => {
                let code = format!(
                    "(function() {{\n    let style = document.getElementById(\"{id}\");\n\n    \
                     if (style.nodeName.toLowerCase() == 'style')\n        \
                     style.parentNode.removeChild(style);\n}})()"
                );
                self.change(&tab, &code).await.map(|()| Value::Null)
            }
            Ask::Id(tab) => Ok(self.tab(&tab).await?.id.into()),
            Ask::Scope(session, key) => {
                let _loading = self.panel_reads(false); // the panel asks for these while it starts
                resolve_scope(&session, key).await.map(|()| Value::Null)
            }
            Ask::DevTools(client) => {
                let me = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = me.connect_devtools(&client).await {
                        eprintln!("core: cannot connect to React DevTools: {e}");
                    }
                });
                Ok(Value::Null)
            }
            Ask::NoDevTools => {
                self.stop_devtools_proxy();
                let tab = self.steam_tab().await?;
                self.close_leftovers().await;
                let session = Session::open(&tab.socket).await?.0;
                session.send("Runtime.evaluate", evaluation("location.reload();", false));
                Ok(Value::Null)
            }
        }
    }

    async fn change(&self, tab: &str, code: &str) -> Result<(), String> {
        let result = evaluate_once(&self.tab(tab).await?, code, false).await?;
        match result.get("exceptionDetails") {
            Some(e) => Err(e["exception"]["description"]
                .as_str()
                .unwrap_or("the script failed")
                .to_owned()),
            None => Ok(()),
        }
    }

    // ---- tabs ----

    /// Waits for Steam, at most `PATIENCE`.
    async fn tabs(&self) -> Result<Vec<Tab>, String> {
        let waiting = async {
            loop {
                match self.list().await {
                    Some(tabs) => return tabs,
                    None => tokio::time::sleep(Duration::from_secs(1)).await,
                }
            }
        };
        let waited = tokio::time::timeout(PATIENCE, waiting).await;
        waited.map_err(|_| format!("Steam's browser did not answer in {PATIENCE:?}"))?
    }

    /// `None`: Steam does not answer (yet).
    async fn list(&self) -> Option<Result<Vec<Tab>, String>> {
        let asked = tokio::time::timeout(Duration::from_secs(3), list(&self.address)).await;
        asked.ok()?.ok()
    }

    async fn tab(&self, title: &str) -> Result<Tab, String> {
        let mut tabs = self.tabs().await?.into_iter();
        let tab = tabs.find(|tab| tab.title == title);
        tab.ok_or_else(|| format!("Tab {title} not found"))
    }

    async fn steam_tab(&self) -> Result<Tab, String> {
        let tab = self.tabs().await?.into_iter().find(Tab::is_steam);
        tab.ok_or_else(|| "GamepadUI Tab not found".to_owned())
    }

    async fn close_leftovers(&self) {
        for tab in self.tabs().await.unwrap_or_default() {
            if tab.is_leftover()
                && let Ok((session, _)) = Session::open(&tab.socket).await
            {
                session.send("Page.close", json!({}));
            }
        }
    }

    // ---- the panel ----

    /// Puts the panel into Steam once the plugins are started, and again after every reload and restart of Steam.
    pub fn keep_panel(&self) {
        let me = self.clone();
        tokio::spawn(async move {
            while !me.manager.ready() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let mut crashes = Crashes::default();
            let (mut missing, mut taken) = (Missing::default(), Missing::default());
            loop {
                let Some(tab) = me.panel_tab(&mut missing, &mut taken).await else {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                };
                let ended = match Session::open(&tab.socket).await {
                    Ok((session, events)) => {
                        let asking = session.clone();
                        tokio::select! {
                            ended = me.stay(session, events, crashes.in_a_row) => ended,
                            since = asking.hangs(ASK_EVERY, HANGS_AFTER) => Ended::Hung(since),
                        }
                    }
                    Err(e) => {
                        eprintln!("core: cannot connect to Steam's window: {e}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                };
                *lock(&me.main) = None;
                lock(&me.health).injected_at = None;
                let since = match ended {
                    Ended::Restarted => continue,
                    Ended::Closed => Instant::now(),
                    Ended::Hung(since) => {
                        eprintln!("core: Steam's window hangs, restarting it");
                        Task::RestartWebhelper.run().await;
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        since
                    }
                    Ended::GaveUp => {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        return stop_loader().await;
                    }
                };
                let plugins = me.manager.turned_on().len() as u32;
                let in_a_row = crashes.one_more(since, Instant::now(), plugins);
                me.manager.safe_mode.set_careful(in_a_row > 0);
                if in_a_row == CRASHES_BEFORE_FALLBACK {
                    me.manager.enter_safe_mode("steam").await;
                }
                if in_a_row > CRASHES_BEFORE_GIVING_UP {
                    return stop_loader().await;
                }
            }
        });
    }

    /// `None`: not yet. Steam answering without it for a while is logged, then another tab of Steam's page is tried.
    /// `taken`: since when another program answers in Steam's place.
    async fn panel_tab(&self, missing: &mut Missing, taken: &mut Missing) -> Option<Tab> {
        let answer = self.list().await;
        let other = answer.as_ref().and_then(|answer| answer.as_ref().err());
        lock(&self.health).other_program(taken, other, Instant::now());
        let Some(Ok(tabs)) = answer else {
            missing.since = None; // Steam is not there (yet): a different case
            return None;
        };
        if let Some(tab) = tabs.iter().find(|tab| tab.is_steam()) {
            if missing.logged.is_some() {
                eprintln!("core: Steam's window is back: {:?}", tab.title);
            }
            *missing = Missing::default();
            return Some(tab.clone());
        }
        let now = Instant::now();
        if !missing.lasts(now) {
            return None;
        }
        if missing.logged.is_none() {
            lock(&self.health).no_tab += 1;
        }
        if missing.log_now(now) {
            let seen: Vec<String> = tabs
                .iter()
                .map(|t| format!("{:?} {}", t.title, t.url))
                .collect();
            eprintln!(
                "core: Steam answers, but none of its tabs is the one for the panel: {}",
                seen.join(", ")
            );
        }
        let tab = other_steam_tab(&tabs).await?;
        let found = format!("{:?} {}", tab.title, tab.url);
        eprintln!("core: putting the panel into {found} instead");
        lock(&self.health).other_tab = Some(found);
        Some(tab)
    }

    /// How Steam's window was since the start, for the report.
    pub(crate) fn health(&self) -> String {
        lock(&self.health).summary()
    }

    /// Steam's port, while another program answers there.
    pub(crate) fn port_taken(&self) -> Option<u16> {
        lock(&self.health).port_taken.then(|| known().port)
    }

    /// Whether the panel put into Steam last has started; `None`: it is not in Steam now.
    pub(crate) fn panel_started(&self) -> Option<bool> {
        let health = lock(&self.health);
        let at = health.injected_at?;
        Some(health.ready_at.is_some_and(|ready| ready >= at))
    }

    /// The panel says it started; `in_menu`: it found Steam's Quick Access menu.
    pub(crate) fn panel_ready(&self, in_menu: bool) {
        let mut health = lock(&self.health);
        health.ready_at = Some(Instant::now());
        health.no_menu = !in_menu;
    }

    /// Steam's window asked for one of the panel's files, until the answer is dropped; `script`: for the first one.
    pub(crate) fn panel_reads(&self, script: bool) -> Reading {
        let mut health = lock(&self.health);
        health.reading += 1;
        if script {
            health.fetched_at = Some(Instant::now());
        }
        Reading(self.health.clone())
    }

    /// Until the connection to Steam's window ends.
    async fn stay(
        &self,
        session: Session,
        mut events: mpsc::UnboundedReceiver<Value>,
        crashes: u32,
    ) -> Ended {
        session.send("Page.enable", json!({}));
        *lock(&self.main) = Some(session.clone());
        if session.has_panel().await {
            // left by the loader before this one; its window restarts and the next one gets this loader's panel
            *lock(&self.main) = None;
            drop(session);
            Task::RestartWebhelper.run().await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            return Ended::Restarted;
        }
        if !self.inject(&session, crashes) {
            return Ended::GaveUp;
        }
        while let Some(event) = events.recv().await {
            match event["method"].as_str() {
                Some("Page.domContentEventFired") if !session.has_panel().await => {
                    if !self.inject(&session, crashes) {
                        return Ended::GaveUp;
                    }
                }
                Some("Inspector.detached") => {
                    eprintln!("core: Steam's window asked to be left alone");
                    return Ended::Closed; // also when only the window crashed and not all of Steam's browser
                }
                _ => {}
            }
        }
        eprintln!("core: Steam's window is gone");
        Ended::Closed
    }

    /// `false`: Steam crashed too often, it only got the fallback script.
    fn inject(&self, session: &Session, crashes: u32) -> bool {
        let version = self.manager.identity().map(|i| i.version);
        let gives_up = crashes > CRASHES_BEFORE_FALLBACK;
        let script = if gives_up { "fallback.js" } else { "index.js" };
        eprintln!("core: loading the panel into Steam ({script})");
        let code = panel_script(script, &version.unwrap_or_default());
        let ran = session.request("Runtime.evaluate", evaluation(&code, false));
        let injected = lock(&self.health).injected();
        let me = self.clone();
        tokio::spawn(async move {
            // the import itself runs later: whether it worked shows in the panel saying it started
            match tokio::time::timeout(ASK_LIMIT, ran).await {
                Ok(Ok(result)) if result.get("exceptionDetails").is_some() => {
                    eprintln!(
                        "core: the panel's script failed in Steam: {}",
                        thrown(&result)
                    )
                }
                Ok(Ok(_)) => {}
                Ok(Err(e)) => eprintln!("core: Steam did not run the panel's script: {e}"),
                Err(_) => eprintln!("core: Steam did not run the panel's script in {ASK_LIMIT:?}"),
            }
            if gives_up {
                return;
            }
            tokio::time::sleep(me.starts_in.saturating_sub(injected.1.elapsed())).await;
            let reason = lock(&me.health).not_started(injected.0);
            if let Some(reason) = reason {
                eprintln!("core: the panel did not start in Steam: {reason}");
            } else if lock(&me.health).panel(injected.0) == Panel::Missing {
                eprintln!("core: the panel did not find Steam's Quick Access menu");
            }
            me.without_panel(injected.0).await;
        });
        !gives_up
    }

    /// For as long as the panel put in last (`injected`) does not work with this Steam: looks for a newer version, says
    /// so in Game Mode and puts that version in, once no game runs. Nothing happens while Steam is still starting, is
    /// locked or in Desktop Mode, nor while the panel still asks for its files: a slow disk is no reason. Without the
    /// network, or when a game starts meanwhile, it looks again after 5 minutes, then twice as long, up to an hour.
    async fn without_panel(&self, injected: u64) {
        let every = self.starts_in / 12;
        let (mut due_before, mut told, mut found) = (false, false, None);
        let mut logged = false;
        let mut failed = None; // not tried again also when the disk is too full to note the attempt
        let mut look_at = Some(Instant::now()); // `None`: the check every 6 hours is enough
        let mut pause = self.starts_in * 5;
        let mut after_a_pause = || {
            let at = Instant::now() + pause;
            pause = (pause * 2).min(self.starts_in * 60);
            at
        };
        loop {
            let session = lock(&self.main).clone();
            let panel = lock(&self.health).panel(injected);
            let (Some(session), Panel::Works | Panel::Missing) = (session, &panel) else {
                return;
            };
            if panel == Panel::Works {
                if told {
                    say(&session, &Value::Null, false).await;
                }
                return;
            }
            let state = SteamState::of(&session).await;
            let quiet = lock(&self.health).quiet(self.starts_in / 2);
            let state = state.filter(|s| s.is_due() && quiet && !self.updater.is_busy());
            // twice in a row: Steam may be done only now, and the panel goes on in a moment
            let twice = std::mem::replace(&mut due_before, state.is_some());
            let state = state.filter(|_| twice);
            if let Some(state) = state.as_ref().filter(|s| s.old && !told) {
                if !std::mem::replace(&mut logged, true) {
                    eprintln!("core: this Steam is too old for the panel, update Steam");
                }
                told = self.tell(&session, &state.language, None).await;
            }
            if let Some(state) = state.filter(|s| !s.old) {
                let first = found.is_none();
                if look_at.is_some_and(|at| at <= Instant::now()) {
                    let fix = self.updater.look_for_fix(&self.client).await;
                    look_at = (fix == Fix::Unknown).then(&mut after_a_pause);
                    found = Some(fix);
                    if lock(&self.health).panel(injected) != Panel::Missing {
                        continue;
                    }
                }
                let version = self.updater.fix();
                let known = version.clone().map(Fix::Version).or(found.clone());
                if let Some(known) = known.filter(|_| !told) {
                    told = self.tell(&session, &state.language, Some(&known)).await;
                }
                let now = !first && !state.game && look_at.is_none();
                if let Some(version) = version.filter(|v| now && failed.as_ref() != Some(v)) {
                    eprintln!(
                        "core: the panel does not work with this Steam, updating to {version}"
                    );
                    let may_start = || -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
                        Box::pin(async {
                            let state = SteamState::of(&session).await;
                            state.is_some_and(|s| s.is_due() && !s.game)
                                && lock(&self.health).panel(injected) == Panel::Missing
                        })
                    };
                    let installing = self.updater.install_fix(&self.client, &version, &may_start);
                    let Err(e) = installing.await else {
                        return; // the service restarts
                    };
                    eprintln!("core: could not update to {version}: {e}");
                    if !matches!(e, Failure::NotNow(_)) {
                        found = Some(Fix::Unknown);
                        let identity = self.manager.identity();
                        let unknown = Some(&Fix::Unknown);
                        let message = steam_message(identity.as_ref(), &state.language, unknown);
                        say(&session, &message, true).await;
                    }
                    match e {
                        Failure::Other(_) => failed = Some(version),
                        _ => look_at = Some(after_a_pause()),
                    }
                }
            }
            drop(session);
            tokio::time::sleep(every).await;
        }
    }

    /// Once per start of Steam; `false`: Steam has no window to show it in yet. `fix` as in `steam_message`.
    async fn tell(&self, session: &Session, language: &str, fix: Option<&Fix>) -> bool {
        let start = run("pgrep", &["-xo", "steam"]).await.ok();
        if lock(&self.told).as_ref() == Some(&start) {
            return true;
        }
        let message = steam_message(self.manager.identity().as_ref(), language, fix);
        let shown = say(session, &message, false).await;
        if shown {
            *lock(&self.told) = Some(start);
        }
        shown
    }

    // ---- React DevTools, for developers ----

    async fn connect_devtools(&self, client: &Client) -> Result<(), String> {
        self.stop_devtools_proxy();
        let ip = self
            .manager
            .settings(|s| s.get("developer.rdt.ip").cloned());
        let Some(Some(Value::String(ip))) = ip else {
            return Ok(());
        };
        let url = format!("http://{ip}:{DEVTOOLS_PORT}");
        let call = Call::new(Method::GET, &url, "DeckyReloaded").ok_or("not an address")?;
        let (status, script) = call.bytes(client).await.map_err(|e| e.message)?;
        if status != StatusCode::OK {
            return Err(format!("{ip} answered {status}"));
        }
        let script = String::from_utf8_lossy(&script);
        // the script's own page tells it what runs; the property makes its highlighting work in Steam's windows
        let code = format!(
            "if (!window.deckyHasConnectedRDT) {{\n    window.deckyHasConnectedRDT = true;\n    \
             Object.defineProperty(window, '__REACT_DEVTOOLS_TARGET_WINDOW__', {{\n        enumerable: true,\n        \
             configurable: true,\n        get: function() {{\n            \
             return (window?.GamepadNavTree?.m_context?.m_controller || window?.FocusNavController)\
             ?.m_ActiveContext?.ActiveWindow || window;\n        }}\n    }});\n{script}\n}}"
        );
        self.start_devtools_proxy(ip).await?;
        let tab = self.steam_tab().await?;
        self.close_leftovers().await;
        reload_with(&tab, &code).await
    }

    /// The script connects to this device, whatever the address it came from.
    async fn start_devtools_proxy(&self, ip: String) -> Result<(), String> {
        let listener = TcpListener::bind(("127.0.0.1", DEVTOOLS_PORT)).await;
        let listener = listener.map_err(|e| format!("port {DEVTOOLS_PORT}: {e}"))?;
        let proxy = tokio::spawn(async move {
            while let Ok((mut here, _)) = listener.accept().await {
                let ip = ip.clone();
                tokio::spawn(async move {
                    if let Ok(mut there) = TcpStream::connect((ip.as_str(), DEVTOOLS_PORT)).await {
                        let _ = tokio::io::copy_bidirectional(&mut here, &mut there).await;
                    }
                });
            }
        });
        *lock(&self.devtools) = Some(proxy.abort_handle());
        Ok(())
    }

    fn stop_devtools_proxy(&self) {
        if let Some(proxy) = lock(&self.devtools).take() {
            proxy.abort();
        }
    }
}

enum Ask {
    Execute(String, bool, String),
    AddCss(String, String),
    RemoveCss(String, String),
    Id(String),
    Scope(Session, i64),
    DevTools(Client),
    NoDevTools,
}

enum Ended {
    Closed,
    /// The loader restarted it.
    Restarted,
    /// It has not answered since then.
    Hung(Instant),
    /// Steam crashed too often with the panel.
    GaveUp,
}

/// What `steam_state.js` finds.
#[derive(Clone, Debug, Deserialize)]
struct SteamState {
    started: bool,
    game_mode: bool,
    locked: bool,
    game: bool,
    /// From before the module system the panel needs.
    #[serde(default)]
    old: bool,
    language: String,
}

/// Since when Steam answers without the panel's tab, or another program in its place, and when that was logged last.
#[derive(Default)]
struct Missing {
    since: Option<Instant>,
    logged: Option<Instant>,
}

impl Missing {
    /// It is so now; whether for `NO_TAB_AFTER`.
    fn lasts(&mut self, now: Instant) -> bool {
        now.duration_since(*self.since.get_or_insert(now)) >= NO_TAB_AFTER
    }

    fn log_now(&mut self, now: Instant) -> bool {
        let due = self
            .logged
            .is_none_or(|at| now.duration_since(at) >= NO_TAB_LOG_EVERY);
        if due {
            self.logged = Some(now);
        }
        due
    }
}

/// What the problem report tells of Steam's window.
#[derive(Default)]
struct Health {
    /// How often the panel was put in, the last time while that connection lasts.
    injected: u64,
    injected_at: Option<Instant>,
    fetched_at: Option<Instant>,
    ready_at: Option<Instant>,
    /// The panel started, but without Steam's Quick Access menu.
    no_menu: bool,
    /// The panel's files being read, and when the last one was.
    reading: u32,
    read_at: Option<Instant>,
    no_tab: u32,
    other_tab: Option<String>,
    /// Another program answers on Steam's port.
    port_taken: bool,
    not_started: u32,
}

impl Health {
    fn injected(&mut self) -> (u64, Instant) {
        let now = Instant::now();
        self.injected += 1;
        self.injected_at = Some(now);
        (self.injected, now)
    }

    fn panel(&self, injected: u64) -> Panel {
        let Some(at) = self.injected_at.filter(|_| injected == self.injected) else {
            return Panel::Gone;
        };
        match self.ready_at.is_some_and(|ready| ready >= at) && !self.no_menu {
            true => Panel::Works,
            false => Panel::Missing,
        }
    }

    /// `error`: what is wrong with the answer on Steam's port; `None`: Steam answered, or nobody.
    fn other_program(&mut self, taken: &mut Missing, error: Option<&String>, now: Instant) {
        let Some(error) = error else {
            taken.since = None;
            self.port_taken = false;
            return;
        };
        self.port_taken = taken.lasts(now);
        if self.port_taken && taken.log_now(now) {
            let port = known().port;
            eprintln!("core: another program answers on port {port}, which Steam needs: {error}");
        }
    }

    /// The panel has asked for nothing it needs to start for `time`.
    fn quiet(&self, time: Duration) -> bool {
        self.reading == 0 && self.read_at.is_none_or(|at| at.elapsed() >= time)
    }

    /// Why the panel put in as `injected` has not started. `None`: it did, or that window is gone.
    fn not_started(&mut self, injected: u64) -> Option<&'static str> {
        let at = self.injected_at.filter(|_| injected == self.injected)?;
        if self.ready_at.is_some_and(|ready| ready >= at) {
            return None;
        }
        self.not_started += 1;
        Some(match self.fetched_at {
            Some(fetched) if fetched >= at => {
                "Steam loaded its script, which did not say it started (the error is in Steam's console)"
            }
            _ => "Steam did not load its script: the import was blocked or failed",
        })
    }

    fn summary(&self) -> String {
        let panel = match (self.injected_at, self.ready_at) {
            (None, _) => "not in Steam now",
            (Some(at), Some(ready)) if ready >= at => "started",
            (Some(_), _) => "not started",
        };
        let mut text = format!("panel {panel}, put in {} times", self.injected);
        if self.not_started > 0 {
            text += &format!(", did not start {} times", self.not_started);
        }
        if self.no_tab > 0 {
            text += &format!(
                ", Steam answered without the panel's tab {} times",
                self.no_tab
            );
        }
        if self.port_taken {
            text += ", another program answers on Steam's port";
        }
        if let Some(tab) = &self.other_tab {
            text += &format!(", panel put into {tab}");
        }
        text
    }
}

/// One of the panel's files, while it is read.
pub(crate) struct Reading(Arc<Mutex<Health>>);

impl Drop for Reading {
    fn drop(&mut self) {
        let mut health = lock(&self.0);
        health.reading -= 1;
        health.read_at = Some(Instant::now());
    }
}

#[derive(Debug, PartialEq)]
enum Panel {
    Works,
    /// It did not start, or not into Steam's Quick Access menu.
    Missing,
    /// Put in again since, or Steam's window is gone.
    Gone,
}

#[derive(Default)]
struct Crashes {
    last: Option<Instant>,
    in_a_row: u32,
}

impl Crashes {
    /// `since`: when the window stopped working, `now`: when it was over.
    fn one_more(&mut self, since: Instant, now: Instant, plugins: u32) -> u32 {
        // after a crash the panel loads the plugins one by one, and the last one may be the bad one
        let loading = match self.in_a_row {
            0 => Duration::ZERO,
            _ => ONE_BY_ONE * plugins,
        };
        let soon = |last| since.duration_since(last) < CRASH_LOOP + loading;
        self.in_a_row = match self.last.is_some_and(soon) {
            true => self.in_a_row + 1,
            false => 0,
        };
        self.last = Some(now);
        self.in_a_row
    }
}

async fn stop_loader() {
    eprintln!("core: Steam's window keeps crashing, stopping the loader");
    crate::host_user::warn_of_other_loader(); // two loaders in one window make it crash
    if let Err(e) = run("systemctl", &["stop", "--no-block", "decky-reloaded"]).await {
        eprintln!("core: {e}");
    }
}

/// A network change fails requests to this device too, for a moment: a file that did not load is asked for again. The
/// text is Chromium's; the script itself failing is never a reason.
fn panel_script(file: &str, version: &str) -> String {
    format!(
        "try{{if (window.deckyHasLoaded){{setTimeout(() => SteamClient.Browser.RestartJSContext(), 100)}}\
         else{{window.deckyHasLoaded = true;(async()=>{{for(let n=1;;n++){{\
         try{{await import('http://localhost:1337/frontend/{file}?v={version}'+(n>1?'&try='+n:''));break}}\
         catch(e){{console.error(e);\
         if(n>2||!String(e?.message).startsWith('Failed to fetch dynamically imported module'))break;\
         await new Promise((r)=>setTimeout(r,n*1000))}}}}}})();}}}}catch(e){{console.error(e)}}"
    )
}

fn thrown(result: &Value) -> String {
    let details = &result["exceptionDetails"];
    let text = details["exception"]["description"].as_str();
    text.or(details["text"].as_str()).unwrap_or("?").to_owned()
}

/// A tab of Steam's own page with Steam's interface in it, those on the panel's usual pages first.
async fn other_steam_tab(tabs: &[Tab]) -> Option<Tab> {
    let known = known();
    let page = format!("{}/", known.origin);
    let usual = |tab: &&Tab| known.urls.iter().any(|url| tab.url.contains(url.as_str()));
    let mut found: Vec<&Tab> = tabs
        .iter()
        .filter(|tab| tab.url.starts_with(&page))
        .collect();
    found.sort_by_key(|tab| !usual(tab));
    for tab in found {
        let Ok((session, _)) = Session::open(&tab.socket).await else {
            continue;
        };
        let asked = session.ask(
            "Runtime.evaluate",
            evaluation("typeof SteamClient === 'object'", false),
        );
        let answer = tokio::time::timeout(Duration::from_secs(3), asked).await;
        if let Ok(Ok(answer)) = answer
            && answer["result"]["value"] == true
        {
            return Some(tab.clone());
        }
    }
    None
}

/// The form of a UUID, as plugins get from Decky. It only has to be new in its tab.
fn random_id() -> String {
    let random = |n: u8| RandomState::new().hash_one(n);
    let (a, b) = (random(0), random(1));
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        (b >> 48) & 0x3fff | 0x8000,
        b & 0xffff_ffff_ffff
    )
}

// ---- requests to Steam's browser ----

/// `Err`: Steam does not answer (yet). `Ok(Err)`: it answered something else.
async fn list(address: &str) -> Result<Result<Vec<Tab>, String>, String> {
    let response = net::get_local(address, "/json", false).await?;
    let status = response.status();
    let body = response.into_body().collect().await;
    let body = body.map_err(|e| e.to_string())?.to_bytes();
    if status != StatusCode::OK {
        return Ok(Err(format!("/json did not return 200 but {status}")));
    }
    let tabs: Result<Vec<Value>, _> = serde_json::from_slice(&body);
    let text = |tab: &Value, key: &str| tab[key].as_str().unwrap_or_default().to_owned();
    Ok(tabs
        .map(|tabs| {
            let tabs = tabs.iter().map(|tab| Tab {
                title: text(tab, "title"),
                id: text(tab, "id"),
                url: text(tab, "url"),
                socket: text(tab, "webSocketDebuggerUrl"),
            });
            tabs.collect()
        })
        .map_err(|e| e.to_string()))
}

/// A connection to one tab. It ends when Steam closes it or every clone is gone.
#[derive(Clone)]
struct Session {
    commands: mpsc::UnboundedSender<(Value, Option<oneshot::Sender<Value>>)>,
}

impl Session {
    /// With the tab's events. They end with the connection.
    async fn open(socket: &str) -> Result<(Self, mpsc::UnboundedReceiver<Value>), String> {
        let (address, path) = socket
            .strip_prefix("ws://")
            .and_then(|rest| Some(rest.split_at(rest.find('/')?)))
            .ok_or("the tab cannot be debugged now")?; // another debugger has it
        let connecting = tokio::time::timeout(OPEN_LIMIT, ws::connect(address, path)).await;
        let mut socket = connecting.map_err(|_| "Steam's window did not answer")??;
        let (commands, mut to_send) =
            mpsc::unbounded_channel::<(Value, Option<oneshot::Sender<Value>>)>();
        let (events, received) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut waiting: HashMap<u64, oneshot::Sender<Value>> = HashMap::new();
            let mut id = 0;
            loop {
                tokio::select! {
                    command = to_send.recv() => {
                        let Some((mut command, answer)) = command else { break };
                        id += 1;
                        command["id"] = id.into();
                        if let Some(answer) = answer {
                            waiting.insert(id, answer);
                        }
                        if socket.send(Message::text(command.to_string())).await.is_err() { break }
                    }
                    message = socket.next() => {
                        let text = match message {
                            Some(Ok(Message::Text(text))) => text,
                            Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                            Some(Ok(_)) => continue,
                        };
                        let Ok(message) = serde_json::from_str::<Value>(&text) else { continue };
                        match message["id"].as_u64() {
                            Some(id) => {
                                if let Some(answer) = waiting.remove(&id) {
                                    let _ = answer.send(message);
                                }
                            }
                            None => { let _ = events.send(message); }
                        }
                    }
                }
            }
            let _ = socket.close(None).await;
        });
        Ok((Self { commands }, received))
    }

    /// Without waiting for an answer.
    fn send(&self, method: &str, params: Value) {
        let command = json!({"method": method, "params": params});
        let _ = self.commands.send((command, None));
    }

    /// At most `ASK_LIMIT`, except for a script whose promise the caller waits for.
    async fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        let waits = params["awaitPromise"] == true;
        let answer = self.request(method, params);
        match waits {
            true => answer.await,
            false => tokio::time::timeout(ASK_LIMIT, answer)
                .await
                .map_err(|_| format!("{method}: Steam's window did not answer in {ASK_LIMIT:?}"))?,
        }
    }

    /// Sent now, the answer whenever it comes.
    fn request(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static + use<> {
        let (tx, answer) = oneshot::channel::<Value>();
        let command = json!({"method": method, "params": params});
        let _ = self.commands.send((command, Some(tx)));
        let method = method.to_owned();
        async move {
            let answer = answer.await;
            let mut answer = answer.map_err(|_| "the connection to Steam's window ended")?;
            match answer.get_mut("result") {
                Some(result) => Ok(result.take()),
                None => Err(format!("{method}: {}", answer["error"]["message"])),
            }
        }
    }

    /// Ends when the window does not answer any more, with the last time it was asked. Its scripts run in one thread, so
    /// a plugin in an endless loop stops all of Steam's interface.
    async fn hangs(&self, every: Duration, limit: Duration) -> Instant {
        loop {
            let asked = Instant::now();
            let answer = self.request("Runtime.evaluate", evaluation("'still there?'", false));
            if tokio::time::timeout(limit, answer).await.is_err() {
                return asked;
            }
            tokio::time::sleep(every).await;
        }
    }

    async fn has_panel(&self) -> bool {
        let code = "window['deckyHasLoaded'] !== null && window['deckyHasLoaded'] !== undefined";
        let found = self.ask("Runtime.evaluate", evaluation(code, false)).await;
        found.is_ok_and(|found| found["result"]["value"] == true)
    }
}

impl SteamState {
    async fn of(session: &Session) -> Option<Self> {
        let asked = session.ask("Runtime.evaluate", evaluation(STATE, true));
        let answer = tokio::time::timeout(ASK_LIMIT, asked).await.ok()?.ok()?;
        serde_json::from_str(answer["result"]["value"].as_str()?).ok()
    }

    /// The panel should be there by now.
    fn is_due(&self) -> bool {
        self.started && self.game_mode && !self.locked
    }
}

/// Shows `message` in Game Mode (message.js); null takes it away, `update` only changes one that is open. Whether it is
/// there now.
async fn say(session: &Session, message: &Value, update: bool) -> bool {
    let code = format!("({MESSAGE})({message}, {update})");
    let asked = session
        .ask("Runtime.evaluate", evaluation(&code, false))
        .await;
    asked.is_ok_and(|answer| answer["result"]["value"] == true)
}

fn evaluation(code: &str, wait: bool) -> Value {
    json!({"expression": code, "userGesture": true, "awaitPromise": wait})
}

async fn evaluate_once(tab: &Tab, code: &str, wait: bool) -> Result<Value, String> {
    let (session, _) = Session::open(&tab.socket).await?;
    session
        .ask("Runtime.evaluate", evaluation(code, wait))
        .await
}

/// Gives the panel the inner scope of one of Steam's modules, which only a debugger can see (CONTRACT.md §5.3).
/// Unlike Decky, it asks only for own properties and lets go of Steam's objects afterwards: they stayed until the tab
/// reloaded, one set for each module the panel looks into (62 on the beta of 2026-12). The idea is from the docs of David
/// Beall's fork (https://github.com/beallio/decky-loader, commits 149b9a7 and 659a04c); the code is our own.
async fn resolve_scope(session: &Session, key: i64) -> Result<(), String> {
    let group = format!("drl-scope-{key}");
    let found = resolve_scope_in(session, key, &group).await;
    session.send("Runtime.releaseObjectGroup", json!({"objectGroup": group}));
    found
}

async fn resolve_scope_in(session: &Session, key: i64, group: &str) -> Result<(), String> {
    let properties = |id: &Value| {
        let asked = json!({"objectId": id, "ownProperties": true, "objectGroup": group});
        session.ask("Runtime.getProperties", asked)
    };
    let module = format!("window._deckyModuleResolverInternals.scopedObjects.get({key})");
    let module = session
        .ask(
            "Runtime.evaluate",
            json!({"expression": module, "userGesture": true, "generatePreview": false, "returnByValue": false,
                "awaitPromise": false, "objectGroup": group}),
        )
        .await?;
    let module = &module["result"]["objectId"];
    let inner = properties(module).await?;
    let scopes = inner["internalProperties"]
        .as_array()
        .and_then(|all| all.iter().find(|p| p["name"] == "[[Scopes]]"))
        .ok_or("the module has no scopes")?;
    let scopes = properties(&scopes["value"]["objectId"]).await?;
    let scope = scopes["result"]
        .as_array()
        .and_then(|all| all.iter().find(|s| s["value"]["description"] == "Module"))
        .ok_or("the module has no scope of its own")?;
    let code = "function(_moduleKey, _moduleScope) {\n    \
                window._deckyModuleResolverInternals.scopes.set(_moduleKey, _moduleScope);\n}";
    session
        .ask(
            "Runtime.callFunctionOn",
            json!({"functionDeclaration": code, "objectId": module,
                "arguments": [{"value": key}, {"objectId": scope["value"]["objectId"]}]}),
        )
        .await
        .map(drop)
}

/// Reloads the tab with `code` running before its own scripts, which React DevTools need.
async fn reload_with(tab: &Tab, code: &str) -> Result<(), String> {
    let (session, _) = Session::open(&tab.socket).await?;
    session.ask("Debugger.enable", json!({})).await?;
    session.send("Runtime.evaluate", evaluation("location.reload();", false));
    let stop = json!({"instrumentation": "beforeScriptExecution"});
    let stop = session
        .ask("Debugger.setInstrumentationBreakpoint", stop)
        .await?;
    // it works in about one of five tries, and the code runs only once
    for _ in 0..20 {
        session.send("Runtime.evaluate", evaluation(code, false));
    }
    let stop = json!({"breakpointId": stop["breakpointId"]});
    session.send("Debugger.removeBreakpoint", stop);
    for _ in 0..4 {
        session.send("Debugger.resume", json!({}));
    }
    session.ask("Debugger.disable", json!({})).await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crashes_in_a_row() {
        let start = Instant::now();
        let mut crashes = Crashes::default();
        let mut hung = |since, now| {
            let at = |seconds| start + Duration::from_secs(seconds);
            crashes.one_more(at(since), at(now), 0)
        };
        let mut at = |seconds| hung(seconds, seconds);
        assert_eq!([at(0), at(30), at(89), at(200), at(201)], [0, 1, 2, 0, 1]);
        // the minute until it counts as hung is not time it worked
        assert_eq!([hung(300, 361), hung(370, 431), hung(500, 561)], [0, 1, 0]);
        // with 40 plugins the panel takes a while to come to the bad one
        let mut crashes = Crashes::default();
        let mut at = |seconds| {
            let at = start + Duration::from_secs(seconds);
            crashes.one_more(at, at, 40)
        };
        assert_eq!([at(0), at(50), at(200), at(400)], [0, 1, 2, 0]);
    }

    #[tokio::test]
    async fn a_window_that_stops_answering() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let stream = listener.accept().await.unwrap().0;
            let mut page = tokio_tungstenite::accept_async(stream).await.unwrap();
            for id in 1..=3 {
                page.next().await.unwrap().unwrap();
                let answer = json!({"id": id, "result": {}}).to_string();
                page.send(Message::text(answer)).await.unwrap();
            }
            while page.next().await.is_some() {}
        });
        let (session, _events) = Session::open(&url).await.unwrap();
        let start = Instant::now();
        let (every, limit) = (Duration::from_millis(50), Duration::from_millis(300));
        let since = session.hangs(every, limit).await;
        assert!(since.duration_since(start) >= every * 3);
        assert!(since.elapsed() >= limit);
    }

    #[test]
    fn tabs_of_steam() {
        let tab = |title: &str, url: &str| Tab {
            title: title.into(),
            id: String::new(),
            url: url.into(),
            socket: String::new(),
        };
        let steam = tab("SharedJSContext", "https://steamloopback.host/routes/x");
        assert!(steam.is_steam() && !steam.is_leftover());
        assert!(!tab("Other", "https://steamloopback.host/routes/").is_steam());
        assert!(!tab("SP", "https://example.com/").is_steam());
        assert!(tab("", "https://steamloopback.host/routes/").is_leftover());
        assert!(tab("x", "about:blank").is_leftover());
        assert!(!tab("SP", "about:blank").is_leftover());
        let big_picture = "about:blank?browserviewpopup=1&name=Valve%20Steam%20Gamepad";
        assert!(!tab("Steam Big Picture", big_picture).is_leftover());
    }

    #[test]
    fn what_the_core_knows_of_steam() {
        let bundled: Value = serde_json::from_str(BUNDLED).unwrap();
        let known = Known::parse(&bundled).unwrap();
        assert_eq!(
            (known.port, known.origin.as_str()),
            (8080, "https://steamloopback.host")
        );
        assert_eq!(known.titles.len(), 4);
        let changed = Known::merged(
            &bundled,
            &json!({"cdp_port": 8081, "panel_titles": ["New"]}),
        )
        .unwrap();
        assert_eq!(
            (changed.port, changed.titles.as_slice()),
            (8081, ["New".to_owned()].as_slice())
        );
        assert_eq!(changed.urls, known.urls);
        for wrong in [
            json!({"format": 2}),
            json!({"cdp_port": 0}),
            json!({"cdp_port": 70000}),
            json!({"origin": "http://steamloopback.host"}),
            json!({"origin": "https://evil.example/path"}),
            json!({"origin": "*"}),
            json!({"panel_titles": []}),
            json!({"panel_titles": ["SP", 1]}),
            json!({"panel_urls": ["about:blank"]}),
        ] {
            assert!(Known::merged(&bundled, &wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn whether_the_panel_started() {
        let mut health = Health::default();
        let (first, _) = health.injected();
        health.ready_at = Some(Instant::now());
        assert_eq!(health.not_started(first), None);
        assert!(
            health
                .summary()
                .starts_with("panel started, put in 1 times")
        );
        let (second, _) = health.injected();
        assert_eq!(health.not_started(first), None, "put in again since");
        assert!(
            health
                .not_started(second)
                .unwrap()
                .contains("did not load its script")
        );
        health.fetched_at = Some(Instant::now());
        assert!(
            health
                .not_started(second)
                .unwrap()
                .contains("loaded its script")
        );
        health.injected_at = None; // the window is gone
        assert_eq!(health.not_started(second), None);
        assert!(
            health.summary().contains("did not start 2 times"),
            "{}",
            health.summary()
        );
    }

    #[tokio::test]
    async fn another_program_on_steams_port() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut s = listener.accept().await.unwrap().0;
            let _ = s.read(&mut [0; 1024]).await;
            let answer = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
            s.write_all(answer).await.unwrap();
        });
        let error = list(&address).await.unwrap().unwrap_err();
        assert!(error.contains("404"), "{error}");

        let (mut health, mut taken) = (Health::default(), Missing::default());
        let start = Instant::now();
        health.other_program(&mut taken, Some(&error), start);
        assert!(!health.port_taken, "Steam may only be starting");
        health.other_program(&mut taken, Some(&error), start + NO_TAB_AFTER);
        assert!(health.port_taken);
        assert!(health.summary().contains("another program"));
        assert!(!taken.log_now(start + NO_TAB_AFTER * 2), "logged already");
        assert!(taken.log_now(start + NO_TAB_AFTER + NO_TAB_LOG_EVERY));
        health.other_program(&mut taken, None, start + NO_TAB_AFTER * 3);
        assert!(!health.port_taken);
        assert!(!health.summary().contains("another program"));
    }

    #[tokio::test]
    async fn another_tab_with_steams_interface() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut page = tokio_tungstenite::accept_async(stream).await.unwrap();
                    while let Some(Ok(Message::Text(text))) = page.next().await {
                        let asked: Value = serde_json::from_str(&text).unwrap();
                        let answer =
                            json!({"id": asked["id"], "result": {"result": {"value": true}}});
                        page.send(Message::text(answer.to_string())).await.unwrap();
                    }
                });
            }
        });
        let tab = |title: &str, url: &str, path: &str| Tab {
            title: title.into(),
            id: String::new(),
            url: url.into(),
            socket: format!("ws://{address}{path}"),
        };
        // the first that answers, of the panel's usual pages first; not one of another page
        let tabs = [
            tab("x", "about:blank", "/blank"),
            tab("Other", "https://steamloopback.host/other", "/other"),
            tab(
                "Renamed",
                "https://steamloopback.host/routes/library",
                "/main",
            ),
        ];
        assert_eq!(other_steam_tab(&tabs).await.unwrap().title, "Renamed");
        assert!(other_steam_tab(&tabs[..1]).await.is_none());
    }

    #[test]
    fn ids_are_new_and_look_like_uuids() {
        let (a, b) = (random_id(), random_id());
        assert_ne!(a, b);
        let parts: Vec<usize> = a.split('-').map(str::len).collect();
        assert_eq!(parts, [8, 4, 4, 4, 12], "{a}");
    }
}
