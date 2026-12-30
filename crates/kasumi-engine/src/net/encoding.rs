//! Character encodings of fetched text.
//!
//! Only UTF-8 is decoded. What a resource declares is still determined the way
//! browsers do it, so that a page in another encoding is reported instead of
//! silently turning into mojibake. Determining and decoding are kept apart so
//! that conversion tables can be added later for the encodings that need them.

/// The encoding a resource declares, and where.
#[derive(Debug, PartialEq)]
pub(crate) struct Declared {
    /// The label as written, lowercased: `shift_jis`, `utf-16le`.
    pub label: String,
    /// `a byte order mark`, `the Content-Type header`, `a meta element`.
    pub source: &'static str,
}

/// Whether `label` names UTF-8 (Encoding Standard §4.2 "names and labels").
fn is_utf8(label: &str) -> bool {
    matches!(
        label,
        "utf-8"
            | "utf8"
            | "unicode-1-1-utf-8"
            | "unicode11utf8"
            | "unicode20utf8"
            | "x-unicode20utf8"
    )
}

/// The encoding declared for a document (HTML §13.2.3.2 "determining the
/// character encoding"), or `None` if it declares none. A byte order mark wins
/// over the transport layer, which wins over a `meta` element.
pub(crate) fn declared_by_document(content_type: Option<&str>, body: &[u8]) -> Option<Declared> {
    byte_order_mark(body)
        .or_else(|| declared_by_content_type(content_type))
        .or_else(|| prescan(body).map(|label| Declared { label, source: "a meta element" }))
}

/// The encoding declared for a script or a style sheet: `@charset` and the
/// encoding of the document that refers to it are not looked at.
pub(crate) fn declared_by_resource(content_type: Option<&str>, body: &[u8]) -> Option<Declared> {
    byte_order_mark(body).or_else(|| declared_by_content_type(content_type))
}

fn byte_order_mark(body: &[u8]) -> Option<Declared> {
    let label = match body {
        [0xEF, 0xBB, 0xBF, ..] => "utf-8",
        [0xFE, 0xFF, ..] => "utf-16be",
        [0xFF, 0xFE, ..] => "utf-16le",
        _ => return None,
    };
    Some(Declared { label: label.to_owned(), source: "a byte order mark" })
}

/// The `charset` parameter of a Content-Type header value.
fn declared_by_content_type(content_type: Option<&str>) -> Option<Declared> {
    let label = content_type?.split(';').skip(1).find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        name.trim().eq_ignore_ascii_case("charset").then(|| {
            let value = value.trim();
            let value = value.strip_prefix('"').map_or(value, |rest| rest.trim_end_matches('"'));
            value.to_ascii_lowercase()
        })
    })?;
    (!label.is_empty()).then_some(Declared { label, source: "the Content-Type header" })
}

/// Decodes `body` as UTF-8 without its byte order mark; bytes that are not
/// UTF-8 become U+FFFD. Also returns a warning if `declared` is an encoding
/// that is not UTF-8, because the text is then most likely garbled.
pub(crate) fn decode(body: &[u8], declared: Option<&Declared>) -> (String, Option<String>) {
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    let warning = declared.filter(|declared| !is_utf8(&declared.label)).map(|declared| {
        format!(
            "{} declares the encoding {}, which is not supported: read as UTF-8",
            declared.source, declared.label
        )
    });
    (String::from_utf8_lossy(body).into_owned(), warning)
}

