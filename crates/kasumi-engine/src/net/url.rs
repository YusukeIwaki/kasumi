//! A deliberately small subset of the WHATWG URL parser: absolute `http:` and
//! `https:` URLs without credentials or IPv6 literals. Everything else is
//! rejected, not guessed.

pub(crate) struct HttpUrl {
    /// `https:` rather than `http:`.
    pub secure: bool,
    pub host: String,
    pub port: u16,
    /// The request target: path and query, without the fragment.
    pub target: String,
    /// The serialized URL, including the fragment.
    pub href: String,
}

impl HttpUrl {
    pub fn scheme(&self) -> &'static str {
        if self.secure { "https" } else { "http" }
    }

    /// The value of the `Host` header: the port is left out when it is the
    /// scheme's default.
    pub fn authority(&self) -> String {
        if self.port == default_port(self.secure) {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

fn default_port(secure: bool) -> u16 {
    if secure { 443 } else { 80 }
}

pub(crate) fn parse_http(input: &str) -> Result<HttpUrl, String> {
    let input = input.trim_matches(|c: char| c <= ' ');
    let (secure, rest) = match strip_prefix_ignore_case(input, "http://") {
        Some(rest) => (false, rest),
        None => match strip_prefix_ignore_case(input, "https://") {
            Some(rest) => (true, rest),
            None => return Err(format!("only http: and https: URLs are supported: {input}")),
        },
    };

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    if authority.is_empty() || authority.contains(['@', '[']) {
        return Err(format!("unsupported URL authority: {input}"));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, "")) => (host, default_port(secure)),
        Some((host, port)) => {
            (host, port.parse().map_err(|_| format!("invalid port in URL: {input}"))?)
        }
        None => (authority, default_port(secure)),
    };
    let host = host.to_ascii_lowercase();

    let (before_fragment, fragment) = match tail.split_once('#') {
        Some((before, fragment)) => (before, Some(fragment)),
        None => (tail, None),
    };
    let target = match before_fragment {
        "" => "/".to_owned(),
        query if query.starts_with('?') => format!("/{query}"),
        path => path.to_owned(),
    };

    let mut url = HttpUrl { secure, host, port, target, href: String::new() };
    url.href = format!("{}://{}{}", url.scheme(), url.authority(), url.target);
    if let Some(fragment) = fragment {
        url.href.push('#');
        url.href.push_str(fragment);
    }
    Ok(url)
}

fn strip_prefix_ignore_case<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    let head = input.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &input[prefix.len()..])
}

/// Resolves `reference` against `base` (RFC 3986 §5.2, for http and https URLs).
pub(crate) fn resolve(base: &HttpUrl, reference: &str) -> Result<HttpUrl, String> {
    let reference = reference.trim_matches(|c: char| c <= ' ');
    let origin = format!("{}://{}", base.scheme(), base.authority());
    let (base_path, _) = base.target.split_once('?').unwrap_or((&base.target, ""));
    let absolute = if strip_prefix_ignore_case(reference, "http:").is_some()
        || strip_prefix_ignore_case(reference, "https:").is_some()
        || reference.contains("://")
    {
        reference.to_owned()
    } else if let Some(rest) = reference.strip_prefix("//") {
        format!("{}://{rest}", base.scheme())
    } else if reference.starts_with('/') {
        format!("{origin}{}", remove_dot_segments(reference))
    } else if reference.is_empty() || reference.starts_with('#') {
        format!("{origin}{}{reference}", base.target)
    } else if reference.starts_with('?') {
        format!("{origin}{base_path}{reference}")
    } else {
        let directory = &base_path[..=base_path.rfind('/').unwrap_or(0)];
        format!("{origin}{}", remove_dot_segments(&format!("{directory}{reference}")))
    };
    parse_http(&absolute)
}

/// RFC 3986 §5.2.4, applied to the path part of `target`.
fn remove_dot_segments(target: &str) -> String {
    let end = target.find(['?', '#']).unwrap_or(target.len());
    let (path, rest) = target.split_at(end);
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/').skip(1) {
        match segment {
            "." => {}
            ".." => {
                segments.pop();
            }
            _ => segments.push(segment),
        }
    }
    let trailing = if path.ends_with("/.") || path.ends_with("/..") { "/" } else { "" };
    format!("/{}{trailing}{rest}", segments.join("/"))
}
