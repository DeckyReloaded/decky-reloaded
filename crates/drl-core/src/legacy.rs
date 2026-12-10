//! Utilities as plugins from before API version 1 call them, with named arguments and an answer that says whether it
//! worked: `utilities/_call_legacy_utility` and `POST /methods/<name>` (CONTRACT.md §3.3).

use serde_json::{Map, Value, json};

use crate::routes::RouteError;

pub(crate) const HTTP_REQUEST: &str = "utilities/http_request";

/// The same call as a route with positional arguments. `None`: the backend's, also when Python would refuse the
/// arguments: its error messages stay the reference.
pub(crate) fn call(name: &str, given: &Map<String, Value>) -> Option<(&'static str, Vec<Value>)> {
    const REQUIRED: Option<Value> = None;
    let (route, parameters): (_, Vec<(&str, Option<Value>)>) = match name {
        "ping" => return Some(("utilities/ping", vec![])), // takes and ignores any
        "get_user_info" => ("utilities/get_user_info", vec![]),
        "get_setting" => (
            "utilities/settings/get",
            vec![("key", REQUIRED), ("default", REQUIRED)],
        ),
        "set_setting" => (
            "utilities/settings/set",
            vec![("key", REQUIRED), ("value", REQUIRED)],
        ),
        "filepicker_ls" => (
            "utilities/filepicker_ls",
            vec![
                ("path", Some(Value::Null)),
                ("include_files", Some(true.into())),
                ("include_folders", Some(true.into())),
                ("include_ext", Some(Value::Null)),
                ("include_hidden", Some(false.into())),
                ("order_by", Some("name_desc".into())),
                ("filter_for", Some(Value::Null)),
                ("page", Some(1.into())),
                ("max", Some(1000.into())),
            ],
        ),
        "execute_in_tab" => (
            "utilities/execute_in_tab",
            vec![
                ("tab", REQUIRED),
                ("run_async", REQUIRED),
                ("code", REQUIRED),
            ],
        ),
        "inject_css_into_tab" => (
            "utilities/inject_css_into_tab",
            vec![("tab", REQUIRED), ("style", REQUIRED)],
        ),
        "remove_css_from_tab" => (
            "utilities/remove_css_from_tab",
            vec![("tab", REQUIRED), ("css_id", REQUIRED)],
        ),
        "get_tab_id" => ("utilities/get_tab_id", vec![("name", REQUIRED)]),
        "http_request" => (
            HTTP_REQUEST,
            vec![
                ("method", REQUIRED),
                ("url", REQUIRED),
                ("extra_opts", Some(json!({}))),
                ("timeout", Some(Value::Null)),
            ],
        ),
        _ => return None,
    };
    if given
        .keys()
        .any(|key| !parameters.iter().any(|(name, _)| name == key))
    {
        return None;
    }
    let args = parameters
        .into_iter()
        .map(|(name, default)| given.get(name).cloned().or(default));
    Some((route, args.collect::<Option<_>>()?))
}

pub(crate) fn answer(result: Result<Value, RouteError>) -> Value {
    match result {
        Ok(result) => json!({"result": result, "success": true}),
        Err(e) => json!({"result": e.message, "success": false}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_arguments_become_positional() {
        let call = |name: &str, args: Value| super::call(name, args.as_object().unwrap());
        assert_eq!(
            call("http_request", json!({"url": "u", "method": "GET"})),
            Some((
                HTTP_REQUEST,
                vec!["GET".into(), "u".into(), json!({}), Value::Null]
            ))
        );
        assert!(call("ping", json!({"anything": 1})).is_some());
        assert_eq!(
            call("filepicker_ls", json!({"max": 5})).unwrap().1[8],
            json!(5)
        );
        // a required one is missing, an unknown one, not the core's
        assert!(call("get_setting", json!({"key": "a"})).is_none());
        assert!(call("get_user_info", json!({"x": 1})).is_none());
        assert!(call("execute_in_tab", json!({})).is_none());
        assert!(call("nothing", json!({})).is_none());
    }
}
