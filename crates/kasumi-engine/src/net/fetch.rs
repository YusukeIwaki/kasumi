//! The rules of the Fetch Standard for requests that scripts make: which
//! headers a request carries, and the CORS protocol (§3.2, §4.8 to §4.10),
//! which decides what a page may send to and read from another origin.
//!
//! This is deliberately not in the script that implements `fetch`: the page
//! is the party these rules restrain.
//!
//! Not here yet: cookies and other credentials (requests carry none), and
//! `Sec-Fetch-*` headers (they need the public suffix list to tell same-site
//! from cross-site).

use std::time::{Duration, Instant};

use super::http::Response;
use super::url::Url;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Cors,
    NoCors,
    SameOrigin,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Credentials {
    Omit,
    SameOrigin,
    Include,
}

/// What to do when the response is a redirect (Fetch §2.2.5 "redirect mode").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Redirect {
    Follow,
    Error,
    Manual,
}

/// A request a script asked for.
pub(crate) struct Fetch {
    pub method: String,
    pub url: Url,
    /// What the script set, names in lowercase.
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub mode: Mode,
    pub credentials: Credentials,
    /// The origin of the document that asks, serialized: `null` for a
    /// document without a URL of its own.
    pub origin: String,
    /// The URL of that document without its fragment, if it has one.
    pub referrer: Option<Url>,
    pub redirect: Redirect,
    /// How many redirects have been followed. `url` is where the last led.
    pub redirects: u8,
    /// The request has been to another origin. From then on its responses
    /// are treated as that origin's, wherever redirects lead (Fetch §2.2.5
    /// "response tainting").
    pub left_origin: bool,
    /// Redirects went from one foreign origin to another: the request no
    /// longer says where it comes from (Fetch §2.2.5 "tainted origin").
    pub origin_hidden: bool,
}

/// How much of a response the script gets to see (Fetch §2.2.6).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Exposure {
    /// Same origin: everything.
    Basic,
    /// Another origin that allowed it: the body, and the headers it lists.
    Cors,
    /// Another origin, asked without CORS: nothing, not even the status.
    Opaque,
}

impl Exposure {
    pub fn name(self) -> &'static str {
        match self {
            Exposure::Basic => "basic",
            Exposure::Cors => "cors",
            Exposure::Opaque => "opaque",
        }
    }
}

/// Fetch §2.2.2 "forbidden request-header": set by the browser only.
fn is_forbidden_request_header(name: &str) -> bool {
    matches!(
        name,
        "accept-charset"
            | "accept-encoding"
            | "access-control-request-headers"
            | "access-control-request-method"
            | "connection"
            | "content-length"
            | "cookie"
            | "cookie2"
            | "date"
            | "dnt"
            | "expect"
            | "host"
            | "keep-alive"
            | "origin"
            | "referer"
            | "set-cookie"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "via"
    ) || name.starts_with("proxy-")
        || name.starts_with("sec-")
}

/// Fetch §2.2.2 "CORS-safelisted request-header": may go to another origin
/// without asking it first.
fn is_safelisted_request_header(name: &str, value: &str) -> bool {
    if value.len() > 128 {
        return false;
    }
    let unsafe_byte = |byte: u8| {
        (byte < 0x20 && byte != b'\t')
            || matches!(byte, b'"' | b'(' | b')' | b':' | b'<' | b'>' | b'?' | b'@' | b'[')
            || matches!(byte, b'\\' | b']' | b'{' | b'}' | 0x7F)
    };
    match name {
        "accept" => !value.bytes().any(unsafe_byte),
        "accept-language" | "content-language" => value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b' ' | b'*' | b',' | b'-' | b'.' | b';' | b'=')
        }),
        "content-type" => {
            let essence = value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
            !value.bytes().any(unsafe_byte)
                && matches!(
                    essence.as_str(),
                    "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
                )
        }
        "range" => {
            // A single range from a start: "bytes=0-" or "bytes=0-99".
            value.strip_prefix("bytes=").and_then(|range| range.split_once('-')).is_some_and(
                |(first, last)| {
                    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
                    !first.is_empty() && digits(first) && digits(last)
                },
            )
        }
        _ => false,
    }
}

