//! Cookies (RFC 6265bis, draft-ietf-httpbis-rfc6265bis): what servers and
//! scripts may store, and which requests it goes back with.
//!
//! Where the draft leaves a choice, or Chromium differs from it, Chromium is
//! followed, as recorded in tests/bidi/cookie.chromium.json.
//!
//! Not here: partitioned cookies (`Partitioned`), limits on how many cookies
//! are kept, and persistence (the jar lives as long as the engine).

use crate::net::site;
use crate::net::url::Url;
use crate::{Cookie, SameSite};

/// How a request relates to the document it is made for, as far as the
/// `SameSite` attribute cares (RFC 6265bis §5.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Context {
    /// Within one site, or started by the user.
    SameSite,
    /// A top-level navigation from another site, with a safe method.
    LaxNavigation,
    /// A top-level navigation from another site, with another method (a
    /// form that is posted).
    UnsafeNavigation,
    /// From another site, in any other way.
    CrossSite,
}

/// Seconds since the epoch.
pub(crate) fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}

/// The cookies of the engine. One jar for all contexts.
#[derive(Default)]
pub(crate) struct Jar {
    cookies: Vec<Stored>,
    /// Counts the cookies ever created: their order.
    created: u64,
}

struct Stored {
    cookie: Cookie,
    created: u64,
    /// When, in seconds since the epoch.
    created_at: i64,
}

/// Chromium's "Lax + POST": for this long after it was created, a cookie
/// without a SameSite attribute also goes with forms posted from other sites.
const LAX_ALLOWING_UNSAFE: i64 = 120;

/// Chromium does not keep a cookie longer than 400 days.
const LONGEST_LIFE: i64 = 400 * 24 * 60 * 60;
/// RFC 6265bis §5.6: the limits on a cookie's size.
const MOST_NAME_AND_VALUE: usize = 4096;
const MOST_ATTRIBUTE: usize = 1024;

impl Jar {
    /// The value of the `Cookie` header for a request to `url`, if any
    /// cookie goes with it (RFC 6265bis §5.8.3).
    pub fn header(&mut self, url: &Url, context: Context, now: i64) -> Option<String> {
        let line = self.line(url, context, true, now);
        (!line.is_empty()).then_some(line)
    }

    /// `document.cookie` of a document at `url`.
    pub fn for_script(&mut self, url: &Url, context: Context, now: i64) -> String {
        self.line(url, context, false, now)
    }

    fn line(&mut self, url: &Url, context: Context, http: bool, now: i64) -> String {
        self.expire(now);
        let path = path_of(url);
        let mut sent: Vec<&Stored> = self
            .cookies
            .iter()
            .filter(|stored| {
                let cookie = &stored.cookie;
                let host = match cookie.host_only {
                    true => url.host() == cookie.domain,
                    false => domain_matches(url.host(), &cookie.domain),
                };
                let same_site = match (cookie.same_site, context) {
                    (SameSite::None, _) | (_, Context::SameSite) => true,
                    (SameSite::Strict, _) => false,
                    (_, Context::LaxNavigation) => true,
                    (SameSite::Unspecified, Context::UnsafeNavigation) => {
                        now - stored.created_at <= LAX_ALLOWING_UNSAFE
                    }
                    _ => false,
                };
                host && path_matches(&path, &cookie.path)
                    && (!cookie.secure || may_be_secure(url))
                    && (http || !cookie.http_only)
                    && same_site
            })
            .collect();
        // Longer paths first; among equals, the older cookie.
        sent.sort_by(|a, b| {
            b.cookie.path.len().cmp(&a.cookie.path.len()).then(a.created.cmp(&b.created))
        });
        let pairs: Vec<String> = sent
            .iter()
            .map(|stored| match stored.cookie.name.is_empty() {
                true => stored.cookie.value.clone(),
                false => format!("{}={}", stored.cookie.name, stored.cookie.value),
            })
            .collect();
        pairs.join("; ")
    }

    /// Takes in what a `Set-Cookie` header of a response from `url` says, or
    /// what a script of a document there assigned to `document.cookie`
    /// (`http`: false). Cookies that are not acceptable are ignored
    /// (RFC 6265bis §5.7).
    pub fn receive(&mut self, url: &Url, line: &str, http: bool, context: Context, now: i64) {
        let Some(cookie) = parse(url, line, now) else { return };
        if cookie.http_only && !http {
            return;
        }
        // From another site, only cookies that go everywhere may be set.
        if context == Context::CrossSite && cookie.same_site != SameSite::None {
            return;
        }
        let _ = self.store(cookie, Some((url, http)), now);
    }

