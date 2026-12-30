//! Pure-Rust offline StarDict dictionary engine (`.ifo` + `.idx` + `.dict` / `.dict.dz`).
//!
//! Zero new dependencies: reuses `flate2` to seek directly into RFC 1952 dictzip `RA` chunks
//! so large multi-megabyte dictionaries stay fast and well within Kindle Voyage's 512 MB RAM.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use flate2::read::GzDecoder;
use flate2::{Decompress, FlushDecompress, Status};
use serde::Serialize;

const MAX_IDX_BYTES: u64 = 24 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 3;
const MAX_CACHE_BYTES: usize = 24 * 1024 * 1024;
const MAX_DEF_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
struct CacheKey {
    idx_path: PathBuf,
    file_len: u64,
    modified: Option<SystemTime>,
}

struct CachedIdx {
    key: CacheKey,
    buf: Vec<u8>,
    offsets: Vec<u32>,
    off_len: usize,
    is_ascii_ci_sorted: bool,
}

impl CachedIdx {
    fn entry_parts(&self, start: u32) -> Option<(&[u8], u64, u32)> {
        let pos = start as usize;
        let rel_nul = self.buf[pos..].iter().position(|&b| b == 0)?;
        let word = &self.buf[pos..pos + rel_nul];
        let meta_start = pos + rel_nul + 1;
        let meta_end = meta_start + self.off_len + 4;
        if meta_end > self.buf.len() {
            return None;
        }
        let (off, size) = read_idx_span(&self.buf[meta_start..meta_end], self.off_len);
        Some((word, off, size))
    }

    fn entry_word(&self, start: u32) -> &[u8] {
        let pos = start as usize;
        let rel_nul = self.buf[pos..]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.buf.len().saturating_sub(pos));
        &self.buf[pos..pos + rel_nul]
    }
}

fn idx_cache() -> &'static Mutex<Vec<Arc<CachedIdx>>> {
    static CACHE: OnceLock<Mutex<Vec<Arc<CachedIdx>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn clear_cache() {
    if let Ok(mut cache) = idx_cache().lock() {
        cache.clear();
    }
}

fn ascii_ci_cmp_bytes(a: &[u8], b: &[u8]) -> Ordering {
    for (&ba, &bb) in a.iter().zip(b.iter()) {
        let ord = ba.to_ascii_lowercase().cmp(&bb.to_ascii_lowercase());
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

fn stardict_cmp_bytes(a: &[u8], b: &[u8]) -> Ordering {
    let ci = ascii_ci_cmp_bytes(a, b);
    if ci != Ordering::Equal { ci } else { a.cmp(b) }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DictHit {
    pub dict_name: String,
    pub word: String,
    pub definition: String,
}

#[derive(Debug, Clone)]
pub struct StarDict {
    pub name: String,
    idx_path: PathBuf,
    idx_is_gz: bool,
    dict_path: PathBuf,
    is_dz: bool,
    idx_offset_bits: u8,
}

pub fn default_dicts_dir(base_dir: &Path) -> PathBuf {
    if let Ok(raw) = std::env::var("FOLIO_DICTS_DIR") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_dir() {
                return p;
            }
        }
    }
    base_dir.join("dicts")
}

pub fn discover_dicts(dicts_dir: &Path) -> Vec<StarDict> {
    let Ok(rd) = fs::read_dir(dicts_dir) else {
        return Vec::new();
    };
    let mut ifos: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && !p.is_symlink()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("ifo"))
        })
        .collect();
    ifos.sort();

    let mut out = Vec::new();
    for ifo_path in ifos {
        if let Some(dict) = load_ifo(&ifo_path) {
            out.push(dict);
        }
    }
    out
}

pub fn is_loadable_ifo(ifo_path: &Path) -> bool {
    load_ifo(ifo_path).is_some()
}

