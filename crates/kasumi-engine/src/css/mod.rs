//! CSS parsing: style sheets, declarations, selectors and media queries.
//! Property values stay as text; `style` interprets the ones it knows.

mod media;
mod selector;

pub(crate) use selector::Selector;

pub(crate) struct Declaration {
    /// Lowercase property name.
    pub name: String,
    pub value: String,
    pub important: bool,
}

pub(crate) struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}

#[derive(Default)]
pub(crate) struct Stylesheet {
    /// URLs of `@import` rules, in order. Their rules come before `rules`.
    pub imports: Vec<String>,
    pub rules: Vec<Rule>,
}

pub(crate) use media::matches as media_matches;

pub(crate) fn parse_stylesheet(source: &str) -> Stylesheet {
    let source = strip_comments(source);
    let mut sheet = Stylesheet::default();
    parse_rules(&source, true, &mut sheet);
    sheet
}

/// Parses the contents of a `style` attribute or a declaration block.
pub(crate) fn parse_declarations(source: &str) -> Vec<Declaration> {
    split_top_level(source, ';')
        .into_iter()
        .filter_map(|declaration| {
            let (name, value) = declaration.split_once(':')?;
            let name = name.trim().to_ascii_lowercase();
            let mut value = value.trim();
            // CSS Cascade §6.4.2: "!" then optional white space then "important".
            let mut important = false;
            if let Some(bang) = value.rfind('!')
                && value[bang + 1..].trim().eq_ignore_ascii_case("important")
            {
                important = true;
                value = value[..bang].trim_end();
            }
            let valid_name =
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            (valid_name && !value.is_empty()).then(|| Declaration {
                name,
                value: value.to_owned(),
                important,
            })
        })
        .collect()
}

/// CSS Syntax §4.3.2: comments are white space.
fn strip_comments(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("/*") {
        output.push_str(&rest[..start]);
        output.push(' ');
        rest = rest[start + 2..].find("*/").map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    output.push_str(rest);
    output
}

/// CSS Syntax §5.4.1 Consume a list of rules.
fn parse_rules(source: &str, top_level: bool, sheet: &mut Stylesheet) {
    let mut rest = source.trim_start();
    while !rest.is_empty() {
        // The prelude ends at the block, or at ";" for statement at-rules.
        let prelude_end =
            scan(rest, |c, depth| depth == 0 && (c == '{' || (c == ';' && rest.starts_with('@'))));
        let Some(prelude_end) = prelude_end else {
            break;
        };
        let prelude = rest[..prelude_end].trim();
        if rest[prelude_end..].starts_with(';') {
            // CSS Cascade §6.1: @import must precede all other rules.
            if top_level
                && sheet.rules.is_empty()
                && let Some(url) = import_url(prelude)
            {
                sheet.imports.push(url);
            }
            rest = rest[prelude_end + 1..].trim_start();
            continue;
        }
        let body = &rest[prelude_end + 1..];
        // An unclosed block extends to the end of the style sheet.
        let block_end = scan(body, |c, depth| depth == 0 && c == '}').unwrap_or(body.len());
        let block = &body[..block_end];
        rest = body.get(block_end + 1..).unwrap_or("").trim_start();

        if let Some(at_rule) = prelude.strip_prefix('@') {
            let (keyword, condition) =
                at_rule.split_once(char::is_whitespace).unwrap_or((at_rule, ""));
            if keyword.eq_ignore_ascii_case("media") && media::matches(condition) {
                parse_rules(block, false, sheet);
            }
            continue;
        }
        // Selectors §3.1: one invalid selector invalidates the whole rule.
        let selectors: Option<Vec<Selector>> =
            split_top_level(prelude, ',').into_iter().map(Selector::parse).collect();
        if let Some(selectors) = selectors.filter(|selectors| !selectors.is_empty()) {
            sheet.rules.push(Rule { selectors, declarations: parse_declarations(block) });
        }
    }
}

fn import_url(prelude: &str) -> Option<String> {
    let rest = prelude.strip_prefix('@')?;
    let rest = rest
        .get(..6)
        .filter(|keyword| keyword.eq_ignore_ascii_case("import"))
        .map(|_| rest[6..].trim())?;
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

/// Splits at `separator` outside of strings and brackets.
pub(super) fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(index) = scan(rest, |c, depth| depth == 0 && c == separator) {
        parts.push(&rest[..index]);
        rest = &rest[index + separator.len_utf8()..];
    }
    parts.push(rest);
    parts
}
