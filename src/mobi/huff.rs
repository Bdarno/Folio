//! MSB-first MOBI Huffman codes reference a dictionary of literals or encoded phrases.
use super::{invalid, read_be_u16, read_be_u32};
use std::io;

pub(super) const MAX_DICTIONARY_BYTES: usize = 16 * 1024 * 1024;
const MAX_PHRASES: usize = 1 << 20;
const MAX_DEPTH: usize = 32;

enum Phrase<'a> {
    Literal(&'a [u8]),
    Packed(&'a [u8]),
    Expanding,
    Cached(Vec<u8>),
}

pub(super) struct Decoder<'a> {
    prefixes: [u32; 256],
    ranges: [(u32, u32); 32],
    phrases: Vec<Phrase<'a>>,
    cache_left: usize,
}

fn word(data: &[u8], offset: usize) -> io::Result<u32> {
    read_be_u32(data, offset).ok_or_else(|| invalid("truncated HUFF/CDIC table"))
}

impl<'a> Decoder<'a> {
    pub(super) fn new(records: &'a [Vec<u8>]) -> io::Result<Self> {
        let Some((table, slices)) = records.split_first() else {
            return Err(invalid("missing HUFF"));
        };
        if !table.starts_with(b"HUFF\0\0\0\x18") || slices.is_empty() {
            return Err(invalid("invalid HUFF header or missing CDIC"));
        }
        let mut prefixes = [0u32; 256];
        let mut ranges = [(0, 0); 32];
        let first = word(table, 8)? as usize;
        let second = word(table, 12)? as usize;
        if first.saturating_add(1024) > table.len() || second.saturating_add(256) > table.len() {
            return Err(invalid("HUFF tables out of bounds"));
        }
        for (i, entry) in prefixes.iter_mut().enumerate() {
            *entry = word(table, first + i * 4)?;
            if *entry & 31 == 0 {
                return Err(invalid("zero length HUFF code"));
            }
        }
        for (i, range) in ranges.iter_mut().enumerate() {
            let base = second + i * 8;
            *range = (word(table, base)?, word(table, base + 4)?);
        }

        let mut phrases = Vec::new();
        let total = word(&slices[0], 8)? as usize;
        if !(1..=MAX_PHRASES).contains(&total) {
            return Err(invalid("invalid CDIC phrase count"));
        }
        for slice in slices {
            if !slice.starts_with(b"CDIC\0\0\0\x10") || word(slice, 8)? as usize != total {
                return Err(invalid("invalid CDIC header"));
            }
            let bits = word(slice, 12)?;
            if bits > 16 || phrases.len() >= total {
                return Err(invalid("invalid CDIC slice size"));
            }
            let n = (1usize << bits).min(total - phrases.len());
            let body = &slice[16..];
            for i in 0..n {
                let offset = read_be_u16(body, i * 2)
                    .ok_or_else(|| invalid("missing CDIC offset"))?
                    as usize;
                if offset < 2 * n {
                    return Err(invalid("CDIC phrase overlaps offsets"));
                }
                let flags = read_be_u16(body, offset)
                    .ok_or_else(|| invalid("missing CDIC phrase length"))?;
                let start = offset + 2;
                let data = body
                    .get(start..start + (flags & 0x7fff) as usize)
                    .ok_or_else(|| invalid("truncated CDIC phrase"))?;
                phrases.push(if flags & 0x8000 == 0 {
                    Phrase::Packed(data)
                } else {
                    Phrase::Literal(data)
                });
            }
        }
        if phrases.len() != total {
            return Err(invalid("incomplete CDIC dictionary"));
        }
        Ok(Self {
            prefixes,
            ranges,
            phrases,
            cache_left: MAX_DICTIONARY_BYTES,
        })
    }

    // Each prefix either names a code length and maximum directly, or gives
    // a starting length to refine in the second table. Codes count backwards.
    fn symbol(&self, window: u32, available: u32) -> io::Result<Option<(usize, u32)>> {
        let entry = self.prefixes[(window >> 24) as usize];
        let mut len = entry & 31;
        let mut ceiling = entry >> 8;
        if entry & 0x80 == 0 {
            loop {
                if len > available {
                    return Ok(None);
                }
                let &(min, max) = self
                    .ranges
                    .get(len as usize - 1)
                    .ok_or_else(|| invalid("invalid HUFF prefix"))?;
                if window >> (32 - len) >= min {
                    ceiling = max;
                    break;
                }
                len += 1;
            }
        }
        if len > available {
            return Ok(None);
        } // padding at the end of this record
        let id = ceiling
            .checked_sub(window >> (32 - len))
            .ok_or_else(|| invalid("invalid HUFF code"))?;
        Ok(Some((id as usize, len)))
    }

    pub(super) fn unpack(&mut self, input: &[u8], output: &mut Vec<u8>) -> io::Result<()> {
        self.decode(input, output, 0, super::MAX_DECOMPRESSED_BYTES)
    }

    fn decode(
        &mut self,
        input: &[u8],
        out: &mut Vec<u8>,
        depth: usize,
        limit: usize,
    ) -> io::Result<()> {
        if depth > MAX_DEPTH {
            return Err(invalid("CDIC recursion limit exceeded"));
        }
        let mut bytes = input.iter();
        let mut buffer = 0u64;
        let mut bits = 0u32;
        loop {
            while bits < 32 {
                let Some(&byte) = bytes.next() else { break };
                buffer = (buffer << 8) | u64::from(byte);
                bits += 8;
            }
            if bits == 0 {
                break;
            }
            let window = ((buffer << (64 - bits)) >> 32) as u32;
            let Some((idx, used)) = self.symbol(window, bits.min(32))? else {
                break;
            };
            bits -= used;
            let phrase = self
                .phrases
                .get_mut(idx)
                .ok_or_else(|| invalid("HUFF dictionary index out of bounds"))?;
            if let Phrase::Packed(data) = *phrase {
                *phrase = Phrase::Expanding;
                let mut expanded = Vec::new();
                self.decode(
                    data,
                    &mut expanded,
                    depth + 1,
                    self.cache_left.min(limit.saturating_sub(out.len())),
                )?;
                self.cache_left = self
                    .cache_left
                    .checked_sub(expanded.len())
                    .ok_or_else(|| invalid("CDIC cache limit exceeded"))?;
                self.phrases[idx] = Phrase::Cached(expanded);
            }
            let data = match &self.phrases[idx] {
                Phrase::Cached(data) => data.as_slice(),
                Phrase::Literal(data) => *data,
                _ => return Err(invalid("cyclic CDIC phrase")),
            };
            if data.len() > limit.saturating_sub(out.len()) {
                return Err(invalid("HUFF output exceeds safety limit"));
            }
            out.extend_from_slice(data);
        }
        Ok(())
    }
}
