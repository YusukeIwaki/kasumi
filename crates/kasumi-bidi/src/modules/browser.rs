use serde_json::{Value, json};

use crate::Session;
use crate::error::{BidiError, CommandResult, ErrorCode};

pub fn dispatch(session: &mut Session, command: &str, _params: &Value) -> CommandResult {
    match command {
        "close" => {
            session.close_browser = true;
            Ok(json!({}))
        }
        _ => Err(BidiError::new(
            ErrorCode::UnknownCommand,
            format!("browser.{command}"),
        )),
    }
}
