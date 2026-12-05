//! Hand-rolled DEFLATE (RFC 1951), no external crates.
//!
//! Decoder: complete inflate — stored, fixed-Huffman and
//! dynamic-Huffman blocks. Cross-verified against Python's `zlib`
//! (raw streams, wbits=-15) in `tests/deflate_tests.rs`.
//!
//! Encoder: greedy LZ77 (3-byte hash → most recent position, chain 1,
//! 32 KB window) tokenizes the input once, then the token stream is
//! serialized twice — once as a fixed-Huffman block and once as a
//! dynamic-Huffman block (Huffman tree built from the payload's actual
//! symbol frequencies, code lengths limited to 15/7 bits, code-length
//! array run-length encoded with the RFC 1951 16/17/18 repeat codes) —
//! and the smaller serialization is returned.
//!
//! ## Encoder limitations (known, accepted — read before relying on ratio)
//!
//! - **One block for the whole input.** No block splitting, so a
//!   payload whose character changes halfway through gets one
//!   compromise table for all of it.
//! - **Lazy, chain-128 LZ77.** Hash chains with one step of lazy
//!   evaluation. No block splitting. Some matches a
//!   real compressor would find are missed.
//! - **32 KB window** (the DEFLATE maximum, but still a cap):
//!   repetitions further back than 32 KB are invisible.
//! - Net effect: the dynamic tables close most of the old fixed-only
//!   ratio gap (expect the zlib level-1..6 neighbourhood on text);
//!   zlib/7-Zip at higher levels with lazy matching still beat it on
//!   mixed/binary payloads. Incompressible entries are stored verbatim
//!   instead (the v2 archive writer falls back per entry), so deflate
//!   mode never *inflates* a file beyond a few header bytes.
//!
//! ## Why not a crate? (revisited 2026-12-02)
//!
//! - A crate (`miniz_oxide`, or `flate2` with the pure-Rust backend)
//!   would buy better matching and block splitting for one dependency.
//!   The project rule is zero dependencies beyond windows-sys without
//!   SEAN's explicit approval, and the cost is real here: another
//!   supply chain to audit, and a compressor whose internals this
//!   codebase cannot inspect line by line the way it can these lines.
//! - The dynamic-Huffman encoder that was deferred at the 2026-12-02
//!   review has since been implemented by hand (at SEAN's direction):
//!   length-limited Huffman construction, canonical codes, and 16/17/18
//!   run-length coding of code lengths, cross-checked against Python's
//!   zlib in `tests/deflate_tests.rs`. The remaining ratio gap is
//!   matching quality, not table format — the archive format did not
//!   need to change, only this encoder.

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

// ---------------------------------------------------- lz77 tokenization

enum Token {
    Lit(u8),
    Match { len: usize, dist: usize },
}

/// Insert position `i` into its hash chain exactly once (`prev`
/// initialised to -2 = not inserted).
fn insert(data: &[u8], i: usize, head: &mut [i32], prev: &mut [i32]) {
    if i + 3 <= data.len() && prev[i] == -2 {
        let h = hash3(data, i);
        prev[i] = head[h];
        head[h] = i as i32;
    }
}

/// Find the longest match for position `i` (>= 3 bytes) by walking the
/// hash chain, newest first, up to `CHAIN_MAX` candidates, 32 KB window.
fn find_match(data: &[u8], i: usize, head: &[i32], prev: &[i32]) -> (usize, usize) {
    const CHAIN_MAX: usize = 128;
    if i + 3 > data.len() {
        return (0, 0);
    }
    let h = hash3(data, i);
    let mut cand = head[h];
    let mut best_len = 0usize;
    let mut best_dist = 0usize;
    let max = (data.len() - i).min(258);
    let mut chain = CHAIN_MAX;
    while cand >= 0 && chain > 0 {
        let c = cand as usize;
        if c >= i {
            cand = prev[c];
            chain -= 1;
            continue;
        }
        let dist = i - c;
        if dist > 32768 {
            break;
        }
        if best_len == 0
            || (c + best_len < data.len()
                && i + best_len < data.len()
                && data[c + best_len] == data[i + best_len])
        {
            let mut l = 0;
            while l < max && data[c + l] == data[i + l] {
                l += 1;
            }
            if l > best_len {
                best_len = l;
                best_dist = dist;
                if l >= max {
                    break;
                }
            }
        }
        cand = prev[c];
        chain -= 1;
    }
    if best_len >= 3 {
        (best_len, best_dist)
    } else {
        (0, 0)
    }
}

