//! The WebSocket's routes (docs/compat/CONTRACT.md §3.3). What none of them takes, `refusals.rs` answers as Decky does.

use std::path::PathBuf;
use std::pin::Pin;

use crate::backup;
use crate::blocklist::Blocklist;
use crate::installer::{DATA, Installer, size_of};
use crate::manager::{Manager, settings_result};
use crate::plugins::Processes;
use crate::steam::Steam;
use crate::supervisor::PluginStates;
use crate::system::Task;
use crate::updater::{Place, Updater};

use crate::{filepicker, host_user, legacy, net, refusals, report, requests};
use drl_settings::Settings;
use serde_json::{Map, Value};

pub struct Routes {
    manager: Manager,
    installer: Installer,
    updater: Updater,
    steam: Steam,
    client: net::Client,
}

/// The folder with `plugins` and `settings` from the service environment, found like Decky finds it.
pub fn privileged_path() -> Option<PathBuf> {
    std::env::var_os("PRIVILEGED_PATH")
        .or_else(|| std::env::var_os("UNPRIVILEGED_PATH"))
        .map(PathBuf::from)
}

/// A route's failure, sent as the protocol's ERROR message.
pub struct RouteError {
    pub name: &'static str,
    pub message: String,
}

impl RouteError {
    pub(crate) fn io(e: std::io::Error) -> Self {
        Self {
            name: "OSError",
            message: e.to_string(),
        }
    }
}

fn github_error(message: String) -> RouteError {
    RouteError {
        name: "GitHubError",
        message,
    }
}

/// What a call is answered with, when that takes a while.
pub(crate) type Answer = Pin<Box<dyn Future<Output = Result<Value, RouteError>> + Send>>;

/// For what reads or writes files: a slow disk or a network folder must not hold up the plugins' messages.
pub(crate) fn blocking(
    work: impl FnOnce() -> Result<Value, RouteError> + Send + 'static,
) -> Answer {
    let working = tokio::task::spawn_blocking(work);
    Box::pin(async { working.await.unwrap_or(Ok(Value::Null)) })
}

impl Routes {
    /// `root`: the folder with `plugins` and `settings`.
    pub fn new(root: PathBuf) -> Self {
        let manager = Manager::new(root);
        let (updater, client) = (Updater::new(manager.clone(), None), net::Client::new());
        Self {
            installer: Installer::new(manager.clone(), Blocklist::new(manager.clone(), None, None)),
            steam: Steam::new(manager.clone(), updater.clone(), client.clone()),
            updater,
            manager,
            client,
        }
    }

    pub(crate) fn client(&self) -> &net::Client {
        &self.client
    }

    /// The calls that take a while; `None`: not one, or one to refuse.
    pub(crate) fn later(&self, route: &str, args: &[Value]) -> Option<Answer> {
        if let ("utilities/_call_legacy_utility", [Value::String(name), Value::Object(named)]) =
            (route, args)
        {
            let (route, args) = legacy::call(name, named).ok()?;
            let answer = self.waiting(route, &args)?; // others without waiting, in `call`
            return Some(Box::pin(async { Ok(legacy::answer(answer.await)) }));
        }
        if let (Some(task), []) = (Task::of(route), args) {
            return Some(Box::pin(async { Ok(task.run().await) }));
        }
        self.waiting(route, args)
            .or_else(|| self.manager.later(route, args))
            .or_else(|| self.installer.later(&self.client, route, args))
            .or_else(|| self.updater.later(&self.client, route, args))
    }

