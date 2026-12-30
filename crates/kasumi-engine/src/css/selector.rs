//! Selectors Level 4: parsing, specificity and matching against the DOM.

use super::split_top_level;
use crate::dom::{Document, NodeId};

pub(crate) struct Selector {
    /// Compound selectors from left to right, each with the combinator that
    /// joins it to the previous one.
    compounds: Vec<(Combinator, Vec<Simple>)>,
    /// (ids, classes, types) packed so that comparing integers compares specificity.
    pub specificity: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Combinator {
    Descendant,
    Child,
    NextSibling,
    SubsequentSibling,
}

enum Simple {
    Universal,
    Type(String),
    Class(String),
    Id(String),
    Attribute {
        name: String,
        operator: char,
        value: String,
        ignore_case: bool,
    },
    /// `:is()`, `:where()` (match any) and `:not()` (match none).
    Any(Vec<Selector>, bool),
    /// `:nth-child(an+b)` and its relatives.
    Nth {
        a: i32,
        b: i32,
        of_type: bool,
        from_end: bool,
    },
    Empty,
    Root,
    /// `:link` / `:any-link`
    Link,
    Checked,
    Disabled,
    Enabled,
    /// Valid selectors that match nothing here: user-action pseudo-classes and pseudo-elements.
    Never,
}

impl Selector {
    /// Returns `None` for selectors that are invalid or not supported.
    pub fn parse(source: &str) -> Option<Selector> {
        let mut parser = Parser { chars: source.trim().chars().collect(), position: 0 };
        let mut compounds = Vec::new();
        let mut combinator = Combinator::Descendant;
        loop {
            let compound = parser.compound()?;
            compounds.push((combinator, compound));
            let had_space = parser.skip_whitespace();
            combinator = match parser.peek() {
                None => break,
                Some('>') => Combinator::Child,
                Some('+') => Combinator::NextSibling,
                Some('~') => Combinator::SubsequentSibling,
                Some(_) if had_space => Combinator::Descendant,
                Some(_) => return None,
            };
            if combinator != Combinator::Descendant {
                parser.position += 1;
                parser.skip_whitespace();
            }
        }
        let specificity =
            compounds.iter().flat_map(|(_, simples)| simples).map(Simple::specificity).sum();
        Some(Selector { compounds, specificity })
    }

    pub fn matches(&self, document: &Document, element: NodeId) -> bool {
        self.matches_from(document, element, self.compounds.len() - 1)
    }

    /// Whether `element` matches the compound at `index` and everything left of it.
    fn matches_from(&self, document: &Document, element: NodeId, index: usize) -> bool {
        let (combinator, compound) = &self.compounds[index];
        if !compound.iter().all(|simple| simple.matches(document, element)) {
            return false;
        }
        if index == 0 {
            return true;
        }
        match combinator {
            Combinator::Child => document
                .parent_element(element)
                .is_some_and(|parent| self.matches_from(document, parent, index - 1)),
            Combinator::Descendant => {
                let mut ancestor = document.parent_element(element);
                while let Some(node) = ancestor {
                    if self.matches_from(document, node, index - 1) {
                        return true;
                    }
                    ancestor = document.parent_element(node);
                }
                false
            }
            Combinator::NextSibling | Combinator::SubsequentSibling => {
                let siblings = document.element_siblings(element);
                let position = siblings.iter().position(|sibling| *sibling == element).unwrap_or(0);
                let candidates = match combinator {
                    Combinator::NextSibling => &siblings[position.saturating_sub(1)..position],
                    _ => &siblings[..position],
                };
                candidates.iter().any(|sibling| self.matches_from(document, *sibling, index - 1))
            }
        }
    }
}

impl Simple {
    /// Selectors §17 Calculating a selector's specificity.
    fn specificity(&self) -> u32 {
        match self {
            Simple::Universal | Simple::Never => 0,
            Simple::Type(_) => 1,
            Simple::Id(_) => 1 << 16,
            // `:where()` contributes nothing; `:is()` and `:not()` their most specific argument.
            Simple::Any(selectors, _) => selectors.iter().map(|s| s.specificity).max().unwrap_or(0),
            _ => 1 << 8,
        }
    }

