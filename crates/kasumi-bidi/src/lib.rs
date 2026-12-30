//! WebDriver BiDi adapter for the kasumi engine.
//!
//! Transport-agnostic: a [`Session`] turns one incoming text message into the
//! text messages to send back. Sockets live in the `kasumi` binary.
//!
//! Vendor extensions use the `kasumi:` prefix (e.g. `kasumi:accessibility.getTree`),
//! as the BiDi spec prescribes for extension modules.

mod error;
mod events;
mod modules;
mod params;

use std::sync::mpsc::Receiver;

use kasumi_engine::{Engine, Event};
use serde_json::{Value, json};

use error::{BidiError, CommandResult, ErrorCode};

struct Subscription {
    id: String,
    events: Vec<String>,
}

/// The BiDi state of one client connection.
pub struct Session {
    engine: Engine,
    engine_events: Receiver<Event>,
    active: bool,
    subscriptions: Vec<Subscription>,
    next_subscription: u64,
    close_browser: bool,
}

/// What the transport should do after a message was handled.
pub struct Outcome {
    /// Messages to send to the client, in order.
    pub messages: Vec<String>,
    /// The client asked for the whole browser to shut down (`browser.close`).
    pub close_browser: bool,
}

impl Session {
    pub fn new(engine: Engine) -> Self {
        let engine_events = engine.subscribe();
        Session {
            engine,
            engine_events,
            active: false,
            subscriptions: Vec::new(),
            next_subscription: 0,
            close_browser: false,
        }
    }

    /// Handles one message from the client.
    pub fn handle_message(&mut self, text: &str) -> Outcome {
        let mut messages = vec![self.respond(text)];
        messages.extend(self.pending_events());
        Outcome {
            messages,
            close_browser: self.close_browser,
        }
    }

    /// Events that happened since the last call and that the client subscribed to.
    pub fn pending_events(&mut self) -> Vec<String> {
        let events: Vec<Event> = self.engine_events.try_iter().collect();
        events
            .iter()
            .map(events::to_bidi)
            .filter(|(method, _)| {
                self.subscriptions
                    .iter()
                    .flat_map(|subscription| &subscription.events)
                    .any(|subscribed| events::matches(subscribed, method))
            })
            .map(|(method, params)| events::message(method, params))
            .collect()
    }

    fn respond(&mut self, text: &str) -> String {
        let command: Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(error) => {
                return error_message(Value::Null, &BidiError::invalid_argument(error.to_string()));
            }
        };
        let Some(id) = command.get("id").filter(|id| id.is_u64()).cloned() else {
            let error = BidiError::invalid_argument("\"id\" must be a non-negative integer");
            return error_message(Value::Null, &error);
        };
        match self.run(&command) {
            Ok(result) => json!({ "type": "success", "id": id, "result": result }).to_string(),
            Err(error) => error_message(id, &error),
        }
    }

    fn run(&mut self, command: &Value) -> CommandResult {
        let method = params::string(command, "method")?;
        let params = params::object(command, "params")?;

        if !self.active && method != "session.status" && method != "session.new" {
            return Err(BidiError::new(
                ErrorCode::InvalidSessionId,
                "no active session",
            ));
        }

        let unknown = || BidiError::new(ErrorCode::UnknownCommand, method);
        let (module, name) = method.split_once('.').ok_or_else(unknown)?;
        match module {
            "session" => modules::session::dispatch(self, name, params),
            "browser" => modules::browser::dispatch(self, name, params),
            "browsingContext" => modules::browsing_context::dispatch(self, name, params),
            "script" => modules::script::dispatch(self, name, params),
            "kasumi:accessibility" => modules::kasumi_accessibility::dispatch(self, name, params),
            _ => Err(unknown()),
        }
    }
}

fn error_message(id: Value, error: &BidiError) -> String {
    json!({
        "type": "error",
        "id": id,
        "error": error.code.as_str(),
        "message": error.message,
    })
    .to_string()
}