/// The values of a comma-separated header, trimmed and in lowercase.
fn list(response: &Response, name: &str) -> Vec<String> {
    response
        .headers
        .iter()
        .filter(|(header, _)| header == name)
        .flat_map(|(_, value)| value.split(','))
        .map(|item| item.trim().to_ascii_lowercase())
        .filter(|item| !item.is_empty())
        .collect()
}

impl Fetch {
    /// Whether the request is, or has been, to another origin than the page's.
    pub fn is_cross_origin(&self) -> bool {
        self.left_origin || self.url.origin() != self.origin
    }

    /// Whether the response's origin has to allow the page to read it.
    fn uses_cors(&self) -> bool {
        self.is_cross_origin() && self.mode == Mode::Cors
    }

    /// The origin as the request states it.
    fn stated_origin(&self) -> &str {
        if self.origin_hidden { "null" } else { &self.origin }
    }

    /// Whether cookies and the like would go with the request. None exist
    /// yet, but the answer changes what the other origin has to allow.
    fn includes_credentials(&self) -> bool {
        match self.credentials {
            Credentials::Include => true,
            Credentials::SameOrigin => !self.is_cross_origin(),
            Credentials::Omit => false,
        }
    }

    /// The headers the script set, without the ones it may not set.
    fn author_headers(&self) -> impl Iterator<Item = &(String, String)> {
        self.headers.iter().filter(|(name, _)| !is_forbidden_request_header(name))
    }

