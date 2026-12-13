//! An example backend: what a plugin in Rust starts from (docs/plugins/rust.md). Build it with
//! `scripts/build-rust-plugin.sh examples/rust-plugin`.

use std::cell::RefCell;
use std::rc::Rc;

use drl_plugin::{Event, Plugin, Settings, emit, info, json};

fn plugin() -> Plugin {
    let counted = Rc::new(RefCell::new(Settings::open("settings")));
    Plugin::new()
        .method("add", |args| async move {
            match (
                args.first().and_then(|a| a.as_f64()),
                args.get(1).and_then(|b| b.as_f64()),
            ) {
                (Some(a), Some(b)) => Ok(json!(a + b)),
                _ => Err("add takes two numbers".to_owned()),
            }
        })
        // counts its calls in the plugin's settings, which keep it over restarts
        .method("count", move |_| {
            let settings = counted.clone();
            async move {
                let mut settings = settings.borrow_mut();
                let count = settings.get("count").and_then(|c| c.as_u64()).unwrap_or(0) + 1;
                settings.set("count", count).map_err(|e| e.to_string())?;
                Ok(json!(count))
            }
        })
        .method("echo_event", |args| async move {
            emit("echo", args);
            Ok(json!(true))
        })
        .method("about", |_| async {
            Ok(json!({"reloaded": drl_plugin::version(), "features": drl_plugin::features()}))
        })
        .method("restart", |_| async { drl_plugin::restart() })
        .on_main(|| async { info!("started") })
        .on_event(|event| async move {
            info!("event {event:?}");
            let (name, args) = match event {
                Event::GameStart(app) => ("game_start", vec![json!(app)]),
                Event::GameStop(app) => ("game_stop", vec![json!(app)]),
                Event::Suspend => ("suspend", vec![]),
                Event::Resume => ("resume", vec![]),
                _ => return,
            };
            emit(name, args); // the panel hears of it too
        })
        .on_unload(|| async { info!("stopping") })
        .on_uninstall(|| async { info!("uninstalled") })
}

fn main() {
    plugin().run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(
            plugin().call("add", vec![json!(2), json!(0.5)]),
            Ok(json!(2.5))
        );
        assert!(plugin().call("add", vec![json!("x")]).is_err());
    }
}
