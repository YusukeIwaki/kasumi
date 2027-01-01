//! An HTTP/1.1 client that never blocks: requests are started, and their
//! responses are collected from [`Client::wait`], where the engine thread sleeps.
//!
//! Connections are kept alive and reused, at most [`PER_HOST`] per host.
//! Redirects and cookies are the business of who makes the requests.

use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::time::{Duration, Instant};

use kasumi_tls::{ConnectionId, Reactor, Security};

use super::coding::Decoder;
use super::url::Url;
use crate::user_agent;

/// For as good as ever: the "deadline" of a response that is streamed.
const UNHURRIED: Duration = Duration::from_secs(10 * 365 * 24 * 60 * 60);

/// How long a request may make no progress before it fails.
const TIMEOUT: Duration = Duration::from_secs(30);

/// How long a connection is kept for reuse after its last response, unless
/// `KASUMI_IDLE_CONNECTION_MS` says otherwise. Chromium keeps a used
/// connection for five minutes.
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Connections per host and port, as in Chromium.
const PER_HOST: usize = 6;

pub(crate) struct Response {
    pub status: u16,
    /// The reason phrase of the status line: `Not Found`.
    pub status_text: String,
    /// Header names are lowercased.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }
}

/// Identifies a request from [`Client::get`] until its outcome is delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RequestId(u64);

/// A part of a response that is delivered as it arrives ([`Client::stream`]).
pub(crate) enum Part {
    /// The status and the headers. The body follows.
    Head(Response),
    /// More of the body, with its content coding undone.
    Body(Vec<u8>),
}

/// The outcome of a request: the response, or why there is none.
pub(crate) type Outcome = (RequestId, Result<Response, String>);

/// Plain HTTP proxies, selected by the destination scheme.
#[derive(Clone, Debug, Default)]
pub struct ProxyConfig {
    pub http: Option<(String, u16)>,
    pub https: Option<(String, u16)>,
    pub bypass: Vec<String>,
}

impl ProxyConfig {
    /// Parses a host with an optional port, using the same host rules as HTTP URLs.
    pub fn endpoint(value: &str, default_port: u16) -> Option<(String, u16)> {
        let (host, port) = match value.split_once(':') {
            Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => {
                (host, port.parse().ok()?)
            }
            Some(_) => return None,
            None => (value, default_port),
        };
        if host.is_empty() {
            return None;
        }
        Some((super::url::parse_host(host, true).ok()?, port))
    }

    fn for_url(&self, url: &Url) -> Option<(String, u16)> {
        let proxy = if url.secure() { &self.https } else { &self.http };
        let proxy = proxy.as_ref()?;
        for pattern in &self.bypass {
            let pattern = pattern.to_ascii_lowercase();
            let suffix = pattern.strip_prefix("*.").or_else(|| pattern.strip_prefix('.'));
            if pattern == "*"
                || pattern == url.host()
                || pattern == url.authority()
                || suffix.is_some_and(|domain| {
                    url.host() == domain
                        || url
                            .host()
                            .strip_suffix(domain)
                            .is_some_and(|prefix| prefix.ends_with('.'))
                })
            {
                return None;
            }
        }
        Some(proxy.clone())
    }
}

/// What connections are pooled by: they can be shared by requests that agree on all of it.
type Origin = (Security, String, u16, Option<(String, u16)>);

/// One request and the progress of its response.
struct Exchange {
    id: RequestId,
    origin: Origin,
    href: String,
    request: Vec<u8>,
    sent: usize,
    parser: Parser,
    /// When the exchange fails unless it makes progress before.
    deadline: Instant,
    /// The response is delivered in parts, as it arrives.
    streamed: bool,
    /// Sending the request twice does no more than sending it once (RFC 9110 §9.2.2).
    idempotent: bool,
    /// The request was already sent again after a new connection failed it.
    resent: bool,
}

