//! Maps engine events to BiDi events.

use kasumi_engine::Event;
use serde_json::{Value, json};

use crate::modules::browsing_context;

/// Every event this implementation can emit.
const EVENTS: &[&str] = &[
    "browsingContext.contextCreated",
    "browsingContext.contextDestroyed",
];

/// Whether `name` is an event, or a module with at least one event.
pub fn is_known(name: &str) -> bool {
    EVENTS.iter().any(|event| matches(name, event))
}

/// Whether a subscription to `subscribed` (an event or a whole module) covers `event`.
pub fn matches(subscribed: &str, event: &str) -> bool {
    subscribed == event
        || event
            .split_once('.')
            .is_some_and(|(module, _)| module == subscribed)
}

/// Returns the BiDi method name and params for an engine event.
pub fn to_bidi(event: &Event) -> (&'static str, Value) {
    match event {
        Event::ContextCreated(context) => (
            "browsingContext.contextCreated",
            browsing_context::info(context),
        ),
        Event::ContextDestroyed(context) => (
            "browsingContext.contextDestroyed",
            browsing_context::info(context),
        ),
    }
}

pub fn message(method: &str, params: Value) -> String {
    json!({ "type": "event", "method": method, "params": params }).to_string()
}
