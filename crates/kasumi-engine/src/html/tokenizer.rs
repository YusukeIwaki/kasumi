//! Tokenization (HTML Standard §13.2.5), written as a scanner rather than the
//! spec's character-level state machine. The tokens for well-formed markup are
//! the same; error recovery is approximated.

pub(crate) enum Token {
    Doctype,
    StartTag {
        name: String,
        attributes: Vec<(String, String)>,
    },
    EndTag {
        name: String,
    },
    Text(String),
    Comment(String),
}

pub(crate) struct Tokenizer {
    input: Vec<char>,
    position: usize,
    /// Set after a start tag whose content is not markup (§13.2.5.2 RCDATA,
    /// §13.2.5.3 RAWTEXT, §13.2.5.4 script data): the tag name, and whether
    /// character references are decoded.
    raw_text: Option<(String, bool)>,
}

const WHITESPACE: [char; 5] = ['\t', '\n', '\u{c}', '\r', ' '];

impl Tokenizer {
    pub fn new(source: &str) -> Self {
        // §13.2.3.5: newlines are normalized before tokenization.
        let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
        Tokenizer {
            input: normalized.chars().collect(),
            position: 0,
            raw_text: None,
        }
    }

    fn peek(&self, offset: usize) -> Option<char> {
        self.input.get(self.position + offset).copied()
    }

    fn starts_with_ignore_case(&self, text: &str) -> bool {
        text.chars().enumerate().all(|(i, expected)| {
            self.peek(i)
                .is_some_and(|c| c.eq_ignore_ascii_case(&expected))
        })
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
        Some(Token::Text(if decode {
            decode_character_references(&text)
        } else {
            text
        }))
    }

    fn tag(&mut self) -> Token {
        let closing = self.peek(1) == Some('/');
        self.position += if closing { 2 } else { 1 };
        let name = self
            .take_while(|c| !WHITESPACE.contains(&c) && c != '/' && c != '>')
            .to_ascii_lowercase();

        let mut attributes: Vec<(String, String)> = Vec::new();
        loop {
            self.take_while(|c| WHITESPACE.contains(&c) || c == '/');
            match self.peek(0) {
                None => break,
                Some('>') => {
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
                attributes.push((key, decode_character_references(&value)));
            }
        }

        if closing {
            return Token::EndTag { name };
        }
        self.raw_text = match name.as_str() {
            "title" | "textarea" => Some((name.clone(), true)),
            "style" | "script" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" => {
                Some((name.clone(), false))
            }
            _ => None,
        };
        Token::StartTag { name, attributes }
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
            return Some(Token::Text(decode_character_references(&text)));
        }
        match self.peek(1) {
            // §13.2.5.6 Tag open state, §13.2.5.7 End tag open state
            Some(c) if c.is_ascii_alphabetic() => Some(self.tag()),
            Some('/') if self.peek(2).is_some_and(|c| c.is_ascii_alphabetic()) => Some(self.tag()),
            Some('!') if self.starts_with_ignore_case("<!--") => {
                self.position += 4;
                Some(Token::Comment(self.take_past("-->")))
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

/// §13.2.5.72 Character reference state, for numeric references and the most
/// common named ones. Unknown references are left as written.
fn decode_character_references(text: &str) -> String {
    const NAMED: [(&str, char); 16] = [
        ("amp", '&'),
        ("lt", '<'),
        ("gt", '>'),
        ("quot", '"'),
        ("apos", '\''),
        ("nbsp", '\u{a0}'),
        ("copy", '©'),
        ("reg", '®'),
        ("hellip", '…'),
        ("mdash", '—'),
        ("ndash", '–'),
        ("laquo", '«'),
        ("raquo", '»'),
        ("middot", '·'),
        ("yen", '¥'),
        ("times", '×'),
    ];

    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        output.push_str(&rest[..start]);
        rest = &rest[start..];
        let reference = rest[1..]
            .find(';')
            .filter(|end| *end <= 32)
            .map(|end| &rest[1..=end]);
        let decoded = reference.and_then(|reference| {
            if let Some(digits) = reference.strip_prefix('#') {
                let code = match digits.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => digits.parse().ok()?,
                };
                // §13.2.5.80: null, surrogates and out-of-range become U+FFFD.
                Some(
                    char::from_u32(code)
                        .filter(|c| *c != '\0')
                        .unwrap_or('\u{fffd}'),
                )
            } else {
                NAMED
                    .iter()
                    .find(|(name, _)| *name == reference)
                    .map(|(_, c)| *c)
            }
        });
        match (decoded, reference) {
            (Some(c), Some(reference)) => {
                output.push(c);
                rest = &rest[reference.len() + 2..];
            }
            _ => {
                output.push('&');
                rest = &rest[1..];
            }
        }
    }
    output.push_str(rest);
    output
}
