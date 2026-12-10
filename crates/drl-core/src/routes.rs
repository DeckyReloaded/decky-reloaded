//! WebSocket routes the core answers itself (docs/compat/CONTRACT.md §3.3). Every other route, and every call whose
//! arguments the backend would reject, still goes to the backend: its error messages stay the reference.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use crate::installer::Installer;
use crate::manager::Manager;
use crate::plugins::{Processes, lock};
use crate::supervisor::PluginStates;
use crate::updater::{Place, Updater};
use crate::ws::reply;
use crate::{filepicker, host_user, net, requests};
use serde_json::Value;

pub struct Routes {
    manager: Manager,
    installer: Installer,
    updater: Updater,
    /// `None`: the backend makes the requests to the internet.
    client: Option<net::Client>,
}

/// The folder with `plugins` and `settings` from the service environment, found like the backend finds it.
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

impl Routes {
    /// `root`: the folder with `plugins` and `settings`; unknown: their routes go to the backend.
    pub fn new(root: Option<PathBuf>) -> Self {
        let manager = Manager::new(root);
        Self {
            installer: Installer::new(manager.clone()),
            updater: Updater::new(manager.clone(), None),
            manager,
            client: net::Client::new(),
        }
    }

    /// What a request to the internet needs; `None` leaves it to the backend.
    pub(crate) fn network(&self) -> Option<(net::Client, requests::Identity)> {
        Some((self.client.clone()?, self.manager.identity()?))
    }

    /// Starts a call that is answered later; `false`: not one, or the backend's.
    pub(crate) fn start_call(&self, route: &str, args: &[Value], id: i64, token: u64) -> bool {
        if route != "utilities/http_request" {
            let network = || self.network();
            return self.manager.start_call(route, args, id, token)
                || self.installer.start_call(network, route, args, id, token)
                || self
                    .updater
                    .start_call(self.client.as_ref(), route, args, id, token);
        }
        let Some((client, identity)) = self.network() else {
            return false;
        };
        let Some(call) = requests::Call::parse(args, &identity.user_agent) else {
            return false;
        };
        let frontend = self.processes().frontend;
        tokio::spawn(async move {
            let text = reply(id, call.run(&client).await);
            lock(&frontend).finish(id, token, text);
        });
        true
    }

    /// Makes the core do the loader's own updates.
    pub fn with_updates(mut self, place: Option<Place>) -> Self {
        let place = place.filter(|_| self.client.is_some());
        self.manager
            .updates
            .store(place.is_some(), Ordering::Relaxed);
        self.updater = Updater::new(self.manager.clone(), place);
        self
    }

    pub fn check_for_updates_regularly(&self) {
        if let Some(client) = self.client.clone() {
            self.updater.check_regularly(client);
        }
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

    pub fn from_env() -> Self {
        Self::new(privileged_path())
    }

    /// `Some` when the call is answered here, `None` when it goes to the backend.
    pub fn call(&self, route: &str, args: &[Value]) -> Option<Result<Value, RouteError>> {
        match (route, args) {
            ("utilities/ping", []) => Some(Ok(Value::from("pong"))),
            ("drl/plugin_states", []) => Some(Ok(self.manager.states.all())),
            ("utilities/get_user_info", []) => {
                let user = host_user::name()?;
                let home = host_user::home(&user)?;
                Some(Ok(serde_json::json!({"username": user, "path": home})))
            }
            ("utilities/filepicker_ls", args) => {
                let query = filepicker::parse(args)?;
                filepicker::list(&query, || host_user::home(&host_user::name()?)).map(Ok)
            }
            ("utilities/settings/get", [Value::String(key), default]) => self
                .manager
                .settings(|s| Ok(s.get(key).cloned().unwrap_or_else(|| default.clone()))),
            ("utilities/settings/set", [Value::String(key), value]) => {
                let written = self.manager.settings(|s| s.set(key, value.clone()))?;
                Some(written.map(|()| Value::Null).map_err(RouteError::io))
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
        let routes = Routes::new(None);
        assert!(matches!(routes.call("utilities/ping", &[]), Some(Ok(v)) if v == "pong"));
        assert!(routes.call("utilities/ping", &[json!(1)]).is_none());
        assert!(routes.call("loader/get_plugins", &[]).is_none());
    }

    #[test]
    fn settings_round_trip_in_the_backend_format() {
        let dir = temp_dir("settings");
        let routes = Routes::new(Some(dir.clone()));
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
        // a change made by the backend is seen at the next call
        std::fs::write(dir.join("settings/loader.json"), "{\"store\": 1}").unwrap();
        assert_eq!(get(&[json!("store"), json!(0)]), json!(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn calls_the_backend_would_reject_go_to_it() {
        let routes = Routes::new(Some(temp_dir("reject")));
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
        // without a known settings folder the backend answers
        assert!(
            Routes::new(None)
                .call("utilities/settings/get", &[json!("a"), json!(0)])
                .is_none()
        );
    }
}
