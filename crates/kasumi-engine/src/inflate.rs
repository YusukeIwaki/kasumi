//! DEFLATE decompression (RFC 1951).
//!
//! The input may arrive in pieces of any size: [`Inflater::push`] decodes as far
//! as the bytes it has allow and picks up there on the next call. Used for
//! compressed HTTP responses; independent of the network so that image decoding
//! can use it too.

/// The longest code RFC 1951 allows.
const MAX_BITS: usize = 15;
/// Codes up to this length are decoded with one table lookup.
const FAST_BITS: usize = 9;

// RFC 1951 §3.2.5: base values and extra bits of the length and distance codes.
const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] =
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// RFC 1951 §3.2.7: the order in which code length code lengths are stored.
const CODE_LENGTH_ORDER: [usize; 19] =
    [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

pub(crate) type Error = &'static str;

/// `Ok(None)` means that the input ran out before the item was complete.
type Partial<T> = Result<Option<T>, Error>;

/// Returns `Ok(None)` from the enclosing function when more input is needed.
macro_rules! need {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

pub(crate) struct Inflater {
    /// Input that has not been consumed completely yet.
    input: Vec<u8>,
    /// The position in `input`, in bits.
    position: usize,
    /// Everything decoded so far. Matches refer back into it.
    output: Vec<u8>,
    state: State,
    /// Whether the current block is the last one.
    last: bool,
    literals: Huffman,
    distances: Huffman,
}

enum State {
    BlockHeader,
    /// Bytes left in a block without compression.
    Stored(usize),
    Compressed,
    Done,
}

impl Inflater {
    pub(crate) fn new() -> Self {
        Self {
            input: Vec::new(),
            position: 0,
            output: Vec::new(),
            state: State::BlockHeader,
            last: false,
            literals: Huffman::default(),
            distances: Huffman::default(),
        }
    }

    /// Whether the end of the last block has been reached.
    pub(crate) fn is_done(&self) -> bool {
        matches!(self.state, State::Done)
    }

    /// What has been decoded so far.
    pub(crate) fn output(&self) -> &[u8] {
        &self.output
    }

    pub(crate) fn into_output(self) -> Vec<u8> {
        self.output
    }

    /// Decodes as much of `data` as possible. Bytes after the end of the
    /// stream are ignored.
    pub(crate) fn push(&mut self, data: &[u8]) -> Result<(), Error> {
        if self.is_done() {
            return Ok(());
        }
        self.input.extend_from_slice(data);
        let mut bits = Bits { data: &self.input, position: self.position };
        loop {
            // Each step either completes or leaves `bits` where it was.
            let start = bits.position;
            let advanced = match self.state {
                State::BlockHeader => {
                    block_header(&mut bits, &mut self.literals, &mut self.distances)?.map(
                        |(state, last)| {
                            self.state = state;
                            self.last = last;
                        },
                    )
                }
                State::Stored(remaining) => {
                    let from = bits.position / 8;
                    let count = remaining.min(bits.data.len() - from);
                    self.output.extend_from_slice(&bits.data[from..from + count]);
                    bits.position += count * 8;
                    self.state = match remaining - count {
                        0 => self.end_of_block(),
                        left => State::Stored(left),
                    };
                    (count > 0 || remaining == 0).then_some(())
                }
                State::Compressed => {
                    match symbol(&mut bits, &self.literals, &self.distances, &mut self.output)? {
                        Some(true) => {
                            self.state = self.end_of_block();
                            Some(())
                        }
                        Some(false) => Some(()),
                        None => None,
                    }
                }
                State::Done => break,
            };
            if advanced.is_none() {
                bits.position = start;
                break;
            }
        }
        // Drop the bytes that are used up.
        let consumed = bits.position / 8;
        self.position = bits.position % 8;
        self.input.drain(..consumed);
        Ok(())
    }

    fn end_of_block(&self) -> State {
        if self.last { State::Done } else { State::BlockHeader }
    }
}

/// Reads bits from the least significant bit of each byte on (RFC 1951 §3.1.1).
struct Bits<'a> {
    data: &'a [u8],
    position: usize,
}

impl Bits<'_> {
    /// The next bits, as many as 24, and how many of them are real. The rest are zero.
    fn peek(&self) -> (u32, usize) {
        let byte = self.position / 8;
        let shift = self.position % 8;
        let mut value = 0u32;
        for (index, byte) in self.data.iter().skip(byte).take(4).enumerate() {
            value |= u32::from(*byte) << (index * 8);
        }
        let available = (self.data.len() * 8).saturating_sub(self.position).min(32 - shift);
        (value >> shift, available.min(24))
    }

    /// Takes `count` bits (at most 16).
    fn take(&mut self, count: usize) -> Option<u32> {
        let (value, available) = self.peek();
        if available < count {
            return None;
        }
        self.position += count;
        Some(value & ((1 << count) - 1))
    }
}

