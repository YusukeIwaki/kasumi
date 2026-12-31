//! Tokenization (HTML Standard §13.2.5), written as a scanner rather than the
//! spec's character-level state machine. The tokens for well-formed markup are
//! the same; error recovery is approximated.

use super::named_references::{LEGACY, NAMED};

pub(crate) enum Token {
    Doctype,
    StartTag { name: String, attributes: Vec<(String, String)>, self_closing: bool },
    EndTag { name: String },
    Text(String),
    Comment(String),
}

pub(crate) struct Tokenizer {
    input: Vec<char>,
    position: usize,
    line: i32,
    counted_until: usize,
    /// Set after a start tag whose content is not markup (§13.2.5.2 RCDATA,
    /// §13.2.5.3 RAWTEXT, §13.2.5.4 script data): the tag name, and whether
    /// character references are decoded.
    raw_text: Option<(String, bool)>,
    /// Set by the tree builder while the current node is an SVG or MathML
    /// element: `style`, `script` and `title` are then ordinary elements, and
    /// CDATA sections are text (§13.2.5.42 Markup declaration open state).
    pub foreign: bool,
}

const WHITESPACE: [char; 5] = ['\t', '\n', '\u{c}', '\r', ' '];

impl Tokenizer {
    pub fn new(source: &str) -> Self {
        // §13.2.3.5: newlines are normalized before tokenization.
        let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
        Tokenizer {
            input: normalized.chars().collect(),
            position: 0,
            line: 1,
            counted_until: 0,
            raw_text: None,
            foreign: false,
        }
    }

    /// Puts `text` into the input where the tokenizer is: what
    /// `document.write` does while the document is parsed (HTML §8.4.3).
    pub fn insert(&mut self, text: &str) {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        self.input.splice(self.position..self.position, normalized.chars());
    }

    /// Count normalized newlines only when a script needs a source location.
    pub fn line(&mut self) -> i32 {
        for &c in &self.input[self.counted_until..self.position] {
            if c == '\n' {
                self.line += 1;
            }
        }
        self.counted_until = self.position;
        self.line
    }

    fn peek(&self, offset: usize) -> Option<char> {
        self.input.get(self.position + offset).copied()
    }

    fn starts_with_ignore_case(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(i, expected)| self.peek(i).is_some_and(|c| c.eq_ignore_ascii_case(&expected)))
    }

    fn starts_with(&self, text: &str) -> bool {
        text.chars().enumerate().all(|(i, expected)| self.peek(i) == Some(expected))
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> String {
        let start = self.position;
        while self.peek(0).is_some_and(&keep) {
            self.position += 1;
        }
        self.input[start..self.position].iter().collect()
    }

    /// Consumes up to and including `end` (or to the end of input) and returns
    /// what came before `end`.
    fn take_past(&mut self, end: &str) -> String {
        let start = self.position;
        while self.position < self.input.len() && !self.starts_with_ignore_case(end) {
            self.position += 1;
        }
        let taken = self.input[start..self.position].iter().collect();
        self.position = (self.position + end.len()).min(self.input.len());
        taken
    }

    fn raw_text(&mut self, tag: &str, decode: bool) -> Option<Token> {
        let start = self.position;
        let end_tag = format!("</{tag}");
        while self.position < self.input.len() {
            let closes = self.starts_with_ignore_case(&end_tag)
                && self
                    .peek(end_tag.len())
                    .is_none_or(|c| WHITESPACE.contains(&c) || c == '/' || c == '>');
            if closes {
                break;
            }
            self.position += 1;
        }
        let text: String = self.input[start..self.position].iter().collect();
        if text.is_empty() {
            return None;
        }
        Some(Token::Text(if decode { decode_character_references(&text, false) } else { text }))
    }

    fn tag(&mut self) -> Token {
        let closing = self.peek(1) == Some('/');
        self.position += if closing { 2 } else { 1 };
        let name = self
            .take_while(|c| !WHITESPACE.contains(&c) && c != '/' && c != '>')
            .to_ascii_lowercase();

        let mut attributes: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            let skipped = self.take_while(|c| WHITESPACE.contains(&c) || c == '/');
            match self.peek(0) {
                None => break,
                Some('>') => {
                    // §13.2.5.40 Self-closing start tag state
                    self_closing = skipped.ends_with('/');
                    self.position += 1;
                    break;
                }
                Some(_) => {}
            }
            // §13.2.5.33 Attribute name state
            let mut key = String::from(self.input[self.position]).to_ascii_lowercase();
            self.position += 1;
            key.push_str(
                &self
                    .take_while(|c| !WHITESPACE.contains(&c) && !['/', '>', '='].contains(&c))
                    .to_ascii_lowercase(),
            );
            self.take_while(|c| WHITESPACE.contains(&c));
            let mut value = String::new();
            if self.peek(0) == Some('=') {
                self.position += 1;
                self.take_while(|c| WHITESPACE.contains(&c));
                value = match self.peek(0) {
                    Some(quote @ ('"' | '\'')) => {
                        self.position += 1;
                        let value = self.take_while(|c| c != quote);
                        self.position = (self.position + 1).min(self.input.len());
                        value
                    }
                    _ => self.take_while(|c| !WHITESPACE.contains(&c) && c != '>'),
                };
            }
            // §13.2.5.33: a duplicate attribute is dropped.
            if !attributes.iter().any(|(existing, _)| *existing == key) {
                attributes.push((key, decode_character_references(&value, true)));
            }
        }

        if closing {
            return Token::EndTag { name };
        }
        self.raw_text = match name.as_str() {
            _ if self.foreign => None,
            "title" | "textarea" => Some((name.clone(), true)),
            "style" | "script" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" => {
                Some((name.clone(), false))
            }
            _ => None,
        };
        Token::StartTag { name, attributes, self_closing }
    }
}

