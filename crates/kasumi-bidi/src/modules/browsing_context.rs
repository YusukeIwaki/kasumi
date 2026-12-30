use std::time::UNIX_EPOCH;

use kasumi_engine::{ContextInfo, NavigationInfo};
use serde_json::{Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::{Session, params};

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "create" => {
            let kind = params::string(params, "type")?;
            if kind != "tab" && kind != "window" {
                return Err(BidiError::invalid_argument(
                    "\"type\" must be \"tab\" or \"window\"",
                ));
            }
            let context = session.engine.create_context()?;
            Ok(json!({ "context": context.id }))
        }
        "getTree" => {
            let contexts = session.engine.contexts()?;
            Ok(json!({ "contexts": contexts.iter().map(info).collect::<Vec<_>>() }))
        }
        "navigate" => {
            let context = params::string(params, "context")?;
            let url = params::string(params, "url")?;
            // The engine only returns once the document has loaded, so every
            // readiness state is already reached when the command completes.
            match params.get("wait") {
                None => {}
                Some(Value::String(wait))
                    if ["none", "interactive", "complete"].contains(&wait.as_str()) => {}
                Some(_) => {
                    return Err(BidiError::invalid_argument(
                        "\"wait\" must be \"none\", \"interactive\" or \"complete\"",
                    ));
                }
            }
            let navigation = session.engine.navigate(context, url)?;
            Ok(json!({ "navigation": navigation.navigation, "url": navigation.url }))
        }
        "close" => {
            session
                .engine
                .close_context(params::string(params, "context")?)?;
            Ok(json!({}))
        }
        _ => Err(BidiError::new(
            ErrorCode::UnknownCommand,
            format!("browsingContext.{command}"),
        )),
    }
}

/// `browsingContext.NavigationInfo`.
pub fn navigation_info(navigation: &NavigationInfo) -> Value {
    let timestamp = navigation
        .at
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64);
    json!({
        "context": navigation.context,
        "navigation": navigation.navigation,
        "timestamp": timestamp,
        "url": navigation.url,
    })
}

/// `browsingContext.Info` for a top-level context.
pub fn info(context: &ContextInfo) -> Value {
    json!({
        "context": context.id,
        "url": context.url,
        "children": [],
        "parent": null,
        "originalOpener": null,
        "userContext": "default",
        "clientWindow": "window-1",
    })
}