/// Lazy LZ77: 3-byte hash chains (depth 128, 32 KB window) with one
/// step of lazy evaluation \u2014 a longer match at `i + 1` wins over the
/// match at `i`, so one literal is emitted instead. Closes most of the
/// gap to zlib's lazy matching without block splitting.
fn tokenize(data: &[u8]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut head: Vec<i32> = vec![-1; 0x8000];
    let mut prev: Vec<i32> = vec![-2; data.len()];
    let mut i = 0usize;
    while i < data.len() {
        insert(data, i, &mut head, &mut prev);
        let (best_len, best_dist) = find_match(data, i, &head, &prev);
        if best_len >= 3 {
            // Lazy step: a longer match starting at i+1 beats this one.
            if best_len < 258 {
                insert(data, i + 1, &mut head, &mut prev);
                let (nl, _nd) = find_match(data, i + 1, &head, &prev);
                if nl > best_len {
                    tokens.push(Token::Lit(data[i]));
                    i += 1;
                    continue;
                }
            }
            tokens.push(Token::Match {
                len: best_len,
                dist: best_dist,
            });
            let end = i + best_len;
            let mut j = i + 1;
            while j < end {
                insert(data, j, &mut head, &mut prev);
                j += 1;
            }
            i = end;
        } else {
            tokens.push(Token::Lit(data[i]));
            i += 1;
        }
    }
    tokens
}

// ---------------------------------------------------- huffman construction

/// Huffman code lengths for one frequency table (no length limit).
/// Two-queue merge: leaves sorted by frequency, internal nodes in
/// creation order; every leaf's depth comes from a parent walk.
fn huffman_lengths_once(freqs: &[u64]) -> Vec<u8> {
    let n = freqs.len();
    let mut lengths = vec![0u8; n];
    let mut leaves: Vec<(u64, usize)> = freqs
        .iter()
        .enumerate()
        .filter(|&(_, &f)| f > 0)
        .map(|(i, &f)| (f, i))
        .collect();
    if leaves.is_empty() {
        return lengths;
    }
    if leaves.len() == 1 {
        lengths[leaves[0].1] = 1;
        return lengths;
    }
    leaves.sort_unstable();
    let m = leaves.len();
    let mut parent: Vec<Option<usize>> = vec![None; m];
    let mut internal_weight: Vec<u64> = Vec::with_capacity(m - 1);
    let mut internal_parent: Vec<Option<usize>> = Vec::with_capacity(m - 1);
    let mut li = 0usize; // next unconsumed leaf (into `leaves`)
    let mut ii = 0usize; // next unconsumed internal node
    while (m - li) + (internal_weight.len() - ii) > 1 {
        let mut picked = [0usize; 2]; // leaf id (< m) or internal id (>= m)
        for slot in picked.iter_mut() {
            let take_leaf =
                li < m && (ii >= internal_weight.len() || leaves[li].0 <= internal_weight[ii]);
            if take_leaf {
                *slot = li;
                li += 1;
            } else {
                *slot = m + ii;
                ii += 1;
            }
        }
        let w1 = if picked[0] < m {
            leaves[picked[0]].0
        } else {
            internal_weight[picked[0] - m]
        };
        let w2 = if picked[1] < m {
            leaves[picked[1]].0
        } else {
            internal_weight[picked[1] - m]
        };
        let new_id = m + internal_weight.len();
        internal_weight.push(w1 + w2);
        internal_parent.push(None);
        for &p in &picked {
            if p < m {
                parent[p] = Some(new_id);
            } else {
                internal_parent[p - m] = Some(new_id);
            }
        }
    }
    for (leaf_idx, &(_, sym)) in leaves.iter().enumerate() {
        let mut depth = 0u32;
        let mut node = parent[leaf_idx];
        while let Some(p) = node {
            depth += 1;
            node = internal_parent[p - m];
        }
        lengths[sym] = depth as u8;
    }
    lengths
}