impl Iterator for Tokenizer {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        if let Some((tag, decode)) = self.raw_text.take()
            && let Some(text) = self.raw_text(&tag, decode)
        {
            return Some(text);
        }
        if self.peek(0)? != '<' {
            // §13.2.5.1 Data state
            let text = self.take_while(|c| c != '<');
            return Some(Token::Text(decode_character_references(&text, false)));
        }
        match self.peek(1) {
            // §13.2.5.6 Tag open state, §13.2.5.7 End tag open state
            Some(c) if c.is_ascii_alphabetic() => Some(self.tag()),
            Some('/') if self.peek(2).is_some_and(|c| c.is_ascii_alphabetic()) => Some(self.tag()),
            Some('!') if self.starts_with_ignore_case("<!--") => {
                self.position += 4;
                Some(Token::Comment(self.take_past("-->")))
            }
            // §13.2.5.69 CDATA section state
            Some('!') if self.foreign && self.starts_with("<![CDATA[") => {
                self.position += 9;
                Some(Token::Text(self.take_past("]]>")))
            }
            Some('!') if self.starts_with_ignore_case("<!doctype") => {
                self.take_past(">");
                Some(Token::Doctype)
            }
            // §13.2.5.41 Bogus comment state
            Some('!' | '?' | '/') => {
                self.position += 2;
                Some(Token::Comment(self.take_past(">")))
            }
            _ => {
                self.position += 1;
                Some(Token::Text("<".into()))
            }
        }
    }
}

/// §13.2.5.72-80 Character references. `in_attribute` applies the rule that a
/// semicolon-less reference followed by `=` or an alphanumeric stays literal.
fn decode_character_references(text: &str, in_attribute: bool) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        output.push_str(&rest[..start]);
        rest = &rest[start + 1..];
        match numeric_reference(rest).or_else(|| named_reference(rest, in_attribute)) {
            Some((decoded, consumed)) => {
                output.push_str(&decoded);
                rest = &rest[consumed..];
            }
            None => output.push('&'),
        }
    }
    output.push_str(rest);
    output
}

/// Parses what follows `&` as `#123;` or `#x1F;`. Returns the text and the bytes consumed.
fn numeric_reference(rest: &str) -> Option<(String, usize)> {
    let body = rest.strip_prefix('#')?;
    let (digits, radix, prefix) = match body.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16, 2),
        None => (body, 10, 1),
    };
    let length = digits.chars().take_while(|c| c.is_digit(radix)).count();
    if length == 0 {
        return None;
    }
    // Saturate: anything this large is out of range anyway.
    let code = u32::from_str_radix(&digits[..length], radix).unwrap_or(u32::MAX);
    let semicolon = usize::from(digits[length..].starts_with(';'));

    // §13.2.5.80 Numeric character reference end state
    const WINDOWS_1252: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    let c = match code {
        0 => '\u{fffd}',
        0x80..=0x9f => WINDOWS_1252[(code - 0x80) as usize],
        _ => char::from_u32(code).unwrap_or('\u{fffd}'),
    };
    Some((c.to_string(), prefix + length + semicolon))
}

/// Parses what follows `&` as a named reference (§13.2.5.73).
fn named_reference(rest: &str, in_attribute: bool) -> Option<(String, usize)> {
    let length = rest.chars().take_while(char::is_ascii_alphanumeric).count();
    let name = &rest[..length];
    if rest[length..].starts_with(';')
        && let Some(found) = NAMED.find(&format!("\u{2}{name}\u{1}")).map(|at| at + name.len() + 2)
    {
        let value = &NAMED[found..];
        return Some((value[..value.find('\u{2}')?].to_owned(), length + 1));
    }
    // The longest legacy name that is a prefix of what was written.
    let (legacy, c) = LEGACY
        .iter()
        .filter(|(legacy, _)| name.starts_with(legacy))
        .max_by_key(|(legacy, _)| legacy.len())?;
    let next = rest[legacy.len()..].chars().next();
    if in_attribute && next.is_some_and(|c| c == '=' || c.is_ascii_alphanumeric()) {
        return None;
    }
    Some((c.to_string(), legacy.len()))
}