fn load_ifo(ifo_path: &Path) -> Option<StarDict> {
    let text = fs::read_to_string(ifo_path).ok()?;
    let stem = ifo_path.file_stem()?.to_str()?;
    let dir = ifo_path.parent()?;
    let plain_idx = dir.join(format!("{stem}.idx"));
    let gz_idx = dir.join(format!("{stem}.idx.gz"));
    let (idx_path, idx_is_gz) = if plain_idx.is_file() {
        (plain_idx, false)
    } else if gz_idx.is_file() {
        (gz_idx, true)
    } else {
        return None;
    };
    let dz_path = dir.join(format!("{stem}.dict.dz"));
    let plain_path = dir.join(format!("{stem}.dict"));
    let (dict_path, is_dz) = if dz_path.is_file() {
        (dz_path, true)
    } else if plain_path.is_file() {
        (plain_path, false)
    } else {
        return None;
    };

    let mut name = stem.to_string();
    let mut idx_offset_bits = 32u8;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("bookname=") {
            let v = val.trim();
            if !v.is_empty() {
                name = v.to_string();
            }
        } else if let Some(val) = trimmed.strip_prefix("idxoffsetbits=")
            && let Ok(bits) = val.trim().parse::<u8>()
            && (bits == 32 || bits == 64)
        {
            idx_offset_bits = bits;
        }
    }

    Some(StarDict {
        name,
        idx_path,
        idx_is_gz,
        dict_path,
        is_dz,
        idx_offset_bits,
    })
}

pub fn lookup_in_dir(dicts_dir: &Path, query: &str, max_hits: usize) -> Vec<DictHit> {
    let trimmed = query.trim();
    if trimmed.is_empty() || max_hits == 0 {
        return Vec::new();
    }
    let candidates = inflection_candidates(trimmed);
    let mut hits = Vec::new();
    for dict in discover_dicts(dicts_dir) {
        if hits.len() >= max_hits {
            break;
        }
        if let Some(hit) = lookup_one(&dict, &candidates) {
            hits.push(hit);
        }
    }
    hits
}

fn inflection_candidates(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    let lower = raw.to_lowercase();
    push_unique(raw.to_string());
    push_unique(lower.clone());
    if lower.is_ascii() && lower.len() >= 3 {
        if let Some(stem) = lower.strip_suffix("ies")
            && stem.len() >= 2
        {
            push_unique(format!("{stem}y"));
        }
        if let Some(stem) = lower.strip_suffix("ied")
            && stem.len() >= 2
        {
            push_unique(format!("{stem}y"));
        }
        for suffix in ["ing", "es", "ed", "s", "d"] {
            if let Some(stem) = lower.strip_suffix(suffix)
                && stem.len() >= 2
            {
                push_unique(stem.to_string());
                if suffix == "ed" || suffix == "ing" {
                    let b = stem.as_bytes();
                    if b.len() >= 3 && b[b.len() - 1] == b[b.len() - 2] {
                        push_unique(stem[..stem.len() - 1].to_string());
                    }
                    push_unique(format!("{stem}e"));
                }
            }
        }
    }
    out
}

fn load_or_get_idx(dict: &StarDict) -> Option<Arc<CachedIdx>> {
    let meta = fs::metadata(&dict.idx_path).ok()?;
    let file_len = meta.len();
    if file_len == 0 || (!dict.idx_is_gz && file_len > MAX_IDX_BYTES) {
        return None;
    }
    let key = CacheKey {
        idx_path: dict.idx_path.clone(),
        file_len,
        modified: meta.modified().ok(),
    };
    let off_len = if dict.idx_offset_bits == 64 { 8 } else { 4 };

    if let Ok(mut cache) = idx_cache().lock()
        && let Some(pos) = cache
            .iter()
            .position(|entry| entry.key == key && entry.off_len == off_len)
    {
        let entry = cache.remove(pos);
        cache.push(Arc::clone(&entry));
        return Some(entry);
    }

    let file = File::open(&dict.idx_path).ok()?;
    let mut buf = Vec::new();
    let max_read = MAX_IDX_BYTES + 1;
    if dict.idx_is_gz {
        GzDecoder::new(file)
            .take(max_read)
            .read_to_end(&mut buf)
            .ok()?;
    } else {
        buf.reserve(file_len as usize);
        file.take(max_read).read_to_end(&mut buf).ok()?;
    }
    if buf.is_empty() || buf.len() as u64 > MAX_IDX_BYTES {
        return None;
    }

    let mut offsets = Vec::new();
    let mut is_ascii_ci_sorted = true;
    let mut prev_word: Option<&[u8]> = None;
    let mut pos = 0usize;
    while pos < buf.len() {
        let Some(rel_nul) = buf[pos..].iter().position(|&b| b == 0) else {
            break;
        };
        let meta_start = pos + rel_nul + 1;
        let meta_end = meta_start + off_len + 4;
        if meta_end > buf.len() {
            break;
        }
        let word_bytes = &buf[pos..pos + rel_nul];
        if is_ascii_ci_sorted {
            if let Some(prev) = prev_word
                && stardict_cmp_bytes(prev, word_bytes) == Ordering::Greater
            {
                is_ascii_ci_sorted = false;
            }
            prev_word = Some(word_bytes);
        }
        offsets.push(pos as u32);
        pos = meta_end;
    }

    let entry = Arc::new(CachedIdx {
        key,
        buf,
        offsets,
        off_len,
        is_ascii_ci_sorted,
    });

    if let Ok(mut cache) = idx_cache().lock() {
        cache.retain(|e| e.key.idx_path != entry.key.idx_path);
        while cache.len() >= MAX_CACHE_ENTRIES
            || cache.iter().map(|e| e.buf.len()).sum::<usize>() + entry.buf.len() > MAX_CACHE_BYTES
        {
            if cache.is_empty() {
                break;
            }
            cache.remove(0);
        }
        if entry.buf.len() <= MAX_CACHE_BYTES {
            cache.push(Arc::clone(&entry));
        }
    }

    Some(entry)
}

