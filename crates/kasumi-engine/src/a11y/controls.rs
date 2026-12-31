//! Form controls whose accessibility subtree Chromium builds from its own
//! shadow tree: the fields of date and time inputs. And constraint validation
//! (HTML §4.10.20.3), for the `invalid` state.

use super::roles::Native;
use super::{AxNode, AxProperty, Builder, Context};
use crate::dom::{Element, NodeId};

/// The type of an input, in lowercase.
pub(super) fn input_type(element: &Element) -> String {
    element.attribute("type").map_or("text".to_owned(), str::to_ascii_lowercase)
}

struct Date {
    year: u32,
    month: u32,
    day: u32,
}

struct Time {
    hour: u32,
    minute: u32,
    /// As written: `None` when the value has no seconds.
    second: Option<u32>,
}

fn number(text: &str, digits: usize) -> Option<u32> {
    (text.len() == digits && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok())?
}

/// HTML §2.3.5.1: a year of four or more digits, greater than zero, and a month.
fn parse_month(text: &str) -> Option<(u32, u32)> {
    let (year, month) = text.split_once('-')?;
    let valid = year.len() >= 4 && year.bytes().all(|b| b.is_ascii_digit());
    let year: u32 = valid.then(|| year.parse().ok())??;
    let month = number(month, 2)?;
    (year > 0 && (1..=12).contains(&month)).then_some((year, month))
}

/// HTML §2.3.5.2 valid date string.
fn parse_date(text: &str) -> Option<Date> {
    let (month, day) = text.rsplit_once('-')?;
    let (year, month) = parse_month(month)?;
    let day = number(day, 2)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (1..=days).contains(&day).then_some(Date { year, month, day })
}

/// HTML §2.3.5.4 valid time string.
fn parse_time(text: &str) -> Option<Time> {
    let mut parts = text.splitn(3, ':');
    let hour = number(parts.next()?, 2)?;
    let minute = number(parts.next()?, 2)?;
    let second = match parts.next() {
        Some(second) => {
            let (whole, fraction) = second.split_once('.').unwrap_or((second, "0"));
            let valid =
                (1..=3).contains(&fraction.len()) && number(fraction, fraction.len()).is_some();
            Some(valid.then(|| number(whole, 2))??)
        }
        None => None,
    };
    (hour < 24 && minute < 60 && second.is_none_or(|second| second < 60)).then_some(Time {
        hour,
        minute,
        second,
    })
}

/// HTML §2.3.5.8 valid week string.
fn parse_week(text: &str) -> Option<(u32, u32)> {
    let (year, week) = text.split_once("-W")?;
    let (year, _) = parse_month(&format!("{year}-01"))?;
    let week = number(week, 2)?;
    (1..=53).contains(&week).then_some((year, week))
}

fn field(label: &str, value: Option<u32>, text: String) -> AxNode {
    // The field is labelled by its name and its tooltip, which are the same.
    let mut node = AxNode::named("spinbutton", format!("{label} {label}"));
    node.value = Some(value.unwrap_or(0).to_string());
    node.children = vec![AxNode::named("StaticText", text)];
    node
}

fn date_fields(date: Option<&Date>) -> Vec<AxNode> {
    let two =
        |value: Option<u32>, empty: &str| value.map_or(empty.to_owned(), |v| format!("{v:02}"));
    let year = date.map(|date| date.year);
    vec![
        field("Month", date.map(|d| d.month), two(date.map(|d| d.month), "mm")),
        AxNode::named("StaticText", "/"),
        field("Day", date.map(|d| d.day), two(date.map(|d| d.day), "dd")),
        AxNode::named("StaticText", "/"),
        field("Year", year, year.map_or("yyyy".to_owned(), |year| format!("{year:04}"))),
    ]
}

