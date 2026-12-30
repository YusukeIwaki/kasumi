//! A minimal blocking HTTP/1.1 client: one GET per connection.
//! No redirects, cookies or TLS yet.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

use super::coding::Decoder;
use super::url::HttpUrl;

const TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) struct Response {
    pub status: u16,
    /// Header names are lowercased.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }
}

pub(crate) fn get(url: &HttpUrl) -> Result<Response, String> {
    fetch(url).map_err(|error| format!("GET {} failed: {error}", url.href))
}

fn fetch(url: &HttpUrl) -> std::io::Result<Response> {
    let mut stream = TcpStream::connect((url.host.as_str(), url.port))?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    write!(
        stream,
        "GET {} HTTP/1.1\r\n\
         Host: {}\r\n\
         User-Agent: kasumi/{}\r\n\
         Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n\
         Accept-Encoding: gzip, deflate\r\n\
         Connection: close\r\n\r\n",
        url.target,
        url.authority(),
        env!("CARGO_PKG_VERSION"),
    )?;

    let mut reader = BufReader::new(stream);
    loop {
        let mut response = read_head(&mut reader)?;
        // Informational responses are followed by the real one.
        if (100..200).contains(&response.status) {
            continue;
        }
        // RFC 9110 §8.4: the body is decoded as it arrives.
        let decoder = Decoder::for_coding(response.header("content-encoding")).map_err(invalid)?;
        response.body = match decoder {
            Some(mut decoder) => {
                let mut decode = |data: &[u8]| {
                    decoder
                        .push(data)
                        .map_err(|error| invalid(format!("content decoding failed: {error}")))
                };
                read_body(&mut reader, &response, &mut decode)?;
                decoder.finish()
            }
            None => {
                let mut body = Vec::new();
                read_body(&mut reader, &response, &mut |data| {
                    body.extend_from_slice(data);
                    Ok(())
                })?;
                body
            }
        };
        return Ok(response);
    }
}

fn read_head(reader: &mut impl BufRead) -> std::io::Result<Response> {
    // RFC 9112 §4: status-line = HTTP-version SP status-code SP [ reason-phrase ]
    let status_line = read_line(reader)?;
    let status = status_line
        .strip_prefix("HTTP/1.")
        .and_then(|rest| rest.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| invalid(format!("malformed status line: {status_line:?}")))?;

    let mut headers = Vec::new();
    loop {
        let line = read_line(reader)?;
        if line.is_empty() {
            break;
        }
        let (name, value) =
            line.split_once(':').ok_or_else(|| invalid(format!("malformed header: {line:?}")))?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    Ok(Response { status, headers, body: Vec::new() })
}

/// RFC 9112 §6.3: message body length. The body is handed to `sink` in the
/// pieces it arrives in.
fn read_body(
    reader: &mut impl BufRead,
    response: &Response,
    sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if response.status == 204 || response.status == 304 {
        return Ok(());
    }
    let chunked = response
        .header("transfer-encoding")
        .is_some_and(|value| value.to_ascii_lowercase().contains("chunked"));
    if chunked {
        // RFC 9112 §7.1: chunk = chunk-size [ chunk-ext ] CRLF chunk-data CRLF
        loop {
            let line = read_line(reader)?;
            let size = line.split(';').next().unwrap_or_default().trim();
            let size = u64::from_str_radix(size, 16)
                .map_err(|_| invalid(format!("malformed chunk size: {line:?}")))?;
            if size == 0 {
                return Ok(()); // Trailers, if any, are not needed.
            }
            read_exactly(reader, size, sink)?;
            read_line(reader)?;
        }
    } else if let Some(length) = response.header("content-length") {
        let length =
            length.parse().map_err(|_| invalid(format!("invalid Content-Length: {length:?}")))?;
        read_exactly(reader, length, sink)
    } else {
        read_exactly(reader, u64::MAX, sink).or_else(|error| match error.kind() {
            // The body ends when the server closes the connection.
            std::io::ErrorKind::UnexpectedEof => Ok(()),
            _ => Err(error),
        })
    }
}

/// Passes the next `length` bytes to `sink`.
fn read_exactly(
    reader: &mut impl BufRead,
    mut length: u64,
    sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    while length > 0 {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        let count = available.len().min(usize::try_from(length).unwrap_or(usize::MAX));
        sink(&available[..count])?;
        reader.consume(count);
        length -= count as u64;
    }
    Ok(())
}

/// Reads one line without its line terminator.
fn read_line(reader: &mut impl BufRead) -> std::io::Result<String> {
    let mut line = Vec::new();
    if reader.read_until(b'\n', &mut line)? == 0 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    while line.last().is_some_and(|byte| *byte == b'\n' || *byte == b'\r') {
        line.pop();
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

fn invalid(message: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}