fn find_in_sorted_idx(cached: &CachedIdx, candidates: &[String]) -> Option<(String, u64, u32)> {
    let lower0 = candidates.get(1).map(String::as_bytes);
    for (rank, cand) in candidates.iter().enumerate() {
        let cand_bytes = cand.as_bytes();
        let start = cached.offsets.partition_point(|&off| {
            ascii_ci_cmp_bytes(cached.entry_word(off), cand_bytes) == Ordering::Less
        });
        let mut best_lower: Option<(String, u64, u32)> = None;
        let mut best_ci: Option<(String, u64, u32)> = None;
        for &off in &cached.offsets[start..] {
            let Some((word_bytes, data_off, data_size)) = cached.entry_parts(off) else {
                continue;
            };
            if ascii_ci_cmp_bytes(word_bytes, cand_bytes) != Ordering::Equal {
                break;
            }
            let Ok(word) = std::str::from_utf8(word_bytes) else {
                continue;
            };
            if word_bytes == cand_bytes {
                return Some((word.to_string(), data_off, data_size));
            }
            if rank == 0 && lower0 == Some(word_bytes) && best_lower.is_none() {
                best_lower = Some((word.to_string(), data_off, data_size));
            } else if best_ci.is_none() {
                best_ci = Some((word.to_string(), data_off, data_size));
            }
        }
        if let Some(hit) = best_lower.or(best_ci) {
            return Some(hit);
        }
    }
    None
}

fn find_in_unsorted_idx(cached: &CachedIdx, candidates: &[String]) -> Option<(String, u64, u32)> {
    let raw_bytes = candidates[0].as_bytes();
    let cand_ascii: Vec<bool> = candidates.iter().map(|c| c.is_ascii()).collect();
    let mut fallback: Option<(usize, String, u64, u32)> = None;

    for &off in &cached.offsets {
        let Some((word_bytes, data_off, data_size)) = cached.entry_parts(off) else {
            continue;
        };
        if word_bytes == raw_bytes {
            let Ok(word) = std::str::from_utf8(word_bytes) else {
                continue;
            };
            return Some((word.to_string(), data_off, data_size));
        }
        let word_is_ascii = word_bytes.is_ascii();
        let mut matched_rank: Option<usize> = None;
        for (rank, cand) in candidates.iter().enumerate() {
            if let Some((best_r, _, _, _)) = &fallback
                && rank >= *best_r
            {
                break;
            }
            let is_match = if word_is_ascii && cand_ascii[rank] {
                word_bytes.eq_ignore_ascii_case(cand.as_bytes())
            } else if !word_is_ascii && !cand_ascii[rank] {
                std::str::from_utf8(word_bytes)
                    .ok()
                    .is_some_and(|w| w.to_lowercase() == *cand)
            } else {
                false
            };
            if is_match {
                matched_rank = Some(rank);
                break;
            }
        }
        if let Some(rank) = matched_rank {
            let Ok(word) = std::str::from_utf8(word_bytes) else {
                continue;
            };
            fallback = Some((rank, word.to_string(), data_off, data_size));
        }
    }

    fallback.map(|(_, w, o, s)| (w, o, s))
}