/// The fields of a time, on a 12-hour clock.
fn time_fields(time: Option<&Time>) -> Vec<AxNode> {
    let two = |value: Option<u32>| value.map_or("--".to_owned(), |v| format!("{v:02}"));
    let hour = time.map(|time| if time.hour % 12 == 0 { 12 } else { time.hour % 12 });
    let mut fields = vec![
        field("Hours", hour, two(hour)),
        AxNode::named("StaticText", ":"),
        field("Minutes", time.map(|t| t.minute), two(time.map(|t| t.minute))),
    ];
    if let Some(second) = time.and_then(|time| time.second) {
        fields.push(AxNode::named("StaticText", ":"));
        fields.push(field("Seconds", Some(second), two(Some(second))));
    }
    let half = time.map(|time| if time.hour < 12 { (1, "AM") } else { (2, "PM") });
    // A narrow no-break space, as the English (US) time format has it.
    fields.push(AxNode::named("StaticText", "\u{202F}"));
    fields.push(field("AM/PM", half.map(|h| h.0), half.map_or("--", |h| h.1).to_owned()));
    fields
}

/// The value of a date or time input, if it is valid for the type
/// (HTML §4.10.5.1: the value sanitization algorithm empties what is not).
pub(crate) fn sanitized<'a>(kind: &str, element: &'a Element) -> Option<&'a str> {
    let value = element.current_value()?;
    let valid = match kind {
        "date" => parse_date(value).is_some(),
        "time" => parse_time(value).is_some(),
        "datetime-local" => value
            .split_once('T')
            .is_some_and(|(date, time)| parse_date(date).is_some() && parse_time(time).is_some()),
        "month" => parse_month(value).is_some(),
        "week" => parse_week(value).is_some(),
        _ => false,
    };
    valid.then_some(value)
}

pub(super) fn is_date_like(kind: &str) -> bool {
    matches!(kind, "date" | "time" | "datetime-local" | "month" | "week")
}

/// A date or time input, as Chromium lays it out for English (US): a spin
/// button for each part, and a button that opens the picker.
pub(super) fn date_like(kind: &str, element: &Element, disabled: bool) -> Native {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let value = sanitized(kind, element);
    let year_field = |year: Option<u32>| {
        field("Year", year, year.map_or("----".to_owned(), |year| format!("{year:04}")))
    };
    let (role, picker, mut children) = match kind {
        "date" => ("Date", "date", date_fields(value.and_then(parse_date).as_ref())),
        "time" => ("InputTime", "time", time_fields(value.and_then(parse_time).as_ref())),
        "datetime-local" => {
            let (date, time) = value.and_then(|value| value.split_once('T')).unzip();
            let mut fields = date_fields(date.and_then(parse_date).as_ref());
            fields.push(AxNode::named("StaticText", ", "));
            fields.extend(time_fields(time.and_then(parse_time).as_ref()));
            ("DateTime", "local date and time", fields)
        }
        "month" => {
            let (year, month) = value.and_then(parse_month).unzip();
            let name = month.map_or("---------", |month: u32| MONTHS[month as usize - 1]);
            let fields = vec![
                field("Month", month, name.to_owned()),
                AxNode::named("StaticText", " "),
                year_field(year),
            ];
            ("DateTime", "month", fields)
        }
        _ => {
            let (year, week) = value.and_then(parse_week).unzip();
            let fields = vec![
                AxNode::named("StaticText", "Week "),
                field("Week", week, week.map_or("--".to_owned(), |week| format!("{week:02}"))),
                AxNode::named("StaticText", ", "),
                year_field(year),
            ];
            ("DateTime", "week", fields)
        }
    };
    if disabled {
        let fields = children.iter_mut().filter(|child| child.role == "spinbutton");
        fields.for_each(|field| field.properties.push(("disabled", AxProperty::Bool(true))));
    }
    // The picker cannot be opened for a control that cannot be changed.
    if !disabled && element.attribute("readonly").is_none() {
        let label = format!("Show {picker} picker");
        children.push(AxNode::named("button", format!("{label} {label}")));
    }
    Native { role: Some(role), value: value.map(str::to_owned), children: Some(children) }
}

/// HTML §4.10.5.1.5 valid email address.
fn is_email(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    let atext = |c: char| c.is_ascii_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c);
    let label = |label: &str| {
        (1..=63).contains(&label.len())
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    !local.is_empty() && local.chars().all(atext) && domain.split('.').all(label)
}

