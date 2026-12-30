use std::time::UNIX_EPOCH;

use kasumi_engine::{ContextInfo, NavigationInfo, NavigationWait};
use serde_json::{Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::modules::script;
use crate::{Session, params};

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "create" => {
            let kind = params::string(params, "type")?;
            if kind != "tab" && kind != "window" {
                return Err(BidiError::invalid_argument("\"type\" must be \"tab\" or \"window\""));
            }
            let context = session.engine.create_context()?;
            Ok(json!({ "context": context.id }))
        }
        "getTree" => {
            let contexts = session.engine.contexts()?;
            Ok(json!({ "contexts": contexts.iter().map(info).collect::<Vec<_>>() }))
        }
        "locateNodes" => locate_nodes(session, params),
        "captureScreenshot" => {
            let png = session.engine.screenshot(params::string(params, "context")?)?;
            Ok(json!({ "data": base64(&png) }))
        }
        "close" => {
            session.engine.close_context(params::string(params, "context")?)?;
            Ok(json!({}))
        }
        _ => Err(BidiError::new(ErrorCode::UnknownCommand, format!("browsingContext.{command}"))),
    }
}

/// `browsingContext.locateNodes`. The search itself happens inside the realm,
/// in the helper of the script module.
fn locate_nodes(session: &mut Session, params: &Value) -> CommandResult {
    let id = params::string(params, "context")?;
    let locator = params::object(params, "locator")?;
    let invalid = |message: &str| Err(BidiError::invalid_argument(message));
    let optional =
        |value: &Value, key: &str, valid: fn(&Value) -> bool| value.get(key).is_none_or(valid);
    match params::string(locator, "type")? {
        "css" => {
            params::string(locator, "value")?;
        }
        "innerText" => {
            params::string(locator, "value")?;
            if !optional(locator, "ignoreCase", Value::is_boolean)
                || !optional(locator, "maxDepth", Value::is_u64)
                || !optional(locator, "matchType", |kind| kind == "full" || kind == "partial")
            {
                return invalid(
                    "an innerText locator takes a boolean \"ignoreCase\", a non-negative \
                     \"maxDepth\" and a \"matchType\" of \"full\" or \"partial\"",
                );
            }
        }
        "accessibility" => {
            let value = params::object(locator, "value")?;
            if !optional(value, "role", Value::is_string)
                || !optional(value, "name", Value::is_string)
            {
                return invalid("\"role\" and \"name\" must be strings");
            }
        }
        "xpath" | "context" => {
            return Err(BidiError::new(
                ErrorCode::UnsupportedOperation,
                "this kind of locator is not supported yet",
            ));
        }
        _ => return invalid("unknown kind of locator"),
    }
    let mut request = script::result_options(params)?;
    request["op"] = json!("locate");
    request["locator"] = locator.clone();
    match params.get("maxNodeCount") {
        None => {}
        Some(count) if count.as_u64().is_some_and(|count| count >= 1) => {
            request["maxNodeCount"] = count.clone();
        }
        Some(_) => return invalid("\"maxNodeCount\" must be a positive integer"),
    }
    match params.get("startNodes") {
        None => {}
        Some(Value::Array(nodes))
            if !nodes.is_empty()
                && nodes.iter().all(|node| node.get("sharedId").is_some_and(Value::is_string)) =>
        {
            request["startNodes"] = json!(nodes);
        }
        Some(_) => return invalid("\"startNodes\" must be a list of one or more nodes"),
    }
    let contexts = session.engine.contexts()?;
    let context = contexts
        .into_iter()
        .find(|context| context.id == id)
        .ok_or_else(|| BidiError::new(ErrorCode::NoSuchFrame, format!("no such context: {id}")))?;
    script::run(session, &context, request, None)
}

/// `browsingContext.navigate`. Answers through `answer` once the navigation
/// has come as far as `wait` asks for.
pub fn navigate(
    session: &mut Session,
    params: &Value,
    answer: impl FnOnce(CommandResult) + Send + 'static,
) -> Result<(), BidiError> {
    let context = params::string(params, "context")?;
    let url = params::string(params, "url")?;
    let wait = match params.get("wait").map(Value::as_str) {
        None | Some(Some("none")) => NavigationWait::Started,
        Some(Some("interactive")) => NavigationWait::Interactive,
        Some(Some("complete")) => NavigationWait::Complete,
        Some(_) => {
            return Err(BidiError::invalid_argument(
                "\"wait\" must be \"none\", \"interactive\" or \"complete\"",
            ));
        }
    };
    session.engine.navigate(context, url, wait, move |result| {
        answer(match result {
            Ok(navigation) => {
                Ok(json!({ "navigation": navigation.navigation, "url": navigation.url }))
            }
            Err(error) => Err(error.into()),
        });
    });
    Ok(())
}

/// `browsingContext.NavigationInfo`.
pub fn navigation_info(navigation: &NavigationInfo) -> Value {
    let timestamp =
        navigation.at.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);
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

/// RFC 4648 §4 base64.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = u32::from(chunk[0]) << 16
            | u32::from(*chunk.get(1).unwrap_or(&0)) << 8
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..4 {
            if index <= chunk.len() {
                output.push(ALPHABET[(group >> (18 - 6 * index) & 63) as usize] as char);
            } else {
                output.push('=');
            }
        }
    }
    output
}
