//! Steam's interface over the Chrome DevTools Protocol (docs/design/steam.md): puts the panel into Steam's window, again
//! when that reloads, and runs what the panel and plugins ask for in its tabs (`injector.py`).

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use hyper::{Method, StatusCode};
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
use crate::routes::RouteError;
use crate::system::{Task, run};
use crate::ws;

/// Where Steam's browser answers, with `-cef-enable-debugging`.
const ADDRESS: &str = "localhost:8080";
const SHARED_CONTEXT: [&str; 4] = [
    "SharedJSContext",
    "Steam Shared Context presented by Valve™",
    "Steam",
    "SP",
];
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
        let pages = [
            "https://steamloopback.host/routes/",
            "https://steamloopback.host/index.html",
        ];
        pages.iter().any(|page| self.url.contains(page))
            && SHARED_CONTEXT.contains(&self.title.as_str())
    }

    /// An empty leftover. Closing anything else tends to crash Steam.
    fn is_leftover(&self) -> bool {
        let empty = ["about:blank", "data:text/html,%3Cbody%3E%3C%2Fbody%3E"];
        let big_picture = ["Valve Steam Gamepad/default", "Valve%20Steam%20Gamepad"];
        self.title.is_empty()
            || !SHARED_CONTEXT.contains(&self.title.as_str())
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
}

impl Steam {
    pub(crate) fn new(manager: Manager) -> Self {
        Self {
            address: ADDRESS.into(),
            manager,
            main: Arc::default(),
            devtools: Arc::default(),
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
            Ask::Scope(session, key) => resolve_scope(&session, key).await.map(|()| Value::Null),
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

    /// Waits for Steam.
    async fn tabs(&self) -> Result<Vec<Tab>, String> {
        loop {
            let asked = tokio::time::timeout(Duration::from_secs(3), list(&self.address)).await;
            match asked {
                Ok(Ok(tabs)) => return tabs,
                _ => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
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
            loop {
                let tab = match me.steam_tab().await {
                    Ok(tab) => tab,
                    Err(_) => {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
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
                    me.manager.enter_safe_mode().await;
                }
                if in_a_row > CRASHES_BEFORE_GIVING_UP {
                    return stop_loader().await;
                }
            }
        });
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
        session.send("Runtime.evaluate", evaluation(&code, false));
        !gives_up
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
    if let Err(e) = run("systemctl", &["stop", "--no-block", "decky-reloaded"]).await {
        eprintln!("core: {e}");
    }
}

fn panel_script(file: &str, version: &str) -> String {
    format!(
        "try{{if (window.deckyHasLoaded){{setTimeout(() => SteamClient.Browser.RestartJSContext(), 100)}}\
         else{{window.deckyHasLoaded = true;(async()=>{{try{{await import('http://localhost:1337/frontend/{file}\
         ?v={version}')}}catch(e){{console.error(e)}};}})();}}}}catch(e){{console.error(e)}}"
    )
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
        let mut socket = ws::connect(address, path).await?;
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

    async fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        let (tx, answer) = oneshot::channel();
        let command = json!({"method": method, "params": params});
        let _ = self.commands.send((command, Some(tx)));
        let answer = answer.await;
        let mut answer = answer.map_err(|_| "the connection to Steam's window ended")?;
        match answer.get_mut("result") {
            Some(result) => Ok(result.take()),
            None => Err(format!("{method}: {}", answer["error"]["message"])),
        }
    }

    /// Ends when the window does not answer any more, with the last time it was asked. Its scripts run in one thread, so
    /// a plugin in an endless loop stops all of Steam's interface.
    async fn hangs(&self, every: Duration, limit: Duration) -> Instant {
        loop {
            let asked = Instant::now();
            let answer = self.ask("Runtime.evaluate", evaluation("'still there?'", false));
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
/// reloaded, one set for each module the panel looks into (62 on the beta of 2026-12).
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
    fn ids_are_new_and_look_like_uuids() {
        let (a, b) = (random_id(), random_id());
        assert_ne!(a, b);
        let parts: Vec<usize> = a.split('-').map(str::len).collect();
        assert_eq!(parts, [8, 4, 4, 4, 12], "{a}");
    }
}
