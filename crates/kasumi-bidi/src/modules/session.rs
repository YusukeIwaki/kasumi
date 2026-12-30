use serde_json::{Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::{Session, Subscription, events, params};

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "status" => Ok(json!({
            "ready": !session.active,
            "message": if session.active { "a session is already active" } else { "ready" },
        })),
        "new" => new(session, params),
        "end" => {
            session.active = false;
            session.engine.accept_insecure_certificates(false);
            session.subscriptions.clear();
            Ok(json!({}))
        }
        "subscribe" => subscribe(session, params),
        "unsubscribe" => unsubscribe(session, params),
        _ => Err(BidiError::new(ErrorCode::UnknownCommand, format!("session.{command}"))),
    }
}

fn new(session: &mut Session, params: &Value) -> CommandResult {
    if session.active {
        return Err(BidiError::new(ErrorCode::SessionNotCreated, "a session is already active"));
    }
    // WebDriver §7.2 Processing capabilities: `alwaysMatch` merged with one
    // entry of `firstMatch`. The first entry is taken, since no capability
    // that is understood here can fail to match.
    let capabilities = params::object(params, "capabilities")?;
    let first = capabilities.get("firstMatch").and_then(|list| list.get(0));
    let mut accept_insecure_certs = false;
    for requested in [capabilities.get("alwaysMatch"), first].into_iter().flatten() {
        match requested.get("acceptInsecureCerts") {
            None => {}
            Some(Value::Bool(accept)) => accept_insecure_certs = *accept,
            Some(_) => {
                return Err(BidiError::invalid_argument(
                    "\"acceptInsecureCerts\" must be a boolean",
                ));
            }
        }
    }
    session.active = true;
    session.engine.accept_insecure_certificates(accept_insecure_certs);
    Ok(json!({
        "sessionId": "session-1",
        "capabilities": {
            "acceptInsecureCerts": accept_insecure_certs,
            "browserName": "kasumi",
            "browserVersion": env!("CARGO_PKG_VERSION"),
            "platformName": std::env::consts::OS,
            "setWindowRect": false,
            "userAgent": concat!("kasumi/", env!("CARGO_PKG_VERSION")),
        },
    }))
}

fn subscribe(session: &mut Session, params: &Value) -> CommandResult {
    let names = params::string_list(params, "events")?;
    if names.is_empty() {
        return Err(BidiError::invalid_argument("\"events\" must not be empty"));
    }
    if let Some(unknown) = names.iter().find(|name| !events::is_known(name)) {
        return Err(BidiError::invalid_argument(format!("unknown event: {unknown}")));
    }
    session.next_subscription += 1;
    let id = format!("subscription-{}", session.next_subscription);
    session.subscriptions.push(Subscription { id: id.clone(), events: names });
    Ok(json!({ "subscription": id }))
}

fn unsubscribe(session: &mut Session, params: &Value) -> CommandResult {
    let ids = params::string_list(params, "subscriptions")?;
    if let Some(unknown) = ids.iter().find(|id| !session.subscriptions.iter().any(|s| &s.id == *id))
    {
        return Err(BidiError::invalid_argument(format!("unknown subscription: {unknown}")));
    }
    session.subscriptions.retain(|subscription| !ids.contains(&subscription.id));
    Ok(json!({}))
}
