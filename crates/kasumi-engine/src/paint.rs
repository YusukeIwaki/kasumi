//! Painting a display list into pixels, and encoding them as PNG.

use crate::layout::Rect;
use crate::style::Color;

/// An RGB image, 3 bytes per pixel.
pub(crate) struct Canvas {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// Paints `rects` back to front over `background`.
pub(crate) fn paint(rects: &[Rect], background: Color, width: usize, height: usize) -> Canvas {
    let mut pixels = Vec::with_capacity(width * height * 3);
    for _ in 0..width * height {
        pixels.extend_from_slice(&[background.r, background.g, background.b]);
    }
    let mut canvas = Canvas { width, height, pixels };
    for rect in rects {
        canvas.fill(rect);
    }
    canvas
}

impl Canvas {
    fn fill(&mut self, rect: &Rect) {
        if rect.color.a == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let clamp = |value: f32, max: usize| (value.round().max(0.0) as usize).min(max);
        let (left, right) = (clamp(rect.x, self.width), clamp(rect.x + rect.width, self.width));
        let (top, bottom) = (clamp(rect.y, self.height), clamp(rect.y + rect.height, self.height));
        let alpha = u32::from(rect.color.a);
        let blend = |under: u8, over: u8| {
            ((u32::from(over) * alpha + u32::from(under) * (255 - alpha)) / 255) as u8
        };
        // Whether the centre of a pixel is inside the rectangle inset by
        // `inset`, with its corners rounded.
        let rounded = rect.radius.iter().any(|radius| *radius > 0.0);
        let inside = |x: usize, y: usize, inset: f32| {
            let (px, py) = (x as f32 + 0.5 - rect.x, y as f32 + 0.5 - rect.y);
            let (width, height) = (rect.width, rect.height);
            if px < inset || py < inset || px > width - inset || py > height - inset {
                return false;
            }
            // The centre of the circle of each corner: top left, top right,
            // bottom right, bottom left.
            let corners = [(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)];
            corners.iter().zip(rect.radius).all(|((cx, cy), radius)| {
                let (dx, dy) = ((px - cx).abs(), (py - cy).abs());
                let inner = (radius - inset).max(0.0);
                dx >= radius || dy >= radius || {
                    let (ox, oy) = (radius - dx, radius - dy);
                    ox * ox + oy * oy <= inner * inner
                }
            })
        };
        for y in top..bottom {
            for x in left..right {
                if (rounded || rect.ring > 0.0)
                    && (!inside(x, y, 0.0) || (rect.ring > 0.0 && inside(x, y, rect.ring)))
                {
                    continue;
                }
                let pixel = &mut self.pixels[(y * self.width + x) * 3..][..3];
                pixel[0] = blend(pixel[0], rect.color.r);
                pixel[1] = blend(pixel[1], rect.color.g);
                pixel[2] = blend(pixel[2], rect.color.b);
            }
        }
    }

    /// Encodes the image as a PNG (ISO/IEC 15948) with 8-bit RGB.
    pub fn to_png(&self) -> Vec<u8> {
        // Each scanline is filtered with "Up" (type 2): rows that repeat the
        // one above become zeros, which the encoder below shortens to almost nothing.
        let stride = self.width * 3;
        let mut filtered = Vec::with_capacity((stride + 1) * self.height);
        for y in 0..self.height {
            filtered.push(2);
            for x in 0..stride {
                let above = if y == 0 { 0 } else { self.pixels[(y - 1) * stride + x] };
                filtered.push(self.pixels[y * stride + x].wrapping_sub(above));
            }
        }

        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        let mut header = Vec::new();
        header.extend_from_slice(&(self.width as u32).to_be_bytes());
        header.extend_from_slice(&(self.height as u32).to_be_bytes());
        // Bit depth 8, color type 2 (truecolor), default compression, filter and interlace.
        header.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(&mut png, b"IHDR", &header);
        chunk(&mut png, b"IDAT", &zlib(&filtered));
        chunk(&mut png, b"IEND", &[]);
        png
    }
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    let crc = crc32(&png[start..]);
    png.extend_from_slice(&crc.to_be_bytes());
}

/// CRC-32 as PNG uses it (ISO 3309), bit by bit.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A zlib stream (RFC 1950) holding one DEFLATE block with fixed Huffman
/// codes (RFC 1951 §3.2.6). The only matches used are runs of a repeated byte.
fn zlib(data: &[u8]) -> Vec<u8> {
    let mut bits = BitWriter { bytes: vec![0x78, 0x01], current: 0, used: 0 };
    // BFINAL = 1, BTYPE = 01 (fixed Huffman).
    bits.write(1, 1);
    bits.write(1, 2);

    let mut index = 0;
    while index < data.len() {
        let byte = data[index];
        let run = data[index..].iter().take_while(|other| **other == byte).count();
        bits.literal(u16::from(byte));
        index += 1;
        // After the literal, the rest of the run is copies at distance 1.
        let mut remaining = run - 1;
        while remaining >= 3 {
            let length = remaining.min(258);
            bits.length(length as u16);
            // Distance 1 is code 0: five zero bits, no extra bits.
            bits.write(0, 5);
            remaining -= length;
            index += length;
        }
    }
    // End of block.
    bits.literal(256);
    let mut output = bits.finish();

    // Adler-32 of the uncompressed data.
    let (mut a, mut b) = (1u32, 0u32);
    for byte in data {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    output.extend_from_slice(&((b << 16) | a).to_be_bytes());
    output
}

struct BitWriter {
    bytes: Vec<u8>,
    current: u32,
    used: u32,
}

impl BitWriter {
    /// Appends the low `count` bits of `value`, least significant bit first.
    fn write(&mut self, value: u32, count: u32) {
        self.current |= value << self.used;
        self.used += count;
        while self.used >= 8 {
            self.bytes.push(self.current as u8);
            self.current >>= 8;
            self.used -= 8;
        }
    }

    /// Appends a Huffman code, which is stored most significant bit first.
    fn code(&mut self, code: u32, length: u32) {
        let reversed = code.reverse_bits() >> (32 - length);
        self.write(reversed, length);
    }

    /// A literal byte or the end-of-block symbol, with the fixed code lengths.
    fn literal(&mut self, symbol: u16) {
        let symbol = u32::from(symbol);
        match symbol {
            0..=143 => self.code(0x30 + symbol, 8),
            144..=255 => self.code(0x190 + symbol - 144, 9),
            256..=279 => self.code(symbol - 256, 7),
            _ => self.code(0xc0 + symbol - 280, 8),
        }
    }

    /// A match length from 3 to 258 (RFC 1951 §3.2.5).
    fn length(&mut self, length: u16) {
        const BASE: [u16; 29] = [
            3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99,
            115, 131, 163, 195, 227, 258,
        ];
        const EXTRA: [u32; 29] =
            [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
        let index = BASE.iter().rposition(|base| *base <= length).unwrap_or(0);
        self.literal(257 + index as u16);
        self.write(u32::from(length - BASE[index]), EXTRA[index]);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.used > 0 {
            self.bytes.push(self.current as u8);
        }
        self.bytes
    }
}
