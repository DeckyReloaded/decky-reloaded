//! Utilities as plugins from before API version 1 call them, with named arguments and an answer that says whether it
//! worked: `utilities/_call_legacy_utility` and `POST /methods/<name>` (CONTRACT.md §3.3).

use serde_json::{Map, Value, json};

use crate::routes::RouteError;

pub(crate) const HTTP_REQUEST: &str = "utilities/http_request";

/// The same call as a route with positional arguments, or why Python refuses it, in its words.
pub(crate) fn call(
    name: &str,
    given: &Map<String, Value>,
) -> Result<(&'static str, Vec<Value>), String> {
    const REQUIRED: Option<Value> = None;
    let (route, parameters): (_, Vec<(&str, Option<Value>)>) = match name {
        "ping" => return Ok(("utilities/ping", vec![])), // takes and ignores any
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
        _ => return Err(python_repr(name)), // a KeyError
    };
    let method = python_name(name);
    if let Some(key) = given
        .keys()
        .find(|key| !parameters.iter().any(|(name, _)| name == key))
    {
        return Err(format!(
            "{method} got an unexpected keyword argument '{key}'"
        ));
    }
    let mut args = vec![];
    let mut missing = vec![];
    for (name, default) in parameters {
        match given.get(name).cloned().or(default) {
            Some(value) => args.push(value),
            None => missing.push(format!("'{name}'")),
        }
    }
    let names = match missing.as_slice() {
        [] => return Ok((route, args)),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    };
    let (count, s) = (missing.len(), if missing.len() == 1 { "" } else { "s" });
    Err(format!(
        "{method} missing {count} required positional argument{s}: {names}"
    ))
}

/// What Python says when the arguments are not a JSON object.
pub(crate) fn not_named(name: &str, given: &Value) -> String {
    if let Err(unknown) = call(name, &Map::new())
        && unknown == python_repr(name)
    {
        return unknown;
    }
    let kind = match given {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    };
    let method = python_name(name);
    format!("decky_loader.utilities.{method} argument after ** must be a mapping, not {kind}")
}

fn python_name(name: &str) -> String {
    let suffix = if name == "http_request" {
        "_legacy"
    } else {
        ""
    };
    format!("Utilities.{name}{suffix}()")
}

/// What Python takes for yes.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(yes) => *yes,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(list) => !list.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

/// A text as Python shows it in errors.
pub(crate) fn python_repr(text: &str) -> String {
    let text = text.replace('\\', "\\\\");
    if text.contains('\'') && !text.contains('"') {
        return format!("\"{text}\"");
    }
    format!("'{}'", text.replace('\'', "\\'"))
}

pub(crate) fn answer(result: Result<Value, RouteError>) -> Value {
    match result {
        Ok(result) => json!({"result": result, "success": true}),
        Err(e) => failed(&e.message),
    }
}

pub(crate) fn failed(message: &str) -> Value {
    json!({"result": message, "success": false})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_arguments_become_positional() {
        let call = |name: &str, args: Value| super::call(name, args.as_object().unwrap());
        assert_eq!(
            call("http_request", json!({"url": "u", "method": "GET"})),
            Ok((
                HTTP_REQUEST,
                vec!["GET".into(), "u".into(), json!({}), Value::Null]
            ))
        );
        assert!(call("ping", json!({"anything": 1})).is_ok());
        assert_eq!(
            call("filepicker_ls", json!({"max": 5})).unwrap().1[8],
            json!(5)
        );
        for (name, args, error) in [
            (
                "get_setting",
                json!({"key": "a"}),
                "Utilities.get_setting() missing 1 required positional argument: 'default'",
            ),
            (
                "get_user_info",
                json!({"x": 1}),
                "Utilities.get_user_info() got an unexpected keyword argument 'x'",
            ),
            (
                "execute_in_tab",
                json!({}),
                "Utilities.execute_in_tab() missing 3 required positional arguments: 'tab', 'run_async', and 'code'",
            ),
            ("it's", json!({}), "\"it's\""),
        ] {
            assert_eq!(call(name, args).unwrap_err(), error);
        }
        assert_eq!(not_named("nothing", &json!([])), "'nothing'");
    }
}
