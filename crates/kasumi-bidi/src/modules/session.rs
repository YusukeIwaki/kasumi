use kasumi_engine::ProxyConfig;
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
            session.clipboard = Default::default();
            session.engine.accept_insecure_certificates(false);
            session.engine.set_proxy(ProxyConfig::default());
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
    let (accept_insecure_certs, proxy, requested) =
        capabilities(params::object(params, "capabilities")?)?;
    session.engine.set_proxy(proxy);
    session.active = true;
    session.engine.accept_insecure_certificates(accept_insecure_certs);
    let mut result = json!({
        "sessionId": "session-1",
        "capabilities": {
            "acceptInsecureCerts": accept_insecure_certs,
            "browserName": "kasumi",
            "browserVersion": env!("CARGO_PKG_VERSION"),
            "platformName": std::env::consts::OS,
            "setWindowRect": false,
            "userAgent": concat!("kasumi/", env!("CARGO_PKG_VERSION")),
        },
    });
    if let Some(proxy) = requested {
        result["capabilities"]["proxy"] = proxy.clone();
    }
    Ok(result)
}

// WebDriver §7.2: validate all candidates, even after finding a match.
fn capabilities<'a>(caps: &'a Value) -> Result<(bool, ProxyConfig, Option<&'a Value>), BidiError> {
    let required = caps.get("alwaysMatch");
    if required.is_some_and(|v| !v.is_object()) {
        return Err(BidiError::invalid_argument("alwaysMatch must be an object"));
    }
    let candidates = match caps.get("firstMatch") {
        None => None,
        Some(Value::Array(list)) if !list.is_empty() => Some(list),
        _ => return Err(BidiError::invalid_argument("firstMatch must be a nonempty list")),
    };
    let mut selected = None;
    for index in 0..candidates.map_or(1, Vec::len) {
        let candidate = candidates.map(|list| &list[index]);
        if candidate.is_some_and(|v| !v.is_object()) {
            return Err(BidiError::invalid_argument("firstMatch entries must be objects"));
        }
        let merged = |key: &str| {
            let get =
                |obj: Option<&'a Value>| obj.and_then(|v| v.get(key)).filter(|v| !v.is_null());
            match (get(required), get(candidate)) {
                (Some(_), Some(_)) => {
                    Err(BidiError::invalid_argument(format!("duplicate capability {key}")))
                }
                (a, b) => Ok(a.or(b)),
            }
        };
        let accept = match merged("acceptInsecureCerts")? {
            Some(Value::Bool(value)) => *value,
            None => false,
            _ => return Err(BidiError::invalid_argument("acceptInsecureCerts must be a boolean")),
        };
        let requested = merged("proxy")?;
        let config = match requested {
            Some(value) => match proxy_config(value)? {
                Some(config) => config,
                None => continue,
            },
            None => ProxyConfig::default(),
        };
        selected.get_or_insert((accept, config, requested));
    }
    selected.ok_or_else(|| {
        BidiError::new(ErrorCode::SessionNotCreated, "no supported proxy configuration")
    })
}

// WebDriver §7.1: None denotes a valid but unsupported configuration.
fn proxy_config(value: &Value) -> Result<Option<ProxyConfig>, BidiError> {
    let kind = params::string(value, "proxyType")?;
    let mut config = ProxyConfig::default();
    for key in value.as_object().unwrap().keys() {
        match key.as_str() {
            "proxyType" => {}
            "httpProxy" | "sslProxy" | "socksProxy" => {
                let endpoint = ProxyConfig::endpoint(
                    params::string(value, key)?,
                    if key == "sslProxy" { 443 } else { 80 },
                )
                .ok_or_else(|| BidiError::invalid_argument(format!("invalid {key}")))?;
                match key.as_str() {
                    "httpProxy" => config.http = Some(endpoint),
                    "sslProxy" => config.https = Some(endpoint),
                    _ if value.get("socksVersion").is_none() => {
                        return Err(BidiError::invalid_argument("missing socksVersion"));
                    }
                    _ => {}
                }
            }
            "noProxy" => config.bypass = params::string_list(value, key)?,
            "proxyAutoconfigUrl" => {
                params::string(value, key)?;
            }
            "socksVersion" if value[key].as_u64().is_some_and(|n| n <= 255) => {}
            _ => return Err(BidiError::invalid_argument("invalid proxy property")),
        }
    }
    match kind {
        "direct" => Ok(Some(ProxyConfig::default())),
        "manual" if value.get("socksProxy").is_none() => Ok(Some(config)),
        "pac" if value.get("proxyAutoconfigUrl").is_none() => {
            Err(BidiError::invalid_argument("missing proxyAutoconfigUrl"))
        }
        "manual" | "pac" | "system" | "autodetect" => Ok(None),
        _ => Err(BidiError::invalid_argument("invalid proxyType")),
    }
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
