//! The WHATWG URL parser (URL Standard §4.4 "basic URL parser") and serializer.
//!
//! Not supported yet, and rejected rather than guessed:
//! - `file:` URLs
//! - IPv6 literals (`[::1]`)
//! - non-ASCII hosts (IDNA). `xn--` labels are accepted as written.
//!
//! Queries are always encoded as UTF-8, the only encoding documents are read in.

/// Why a string could not be parsed as a URL.
#[derive(Debug)]
pub(crate) enum UrlError {
    /// Not a valid URL. Chromium rejects it as well.
    Invalid(String),
    /// A valid URL of a kind this parser or the engine does not handle yet.
    Unsupported(String),
}

impl UrlError {
    pub fn reason(self) -> String {
        match self {
            UrlError::Invalid(reason) | UrlError::Unsupported(reason) => reason,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Url {
    scheme: String,
    username: String,
    password: String,
    host: Option<String>,
    /// `None` when it is the scheme's default.
    port: Option<u16>,
    path: Path,
    query: Option<String>,
    fragment: Option<String>,
    /// The serialized URL, including the fragment.
    pub href: String,
}

#[derive(Clone, Debug)]
enum Path {
    /// The path of URLs like `about:blank` and `data:...`.
    Opaque(String),
    Segments(Vec<String>),
}

impl Url {
    /// Whether this is an `http:` or `https:` URL, the only ones that can be fetched.
    pub fn is_http(&self) -> bool {
        matches!(self.scheme.as_str(), "http" | "https")
    }

    /// `https:` rather than `http:`.
    pub fn secure(&self) -> bool {
        self.scheme == "https"
    }

    /// Whether the origin is potentially trustworthy (Secure Contexts
    /// §3.1): `https:`, or `http:` to this machine.
    pub fn trustworthy(&self) -> bool {
        let host = self.host();
        self.secure()
            || host == "localhost"
            || host.ends_with(".localhost")
            || host.starts_with("127.")
            || host == "[::1]"
    }

    /// Empty for URLs without a host.
    pub fn host(&self) -> &str {
        self.host.as_deref().unwrap_or("")
    }

    /// The port to connect to: the scheme's default when none is written.
    pub fn port(&self) -> u16 {
        self.port.or_else(|| default_port(&self.scheme)).unwrap_or(0)
    }

    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    /// The serialization of the URL's origin (HTML §7.1.1): `http://host:8080`.
    pub fn origin(&self) -> String {
        format!("{}://{}", self.scheme, self.authority())
    }

    pub fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    /// The URL without its fragment.
    pub fn without_fragment(&self) -> &str {
        match &self.fragment {
            Some(fragment) => &self.href[..self.href.len() - fragment.len() - 1],
            None => &self.href,
        }
    }

    /// This URL with `query` in place of its query.
    pub fn with_query(&self, query: &str) -> Url {
        let mut url = self.clone();
        url.query = Some(query.to_owned());
        url.href = url.serialize();
        url
    }

    /// Fetch §4.4 step 15: a redirect to a URL without a fragment keeps the
    /// fragment of the URL that was asked for.
    pub fn inherit_fragment(&mut self, from: &Url) {
        if self.fragment.is_none() && from.fragment.is_some() {
            self.fragment = from.fragment.clone();
            self.href = self.serialize();
        }
    }

    pub fn has_credentials(&self) -> bool {
        !self.username.is_empty() || !self.password.is_empty()
    }

    /// The value of the `Host` header: the port is left out when it is the
    /// scheme's default.
    pub fn authority(&self) -> String {
        match self.port {
            Some(port) => format!("{}:{port}", self.host()),
            None => self.host().to_owned(),
        }
    }

    /// The HTTP request target: path and query, without the fragment.
    pub fn target(&self) -> String {
        let mut target = String::new();
        self.write_path(&mut target);
        if target.is_empty() {
            target.push('/');
        }
        if let Some(query) = &self.query {
            target.push('?');
            target.push_str(query);
        }
        target
    }

    fn write_path(&self, out: &mut String) {
        match &self.path {
            Path::Opaque(path) => out.push_str(path),
            Path::Segments(segments) => {
                for segment in segments {
                    out.push('/');
                    out.push_str(segment);
                }
            }
        }
    }

    /// URL Standard §4.5 "URL serializing".
    fn serialize(&self) -> String {
        let mut out = format!("{}:", self.scheme);
        match &self.host {
            Some(host) => {
                out.push_str("//");
                if self.has_credentials() {
                    out.push_str(&self.username);
                    if !self.password.is_empty() {
                        out.push(':');
                        out.push_str(&self.password);
                    }
                    out.push('@');
                }
                out.push_str(host);
                if let Some(port) = self.port {
                    out.push_str(&format!(":{port}"));
                }
            }
            None => {
                if let Path::Segments(segments) = &self.path
                    && segments.len() > 1
                    && segments[0].is_empty()
                {
                    out.push_str("/.");
                }
            }
        }
        self.write_path(&mut out);
        if let Some(query) = &self.query {
            out.push('?');
            out.push_str(query);
        }
        if let Some(fragment) = &self.fragment {
            out.push('#');
            out.push_str(fragment);
        }
        out
    }

    fn is_special(&self) -> bool {
        is_special(&self.scheme)
    }

    /// URL Standard §4.4 "shorten a URL's path", without the `file:` exception.
    fn shorten_path(&mut self) {
        if let Path::Segments(segments) = &mut self.path {
            segments.pop();
        }
    }

    fn segments(&mut self) -> &mut Vec<String> {
        if let Path::Opaque(_) = self.path {
            self.path = Path::Segments(Vec::new());
        }
        match &mut self.path {
            Path::Segments(segments) => segments,
            Path::Opaque(_) => unreachable!(),
        }
    }
}

fn is_special(scheme: &str) -> bool {
    matches!(scheme, "http" | "https" | "ws" | "wss" | "ftp" | "file")
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        _ => None,
    }
}

// URL Standard §1.3 "percent-encode sets". Each one extends the one before.

fn in_c0_control_set(c: char) -> bool {
    !(' '..='~').contains(&c)
}

fn in_fragment_set(c: char) -> bool {
    in_c0_control_set(c) || matches!(c, ' ' | '"' | '<' | '>' | '`')
}

fn in_query_set(c: char) -> bool {
    in_c0_control_set(c) || matches!(c, ' ' | '"' | '#' | '<' | '>')
}

fn in_special_query_set(c: char) -> bool {
    in_query_set(c) || c == '\''
}

/// Chromium also encodes `|` in paths, which the standard does not.
fn in_path_set(c: char) -> bool {
    in_query_set(c) || matches!(c, '?' | '^' | '`' | '{' | '}' | '|')
}

fn in_userinfo_set(c: char) -> bool {
    in_path_set(c) || matches!(c, '/' | ':' | ';' | '=' | '@' | '[' | '\\' | ']')
}

/// Appends `c` to `out`, percent-encoding its UTF-8 bytes if it is in `set`.
fn encode(out: &mut String, c: char, set: fn(char) -> bool) {
    if !set(c) {
        out.push(c);
        return;
    }
    let mut bytes = [0; 4];
    for byte in c.encode_utf8(&mut bytes).bytes() {
        out.push_str(&format!("%{byte:02X}"));
    }
}

pub(crate) fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|&b| (b as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    out
}

/// URL Standard §3.5 "host parsing".
pub(super) fn parse_host(input: &str, special: bool) -> Result<String, UrlError> {
    if input.starts_with('[') {
        return Err(UrlError::Unsupported(format!("IPv6 addresses are not supported: {input}")));
    }
    if !special {
        // "opaque-host parser"
        let forbidden = |c: char| {
            matches!(
                c,
                '\0' | '\t'
                    | '\n'
                    | '\r'
                    | ' '
                    | '#'
                    | '/'
                    | ':'
                    | '<'
                    | '>'
                    | '?'
                    | '@'
                    | '['
                    | '\\'
                    | ']'
                    | '^'
                    | '|'
            )
        };
        if input.contains(forbidden) {
            return Err(UrlError::Invalid(format!("invalid host: {input}")));
        }
        let mut host = String::new();
        input.chars().for_each(|c| encode(&mut host, c, in_c0_control_set));
        return Ok(host);
    }

    let domain = String::from_utf8_lossy(&percent_decode(input)).into_owned();
    if !domain.is_ascii() {
        return Err(UrlError::Unsupported(format!(
            "non-ASCII hosts (IDNA) are not supported: {input}"
        )));
    }
    // For ASCII input, "domain to ASCII" only lowercases.
    let domain = domain.to_ascii_lowercase();
    let forbidden = |c: char| {
        c <= ' '
            || matches!(
                c,
                '#' | '/'
                    | ':'
                    | '<'
                    | '>'
                    | '?'
                    | '@'
                    | '['
                    | '\\'
                    | ']'
                    | '^'
                    | '|'
                    | '%'
                    | '\x7f'
            )
    };
    if domain.is_empty() || domain.contains(forbidden) {
        return Err(UrlError::Invalid(format!("invalid host: {input}")));
    }
    if ends_in_number(&domain) {
        return parse_ipv4(&domain);
    }
    Ok(domain)
}

/// URL Standard §3.5 "ends in a number checker".
fn ends_in_number(domain: &str) -> bool {
    let mut parts: Vec<&str> = domain.split('.').collect();
    if parts.last() == Some(&"") {
        if parts.len() == 1 {
            return false;
        }
        parts.pop();
    }
    let last = parts[parts.len() - 1];
    (!last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()))
        || parse_ipv4_number(last).is_some()
}

/// URL Standard §3.5 "IPv4 number parser".
fn parse_ipv4_number(input: &str) -> Option<u64> {
    if input.is_empty() {
        return None;
    }
    let (digits, radix) =
        if let Some(hex) = input.strip_prefix("0x").or_else(|| input.strip_prefix("0X")) {
            (hex, 16)
        } else if input.len() >= 2 && input.starts_with('0') {
            (&input[1..], 8)
        } else {
            (input, 10)
        };
    if digits.is_empty() {
        return Some(0);
    }
    if !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    // More digits than fit is a number that is too large, not a syntax error.
    Some(u64::from_str_radix(digits, radix).unwrap_or(u64::MAX))
}

/// URL Standard §3.5 "IPv4 parser", serialized as dotted decimal.
fn parse_ipv4(domain: &str) -> Result<String, UrlError> {
    let invalid = || UrlError::Invalid(format!("invalid IPv4 address: {domain}"));
    let mut parts: Vec<&str> = domain.split('.').collect();
    if parts.last() == Some(&"") {
        parts.pop();
    }
    if parts.len() > 4 {
        return Err(invalid());
    }
    let numbers: Vec<u64> = parts
        .iter()
        .map(|part| parse_ipv4_number(part))
        .collect::<Option<_>>()
        .ok_or_else(invalid)?;
    let (last, rest) = numbers.split_last().ok_or_else(invalid)?;
    if rest.iter().any(|&n| n > 255) || *last >= 256u64.pow(5 - numbers.len() as u32) {
        return Err(invalid());
    }
    let mut address = *last;
    for (i, n) in rest.iter().enumerate() {
        address += n * 256u64.pow(3 - i as u32);
    }
    Ok(format!(
        "{}.{}.{}.{}",
        address >> 24,
        (address >> 16) & 255,
        (address >> 8) & 255,
        address & 255
    ))
}

fn is_single_dot(segment: &str) -> bool {
    segment == "." || segment.eq_ignore_ascii_case("%2e")
}

fn is_double_dot(segment: &str) -> bool {
    matches!(segment.to_ascii_lowercase().as_str(), ".." | ".%2e" | "%2e." | "%2e%2e")
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    SchemeStart,
    Scheme,
    NoScheme,
    SpecialRelativeOrAuthority,
    PathOrAuthority,
    Relative,
    RelativeSlash,
    SpecialAuthoritySlashes,
    SpecialAuthorityIgnoreSlashes,
    Authority,
    Host,
    Port,
    PathStart,
    Path,
    OpaquePath,
    Query,
    Fragment,
}

/// Parses `input`, relative to `base` if it is not an absolute URL.
/// URL Standard §4.4 "basic URL parser", without a state override.
pub(crate) fn parse(input: &str, base: Option<&Url>) -> Result<Url, UrlError> {
    let fail = |reason: &str| Err(UrlError::Invalid(format!("{reason}: {input}")));
    let unsupported_file =
        || Err(UrlError::Unsupported(format!("file: URLs are not supported: {input}")));

    // Leading and trailing C0 controls and spaces, and all tabs and newlines, are dropped.
    let chars: Vec<char> = input
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();

    let mut url = Url {
        scheme: String::new(),
        username: String::new(),
        password: String::new(),
        host: None,
        port: None,
        path: Path::Segments(Vec::new()),
        query: None,
        fragment: None,
        href: String::new(),
    };
    let mut state = State::SchemeStart;
    let mut buffer = String::new();
    let mut at_sign_seen = false;
    let mut inside_brackets = false;
    let mut password_token_seen = false;
    // Signed so that "decrease pointer by 1" works at the start of the input.
    let mut pointer: isize = 0;

    loop {
        let c = usize::try_from(pointer).ok().and_then(|at| chars.get(at).copied());
        let remaining_starts_with = |expected: char| {
            usize::try_from(pointer + 1).ok().and_then(|at| chars.get(at).copied())
                == Some(expected)
        };
        let special = url.is_special();
        let before = pointer;

        match state {
            State::SchemeStart => match c {
                Some(c) if c.is_ascii_alphabetic() => {
                    buffer.push(c.to_ascii_lowercase());
                    state = State::Scheme;
                }
                _ => {
                    state = State::NoScheme;
                    pointer -= 1;
                }
            },
            State::Scheme => match c {
                Some(c) if c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.') => {
                    buffer.push(c.to_ascii_lowercase());
                }
                Some(':') => {
                    url.scheme = std::mem::take(&mut buffer);
                    if url.scheme == "file" {
                        return unsupported_file();
                    }
                    if url.is_special() {
                        state = match base {
                            Some(base) if base.scheme == url.scheme => {
                                State::SpecialRelativeOrAuthority
                            }
                            _ => State::SpecialAuthoritySlashes,
                        };
                    } else if remaining_starts_with('/') {
                        state = State::PathOrAuthority;
                        pointer += 1;
                    } else {
                        url.path = Path::Opaque(String::new());
                        state = State::OpaquePath;
                    }
                }
                _ => {
                    buffer.clear();
                    state = State::NoScheme;
                    pointer = 0;
                    continue;
                }
            },
            State::NoScheme => {
                let Some(base) = base else {
                    return fail("relative URL without a base");
                };
                match (&base.path, c) {
                    (Path::Opaque(_), Some('#')) => {
                        url.scheme = base.scheme.clone();
                        url.path = base.path.clone();
                        url.query = base.query.clone();
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    }
                    (Path::Opaque(_), _) => {
                        return fail("relative URL against a base that cannot be a base");
                    }
                    _ if base.scheme == "file" => return unsupported_file(),
                    _ => {
                        state = State::Relative;
                        pointer -= 1;
                    }
                }
            }
            State::SpecialRelativeOrAuthority => {
                if c == Some('/') && remaining_starts_with('/') {
                    state = State::SpecialAuthorityIgnoreSlashes;
                    pointer += 1;
                } else {
                    state = State::Relative;
                    pointer -= 1;
                }
            }
            State::PathOrAuthority => {
                if c == Some('/') {
                    state = State::Authority;
                } else {
                    state = State::Path;
                    pointer -= 1;
                }
            }
            State::Relative => {
                let base = base.expect("the relative state is only entered with a base");
                url.scheme = base.scheme.clone();
                let special = url.is_special();
                if c == Some('/') || (special && c == Some('\\')) {
                    state = State::RelativeSlash;
                } else {
                    url.username = base.username.clone();
                    url.password = base.password.clone();
                    url.host = base.host.clone();
                    url.port = base.port;
                    url.path = base.path.clone();
                    url.query = base.query.clone();
                    match c {
                        Some('?') => {
                            url.query = Some(String::new());
                            state = State::Query;
                        }
                        Some('#') => {
                            url.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                        Some(_) => {
                            url.query = None;
                            url.shorten_path();
                            state = State::Path;
                            pointer -= 1;
                        }
                        None => {}
                    }
                }
            }
            State::RelativeSlash => {
                if special && matches!(c, Some('/' | '\\')) {
                    state = State::SpecialAuthorityIgnoreSlashes;
                } else if c == Some('/') {
                    state = State::Authority;
                } else {
                    let base = base.expect("the relative slash state is only entered with a base");
                    url.username = base.username.clone();
                    url.password = base.password.clone();
                    url.host = base.host.clone();
                    url.port = base.port;
                    state = State::Path;
                    pointer -= 1;
                }
            }
            State::SpecialAuthoritySlashes => {
                state = State::SpecialAuthorityIgnoreSlashes;
                if c == Some('/') && remaining_starts_with('/') {
                    pointer += 1;
                } else {
                    pointer -= 1;
                }
            }
            State::SpecialAuthorityIgnoreSlashes => {
                if !matches!(c, Some('/' | '\\')) {
                    state = State::Authority;
                    pointer -= 1;
                }
            }
            State::Authority => match c {
                Some('@') => {
                    if at_sign_seen {
                        buffer.insert_str(0, "%40");
                    }
                    at_sign_seen = true;
                    for c in buffer.chars() {
                        if c == ':' && !password_token_seen {
                            password_token_seen = true;
                        } else if password_token_seen {
                            encode(&mut url.password, c, in_userinfo_set);
                        } else {
                            encode(&mut url.username, c, in_userinfo_set);
                        }
                    }
                    buffer.clear();
                }
                None | Some('/' | '?' | '#') => {
                    if at_sign_seen && buffer.is_empty() {
                        return fail("URL has credentials but no host");
                    }
                    pointer -= buffer.chars().count() as isize + 1;
                    buffer.clear();
                    state = State::Host;
                }
                Some('\\') if special => {
                    if at_sign_seen && buffer.is_empty() {
                        return fail("URL has credentials but no host");
                    }
                    pointer -= buffer.chars().count() as isize + 1;
                    buffer.clear();
                    state = State::Host;
                }
                Some(c) => buffer.push(c),
            },
            State::Host => {
                let ends =
                    matches!(c, None | Some('/' | '?' | '#')) || (special && c == Some('\\'));
                if c == Some(':') && !inside_brackets {
                    if buffer.is_empty() {
                        return fail("URL has no host");
                    }
                    url.host = Some(parse_host(&buffer, special)?);
                    buffer.clear();
                    state = State::Port;
                } else if ends {
                    pointer -= 1;
                    if special && buffer.is_empty() {
                        return fail("URL has no host");
                    }
                    url.host = Some(parse_host(&buffer, special)?);
                    buffer.clear();
                    state = State::PathStart;
                } else if let Some(c) = c {
                    inside_brackets = match c {
                        '[' => true,
                        ']' => false,
                        _ => inside_brackets,
                    };
                    buffer.push(c);
                }
            }
            State::Port => {
                let ends =
                    matches!(c, None | Some('/' | '?' | '#')) || (special && c == Some('\\'));
                match c {
                    Some(c) if c.is_ascii_digit() => buffer.push(c),
                    _ if ends => {
                        if !buffer.is_empty() {
                            let Ok(port) = buffer.parse::<u16>() else {
                                return fail("invalid port in URL");
                            };
                            url.port = (default_port(&url.scheme) != Some(port)).then_some(port);
                            buffer.clear();
                        }
                        state = State::PathStart;
                        pointer -= 1;
                    }
                    _ => return fail("invalid port in URL"),
                }
            }
            State::PathStart => {
                if special {
                    state = State::Path;
                    if !matches!(c, Some('/' | '\\')) {
                        pointer -= 1;
                    }
                } else {
                    match c {
                        Some('?') => {
                            url.query = Some(String::new());
                            state = State::Query;
                        }
                        Some('#') => {
                            url.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                        Some(c) => {
                            state = State::Path;
                            if c != '/' {
                                pointer -= 1;
                            }
                        }
                        None => {}
                    }
                }
            }
            State::Path => {
                let slash = c == Some('/') || (special && c == Some('\\'));
                if slash || matches!(c, None | Some('?' | '#')) {
                    if is_double_dot(&buffer) {
                        url.shorten_path();
                        if !slash {
                            url.segments().push(String::new());
                        }
                    } else if is_single_dot(&buffer) {
                        if !slash {
                            url.segments().push(String::new());
                        }
                    } else {
                        let segment = std::mem::take(&mut buffer);
                        url.segments().push(segment);
                    }
                    buffer.clear();
                    match c {
                        Some('?') => {
                            url.query = Some(String::new());
                            state = State::Query;
                        }
                        Some('#') => {
                            url.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                        _ => {}
                    }
                } else if let Some(c) = c {
                    encode(&mut buffer, c, in_path_set);
                }
            }
            State::OpaquePath => {
                let Path::Opaque(path) = &mut url.path else {
                    unreachable!("the opaque path state is entered with an opaque path")
                };
                match c {
                    Some('?') => {
                        url.query = Some(String::new());
                        state = State::Query;
                    }
                    Some('#') => {
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    }
                    Some(' ') => {
                        if remaining_starts_with('?') || remaining_starts_with('#') {
                            path.push_str("%20");
                        } else {
                            path.push(' ');
                        }
                    }
                    Some(c) => encode(path, c, in_c0_control_set),
                    None => {}
                }
            }
            State::Query => match c {
                Some('#') => {
                    url.fragment = Some(String::new());
                    state = State::Fragment;
                }
                Some(c) => {
                    let set = if special { in_special_query_set } else { in_query_set };
                    encode(url.query.get_or_insert_default(), c, set);
                }
                None => {}
            },
            State::Fragment => {
                if let Some(c) = c {
                    encode(url.fragment.get_or_insert_default(), c, in_fragment_set);
                }
            }
        }

        // At the end of the input, a state that stepped back is run again.
        if c.is_none() && pointer >= before {
            break;
        }
        pointer += 1;
    }

    url.href = url.serialize();
    Ok(url)
}

/// Parses a URL that is going to be fetched: only `http:` and `https:` URLs
/// without credentials can be.
pub(crate) fn parse_fetchable(input: &str, base: Option<&Url>) -> Result<Url, UrlError> {
    let url = parse(input, base)?;
    if !url.is_http() {
        return Err(UrlError::Unsupported(format!(
            "only http: and https: URLs are supported: {input}"
        )));
    }
    if url.has_credentials() {
        return Err(UrlError::Unsupported(format!(
            "URLs with credentials are not supported: {input}"
        )));
    }
    Ok(url)
}
