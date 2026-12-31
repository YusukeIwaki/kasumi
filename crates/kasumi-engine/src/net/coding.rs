//! Content codings (RFC 9110 §8.4.1): gzip and deflate.
//!
//! What is accepted follows Chromium, as observed with the http-compression
//! fixture:
//! - a stream that ends early yields what was decoded so far, without an error
//! - the checksum after the data is not verified
//! - "deflate" may or may not have a zlib header
//! - a coding with an unknown name leaves the body as it is

use crate::inflate::Inflater;

pub(crate) struct Decoder(Vec<Layer>);

struct Layer {
    container: Container,
    /// Input held back until the header of the container is complete.
    header: Option<Vec<u8>>,
    inflater: Inflater,
}

#[derive(Clone, Copy)]
enum Container {
    Gzip,
    /// A zlib stream (RFC 1950) or a bare DEFLATE stream.
    Deflate,
}

impl Decoder {
    /// RFC 9110 §8.4: undo codings in reverse application order, including
    /// across repeated fields. An unknown coding leaves the whole body alone.
    pub(crate) fn for_headers(headers: &[(String, String)]) -> Option<Self> {
        let mut layers = Vec::new();
        for (_, value) in headers.iter().rev().filter(|(name, _)| name == "content-encoding") {
            for coding in value.rsplit(',').map(str::trim) {
                let container = match coding.to_ascii_lowercase().as_str() {
                    "gzip" | "x-gzip" => Container::Gzip,
                    "deflate" => Container::Deflate,
                    _ => return None,
                };
                layers.push(Layer {
                    container,
                    header: Some(Vec::new()),
                    inflater: Inflater::new(),
                });
            }
        }
        (!layers.is_empty()).then_some(Self(layers))
    }

    pub(crate) fn push(&mut self, data: &[u8]) -> Result<(), String> {
        let mut chunk = data;
        for layer in &mut self.0 {
            let start = layer.inflater.output().len();
            layer.push(chunk)?;
            // Matches may refer to older bytes, but only pass new output on.
            chunk = &layer.inflater.output()[start..];
            if chunk.is_empty() {
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn decoded(&self) -> &[u8] {
        self.0.last().unwrap().inflater.output()
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.0.pop().unwrap().inflater.into_output()
    }
}

impl Layer {
    fn push(&mut self, data: &[u8]) -> Result<(), String> {
        let Some(mut pending) = self.header.take() else {
            return self.inflater.push(data).map_err(str::to_owned);
        };
        pending.extend_from_slice(data);
        let skip = match self.container {
            Container::Gzip => gzip_header_length(&pending)?,
            Container::Deflate => zlib_header_length(&pending),
        };
        match skip {
            Some(skip) => self.inflater.push(&pending[skip..]).map_err(str::to_owned),
            None => {
                self.header = Some(pending);
                Ok(())
            }
        }
    }
}

/// RFC 1952 §2.3. Returns `None` while the header is incomplete.
fn gzip_header_length(data: &[u8]) -> Result<Option<usize>, String> {
    const FHCRC: u8 = 2;
    const FEXTRA: u8 = 4;
    const FNAME: u8 = 8;
    const FCOMMENT: u8 = 16;

    if !data.starts_with(&[0x1f, 0x8b, 8][..data.len().min(3)]) {
        return Err("not a gzip stream".to_owned());
    }
    if data.len() < 10 {
        return Ok(None);
    }
    let flags = data[3];
    let mut length = 10;
    if flags & FEXTRA != 0 {
        let Some(size) = data.get(length..length + 2) else { return Ok(None) };
        length += 2 + usize::from(u16::from_le_bytes([size[0], size[1]]));
    }
    for flag in [FNAME, FCOMMENT] {
        if flags & flag != 0 {
            // A zero-terminated string.
            let Some(rest) = data.get(length..) else { return Ok(None) };
            let Some(end) = rest.iter().position(|byte| *byte == 0) else { return Ok(None) };
            length += end + 1;
        }
    }
    if flags & FHCRC != 0 {
        length += 2;
    }
    Ok((data.len() >= length).then_some(length))
}

/// RFC 1950 §2.2. Returns 0 for a stream without a zlib header and `None`
/// while that cannot be told yet.
///
/// Chromium decodes as zlib first and starts over without a header if that
/// fails. Looking at the header bytes gives the same answer except for a bare
/// stream that happens to begin like a zlib header.
fn zlib_header_length(data: &[u8]) -> Option<usize> {
    let [method, flags] = *data.first_chunk::<2>()?;
    let is_zlib = method & 0x0f == 8
        && method >> 4 <= 7
        && (u16::from(method) << 8 | u16::from(flags)) % 31 == 0
        && flags & 0x20 == 0; // No preset dictionary.
    Some(if is_zlib { 2 } else { 0 })
}
