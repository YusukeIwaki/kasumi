//! Media queries (Media Queries Level 4), evaluated against kasumi's fixed
//! environment: a 1280x1024 screen at 1 dppx, light scheme, no hover.

const WIDTH: f32 = 1280.0;
const HEIGHT: f32 = 1024.0;

/// Whether a media query list matches. An empty list matches.
pub(crate) fn matches(list: &str) -> bool {
    let list = list.trim();
    list.is_empty() || list.split(',').any(query)
}

fn query(query: &str) -> bool {
    let lower = query.trim().to_ascii_lowercase();
    let (negated, rest) = match lower.strip_prefix("not ") {
        Some(rest) => (true, rest),
        None => (false, lower.strip_prefix("only ").unwrap_or(&lower)),
    };
    let result = rest.split(" and ").map(str::trim).all(|part| match part.strip_prefix('(') {
        Some(feature) => feature.strip_suffix(')').is_some_and(self::feature),
        None => part == "all" || part == "screen",
    });
    result != negated
}

fn feature(feature: &str) -> bool {
    let (name, value) = match feature.split_once(':') {
        Some((name, value)) => (name.trim(), value.trim()),
        None => (feature.trim(), ""),
    };
    match name {
        "min-width" => length(value).is_some_and(|px| WIDTH >= px),
        "max-width" => length(value).is_some_and(|px| WIDTH <= px),
        "min-height" => length(value).is_some_and(|px| HEIGHT >= px),
        "max-height" => length(value).is_some_and(|px| HEIGHT <= px),
        "orientation" => value == "landscape",
        "prefers-color-scheme" => value == "light",
        "prefers-reduced-motion" => value == "no-preference",
        "hover" | "any-hover" => value == "none",
        "pointer" | "any-pointer" => value == "none",
        "color" | "width" | "height" if value.is_empty() => true,
        // Unknown features do not match (Media Queries §3.2).
        _ => false,
    }
}

fn length(value: &str) -> Option<f32> {
    let split = value.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(value.len());
    let number: f32 = value[..split].parse().ok()?;
    match &value[split..] {
        "px" => Some(number),
        "em" | "rem" => Some(number * 16.0),
        "" if number == 0.0 => Some(0.0),
        _ => None,
    }
}