/// Whether Chromium reports the element as invalid: `aria-invalid` decides
/// when it is there, else the constraint validation of a form control.
pub(super) fn is_invalid(
    builder: &Builder,
    id: NodeId,
    element: &Element,
    context: &Context,
) -> bool {
    match element.attribute("aria-invalid").map(str::trim) {
        None | Some("") => {}
        Some(value) => return !value.eq_ignore_ascii_case("false"),
    }
    let tag = element.name.as_str();
    let kind = if tag == "input" { input_type(element) } else { String::new() };
    // HTML §4.10.20.1: these are barred from constraint validation.
    let barred = !matches!(tag, "input" | "select" | "textarea")
        || element.attribute("disabled").is_some()
        || context.disabled
        || (tag != "select" && element.attribute("readonly").is_some())
        || matches!(kind.as_str(), "hidden" | "button" | "submit" | "reset" | "image");
    if barred {
        return false;
    }
    let required = element.attribute("required").is_some();
    let value = element.current_value().unwrap_or("");
    // HTML §4.10.5.3.6: the pattern applies to these types, when there is a value.
    let patterned =
        matches!(kind.as_str(), "text" | "search" | "url" | "tel" | "email" | "password");
    if tag == "input" && patterned && builder.mismatched.contains(&id.index()) {
        return true;
    }
    match (tag, kind.as_str()) {
        ("input", "checkbox") => required && !element.is_checked(),
        ("input", "radio") => {
            // HTML §4.10.5.1.16: one button of the group has to be checked.
            let name = element.attribute("name").filter(|name| !name.is_empty());
            let document = builder.document;
            let group_checked = || {
                document.elements().into_iter().filter_map(|node| document.element(node)).any(
                    |other| {
                        other.name == "input"
                            && input_type(other) == "radio"
                            && other.attribute("name") == name
                            && other.is_checked()
                    },
                )
            };
            required && !element.is_checked() && !(name.is_some() && group_checked())
        }
        ("select", _) => {
            // HTML §4.10.7: a required drop-down that shows its placeholder option.
            let shown = super::roles::shown_option(builder.document, id);
            let empty = shown
                .and_then(|option| builder.document.element(option))
                .is_none_or(|option| option.attribute("value") == Some(""));
            required && empty
        }
        ("input", "email") if !value.is_empty() => match element.attribute("multiple").is_some() {
            true => !value.split(',').all(|address| is_email(address.trim())),
            false => !is_email(value),
        },
        ("input", "url") if !value.is_empty() => crate::net::url::parse(value, None).is_err(),
        ("input", "number") => {
            let bound = |name: &str| element.attribute(name).and_then(|v| v.parse::<f64>().ok());
            value.parse::<f64>().is_ok_and(|value| {
                bound("min").is_some_and(|min| value < min)
                    || bound("max").is_some_and(|max| value > max)
            })
        }
        ("input", kind) if is_date_like(kind) => {
            // Chromium reports a required text field that is empty only once
            // the user has been there; a date is reported at once. Valid
            // values of one type compare as text.
            let bound = |name: &str| element.attribute(name).filter(|_| kind != "time");
            match sanitized(kind, element) {
                None => required,
                Some(value) => {
                    bound("min").is_some_and(|min| value < min)
                        || bound("max").is_some_and(|max| value > max)
                }
            }
        }
        _ => false,
    }
}

/// The value of a range input: clamped to its range and moved to the
/// nearest step (HTML §4.10.5.1.13).
pub(crate) fn range_value(element: &Element) -> f64 {
    let attribute = |name: &str, default: f64| {
        element.attribute(name).and_then(|v| v.parse::<f64>().ok()).unwrap_or(default)
    };
    let (min, max) = (attribute("min", 0.0), attribute("max", 100.0));
    let max = max.max(min);
    let step = Some(attribute("step", 1.0)).filter(|step| *step > 0.0).unwrap_or(1.0);
    let middle = min + (max - min) / 2.0;
    let value = element.current_value().and_then(|v| v.parse::<f64>().ok()).unwrap_or(middle);
    let stepped = min + ((value.clamp(min, max) - min) / step).round() * step;
    if stepped > max { stepped - step } else { stepped }
}
