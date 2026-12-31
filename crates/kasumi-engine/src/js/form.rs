//! Form submission (HTML §4.10.21): what a form sends, and where to.

use super::{Page, text_content};
use crate::dom::{Document, Element, NodeId};
use crate::net::url::{self, Url};

/// The body of a POST request and the type it is in.
#[derive(Clone)]
pub(crate) struct Post {
    pub content_type: String,
    pub body: Vec<u8>,
}

/// Where a form's submission navigates to, and what it sends there.
pub(crate) struct Submission {
    pub url: Url,
    /// `None`: a GET request, with the form's data in the URL.
    pub post: Option<Post>,
    /// The document that comes takes the place of this one in the history.
    pub replace: bool,
    /// The user set it off, with the mouse or the keyboard.
    pub user: bool,
}

/// HTML §4.10.21.3 "form submission algorithm", from the point where the
/// submit event has not been cancelled. `None`: the form goes nowhere
/// (`method="dialog"`, or an action that cannot be fetched).
///
/// Not implemented: validation of the controls before submitting, `target`
/// (the form's own context is navigated), files, and the coordinates of a
/// click on an image button (sent as 0).
pub(crate) fn submit(page: &Page, form: NodeId, submitter: Option<NodeId>) -> Option<Submission> {
    let document = &page.document;
    let form_element = document.element(form)?;
    let submitter_element = submitter.and_then(|node| document.element(node));
    // The submitter's form* attributes win over the form's.
    let setting = |own: &str, on_form: &str| {
        submitter_element
            .and_then(|submitter| submitter.attribute(own))
            .or_else(|| form_element.attribute(on_form))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
    };
    let action = submitter_element
        .and_then(|submitter| submitter.attribute("formaction"))
        .or_else(|| form_element.attribute("action"))
        .unwrap_or_default();
    let method = setting("formmethod", "method");
    if method == "dialog" {
        return None;
    }
    // An empty action is the document's own URL.
    let action = match action.trim() {
        "" => page.url.clone()?,
        action => url::parse_fetchable(action, page.url.as_ref()).ok()?,
    };

    let entries = normalized(entry_list(document, form, submitter));
    if method != "post" {
        // "Mutate action URL": the data replaces the query.
        return Some(Submission {
            url: action.with_query(&urlencoded(&entries)),
            post: None,
            replace: false,
            user: page.user_active,
        });
    }
    let enctype = setting("formenctype", "enctype");
    let post = if enctype == "multipart/form-data" {
        let boundary = boundary();
        Post {
            content_type: format!("multipart/form-data; boundary={boundary}"),
            body: multipart(&entries, &boundary).into_bytes(),
        }
    } else {
        // As Chromium does it, which is not what the standard says: the
        // button's formenctype decides the Content-Type, but the body is
        // only in the text/plain form when the form's own enctype asks for
        // that too. Otherwise it is urlencoded, whatever the header says.
        let own = form_element.attribute("enctype").unwrap_or_default().trim().to_ascii_lowercase();
        let body = match (own.as_str(), enctype.as_str()) {
            ("text/plain", "text/plain") => {
                entries.iter().map(|(name, value)| format!("{name}={value}\r\n")).collect()
            }
            _ => urlencoded(&entries),
        };
        let content_type = match enctype.as_str() {
            "text/plain" => "text/plain",
            _ => "application/x-www-form-urlencoded",
        };
        Post { content_type: content_type.into(), body: body.into_bytes() }
    };
    Some(Submission { url: action, post: Some(post), replace: false, user: page.user_active })
}

/// HTML §4.10.21.4 "constructing the entry list": the names and values of
/// the form's controls that take part, in tree order.
pub(crate) fn entry_list(
    document: &Document,
    form: NodeId,
    submitter: Option<NodeId>,
) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for node in document.descendants(form) {
        let Some(element) = document.element(node) else { continue };
        if !matches!(element.name.as_str(), "button" | "input" | "select" | "textarea")
            || is_disabled(document, node)
            || has_ancestor(document, node, "datalist")
        {
            continue;
        }
        let kind = match element.name.as_str() {
            "input" => element.attribute("type").unwrap_or("text").to_ascii_lowercase(),
            "button" => element.attribute("type").unwrap_or("submit").to_ascii_lowercase(),
            other => other.to_owned(),
        };
        let is_button = element.name == "button"
            || matches!(kind.as_str(), "submit" | "image" | "button" | "reset");
        // Of the buttons, only the one that submitted the form takes part.
        if is_button && (Some(node) != submitter || !matches!(kind.as_str(), "submit" | "image")) {
            continue;
        }
        if matches!(kind.as_str(), "checkbox" | "radio") && !element.is_checked() {
            continue;
        }
        let name = element.attribute("name").unwrap_or_default();
        if kind == "image" && element.name == "input" {
            let prefix = if name.is_empty() { String::new() } else { format!("{name}.") };
            entries.push((format!("{prefix}x"), "0".to_owned()));
            entries.push((format!("{prefix}y"), "0".to_owned()));
            continue;
        }
        if name.is_empty() {
            continue;
        }
        match kind.as_str() {
            "select" => {
                for option in selected_options(document, node, element) {
                    entries.push((name.to_owned(), option_value(document, option)));
                }
            }
            "checkbox" | "radio" => {
                entries
                    .push((name.to_owned(), element.attribute("value").unwrap_or("on").to_owned()));
            }
            // No files can be chosen: the control is sent empty.
            "file" => entries.push((name.to_owned(), String::new())),
            "textarea" => {
                let value = element.value.clone().unwrap_or_else(|| text_content(document, node));
                entries.push((name.to_owned(), value));
            }
            "hidden" if name.eq_ignore_ascii_case("_charset_") => {
                entries.push((name.to_owned(), "UTF-8".to_owned()));
            }
            _ => entries.push((name.to_owned(), element.current_value().unwrap_or("").to_owned())),
        }
    }
    entries
}