fn lookup_one(dict: &StarDict, candidates: &[String]) -> Option<DictHit> {
    if candidates.is_empty() {
        return None;
    }
    let cached = load_or_get_idx(dict)?;
    let (word, off, size) = if cached.is_ascii_ci_sorted {
        find_in_sorted_idx(&cached, candidates)
    } else {
        find_in_unsorted_idx(&cached, candidates)
    }?;
    let capped = (size as usize).min(MAX_DEF_BYTES);
    if capped == 0 {
        return None;
    }
    let raw = if dict.is_dz {
        read_dictzip_slice(&dict.dict_path, off, capped).ok()?
    } else {
        read_plain_slice(&dict.dict_path, off, capped).ok()?
    };
    let definition = clean_definition(&String::from_utf8_lossy(&raw));
    (!definition.is_empty()).then_some(DictHit {
        dict_name: dict.name.clone(),
        word,
        definition,
    })
}

fn read_idx_span(slice: &[u8], off_len: usize) -> (u64, u32) {
    let off = if off_len == 8 {
        u64::from_be_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ])
    } else {
        u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as u64
    };
    let sz_slice = &slice[off_len..off_len + 4];
    let size = u32::from_be_bytes([sz_slice[0], sz_slice[1], sz_slice[2], sz_slice[3]]);
    (off, size)
}

fn read_plain_slice(path: &Path, offset: u64, size: usize) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut out = vec![0u8; size];
    file.read_exact(&mut out)?;
    Ok(out)
}

/// Read an arbitrary byte range from an RFC 1952 dictzip (`.dict.dz`) file by seeking
/// directly to the compressed chunk(s) listed in the `RA` extra header. Falls back to
/// streaming `GzDecoder` for plain gzipped files without an `RA` header.
fn read_dictzip_slice(path: &Path, offset: u64, size: usize) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut hdr = [0u8; 10];
    file.read_exact(&mut hdr)?;
    if hdr[0] != 0x1F || hdr[1] != 0x8B || hdr[2] != 8 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid gzip/dictzip header",
        ));
    }
    let flg = hdr[3];
    let mut ra_info: Option<(usize, Vec<u16>)> = None;

    if (flg & 0x04) != 0 {
        let mut xlen_b = [0u8; 2];
        file.read_exact(&mut xlen_b)?;
        let xlen = u16::from_le_bytes(xlen_b) as usize;
        let mut extra = vec![0u8; xlen];
        file.read_exact(&mut extra)?;
        let mut i = 0usize;
        while i + 4 <= extra.len() {
            let si1 = extra[i];
            let si2 = extra[i + 1];
            let len = u16::from_le_bytes([extra[i + 2], extra[i + 3]]) as usize;
            let body_start = i + 4;
            let body_end = body_start + len;
            if body_end > extra.len() {
                break;
            }
            if si1 == b'R' && si2 == b'A' && len >= 6 {
                let body = &extra[body_start..body_end];
                let _ver = u16::from_le_bytes([body[0], body[1]]);
                let chlen = u16::from_le_bytes([body[2], body[3]]) as usize;
                let chcnt = u16::from_le_bytes([body[4], body[5]]) as usize;
                if chlen > 0 && 6 + chcnt * 2 <= body.len() {
                    let mut chunks = Vec::with_capacity(chcnt);
                    for c in 0..chcnt {
                        let o = 6 + c * 2;
                        chunks.push(u16::from_le_bytes([body[o], body[o + 1]]));
                    }
                    ra_info = Some((chlen, chunks));
                }
            }
            i = body_end;
        }
    }
    // Skip FNAME (0x08), FCOMMENT (0x10), FHCRC (0x02).
    if (flg & 0x08) != 0 {
        skip_cstr(&mut file)?;
    }
    if (flg & 0x10) != 0 {
        skip_cstr(&mut file)?;
    }
    if (flg & 0x02) != 0 {
        let mut crc16 = [0u8; 2];
        file.read_exact(&mut crc16)?;
    }

    let Some((chlen, chunks)) = ra_info else {
        // Fallback: plain gzip stream.
        file.rewind()?;
        let mut gz = GzDecoder::new(file);
        if offset > 0 {
            let mut skip = gz.by_ref().take(offset);
            io::copy(&mut skip, &mut io::sink())?;
        }
        let mut out = Vec::with_capacity(size);
        gz.take(size as u64).read_to_end(&mut out)?;
        return Ok(out);
    };

    let data_start = file.stream_position()?;
    let start_chunk = (offset / chlen as u64) as usize;
    let end_byte = offset.saturating_add(size as u64);
    let end_chunk = end_byte.saturating_sub(1) / chlen as u64;
    let end_chunk = (end_chunk as usize).min(chunks.len().saturating_sub(1));
    if start_chunk >= chunks.len() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "dictzip offset beyond chunk table",
        ));
    }

    let mut comp_off = data_start;
    for &csize in &chunks[..start_chunk] {
        comp_off += csize as u64;
    }

    let mut out = Vec::with_capacity(size);
    for (idx, &csize) in chunks[start_chunk..=end_chunk].iter().enumerate() {
        let chunk_idx = start_chunk + idx;
        file.seek(SeekFrom::Start(comp_off))?;
        let mut comp = vec![0u8; csize as usize];
        file.read_exact(&mut comp)?;
        comp_off += csize as u64;

        let raw_chunk = inflate_dictzip_chunk(&comp, chlen)?;
        let chunk_base = chunk_idx as u64 * chlen as u64;
        let slice_start = offset.saturating_sub(chunk_base) as usize;
        let slice_end = end_byte
            .saturating_sub(chunk_base)
            .min(raw_chunk.len() as u64) as usize;
        if slice_start < slice_end && slice_end <= raw_chunk.len() {
            out.extend_from_slice(&raw_chunk[slice_start..slice_end]);
        }
    }
    Ok(out)
}

