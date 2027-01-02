//! What the core answers when nothing took a request: the refusals of Decky's backend (its `wsrouter.py`, `loader.py` and
//! `csrf_middleware` in `helpers.py`), in its words where a plugin or the panel can see them.

use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Method, Response, StatusCode};
use serde_json::{Value, json};

use crate::legacy::{failed, python_repr};
use crate::manager::Manager;
use crate::requests;
use crate::routes::{RouteError, Routes};
use crate::ws::reply;
use crate::{Body, full, plain};

/// Every route of Decky's WebSocket.
const ROUTES: [&str; 39] = [
    "instrumentation/resolve_scope",
    "loader/call_legacy_plugin_method",
    "loader/call_plugin_method",
    "loader/get_plugins",
    "loader/reload_plugin",
    "updater/check_for_updates",
    "updater/do_restart",
    "updater/do_shutdown",
    "updater/do_update",
    "updater/download_testing_version",
    "updater/get_testing_versions",
    "updater/get_version_info",
    "utilities/_call_legacy_utility",
    "utilities/allow_remote_debugging",
    "utilities/cancel_plugin_install",
    "utilities/close_cef_socket",
    "utilities/confirm_plugin_install",
    "utilities/disable_plugin",
    "utilities/disable_rdt",
    "utilities/disallow_remote_debugging",
    "utilities/enable_plugin",
    "utilities/enable_rdt",
    "utilities/execute_in_tab",
    "utilities/filepicker_ls",
    "utilities/get_tab_id",
    "utilities/get_user_info",
    "utilities/http_request",
    "utilities/inject_css_into_tab",
    "utilities/install_plugin",
    "utilities/install_plugins",
    "utilities/ping",
    "utilities/remove_css_from_tab",
    "utilities/restart_webhelper",
    "utilities/set_all_plugins_disabled",
    "utilities/settings/get",
    "utilities/settings/set",
    "utilities/start_ssh",
    "utilities/stop_ssh",
    "utilities/uninstall_plugin",
];

/// The answer to call `id`, which no route of the core took.
pub(crate) fn call(manager: &Manager, route: &str, args: &[Value], id: i64) -> String {
    if !ROUTES.contains(&route) {
        let error = format!("Route {route} does not exist."); // here the text is in `error`, not `message`
        return json!({"type": -1, "id": id, "error": {"error": error, "name": "RouteNotFoundError", "traceback": null}})
            .to_string();
    }
    let answer = match (route, args) {
        (
            "loader/call_plugin_method" | "loader/call_legacy_plugin_method",
            [Value::String(name), Value::String(method), ..],
        ) => {
            let legacy = route == "loader/call_legacy_plugin_method";
            match manager.refused_call(name, method) {
                None => Err(unknown(name)),
                Some(message) if legacy => Ok(failed(&message)),
                Some(message) => Err(RouteError {
                    name: "RuntimeError",
                    message,
                }),
            }
        }
        (
            "loader/reload_plugin"
            | "utilities/disable_plugin"
            | "utilities/confirm_plugin_install"
            | "utilities/cancel_plugin_install",
            [Value::String(name), ..],
        ) => Err(unknown(name)),
        ("utilities/enable_plugin" | "utilities/uninstall_plugin", [Value::String(_), ..]) => {
            Err(RouteError {
                name: "AssertionError", // there is no such plugin
                message: String::new(),
            })
        }
        ("utilities/_call_legacy_utility", [Value::String(name), ..]) => Ok(utility(name)),
        _ => {
            eprintln!("core: {route} was called with arguments it does not take");
            Err(RouteError {
                name: "TypeError",
                message: format!("{route} does not take these arguments"),
            })
        }
    };
    reply(id, answer)
}

/// Python's error for a name that is not in a dictionary.
fn unknown(name: &str) -> RouteError {
    RouteError {
        name: "KeyError",
        message: python_repr(name),
    }
}

pub(crate) fn utility(name: &str) -> Value {
    failed(&format!(
        "there is no utility '{name}', or it does not take these arguments"
    ))
}

