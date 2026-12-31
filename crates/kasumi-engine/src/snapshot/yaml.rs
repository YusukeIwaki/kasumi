//! Writes a snapshot the way Playwright does: a YAML list with a node on
//! each line, `- role "name" [state] [ref=e1]`, and what is in it below.

use super::aria::{is_number, is_space};
use super::{Child, Node, Tristate};

pub(super) fn render(children: &[Child]) -> String {
    let mut lines = Vec::new();
    for child in children {
        match child {
            Child::Text(text) => lines.push(format!("- text: {}", value(text))),
            Child::Node(node) => write(node, 0, true, &mut lines),
        }
    }
    lines.join("\n")
}

/// Whether YAML would read a plain scalar as something else than this text.
fn needs_quotes(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let (Some(first), Some(last)) = (chars.first().copied(), chars.last().copied()) else {
        return true;
    };
    let control = |c: &char| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}'..='\u{9f}');
    let followed = |at: usize| chars.get(at + 1).is_none_or(|next| is_space(*next));
    is_space(first)
        || is_space(last)
        || chars.iter().any(control)
        || first == '-'
        || chars.iter().enumerate().any(|(at, c)| matches!(c, '\n' | ':') && followed(at))
        || chars.windows(2).any(|pair| is_space(pair[0]) && pair[1] == '#')
        || chars.iter().any(|c| matches!(c, '\n' | '\r' | '{' | '}' | '`'))
        || "&*],?!>|@\"'#%[".contains(first)
        || is_number(text)
        || ["y", "n", "yes", "no", "true", "false", "on", "off", "null"]
            .contains(&text.to_lowercase().as_str())
}

fn key(text: &str) -> String {
    match needs_quotes(text) {
        true => format!("'{}'", text.replace('\'', "''")),
        false => text.to_owned(),
    }
}

fn value(text: &str) -> String {
    if !needs_quotes(text) {
        return text.to_owned();
    }
    let mut quoted = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\u{8}' => quoted.push_str("\\b"),
            '\u{c}' => quoted.push_str("\\f"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' => {
                quoted.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// A string as JSON writes it.
fn json(text: &str) -> String {
    let mut quoted = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\u{8}' => quoted.push_str("\\b"),
            '\u{c}' => quoted.push_str("\\f"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            '\0'..='\u{1f}' => quoted.push_str(&format!("\\u{:04x}", c as u32)),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// The line of a node without its content. `hint`: the cursor is shown on it.
fn heading(node: &Node, hint: bool) -> String {
    let mut line = node.role.to_owned();
    // A name too long to tell things apart by is left to the content.
    if !node.name.is_empty() && node.name.encode_utf16().count() <= 900 {
        line.push(' ');
        // Playwright reads a name between slashes as a pattern.
        let pattern = node.name.len() > 1 && node.name.starts_with('/') && node.name.ends_with('/');
        line.push_str(&if pattern { node.name.clone() } else { json(&node.name) });
    }
    let tristate = |line: &mut String, state: Tristate, name: &str| match state {
        Tristate::Mixed => line.push_str(&format!(" [{name}=mixed]")),
        Tristate::True => line.push_str(&format!(" [{name}]")),
        Tristate::False => {}
    };
    let flag = |line: &mut String, set: bool, name: &str| {
        if set {
            line.push_str(&format!(" [{name}]"));
        }
    };
    tristate(&mut line, node.checked, "checked");
    flag(&mut line, node.disabled, "disabled");
    flag(&mut line, node.expanded, "expanded");
    flag(&mut line, node.active, "active");
    match node.invalid.as_deref() {
        Some("true") => line.push_str(" [invalid]"),
        Some(kind) => line.push_str(&format!(" [invalid={kind}]")),
        None => {}
    }
    if node.level > 0 {
        line.push_str(&format!(" [level={}]", node.level));
    }
    tristate(&mut line, node.pressed, "pressed");
    flag(&mut line, node.selected, "selected");
    flag(&mut line, node.aria_hidden, "aria-hidden");
    if let Some(reference) = &node.reference {
        line.push_str(&format!(" [ref={reference}]"));
        flag(&mut line, hint && node.pointer, "cursor=pointer");
    }
    line
}

/// `hint`: nothing around the node shows the pointer cursor yet. What is
/// inside something to click on is not marked again.
fn write(node: &Node, depth: usize, hint: bool, lines: &mut Vec<String>) {
    let indent = "  ".repeat(depth);
    let line = format!("{indent}- {}", key(&heading(node, hint)));
    let properties = [("url", &node.url), ("placeholder", &node.placeholder)];
    let properties: Vec<(&str, &String)> =
        properties.iter().filter_map(|(name, value)| Some((*name, value.as_ref()?))).collect();
    let text = match node.children.as_slice() {
        [Child::Text(text)] => Some(text),
        _ => None,
    };
    match text {
        None if properties.is_empty() && node.children.is_empty() => lines.push(line),
        Some(text) if properties.is_empty() => lines.push(format!("{line}: {}", value(text))),
        _ => {
            lines.push(format!("{line}:"));
            for (name, property) in properties {
                lines.push(format!("{indent}  - /{name}: {}", value(property)));
            }
            let inside = hint && !(node.reference.is_some() && node.pointer);
            for child in &node.children {
                match child {
                    Child::Text(text) => lines.push(format!("{indent}  - text: {}", value(text))),
                    Child::Node(child) => write(child, depth + 1, inside, lines),
                }
            }
        }
    }
}