    fn matches(&self, document: &Document, node: NodeId) -> bool {
        let Some(element) = document.element(node) else {
            return false;
        };
        match self {
            Simple::Universal => true,
            Simple::Never => false,
            Simple::Type(name) => element.name == *name,
            Simple::Class(class) => element
                .attribute("class")
                .is_some_and(|value| value.split_ascii_whitespace().any(|c| c == class)),
            Simple::Id(id) => element.attribute("id") == Some(id),
            Simple::Attribute { name, operator, value, ignore_case } => {
                let Some(actual) = element.attribute(name) else {
                    return false;
                };
                let (actual, value) = match ignore_case {
                    true => (actual.to_ascii_lowercase(), value.to_ascii_lowercase()),
                    false => (actual.to_owned(), value.clone()),
                };
                match operator {
                    ' ' => true,
                    '=' => actual == value,
                    '~' => {
                        !value.is_empty()
                            && actual.split_ascii_whitespace().any(|word| word == value)
                    }
                    '|' => {
                        actual == value
                            || actual.strip_prefix(&value).is_some_and(|rest| rest.starts_with('-'))
                    }
                    '^' => !value.is_empty() && actual.starts_with(&value),
                    '$' => !value.is_empty() && actual.ends_with(&value),
                    _ => !value.is_empty() && actual.contains(&value),
                }
            }
            Simple::Any(selectors, expected) => {
                selectors.iter().any(|selector| selector.matches(document, node)) == *expected
            }
            Simple::Nth { a, b, of_type, from_end } => {
                let mut siblings = document.element_siblings(node);
                if *of_type {
                    siblings.retain(|sibling| document.is_element(*sibling, &element.name));
                }
                if *from_end {
                    siblings.reverse();
                }
                let Some(position) = siblings.iter().position(|sibling| *sibling == node) else {
                    return false;
                };
                // Is there an n >= 0 with a*n + b == position (1-based)?
                let offset = position as i32 + 1 - b;
                if *a == 0 { offset == 0 } else { offset % a == 0 && offset / a >= 0 }
            }
            Simple::Empty => document.node(node).children.iter().all(|child| {
                matches!(document.node(*child).data, crate::dom::NodeData::Comment(_))
            }),
            Simple::Root => document.parent_element(node).is_none(),
            Simple::Link => {
                matches!(element.name.as_str(), "a" | "area") && element.attribute("href").is_some()
            }
            Simple::Checked => {
                element.attribute("checked").is_some()
                    || (element.name == "option" && element.attribute("selected").is_some())
            }
            Simple::Disabled => element.attribute("disabled").is_some(),
            Simple::Enabled => {
                matches!(
                    element.name.as_str(),
                    "button" | "input" | "select" | "textarea" | "option" | "fieldset"
                ) && element.attribute("disabled").is_none()
            }
        }
    }
}

struct Parser {
    chars: Vec<char>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.position).copied()
    }

    fn skip_whitespace(&mut self) -> bool {
        let start = self.position;
        while self.peek().is_some_and(char::is_whitespace) {
            self.position += 1;
        }
        self.position > start
    }

    fn identifier(&mut self) -> Option<String> {
        let start = self.position;
        while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '\\')
        {
            if self.peek() == Some('\\') {
                self.position += 1;
            }
            self.position += 1;
        }
        let identifier: String = self.chars[start..self.position.min(self.chars.len())]
            .iter()
            .filter(|c| **c != '\\')
            .collect();
        // An identifier cannot start with a digit.
        (!identifier.is_empty() && !identifier.starts_with(|c: char| c.is_ascii_digit()))
            .then_some(identifier)
    }

    /// The text up to the parenthesis that closes the one just consumed.
    fn arguments(&mut self) -> Option<String> {
        let start = self.position;
        let mut depth = 1;
        while let Some(c) = self.peek() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            self.position += 1;
            if depth == 0 {
                return Some(self.chars[start..self.position - 1].iter().collect());
            }
        }
        None
    }

    fn compound(&mut self) -> Option<Vec<Simple>> {
        let mut simples = Vec::new();
        loop {
            let simple = match self.peek() {
                Some('*') => {
                    self.position += 1;
                    Simple::Universal
                }
                Some('.') => {
                    self.position += 1;
                    Simple::Class(self.identifier()?)
                }
                Some('#') => {
                    self.position += 1;
                    Simple::Id(self.identifier()?)
                }
                Some('[') => {
                    self.position += 1;
                    self.attribute()?
                }
                Some(':') => {
                    self.position += 1;
                    self.pseudo()?
                }
                Some(c) if simples.is_empty() && (c.is_alphabetic() || c == '_' || c == '-') => {
                    Simple::Type(self.identifier()?.to_ascii_lowercase())
                }
                _ => break,
            };
            simples.push(simple);
        }
        (!simples.is_empty()).then_some(simples)
    }

    fn attribute(&mut self) -> Option<Simple> {
        let inner = {
            let start = self.position;
            while self.peek()? != ']' {
                self.position += 1;
            }
            self.position += 1;
            self.chars[start..self.position - 1].iter().collect::<String>()
        };
        let Some(equals) = inner.find('=') else {
            return Some(Simple::Attribute {
                name: inner.trim().to_ascii_lowercase(),
                operator: ' ',
                value: String::new(),
                ignore_case: false,
            });
        };
        let (name, operator) = match inner[..equals].chars().last()? {
            c @ ('~' | '|' | '^' | '$' | '*') => (&inner[..equals - 1], c),
            _ => (&inner[..equals], '='),
        };
        let mut value = inner[equals + 1..].trim();
        let ignore_case = value.ends_with(" i") || value.ends_with(" I");
        if ignore_case {
            value = value[..value.len() - 2].trim_end();
        }
        let value = value.trim_matches(['"', '\'']).to_owned();
        Some(Simple::Attribute {
            name: name.trim().to_ascii_lowercase(),
            operator,
            value,
            ignore_case,
        })
    }

    fn pseudo(&mut self) -> Option<Simple> {
        if self.peek() == Some(':') {
            // A pseudo-element: valid, but never matches an element.
            self.position += 1;
            self.identifier()?;
            if self.peek() == Some('(') {
                self.position += 1;
                self.arguments()?;
            }
            return Some(Simple::Never);
        }
        let name = self.identifier()?.to_ascii_lowercase();
        let arguments = match self.peek() {
            Some('(') => {
                self.position += 1;
                Some(self.arguments()?)
            }
            _ => None,
        };
        let nth = |of_type, from_end| {
            let (a, b) = parse_nth(arguments.as_deref()?)?;
            Some(Simple::Nth { a, b, of_type, from_end })
        };
        let fixed = |a, b, of_type, from_end| Some(Simple::Nth { a, b, of_type, from_end });
        match name.as_str() {
            "is" | "where" | "not" | "matches" => {
                let selectors: Option<Vec<Selector>> = split_top_level(arguments.as_deref()?, ',')
                    .into_iter()
                    .map(Selector::parse)
                    .collect();
                let mut selectors = selectors?;
                if name == "where" {
                    selectors.iter_mut().for_each(|selector| selector.specificity = 0);
                }
                Some(Simple::Any(selectors, name != "not"))
            }
            "first-child" => fixed(0, 1, false, false),
            "last-child" => fixed(0, 1, false, true),
            "first-of-type" => fixed(0, 1, true, false),
            "last-of-type" => fixed(0, 1, true, true),
            "only-child" => {
                Some(Simple::Any(vec![Selector::parse(":first-child:last-child")?], true))
            }
            "only-of-type" => {
                Some(Simple::Any(vec![Selector::parse(":first-of-type:last-of-type")?], true))
            }
            "nth-child" => nth(false, false),
            "nth-last-child" => nth(false, true),
            "nth-of-type" => nth(true, false),
            "nth-last-of-type" => nth(true, true),
            "empty" => Some(Simple::Empty),
            "root" => Some(Simple::Root),
            "link" | "any-link" => Some(Simple::Link),
            "checked" => Some(Simple::Checked),
            "disabled" => Some(Simple::Disabled),
            "enabled" => Some(Simple::Enabled),
            "hover" | "active" | "focus" | "focus-visible" | "focus-within" | "visited"
            | "target" => Some(Simple::Never),
            // Legacy single-colon pseudo-elements.
            "before" | "after" | "first-line" | "first-letter" => Some(Simple::Never),
            _ => None,
        }
    }
}

/// CSS Syntax §9 The An+B microsyntax.
fn parse_nth(arguments: &str) -> Option<(i32, i32)> {
    let text: String = arguments.to_ascii_lowercase().split_whitespace().collect();
    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((a, b)) = text.split_once('n') else {
        return Some((0, text.parse().ok()?));
    };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        _ => a.parse().ok()?,
    };
    let b = if b.is_empty() { 0 } else { b.strip_prefix('+').unwrap_or(b).parse().ok()? };
    Some((a, b))
}