struct Tunnel {
    request: Vec<u8>,
    /// Restore the origin request's response framing after CONNECT.
    head: bool,
}

struct Connection {
    tunnel: Option<Tunnel>,
    origin: Origin,
    exchange: Option<Exchange>,
    /// Since when the connection has been waiting for another request.
    idle_since: Option<Instant>,
    /// An earlier exchange completed on this connection. The server may have
    /// closed it since, which only shows when it is used again.
    reused: bool,
}

#[derive(Default)]
struct Host {
    /// Open connections, busy or idle.
    connections: usize,
    idle: Vec<ConnectionId>,
    /// Requests waiting for a connection, oldest first.
    queue: VecDeque<Exchange>,
}

pub(crate) struct Client {
    reactor: Reactor,
    pub proxy: ProxyConfig,
    hosts: HashMap<Origin, Host>,
    connections: HashMap<ConnectionId, Connection>,
    next_request: u64,
    /// Outcomes not yet returned from `wait`.
    done: Vec<Outcome>,
    /// The parts of streamed responses that nobody has taken yet.
    parts: Vec<(RequestId, Part)>,
    /// Whether `https:` requests go ahead when the server's certificate cannot be trusted.
    pub accept_insecure_certificates: bool,
    /// How long a connection is kept open for another request.
    pub idle_timeout: Duration,
    /// Hosts that are reached at another name or address than their own:
    /// what a name must be or, after `*.`, end with, and where to connect
    /// instead. For tests, which have no name server (`KASUMI_RESOLVE`).
    pub resolve: Vec<(String, String)>,
}

impl Client {
    pub fn new(reactor: Reactor) -> Client {
        Client {
            reactor,
            proxy: ProxyConfig::default(),
            hosts: HashMap::new(),
            connections: HashMap::new(),
            next_request: 0,
            done: Vec::new(),
            parts: Vec::new(),
            accept_insecure_certificates: false,
            idle_timeout: IDLE_TIMEOUT,
            resolve: Vec::new(),
        }
    }

    /// Starts a request. `headers` come after the ones every request has
    /// (`Host`, `User-Agent`, `Accept-Encoding`); `Content-Length` is added.
    /// The outcome is delivered by [`Client::wait`].
    pub fn request(
        &mut self,
        method: &str,
        url: &Url,
        headers: &[(String, String)],
        body: &[u8],
    ) -> RequestId {
        self.start(method, url, headers, body, false)
    }

    /// Like [`Client::request`], but the response is delivered as it
    /// arrives: its head and the pieces of its body are had from
    /// [`Client::take_parts`] after every `wait`, and the outcome that `wait`
    /// delivers in the end has the same head and no body. Once the head has
    /// arrived the response may take as long as it likes.
    pub fn stream(
        &mut self,
        method: &str,
        url: &Url,
        headers: &[(String, String)],
        body: &[u8],
    ) -> RequestId {
        self.start(method, url, headers, body, true)
    }

    /// The parts of streamed responses that have arrived since the last call.
    pub fn take_parts(&mut self) -> Vec<(RequestId, Part)> {
        std::mem::take(&mut self.parts)
    }

