//! The `input` module. Only the mouse so far.

use std::thread;
use std::time::Duration;

use kasumi_engine::{ContextInfo, PointerAction};
use serde_json::{Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::{Session, params};

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "performActions" => perform_actions(session, params),
        "releaseActions" => {
            session.engine.release_pointer(params::string(params, "context")?)?;
            Ok(json!({}))
        }
        _ => Err(BidiError::new(ErrorCode::UnknownCommand, format!("input.{command}"))),
    }
}

/// One step of an input source, checked and ready to perform.
enum Step {
    Pause(Duration),
    Pointer(PointerAction),
    /// A move relative to the middle of a node, given by its sharedId.
    MoveToNode {
        shared_id: String,
        x: f64,
        y: f64,
    },
}

fn invalid<T>(message: &str) -> Result<T, BidiError> {
    Err(BidiError::invalid_argument(message))
}

fn perform_actions(session: &mut Session, params: &Value) -> CommandResult {
    let id = params::string(params, "context")?;
    let Some(sources) = params.get("actions").and_then(Value::as_array) else {
        return invalid("\"actions\" must be a list");
    };
    let contexts = session.engine.contexts()?;
    let context = contexts
        .into_iter()
        .find(|context| context.id == id)
        .ok_or_else(|| BidiError::new(ErrorCode::NoSuchFrame, format!("no such context: {id}")))?;

    // Everything is checked before anything is performed.
    let mut sequences = Vec::new();
    for source in sources {
        params::string(source, "id")?;
        let Some(actions) = source.get("actions").and_then(Value::as_array) else {
            return invalid("the \"actions\" of an input source must be a list");
        };
        let steps: Result<Vec<Step>, BidiError> = match params::string(source, "type")? {
            "none" => actions.iter().map(pause).collect(),
            "pointer" => {
                let kind = source.get("parameters").and_then(|p| p.get("pointerType"));
                match kind.map(Value::as_str) {
                    None | Some(Some("mouse")) => {}
                    Some(Some("pen" | "touch")) => {
                        return Err(unsupported("only mouse pointers are supported"));
                    }
                    Some(_) => return invalid("\"pointerType\" must be mouse, pen or touch"),
                }
                actions.iter().map(pointer_step).collect()
            }
            "key" | "wheel" => return Err(unsupported("only pointer input is supported")),
            _ => return invalid("unknown type of input source"),
        };
        sequences.push(steps?);
    }

    // WebDriver §15.4 Dispatching actions: the n-th actions of all sources
    // make one tick, and ticks follow each other.
    let ticks = sequences.iter().map(Vec::len).max().unwrap_or(0);
    for tick in 0..ticks {
        let mut wait = Duration::ZERO;
        for step in sequences.iter().filter_map(|steps| steps.get(tick)) {
            let action = match step {
                Step::Pause(duration) => {
                    wait = wait.max(*duration);
                    continue;
                }
                Step::Pointer(action) => *action,
                Step::MoveToNode { shared_id, x, y } => {
                    let node = node_number(&context, shared_id)?;
                    let (center_x, center_y) = session.engine.center(&context.id, node)?;
                    PointerAction::Move { x: center_x + x, y: center_y + y }
                }
            };
            session.engine.pointer(&context.id, &[action])?;
        }
        // The session waits here; the engine goes on meanwhile.
        thread::sleep(wait);
    }
    Ok(json!({}))
}

fn unsupported(message: &str) -> BidiError {
    BidiError::new(ErrorCode::UnsupportedOperation, message)
}

/// The engine's number of the node with this sharedId ("<realm>.<number>").
fn node_number(context: &ContextInfo, shared_id: &str) -> Result<u64, BidiError> {
    shared_id
        .split_once('.')
        .filter(|(realm, _)| *realm == context.realm.to_string())
        .and_then(|(_, node)| node.parse().ok())
        .ok_or_else(|| {
            BidiError::new(ErrorCode::NoSuchNode, format!("no node has the sharedId {shared_id}"))
        })
}

fn duration(action: &Value) -> Result<Duration, BidiError> {
    match action.get("duration") {
        None => Ok(Duration::ZERO),
        Some(Value::Number(ms)) if ms.is_u64() => {
            Ok(Duration::from_millis(ms.as_u64().unwrap_or(0)))
        }
        Some(_) => invalid("\"duration\" must be a non-negative integer"),
    }
}

fn pause(action: &Value) -> Result<Step, BidiError> {
    match params::string(action, "type")? {
        "pause" => Ok(Step::Pause(duration(action)?)),
        _ => invalid("an input source of type \"none\" can only pause"),
    }
}

fn pointer_step(action: &Value) -> Result<Step, BidiError> {
    let button = || match action.get("button").and_then(Value::as_u64) {
        Some(button @ 0..=2) => Ok(button as u8),
        Some(_) => Err(unsupported("only the buttons 0, 1 and 2 are supported")),
        None => invalid("\"button\" must be a non-negative integer"),
    };
    match params::string(action, "type")? {
        "pause" => Ok(Step::Pause(duration(action)?)),
        "pointerDown" => Ok(Step::Pointer(PointerAction::Down { button: button()? })),
        "pointerUp" => Ok(Step::Pointer(PointerAction::Up { button: button()? })),
        "pointerMove" => {
            // The pointer jumps; the time a move should take is not spent.
            duration(action)?;
            let coordinate = |key: &str| match action.get(key).and_then(Value::as_f64) {
                Some(value) => Ok(value),
                None => invalid("\"x\" and \"y\" must be numbers"),
            };
            let (x, y) = (coordinate("x")?, coordinate("y")?);
            match action.get("origin") {
                None => Ok(Step::Pointer(PointerAction::Move { x, y })),
                Some(Value::String(origin)) if origin == "viewport" => {
                    Ok(Step::Pointer(PointerAction::Move { x, y }))
                }
                Some(Value::String(origin)) if origin == "pointer" => {
                    Ok(Step::Pointer(PointerAction::MoveBy { x, y }))
                }
                Some(origin) if origin.get("type").is_some_and(|kind| kind == "element") => {
                    let shared_id = origin
                        .get("element")
                        .and_then(|element| element.get("sharedId"))
                        .and_then(Value::as_str);
                    match shared_id {
                        Some(shared_id) => {
                            Ok(Step::MoveToNode { shared_id: shared_id.to_owned(), x, y })
                        }
                        None => invalid("an element origin needs a node with a \"sharedId\""),
                    }
                }
                Some(_) => invalid("\"origin\" must be \"viewport\", \"pointer\" or an element"),
            }
        }
        _ => invalid("unknown pointer action"),
    }
}