    /// Stores a cookie, in place of the one it has the name, domain and
    /// path of. `from`: the URL it comes from and whether over HTTP, when a
    /// page sets it. The error says why the cookie is not acceptable.
    pub fn store(
        &mut self,
        mut cookie: Cookie,
        from: Option<(&Url, bool)>,
        now: i64,
    ) -> Result<(), String> {
        if cookie.same_site == SameSite::None && !cookie.secure {
            return Err("a cookie with SameSite=None must be Secure".into());
        }
        let prefixed = |prefix: &str| {
            cookie.name.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        };
        if prefixed("__Secure-") && !cookie.secure {
            return Err("a cookie named __Secure- must be Secure".into());
        }
        if prefixed("__Host-") && !(cookie.secure && cookie.host_only && cookie.path == "/") {
            return Err(
                "a cookie named __Host- must be Secure, without a Domain and with the path /"
                    .into(),
            );
        }
        if let Some((url, http)) = from {
            if cookie.secure && !may_be_secure(url) {
                return Err("a Secure cookie cannot be set over an insecure connection".into());
            }
            // Neither can what is not secure take the place of what is, nor
            // a script that of what scripts cannot see.
            let shadows = |other: &Cookie| {
                other.name == cookie.name
                    && (domain_matches(&other.domain, &cookie.domain)
                        || domain_matches(&cookie.domain, &other.domain))
            };
            let blocked = self.cookies.iter().map(|stored| &stored.cookie).any(|other| {
                let insecure = !may_be_secure(url)
                    && other.secure
                    && shadows(other)
                    && path_matches(&cookie.path, &other.path);
                let hidden = !http && other.http_only && same(other, &cookie);
                insecure || hidden
            });
            if blocked {
                return Err("the cookie would take the place of one it may not replace".into());
            }
        }
        cookie.expires = cookie.expires.map(|expires| expires.min(now + LONGEST_LIFE));
        let position = self.cookies.iter().position(|stored| same(&stored.cookie, &cookie));
        let expired = cookie.expires.is_some_and(|expires| expires <= now);
        match (position, expired) {
            (Some(position), true) => {
                self.cookies.remove(position);
            }
            (None, true) => {}
            // Like Chromium, the cookie keeps its place among the others
            // (and its age) only when its value stays the same.
            (Some(position), false) if self.cookies[position].cookie.value == cookie.value => {
                self.cookies[position].cookie = cookie;
            }
            (position, false) => {
                if let Some(position) = position {
                    self.cookies.remove(position);
                }
                self.created += 1;
                self.cookies.push(Stored { cookie, created: self.created, created_at: now });
            }
        }
        Ok(())
    }

    /// Every cookie, oldest first.
    pub fn all(&mut self, now: i64) -> Vec<Cookie> {
        self.expire(now);
        self.cookies.iter().map(|stored| stored.cookie.clone()).collect()
    }

    pub fn delete(&mut self, matching: &dyn Fn(&Cookie) -> bool) {
        self.cookies.retain(|stored| !matching(&stored.cookie));
    }

    fn expire(&mut self, now: i64) {
        self.cookies.retain(|stored| stored.cookie.expires.is_none_or(|expires| expires > now));
    }
}

/// Whether two cookies are the same one, of which only the newer is kept.
fn same(a: &Cookie, b: &Cookie) -> bool {
    a.name == b.name && a.domain == b.domain && a.host_only == b.host_only && a.path == b.path
}

/// Whether a `Secure` cookie may be set from and sent to `url`. Like
/// Chromium, also to this machine without TLS.
fn may_be_secure(url: &Url) -> bool {
    site::is_trustworthy(url)
}

/// RFC 6265bis §5.1.3 Domain matching.
fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
            && site::registrable_domain(host).is_some())
}

/// The path of a request, without its query.
fn path_of(url: &Url) -> String {
    let target = url.target();
    target.split('?').next().unwrap_or("/").to_owned()
}

/// RFC 6265bis §5.1.4 Paths and path-match.
fn path_matches(request: &str, cookie: &str) -> bool {
    request == cookie
        || (request.starts_with(cookie)
            && (cookie.ends_with('/') || request.as_bytes().get(cookie.len()) == Some(&b'/')))
}

/// The path of a cookie that names none: the directory of the request.
fn default_path(url: &Url) -> String {
    let path = path_of(url);
    match path.rfind('/') {
        Some(slash) if slash > 0 => path[..slash].to_owned(),
        _ => "/".to_owned(),
    }
}

