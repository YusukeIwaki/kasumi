//! CSS parsing: style sheets, declarations, selectors and media queries.
//! Property values stay as text; `style` interprets the ones it knows.

mod container;
mod media;
mod selector;
mod supports;

use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) use container::ContainerQuery;
pub(crate) use selector::{Dependencies, Key, PseudoElement, Reach, Selector, State, Structure};

#[derive(PartialEq)]
pub(crate) struct Declaration {
    /// Lowercase property name.
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(PartialEq)]
pub(crate) struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    /// The cascade layer the rule is in: an index into the [`Layers`] of
    /// its style sheet.
    pub layer: Option<usize>,
    /// The `@container` rules around the rule: it applies to an element
    /// when each of them holds for the element's container.
    pub container: Vec<ContainerQuery>,
}

/// A style sheet as parsed. It says nothing of the document it is used in:
/// a document keeps it for as long as the text of the sheet stays, and puts
/// its rules and its layers in among those of its other sheets.
#[derive(Default)]
pub(crate) struct Stylesheet {
    /// URLs of `@import` rules, in order. Their rules come before `rules`.
    pub imports: Vec<String>,
    pub rules: Vec<Rule>,
    /// The cascade layers the sheet names, in the order it names them.
    pub layers: Layers,
    /// The text ended in the middle of a rule, a block or a comment: text
    /// that follows it would not be parsed as rules of its own.
    open: bool,
    /// A number no other sheet has. It stays when text is added to the
    /// sheet ([`Self::append`]).
    pub serial: u64,
}

impl Stylesheet {
    /// Parses text that has been added at the end of the text of the sheet,
    /// if that comes to the same as parsing all of the text again.
    pub fn append(&mut self, source: &str) -> bool {
        if self.open {
            return false;
        }
        let mut parser = Parser { sheet: std::mem::take(self), containers: Vec::new() };
        parser.parse(source);
        *self = parser.sheet;
        true
    }

    /// Which of the rules of this sheet `old` lacks, in ascending order, if
    /// `old` has nothing that this sheet lacks: its rules are all here, in
    /// the same order and the same layers, with new ones among them
    /// (scripts insert rules anywhere in a sheet, one at a time).
    pub fn grown_from(&self, old: &Stylesheet) -> Option<Vec<u32>> {
        if self.layers != old.layers || self.rules.len() < old.rules.len() {
            return None;
        }
        let mut added = Vec::with_capacity(self.rules.len() - old.rules.len());
        let mut known = old.rules.iter().peekable();
        for (index, rule) in self.rules.iter().enumerate() {
            match known.next_if(|known| *known == rule) {
                Some(_) => {}
                None => added.push(index as u32),
            }
        }
        known.next().is_none().then_some(added)
    }
}

/// The cascade layers of a style sheet or of a document (CSS Cascade 5
/// §6.4), in the order they were first named.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Layers {
    /// The path of each layer: `a.b` is `["a", "b"]`. The parents of a layer
    /// come before it.
    paths: Vec<Vec<String>>,
    anonymous: usize,
}

impl Layers {
    /// The layer named `name` (dotted, or empty for an anonymous one) inside `parent`.
    fn declare(&mut self, parent: Option<usize>, name: &str) -> Option<usize> {
        let mut path = parent.map(|parent| self.paths[parent].clone()).unwrap_or_default();
        if name.is_empty() {
            self.anonymous += 1;
            // Not an identifier, so no name can be the same.
            path.push(format!("#{}", self.anonymous));
        } else {
            for part in name.split('.') {
                let valid = !part.is_empty()
                    && part.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_');
                if !valid {
                    return None;
                }
                path.push(part.to_owned());
            }
        }
        for length in 1..=path.len() {
            if !self.paths.iter().any(|known| known[..] == path[..length]) {
                self.paths.push(path[..length].to_vec());
            }
        }
        self.paths.iter().position(|known| *known == path)
    }

    /// Names the layers of a style sheet after those named so far, as the
    /// document comes to the sheet. Returns where each of them is here.
    pub fn merge(&mut self, sheet: &Layers) -> Vec<usize> {
        let anonymous = self.anonymous;
        self.anonymous += sheet.anonymous;
        let mut places = Vec::with_capacity(sheet.paths.len());
        for path in &sheet.paths {
            // The anonymous layers of a sheet are numbered from one.
            let part = |part: &String| match part.strip_prefix('#').map(str::parse::<usize>) {
                Some(Ok(number)) => format!("#{}", anonymous + number),
                _ => part.clone(),
            };
            let path: Vec<String> = path.iter().map(part).collect();
            let place = self.paths.iter().position(|known| *known == path);
            places.push(place.unwrap_or(self.paths.len()));
            if place.is_none() {
                self.paths.push(path);
            }
        }
        places
    }