    fn start(
        &mut self,
        method: &str,
        url: &Url,
        headers: &[(String, String)],
        body: &[u8],
        streamed: bool,
    ) -> RequestId {
        self.next_request += 1;
        let id = RequestId(self.next_request);
        let proxy = self.proxy.for_url(url);
        // RFC 9112 §3.2.2: only plain HTTP to a proxy uses absolute-form.
        let target = if proxy.is_some() && !url.secure() {
            format!("{}{}", url.origin(), url.target())
        } else {
            url.target()
        };
        let mut request = format!(
            "{method} {} HTTP/1.1\r\n\
             Host: {}\r\n\
             User-Agent: {}\r\n\
             Accept-Encoding: gzip, deflate\r\n",
            target,
            url.authority(),
            user_agent::user_agent(),
        );
        // UA Client Hints §4.1: the low-entropy hints go with every request
        // to a trustworthy origin. The others would have to be asked for
        // with `Accept-CH`, which is not followed.
        if url.trustworthy() {
            request.push_str(&format!(
                "Sec-CH-UA: {}\r\nSec-CH-UA-Mobile: {}\r\nSec-CH-UA-Platform: \"{}\"\r\n",
                user_agent::sec_ch_ua(),
                if user_agent::MOBILE { "?1" } else { "?0" },
                user_agent::PLATFORM,
            ));
        }
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        // RFC 9110 §8.6: a method that defines a body announces its length even when empty.
        if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        let mut request = request.into_bytes();
        request.extend_from_slice(body);
        let security = if url.secure() {
            Security::Tls { verify: !self.accept_insecure_certificates }
        } else {
            Security::Plain
        };
        self.dispatch(Exchange {
            id,
            origin: (security, url.host().to_owned(), url.port(), proxy),
            href: url.href.clone(),
            request,
            sent: 0,
            parser: Parser { head: method == "HEAD", ..Parser::default() },
            deadline: Instant::now() + TIMEOUT,
            streamed,
            idempotent: matches!(method, "GET" | "HEAD" | "OPTIONS" | "PUT" | "DELETE"),
            resent: false,
        });
        id
    }

    /// Abandons a request: its outcome will not be delivered.
    pub fn cancel(&mut self, id: RequestId) {
        for host in self.hosts.values_mut() {
            host.queue.retain(|exchange| exchange.id != id);
        }
        let busy = self.connections.iter().find_map(|(connection, state)| {
            state.exchange.as_ref().is_some_and(|exchange| exchange.id == id).then_some(*connection)
        });
        if let Some(connection) = busy {
            // The response would still arrive on it, so the connection cannot be reused.
            self.discard(connection);
        }
    }

    /// Sleeps until a response completes, the reactor is woken or `timeout`
    /// passes, and appends the outcomes of the requests that ended to `done`.
    pub fn wait(&mut self, timeout: Option<Duration>, done: &mut Vec<Outcome>) {
        let now = Instant::now();
        let idle_timeout = self.idle_timeout;
        let idle_ends = self.connections.values().filter_map(|connection| connection.idle_since);
        let deadline = self
            .exchanges()
            .map(|exchange| exchange.deadline)
            .chain(idle_ends.map(|since| since + idle_timeout))
            .min();
        let timeout = match (timeout, deadline.map(|at| at.saturating_duration_since(now))) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let mut ready = Vec::new();
        self.reactor.wait(timeout, &mut ready);
        for connection in ready {
            self.drive(connection);
        }

        let now = Instant::now();
        let expired: Vec<ConnectionId> = self
            .connections
            .iter()
            .filter(|(_, state)| state.exchange.as_ref().is_some_and(|e| e.deadline <= now))
            .map(|(connection, _)| *connection)
            .collect();
        for connection in expired {
            if let Some(exchange) = self.discard(connection) {
                self.done.push(failure(&exchange, "timed out"));
            }
        }
        let unused: Vec<ConnectionId> = self
            .connections
            .iter()
            .filter(|(_, state)| state.idle_since.is_some_and(|since| since + idle_timeout <= now))
            .map(|(connection, _)| *connection)
            .collect();
        for connection in unused {
            self.discard(connection);
        }
        done.append(&mut self.done);
    }

    fn exchanges(&self) -> impl Iterator<Item = &Exchange> {
        self.connections.values().filter_map(|connection| connection.exchange.as_ref())
    }