/// RFC 6265bis §5.6 "Set-Cookie" parsing and the checks of §5.7 that
/// concern the cookie alone. `None`: the line is ignored.
fn parse(url: &Url, line: &str, now: i64) -> Option<Cookie> {
    // Control characters (but for the tab) make the whole line void.
    if line.bytes().any(|byte| (byte < 0x20 && byte != b'\t') || byte == 0x7f) {
        return None;
    }
    let blank = |c: char| c == ' ' || c == '\t';
    let (pair, attributes) = line.split_once(';').unwrap_or((line, ""));
    let (name, value) = match pair.split_once('=') {
        Some((name, value)) => (name.trim_matches(blank), value.trim_matches(blank)),
        None => ("", pair.trim_matches(blank)),
    };
    if (name.is_empty() && value.is_empty()) || name.len() + value.len() > MOST_NAME_AND_VALUE {
        return None;
    }
    // Chromium does not take a tab within the name or the value either.
    if name.contains('\t') || value.contains('\t') {
        return None;
    }
    let mut cookie = Cookie {
        name: name.to_owned(),
        value: value.to_owned(),
        domain: url.host().to_owned(),
        host_only: true,
        path: default_path(url),
        secure: false,
        http_only: false,
        same_site: SameSite::Unspecified,
        expires: None,
    };
    let mut max_age = None;
    let mut path_given = false;
    for attribute in attributes.split(';') {
        let (name, value) = attribute.split_once('=').unwrap_or((attribute, ""));
        let (name, value) = (name.trim_matches(blank), value.trim_matches(blank));
        if value.len() > MOST_ATTRIBUTE {
            continue;
        }
        match name.to_ascii_lowercase().as_str() {
            "expires" => {
                if let Some(time) = parse_date(value) {
                    cookie.expires = Some(time);
                }
            }
            "max-age" => {
                let digits = value.strip_prefix('-').unwrap_or(value);
                if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
                    // More seconds than fit is as long as it gets.
                    let seconds = value.parse::<i64>().unwrap_or(if value.starts_with('-') {
                        i64::MIN
                    } else {
                        i64::MAX
                    });
                    max_age = Some(if seconds <= 0 { 0 } else { now.saturating_add(seconds) });
                }
            }
            "domain" => {
                let domain = value.strip_prefix('.').unwrap_or(value).to_ascii_lowercase();
                if domain.is_empty() {
                    // Like no attribute at all.
                    cookie.domain = url.host().to_owned();
                    cookie.host_only = true;
                } else {
                    cookie.domain = domain;
                    cookie.host_only = false;
                }
            }
            "path" => {
                path_given = true;
                cookie.path = match value.starts_with('/') {
                    true => value.to_owned(),
                    false => default_path(url),
                };
            }
            "secure" => cookie.secure = true,
            "httponly" => cookie.http_only = true,
            "samesite" => {
                cookie.same_site = match value.to_ascii_lowercase().as_str() {
                    "strict" => SameSite::Strict,
                    "lax" => SameSite::Lax,
                    "none" => SameSite::None,
                    _ => SameSite::Unspecified,
                };
            }
            _ => {}
        }
    }
    // A __Host- cookie has to say that it is for all paths.
    let host_prefix = "__Host-";
    let prefixed =
        name.get(..host_prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(host_prefix));
    if prefixed && !path_given {
        return None;
    }
    // Max-Age wins over Expires.
    cookie.expires = max_age.or(cookie.expires);

    if !cookie.host_only {
        // A cookie for everybody under a public suffix is not acceptable,
        // unless it is the host itself that is one.
        if site::is_public_suffix(&cookie.domain) {
            if url.host() != cookie.domain {
                return None;
            }
            cookie.host_only = true;
        } else if !domain_matches(url.host(), &cookie.domain) {
            return None;
        }
    }
    Some(cookie)
}

/// RFC 6265bis §5.1.1 Dates: seconds since the epoch.
fn parse_date(text: &str) -> Option<i64> {
    let delimiter = |c: char| matches!(c, '\t' | ' '..='/' | ';'..='@' | '['..='`' | '{'..='~');
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    for token in text.split(delimiter).filter(|token| !token.is_empty()) {
        let digits = token.bytes().take_while(u8::is_ascii_digit).count();
        if time.is_none() && token.contains(':') {
            let mut parts = token.splitn(3, ':').map(|part| {
                let digits = part.bytes().take_while(u8::is_ascii_digit).count();
                (1..=2).contains(&digits).then(|| part[..digits].parse::<i64>().ok()).flatten()
            });
            if let (Some(Some(h)), Some(Some(m)), Some(Some(s))) =
                (parts.next(), parts.next(), parts.next())
            {
                time = Some((h, m, s));
                continue;
            }
        }
        if day.is_none() && (1..=2).contains(&digits) {
            day = token[..digits].parse::<i64>().ok();
            continue;
        }
        if month.is_none() && token.len() >= 3 {
            const MONTHS: [&str; 12] = [
                "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
            ];
            let start = token[..3].to_ascii_lowercase();
            if let Some(index) = MONTHS.iter().position(|name| *name == start) {
                month = Some(index as i64 + 1);
                continue;
            }
        }
        if year.is_none() && (2..=4).contains(&digits) {
            year = token[..digits].parse::<i64>().ok();
        }
    }
    let ((hour, minute, second), day, month, mut year) = (time?, day?, month?, year?);
    match year {
        70..=99 => year += 1900,
        0..=69 => year += 2000,
        _ => {}
    }
    if !(1..=31).contains(&day) || year < 1601 || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    // Days since the epoch of a date of the Gregorian calendar.
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let era = y.div_euclid(400);
    let year_of_era = y.rem_euclid(400);
    let day_of_year = (153 * m + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}
