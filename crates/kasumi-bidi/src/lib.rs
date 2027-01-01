//! WebDriver BiDi adapter for the kasumi engine.
//!
//! Transport-agnostic: a [`Session`] turns what comes in (a text message from
//! the client, or a [`Notice`] from the engine) into the text messages to send
//! back. Sockets live in the `kasumi` binary.
//!
//! Vendor extensions use the `kasumi:` prefix (e.g. `kasumi:accessibility.getTree`),
//! as the BiDi spec prescribes for extension modules.

mod error;
mod events;
mod modules;
mod params;

use std::sync::Arc;

use kasumi_engine::{Engine, Event};
use serde_json::{Value, json};

use error::{BidiError, CommandResult, ErrorCode};

struct Subscription {
    id: String,
    events: Vec<String>,
}

/// Something the engine reports on its own thread, for the session to turn
/// into messages. The transport passes it to [`Session::handle_notice`] on the
/// session's thread, in the order it was given.
pub struct Notice(NoticeKind);

enum NoticeKind {
    Event(Event),
    /// The result of a command that was not answered at once.
    Completed(Value, CommandResult),
}

/// Hands a [`Notice`] to the transport. Returns `false` if the transport is gone.
type Notify = Arc<dyn Fn(Notice) -> bool + Send + Sync>;

/// The BiDi state of one client connection.
pub struct Session {
    engine: Engine,
    clipboard: kasumi_engine::Clipboard,
    notify: Notify,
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
    /// `notify` is called on the engine's thread and must not block.
    pub fn new(engine: Engine, notify: impl Fn(Notice) -> bool + Send + Sync + 'static) -> Self {
        let notify: Notify = Arc::new(notify);
        let events = Arc::clone(&notify);
        engine.subscribe(move |event| events(Notice(NoticeKind::Event(event.clone()))));
        Session {
            engine,
            notify,
            active: false,
            clipboard: Default::default(),
            subscriptions: Vec::new(),
            next_subscription: 0,
            close_browser: false,
        }
    }

    /// Handles one message from the client. Commands that take time are
    /// answered later, through a [`Notice`].
    pub fn handle_message(&mut self, text: &str) -> Outcome {
        Outcome {
            messages: self.respond(text).into_iter().collect(),
            close_browser: self.close_browser,
        }
    }

    /// Handles something the engine reported: an event the client may have
    /// subscribed to, or the result of an earlier command.
    pub fn handle_notice(&mut self, notice: Notice) -> Outcome {
        let message = match notice.0 {
            NoticeKind::Event(event) => {
                let (method, params) = events::to_bidi(&event);
                self.subscriptions
                    .iter()
                    .flat_map(|subscription| &subscription.events)
                    .any(|subscribed| events::matches(subscribed, method))
                    .then(|| events::message(method, params))
            }
            NoticeKind::Completed(id, result) => Some(response(id, result)),
        };
        Outcome { messages: message.into_iter().collect(), close_browser: self.close_browser }
    }

    /// Returns a function that answers the command `id` later, from any thread.
    fn answer_later(&self, id: &Value) -> impl FnOnce(CommandResult) + Send + 'static {
        let (notify, id) = (Arc::clone(&self.notify), id.clone());
        move |result| {
            notify(Notice(NoticeKind::Completed(id, result)));
        }
    }

    /// The response to a command, or `None` if it will be answered later.
    fn respond(&mut self, text: &str) -> Option<String> {
        let command: Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(error) => {
                let error = BidiError::invalid_argument(error.to_string());
                return Some(response(Value::Null, Err(error)));
            }
        };
        let Some(id) = command.get("id").filter(|id| id.is_u64()).cloned() else {
            let error = BidiError::invalid_argument("\"id\" must be a non-negative integer");
            return Some(response(Value::Null, Err(error)));
        };
        match self.run(&command, &id) {
            Ok(None) => None,
            Ok(Some(result)) => Some(response(id, Ok(result))),
            Err(error) => Some(response(id, Err(error))),
        }
    }

    /// Runs a command. `Ok(None)`: the command answers later, by itself.
    fn run(&mut self, command: &Value, id: &Value) -> Result<Option<Value>, BidiError> {
        let method = params::string(command, "method")?;
        let params = params::object(command, "params")?;

        if !self.active && method != "session.status" && method != "session.new" {
            return Err(BidiError::new(ErrorCode::InvalidSessionId, "no active session"));
        }

        let unknown = || BidiError::new(ErrorCode::UnknownCommand, method);
        let (module, name) = method.split_once('.').ok_or_else(unknown)?;
        if method == "browsingContext.navigate" {
            let answer = self.answer_later(id);
            return modules::browsing_context::navigate(self, params, answer).map(|()| None);
        }
        if method == "browsingContext.reload" {
            let answer = self.answer_later(id);
            return modules::browsing_context::reload(self, params, answer).map(|()| None);
        }
        if method == "script.evaluate" || method == "script.callFunction" {
            let answer = Box::new(self.answer_later(id));
            return match name {
                "evaluate" => modules::script::evaluate(self, params, answer),
                _ => modules::script::call_function(self, params, answer),
            }
            .map(|()| None);
        }
        match module {
            "session" => modules::session::dispatch(self, name, params),
            "browser" => modules::browser::dispatch(self, name, params),
            "browsingContext" => modules::browsing_context::dispatch(self, name, params),
            "script" => modules::script::dispatch(self, name, params),
            "input" => modules::input::dispatch(self, name, params),
            "storage" => modules::storage::dispatch(self, name, params),
            "kasumi:accessibility" => modules::kasumi_accessibility::dispatch(self, name, params),
            "kasumi:agent" => modules::kasumi_agent::dispatch(self, name, params),
            _ => Err(unknown()),
        }
        .map(Some)
    }
}

/// The message that answers the command `id`.
fn response(id: Value, result: CommandResult) -> String {
    match result {
        Ok(result) => json!({ "type": "success", "id": id, "result": result }),
        Err(error) => json!({
            "type": "error",
            "id": id,
            "error": error.code.as_str(),
            "message": error.message,
        }),
    }
    .to_string()
}