    /// The old utilities that take a while; `None`: not one, or one to refuse.
    fn waiting(&self, route: &str, args: &[Value]) -> Option<Answer> {
        if route == legacy::HTTP_REQUEST {
            return Some(Box::pin(self.http_request(args)?));
        }
        match (route, args) {
            #[cfg(target_os = "linux")]
            ("drl/memory", []) => {
                let plugins = self.manager.running();
                return Some(blocking(move || Ok(crate::memory::usage(&plugins))));
            }
            ("drl/disk", []) => {
                let mut folders = self.updater.folders();
                folders.push(self.manager.plugins_dir());
                folders.extend(DATA.map(|kind| self.manager.home().join(kind)));
                return Some(blocking(move || {
                    let sizes = folders.iter().filter_map(|folder| size_of(folder));
                    Ok(sizes.sum::<u64>().into())
                }));
            }
            (
                "drl/save_report" | "drl/save_full_report",
                [Value::String(time), Value::String(text)],
            ) => {
                let kind = match route {
                    "drl/save_report" => report::Kind::Crash,
                    _ => report::Kind::Full,
                };
                let plugins = self.manager.call("loader/get_plugins", &[]);
                let plugins = plugins.and_then(Result::ok).unwrap_or_default();
                let logs = self.manager.home().join("logs");
                let text = match kind {
                    report::Kind::Full => {
                        format!("{text}\n\nSteam's window: {}", self.steam.health())
                    }
                    report::Kind::Crash => text.clone(),
                };
                let time = time.clone();
                return Some(blocking(move || {
                    let saved = report::save(&logs, kind, &time, &text, &plugins);
                    let path = saved.map_err(RouteError::io)?;
                    Ok(path.to_string_lossy().into())
                }));
            }
            // a backup in one file: docs/design/backup.md
            ("drl/backup", [Value::String(time)]) => {
                let (manager, time) = (self.manager.clone(), time.clone());
                return Some(blocking(move || {
                    backup::make(&manager, &time).map_err(RouteError::io)
                }));
            }
            ("drl/backups", []) => {
                let home = self.manager.home();
                return Some(blocking(move || Ok(backup::list(&home))));
            }
            ("drl/read_backup" | "drl/restore", [Value::String(path)]) => {
                let (manager, path, restore) =
                    (self.manager.clone(), path.clone(), route == "drl/restore");
                return Some(blocking(move || match restore {
                    true => backup::restore(&manager, &path)
                        .map(|()| Value::Null)
                        .map_err(RouteError::io),
                    false => {
                        let found = backup::read(&manager.home(), &path).map_err(RouteError::io)?;
                        Ok(backup::summary(&manager, &found))
                    }
                }));
            }
            ("utilities/filepicker_ls", args) => {
                let query = filepicker::parse(args)?;
                let home = || host_user::home(&host_user::name()?);
                let path = query.path.clone().or_else(home)?;
                return Some(blocking(move || filepicker::list(&query, &path)));
            }
            ("drl/github_connect", []) => {
                let (github, client) = (self.updater.github.clone(), self.client.clone());
                return Some(Box::pin(async move {
                    github.connect(&client).await.map_err(github_error)
                }));
            }

            ("drl/github_disconnect", []) => {
                let (github, client) = (self.updater.github.clone(), self.client.clone());
                return Some(Box::pin(async move {
                    Ok(github.disconnect(&client).await.into())
                }));
            }
            (
                "drl/github_releases",
                [Value::String(repo), etag @ (Value::String(_) | Value::Null)],
            ) => {
                let (github, client) = (self.updater.github.clone(), self.client.clone());
                let (repo, etag) = (repo.clone(), etag.as_str().map(str::to_owned));
                return Some(Box::pin(async move {
                    let releases = github.releases(&client, &repo, etag.as_deref());
                    releases.await.map_err(github_error)
                }));
            }
            _ => {}
        }
        let answer = self.steam.call(&self.client, route, args)?;
        Some(Box::pin(answer))
    }

    fn http_request(
        &self,
        args: &[Value],
    ) -> Option<impl Future<Output = Result<Value, RouteError>> + Send + use<>> {
        let client = self.client.clone();
        let call = requests::Call::parse(args, &self.identity()?.user_agent)?;
        Some(async move { call.run(&client).await })
    }

    /// `POST /methods/<name>`
    pub(crate) async fn legacy_method(&self, name: &str, named: &Map<String, Value>) -> Value {
        let (route, args) = match legacy::call(name, named) {
            Ok(call) => call,
            Err(message) => return legacy::failed(&message),
        };
        let result = match self.waiting(route, &args) {
            Some(answer) => Some(answer.await),
            None => self.call(route, &args),
        };
        result.map_or_else(|| refusals::utility(name), legacy::answer)
    }

    /// What the host said about the loader; `None`: not connected yet.
    pub(crate) fn identity(&self) -> Option<requests::Identity> {
        self.manager.identity()
    }

    pub(crate) fn token(&self) -> Option<String> {
        self.identity().map(|i| i.token)
    }

    /// Whether `/ws?<query>` has the token; a browser cannot send it as a header there.
    pub(crate) fn may_connect(&self, query: Option<&str>) -> bool {
        self.token().is_some_and(|token| {
            let given = format!("auth={token}");
            query.is_some_and(|q| q.split('&').any(|part| part == given))
        })
    }

    /// Whether the request may ask for anything but what everyone may (Decky's `csrf_middleware`).
    pub(crate) fn is_authorized(&self, headers: &hyper::HeaderMap) -> bool {
        let token = headers.get("x-decky-auth");
        self.identity()
            .is_some_and(|i| token.is_some_and(|t| t == i.token.as_str()))
    }

    /// Makes the core do the loader's own updates, and safe mode possible.
    pub fn with_updates(mut self, place: Option<Place>) -> Self {
        if let Some(place) = &place {
            let safe_mode = &self.manager.safe_mode;
            safe_mode.allow(place.dir.clone(), place.on_trial());
            self.manager.keep_trusted_in(place.dir.clone());
        }
        self.updater = Updater::new(self.manager.clone(), place);
        let (updater, client) = (self.updater.clone(), self.client.clone());
        self.steam = Steam::new(self.manager.clone(), updater, client);
        self
    }

    /// For tests: a stand-in for Steam's browser at `address`, where the panel starts within `starts_in`.
    pub fn with_steam(mut self, address: &str, starts_in: std::time::Duration) -> Self {
        self.steam = self.steam.at(address, starts_in);
        self
    }

    /// Makes the core refuse the plugins on the list at `url`; `file` keeps a copy for when it cannot be reached.
    pub fn with_blocklist(mut self, url: &str, file: Option<PathBuf>) -> Self {
        let blocklist = Blocklist::new(self.manager.clone(), Some(url.to_owned()), file);
        self.installer = Installer::new(self.manager.clone(), blocklist);
        self
    }