/// The answer to an HTTP request nothing in the core took.
pub(crate) fn http(routes: &Routes, request: &Parts) -> Response<Body> {
    let (method, uri, headers) = (&request.method, &request.uri, &request.headers);
    let path = uri.path();
    let origin = headers.get(header::ORIGIN);
    if method == Method::OPTIONS {
        return preflight(path, headers, origin);
    }
    let anyone = ["/auth/token", "/static/", "/frontend/", "/fetch", "/ws"];
    let part_of_plugin = || {
        let mut parts = path.split('/').skip(1);
        parts.next() == Some("plugins")
            && parts.any(|part| ["assets", "data", "dist"].contains(&part))
    };
    let allowed = routes.is_authorized(headers)
        || anyone.iter().any(|p| path.starts_with(p))
        || part_of_plugin();
    let query = || uri.query().unwrap_or_default().split('&');
    let token = routes.token().unwrap_or_default();
    let trouble = || {
        plain(
            StatusCode::INTERNAL_SERVER_ERROR,
            "500 Internal Server Error\n\nServer got itself in trouble",
        )
    };
    let not_allowed = || plain(StatusCode::METHOD_NOT_ALLOWED, "405: Method Not Allowed");
    let reads = [Method::GET, Method::HEAD].contains(method);
    let mut response = match path {
        // not an address of Decky's, so without its headers for Steam's window
        _ if !allowed && path.starts_with("/plugins/") && !path.ends_with("/frontend_bundle") => {
            return plain(StatusCode::FORBIDDEN, "Forbidden");
        }
        _ if !allowed => plain(StatusCode::FORBIDDEN, "Forbidden"),
        "/ws" | "/fetch" if !query().any(|part| part.starts_with("auth=")) => trouble(),
        "/ws" | "/fetch" if !query().any(|part| part.strip_prefix("auth=") == Some(&token)) => {
            plain(StatusCode::FORBIDDEN, "Forbidden")
        }
        "/ws" => plain(StatusCode::BAD_REQUEST, "Bad Request"),
        "/fetch" => trouble(), // an address the core cannot ask
        _ if path.starts_with("/plugins/") && reads => trouble(), // there is no such plugin
        _ if path.starts_with("/plugins/") => return not_allowed(),
        _ if path.starts_with("/methods/") && reads => return not_allowed(),
        "/auth/token" => plain(StatusCode::BAD_GATEWAY, "Bad Gateway"), // the plugins are not started yet
        _ => return plain(StatusCode::NOT_FOUND, "404: Not Found"),
    };
    requests::allow_steam(response.headers_mut(), origin.cloned());
    response
}

/// Steam's window asks before a request with the token in a header (`aiohttp_cors`).
fn preflight(path: &str, headers: &HeaderMap, origin: Option<&HeaderValue>) -> Response<Body> {
    let answered = [
        "/auth/token",
        "/fetch",
        "/frontend/",
        "/locales/",
        "/methods/",
        "/plugins/",
        "/ws",
    ];
    if !answered.iter().any(|p| path.starts_with(p)) {
        return plain(StatusCode::NOT_FOUND, "404: Not Found");
    }
    let method = headers.get(header::ACCESS_CONTROL_REQUEST_METHOD);
    let steam = crate::steam::known().origin.as_str();
    let (Some(origin), Some(method)) = (origin.filter(|o| *o == steam), method) else {
        return plain(StatusCode::FORBIDDEN, "CORS preflight request failed");
    };
    let mut response = Response::new(full(Default::default()));
    let out = response.headers_mut();
    out.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
    out.insert(
        header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
        HeaderValue::from_static("true"),
    );
    out.insert(header::ACCESS_CONTROL_ALLOW_METHODS, method.clone());
    if let Some(names) = headers.get(header::ACCESS_CONTROL_REQUEST_HEADERS) {
        out.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, names.clone());
    }
    // Chromium's Private Network Access asks before a page reaches this device; Decky never says yes
    let private = headers.get("access-control-request-private-network");
    if private.is_some_and(|asked| asked == "true") {
        let yes = HeaderValue::from_static("true");
        out.insert("access-control-allow-private-network", yes);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_network_access_only_for_steam() {
        let ask = |origin: &'static str, private: bool| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
            headers.insert(
                header::ACCESS_CONTROL_REQUEST_METHOD,
                HeaderValue::from_static("GET"),
            );
            if private {
                let yes = HeaderValue::from_static("true");
                headers.insert("access-control-request-private-network", yes);
            }
            preflight("/frontend/index.js", &headers, headers.get(header::ORIGIN))
        };
        let allowed = |response: &Response<Body>| {
            response
                .headers()
                .get("access-control-allow-private-network")
                .cloned()
        };
        let steam = ask("https://steamloopback.host", true);
        assert_eq!(steam.status(), StatusCode::OK);
        assert_eq!(allowed(&steam).unwrap(), "true");
        // as before for everything else
        assert_eq!(allowed(&ask("https://steamloopback.host", false)), None);
        let other = ask("https://example.com", true);
        assert_eq!(other.status(), StatusCode::FORBIDDEN);
        assert_eq!(allowed(&other), None);
    }
}
