//! The storage module: cookies (https://w3c.github.io/webdriver-bidi/#module-storage).
//!
//! There is one user context and cookies are not partitioned: every cookie
//! is in the partition without a source origin, and, as in Chromium, a
//! partition that names one holds none.

use kasumi_engine::{Cookie, SameSite};
use serde_json::{Map, Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::{Session, params};

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "getCookies" => {
            let filter = Filter::read(params)?;
            let partition = partition_key(session, params)?;
            let cookies: Vec<Value> = match partition.get("sourceOrigin") {
                Some(_) => Vec::new(),
                None => session
                    .engine
                    .cookies()?
                    .iter()
                    .filter(|cookie| filter.matches(cookie))
                    .map(cookie_value)
                    .collect(),
            };
            Ok(json!({ "cookies": cookies, "partitionKey": partition }))
        }
        "setCookie" => {
            let cookie = partial_cookie(params::object(params, "cookie")?)?;
            let partition = partition_key(session, params)?;
            if partition.get("sourceOrigin").is_some() {
                return Err(BidiError::new(
                    ErrorCode::UnsupportedOperation,
                    "partitioned cookies are not supported",
                ));
            }
            session.engine.set_cookie(cookie)?;
            Ok(json!({ "partitionKey": partition }))
        }
        "deleteCookies" => {
            let filter = Filter::read(params)?;
            let partition = partition_key(session, params)?;
            if partition.get("sourceOrigin").is_none() {
                session.engine.delete_cookies(move |cookie| filter.matches(cookie))?;
            }
            Ok(json!({ "partitionKey": partition }))
        }
        _ => Err(BidiError::new(ErrorCode::UnknownCommand, format!("storage.{command}"))),
    }
}

/// Checks `storage.PartitionDescriptor` and returns the `storage.PartitionKey`
/// of the answer.
fn partition_key(session: &mut Session, params: &Value) -> Result<Value, BidiError> {
    let Some(partition) = params.get("partition") else {
        return Ok(json!({ "userContext": "default" }));
    };
    let mut key = Map::new();
    key.insert("userContext".into(), json!("default"));
    match params::string(partition, "type")? {
        // The partition of a context's cookies: the one all cookies are in.
        "context" => {
            session.engine.context(params::string(partition, "context")?)?;
        }
        "storageKey" => {
            match partition.get("userContext") {
                None => {}
                Some(Value::String(user_context)) if user_context == "default" => {}
                Some(Value::String(user_context)) => {
                    return Err(BidiError::new(
                        ErrorCode::NoSuchUserContext,
                        format!("there is no user context {user_context}"),
                    ));
                }
                Some(_) => {
                    return Err(BidiError::invalid_argument("\"userContext\" must be a string"));
                }
            }
            match partition.get("sourceOrigin") {
                None => {}
                // As in Chromium, the origin comes back without its port.
                Some(Value::String(origin)) => {
                    let port = origin.rfind(':').filter(|colon| {
                        let digits = &origin[colon + 1..];
                        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                    });
                    let without = &origin[..port.unwrap_or(origin.len())];
                    key.insert("sourceOrigin".into(), json!(without));
                }
                Some(_) => {
                    return Err(BidiError::invalid_argument("\"sourceOrigin\" must be a string"));
                }
            }
        }
        _ => return Err(BidiError::invalid_argument("unknown kind of partition")),
    }
    Ok(Value::Object(key))
}

/// `network.Cookie`.
fn cookie_value(cookie: &Cookie) -> Value {
    // As in Chromium, a cookie for a whole domain shows it with a dot.
    let domain = match cookie.host_only {
        true => cookie.domain.clone(),
        false => format!(".{}", cookie.domain),
    };
    let mut value = json!({
        "name": cookie.name,
        "value": { "type": "string", "value": cookie.value },
        "domain": domain,
        "path": cookie.path,
        "size": cookie.name.len() + cookie.value.len(),
        "httpOnly": cookie.http_only,
        "secure": cookie.secure,
        "sameSite": same_site_name(cookie.same_site),
    });
    if let Some(expires) = cookie.expires {
        value["expiry"] = json!(expires);
    }
    value
}

fn same_site_name(same_site: SameSite) -> &'static str {
    match same_site {
        SameSite::Strict => "strict",
        SameSite::Lax => "lax",
        // Chromium does not tell a cookie without the attribute from one
        // with SameSite=None.
        SameSite::None | SameSite::Unspecified => "none",
    }
}