/// RFC 1951 §3.2.3: the header of a block and, for compressed blocks, its codes.
fn block_header(
    bits: &mut Bits,
    literals: &mut Huffman,
    distances: &mut Huffman,
) -> Partial<(State, bool)> {
    let last = need!(bits.take(1)) == 1;
    let state = match need!(bits.take(2)) {
        0 => {
            // §3.2.4: skip to a byte boundary, then LEN and its complement.
            bits.position = bits.position.div_ceil(8) * 8;
            let length = need!(bits.take(16));
            let complement = need!(bits.take(16));
            if length != !complement & 0xffff {
                return Err("stored block length does not match its complement");
            }
            State::Stored(length as usize)
        }
        1 => {
            // §3.2.6: the fixed codes.
            let mut lengths = [8u8; 288];
            lengths[144..256].fill(9);
            lengths[256..280].fill(7);
            *literals = Huffman::new(&lengths)?;
            *distances = Huffman::new(&[5u8; 30])?;
            State::Compressed
        }
        2 => {
            let (new_literals, new_distances) = need!(dynamic_codes(bits)?);
            *literals = new_literals;
            *distances = new_distances;
            State::Compressed
        }
        _ => return Err("invalid block type"),
    };
    Ok(Some((state, last)))
}

/// RFC 1951 §3.2.7: the code tables of a block with dynamic Huffman codes.
fn dynamic_codes(bits: &mut Bits) -> Partial<(Huffman, Huffman)> {
    let literal_count = need!(bits.take(5)) as usize + 257;
    let distance_count = need!(bits.take(5)) as usize + 1;
    let code_length_count = need!(bits.take(4)) as usize + 4;
    if literal_count > 286 || distance_count > 30 {
        return Err("too many literal/length or distance codes");
    }

    let mut code_lengths = [0u8; 19];
    for index in CODE_LENGTH_ORDER.into_iter().take(code_length_count) {
        code_lengths[index] = need!(bits.take(3)) as u8;
    }
    let code_length_code = Huffman::new(&code_lengths)?;

    let mut lengths = [0u8; 286 + 30];
    let total = literal_count + distance_count;
    let mut index = 0;
    while index < total {
        let symbol = need!(code_length_code.decode(bits)?);
        let (value, repeat) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 => {
                let Some(previous) = index.checked_sub(1) else {
                    return Err("code length repeat without a previous length");
                };
                (lengths[previous], 3 + need!(bits.take(2)) as usize)
            }
            17 => (0, 3 + need!(bits.take(3)) as usize),
            _ => (0, 11 + need!(bits.take(7)) as usize),
        };
        if index + repeat > total {
            return Err("code length repeat runs past the end");
        }
        lengths[index..index + repeat].fill(value);
        index += repeat;
    }
    if lengths[256] == 0 {
        return Err("no end-of-block code");
    }
    Ok(Some((
        Huffman::new(&lengths[..literal_count])?,
        Huffman::new(&lengths[literal_count..total])?,
    )))
}