    /// The precedence of each layer for normal declarations: a higher rank
    /// wins. CSS Cascade 5 §6.4.3: layers are ordered by when they were first
    /// named, and the rules directly in a layer win over its sublayers.
    pub fn ranks(&self) -> Vec<u32> {
        let position =
            |path: &[String]| self.paths.iter().position(|known| known[..] == *path).unwrap_or(0);
        let mut order: Vec<usize> = (0..self.paths.len()).collect();
        order.sort_by(|a, b| {
            let (a, b) = (&self.paths[*a], &self.paths[*b]);
            let shared = a.iter().zip(b).take_while(|(a, b)| a == b).count();
            if shared == a.len() || shared == b.len() {
                // One contains the other: the outer one is stronger.
                b.len().cmp(&a.len())
            } else {
                position(&a[..=shared]).cmp(&position(&b[..=shared]))
            }
        });
        let mut ranks = vec![0; self.paths.len()];
        for (rank, layer) in order.into_iter().enumerate() {
            ranks[layer] = rank as u32;
        }
        ranks
    }
}

pub(crate) use media::matches as media_matches;

pub(crate) fn parse_stylesheet(source: &str) -> Stylesheet {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let sheet = Stylesheet { serial, ..Stylesheet::default() };
    let mut parser = Parser { sheet, containers: Vec::new() };
    parser.parse(source);
    parser.sheet
}

/// Parses the contents of a `style` attribute or a declaration block.
pub(crate) fn parse_declarations(source: &str) -> Vec<Declaration> {
    split_top_level(source, ';')
        .into_iter()
        .filter_map(|declaration| {
            let (name, value) = declaration.split_once(':')?;
            // The names of custom properties are case-sensitive, and any
            // identifier (CSS Variables §2).
            let name = name.trim();
            let custom = name.starts_with("--") && !name.contains(char::is_whitespace);
            let name = if custom { name.to_owned() } else { name.to_ascii_lowercase() };
            let mut value = value.trim();
            // CSS Cascade §6.4.2: "!" then optional white space then "important".
            let mut important = false;
            if let Some(bang) = value.rfind('!')
                && value[bang + 1..].trim().eq_ignore_ascii_case("important")
            {
                important = true;
                value = value[..bang].trim_end();
            }
            let valid_name = custom
                || !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            (valid_name && !value.is_empty()).then(|| Declaration {
                name,
                value: value.to_owned(),
                important,
            })
        })
        .collect()
}

