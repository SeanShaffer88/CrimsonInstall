//! Hand-rolled DEFLATE (RFC 1951), no external crates.
//!
//! Decoder: complete inflate — stored, fixed-Huffman and
//! dynamic-Huffman blocks. Cross-verified against Python's `zlib`
//! (raw streams, wbits=-15) in `tests/deflate_tests.rs`.
//!
//! Encoder: one fixed-Huffman block with simple LZ77 matching
//! (3-byte hash → most recent position, greedy, max chain 1). It is
//! deliberately simple; correctness beats ratio, and typical text
//! payloads still shrink well.
//!
//! ## Encoder limitations (known, accepted — read before relying on ratio)
//!
//! - **Fixed Huffman only.** The encoder never builds dynamic Huffman
//!   tables, so it cannot adapt code lengths to the payload's actual
//!   byte statistics. Data whose frequencies differ a lot from the
//!   fixed table's assumptions compresses noticeably worse than with
//!   zlib/7-Zip at their default settings.
//! - **One block for the whole input.** No block splitting, so a
//!   payload whose character changes halfway through gets one
//!   compromise encoding for all of it.
//! - **Greedy, chain-1 LZ77.** Only the single most recent hash match
//!   is considered; no lazy matching, no chain search. Some matches a
//!   real compressor would find are missed.
//! - **32 KB window** (the DEFLATE maximum, but still a cap):
//!   repetitions further back than 32 KB are invisible.
//! - Net effect: expect output roughly in the zlib level-1..3
//!   neighbourhood on text, sometimes worse on mixed/binary payloads.
//!   Incompressible entries are stored verbatim instead (the v2
//!   archive writer falls back per entry), so deflate mode never
//!   *inflates* a file beyond a few header bytes.
//!
//! ## Why not a crate, or a bigger hand-rolled encoder? (reviewed 2026-12-02)
//!
//! - A crate (`miniz_oxide`, or `flate2` with the pure-Rust backend)
//!   would buy a dynamic-Huffman encoder and better matching for one
//!   dependency. The project rule is zero dependencies beyond
//!   windows-sys without SEAN's explicit approval, and the cost is
//!   real here: another supply chain to audit, and a compressor whose
//!   internals this codebase cannot inspect line by line the way it
//!   can these ~460 lines.
//! - A complete hand-rolled dynamic-Huffman encoder is the other
//!   option: roughly 200–300 more lines (length-limited tree building,
//!   run-length encoding of code lengths, lazy matching) and a
//!   proportionally larger bug surface in exactly the component where
//!   a silent bug corrupts payloads.
//! - Decision: **keep the simple encoder for now.** Payloads for the
//!   small tools this installer serves are modest, the decoder (the
//!   half that must be right about other people's data) is complete,
//!   and the ratio gap is a size cost, not a correctness cost.
//!   Revisit if a real payload shows the gap matters — the archive
//!   format would not need to change, only this encoder.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeflateError(pub String);
impl fmt::Display for DeflateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "deflate error: {}", self.0)
    }
}
impl std::error::Error for DeflateError {}

fn err<T>(m: &str) -> Result<T, DeflateError> {
    Err(DeflateError(m.to_string()))
}

// ------------------------------------------------------------ bit io

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize, // byte position
    bit: u32,   // bits already consumed from current byte
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit: 0,
        }
    }
    fn bits(&mut self, n: u32) -> Result<u32, DeflateError> {
        let mut v = 0u32;
        for i in 0..n {
            if self.pos >= self.data.len() {
                return err("deflate stream truncated");
            }
            let b = (self.data[self.pos] >> self.bit) & 1;
            v |= (b as u32) << i;
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.pos += 1;
            }
        }
        Ok(v)
    }
    fn align_byte(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.pos += 1;
        }
    }
}

struct BitWriter {
    out: Vec<u8>,
    cur: u32,
    nbits: u32,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            cur: 0,
            nbits: 0,
        }
    }
    fn bits(&mut self, v: u32, n: u32) {
        self.cur |= (v & ((1u32 << n) - 1)) << self.nbits;
        self.nbits += n;
        while self.nbits >= 8 {
            self.out.push((self.cur & 0xFF) as u8);
            self.cur >>= 8;
            self.nbits -= 8;
        }
    }
    /// Write a Huffman code (stored MSB-first in the code value).
    fn code(&mut self, code: u32, len: u32) {
        let mut rev = 0u32;
        for i in 0..len {
            rev = (rev << 1) | ((code >> i) & 1);
        }
        self.bits(rev, len);
    }
    fn finish(mut self) -> Vec<u8> {
        if self.nbits > 0 {
            self.out.push((self.cur & 0xFF) as u8);
        }
        self.out
    }
}

// ------------------------------------------------------------ huffman

/// Canonical Huffman decoder built from code lengths.
struct Huffman {
    /// counts[len] = number of codes of that length (len 1..=15)
    counts: [u16; 16],
    /// symbols sorted by (length, symbol)
    symbols: Vec<u16>,
}