    /// Gives the exchange a connection, or queues it until one is free.
    fn dispatch(&mut self, mut exchange: Exchange) {
        let host = self.hosts.entry(exchange.origin.clone()).or_default();
        if let Some(connection) = host.idle.pop() {
            if let Some(state) = self.connections.get_mut(&connection) {
                state.exchange = Some(exchange);
                state.idle_since = None;
            }
            // An idle connection is writable; nothing will announce that.
            self.drive(connection);
        } else if host.connections < PER_HOST {
            host.connections += 1;
            let (security, server, server_port, proxy) = &exchange.origin;
            let (host, port) =
                proxy.as_ref().map_or((server, server_port), |(name, port)| (name, port));
            let rule = self.resolve.iter().find(|(pattern, _)| match pattern.strip_prefix("*.") {
                Some(suffix) => host.strip_suffix(suffix).is_some_and(|rest| rest.ends_with('.')),
                None => pattern == host,
            });
            let address = rule.map_or(host.as_str(), |(_, address)| address.as_str());
            let mut tunnel = None;
            let connection = if let (Some(_), Security::Tls { verify }) = (proxy, security) {
                let (connection, needs_connect) =
                    self.reactor.open_tunnel((address, *port), (server, *server_port), *verify);
                if needs_connect {
                    // RFC 9110 §9.3.6: CONNECT always carries an explicit port.
                    let authority = format!("{server}:{server_port}");
                    let request =
                        format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
                    tunnel =
                        Some(Tunnel { request: request.into_bytes(), head: exchange.parser.head });
                    exchange.parser.head = true;
                }
                connection
            } else {
                self.reactor.open(address, *port, *security)
            };
            let origin = exchange.origin.clone();
            self.connections.insert(
                connection,
                Connection {
                    tunnel,
                    origin,
                    exchange: Some(exchange),
                    idle_since: None,
                    reused: false,
                },
            );
        } else {
            host.queue.push_back(exchange);
        }
    }