    pub fn check_blocklist_regularly(&self) {
        let blocklist = self.installer.blocklist.clone();
        tokio::spawn(blocklist.check_regularly(self.client.clone()));
    }

    pub(crate) fn updater(&self) -> &Updater {
        &self.updater
    }

    pub fn steam(&self) -> &Steam {
        &self.steam
    }

    pub fn check_for_updates_regularly(&self) {
        self.updater.check_regularly(self.client.clone());
    }

    pub fn manager(&self) -> Manager {
        self.manager.clone()
    }

    pub fn plugins(&self) -> PluginStates {
        self.manager.states.clone()
    }

    /// The plugins calls are sent to.
    pub fn processes(&self) -> Processes {
        self.manager.processes.clone()
    }

    /// `None`: no route, or arguments it does not take.
    pub fn call(&self, route: &str, args: &[Value]) -> Option<Result<Value, RouteError>> {
        match (route, args) {
            ("utilities/ping", []) => Some(Ok(Value::from("pong"))),
            ("drl/blocked_plugins", []) => Some(Ok(self.installer.blocklist.news())),
            ("drl/github", []) => Some(Ok(self.updater.github.value())),
            ("drl/github_cancel", []) => {
                self.updater.github.cancel();
                Some(Ok(Value::Null))
            }
            ("drl/plugin_states", []) => Some(Ok(self.manager.states.all())),
            // the panel's contract: docs/design/steam.md, "The panel says it started"
            ("drl/panel_ready", [Value::Bool(in_menu)]) => {
                self.steam.panel_ready(*in_menu);
                Some(Ok(Value::Null))
            }
            ("utilities/get_user_info", []) => {
                let user = host_user::name()?;
                let home = host_user::home(&user)?;
                Some(Ok(serde_json::json!({"username": user, "path": home})))
            }

            ("utilities/settings/get", [Value::String(key), default]) => {
                let found = |s: &mut Settings| Ok(s.get(key).unwrap_or(default).clone());
                match key == crate::blocklist::ORIGINS {
                    true => Some(settings_result(self.manager.trusted(found))),
                    false => Some(settings_result(self.manager.settings(found))),
                }
            }
            // where updates may come from: only the core writes it, when the user agrees in its window
            ("utilities/settings/set", [Value::String(key), _])
                if key == crate::blocklist::ORIGINS =>
            {
                Some(Err(RouteError::io(std::io::Error::other(
                    "the core keeps this one",
                ))))
            }
            ("utilities/settings/set", [Value::String(key), value]) => {
                let written = self.manager.settings(|s| s.set(key, value.clone()));
                Some(settings_result(written).map(|()| Value::Null))
            }
            ("utilities/_call_legacy_utility", [Value::String(name), Value::Object(named)]) => {
                Some(Ok(match legacy::call(name, named) {
                    Ok((route, args)) => legacy::answer(self.call(route, &args)?),
                    Err(message) => legacy::failed(&message),
                }))
            }
            _ => self
                .manager
                .call(route, args)
                .or_else(|| self.updater.call(route, args)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drl-routes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn ping_without_arguments_only() {
        let routes = Routes::new(temp_dir("ping"));
        assert!(matches!(routes.call("utilities/ping", &[]), Some(Ok(v)) if v == "pong"));
        assert!(routes.call("utilities/ping", &[json!(1)]).is_none());
        assert!(routes.call("loader/get_plugins", &[]).is_none());
    }

    #[test]
    fn settings_round_trip_in_deckys_format() {
        let dir = temp_dir("settings");
        let routes = Routes::new(dir.clone());
        let get = |args: &[Value]| match routes.call("utilities/settings/get", args) {
            Some(Ok(v)) => v,
            _ => panic!("get not answered"),
        };
        assert_eq!(get(&[json!("store"), json!(0)]), json!(0));
        assert!(matches!(
            routes.call("utilities/settings/set", &[json!("store"), json!(2)]),
            Some(Ok(Value::Null))
        ));
        assert_eq!(get(&[json!("store"), json!(0)]), json!(2));
        // written like Python's json.dump(indent=4, ensure_ascii=False)
        let text = std::fs::read_to_string(dir.join("settings/loader.json")).unwrap();
        assert_eq!(text, "{\n    \"store\": 2\n}");
        // a change made by a plugin is seen at the next call
        std::fs::write(dir.join("settings/loader.json"), "{\"store\": 1}").unwrap();
        assert_eq!(get(&[json!("store"), json!(0)]), json!(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn other_arguments_are_not_taken() {
        let routes = Routes::new(temp_dir("reject"));
        assert!(
            routes
                .call("utilities/settings/get", &[json!("store")])
                .is_none()
        );
        assert!(
            routes
                .call("utilities/settings/get", &[json!(1), json!(0)])
                .is_none()
        );
        assert!(
            routes
                .call("utilities/settings/set", &[json!("a"), json!(1), json!(2)])
                .is_none()
        );
    }
}
