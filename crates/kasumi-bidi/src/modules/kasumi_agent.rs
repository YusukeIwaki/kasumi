//! `kasumi:agent`, a vendor extension module: what an agent reads a page
//! by. See docs/architecture.md.

use serde_json::{Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::{Session, params};

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "snapshot" => {
            let snapshot = session.engine.snapshot(params::string(params, "context")?)?;
            Ok(json!({ "snapshot": snapshot.to_yaml() }))
        }
        _ => Err(BidiError::new(ErrorCode::UnknownCommand, format!("kasumi:agent.{command}"))),
    }
}