    /// Moves the connection's exchange as far as it goes without waiting.
    fn drive(&mut self, connection: ConnectionId) {
        let mut buffer = [0; 16 * 1024];
        loop {
            let Some(state) = self.connections.get_mut(&connection) else { return };
            let Some(exchange) = &mut state.exchange else {
                // Nothing is expected on an idle connection: whatever happens
                // on it (usually the server closing it) makes it unusable.
                match self.reactor.read(connection, &mut buffer) {
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                    _ => {
                        self.discard(connection);
                    }
                }
                return;
            };

            let mut error = None;
            let request = state.tunnel.as_ref().map_or(&exchange.request, |t| &t.request);
            while exchange.sent < request.len() {
                match self.reactor.write(connection, &request[exchange.sent..]) {
                    Ok(count) => {
                        exchange.sent += count;
                        exchange.deadline = Instant::now() + TIMEOUT;
                    }
                    Err(failed) if failed.kind() == ErrorKind::WouldBlock => break,
                    Err(failed) => {
                        error = Some(failed.to_string());
                        break;
                    }
                }
            }

            let mut complete = false;
            while error.is_none() && !complete {
                match self.reactor.read(connection, &mut buffer) {
                    Ok(0) => match exchange.parser.end() {
                        Ok(()) => complete = true,
                        Err(reason) => error = Some(reason),
                    },
                    Ok(count) => {
                        exchange.deadline = Instant::now() + TIMEOUT;
                        match exchange.parser.feed(&buffer[..count]) {
                            Ok(finished) => complete = finished,
                            Err(reason) => error = Some(reason),
                        }
                        if state.tunnel.is_none() && exchange.streamed {
                            let id = exchange.id;
                            let parts = exchange.parser.take_parts();
                            // A stream may pause for as long as it likes.
                            if exchange.parser.announced {
                                exchange.deadline = Instant::now() + UNHURRIED;
                            }
                            self.parts.extend(parts.into_iter().map(|part| (id, part)));
                        }
                    }
                    Err(failed) if failed.kind() == ErrorKind::WouldBlock => return,
                    Err(failed) => error = Some(failed.to_string()),
                }
            }

            if let Some(reason) = error {
                // The server closed a kept-alive connection just as it was
                // reused (RFC 9112 §9.3.1): the request is sent again.
                let stale = state.reused;
                // A new connection can be lost too, when this thread was too
                // busy to go on with it for longer than the other side waits.
                // That is tried once more, if it cannot do anything twice.
                let lost = !exchange.resent
                    && state.tunnel.is_none()
                    && (exchange.sent == 0 || exchange.idempotent);
                let retry = !exchange.parser.started() && (stale || lost);
                let Some(mut exchange) = self.discard(connection) else { return };
                if retry {
                    exchange.resent |= !stale;
                    exchange.sent = 0;
                    exchange.parser = Parser { head: exchange.parser.head, ..Parser::default() };
                    exchange.deadline = Instant::now() + TIMEOUT;
                    self.dispatch(exchange);
                } else {
                    self.done.push(failure(&exchange, &reason));
                }
                return;
            }

            if let Some(tunnel) = state.tunnel.take() {
                let status = exchange.parser.response.status;
                if !(200..300).contains(&status)
                    || exchange.sent != tunnel.request.len()
                    || !exchange.parser.pending.is_empty()
                {
                    self.done.push(failure(exchange, &format!("proxy CONNECT failed ({status})")));
                    self.discard(connection);
                    return;
                }
                let Security::Tls { verify } = state.origin.0 else { unreachable!() };
                self.reactor.start_tls(connection, &state.origin.1, verify);
                exchange.sent = 0;
                exchange.parser = Parser { head: tunnel.head, ..Parser::default() };
                continue;
            }

            let reusable = exchange.parser.reusable();
            let Some(mut exchange) = state.exchange.take() else { return };
            if exchange.streamed {
                // What is left of the body goes out as its last part.
                let parts = exchange.parser.take_parts();
                self.parts.extend(parts.into_iter().map(|part| (exchange.id, part)));
                let mut response = exchange.parser.finish();
                if !response.body.is_empty() {
                    let rest = std::mem::take(&mut response.body);
                    self.parts.push((exchange.id, Part::Body(rest)));
                }
                self.done.push((exchange.id, Ok(response)));
            } else {
                self.done.push((exchange.id, Ok(exchange.parser.finish())));
            }
            if !reusable {
                self.discard(connection);
                return;
            }
            state.reused = true;
            let host = self.hosts.entry(state.origin.clone()).or_default();
            match host.queue.pop_front() {
                // Loop to start the next exchange on this connection.
                Some(next) => state.exchange = Some(next),
                None => {
                    host.idle.push(connection);
                    state.idle_since = Some(Instant::now());
                    return;
                }
            }
        }
    }

    /// Closes a connection, and returns the exchange that was on it. Queued
    /// requests of the same host take the freed place.
    fn discard(&mut self, connection: ConnectionId) -> Option<Exchange> {
        self.reactor.close(connection);
        let state = self.connections.remove(&connection)?;
        if let Some(host) = self.hosts.get_mut(&state.origin) {
            host.connections -= 1;
            host.idle.retain(|idle| *idle != connection);
            if let Some(next) = host.queue.pop_front() {
                self.dispatch(next);
            } else if host.connections == 0 {
                self.hosts.remove(&state.origin);
            }
        }
        state.exchange
    }
}

fn failure(exchange: &Exchange, reason: &str) -> Outcome {
    (exchange.id, Err(format!("the request for {} failed: {reason}", exchange.href)))
}

#[derive(Default)]
enum Stage {
    #[default]
    StatusLine,
    Headers,
    /// A body of known length; the count is what is still missing.
    Sized(usize),
    ChunkSize,
    ChunkData(usize),
    /// The line break after a chunk's data.
    ChunkEnd,
    Trailers,
    /// The body ends when the connection closes.
    UntilClose,
    Done,
}

