//! WebSocket routes the core answers itself (docs/compat/CONTRACT.md §3.3). Every other route, and every call whose
//! arguments the backend would reject, still goes to the backend: its error messages stay the reference.

use std::path::PathBuf;

use drl_settings::Settings;

use crate::plugins::Processes;
use crate::supervisor::PluginStates;
use crate::{filepicker, host_user};
use serde_json::Value;

pub struct Routes {
    /// `$PRIVILEGED_PATH/settings` like the backend's `SettingsManager("loader")`; unknown: settings go to the backend.
    settings_dir: Option<PathBuf>,
    plugins: PluginStates,
    processes: Processes,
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

impl Routes {
    pub fn new(settings_dir: Option<PathBuf>) -> Self {
        Self {
            settings_dir,
            plugins: PluginStates::default(),
            processes: Processes::default(),
        }
    }

    /// Kept up to date by the supervisor (`host.rs`).
    pub fn plugins(&self) -> PluginStates {
        self.plugins.clone()
    }

    /// The plugins calls are sent to, kept up to date by `host.rs`.
    pub fn processes(&self) -> Processes {
        self.processes.clone()
    }

    pub fn from_env() -> Self {
        Self::new(privileged_path().map(|r| r.join("settings")))
    }

    /// `Some` when the call is answered here, `None` when it goes to the backend.
    pub fn call(&self, route: &str, args: &[Value]) -> Option<Result<Value, RouteError>> {
        match (route, args) {
            ("utilities/ping", []) => Some(Ok(Value::from("pong"))),
            ("drl/plugin_states", []) => Some(Ok(self.plugins.all())),
            ("utilities/get_user_info", []) => {
                let user = host_user::name()?;
                let home = host_user::home(&user)?;
                Some(Ok(serde_json::json!({"username": user, "path": home})))
            }
            ("utilities/filepicker_ls", args) => {
                let query = filepicker::parse(args)?;
                filepicker::list(&query, || host_user::home(&host_user::name()?)).map(Ok)
            }
            ("utilities/settings/get", [Value::String(key), default]) => {
                let settings = self.settings()?;
                Some(Ok(settings
                    .get(key)
                    .cloned()
                    .unwrap_or_else(|| default.clone())))
            }
            ("utilities/settings/set", [Value::String(key), value]) => {
                let mut settings = self.settings()?;
                Some(
                    settings
                        .set(key, value.clone())
                        .map(|()| Value::Null)
                        .map_err(|e| RouteError {
                            name: "OSError",
                            message: e.to_string(),
                        }),
                )
            }
            _ => None,
        }
    }

    /// loader.json read fresh: the backend writes it too (disabled plugins, plugin order, update branch).
    fn settings(&self) -> Option<Settings> {
        let dir = self.settings_dir.as_ref()?;
        match Settings::open(dir, "loader") {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("core: cannot open loader settings, the backend answers: {e}");
                None
            }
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
        let text = std::fs::read_to_string(dir.join("loader.json")).unwrap();
        assert_eq!(text, "{\n    \"store\": 2\n}");
        // a change made by the backend is seen at the next call
        std::fs::write(dir.join("loader.json"), "{\"store\": 1}").unwrap();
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
