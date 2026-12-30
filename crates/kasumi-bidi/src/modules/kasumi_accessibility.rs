//! `kasumi:accessibility`, a vendor extension module. See docs/architecture.md.

use kasumi_engine::{AxNode, AxProperty};
use serde_json::{Map, Value, json};

use crate::error::{BidiError, CommandResult, ErrorCode};
use crate::{Session, params};

pub fn dispatch(session: &mut Session, command: &str, params: &Value) -> CommandResult {
    match command {
        "getTree" => {
            let root = session
                .engine
                .accessibility_tree(params::string(params, "context")?)?;
            Ok(json!({ "root": node(&root) }))
        }
        _ => Err(BidiError::new(
            ErrorCode::UnknownCommand,
            format!("kasumi:accessibility.{command}"),
        )),
    }
}

fn node(node: &AxNode) -> Value {
    let mut object = Map::new();
    object.insert("role".into(), json!(node.role));
    if let Some(name) = &node.name {
        object.insert("name".into(), json!(name));
    }
    if let Some(value) = &node.value {
        object.insert("value".into(), json!(value));
    }
    if !node.properties.is_empty() {
        let properties: Map<String, Value> = node
            .properties
            .iter()
            .map(|(key, value)| {
                let value = match value {
                    AxProperty::Bool(value) => json!(value),
                    AxProperty::Number(value) => json!(value),
                };
                ((*key).to_owned(), value)
            })
            .collect();
        object.insert("properties".into(), Value::Object(properties));
    }
    if !node.children.is_empty() {
        object.insert(
            "children".into(),
            node.children.iter().map(self::node).collect(),
        );
    }
    Value::Object(object)
}
