//! The `input` module: the mouse and the keyboard.

use std::thread;
use std::time::Duration;

use kasumi_engine::{Alignment, ContextInfo, KeyAction, PointerAction};
use serde_json::{Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::{Session, params};

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "performActions" => perform_actions(session, params),
        "releaseActions" => {
            session.engine.release_input(params::string(params, "context")?)?;
            Ok(json!({}))
        }
        _ => Err(BidiError::new(ErrorCode::UnknownCommand, format!("input.{command}"))),
    }
}

/// One step of an input source, checked and ready to perform.
enum Step {
    Pause(Duration),
    Pointer(PointerAction),
    Key(KeyAction),
    /// A move relative to the middle of a node, given by its sharedId.
    MoveToNode {
        shared_id: String,
        x: f64,
        y: f64,
    },
    /// Turning the wheel over a node, as far from its centre.
    WheelAtNode {
        shared_id: String,
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
    },
    /// Bringing a node, given by its sharedId, into view.
    ScrollIntoView {
        shared_id: String,
        how: kasumi_engine::ScrollIntoView,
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
    let context = session.engine.context(id)?;

    // Everything is checked before anything is performed.
    let mut sequences = Vec::new();
    for source in sources {
        params::string(source, "id")?;
        let Some(actions) = source.get("actions").and_then(Value::as_array) else {
            return invalid("the \"actions\" of an input source must be a list");
        };
        let steps: Result<Vec<Step>, BidiError> = match params::string(source, "type")? {
            "none" => actions.iter().map(none_step).collect(),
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
            "key" => actions.iter().map(key_step).collect(),
            "wheel" => actions.iter().map(wheel_step).collect(),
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
                Step::Key(action) => {
                    session.engine.keyboard_with_clipboard(
                        &context.id,
                        std::slice::from_ref(action),
                        &mut session.clipboard,
                    )?;
                    continue;
                }
                Step::ScrollIntoView { shared_id, how } => {
                    let node = node_number(&context, shared_id)?;
                    session.engine.scroll_into_view(&context.id, node, *how)?;
                    continue;
                }
                Step::WheelAtNode { shared_id, x, y, delta_x, delta_y } => {
                    let node = node_number(&context, shared_id)?;
                    let (center_x, center_y) = session.engine.center(&context.id, node)?;
                    let (x, y) = (center_x + x, center_y + y);
                    PointerAction::Wheel { x, y, delta_x: *delta_x, delta_y: *delta_y }
                }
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
pub(super) fn node_number(context: &ContextInfo, shared_id: &str) -> Result<u64, BidiError> {
    shared_id
        .split_once('.')
        .filter(|(realm, _)| context.realm.is_some_and(|current| *realm == current.to_string()))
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

fn none_step(action: &Value) -> Result<Step, BidiError> {
    match params::string(action, "type")? {
        "pause" => Ok(Step::Pause(duration(action)?)),
        "scrollIntoView" => {
            let only_if_necessary = match action.get("onlyIfNecessary") {
                None => false,
                Some(Value::Bool(only)) => *only,
                Some(_) => return invalid("\"onlyIfNecessary\" must be a boolean"),
            };
            // The defaults are those of Element.scrollIntoView().
            let alignment = |key: &str, default: Alignment| match action.get(key) {
                None => Ok(default),
                Some(name) => name.as_str().and_then(Alignment::parse).ok_or_else(|| {
                    BidiError::invalid_argument(
                        "\"block\" and \"inline\" must be start, center, end or nearest",
                    )
                }),
            };
            let how = kasumi_engine::ScrollIntoView {
                block: alignment("block", Alignment::Start)?,
                inline: alignment("inline", Alignment::Nearest)?,
                only_if_necessary,
            };
            match action.get("element").map(element_origin) {
                Some(Some(shared_id)) => {
                    Ok(Step::ScrollIntoView { shared_id: shared_id.to_owned(), how })
                }
                _ => invalid("\"element\" must be an element origin with a \"sharedId\""),
            }
        }
        _ => invalid("an input source of type \"none\" can only pause or scroll into view"),
    }
}

/// The sharedId of the node of an `input.ElementOrigin`.
fn element_origin(origin: &Value) -> Option<&str> {
    origin.get("type").filter(|kind| *kind == "element")?;
    origin.get("element")?.get("sharedId")?.as_str()
}

fn key_step(action: &Value) -> Result<Step, BidiError> {
    let key = || {
        let value = params::string(action, "value")?;
        let mut characters = value.chars();
        match (characters.next(), characters.next()) {
            (Some(character), None) => Ok(key_of(character)),
            _ => invalid("the \"value\" of a key action must be a single character"),
        }
    };
    match params::string(action, "type")? {
        "pause" => Ok(Step::Pause(duration(action)?)),
        "keyDown" => key().map(|(key, code)| Step::Key(KeyAction::Down { key, code })),
        "keyUp" => key().map(|(key, code)| Step::Key(KeyAction::Up { key, code })),
        _ => invalid("unknown key action"),
    }
}

/// The DOM `key` and `code` of a character of a key action (WebDriver
/// §15.4.2 Keyboard actions): the private-use characters stand for the keys
/// that produce no character, and `code` is where a US keyboard has the key.
fn key_of(character: char) -> (String, String) {
    let named = |key: &str, code: &str| (key.to_owned(), code.to_owned());
    match character {
        '\u{E003}' => named("Backspace", "Backspace"),
        '\u{E004}' => named("Tab", "Tab"),
        '\u{E006}' => named("Enter", "Enter"),
        '\u{E007}' => named("Enter", "NumpadEnter"),
        '\u{E008}' => named("Shift", "ShiftLeft"),
        '\u{E009}' => named("Control", "ControlLeft"),
        '\u{E00A}' => named("Alt", "AltLeft"),
        '\u{E00B}' => named("Pause", "Pause"),
        '\u{E00C}' => named("Escape", "Escape"),
        '\u{E00D}' => named(" ", "Space"),
        '\u{E00E}' => named("PageUp", "PageUp"),
        '\u{E00F}' => named("PageDown", "PageDown"),
        '\u{E010}' => named("End", "End"),
        '\u{E011}' => named("Home", "Home"),
        '\u{E012}' => named("ArrowLeft", "ArrowLeft"),
        '\u{E013}' => named("ArrowUp", "ArrowUp"),
        '\u{E014}' => named("ArrowRight", "ArrowRight"),
        '\u{E015}' => named("ArrowDown", "ArrowDown"),
        '\u{E016}' => named("Insert", "Insert"),
        '\u{E017}' => named("Delete", "Delete"),
        '\u{E03D}' => named("Meta", "MetaLeft"),
        '\u{E050}' => named("Shift", "ShiftRight"),
        '\u{E051}' => named("Control", "ControlRight"),
        '\u{E052}' => named("Alt", "AltRight"),
        '\u{E053}' => named("Meta", "MetaRight"),
        '\u{E031}'..='\u{E03C}' => {
            let name = format!("F{}", character as u32 - 0xE030);
            (name.clone(), name)
        }
        '\u{E000}'..='\u{F8FF}' => named("Unidentified", ""),
        _ => {
            // Each key of the US layout, as its unshifted and shifted character.
            const KEYS: &[(&str, &str)] = &[
                ("`~", "Backquote"),
                ("-_", "Minus"),
                ("=+", "Equal"),
                ("[{", "BracketLeft"),
                ("]}", "BracketRight"),
                ("\\|", "Backslash"),
                (";:", "Semicolon"),
                ("'\"", "Quote"),
                (",<", "Comma"),
                (".>", "Period"),
                ("/?", "Slash"),
                (" ", "Space"),
            ];
            let code = if character.is_ascii_alphabetic() {
                format!("Key{}", character.to_ascii_uppercase())
            } else if character.is_ascii_digit() {
                format!("Digit{character}")
            } else if let Some(digit) = ")!@#$%^&*(".find(character) {
                format!("Digit{digit}")
            } else {
                let key = KEYS.iter().find(|(characters, _)| characters.contains(character));
                key.map_or(String::new(), |(_, code)| (*code).to_owned())
            };
            (character.to_string(), code)
        }
    }
}

/// input.WheelSourceAction: a pause, or a turn of the wheel over a point.
fn wheel_step(action: &Value) -> Result<Step, BidiError> {
    match params::string(action, "type")? {
        "pause" => Ok(Step::Pause(duration(action)?)),
        "scroll" => {
            // The document jumps; the time a scroll should take is not spent.
            duration(action)?;
            let integer = |key: &str| match action.get(key).and_then(Value::as_i64) {
                Some(value) => Ok(value as f64),
                None => invalid("\"x\", \"y\", \"deltaX\" and \"deltaY\" must be integers"),
            };
            let (x, y) = (integer("x")?, integer("y")?);
            let (delta_x, delta_y) = (integer("deltaX")?, integer("deltaY")?);
            match action.get("origin") {
                None => Ok(Step::Pointer(PointerAction::Wheel { x, y, delta_x, delta_y })),
                Some(Value::String(origin)) if origin == "viewport" => {
                    Ok(Step::Pointer(PointerAction::Wheel { x, y, delta_x, delta_y }))
                }
                Some(origin) => match element_origin(origin) {
                    Some(shared_id) => Ok(Step::WheelAtNode {
                        shared_id: shared_id.to_owned(),
                        x,
                        y,
                        delta_x,
                        delta_y,
                    }),
                    None => {
                        invalid("the \"origin\" of a scroll must be \"viewport\" or an element")
                    }
                },
            }
        }
        _ => invalid("unknown wheel action"),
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