fn same_site(value: &Value) -> Result<SameSite, BidiError> {
    match value.as_str() {
        Some("strict") => Ok(SameSite::Strict),
        Some("lax") => Ok(SameSite::Lax),
        Some("none") => Ok(SameSite::None),
        Some("default") => Ok(SameSite::Unspecified),
        _ => Err(BidiError::invalid_argument(
            "\"sameSite\" must be \"strict\", \"lax\", \"none\" or \"default\"",
        )),
    }
}

/// `network.BytesValue`, for a cookie's value.
fn bytes_value(value: &Value) -> Result<String, BidiError> {
    match params::string(value, "type")? {
        "string" => Ok(params::string(value, "value")?.to_owned()),
        "base64" => Err(BidiError::new(
            ErrorCode::UnsupportedOperation,
            "a cookie value given as base64 is not supported yet",
        )),
        _ => Err(BidiError::invalid_argument("unknown kind of value")),
    }
}

fn optional<T>(
    object: &Value,
    key: &str,
    read: impl Fn(&Value) -> Option<T>,
    kind: &str,
) -> Result<Option<T>, BidiError> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => read(value)
            .map(Some)
            .ok_or_else(|| BidiError::invalid_argument(format!("\"{key}\" must be {kind}"))),
    }
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

/// `storage.PartialCookie`.
fn partial_cookie(cookie: &Value) -> Result<Cookie, BidiError> {
    let domain = params::string(cookie, "domain")?;
    Ok(Cookie {
        name: params::string(cookie, "name")?.to_owned(),
        value: bytes_value(params::object(cookie, "value")?)?,
        // As in Chromium, a leading dot makes it a cookie for the whole domain.
        domain: domain.trim_start_matches('.').to_ascii_lowercase(),
        host_only: !domain.starts_with('.'),
        path: optional(cookie, "path", text, "a string")?.unwrap_or_else(|| "/".into()),
        http_only: optional(cookie, "httpOnly", Value::as_bool, "a boolean")?.unwrap_or(false),
        secure: optional(cookie, "secure", Value::as_bool, "a boolean")?.unwrap_or(false),
        same_site: match cookie.get("sameSite") {
            Some(value) => same_site(value)?,
            None => SameSite::Unspecified,
        },
        expires: optional(cookie, "expiry", Value::as_i64, "an integer")?,
    })
}

/// `storage.CookieFilter`: a cookie matches when it agrees with every field
/// that is given.
struct Filter {
    name: Option<String>,
    value: Option<String>,
    domain: Option<String>,
    path: Option<String>,
    size: Option<u64>,
    http_only: Option<bool>,
    secure: Option<bool>,
    same_site: Option<SameSite>,
    expiry: Option<i64>,
}

impl Filter {
    fn read(params: &Value) -> Result<Filter, BidiError> {
        let empty = json!({});
        let filter = match params.get("filter") {
            None => &empty,
            Some(filter) if filter.is_object() => filter,
            Some(_) => return Err(BidiError::invalid_argument("\"filter\" must be an object")),
        };
        Ok(Filter {
            name: optional(filter, "name", text, "a string")?,
            value: filter.get("value").map(bytes_value).transpose()?,
            domain: optional(filter, "domain", text, "a string")?,
            path: optional(filter, "path", text, "a string")?,
            size: optional(filter, "size", Value::as_u64, "a non-negative integer")?,
            http_only: optional(filter, "httpOnly", Value::as_bool, "a boolean")?,
            secure: optional(filter, "secure", Value::as_bool, "a boolean")?,
            same_site: filter.get("sameSite").map(same_site).transpose()?,
            expiry: optional(filter, "expiry", Value::as_i64, "an integer")?,
        })
    }

    fn matches(&self, cookie: &Cookie) -> bool {
        let agrees = |wanted: &Option<String>, actual: &str| {
            wanted.as_deref().is_none_or(|wanted| wanted == actual)
        };
        // As in Chromium: a domain is compared as it is shown, with its dot,
        // and "none" also finds the cookies without a SameSite attribute.
        let dotted = |domain: &str| match cookie.host_only {
            true => domain == cookie.domain,
            false => domain.strip_prefix('.') == Some(cookie.domain.as_str()),
        };
        let shown = |same_site| same_site_name(same_site);
        agrees(&self.name, &cookie.name)
            && agrees(&self.value, &cookie.value)
            && self.domain.as_deref().is_none_or(dotted)
            && agrees(&self.path, &cookie.path)
            && self.size.is_none_or(|size| size == (cookie.name.len() + cookie.value.len()) as u64)
            && self.http_only.is_none_or(|http_only| http_only == cookie.http_only)
            && self.secure.is_none_or(|secure| secure == cookie.secure)
            && self.same_site.is_none_or(|same_site| shown(same_site) == shown(cookie.same_site))
            && self.expiry.is_none_or(|expiry| cookie.expires == Some(expiry))
    }
}
