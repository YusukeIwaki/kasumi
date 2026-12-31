//! Which hosts belong together: registrable domains and sites, by the Public
//! Suffix List (https://publicsuffix.org/list/). Cookies need it (a cookie
//! cannot be set for all of `co.uk`), and so does telling requests within a
//! site from requests across sites.
//!
//! Like Chromium, both sections of the list are used, the private one too:
//! `alice.github.io` and `bob.github.io` are different sites.

use std::sync::OnceLock;

use crate::inflate::Inflater;
use crate::net::url::Url;

/// The rules of the list, as `bun tools/psl-update.ts` packs them: after a
/// line that names the version, one rule per line, sorted bytewise.
static PACKED: &[u8] = include_bytes!("public_suffix_list.deflate");

/// The rules, inflated when they are first needed and kept from then on.
fn rules() -> &'static [u8] {
    static RULES: OnceLock<Vec<u8>> = OnceLock::new();
    let table = RULES.get_or_init(|| {
        let mut inflater = Inflater::new();
        // The table is part of the binary: it inflates, or the build is broken.
        let inflated = inflater.push(PACKED).is_ok() && inflater.is_done();
        debug_assert!(inflated, "the public suffix table is damaged");
        inflater.into_output()
    });
    let version = table.iter().position(|byte| *byte == b'\n').map_or(table.len(), |end| end + 1);
    &table[version..]
}

/// Whether the list has exactly this rule.
fn has_rule(rule: &[u8]) -> bool {
    let rules = rules();
    // A binary search over the lines: `low` and `high` are starts of lines.
    let (mut low, mut high) = (0, rules.len());
    while low < high {
        let middle = low + (high - low) / 2;
        let start = rules[..middle].iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
        let end = rules[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(rules.len(), |at| start + at);
        match rules[start..end].cmp(rule) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Less => low = end + 1,
            std::cmp::Ordering::Greater => high = start,
        }
    }
    false
}

fn is_ip_address(host: &str) -> bool {
    host.starts_with('[') || host.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.')
}

/// The public suffix of a host name (https://publicsuffix.org/list/, the
/// algorithm under "Formal algorithm"): the part of it under which anybody
/// can register names. `host` is lowercase ASCII, as in a [`Url`].
fn public_suffix(host: &str) -> &str {
    // From the whole name to its last label: the first rule that matches is
    // the one with the most labels, and an exception beats the others.
    let mut rest = host;
    loop {
        let parent = rest.split_once('.').map(|(_, parent)| parent);
        if has_rule(format!("!{rest}").as_bytes()) {
            return parent.unwrap_or_default();
        }
        let wildcard = parent.is_some_and(|parent| has_rule(format!("*.{parent}").as_bytes()));
        if wildcard || has_rule(rest.as_bytes()) {
            return rest;
        }
        match parent {
            Some(parent) => rest = parent,
            // No rule matches: the last label is the suffix.
            None => return rest,
        }
    }
}

/// Whether nobody owns the whole of `domain`: it is a public suffix.
pub(crate) fn is_public_suffix(domain: &str) -> bool {
    !is_ip_address(domain) && public_suffix(domain).len() == domain.len()
}

/// The registrable domain of a host: its public suffix and one more label.
/// `None` for an address, and for a host that is a public suffix itself.
pub(crate) fn registrable_domain(host: &str) -> Option<&str> {
    if is_ip_address(host) {
        return None;
    }
    let suffix = public_suffix(host);
    let above = host.len().checked_sub(suffix.len() + 1)?;
    let label = host[..above].rfind('.').map_or(0, |dot| dot + 1);
    Some(&host[label..])
}

/// The site of a URL (HTML §7.1.1.2 Sites), serialized: its scheme and its
/// registrable domain, or its host where it has none. Ports do not matter.
pub(crate) fn of(url: &Url) -> String {
    let host = url.host();
    format!("{}://{}", url.scheme(), registrable_domain(host).unwrap_or(host))
}

/// Whether `url` is "potentially trustworthy" (Secure Contexts §3.1): sent
/// over TLS, or to this machine.
pub(crate) fn is_trustworthy(url: &Url) -> bool {
    let host = url.host();
    url.secure()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host == "[::1]"
        || (host.starts_with("127.") && is_ip_address(host))
}
