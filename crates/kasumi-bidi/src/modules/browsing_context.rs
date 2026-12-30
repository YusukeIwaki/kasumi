use kasumi_engine::ContextInfo;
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
