//! The `script` module. Values never leave the realm as such: a helper script
//! (`script.js`) serializes them there, and keeps the objects the client owns.

use kasumi_engine::{ContextInfo, HelperCall, JsValue};
use serde_json::{Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::{Session, params};

/// Runs inside every realm that a `script` command touches.
const HELPER: &str = include_str!("script.js");

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "disown" => disown(session, params),
        "getRealms" => get_realms(session, params),
        _ => Err(BidiError::new(ErrorCode::UnknownCommand, format!("script.{command}"))),
    }
}

/// What answers a command whose result may take a while.
pub type Answer = Box<dyn FnOnce(CommandResult) + Send>;

/// `script.evaluate`. With `awaitPromise`, the answer waits for the promise
/// the script produced; other commands are handled in the meantime.
pub fn evaluate(session: &mut Session, params: &Value, answer: Answer) -> Result<(), BidiError> {
    let expression = params::string(params, "expression")?;
    let await_promise = params::boolean(params, "awaitPromise")?;
    let context = target(session, params)?;
    let mut request = result_options(params)?;
    request["op"] = json!("evaluate");
    request["awaitPromise"] = json!(await_promise);
    run_later(session, &context, request, Some(expression), answer);
    Ok(())
}

/// `script.callFunction`. Waits like `script.evaluate`.
pub fn call_function(
    session: &mut Session,
    params: &Value,
    answer: Answer,
) -> Result<(), BidiError> {
    let declaration = params::string(params, "functionDeclaration")?;
    let await_promise = params::boolean(params, "awaitPromise")?;
    let context = target(session, params)?;
    let arguments = match params.get("arguments") {
        None => json!([]),
        Some(Value::Array(arguments)) => json!(arguments),
        Some(_) => return Err(BidiError::invalid_argument("\"arguments\" must be a list")),
    };
    let mut request = result_options(params)?;
    request["op"] = json!("call");
    request["functionDeclaration"] = json!(declaration);
    request["arguments"] = arguments;
    if let Some(this) = params.get("this") {
        request["this"] = this.clone();
    }
    request["awaitPromise"] = json!(await_promise);
    run_later(session, &context, request, None, answer);
    Ok(())
}

fn disown(session: &mut Session, params: &Value) -> CommandResult {
    let handles = params::string_list(params, "handles")?;
    let context = target(session, params)?;
    run(session, &context, json!({ "op": "disown", "handles": handles }), None)
}

fn get_realms(session: &mut Session, params: &Value) -> CommandResult {
    let wanted = match params.get("context") {
        None => None,
        Some(_) => Some(params::string(params, "context")?),
    };
    let kind = match params.get("type") {
        None => None,
        Some(_) => Some(params::string(params, "type")?),
    };
    let contexts = session.engine.contexts()?;
    if let Some(wanted) = wanted
        && !contexts.iter().any(|context| context.id == wanted)
    {
        return Err(BidiError::new(ErrorCode::NoSuchFrame, format!("no such context: {wanted}")));
    }
    // Window realms are the only kind there is.
    // The context of an iframe has no realm until its document is loaded.
    let realms: Vec<Value> = contexts
        .iter()
        .filter(|context| wanted.is_none_or(|wanted| context.id == wanted))
        .filter(|_| kind.is_none_or(|kind| kind == "window"))
        .filter_map(|context| Some((context, context.realm?)))
        .map(|(context, realm)| {
            json!({
                "realm": realm_id(realm),
                "origin": origin(&context.url),
                "type": "window",
                "context": context.id,
            })
        })
        .collect();
    Ok(json!({ "realms": realms }))
}

fn realm_id(realm: u64) -> String {
    format!("realm-{realm}")
}

/// The serialization of the origin of a document at `url` (HTML §7.1.1.2):
/// scheme, host and port for http(s) URLs, "null" for opaque origins.
fn origin(url: &str) -> &str {
    match url.find("://") {
        Some(scheme) => {
            let authority = scheme + 3;
            let end = url[authority..].find(['/', '?', '#']).map_or(url.len(), |at| authority + at);
            &url[..end]
        }
        None => "null",
    }
}