/// CSS Syntax §4.3.2: comments are white space. Also whether the last
/// comment ends.
fn strip_comments(source: &str) -> (String, bool) {
    let mut output = String::with_capacity(source.len());
    let mut rest = source;
    let mut ended = true;
    while let Some(start) = rest.find("/*") {
        output.push_str(&rest[..start]);
        output.push(' ');
        let end = rest[start + 2..].find("*/");
        ended = end.is_some();
        rest = end.map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    output.push_str(rest);
    (output, ended)
}

struct Parser {
    sheet: Stylesheet,
    /// The `@container` rules the parser is inside of.
    containers: Vec<ContainerQuery>,
}

impl Parser {
    fn parse(&mut self, source: &str) {
        let (source, ended) = strip_comments(source);
        self.sheet.open |= !ended;
        self.rules(&source, None, None);
    }

    /// CSS Syntax §5.4.1 Consume a list of rules. Inside a style rule
    /// (CSS Nesting §2), `parent` is its selector list: declarations apply to
    /// what it selects, and nested selectors are relative to it.
    fn rules(&mut self, source: &str, layer: Option<usize>, parent: Option<&str>) {
        let top_level = layer.is_none() && parent.is_none();
        let mut declarations = String::new();
        let mut rest = source.trim_start();
        while !rest.is_empty() {
            // A declaration or a statement at-rule ends at ";", a rule has a block.
            let statement = rest.starts_with('@') || parent.is_some();
            let prelude_end =
                scan(rest, |c, depth| depth == 0 && (c == '{' || (c == ';' && statement)));
            let Some(prelude_end) = prelude_end else {
                self.sheet.open |= top_level;
                declarations.push_str(rest);
                break;
            };
            let prelude = rest[..prelude_end].trim();
            if rest[prelude_end..].starts_with(';') {
                match prelude.strip_prefix('@') {
                    Some(at_rule) => self.statement(at_rule, top_level, layer),
                    None => {
                        declarations.push_str(prelude);
                        declarations.push(';');
                    }
                }
                rest = rest[prelude_end + 1..].trim_start();
                continue;
            }
            let body = &rest[prelude_end + 1..];
            // An unclosed block extends to the end of the style sheet.
            let block_end = scan(body, |c, depth| depth == 0 && c == '}');
            self.sheet.open |= block_end.is_none();
            let block_end = block_end.unwrap_or(body.len());
            let block = &body[..block_end];
            rest = body.get(block_end + 1..).unwrap_or("").trim_start();

            // Declarations before a nested rule come before it in the cascade.
            self.style_rule(parent, &std::mem::take(&mut declarations), layer);
            if let Some(at_rule) = prelude.strip_prefix('@') {
                let split = at_rule.find(|c: char| c.is_whitespace() || c == '(');
                let (keyword, condition) = at_rule.split_at(split.unwrap_or(at_rule.len()));
                match keyword.to_ascii_lowercase().as_str() {
                    "media" if media::matches(condition) => self.rules(block, layer, parent),
                    "supports" if supports::matches(condition) => self.rules(block, layer, parent),
                    "layer" if parent.is_none() => {
                        if let Some(layer) = self.sheet.layers.declare(layer, condition.trim()) {
                            self.rules(block, Some(layer), None);
                        }
                    }
                    "container" => {
                        if let Some(query) = ContainerQuery::parse(condition) {
                            self.containers.push(query);
                            self.rules(block, layer, parent);
                            self.containers.pop();
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match parent {
                None => {
                    self.rules(block, layer, Some(prelude));
                }
                Some(parent) => {
                    let nested: Vec<String> = split_top_level(prelude, ',')
                        .into_iter()
                        .map(|selector| nest(selector.trim(), parent))
                        .collect();
                    self.rules(block, layer, Some(&nested.join(", ")));
                }
            }
        }
        self.style_rule(parent, &declarations, layer);
    }

    /// An at-rule without a block: `@import` and `@layer a, b;`.
    fn statement(&mut self, at_rule: &str, top_level: bool, layer: Option<usize>) {
        // CSS Cascade §6.1: @import must precede all other rules.
        if top_level
            && self.sheet.rules.is_empty()
            && let Some(url) = import_url(at_rule)
        {
            self.sheet.imports.push(url);
        }
        if let Some(names) = keyword_rest(at_rule, "layer") {
            for name in names.split(',').filter(|name| !name.trim().is_empty()) {
                self.sheet.layers.declare(layer, name.trim());
            }
        }
    }

    fn style_rule(&mut self, selectors: Option<&str>, declarations: &str, layer: Option<usize>) {
        let Some(selectors) = selectors else { return };
        let declarations = parse_declarations(declarations);
        if declarations.is_empty() {
            return;
        }
        // Selectors §3.1: one invalid selector invalidates the whole rule.
        let selectors: Option<Vec<Selector>> =
            split_top_level(selectors, ',').into_iter().map(Selector::parse).collect();
        if let Some(selectors) = selectors.filter(|selectors| !selectors.is_empty()) {
            let container = self.containers.clone();
            self.sheet.rules.push(Rule { selectors, declarations, layer, container });
        }
    }
}

/// CSS Nesting §3: a nested selector, written out. `&` stands for what the
/// parent rule selects, and a selector without it is relative to that.
fn nest(selector: &str, parent: &str) -> String {
    let parent = format!(":is({parent})");
    let mut output = String::new();
    let mut found = false;
    let mut quote: Option<char> = None;
    for c in selector.chars() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '&') => {
                found = true;
                output.push_str(&parent);
                continue;
            }
            _ => {}
        }
        output.push(c);
    }
    if found { output } else { format!("{parent} {selector}") }
}

/// What follows `keyword` at the start of an at-rule's prelude, if it starts with it.
fn keyword_rest<'a>(at_rule: &'a str, keyword: &str) -> Option<&'a str> {
    let start = at_rule.get(..keyword.len())?;
    let rest = &at_rule[keyword.len()..];
    (start.eq_ignore_ascii_case(keyword) && !rest.starts_with(|c: char| c.is_alphanumeric()))
        .then_some(rest)
}

fn import_url(at_rule: &str) -> Option<String> {
    let rest = keyword_rest(at_rule, "import")?.trim();
    let (target, condition) = match rest.strip_prefix("url(") {
        Some(inner) => inner.split_once(')')?,
        None => {
            let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
            let end = rest[1..].find(quote)? + 1;
            (&rest[..=end], &rest[end + 1..])
        }
    };
    media::matches(condition).then(|| target.trim().trim_matches(['"', '\'']).to_owned())
}

/// Finds the first position where `stop(char, nesting depth)` holds, skipping
/// quoted strings and tracking `()`, `[]` and `{}` nesting.
fn scan(text: &str, stop: impl Fn(char, usize) -> bool) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, _) => {
                if stop(c, depth) {
                    return Some(index);
                }
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
        }
    }
    None
}

/// CSS Syntax §5.4.1. Keep the original rule boundaries for CSSOM indices,
/// including groups whose nested rules the cascade flattens.
pub(crate) fn rule_texts(source: &str) -> Vec<String> {
    let (source, _) = strip_comments(source);
    let mut rest = source.trim();
    let mut rules = Vec::new();
    while let Some(end) =
        scan(rest, |c, depth| (depth == 1 && c == '}') || (depth == 0 && c == ';'))
    {
        let rule = &rest[..=end];
        if rule.starts_with('@') || (rule.ends_with('}') && rule.find('{').is_some_and(|i| i > 0)) {
            rules.push(rule.to_owned());
        }
        rest = rest[end + 1..].trim_start();
    }
    rules
}

/// Splits at `separator` outside of strings and brackets.
pub(crate) fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(index) = scan(rest, |c, depth| depth == 0 && c == separator) {
        parts.push(&rest[..index]);
        rest = &rest[index + separator.len_utf8()..];
    }
    parts.push(rest);
    parts
}