/// Parses a response from the bytes of a connection, as they arrive.
struct Parser {
    stage: Stage,
    /// Bytes received and not yet consumed.
    pending: Vec<u8>,
    response: Response,
    /// Undoes the content coding of the body, if it has one.
    decoder: Option<Decoder>,
    /// The connection can carry another exchange after this response.
    persistent: bool,
    /// The response answers a HEAD request: it has headers and no body.
    head: bool,
    /// The head has been handed out ([`Parser::take_parts`]).
    announced: bool,
    /// How much of what the decoder has produced has been handed out.
    emitted: usize,
}

impl Default for Parser {
    fn default() -> Self {
        Parser {
            stage: Stage::default(),
            pending: Vec::new(),
            response: Response {
                status: 0,
                status_text: String::new(),
                headers: Vec::new(),
                body: Vec::new(),
            },
            decoder: None,
            persistent: false,
            head: false,
            announced: false,
            emitted: 0,
        }
    }
}

impl Parser {
    /// Whether any part of a response has arrived.
    fn started(&self) -> bool {
        !matches!(self.stage, Stage::StatusLine) || !self.pending.is_empty()
    }

    fn reusable(&self) -> bool {
        self.persistent && self.pending.is_empty()
    }

    /// The complete response. Of a streamed one, what `take_parts` has not
    /// handed out.
    fn finish(mut self) -> Response {
        if let Some(decoder) = self.decoder {
            let mut body = decoder.finish();
            body.drain(..self.emitted);
            self.response.body = body;
        }
        self.response
    }

    /// What has arrived of the response since the last call: its head, once
    /// it is complete, and what there is of the body.
    fn take_parts(&mut self) -> Vec<Part> {
        let mut parts = Vec::new();
        if matches!(self.stage, Stage::StatusLine | Stage::Headers) {
            return parts;
        }
        if !self.announced {
            self.announced = true;
            parts.push(Part::Head(Response {
                status: self.response.status,
                status_text: self.response.status_text.clone(),
                headers: self.response.headers.clone(),
                body: Vec::new(),
            }));
        }
        let body = match &self.decoder {
            Some(decoder) => {
                let decoded = decoder.decoded();
                let fresh = decoded[self.emitted..].to_vec();
                self.emitted = decoded.len();
                fresh
            }
            None => std::mem::take(&mut self.response.body),
        };
        if !body.is_empty() {
            parts.push(Part::Body(body));
        }
        parts
    }

    /// RFC 9110 §8.4: the body is decoded as it arrives.
    fn body(&mut self, from: usize, to: usize) -> Result<(), String> {
        let data = &self.pending[from..to];
        match &mut self.decoder {
            Some(decoder) => {
                decoder.push(data).map_err(|error| format!("content decoding failed: {error}"))
            }
            None => {
                self.response.body.extend_from_slice(data);
                Ok(())
            }
        }
    }

    /// The connection was closed by the server.
    fn end(&mut self) -> Result<(), String> {
        match self.stage {
            Stage::UntilClose | Stage::Done => Ok(()),
            _ => Err("the connection was closed before the response was complete".into()),
        }
    }

    /// Consumes more of the response. Returns whether it is complete.
    fn feed(&mut self, bytes: &[u8]) -> Result<bool, String> {
        self.pending.extend_from_slice(bytes);
        let mut consumed = 0;
        let result = self.advance(&mut consumed);
        self.pending.drain(..consumed);
        result
    }

