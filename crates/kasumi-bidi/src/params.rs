//! Helpers for reading command parameters with spec-conformant errors.

use serde_json::Value;

use crate::error::BidiError;

pub fn string<'a>(params: &'a Value, key: &str) -> Result<&'a str, BidiError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| BidiError::invalid_argument(format!("\"{key}\" must be a string")))
}

pub fn boolean(params: &Value, key: &str) -> Result<bool, BidiError> {
    params
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| BidiError::invalid_argument(format!("\"{key}\" must be a boolean")))
}

pub fn object<'a>(params: &'a Value, key: &str) -> Result<&'a Value, BidiError> {
    params
        .get(key)
        .filter(|value| value.is_object())
        .ok_or_else(|| BidiError::invalid_argument(format!("\"{key}\" must be an object")))
}

pub fn string_list(params: &Value, key: &str) -> Result<Vec<String>, BidiError> {
    let invalid = || BidiError::invalid_argument(format!("\"{key}\" must be a list of strings"));
    params
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(invalid)?
        .iter()
        .map(|item| item.as_str().map(str::to_owned).ok_or_else(invalid))
        .collect()
}
