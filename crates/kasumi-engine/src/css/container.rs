//! Container queries (CSS Containment 3 §3): the condition of an
//! `@container` rule, parsed once and evaluated against the size of the
//! container of each element the rule could apply to.

use super::scan;

/// The prelude of an `@container` rule.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ContainerQuery {
    /// The container has to have this name.
    pub name: Option<String>,
    condition: Condition,
}

#[derive(Debug, Clone, PartialEq)]
enum Condition {
    Not(Box<Condition>),
    All(Vec<Condition>),
    Any(Vec<Condition>),
    /// `axis` compared with a length in pixels.
    Size {
        height: bool,
        comparison: Comparison,
        px: f32,
    },
    /// A query that is not about the size (`style()`, `orientation`): it
    /// does not hold.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Comparison {
    Less,
    LessOrEqual,
    Equal,
    GreaterOrEqual,
    Greater,
}

impl ContainerQuery {
    /// `None` when the prelude is not valid: the rule is dropped.
    pub fn parse(prelude: &str) -> Option<ContainerQuery> {
        let prelude = prelude.trim();
        let lower = prelude.to_ascii_lowercase();
        let unnamed = lower.starts_with('(')
            || lower.starts_with("not ")
            || lower.contains("(") && {
                // `style(...)` and other functions start a condition too.
                let word = &lower[..lower.find('(').unwrap_or(0)];
                !word.contains(char::is_whitespace)
            };
        let (name, condition) = if unnamed {
            (None, lower.as_str())
        } else {
            let end = lower.find(char::is_whitespace).unwrap_or(lower.len());
            // Names are case-sensitive: taken from the text as written.
            (Some(prelude[..end].to_owned()), lower[end..].trim())
        };
        Some(ContainerQuery { name, condition: condition_of(condition)? })
    }

    /// Whether the condition asks about the height, which only a container
    /// of both axes can answer.
    pub fn needs_height(&self) -> bool {
        fn uses(condition: &Condition) -> bool {
            match condition {
                Condition::Not(inner) => uses(inner),
                Condition::All(parts) | Condition::Any(parts) => parts.iter().any(uses),
                Condition::Size { height, .. } => *height,
                Condition::Unknown => false,
            }
        }
        uses(&self.condition)
    }

    /// Whether the condition holds for a container whose content box is
    /// `width` by `height`.
    pub fn holds(&self, width: f32, height: f32) -> bool {
        fn holds(condition: &Condition, width: f32, height: f32) -> bool {
            match condition {
                Condition::Not(inner) => !holds(inner, width, height),
                Condition::All(parts) => parts.iter().all(|part| holds(part, width, height)),
                Condition::Any(parts) => parts.iter().any(|part| holds(part, width, height)),
                Condition::Size { height: vertical, comparison, px } => {
                    let size = if *vertical { height } else { width };
                    match comparison {
                        Comparison::Less => size < *px,
                        Comparison::LessOrEqual => size <= *px,
                        Comparison::Equal => (size - *px).abs() < 0.01,
                        Comparison::GreaterOrEqual => size >= *px,
                        Comparison::Greater => size > *px,
                    }
                }
                Condition::Unknown => false,
            }
        }
        holds(&self.condition, width, height)
    }
}

/// `not X`, `X and X ...`, `X or X ...`, where X is in parentheses. The text
/// is in lowercase.
fn condition_of(text: &str) -> Option<Condition> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("not ") {
        return Some(Condition::Not(Box::new(in_parens(rest.trim())?)));
    }
    let mut parts = Vec::new();
    let mut operator: Option<&str> = None;
    let mut rest = text;
    loop {
        let end = scan(rest, |c, depth| depth == 0 && c.is_whitespace()).unwrap_or(rest.len());
        parts.push(in_parens(&rest[..end])?);
        rest = rest[end..].trim_start();
        if rest.is_empty() {
            break;
        }
        let end = rest.find(char::is_whitespace)?;
        let word = ["and", "or"].into_iter().find(|known| *known == &rest[..end])?;
        if operator.is_some_and(|operator| operator != word) {
            return None;
        }
        operator = Some(word);
        rest = rest[end..].trim_start();
    }
    Some(match (operator, parts.len()) {
        (_, 1) => parts.remove(0),
        (Some("or"), _) => Condition::Any(parts),
        _ => Condition::All(parts),
    })
}

fn in_parens(text: &str) -> Option<Condition> {
    let open = text.find('(')?;
    let inner = text[open + 1..].strip_suffix(')')?.trim();
    if open > 0 {
        // A function, such as `style()`.
        return Some(Condition::Unknown);
    }
    if inner.starts_with('(') || inner.starts_with("not ") {
        return condition_of(inner);
    }
    Some(feature(inner))
}

/// A size feature: `min-width: 30em`, `width > 400px`, `400px <= width <= 900px`.
fn feature(text: &str) -> Condition {
    let axis = |name: &str| match name {
        "width" | "inline-size" => Some(false),
        "height" | "block-size" => Some(true),
        _ => None,
    };
    if let Some((name, value)) = text.split_once(':') {
        let (name, value) = (name.trim(), value.trim());
        let (comparison, name) = match name {
            name if name.starts_with("min-") => (Comparison::GreaterOrEqual, &name[4..]),
            name if name.starts_with("max-") => (Comparison::LessOrEqual, &name[4..]),
            name => (Comparison::Equal, name),
        };
        return match (axis(name), length(value)) {
            (Some(height), Some(px)) => Condition::Size { height, comparison, px },
            _ => Condition::Unknown,
        };
    }
    // Media Queries 4 §2.4.3 range context: split at the comparison operators.
    let mut tokens: Vec<&str> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(['<', '>', '=']) {
        let end = start + rest[start..].find(|c| !matches!(c, '<' | '>' | '=')).unwrap_or(1);
        tokens.extend([rest[..start].trim(), &rest[start..end]]);
        rest = &rest[end..];
    }
    tokens.push(rest.trim());
    let comparison = |operator: &str, flipped: bool| {
        Some(match (operator, flipped) {
            ("<", false) | (">", true) => Comparison::Less,
            ("<=", false) | (">=", true) => Comparison::LessOrEqual,
            (">", false) | ("<", true) => Comparison::Greater,
            (">=", false) | ("<=", true) => Comparison::GreaterOrEqual,
            ("=", _) => Comparison::Equal,
            _ => return None,
        })
    };
    // `name op value`, or `value op name` which reads the other way round.
    let one = |left: &str, operator: &str, right: &str| match (axis(left), axis(right)) {
        (Some(height), None) => Some(Condition::Size {
            height,
            comparison: comparison(operator, false)?,
            px: length(right)?,
        }),
        (None, Some(height)) => Some(Condition::Size {
            height,
            comparison: comparison(operator, true)?,
            px: length(left)?,
        }),
        _ => None,
    };
    let parsed = match tokens.as_slice() {
        [left, operator, right] => one(left, operator, right),
        [low, first, name, second, high] => one(low, first, name)
            .zip(one(name, second, high))
            .map(|(a, b)| Condition::All(vec![a, b])),
        _ => None,
    };
    parsed.unwrap_or(Condition::Unknown)
}

fn length(value: &str) -> Option<f32> {
    let split = value.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(value.len());
    let number: f32 = value[..split].trim().parse().ok()?;
    match &value[split..] {
        "px" => Some(number),
        "em" | "rem" => Some(number * 16.0),
        "" if number == 0.0 => Some(0.0),
        _ => None,
    }
}