/// Decompress a single RFC 1952 dictzip chunk. Standard `dictzip(1)` emits `Z_FULL_FLUSH`
/// blocks without setting `BFINAL=1` between chunks, so `DeflateDecoder::read_to_end` fails
/// with `UnexpectedEof`; using `Decompress::decompress_vec` with `FlushDecompress::Sync`
/// handles both `Z_FULL_FLUSH` chunks and standalone `BFINAL=1` chunks cleanly.
fn inflate_dictzip_chunk(comp: &[u8], chlen: usize) -> io::Result<Vec<u8>> {
    let mut decomp = Decompress::new(false);
    let max_out = chlen.max(65_536).saturating_add(65_536);
    let mut out = Vec::with_capacity(chlen.min(max_out));
    while (decomp.total_in() as usize) < comp.len() {
        let spare_goal = 4096.max(chlen.saturating_sub(out.len()));
        out.reserve(spare_goal);
        let before_in = decomp.total_in();
        let before_out = decomp.total_out();
        let status = decomp
            .decompress_vec(&comp[before_in as usize..], &mut out, FlushDecompress::Sync)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if out.len() > max_out {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "dictzip chunk exceeds size limit",
            ));
        }
        if status == Status::StreamEnd {
            break;
        }
        if decomp.total_in() == before_in && decomp.total_out() == before_out {
            break;
        }
    }
    Ok(out)
}

fn skip_cstr(file: &mut File) -> io::Result<()> {
    let mut b = [0u8; 1];
    loop {
        file.read_exact(&mut b)?;
        if b[0] == 0 {
            return Ok(());
        }
    }
}

fn clean_definition(raw: &str) -> String {
    let mut s = raw
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</p>", "\n")
        .replace("</div>", "\n");
    // Strip remaining simple XML/HTML tags.
    if s.contains('<') {
        let mut out = String::with_capacity(s.len());
        let mut in_tag = false;
        for ch in s.chars() {
            match ch {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => out.push(ch),
                _ => {}
            }
        }
        s = out;
    }
    s = s
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ");

    let lines: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines.join("\n")
}

/// Extract deduplicated lookup candidates (English words and short CJK phrases) from a
/// paragraph so Kindle users can tap a term to inspect offline StarDict definitions without typing.
pub fn extract_lookup_terms(text: &str, max_terms: usize) -> Vec<String> {
    if max_terms == 0 {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |term: String| {
        if out.len() >= max_terms {
            return;
        }
        let key = term.to_lowercase();
        if !key.is_empty() && seen.insert(key) {
            out.push(term);
        }
    };

    // Pass 1: ASCII / Latin words (len >= 2).
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() || (ch == '\'' && !word.is_empty()) {
            word.push(ch);
        } else {
            let trimmed = word.trim_matches('\'');
            if trimmed.len() >= 2 {
                push(trimmed.to_string());
            }
            word.clear();
        }
    }
    let trimmed = word.trim_matches('\'');
    if trimmed.len() >= 2 {
        push(trimmed.to_string());
    }

    // Pass 2: short CJK segments (2–4 characters) split by punctuation/whitespace.
    let mut cjk = String::new();
    for ch in text.chars() {
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch) {
            cjk.push(ch);
        } else {
            if !cjk.is_empty() {
                push_cjk_terms(&cjk, &mut push);
                cjk.clear();
            }
        }
    }
    if !cjk.is_empty() {
        push_cjk_terms(&cjk, &mut push);
    }

    out.truncate(max_terms);
    out
}