    fn advance(&mut self, at: &mut usize) -> Result<bool, String> {
        loop {
            match self.stage {
                Stage::StatusLine => {
                    let Some(line) = take_line(&self.pending, at) else { return Ok(false) };
                    // RFC 9112 §4: status-line = HTTP-version SP status-code SP [ reason-phrase ]
                    let mut parts = line.splitn(3, ' ');
                    let version = parts.next().unwrap_or_default();
                    let status = parts.next().and_then(|code| code.parse().ok());
                    let (true, Some(status)) = (version.starts_with("HTTP/1."), status) else {
                        return Err(format!("malformed status line: {line:?}"));
                    };
                    self.response.status = status;
                    self.response.status_text = parts.next().unwrap_or_default().to_owned();
                    self.persistent = version == "HTTP/1.1";
                    self.stage = Stage::Headers;
                }
                Stage::Headers => {
                    let Some(line) = take_line(&self.pending, at) else { return Ok(false) };
                    if !line.is_empty() {
                        let (name, value) = line
                            .split_once(':')
                            .ok_or_else(|| format!("malformed header: {line:?}"))?;
                        self.response
                            .headers
                            .push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
                        continue;
                    }
                    self.stage = self.body_framing()?;
                }
                Stage::Sized(missing) => {
                    let count = missing.min(self.pending.len() - *at);
                    self.body(*at, *at + count)?;
                    *at += count;
                    if count < missing {
                        self.stage = Stage::Sized(missing - count);
                        return Ok(false);
                    }
                    self.stage = Stage::Done;
                }
                Stage::ChunkSize => {
                    // RFC 9112 §7.1: chunk = chunk-size [ chunk-ext ] CRLF chunk-data CRLF
                    let Some(line) = take_line(&self.pending, at) else { return Ok(false) };
                    let size = line.split(';').next().unwrap_or_default().trim();
                    let size = usize::from_str_radix(size, 16)
                        .map_err(|_| format!("malformed chunk size: {line:?}"))?;
                    self.stage = if size == 0 { Stage::Trailers } else { Stage::ChunkData(size) };
                }
                Stage::ChunkData(missing) => {
                    let count = missing.min(self.pending.len() - *at);
                    self.body(*at, *at + count)?;
                    *at += count;
                    if count < missing {
                        self.stage = Stage::ChunkData(missing - count);
                        return Ok(false);
                    }
                    self.stage = Stage::ChunkEnd;
                }
                Stage::ChunkEnd => {
                    if take_line(&self.pending, at).is_none() {
                        return Ok(false);
                    }
                    self.stage = Stage::ChunkSize;
                }
                Stage::Trailers => {
                    // Trailer fields are not needed; skip up to the empty line.
                    let Some(line) = take_line(&self.pending, at) else { return Ok(false) };
                    if line.is_empty() {
                        self.stage = Stage::Done;
                    }
                }
                Stage::UntilClose => {
                    self.body(*at, self.pending.len())?;
                    *at = self.pending.len();
                    return Ok(false);
                }
                Stage::Done => return Ok(true),
            }
        }
    }

    /// RFC 9112 §6.3: message body length. Called at the end of the headers.
    fn body_framing(&mut self) -> Result<Stage, String> {
        let status = self.response.status;
        if (100..200).contains(&status) {
            // Informational responses are followed by the real one.
            self.response.headers.clear();
            return Ok(Stage::StatusLine);
        }
        let has_token = |name: &str, token: &str| {
            self.response
                .header(name)
                .is_some_and(|value| value.to_ascii_lowercase().contains(token))
        };
        if has_token("connection", "close") {
            self.persistent = false;
        }
        self.decoder = Decoder::for_headers(&self.response.headers);
        if status == 204 || status == 304 || self.head {
            return Ok(Stage::Done);
        }
        if has_token("transfer-encoding", "chunked") {
            return Ok(Stage::ChunkSize);
        }
        if let Some(length) = self.response.header("content-length") {
            let length: usize =
                length.parse().map_err(|_| format!("invalid Content-Length: {length:?}"))?;
            return Ok(if length == 0 { Stage::Done } else { Stage::Sized(length) });
        }
        self.persistent = false;
        Ok(Stage::UntilClose)
    }
}

/// Takes one line, without its terminator, from `bytes` at `*at`, if a whole
/// line is there.
fn take_line(bytes: &[u8], at: &mut usize) -> Option<String> {
    let length = bytes[*at..].iter().position(|byte| *byte == b'\n')?;
    let line = &bytes[*at..*at + length];
    *at += length + 1;
    Some(String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)).into_owned())
}
