//! A deliberately small subset of the WHATWG URL parser: absolute `http:` URLs
//! without credentials or IPv6 literals. Everything else is rejected, not guessed.

pub(crate) struct HttpUrl {
    pub host: String,
    pub port: u16,
    /// The request target: path and query, without the fragment.
    pub target: String,
    /// The serialized URL, including the fragment.
    pub href: String,
}

impl HttpUrl {
    /// The value of the `Host` header.
    pub fn authority(&self) -> String {
        if self.port == 80 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

pub(crate) fn parse_http(input: &str) -> Result<HttpUrl, String> {
    let input = input.trim_matches(|c: char| c <= ' ');
    let rest = strip_prefix_ignore_case(input, "http://")
        .ok_or_else(|| format!("only http: URLs are supported: {input}"))?;

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    if authority.is_empty() || authority.contains(['@', '[']) {
        return Err(format!("unsupported URL authority: {input}"));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, "")) => (host, 80),
        Some((host, port)) => (
            host,
            port.parse()
                .map_err(|_| format!("invalid port in URL: {input}"))?,
        ),
        None => (authority, 80),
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

    let mut url = HttpUrl {
        host,
        port,
        target,
        href: String::new(),
    };
    url.href = format!("http://{}{}", url.authority(), url.target);
    if let Some(fragment) = fragment {
        url.href.push('#');
        url.href.push_str(fragment);
    }
    Ok(url)
}

fn strip_prefix_ignore_case<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    let head = input.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &input[prefix.len()..])
}