/// HTML §13.2.3.2 "prescan a byte stream to determine its encoding", over the
/// first 1024 bytes.
fn prescan(body: &[u8]) -> Option<String> {
    let bytes = &body[..body.len().min(1024)];
    let mut position = 0;
    while position < bytes.len() {
        let rest = &bytes[position..];
        if rest.starts_with(b"<!--") {
            // The two dashes of "-->" may be the ones of "<!--".
            let end = find(&rest[2..], b"-->")?;
            position += 2 + end + 3;
        } else if is_meta_start(rest) {
            position += 5;
            if let Some(label) = meta(bytes, &mut position) {
                return Some(label);
            }
        } else if is_tag_start(rest) {
            position += rest.iter().position(|&b| is_space(b) || b == b'>')?;
            while get_attribute(bytes, &mut position).is_some() {}
        } else if rest.starts_with(b"<!") || rest.starts_with(b"</") || rest.starts_with(b"<?") {
            position += rest.iter().position(|&b| b == b'>')? + 1;
        } else {
            position += 1;
        }
    }
    None
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

/// `<meta` followed by a space or a slash.
fn is_meta_start(rest: &[u8]) -> bool {
    rest.len() > 5
        && rest[..5].eq_ignore_ascii_case(b"<meta")
        && (is_space(rest[5]) || rest[5] == b'/')
}

/// `<` or `</` followed by a letter.
fn is_tag_start(rest: &[u8]) -> bool {
    match rest {
        [b'<', b'/', letter, ..] | [b'<', letter, ..] => letter.is_ascii_alphabetic(),
        _ => false,
    }
}

/// The encoding a `meta` element declares, with `position` after `<meta`.
fn meta(bytes: &[u8], position: &mut usize) -> Option<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut got_pragma = false;
    // Whether the charset came from `content`, which counts only with the pragma.
    let mut need_pragma = None;
    let mut charset = None;
    while let Some((name, value)) = get_attribute(bytes, position) {
        if seen.contains(&name) {
            continue;
        }
        match name.as_str() {
            "http-equiv" => got_pragma |= value == "content-type",
            "content" => {
                if charset.is_none()
                    && let Some(label) = charset_from_content(&value)
                {
                    charset = Some(label);
                    need_pragma = Some(true);
                }
            }
            "charset" => {
                charset = Some(value.trim_matches(|c: char| c <= ' ').to_owned());
                need_pragma = Some(false);
            }
            _ => {}
        }
        seen.push(name);
    }
    let charset = charset?;
    if need_pragma? && !got_pragma {
        return None;
    }
    // A document that can be prescanned as ASCII is not UTF-16.
    Some(if charset.starts_with("utf-16") { "utf-8".to_owned() } else { charset })
}

/// HTML §13.2.3.2 "get an attribute": the next attribute of the tag at
/// `position`, with name and value lowercased, or `None` at the end of the tag.
fn get_attribute(bytes: &[u8], position: &mut usize) -> Option<(String, String)> {
    let at = |position: usize| bytes.get(position).copied();
    while at(*position).is_some_and(|b| is_space(b) || b == b'/') {
        *position += 1;
    }
    if at(*position)? == b'>' {
        *position += 1;
        return None;
    }
    let mut name = String::new();
    let mut value = String::new();
    let mut has_value = false;
    loop {
        let byte = at(*position)?;
        if byte == b'=' && !name.is_empty() {
            *position += 1;
            has_value = true;
            break;
        }
        if is_space(byte) {
            while at(*position).is_some_and(is_space) {
                *position += 1;
            }
            if at(*position)? == b'=' {
                *position += 1;
                has_value = true;
            }
            break;
        }
        if byte == b'/' || byte == b'>' {
            break;
        }
        name.push(byte.to_ascii_lowercase() as char);
        *position += 1;
    }
    if !has_value {
        return Some((name, value));
    }
    while at(*position).is_some_and(is_space) {
        *position += 1;
    }
    match at(*position)? {
        quote @ (b'"' | b'\'') => loop {
            *position += 1;
            let byte = at(*position)?;
            if byte == quote {
                *position += 1;
                return Some((name, value));
            }
            value.push(byte.to_ascii_lowercase() as char);
        },
        b'>' => return Some((name, value)),
        _ => {}
    }
    loop {
        let byte = at(*position)?;
        if is_space(byte) || byte == b'>' {
            return Some((name, value));
        }
        value.push(byte.to_ascii_lowercase() as char);
        *position += 1;
    }
}

/// HTML §2.6.5 "extracting character encodings from meta elements".
fn charset_from_content(content: &str) -> Option<String> {
    let mut rest = content;
    loop {
        rest = &rest[rest.find("charset")? + "charset".len()..];
        let after = rest.trim_start_matches(|c: char| c <= ' ');
        let Some(value) = after.strip_prefix('=') else { continue };
        let value = value.trim_start_matches(|c: char| c <= ' ');
        let label = match value.chars().next()? {
            quote @ ('"' | '\'') => {
                let inner = &value[1..];
                &inner[..inner.find(quote)?]
            }
            _ => value.split(|c: char| c <= ' ' || c == ';').next()?,
        };
        return (!label.is_empty()).then(|| label.to_owned());
    }
}