/// RFC 1951 §3.2.5: decodes one literal or one length/distance pair into
/// `output`. Returns `true` at the end of the block.
fn symbol(
    bits: &mut Bits,
    literals: &Huffman,
    distances: &Huffman,
    output: &mut Vec<u8>,
) -> Partial<bool> {
    let symbol = need!(literals.decode(bits)?) as usize;
    if symbol < 256 {
        output.push(symbol as u8);
        return Ok(Some(false));
    }
    if symbol == 256 {
        return Ok(Some(true));
    }
    let Some(&base) = LENGTH_BASE.get(symbol - 257) else {
        return Err("invalid length code");
    };
    let extra = need!(bits.take(usize::from(LENGTH_EXTRA[symbol - 257])));
    let length = usize::from(base) + extra as usize;

    let symbol = need!(distances.decode(bits)?) as usize;
    let Some(&base) = DISTANCE_BASE.get(symbol) else {
        return Err("invalid distance code");
    };
    let extra = need!(bits.take(usize::from(DISTANCE_EXTRA[symbol])));
    let distance = usize::from(base) + extra as usize;
    if distance > output.len() {
        return Err("distance reaches before the start of the output");
    }

    // The source may overlap the bytes being written, so copy in order.
    let start = output.len() - distance;
    if distance >= length {
        output.extend_from_within(start..start + length);
    } else {
        for index in start..start + length {
            output.push(output[index]);
        }
    }
    Ok(Some(false))
}

/// A canonical Huffman code (RFC 1951 §3.2.2).
#[derive(Default)]
struct Huffman {
    /// Indexed by the next `FAST_BITS` bits: `symbol << 4 | length`, or 0 when
    /// the code is longer than `FAST_BITS` or unused.
    fast: Vec<u16>,
    /// The number of codes of each length.
    counts: [u16; MAX_BITS + 1],
    /// The symbols ordered by code.
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, Error> {
        let mut counts = [0u16; MAX_BITS + 1];
        for length in lengths {
            counts[usize::from(*length)] += 1;
        }
        counts[0] = 0;

        // More codes of some length than there is room for cannot be decoded.
        // Fewer are accepted; using a missing code is an error when it happens.
        let mut left = 1i32;
        for count in &counts[1..] {
            left = (left << 1) - i32::from(*count);
            if left < 0 {
                return Err("over-subscribed Huffman code");
            }
        }

        // The first code and the first index into `symbols` of each length.
        let mut next_code = [0u16; MAX_BITS + 1];
        let mut offsets = [0u16; MAX_BITS + 1];
        for length in 1..=MAX_BITS {
            next_code[length] = (next_code[length - 1] + counts[length - 1]) << 1;
            offsets[length] = offsets[length - 1] + counts[length - 1];
        }

        let mut symbols = vec![0u16; lengths.len()];
        let mut fast = vec![0u16; 1 << FAST_BITS];
        for (symbol, length) in lengths.iter().enumerate() {
            let length = usize::from(*length);
            if length == 0 {
                continue;
            }
            symbols[usize::from(offsets[length])] = symbol as u16;
            offsets[length] += 1;
            let code = next_code[length];
            next_code[length] += 1;
            if length <= FAST_BITS {
                // Codes are sent most significant bit first, so reverse them
                // to index by the bits as they are read.
                let reversed = usize::from(code.reverse_bits() >> (16 - length));
                for index in (reversed..1 << FAST_BITS).step_by(1 << length) {
                    fast[index] = (symbol as u16) << 4 | length as u16;
                }
            }
        }
        Ok(Self { fast, counts, symbols })
    }

    fn decode(&self, bits: &mut Bits) -> Partial<u16> {
        let (value, available) = bits.peek();
        let entry = self.fast[value as usize & ((1 << FAST_BITS) - 1)];
        if entry != 0 {
            let length = usize::from(entry & 15);
            if length > available {
                return Ok(None);
            }
            bits.position += length;
            return Ok(Some(entry >> 4));
        }

        // Walk the code one bit at a time.
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for length in 1..=MAX_BITS {
            if length > available {
                return Ok(None);
            }
            code |= (value >> (length - 1) & 1) as i32;
            let count = i32::from(self.counts[length]);
            if code - count < first {
                bits.position += length;
                return Ok(Some(self.symbols[(index + code - first) as usize]));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("invalid Huffman code")
    }
}