/// The context a command's `target` refers to: by itself, or by its realm.
fn target(session: &Session, params: &Value) -> Result<ContextInfo, BidiError> {
    let target = params::object(params, "target")?;
    if target.get("realm").is_some() {
        let realm = params::string(target, "realm")?;
        let number = realm.strip_prefix("realm-").and_then(|number| number.parse().ok());
        number.and_then(|number| session.engine.context_of_realm(number).ok()).ok_or_else(|| {
            BidiError::new(ErrorCode::NoSuchFrame, format!("no such realm: {realm}"))
        })
    } else {
        let id = params::string(target, "context")?;
        if target.get("sandbox").is_some() {
            return Err(BidiError::new(
                ErrorCode::UnsupportedOperation,
                "sandboxes are not supported",
            ));
        }
        Ok(session.engine.context(id)?)
    }
}

/// The parameters that shape a result: `resultOwnership` and `serializationOptions`.
pub(crate) fn result_options(params: &Value) -> Result<Value, BidiError> {
    let ownership = match params.get("resultOwnership").map(Value::as_str) {
        None | Some(Some("none")) => "none",
        Some(Some("root")) => "root",
        Some(_) => {
            return Err(BidiError::invalid_argument(
                "\"resultOwnership\" must be \"root\" or \"none\"",
            ));
        }
    };
    let options = match params.get("serializationOptions") {
        None => &json!({}),
        Some(options) if options.is_object() => options,
        Some(_) => {
            return Err(BidiError::invalid_argument("\"serializationOptions\" must be an object"));
        }
    };
    // A depth is a non-negative integer, or null for no limit.
    let depth = |key: &str, default: Value| match options.get(key) {
        None => Ok(default),
        Some(Value::Null) => Ok(Value::Null),
        Some(depth) if depth.is_u64() => Ok(depth.clone()),
        Some(_) => Err(BidiError::invalid_argument(format!(
            "\"{key}\" must be a non-negative integer or null"
        ))),
    };
    match options.get("includeShadowTree").map(Value::as_str) {
        // There are no shadow trees to include yet.
        None | Some(Some("none" | "open" | "all")) => {}
        Some(_) => {
            return Err(BidiError::invalid_argument(
                "\"includeShadowTree\" must be \"none\", \"open\" or \"all\"",
            ));
        }
    }
    Ok(json!({
        "ownership": ownership,
        "maxObjectDepth": depth("maxObjectDepth", Value::Null)?,
        "maxDomDepth": depth("maxDomDepth", json!(0))?,
    }))
}

/// Has the helper carry out `request` in the context's realm, after
/// evaluating `script` if there is one, and returns its answer.
pub(crate) fn run(
    session: &Session,
    context: &ContextInfo,
    mut request: Value,
    script: Option<&str>,
) -> CommandResult {
    request["context"] = json!(context.id);
    result(session.engine.call_helper(&context.id, HELPER, &request.to_string(), script)?)
}

/// Like [`run`], for an operation whose answer may come later.
fn run_later(
    session: &Session,
    context: &ContextInfo,
    mut request: Value,
    script: Option<&str>,
    answer: Answer,
) {
    request["context"] = json!(context.id);
    session.engine.call_helper_later(
        &context.id,
        HELPER,
        &request.to_string(),
        script,
        move |call| answer(call.map_err(BidiError::from).and_then(result)),
    );
}

/// The result of a command from what the helper answered.
fn result(call: HelperCall) -> CommandResult {
    let internal = |reason: String| BidiError::new(ErrorCode::UnknownError, reason);
    let answer = match call.outcome {
        Ok(JsValue::String(answer)) => answer,
        Ok(_) => return Err(internal("the script helper returned no answer".into())),
        Err(exception) => return Err(internal(exception.text)),
    };
    let mut answer: Value = serde_json::from_str(&answer).map_err(|e| internal(e.to_string()))?;
    // The helper reports errors of the command as { error, message }.
    if let Some(code) = answer.get("error").and_then(Value::as_str) {
        let code = match code {
            "invalid argument" => ErrorCode::InvalidArgument,
            "invalid selector" => ErrorCode::InvalidSelector,
            "no such handle" => ErrorCode::NoSuchHandle,
            "no such node" => ErrorCode::NoSuchNode,
            _ => ErrorCode::UnknownError,
        };
        let message = answer.get("message").and_then(Value::as_str).unwrap_or_default();
        return Err(BidiError::new(code, message));
    }
    if answer.get("type").is_some() {
        answer["realm"] = json!(realm_id(call.realm));
    }
    Ok(answer)
}