/// Huffman code lengths limited to `max_bits` per code. If the optimal
/// tree exceeds the limit, nonzero frequencies are halved (rounding up)
/// and the tree is rebuilt; with all-equal frequencies the depth is at
/// most ceil(log2(n)) (9 for 286 symbols), so the loop terminates.
fn huffman_lengths(freqs: &[u64], max_bits: u8) -> Vec<u8> {
    let mut f = freqs.to_vec();
    loop {
        let lengths = huffman_lengths_once(&f);
        if lengths.iter().all(|&l| l <= max_bits) {
            return lengths;
        }
        for v in f.iter_mut() {
            *v = (*v).div_ceil(2);
        }
    }
}

/// DEFLATE transmits each tree as a complete canonical code, and a
/// single-code tree is ambiguous to decoders. Ensure at least two
/// symbols carry a length-1 code (callers pass slices of >= 2 lengths).
fn ensure_two_codes(lengths: &mut [u8]) {
    let nonzero: Vec<usize> = lengths
        .iter()
        .enumerate()
        .filter(|&(_, &l)| l > 0)
        .map(|(i, _)| i)
        .collect();
    if nonzero.is_empty() {
        lengths[0] = 1;
        lengths[1] = 1;
    } else if nonzero.len() == 1 {
        let i = nonzero[0];
        lengths[i] = 1;
        if i == 0 {
            lengths[1] = 1;
        } else {
            lengths[0] = 1;
        }
    }
}

/// Canonical codes from code lengths (RFC 1951 §3.2.2). Lengths must
/// satisfy the Kraft inequality (our Huffman construction guarantees
/// exactly complete codes).
fn canonical_codes(lengths: &[u8]) -> Vec<u32> {
    let max = lengths.iter().copied().max().unwrap_or(0) as usize;
    let mut count = vec![0u32; max + 2];
    for &l in lengths {
        count[l as usize] += 1;
    }
    count[0] = 0;
    let mut next_code = vec![0u32; max + 2];
    let mut code = 0u32;
    for bits in 1..=max {
        code = (code + count[bits - 1]) << 1;
        next_code[bits] = code;
    }
    let mut codes = vec![0u32; lengths.len()];
    for (sym, &l) in lengths.iter().enumerate() {
        if l > 0 {
            codes[sym] = next_code[l as usize];
            next_code[l as usize] += 1;
        }
    }
    codes
}

/// Run-length encode a code-length array into (symbol, extra value,
/// extra bits) triples using DEFLATE's 16/17/18 repeat codes. The
/// array is the lit/len and distance lengths concatenated, so a repeat
/// may legally cross the boundary between the two trees.
fn rle_code_lengths(lengths: &[u8]) -> Vec<(u8, u32, u32)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < lengths.len() {
        let l = lengths[i];
        let mut run = 1usize;
        while i + run < lengths.len() && lengths[i + run] == l {
            run += 1;
        }
        i += run;
        if l == 0 {
            while run > 0 {
                if run >= 11 {
                    let n = run.min(138);
                    out.push((18, (n - 11) as u32, 7));
                    run -= n;
                } else if run >= 3 {
                    out.push((17, (run - 3) as u32, 3));
                    run = 0;
                } else {
                    out.push((0, 0, 0));
                    run -= 1;
                }
            }
        } else {
            out.push((l, 0, 0));
            run -= 1;
            while run > 0 {
                if run >= 3 {
                    let n = run.min(6);
                    out.push((16, (n - 3) as u32, 2));
                    run -= n;
                } else {
                    out.push((l, 0, 0));
                    run -= 1;
                }
            }
        }
    }
    out
}

// ---------------------------------------------------- block serialization

fn write_fixed_block(w: &mut BitWriter, bfinal: u32, tokens: &[Token]) {
    w.bits(bfinal, 1);
    w.bits(1, 2); // BTYPE = fixed Huffman
    for t in tokens {
        match *t {
            Token::Lit(b) => {
                let (code, len) = fixed_lit_code(b as u16);
                w.code(code, len);
            }
            Token::Match { len, dist } => {
                let (sym, extra, ebits) = length_symbol(len);
                let (code, clen) = fixed_lit_code(sym);
                w.code(code, clen);
                if ebits > 0 {
                    w.bits(extra, ebits);
                }
                let (dsym, dextra, debits) = dist_symbol(dist);
                w.code(dsym as u32, 5); // fixed distance codes are 5 bits, value = symbol
                if debits > 0 {
                    w.bits(dextra, debits);
                }
            }
        }
    }
    let (code, clen) = fixed_lit_code(256);
    w.code(code, clen);
}