fn push_cjk_terms(seg: &str, push: &mut impl FnMut(String)) {
    let chars: Vec<char> = seg.chars().collect();
    if chars.len() <= 4 && chars.len() >= 2 {
        push(seg.to_string());
    } else if chars.len() > 4 {
        let mut i = 0;
        while i + 2 <= chars.len() {
            let end = (i + 2).min(chars.len());
            push(chars[i..end].iter().collect());
            i += 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;

    fn write_idx_entry(out: &mut Vec<u8>, word: &str, off: u32, len: u32) {
        out.extend_from_slice(word.as_bytes());
        out.push(0);
        out.extend_from_slice(&off.to_be_bytes());
        out.extend_from_slice(&len.to_be_bytes());
    }

    #[test]
    fn stardict_reads_plain_dict_and_inflection_fallback() {
        let dir = std::env::temp_dir().join(format!("folio_dict_plain_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let def1 = "<b>folio</b><br/>对开本；素笺";
        let def2 = "阅读，浏览";
        let mut dict_bytes = Vec::new();
        dict_bytes.extend_from_slice(def1.as_bytes());
        let off2 = dict_bytes.len() as u32;
        dict_bytes.extend_from_slice(def2.as_bytes());

        let mut idx = Vec::new();
        write_idx_entry(&mut idx, "folio", 0, def1.len() as u32);
        write_idx_entry(&mut idx, "read", off2, def2.len() as u32);

        fs::write(
            dir.join("test.ifo"),
            "StarDict's dict ifo file\nversion=2.4.2\nbookname=测试词典\nwordcount=2\nidxoffsetbits=32\n",
        )
        .unwrap();
        fs::write(dir.join("test.idx"), idx).unwrap();
        fs::write(dir.join("test.dict"), dict_bytes).unwrap();

        let hit = lookup_in_dir(&dir, "Folio", 5);
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].dict_name, "测试词典");
        assert_eq!(hit[0].definition, "folio\n对开本；素笺");

        let inf = lookup_in_dir(&dir, "reading", 5);
        assert_eq!(inf.len(), 1);
        assert_eq!(inf[0].word, "read");
        assert_eq!(inf[0].definition, "阅读，浏览");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stardict_reads_dictzip_ra_chunks_randomly() {
        let dir = std::env::temp_dir().join(format!("folio_dict_dz_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let chunk0 = b"0123456789ABCDEF"; // 16 bytes
        let chunk1 = b"hello world!!!!!"; // 16 bytes
        let mut comp_chunks = Vec::new();
        let mut chunk_sizes = Vec::new();
        for ch in [chunk0, chunk1] {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(ch).unwrap();
            let c = enc.finish().unwrap();
            chunk_sizes.push(c.len() as u16);
            comp_chunks.extend_from_slice(&c);
        }

        // Build RFC 1952 dictzip header with RA extra subfield.
        let mut ra = Vec::new();
        ra.extend_from_slice(&1u16.to_le_bytes()); // ver
        ra.extend_from_slice(&16u16.to_le_bytes()); // chlen
        ra.extend_from_slice(&(chunk_sizes.len() as u16).to_le_bytes()); // chcnt
        for s in &chunk_sizes {
            ra.extend_from_slice(&s.to_le_bytes());
        }
        let mut extra = Vec::new();
        extra.extend_from_slice(b"RA");
        extra.extend_from_slice(&(ra.len() as u16).to_le_bytes());
        extra.extend_from_slice(&ra);

        let mut dz = vec![0x1F, 0x8B, 8, 0x04, 0, 0, 0, 0, 0, 255];
        dz.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        dz.extend_from_slice(&extra);
        dz.extend_from_slice(&comp_chunks);
        dz.extend_from_slice(&[0u8; 8]); // dummy crc/isize

        let mut idx = Vec::new();
        write_idx_entry(&mut idx, "alpha", 16, 11); // "hello world" from chunk 1

        fs::write(
            dir.join("dz.ifo"),
            "StarDict's dict ifo file\nbookname=DZ词典\nidxoffsetbits=32\n",
        )
        .unwrap();
        fs::write(dir.join("dz.idx"), idx).unwrap();
        fs::write(dir.join("dz.dict.dz"), dz).unwrap();

        let hits = lookup_in_dir(&dir, "alpha", 3);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].definition, "hello world");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_lookup_terms_handles_mixed_cjk_and_english() {
        let terms = extract_lookup_terms("Reading 素笺 on Kindle, 山雨欲来。", 8);
        assert!(terms.contains(&"Reading".to_string()));
        assert!(terms.contains(&"Kindle".to_string()));
        assert!(terms.contains(&"素笺".to_string()));
        assert!(terms.contains(&"山雨欲来".to_string()));
    }

    #[test]
    fn stardict_reads_gzipped_idx_gz() {
        use flate2::write::GzEncoder;

        let dir = std::env::temp_dir().join(format!("folio_dict_idxgz_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let def = "压缩索引释义";
        let mut idx = Vec::new();
        write_idx_entry(&mut idx, "folio", 0, def.len() as u32);
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&idx).unwrap();
        let idx_gz = enc.finish().unwrap();

        fs::write(
            dir.join("gzdict.ifo"),
            "StarDict's dict ifo file\nbookname=GZ索引词典\nidxoffsetbits=32\n",
        )
        .unwrap();
        fs::write(dir.join("gzdict.idx.gz"), idx_gz).unwrap();
        fs::write(dir.join("gzdict.dict"), def.as_bytes()).unwrap();

        assert!(is_loadable_ifo(&dir.join("gzdict.ifo")));
        let first = lookup_in_dir(&dir, "folio", 3);
        let second = lookup_in_dir(&dir, "Folio", 3);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].dict_name, "GZ索引词典");
        assert_eq!(first[0].definition, def);
        assert_eq!(second, first);

        clear_cache();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stardict_binary_search_sorted_and_unsorted_fallback() {
        let dir = std::env::temp_dir().join(format!("folio_dict_sort_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let entries = [
            ("Apple", "大写苹果"),
            ("apple", "小写苹果"),
            ("banana", "香蕉"),
            ("read", "阅读"),
            ("素笺", "轻盈阅读器"),
        ];
        let mut dict_bytes = Vec::new();
        let mut sorted_idx = Vec::new();
        for (word, def) in entries {
            let off = dict_bytes.len() as u32;
            dict_bytes.extend_from_slice(def.as_bytes());
            write_idx_entry(&mut sorted_idx, word, off, def.len() as u32);
        }

        fs::write(
            dir.join("sorted.ifo"),
            "StarDict's dict ifo file\nbookname=有序词典\nidxoffsetbits=32\n",
        )
        .unwrap();
        fs::write(dir.join("sorted.idx"), sorted_idx).unwrap();
        fs::write(dir.join("sorted.dict"), &dict_bytes).unwrap();

        // Exact case preferred over case-folded match.
        let h_cap = lookup_in_dir(&dir, "Apple", 3);
        assert_eq!(h_cap[0].word, "Apple");
        assert_eq!(h_cap[0].definition, "大写苹果");
        let h_low = lookup_in_dir(&dir, "apple", 3);
        assert_eq!(h_low[0].word, "apple");
        assert_eq!(h_low[0].definition, "小写苹果");
        // Case-insensitive lookup for "APPLE" falls back to lowercase "apple".
        let h_upper = lookup_in_dir(&dir, "APPLE", 3);
        assert_eq!(h_upper[0].word, "apple");
        // Inflection + CJK lookup on sorted index.
        assert_eq!(lookup_in_dir(&dir, "reading", 3)[0].word, "read");
        assert_eq!(lookup_in_dir(&dir, "素笺", 3)[0].definition, "轻盈阅读器");

        // Now verify unsorted index falls back cleanly.
        let unsorted_dir = dir.join("unsorted");
        fs::create_dir_all(&unsorted_dir).unwrap();
        let mut unsorted_idx = Vec::new();
        let mut u_dict = Vec::new();
        for (word, def) in [("zebra", "斑马"), ("apple", "苹果"), ("Apple", "大苹果")] {
            let off = u_dict.len() as u32;
            u_dict.extend_from_slice(def.as_bytes());
            write_idx_entry(&mut unsorted_idx, word, off, def.len() as u32);
        }
        fs::write(
            unsorted_dir.join("unsorted.ifo"),
            "StarDict's dict ifo file\nbookname=无序词典\nidxoffsetbits=32\n",
        )
        .unwrap();
        fs::write(unsorted_dir.join("unsorted.idx"), unsorted_idx).unwrap();
        fs::write(unsorted_dir.join("unsorted.dict"), u_dict).unwrap();

        let u_exact = lookup_in_dir(&unsorted_dir, "Apple", 3);
        assert_eq!(u_exact[0].word, "Apple");
        assert_eq!(u_exact[0].definition, "大苹果");
        let u_ci = lookup_in_dir(&unsorted_dir, "ZEBRA", 3);
        assert_eq!(u_ci[0].word, "zebra");
        assert_eq!(u_ci[0].definition, "斑马");

        clear_cache();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stardict_reads_standard_full_flush_dictzip_chunks() {
        use flate2::{Compress, FlushCompress};

        let dir = std::env::temp_dir().join(format!("folio_dict_dz_ff_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let chunk0 = b"first chunk text"; // 16 bytes
        let chunk1 = b"secondchunk word"; // 16 bytes
        let mut raw_all = Vec::new();
        raw_all.extend_from_slice(chunk0);
        raw_all.extend_from_slice(chunk1);

        let mut comp = Compress::new(Compression::default(), false);
        let mut c0 = Vec::with_capacity(64);
        let mut c1 = Vec::with_capacity(64);
        let status0 = comp
            .compress_vec(chunk0, &mut c0, FlushCompress::Full)
            .unwrap();
        assert_eq!(status0, Status::Ok);
        let status1 = comp
            .compress_vec(chunk1, &mut c1, FlushCompress::Finish)
            .unwrap();
        assert_eq!(status1, Status::StreamEnd);
        assert!(c0.ends_with(&[0x00, 0x00, 0xFF, 0xFF]));

        let chunk_sizes = [c0.len() as u16, c1.len() as u16];
        let mut ra = Vec::new();
        ra.extend_from_slice(&1u16.to_le_bytes()); // ver
        ra.extend_from_slice(&16u16.to_le_bytes()); // chlen
        ra.extend_from_slice(&(chunk_sizes.len() as u16).to_le_bytes()); // chcnt
        for s in &chunk_sizes {
            ra.extend_from_slice(&s.to_le_bytes());
        }
        let mut extra = Vec::new();
        extra.extend_from_slice(b"RA");
        extra.extend_from_slice(&(ra.len() as u16).to_le_bytes());
        extra.extend_from_slice(&ra);

        let mut dz = vec![0x1F, 0x8B, 8, 0x04, 0, 0, 0, 0, 0, 3];
        dz.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        dz.extend_from_slice(&extra);
        dz.extend_from_slice(&c0);
        dz.extend_from_slice(&c1);
        let mut crc = flate2::Crc::new();
        crc.update(&raw_all);
        dz.extend_from_slice(&crc.sum().to_le_bytes());
        dz.extend_from_slice(&(raw_all.len() as u32).to_le_bytes());

        // Verify full sequential gzip stream remains valid.
        let mut decoded = Vec::new();
        GzDecoder::new(dz.as_slice())
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, raw_all);

        let mut idx = Vec::new();
        write_idx_entry(&mut idx, "beta", 0, 11); // "first chunk" from non-final chunk 0
        write_idx_entry(&mut idx, "gamma", 16, 11); // "secondchunk" from final chunk 1

        fs::write(
            dir.join("dzff.ifo"),
            "StarDict's dict ifo file\nbookname=标准DZ词典\nidxoffsetbits=32\n",
        )
        .unwrap();
        fs::write(dir.join("dzff.idx"), idx).unwrap();
        fs::write(dir.join("dzff.dict.dz"), dz).unwrap();

        let h0 = lookup_in_dir(&dir, "beta", 3);
        assert_eq!(h0.len(), 1);
        assert_eq!(h0[0].definition, "first chunk");
        let h1 = lookup_in_dir(&dir, "gamma", 3);
        assert_eq!(h1.len(), 1);
        assert_eq!(h1[0].definition, "secondchunk");

        clear_cache();
        let _ = fs::remove_dir_all(&dir);
    }
}