impl Huffman {
    fn from_lengths(lengths: &[u8]) -> Result<Huffman, DeflateError> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l > 15 {
                return err("huffman code length > 15");
            }
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        // Over-subscription check (incomplete codes are tolerated for
        // the degenerate single-code cases inflate produces).
        let mut left: i32 = 1;
        for count in counts.iter().skip(1) {
            left <<= 1;
            left -= *count as i32;
            if left < 0 {
                return err("over-subscribed huffman code");
            }
        }
        let mut offsets = [0u16; 16];
        for len in 1..15 {
            offsets[len + 1] = offsets[len] + counts[len];
        }
        let mut symbols = vec![0u16; lengths.iter().filter(|&&l| l != 0).count()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offsets[l as usize] as usize] = sym as u16;
                offsets[l as usize] += 1;
            }
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, r: &mut BitReader) -> Result<u16, DeflateError> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..16 {
            code |= r.bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        err("invalid huffman code")
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn fixed_tables() -> (Huffman, Huffman) {
    let mut lit = [0u8; 288];
    for (i, l) in lit.iter_mut().enumerate() {
        *l = match i {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let dist = [5u8; 30];
    (
        Huffman::from_lengths(&lit).unwrap_or(Huffman {
            counts: [0; 16],
            symbols: Vec::new(),
        }),
        Huffman::from_lengths(&dist).unwrap_or(Huffman {
            counts: [0; 16],
            symbols: Vec::new(),
        }),
    )
}

fn inflate_block(
    r: &mut BitReader,
    lit: &Huffman,
    dist: &Huffman,
    out: &mut Vec<u8>,
    max_output: usize,
) -> Result<(), DeflateError> {
    loop {
        let sym = lit.decode(r)?;
        match sym {
            0..=255 => {
                if out.len() >= max_output {
                    return err("inflated output exceeds limit");
                }
                out.push(sym as u8)
            }
            256 => return Ok(()),
            257..=285 => {
                let idx = (sym - 257) as usize;
                if idx >= 29 {
                    return err("bad length symbol");
                }
                let len = LENGTH_BASE[idx] as usize + r.bits(LENGTH_EXTRA[idx])? as usize;
                if out.len() + len > max_output {
                    return err("inflated output exceeds limit");
                }
                let dsym = dist.decode(r)?;
                if dsym as usize >= 30 {
                    return err("bad distance symbol");
                }
                let d =
                    DIST_BASE[dsym as usize] as usize + r.bits(DIST_EXTRA[dsym as usize])? as usize;
                if d > out.len() {
                    return err("distance too far back");
                }
                let start = out.len() - d;
                for i in 0..len {
                    let b = out[start + i];
                    out.push(b);
                }
            }
            _ => return err("bad literal/length symbol"),
        }
    }
}

const CLEN_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Hard ceiling on inflated output when the caller does not state an
/// expected size: a crafted stream must not allocate without bound.
pub const MAX_INFLATE_OUTPUT: usize = 1 << 30;

/// Complete inflate of a raw DEFLATE stream, capped at
/// [`MAX_INFLATE_OUTPUT`] bytes of output.
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, DeflateError> {
    inflate_limited(data, MAX_INFLATE_OUTPUT)
}

/// Complete inflate of a raw DEFLATE stream. Fails as soon as the
/// output would exceed `max_output` bytes, so a small crafted stream
/// cannot force an unbounded allocation (decompression bomb).
pub fn inflate_limited(data: &[u8], max_output: usize) -> Result<Vec<u8>, DeflateError> {
    let mut r = BitReader::new(data);
    let mut out = Vec::new();
    loop {
        let bfinal = r.bits(1)?;
        let btype = r.bits(2)?;
        match btype {
            0 => {
                r.align_byte();
                if r.pos + 4 > data.len() {
                    return err("stored block truncated");
                }
                let len = u16::from_le_bytes([data[r.pos], data[r.pos + 1]]) as usize;
                let nlen = u16::from_le_bytes([data[r.pos + 2], data[r.pos + 3]]) as usize;
                if len != (!nlen & 0xFFFF) {
                    return err("stored block len/nlen mismatch");
                }
                r.pos += 4;
                if r.pos + len > data.len() {
                    return err("stored block data truncated");
                }
                if out.len() + len > max_output {
                    return err("inflated output exceeds limit");
                }
                out.extend_from_slice(&data[r.pos..r.pos + len]);
                r.pos += len;
            }
            1 => {
                let (lit, dist) = fixed_tables();
                inflate_block(&mut r, &lit, &dist, &mut out, max_output)?;
            }
            2 => {
                let hlit = r.bits(5)? as usize + 257;
                let hdist = r.bits(5)? as usize + 1;
                let hclen = r.bits(4)? as usize + 4;
                let mut clen = [0u8; 19];
                for i in 0..hclen {
                    clen[CLEN_ORDER[i]] = r.bits(3)? as u8;
                }
                let ct = Huffman::from_lengths(&clen)?;
                let total = hlit + hdist;
                let mut lengths = vec![0u8; total];
                let mut i = 0;
                while i < total {
                    let sym = ct.decode(&mut r)?;
                    match sym {
                        0..=15 => {
                            lengths[i] = sym as u8;
                            i += 1;
                        }
                        16 => {
                            if i == 0 {
                                return err("repeat with no previous length");
                            }
                            let prev = lengths[i - 1];
                            let rep = 3 + r.bits(2)? as usize;
                            for _ in 0..rep {
                                if i >= total {
                                    return err("code length repeat overflow");
                                }
                                lengths[i] = prev;
                                i += 1;
                            }
                        }
                        17 => {
                            let rep = 3 + r.bits(3)? as usize;
                            i += rep;
                            if i > total {
                                return err("code length repeat overflow");
                            }
                        }
                        18 => {
                            let rep = 11 + r.bits(7)? as usize;
                            i += rep;
                            if i > total {
                                return err("code length repeat overflow");
                            }
                        }
                        _ => return err("bad code-length symbol"),
                    }
                }
                if hlit > lengths.len() || hdist > lengths.len() - hlit.min(lengths.len()) {
                    return err("bad dynamic table sizes");
                }
                let lit = Huffman::from_lengths(&lengths[..hlit])?;
                let dist = Huffman::from_lengths(&lengths[hlit..])?;
                inflate_block(&mut r, &lit, &dist, &mut out, max_output)?;
            }
            _ => return err("reserved block type"),
        }
        if bfinal == 1 {
            break;
        }
    }
    Ok(out)
}

// ------------------------------------------------------------ encoder

fn fixed_lit_code(sym: u16) -> (u32, u32) {
    // (code, length) in the fixed Huffman table (RFC 1951 §3.2.6).
    match sym {
        0..=143 => (0x30 + sym as u32, 8),
        144..=255 => (0x190 + (sym as u32 - 144), 9),
        256..=279 => ((sym as u32 - 256), 7),
        _ => (0xC0 + (sym as u32 - 280), 8),
    }
}

fn length_symbol(len: usize) -> (u16, u32, u32) {
    // (symbol, extra value, extra bits) for a match length 3..=258.
    let mut sym = 285u16;
    let mut base = 258usize;
    for i in 0..29 {
        let b = LENGTH_BASE[i] as usize;
        let next = if i < 28 {
            LENGTH_BASE[i + 1] as usize
        } else {
            259
        };
        if len >= b && len < next {
            sym = 257 + i as u16;
            base = b;
            break;
        }
    }
    if sym == 285 {
        return (285, 0, 0);
    }
    let idx = (sym - 257) as usize;
    (sym, (len - base) as u32, LENGTH_EXTRA[idx])
}

fn dist_symbol(d: usize) -> (u16, u32, u32) {
    let mut idx = 0usize;
    for i in 0..30 {
        let next = if i < 29 {
            DIST_BASE[i + 1] as usize
        } else {
            usize::MAX
        };
        if d >= DIST_BASE[i] as usize && d < next {
            idx = i;
            break;
        }
    }
    (
        idx as u16,
        (d - DIST_BASE[idx] as usize) as u32,
        DIST_EXTRA[idx],
    )
}

fn hash3(data: &[u8], i: usize) -> usize {
    let v = (data[i] as u32) | ((data[i + 1] as u32) << 8) | ((data[i + 2] as u32) << 16);
    (v.wrapping_mul(0x9E37_79B1) >> 16) as usize & 0x7FFF
}

/// Compress with one fixed-Huffman block + greedy LZ77 (hash → most
/// recent position). Output is a valid raw DEFLATE stream.
pub fn deflate(data: &[u8]) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.bits(1, 1); // BFINAL
    w.bits(1, 2); // BTYPE = fixed Huffman
    let mut table: Vec<i32> = vec![-1; 0x8000];
    let mut i = 0usize;
    while i < data.len() {
        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        if i + 3 <= data.len() {
            let h = hash3(data, i);
            let cand = table[h];
            table[h] = i as i32;
            if cand >= 0 {
                let c = cand as usize;
                let dist = i - c;
                if dist <= 32768 {
                    let max = (data.len() - i).min(258);
                    let mut l = 0;
                    while l < max && data[c + l] == data[i + l] {
                        l += 1;
                    }
                    if l >= 3 {
                        best_len = l;
                        best_dist = dist;
                    }
                }
            }
        }
        if best_len >= 3 {
            let (sym, extra, ebits) = length_symbol(best_len);
            let (code, clen) = fixed_lit_code(sym);
            w.code(code, clen);
            if ebits > 0 {
                w.bits(extra, ebits);
            }
            let (dsym, dextra, debits) = dist_symbol(best_dist);
            w.code(dsym as u32, 5); // fixed distance codes are 5 bits, value = symbol
            if debits > 0 {
                w.bits(dextra, debits);
            }
            // Insert hash entries for the matched span (positions i+1..).
            let end = i + best_len;
            let mut j = i + 1;
            while j + 3 <= data.len() && j < end {
                table[hash3(data, j)] = j as i32;
                j += 1;
            }
            i = end;
        } else {
            let (code, clen) = fixed_lit_code(data[i] as u16);
            w.code(code, clen);
            i += 1;
        }
    }
    let (code, clen) = fixed_lit_code(256);
    w.code(code, clen);
    w.finish()
}