/// The entries as a form sends them: newlines in names and values go as CRLF.
fn normalized(entries: Vec<(String, String)>) -> Vec<(String, String)> {
    let crlf = |text: String| text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
    entries.into_iter().map(|(name, value)| (crlf(name), crlf(value))).collect()
}

/// HTML §4.10.19.5: disabled itself, or inside a disabled fieldset other
/// than in its first legend.
fn is_disabled(document: &Document, node: NodeId) -> bool {
    if document.element(node).is_some_and(|element| element.attribute("disabled").is_some()) {
        return true;
    }
    let mut below = node;
    while let Some(parent) = document.parent_element(below) {
        let disabled_fieldset = document
            .element(parent)
            .is_some_and(|e| e.name == "fieldset" && e.attribute("disabled").is_some());
        if disabled_fieldset {
            let first_legend = document
                .node(parent)
                .children
                .iter()
                .copied()
                .find(|child| document.is_element(*child, "legend"));
            if first_legend != Some(below) {
                return true;
            }
        }
        below = parent;
    }
    false
}

fn has_ancestor(document: &Document, node: NodeId, name: &str) -> bool {
    let mut current = document.parent_element(node);
    while let Some(ancestor) = current {
        if document.is_element(ancestor, name) {
            return true;
        }
        current = document.parent_element(ancestor);
    }
    false
}

/// The options of a select that are sent: every selected one of a
/// `multiple` select, else the one it shows.
fn selected_options(document: &Document, select: NodeId, element: &Element) -> Vec<NodeId> {
    let options: Vec<NodeId> = document
        .descendants(select)
        .into_iter()
        .filter(|node| document.is_element(*node, "option"))
        .collect();
    let has = |option: NodeId, name: &str| {
        document.element(option).is_some_and(|option| option.attribute(name).is_some())
    };
    let selected =
        |option: &NodeId| document.element(*option).is_some_and(|option| option.is_selected());
    let chosen: Vec<NodeId> = if element.attribute("multiple").is_some() {
        options.iter().copied().filter(selected).collect()
    } else {
        // One at most: the last of them, as for a drop-down.
        let all = document.selected_options(select);
        all.last().copied().into_iter().collect()
    };
    chosen.into_iter().filter(|option| !has(*option, "disabled")).collect()
}

/// HTML §4.10.10: the `value` attribute, else the option's text with its
/// whitespace collapsed.
fn option_value(document: &Document, option: NodeId) -> String {
    match document.element(option).and_then(|element| element.attribute("value")) {
        Some(value) => value.to_owned(),
        None => {
            text_content(document, option).split_ascii_whitespace().collect::<Vec<_>>().join(" ")
        }
    }
}

/// URL §5.2 "application/x-www-form-urlencoded serializing".
fn urlencoded(entries: &[(String, String)]) -> String {
    let encode = |text: &str| {
        let mut encoded = String::new();
        for byte in text.bytes() {
            match byte {
                b'*' | b'-' | b'.' | b'_' => encoded.push(byte as char),
                byte if byte.is_ascii_alphanumeric() => encoded.push(byte as char),
                b' ' => encoded.push('+'),
                byte => encoded.push_str(&format!("%{byte:02X}")),
            }
        }
        encoded
    };
    let pairs: Vec<String> =
        entries.iter().map(|(name, value)| format!("{}={}", encode(name), encode(value))).collect();
    pairs.join("&")
}

/// A boundary for a multipart body, in the shape Chromium's have.
fn boundary() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanoseconds =
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_nanos() as u64);
    // Not a secret: it only has to be unlikely to occur in the data.
    let mixed = nanoseconds
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(COUNTER.fetch_add(1, Ordering::Relaxed));
    format!("----kasumiFormBoundary{mixed:016x}")
}

/// HTML §4.10.21.8 "multipart/form-data encoding algorithm".
fn multipart(entries: &[(String, String)], boundary: &str) -> String {
    let mut body = String::new();
    for (name, value) in entries {
        let name = name.replace('\n', "%0A").replace('\r', "%0D").replace('"', "%22");
        body.push_str(&format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        ));
    }
    body.push_str(&format!("--{boundary}--\r\n"));
    body
}
