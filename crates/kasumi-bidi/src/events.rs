//! Maps engine events to BiDi events.

use kasumi_engine::Event;
use serde_json::{Value, json};

use crate::modules::browsing_context::{info, navigation_info, timestamp};

/// Every event this implementation can emit.
const EVENTS: &[&str] = &[
    "browsingContext.contextCreated",
    "browsingContext.contextDestroyed",
    "browsingContext.navigationStarted",
    "browsingContext.navigationCommitted",
    "browsingContext.fragmentNavigated",
    "browsingContext.historyUpdated",
    "browsingContext.navigationFailed",
    "browsingContext.navigationAborted",
    "browsingContext.domContentLoaded",
    "browsingContext.load",
];

/// Whether `name` is an event, or a module with at least one event.
pub fn is_known(name: &str) -> bool {
    EVENTS.iter().any(|event| matches(name, event))
}

/// Whether a subscription to `subscribed` (an event or a whole module) covers `event`.
pub fn matches(subscribed: &str, event: &str) -> bool {
    subscribed == event || event.split_once('.').is_some_and(|(module, _)| module == subscribed)
}

/// Returns the BiDi method name and params for an engine event.
pub fn to_bidi(event: &Event) -> (&'static str, Value) {
    match event {
        Event::ContextCreated(context) => ("browsingContext.contextCreated", info(context)),
        Event::ContextDestroyed(context) => ("browsingContext.contextDestroyed", info(context)),
        Event::NavigationStarted(navigation) => {
            ("browsingContext.navigationStarted", navigation_info(navigation))
        }
        Event::NavigationCommitted(navigation) => {
            ("browsingContext.navigationCommitted", navigation_info(navigation))
        }
        Event::FragmentNavigated(navigation) => {
            ("browsingContext.fragmentNavigated", navigation_info(navigation))
        }
        Event::HistoryUpdated(update) => (
            "browsingContext.historyUpdated",
            json!({
                "context": update.context,
                "timestamp": timestamp(update.at),
                "url": update.url,
            }),
        ),
        Event::NavigationFailed(navigation) => {
            ("browsingContext.navigationFailed", navigation_info(navigation))
        }
        Event::NavigationAborted(navigation) => {
            ("browsingContext.navigationAborted", navigation_info(navigation))
        }
        Event::DomContentLoaded(navigation) => {
            ("browsingContext.domContentLoaded", navigation_info(navigation))
        }
        Event::Load(navigation) => ("browsingContext.load", navigation_info(navigation)),
    }
}

pub fn message(method: &str, params: Value) -> String {
    json!({ "type": "event", "method": method, "params": params }).to_string()
}