    /// Fetch §2.2.2 "CORS-unsafe request-header names": sorted, in lowercase.
    fn unsafe_header_names(&self) -> Vec<String> {
        let safelisted_size: usize = self
            .author_headers()
            .filter(|(name, value)| is_safelisted_request_header(name, value))
            .map(|(_, value)| value.len())
            .sum();
        let mut names: Vec<String> = self
            .author_headers()
            .filter(|(name, value)| {
                !is_safelisted_request_header(name, value) || safelisted_size > 1024
            })
            .map(|(name, _)| name.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Why the request may not be made at all, if so.
    pub fn refusal(&self) -> Option<String> {
        if !self.url.is_http() {
            return Some(format!("URL scheme \"{}\" is not supported", self.url.scheme()));
        }
        if !self.is_cross_origin() {
            return None;
        }
        match self.mode {
            Mode::SameOrigin => Some("the request mode is same-origin".into()),
            Mode::NoCors if !matches!(self.method.as_str(), "GET" | "HEAD" | "POST") => {
                Some(format!("{} is not allowed in no-cors mode", self.method))
            }
            _ => None,
        }
    }

    /// Fetch §4.1 step 13: whether the other origin is asked first.
    pub fn needs_preflight(&self) -> bool {
        self.uses_cors()
            && (!matches!(self.method.as_str(), "GET" | "HEAD" | "POST")
                || !self.unsafe_header_names().is_empty())
    }

    fn referer(&self) -> Option<String> {
        // The default policy, strict-origin-when-cross-origin.
        let referrer = self.referrer.as_ref()?;
        if referrer.secure() && !self.url.secure() {
            return None;
        }
        Some(match self.is_cross_origin() {
            true => format!("{}/", referrer.origin()),
            false => referrer.without_fragment().to_owned(),
        })
    }

    /// The headers of the request, in the order Chromium sends them.
    pub fn request_headers(&self) -> Vec<(String, String)> {
        let mut headers: Vec<(String, String)> = Vec::new();
        let authored = |name: &str| self.author_headers().any(|(header, _)| header == name);
        if !authored("accept") {
            headers.push(("Accept".into(), "*/*".into()));
        }
        // In no-cors mode only safelisted headers leave (Fetch §5.1, the
        // "request-no-cors" guard).
        let allowed = |name: &str, value: &str| {
            self.mode != Mode::NoCors || is_safelisted_request_header(name, value)
        };
        for (name, value) in self.author_headers().filter(|(name, value)| allowed(name, value)) {
            headers.push((name.clone(), value.clone()));
        }
        // Fetch §4.5 step 12: serialize the origin for CORS requests and for
        // every method that is not GET or HEAD.
        if self.uses_cors() || !matches!(self.method.as_str(), "GET" | "HEAD") {
            headers.push(("Origin".into(), self.stated_origin().to_owned()));
        }
        if let Some(referer) = self.referer() {
            headers.push(("Referer".into(), referer));
        }
        headers
    }

    /// Fetch §4.8 "CORS-preflight fetch": the headers of the OPTIONS request.
    pub fn preflight_headers(&self) -> Vec<(String, String)> {
        let mut headers = vec![
            ("Accept".to_owned(), "*/*".to_owned()),
            ("Access-Control-Request-Method".to_owned(), self.method.clone()),
        ];
        let names = self.unsafe_header_names();
        if !names.is_empty() {
            headers.push(("Access-Control-Request-Headers".to_owned(), names.join(",")));
        }
        headers.push(("Origin".to_owned(), self.stated_origin().to_owned()));
        if let Some(referer) = self.referer() {
            headers.push(("Referer".to_owned(), referer));
        }
        headers
    }

    /// Fetch §4.4 "HTTP-redirect fetch": turns the request into the one for
    /// where `response`, a redirect to `location`, leads.
    pub fn follow(&mut self, response: &Response, location: &str) -> Result<(), String> {
        // Fetch §4.3 step 5: a redirect from another origin is a response
        // of that origin, and has to be allowed like any other.
        if self.uses_cors() {
            self.cors_check(response)?;
        }
        let next = super::url::parse(location, Some(&self.url))
            .map_err(|error| format!("the redirect cannot be followed: {}", error.reason()))?;
        if !next.is_http() {
            return Err(format!("the redirect leads to a {}: URL", next.scheme()));
        }
        self.redirects += 1;
        if self.redirects > 20 {
            return Err("too many redirects".into());
        }
        let leaves_current = next.origin() != self.url.origin();
        if self.mode == Mode::Cors
            && next.has_credentials()
            && (self.uses_cors() || next.origin() != self.origin)
        {
            return Err("a redirect of a CORS request leads to a URL with credentials".into());
        }
        if self.url.origin() != self.origin && leaves_current {
            self.origin_hidden = true;
        }
        if self.url.origin() != self.origin {
            self.left_origin = true;
        }
        // 301 and 302 turn a POST into a GET, 303 everything but GET and HEAD.
        let becomes_get = match response.status {
            301 | 302 => self.method == "POST",
            303 => !matches!(self.method.as_str(), "GET" | "HEAD"),
            _ => false,
        };
        if becomes_get {
            self.method = "GET".into();
            self.body = None;
            self.headers.retain(|(name, _)| {
                !matches!(
                    name.as_str(),
                    "content-encoding" | "content-language" | "content-location" | "content-type"
                )
            });
        }
        if leaves_current {
            self.headers.retain(|(name, _)| name != "authorization");
        }
        self.url = next;
        Ok(())
    }

    /// Fetch §4.9 "CORS check": whether the response lets this page read it.
    fn cors_check(&self, response: &Response) -> Result<(), String> {
        let Some(allowed) = response.header("access-control-allow-origin") else {
            return Err("No 'Access-Control-Allow-Origin' header is present".into());
        };
        if !self.includes_credentials() && allowed == "*" {
            return Ok(());
        }
        if allowed != self.stated_origin() {
            return Err(format!(
                "The 'Access-Control-Allow-Origin' header has the value '{allowed}', which is \
                 not the origin '{}'",
                self.stated_origin()
            ));
        }
        if self.includes_credentials()
            && response.header("access-control-allow-credentials") != Some("true")
        {
            return Err("The 'Access-Control-Allow-Credentials' header is not 'true'".into());
        }
        Ok(())
    }

    /// Fetch §4.8 steps 7 and on: whether the answer to the preflight allows
    /// the request. Returns what may be remembered about it.
    pub fn check_preflight(&self, response: &Response) -> Result<Allowance, String> {
        self.cors_check(response)?;
        if !(200..300).contains(&response.status) {
            return Err(format!("The preflight response has the status {}", response.status));
        }
        let methods = list(response, "access-control-allow-methods");
        let headers = list(response, "access-control-allow-headers");
        let wildcard =
            |items: &[String]| !self.includes_credentials() && items.iter().any(|item| item == "*");
        let method = self.method.to_ascii_lowercase();
        if !matches!(method.as_str(), "get" | "head" | "post")
            && !methods.contains(&method)
            && !wildcard(&methods)
        {
            return Err(format!(
                "Method {} is not allowed by Access-Control-Allow-Methods",
                self.method
            ));
        }
        for name in self.unsafe_header_names() {
            // The standard keeps Authorization out of the wildcard; Chromium does not.
            if !headers.contains(&name) && !wildcard(&headers) {
                return Err(format!(
                    "Request header field {name} is not allowed by Access-Control-Allow-Headers"
                ));
            }
        }
        // Fetch §4.8 step 7.10: five seconds unless the response says otherwise.
        // Chromium remembers for two hours at most.
        let seconds = response
            .header("access-control-max-age")
            .and_then(|age| age.trim().parse::<u64>().ok())
            .unwrap_or(5)
            .min(7200);
        Ok(Allowance {
            methods,
            headers,
            credentials: self.includes_credentials(),
            until: Instant::now() + Duration::from_secs(seconds),
        })
    }

    /// Whether the script may see the response, and how much of it.
    pub fn check_response(&self, response: &Response) -> Result<Exposure, String> {
        if !self.is_cross_origin() {
            return Ok(Exposure::Basic);
        }
        if self.mode == Mode::NoCors {
            return Ok(Exposure::Opaque);
        }
        self.cors_check(response).map(|()| Exposure::Cors)
    }

    /// The headers of the response that the script may read (Fetch §2.2.6).
    pub fn visible_headers(
        &self,
        response: &Response,
        exposure: Exposure,
    ) -> Vec<(String, String)> {
        let exposed = list(response, "access-control-expose-headers");
        let all = !self.includes_credentials() && exposed.iter().any(|name| name == "*");
        let visible = |name: &str| match exposure {
            Exposure::Opaque => false,
            // Fetch §2.2.2 "forbidden response-header name"
            _ if matches!(name, "set-cookie" | "set-cookie2") => false,
            Exposure::Basic => true,
            Exposure::Cors => {
                all || exposed.iter().any(|exposed| exposed == name)
                    || matches!(
                        name,
                        "cache-control"
                            | "content-language"
                            | "content-length"
                            | "content-type"
                            | "expires"
                            | "last-modified"
                            | "pragma"
                    )
            }
        };
        response.headers.iter().filter(|(name, _)| visible(name)).cloned().collect()
    }
}

/// What a preflight allowed, remembered so that the same request does not
/// ask again (Fetch §4.8 "CORS-preflight cache").
pub(crate) struct Allowance {
    methods: Vec<String>,
    headers: Vec<String>,
    credentials: bool,
    until: Instant,
}

impl Allowance {
    /// Whether this covers `fetch` without asking again.
    pub fn covers(&self, fetch: &Fetch) -> bool {
        let wildcard = |items: &[String]| !self.credentials && items.iter().any(|item| item == "*");
        let method = fetch.method.to_ascii_lowercase();
        Instant::now() < self.until
            && self.credentials == fetch.includes_credentials()
            && (matches!(method.as_str(), "get" | "head" | "post")
                || self.methods.contains(&method)
                || wildcard(&self.methods))
            && fetch
                .unsafe_header_names()
                .iter()
                .all(|name| self.headers.contains(name) || wildcard(&self.headers))
    }
}
