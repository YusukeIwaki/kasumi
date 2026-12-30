use kasumi_engine::JsValue;
use serde_json::{Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::{Session, params};

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "evaluate" => evaluate(session, params),
        _ => Err(BidiError::new(
            ErrorCode::UnknownCommand,
            format!("script.{command}"),
        )),
    }
}

fn evaluate(session: &mut Session, params: &Value) -> CommandResult {
    let expression = params::string(params, "expression")?;
    params::boolean(params, "awaitPromise")?;
    let target = params::object(params, "target")?;
    let context = params::string(target, "context")?;
    let realm = format!("realm-{context}");

    Ok(match session.engine.evaluate(context, expression)? {
        Ok(value) => json!({ "type": "success", "realm": realm, "result": remote_value(&value) }),
        Err(exception) => json!({
            "type": "exception",
            "realm": realm,
            "exceptionDetails": {
                "text": exception.text,
                "lineNumber": 0,
                "columnNumber": 0,
                "exception": { "type": "error" },
                "stackTrace": { "callFrames": [] },
            },
        }),
    })
}

/// Serializes a value as a `script.RemoteValue`.
fn remote_value(value: &JsValue) -> Value {
    match value {
        JsValue::Undefined => json!({ "type": "undefined" }),
        JsValue::Null => json!({ "type": "null" }),
        JsValue::Boolean(b) => json!({ "type": "boolean", "value": b }),
        JsValue::String(s) => json!({ "type": "string", "value": s }),
        JsValue::Number(n) => {
            let value = if n.is_nan() {
                json!("NaN")
            } else if *n == f64::INFINITY {
                json!("Infinity")
            } else if *n == f64::NEG_INFINITY {
                json!("-Infinity")
            } else if *n == 0.0 && n.is_sign_negative() {
                json!("-0")
            } else if n.fract() == 0.0 && n.abs() < 9e15 {
                json!(*n as i64)
            } else {
                json!(n)
            };
            json!({ "type": "number", "value": value })
        }
        // Object serialization is not implemented yet.
        JsValue::Other(_) => json!({ "type": "object" }),
    }
}
