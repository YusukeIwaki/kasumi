use std::time::{SystemTime, UNIX_EPOCH};

use kasumi_engine::{Clip, ContextInfo, NavigationInfo, NavigationWait};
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
            let max_depth = match params.get("maxDepth") {
                None => None,
                Some(depth) => match depth.as_u64() {
                    Some(depth) => Some(depth),
                    None => {
                        return Err(BidiError::invalid_argument(
                            "\"maxDepth\" must be a non-negative integer",
                        ));
                    }
                },
            };
            let root = match params.get("root") {
                None => None,
                Some(_) => Some(params::string(params, "root")?),
            };
            let contexts = session.engine.contexts()?;
            // The trees of every tab, or the one tree below `root`, which
            // may be an iframe.
            let tops: Vec<&ContextInfo> = match root {
                None => contexts.iter().filter(|context| context.parent.is_none()).collect(),
                Some(root) => match contexts.iter().find(|context| context.id == root) {
                    Some(context) => vec![context],
                    None => {
                        let message = format!("no browsing context with id \"{root}\"");
                        return Err(BidiError::new(ErrorCode::NoSuchFrame, message));
                    }
                },
            };
            let tree: Vec<Value> = tops
                .into_iter()
                .map(|top| {
                    let mut info = subtree(top, &contexts, max_depth);
                    info["parent"] = json!(top.parent);
                    info
                })
                .collect();
            Ok(json!({ "contexts": tree }))
        }
        "locateNodes" => locate_nodes(session, params),
        "captureScreenshot" => {
            let id = params::string(params, "context")?;
            let invalid = |message: &str| Err(BidiError::invalid_argument(message));
            let document = match params.get("origin").map(Value::as_str) {
                None | Some(Some("viewport")) => false,
                Some(Some("document")) => true,
                Some(_) => return invalid("\"origin\" must be \"viewport\" or \"document\""),
            };
            // The image is a PNG whatever "format" asks for: that is the only encoder.
            let clip = match params.get("clip") {
                None => None,
                Some(clip) => Some(match clip.get("type").and_then(Value::as_str) {
                    Some("box") => {
                        let number = |key: &str| clip.get(key).and_then(Value::as_f64);
                        let (Some(x), Some(y), Some(width), Some(height)) =
                            (number("x"), number("y"), number("width"), number("height"))
                        else {
                            return invalid(
                                "a box clip needs \"x\", \"y\", \"width\" and \"height\"",
                            );
                        };
                        if width < 0.0 || height < 0.0 {
                            return invalid("the size of a box clip cannot be negative");
                        }
                        Clip::Area { x, y, width, height }
                    }
                    Some("element") => {
                        let shared_id = clip
                            .get("element")
                            .and_then(|element| element.get("sharedId"))
                            .and_then(Value::as_str);
                        let Some(shared_id) = shared_id else {
                            return invalid("an element clip needs a node with a \"sharedId\"");
                        };
                        let context = session.engine.context(id)?;
                        Clip::Node(super::input::node_number(&context, shared_id)?)
                    }
                    _ => return invalid("\"clip\" must be of type \"box\" or \"element\""),
                }),
            };
            let png = session.engine.screenshot(id, document, clip)?;
            Ok(json!({ "data": base64(&png) }))
        }
        "traverseHistory" => {
            let context = params::string(params, "context")?;
            let delta = params
                .get("delta")
                .and_then(Value::as_i64)
                .ok_or_else(|| BidiError::invalid_argument("\"delta\" must be an integer"))?;
            session.engine.traverse_history(context, delta)?;
            Ok(json!({}))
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
    let context = session.engine.context(id)?;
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
    let wait = readiness(params)?;
    session.engine.navigate(context, url, wait, move |result| answer(navigate_result(result)));
    Ok(())
}

/// `browsingContext.reload`. Answers like `navigate`.
pub fn reload(
    session: &mut Session,
    params: &Value,
    answer: impl FnOnce(CommandResult) + Send + 'static,
) -> Result<(), BidiError> {
    let context = params::string(params, "context")?;
    // There is no cache to ignore: every reload fetches the document.
    if params.get("ignoreCache").is_some_and(|ignore| !ignore.is_boolean()) {
        return Err(BidiError::invalid_argument("\"ignoreCache\" must be a boolean"));
    }
    let wait = readiness(params)?;
    session.engine.reload(context, wait, move |result| answer(navigate_result(result)));
    Ok(())
}

/// `browsingContext.ReadinessState`, the `wait` of a command that navigates.
fn readiness(params: &Value) -> Result<NavigationWait, BidiError> {
    match params.get("wait").map(Value::as_str) {
        None | Some(Some("none")) => Ok(NavigationWait::Started),
        Some(Some("interactive")) => Ok(NavigationWait::Interactive),
        Some(Some("complete")) => Ok(NavigationWait::Complete),
        Some(_) => Err(BidiError::invalid_argument(
            "\"wait\" must be \"none\", \"interactive\" or \"complete\"",
        )),
    }
}

/// `browsingContext.NavigateResult`.
fn navigate_result(result: kasumi_engine::Result<NavigationInfo>) -> CommandResult {
    let navigation = result?;
    Ok(json!({ "navigation": navigation.navigation, "url": navigation.url }))
}

/// `browsingContext.NavigationInfo`.
pub fn navigation_info(navigation: &NavigationInfo) -> Value {
    json!({
        "context": navigation.context,
        "navigation": navigation.navigation,
        "timestamp": timestamp(navigation.at),
        "url": navigation.url,
    })
}

/// Milliseconds since the epoch.
pub fn timestamp(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

/// `browsingContext.Info` for a context as an event reports it: with its
/// parent, and without its children.
pub fn info(context: &ContextInfo) -> Value {
    json!({
        "context": context.id,
        "url": context.url,
        "children": null,
        "parent": context.parent,
        "originalOpener": null,
        "userContext": "default",
        "clientWindow": "window-1",
    })
}

/// `browsingContext.Info` for a context and, nested, the contexts of the
/// iframes below it, `depth` levels deep: past that, the children are not
/// told (null). Only the top of a tree names its parent.
fn subtree(context: &ContextInfo, all: &[ContextInfo], depth: Option<u64>) -> Value {
    let children: Option<Vec<Value>> = (depth != Some(0)).then(|| {
        all.iter()
            .filter(|child| child.parent.as_deref() == Some(context.id.as_str()))
            .map(|child| subtree(child, all, depth.map(|depth| depth - 1)))
            .collect()
    });
    json!({
        "context": context.id,
        "url": context.url,
        "children": children,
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
