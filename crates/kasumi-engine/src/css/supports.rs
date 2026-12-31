//! `@supports` conditions (CSS Conditional 3 §6, and `selector()` from level 4).
//!
//! The question is what Chromium supports, not what kasumi implements: pages
//! use it to pick between code for different browsers. kasumi does not carry
//! Chromium's list of properties and values, so a declaration is taken as
//! supported unless it uses another engine's vendor prefix.

use super::{Selector, scan, split_top_level};

/// Whether the condition of an `@supports` rule holds.
pub(super) fn matches(condition: &str) -> bool {
    condition_holds(condition.trim()).unwrap_or(false)
}

/// `None` when the condition is not valid.
fn condition_holds(condition: &str) -> Option<bool> {
    let lower = condition.to_ascii_lowercase();
    if lower.starts_with("not") && condition[3..].starts_with(char::is_whitespace) {
        return Some(!in_parens(condition[3..].trim())?);
    }
    // A chain of one operator: `and` and `or` do not mix without parentheses.
    let mut parts = Vec::new();
    let mut operator: Option<&str> = None;
    let mut rest = condition;
    loop {
        let end = scan(rest, |c, depth| depth == 0 && c.is_whitespace()).unwrap_or(rest.len());
        parts.push(in_parens(&rest[..end])?);
        rest = rest[end..].trim_start();
        if rest.is_empty() {
            break;
        }
        let end = rest.find(char::is_whitespace)?;
        let word = rest[..end].to_ascii_lowercase();
        let word = ["and", "or"].into_iter().find(|known| *known == word)?;
        if operator.is_some_and(|operator| operator != word) {
            return None;
        }
        operator = Some(word);
        rest = rest[end..].trim_start();
    }
    Some(match operator {
        Some("or") => parts.contains(&true),
        _ => parts.iter().all(|part| *part),
    })
}

/// `( condition )`, `( declaration )` or `selector( ... )`.
fn in_parens(text: &str) -> Option<bool> {
    let open = text.find('(')?;
    let inner = text[open + 1..].strip_suffix(')')?.trim();
    match text[..open].to_ascii_lowercase().as_str() {
        "" if inner.starts_with('(') || inner.to_ascii_lowercase().starts_with("not ") => {
            condition_holds(inner)
        }
        "" => Some(declaration(inner)),
        "selector" => Some(Selector::parse(inner).is_some()),
        // An unknown function is valid, and false.
        _ => Some(false),
    }
}

fn declaration(declaration: &str) -> bool {
    let Some((name, value)) = declaration.split_once(':') else {
        return false;
    };
    let (name, value) = (name.trim().to_ascii_lowercase(), value.trim().to_ascii_lowercase());
    if value.is_empty() || split_top_level(&value, ';').len() > 1 {
        return false;
    }
    if name.starts_with("--") {
        return true;
    }
    const FOREIGN: [&str; 5] = ["-moz-", "-ms-", "-o-", "-khtml-", "-apple-"];
    // WebKit-only properties that pages test for to tell Safari apart.
    const SAFARI_ONLY: [&str; 2] = ["-webkit-touch-callout", "-webkit-overflow-scrolling"];
    !FOREIGN.iter().any(|prefix| name.starts_with(prefix) || value.starts_with(prefix))
        && !SAFARI_ONLY.contains(&name.as_str())
}