fn write_dynamic_block(w: &mut BitWriter, bfinal: u32, tokens: &[Token]) {
    let mut lit_freq = [0u64; 286];
    let mut dist_freq = [0u64; 30];
    lit_freq[256] += 1; // end-of-block
    for t in tokens {
        match *t {
            Token::Lit(b) => lit_freq[b as usize] += 1,
            Token::Match { len, dist } => {
                let (sym, _, _) = length_symbol(len);
                lit_freq[sym as usize] += 1;
                let (dsym, _, _) = dist_symbol(dist);
                dist_freq[dsym as usize] += 1;
            }
        }
    }
    let mut lit_lengths = huffman_lengths(&lit_freq, 15);
    ensure_two_codes(&mut lit_lengths);
    let mut dist_lengths = huffman_lengths(&dist_freq, 15);
    ensure_two_codes(&mut dist_lengths);

    let mut hlit = 286usize;
    while hlit > 257 && lit_lengths[hlit - 1] == 0 {
        hlit -= 1;
    }
    let mut hdist = 30usize;
    while hdist > 1 && dist_lengths[hdist - 1] == 0 {
        hdist -= 1;
    }

    let mut cl: Vec<u8> = Vec::with_capacity(hlit + hdist);
    cl.extend_from_slice(&lit_lengths[..hlit]);
    cl.extend_from_slice(&dist_lengths[..hdist]);
    let rle = rle_code_lengths(&cl);
    let mut cl_freq = [0u64; 19];
    for &(sym, _, _) in &rle {
        cl_freq[sym as usize] += 1;
    }
    let mut cl_lengths = huffman_lengths(&cl_freq, 7);
    ensure_two_codes(&mut cl_lengths);
    let cl_codes = canonical_codes(&cl_lengths);

    let mut hclen = 19usize;
    while hclen > 4 && cl_lengths[CLEN_ORDER[hclen - 1]] == 0 {
        hclen -= 1;
    }

    let lit_codes = canonical_codes(&lit_lengths);
    let dist_codes = canonical_codes(&dist_lengths);

    w.bits(bfinal, 1);
    w.bits(2, 2); // BTYPE = dynamic Huffman
    w.bits((hlit - 257) as u32, 5);
    w.bits((hdist - 1) as u32, 5);
    w.bits((hclen - 4) as u32, 4);
    for i in 0..hclen {
        w.bits(cl_lengths[CLEN_ORDER[i]] as u32, 3);
    }
    for &(sym, extra, ebits) in &rle {
        let s = sym as usize;
        w.code(cl_codes[s], cl_lengths[s] as u32);
        if ebits > 0 {
            w.bits(extra, ebits);
        }
    }
    for t in tokens {
        match *t {
            Token::Lit(b) => {
                let s = b as usize;
                w.code(lit_codes[s], lit_lengths[s] as u32);
            }
            Token::Match { len, dist } => {
                let (sym, extra, ebits) = length_symbol(len);
                let s = sym as usize;
                w.code(lit_codes[s], lit_lengths[s] as u32);
                if ebits > 0 {
                    w.bits(extra, ebits);
                }
                let (dsym, dextra, debits) = dist_symbol(dist);
                let ds = dsym as usize;
                w.code(dist_codes[ds], dist_lengths[ds] as u32);
                if debits > 0 {
                    w.bits(dextra, debits);
                }
            }
        }
    }
    w.code(lit_codes[256], lit_lengths[256] as u32);
}

/// Compress with greedy LZ77 (hash -> most recent position, chain 1)
/// and one Huffman block for the whole input. Both a fixed-Huffman and
/// a dynamic-Huffman serialization are built and the smaller one is
/// returned; output is a valid raw DEFLATE stream.
pub fn deflate(data: &[u8]) -> Vec<u8> {
    let tokens = tokenize(data);
    let mut fixed = BitWriter::new();
    write_fixed_block(&mut fixed, 1, &tokens);
    let fixed = fixed.finish();
    let mut dynamic = BitWriter::new();
    write_dynamic_block(&mut dynamic, 1, &tokens);
    let dynamic = dynamic.finish();
    if dynamic.len() < fixed.len() {
        dynamic
    } else {
        fixed
    }
}
