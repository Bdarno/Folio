//! Pure-Rust DRM-free MOBI / AZW3 (KF8) parser (zero new crates).
//!
//! Reads PalmDB headers, PalmDOC/MOBI/EXTH metadata, strips trailing record entries,
//! decompresses PalmDOC LZ77 text records, parses lenient MOBI HTML/KF8 markup into
//! Folio `TextBlock`s, extracts embedded cover images, and runs `reconstruct_chapters`
//! so books with missing or flat NCX tables still receive clean chapter TOCs.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use encoding_rs::WINDOWS_1252;

mod huff;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

use crate::book::{
    Book, BookMeta, Chapter, ImageSource, InlineSpan, InlineStyle, TextAlign, TextBlock,
    reconstruct_chapters,
};

const PALMDB_HEADER_LEN: usize = 78;
const COMPRESSION_NONE: u16 = 1;
const COMPRESSION_PALMDOC: u16 = 2;
const COMPRESSION_HUFF_CDIC: u16 = 17_480;
const ENCODING_UTF8: u32 = 65_001;
const MAX_META_READ_BYTES: u64 = 1024 * 1024;
const MAX_DECOMPRESSED_BYTES: usize = 96 * 1024 * 1024;

struct MobiHeader {
    pdb_name: String,
    compression: u16,
    text_record_count: usize,
    encryption: u16,
    encoding: u32,
    version: u32,
    full_name: Option<String>,
    first_image_index: Option<usize>,
    huff_record_offset: usize,
    huff_record_count: usize,
    fdst: Option<usize>,
    extra_data_flags: u16,
    author: Option<String>,
    exth_title: Option<String>,
    cover_offset: Option<usize>,
}

fn read_be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn decode_mobi_bytes(bytes: &[u8], encoding: u32) -> String {
    if encoding == ENCODING_UTF8 {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        // Fallback: try strict UTF-8 first when bytes are actually UTF-8, otherwise Windows-1252.
        match std::str::from_utf8(bytes) {
            Ok(s) => s.to_string(),
            Err(_) => {
                let (decoded, _, _) = WINDOWS_1252.decode(bytes);
                decoded.into_owned()
            }
        }
    }
}

fn parse_palmdb_records(
    bytes: &[u8],
    file_len: usize,
) -> io::Result<(String, Vec<(usize, usize)>)> {
    if bytes.len() < PALMDB_HEADER_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "MOBI file too short for PalmDB header",
        ));
    }

    let name_raw = &bytes[0..32];
    let name_end = name_raw.iter().position(|&b| b == 0).unwrap_or(32);
    let pdb_name = String::from_utf8_lossy(&name_raw[..name_end])
        .replace('_', " ")
        .trim()
        .to_string();

    let num_records = read_be_u16(bytes, 76).unwrap_or(0) as usize;
    if num_records == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "MOBI contains zero PalmDB records",
        ));
    }
    let table_end = PALMDB_HEADER_LEN
        .checked_add(num_records.saturating_mul(8))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "MOBI record table overflow"))?;
    if table_end > bytes.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "MOBI record table truncated",
        ));
    }

    let mut offsets = Vec::with_capacity(num_records);
    for i in 0..num_records {
        let entry = PALMDB_HEADER_LEN + i * 8;
        let off = read_be_u32(bytes, entry).unwrap_or(0) as usize;
        if off < table_end || off > file_len {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "MOBI record offset out of bounds",
            ));
        }
        if let Some(&prev) = offsets.last()
            && off < prev
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "MOBI record offsets are not monotonic",
            ));
        }
        offsets.push(off);
    }

    let mut ranges = Vec::with_capacity(num_records);
    for i in 0..num_records {
        let start = offsets[i];
        let end = offsets.get(i + 1).copied().unwrap_or(file_len);
        ranges.push((start, end));
    }

    Ok((pdb_name, ranges))
}

fn parse_record0(pdb_name: String, rec0: &[u8]) -> io::Result<MobiHeader> {
    if rec0.len() < 16 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "MOBI Record 0 too short for PalmDOC header",
        ));
    }

    let compression = read_be_u16(rec0, 0).unwrap_or(0);
    let text_record_count = read_be_u16(rec0, 8).unwrap_or(0) as usize;
    let encryption = read_be_u16(rec0, 12).unwrap_or(0);

    let mut header = MobiHeader {
        pdb_name,
        compression,
        text_record_count,
        encryption,
        encoding: ENCODING_UTF8,
        version: 0,
        full_name: None,
        first_image_index: None,
        huff_record_offset: 0,
        huff_record_count: 0,
        fdst: None,
        extra_data_flags: 0,
        author: None,
        exth_title: None,
        cover_offset: None,
    };

    if rec0.len() >= 20 && &rec0[16..20] == b"MOBI" {
        let mobi_header_len = read_be_u32(rec0, 20).unwrap_or(0) as usize;
        if let Some(enc) = read_be_u32(rec0, 28) {
            header.encoding = enc;
        }
        if let Some(ver) = read_be_u32(rec0, 36) {
            header.version = ver;
        }
        if let (Some(fn_off), Some(fn_len)) = (read_be_u32(rec0, 84), read_be_u32(rec0, 88)) {
            let start = fn_off as usize;
            let end = start.saturating_add(fn_len as usize);
            if fn_len > 0 && end <= rec0.len() {
                let name = decode_mobi_bytes(&rec0[start..end], header.encoding)
                    .trim()
                    .to_string();
                if !name.is_empty() {
                    header.full_name = Some(name);
                }
            }
        }
        if let Some(img_idx) = read_be_u32(rec0, 108)
            && img_idx != u32::MAX
        {
            header.first_image_index = Some(img_idx as usize);
        }
        header.huff_record_offset = read_be_u32(rec0, 112).unwrap_or(0) as usize;
        header.huff_record_count = read_be_u32(rec0, 116).unwrap_or(0) as usize;
        if header.version >= 8 && read_be_u32(rec0, 196).unwrap_or_default() > 1 {
            header.fdst = read_be_u32(rec0, 192)
                .filter(|v| *v != u32::MAX)
                .map(|v| v as usize);
        }
        let exth_flags = read_be_u32(rec0, 128).unwrap_or(0);
        if mobi_header_len >= 228
            && let Some(flags) = read_be_u16(rec0, 242)
        {
            header.extra_data_flags = flags;
        }

        if (exth_flags & 0x40) != 0
            && let Some(exth_start) = 16usize.checked_add(mobi_header_len)
            && exth_start.saturating_add(12) <= rec0.len()
            && &rec0[exth_start..exth_start + 4] == b"EXTH"
        {
            let exth_count = read_be_u32(rec0, exth_start + 8).unwrap_or(0) as usize;
            let mut cursor = exth_start + 12;
            let mut authors: Vec<String> = Vec::new();
            for _ in 0..exth_count {
                if cursor + 8 > rec0.len() {
                    break;
                }
                let rec_type = read_be_u32(rec0, cursor).unwrap_or(0);
                let rec_len = read_be_u32(rec0, cursor + 4).unwrap_or(0) as usize;
                if rec_len < 8 || rec_len > rec0.len() - cursor {
                    break;
                }
                let payload = &rec0[cursor + 8..cursor + rec_len];
                match rec_type {
                    100 => {
                        let a = decode_mobi_bytes(payload, header.encoding)
                            .trim()
                            .to_string();
                        if !a.is_empty() && !authors.contains(&a) {
                            authors.push(a);
                        }
                    }
                    503 => {
                        let t = decode_mobi_bytes(payload, header.encoding)
                            .trim()
                            .to_string();
                        if !t.is_empty() {
                            header.exth_title = Some(t);
                        }
                    }
                    201 if payload.len() >= 4 => {
                        let off =
                            u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
                        if off != u32::MAX {
                            header.cover_offset = Some(off as usize);
                        }
                    }
                    _ => {}
                }
                cursor += rec_len;
            }
            if !authors.is_empty() {
                header.author = Some(authors.join("、"));
            }
        }
    }

    Ok(header)
}

fn trailing_entry_size(data: &[u8]) -> usize {
    let len = data.len();
    if len == 0 {
        return 0;
    }
    let start = len.saturating_sub(4);
    let mut num = 0usize;
    let mut shift = 0u32;
    for &b in data[start..len].iter().rev() {
        num |= ((b & 0x7F) as usize) << shift;
        if (b & 0x80) != 0 {
            break;
        }
        shift += 7;
    }
    num
}

fn strip_trailing_entries(mut record: &[u8], extra_flags: u16) -> &[u8] {
    if extra_flags == 0 {
        return record;
    }
    // Bits 1..=15 encode backward varint-sized trailing entries.
    for bit in (1..=15).rev() {
        if (extra_flags & (1 << bit)) != 0 {
            let size = trailing_entry_size(record);
            if size > 0 && size <= record.len() {
                record = &record[..record.len() - size];
            } else {
                break;
            }
        }
    }
    // Bit 0 encodes multibyte UTF-8 overlap length `(last & 0x03) + 1`.
    if (extra_flags & 1) != 0 && !record.is_empty() {
        let overlap = ((record[record.len() - 1] & 0x03) + 1) as usize;
        if overlap <= record.len() {
            record = &record[..record.len() - overlap];
        }
    }
    record
}

/// Decompress a single PalmDOC LZ77 text record.
pub fn decompress_palmdoc(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len().saturating_mul(2).max(256));
    let mut i = 0usize;
    while i < input.len() {
        let b = input[i];
        i += 1;
        match b {
            0x00 => out.push(0x00),
            0x01..=0x08 => {
                let count = b as usize;
                let end = (i + count).min(input.len());
                out.extend_from_slice(&input[i..end]);
                i = end;
            }
            0x09..=0x7F => out.push(b),
            0x80..=0xBF => {
                if i >= input.len() {
                    break;
                }
                let next = input[i];
                i += 1;
                let pair = ((b as u16) << 8) | (next as u16);
                let dist = ((pair >> 3) & 0x07FF) as usize;
                let len = ((pair & 0x07) + 3) as usize;
                if dist == 0 || dist > out.len() {
                    continue;
                }
                for _ in 0..len {
                    let ch = out[out.len() - dist];
                    out.push(ch);
                }
            }
            0xC0..=0xFF => {
                out.push(b' ');
                out.push(b ^ 0x80);
            }
        }
    }
    out
}

/// Fast bookshelf metadata extractor reading only the PalmDB header + Record 0.
pub fn extract_mobi_meta(path: &Path) -> Option<BookMeta> {
    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("未命名书籍")
        .to_string();
    let ext_is_azw3 = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("azw3"));

    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_META_READ_BYTES).read_to_end(&mut buf).ok()?;
    if buf.len() < PALMDB_HEADER_LEN {
        return None;
    }

    let name_end = buf[0..32].iter().position(|&b| b == 0).unwrap_or(32);
    let pdb_name = String::from_utf8_lossy(&buf[..name_end])
        .replace('_', " ")
        .trim()
        .to_string();

    let num_records = read_be_u16(&buf, 76)? as usize;
    if num_records == 0 {
        return None;
    }
    let table_end = PALMDB_HEADER_LEN.checked_add(num_records.saturating_mul(8))?;
    if table_end > buf.len() {
        return None;
    }
    let rec0_start = read_be_u32(&buf, PALMDB_HEADER_LEN)? as usize;
    let rec0_end = if num_records > 1 {
        read_be_u32(&buf, PALMDB_HEADER_LEN + 8)? as usize
    } else {
        buf.len()
    };
    if rec0_start >= rec0_end || rec0_end > buf.len() {
        return None;
    }

    let header = parse_record0(pdb_name, &buf[rec0_start..rec0_end]).ok()?;
    let title = header
        .exth_title
        .or(header.full_name)
        .or_else(|| (!header.pdb_name.is_empty()).then_some(header.pdb_name))
        .unwrap_or(fallback_title);
    let format = if header.version >= 8 || ext_is_azw3 {
        "AZW3".to_string()
    } else {
        "MOBI".to_string()
    };

    Some(BookMeta {
        title,
        author: header.author,
        chapters_hint: 1,
        format,
    })
}

struct Records<'a, R> {
    input: R,
    ranges: Vec<(usize, usize)>,
    path: Option<&'a Path>,
}

impl<R: Read + Seek> Records<'_, R> {
    fn read(&mut self, index: usize, limit: usize) -> io::Result<Vec<u8>> {
        let &(start, end) = self
            .ranges
            .get(index)
            .ok_or_else(|| invalid("missing PalmDB record"))?;
        if end - start > limit {
            return Err(invalid("oversize PalmDB record"));
        }
        self.input.seek(SeekFrom::Start(start as u64))?;
        let mut data = vec![0; end - start];
        self.input.read_exact(&mut data)?;
        Ok(data)
    }

    fn image(&mut self, index: usize) -> Option<(ImageSource, bool)> {
        let &(start, end) = self.ranges.get(index)?;
        let len = end - start;
        if !(3..=32 * 1024 * 1024).contains(&len) {
            return None;
        }
        self.input.seek(SeekFrom::Start(start as u64)).ok()?;
        let mut head = [0; 8];
        self.input.read_exact(&mut head[..len.min(8)]).ok()?;
        let jpeg = head.starts_with(&[0xff, 0xd8, 0xff]);
        if !jpeg && &head != b"\x89PNG\r\n\x1a\n" {
            return None;
        }
        let source = match self.path {
            Some(path) => ImageSource::MobiRecord {
                path: path.to_owned(),
                offset: start as u64,
                len,
            },
            None => ImageSource::Embedded(self.read(index, len).ok()?),
        };
        Some((source, jpeg))
    }

    fn read_text(&mut self, base: usize, header: &MobiHeader) -> io::Result<Vec<u8>> {
        let mut dictionary = Vec::new();
        let mut decoder = match header.compression {
            COMPRESSION_NONE | COMPRESSION_PALMDOC => None,
            COMPRESSION_HUFF_CDIC => {
                let start = base
                    .checked_add(header.huff_record_offset)
                    .ok_or_else(|| invalid("HUFF index overflow"))?;
                let end = start
                    .checked_add(header.huff_record_count)
                    .filter(|end| *end <= self.ranges.len())
                    .ok_or_else(|| invalid("invalid HUFF record count"))?;
                let mut left = huff::MAX_DICTIONARY_BYTES;
                for index in start..end {
                    let data = self.read(index, left)?;
                    left -= data.len();
                    dictionary.push(data);
                }
                Some(huff::Decoder::new(&dictionary)?)
            }
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("unsupported MOBI compression scheme: {other}"),
                ));
            }
        };
        let mut text = Vec::new();
        for index in base + 1..=base + header.text_record_count {
            let record = self.read(index, 1024 * 1024)?;
            let data = strip_trailing_entries(&record, header.extra_data_flags);
            if let Some(decoder) = &mut decoder {
                decoder.unpack(data, &mut text)?;
            } else if header.compression == COMPRESSION_PALMDOC {
                text.extend_from_slice(&decompress_palmdoc(data));
            } else {
                text.extend_from_slice(data);
            }
            if text.len() > MAX_DECOMPRESSED_BYTES {
                return Err(invalid("MOBI decompressed text exceeds safety limit"));
            }
        }
        Ok(text)
    }

    fn read_edition(
        &mut self,
        base: usize,
        header: &MobiHeader,
        legacy: &MobiHeader,
        fallback: &str,
    ) -> io::Result<Book> {
        if header.encryption != 0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "DRM-encrypted MOBI/AZW3 files are not supported",
            ));
        }
        let raw = self.read_text(base, header)?;
        // The first FDST flow is markup. Other flows (CSS, SVG, etc.) are not body text.
        let fdst = header
            .fdst
            .and_then(|idx| base.checked_add(idx))
            .map(|idx| self.read(idx, 1024 * 1024))
            .transpose()?;
        let (markup, styles) = split_flows(&raw, fdst.as_deref())?;
        let html = decode_mobi_bytes(markup, header.encoding);
        drop(raw);

        // In joint files KF8 can refer to legacy resources before BOUNDARY.
        let primary = legacy
            .first_image_index
            .filter(|&i| i > 0 && i < base.saturating_sub(1));
        let local = header.first_image_index.and_then(|i| base.checked_add(i));
        let mut image = |offset: usize| {
            let shared = primary
                .and_then(|i| i.checked_add(offset))
                .filter(|&i| i < base.saturating_sub(1));
            shared.and_then(|i| self.image(i)).or_else(|| {
                let first = local?;
                // Some joint files continue numbering after the shared resources.
                let before = primary.map_or(0, |i| base - 1 - i);
                offset
                    .checked_sub(before)
                    .and_then(|n| first.checked_add(n))
                    .and_then(|i| self.image(i))
                    .or_else(|| first.checked_add(offset).and_then(|i| self.image(i)))
            })
        };
        let chapters = parse_mobi_html(&html, &styles, &mut image);
        drop(html);
        let chapters = reconstruct_chapters(chapters, false);
        if chapters.is_empty() {
            return Err(invalid("MOBI contains no readable content"));
        }
        let cover = header.cover_offset.or(legacy.cover_offset).and_then(image);
        let title = header
            .exth_title
            .as_ref()
            .or(header.full_name.as_ref())
            .or(legacy.exth_title.as_ref())
            .or(legacy.full_name.as_ref())
            .or_else(|| (!legacy.pdb_name.is_empty()).then_some(&legacy.pdb_name))
            .map_or_else(|| fallback.to_owned(), Clone::clone);
        Ok(Book {
            title,
            author: header.author.clone().or_else(|| legacy.author.clone()),
            chapters,
            footnotes: HashMap::new(),
            cover,
        })
    }
}

fn parse_mobi<R: Read + Seek>(
    fallback: String,
    mut input: R,
    path: Option<&Path>,
) -> io::Result<Book> {
    let size =
        usize::try_from(input.seek(SeekFrom::End(0))?).map_err(|_| invalid("PalmDB too large"))?;
    input.rewind()?;
    let mut table = vec![0; PALMDB_HEADER_LEN];
    input.read_exact(&mut table)?;
    let count = read_be_u16(&table, 76).unwrap_or_default() as usize;
    table.resize(PALMDB_HEADER_LEN + count * 8, 0);
    input.read_exact(&mut table[PALMDB_HEADER_LEN..])?;
    let (name, ranges) = parse_palmdb_records(&table, size)?;
    let mut records = Records {
        input,
        ranges,
        path,
    };
    let legacy = parse_record0(name, &records.read(0, MAX_META_READ_BYTES as usize)?)?;
    if legacy.encryption == 0 && legacy.version < 8 {
        for index in 1 + legacy.text_record_count..count.saturating_sub(1) {
            let (start, end) = records.ranges[index];
            if end - start != 8 || records.read(index, 8)? != b"BOUNDARY" {
                continue;
            }
            let base = index + 1;
            if let Ok(raw) = records.read(base, MAX_META_READ_BYTES as usize)
                && let Ok(kf8) = parse_record0(String::new(), &raw)
                && kf8.version >= 8
                && let Ok(book) = records.read_edition(base, &kf8, &legacy, &fallback)
            {
                return Ok(book);
            }
            // A broken or unsupported second rendition must not hide the readable original.
            break;
        }
    }
    records.read_edition(0, &legacy, &legacy, &fallback)
}

pub fn parse_mobi_file(title: String, file: File, path: &Path) -> io::Result<Book> {
    parse_mobi(title, file, Some(path))
}

pub fn parse_mobi_bytes(title: String, bytes: &[u8]) -> io::Result<Book> {
    parse_mobi(title, Cursor::new(bytes), None)
}

type ClassStyles = HashMap<String, String>;

fn split_flows<'a>(raw: &'a [u8], fdst: Option<&[u8]>) -> io::Result<(&'a [u8], ClassStyles)> {
    let mut styles = ClassStyles::new();
    let Some(fdst) = fdst else {
        return Ok((raw, styles));
    };
    let count = read_be_u32(fdst, 8).unwrap_or_default() as usize;
    if !fdst.starts_with(b"FDST") || count == 0 || count > fdst.len().saturating_sub(12) / 8 {
        return Err(invalid("malformed FDST"));
    }
    let mut markup = &raw[..0];
    for i in 0..count {
        let start = read_be_u32(fdst, 12 + 8 * i).unwrap_or_default() as usize;
        let end = read_be_u32(fdst, 16 + 8 * i).unwrap_or_default() as usize;
        let flow = raw
            .get(start..end)
            .ok_or_else(|| invalid("FDST flow out of bounds"))?;
        if i == 0 {
            markup = flow;
            continue;
        }
        if flow.len() > 1024 * 1024 || flow.starts_with(b"<") {
            continue;
        }
        for rule in String::from_utf8_lossy(flow).split('}') {
            let Some((selector, css)) = rule.split_once('{') else {
                continue;
            };
            let Some(class) = selector.trim().strip_prefix('.') else {
                continue;
            };
            if !class.is_empty() && class.len() < 128 && styles.len() < 4096 && css.len() <= 1024 {
                styles.insert(class.to_string(), css.to_ascii_lowercase());
            }
        }
    }
    Ok((markup, styles))
}

// MOBI permits unquoted attributes and mixed-case names.
fn attribute<'a>(mut attrs: &'a str, key: &str) -> Option<&'a str> {
    loop {
        attrs = attrs.trim_start();
        let split = attrs.find(|c: char| c == '=' || c.is_whitespace())?;
        let name = &attrs[..split];
        attrs = attrs[split..].trim_start();
        let Some(rest) = attrs.strip_prefix('=') else {
            continue;
        };
        attrs = rest.trim_start();
        let value;
        if let Some(quote @ ('\'' | '"')) = attrs.chars().next() {
            (value, attrs) = attrs[1..].split_once(quote)?;
        } else {
            (value, attrs) = attrs.split_at(attrs.find(char::is_whitespace).unwrap_or(attrs.len()));
        }
        if name.eq_ignore_ascii_case(key) {
            return Some(value);
        }
    }
}

fn image_offset(attrs: &str) -> Option<usize> {
    let id = if let Some(num) = attribute(attrs, "recindex") {
        num.parse::<usize>().ok()?
    } else {
        let src = attribute(attrs, "src")
            .or_else(|| attribute(attrs, "xlink:href"))
            .or_else(|| attribute(attrs, "href"))?;
        let num = src.strip_prefix("kindle:embed:")?.split('?').next()?;
        usize::from_str_radix(num, 32).ok()?
    };
    id.checked_sub(1)
}

fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';').filter(|&p| p <= 12) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = if let Some(hex) = entity
            .strip_prefix("#x")
            .or_else(|| entity.strip_prefix("#X"))
        {
            u32::from_str_radix(hex, 16)
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string())
        } else if let Some(dec) = entity.strip_prefix('#') {
            dec.parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string())
        } else {
            match entity {
                "amp" => Some("&".to_string()),
                "lt" => Some("<".to_string()),
                "gt" => Some(">".to_string()),
                "quot" => Some("\"".to_string()),
                "apos" => Some("'".to_string()),
                "nbsp" => Some(" ".to_string()),
                "mdash" => Some("—".to_string()),
                "ndash" => Some("–".to_string()),
                "hellip" => Some("…".to_string()),
                "lsquo" => Some("‘".to_string()),
                "rsquo" => Some("’".to_string()),
                "ldquo" => Some("“".to_string()),
                "rdquo" => Some("”".to_string()),
                "copy" => Some("©".to_string()),
                _ => None,
            }
        };
        if let Some(ch) = decoded {
            out.push_str(&ch);
        } else {
            out.push('&');
            out.push_str(entity);
            out.push(';');
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn parse_align_attr(attrs: &str) -> Option<TextAlign> {
    let lower = attrs.to_ascii_lowercase();
    if lower.contains("text-align:center")
        || lower.contains("text-align: center")
        || lower.contains("align=\"center\"")
        || lower.contains("align='center'")
        || lower.contains("align=center")
    {
        Some(TextAlign::Center)
    } else if lower.contains("text-align:right")
        || lower.contains("text-align: right")
        || lower.contains("align=\"right\"")
        || lower.contains("align='right'")
        || lower.contains("align=right")
    {
        Some(TextAlign::Right)
    } else {
        None
    }
}

fn push_mobi_text(s: &str, style: InlineStyle, preserve_ws: bool, spans: &mut Vec<InlineSpan>) {
    if s.is_empty() {
        return;
    }
    let normalized = if preserve_ws {
        s.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        let mut out = String::with_capacity(s.len());
        let mut prev_ws = false;
        for ch in s.chars() {
            if ch == '\r' || ch == '\n' || ch == '\t' || ch == ' ' {
                if !prev_ws {
                    out.push(' ');
                    prev_ws = true;
                }
            } else {
                out.push(ch);
                prev_ws = false;
            }
        }
        out
    };
    if normalized.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.style == style
        && last.footnote_id.is_none()
    {
        if !preserve_ws && last.text.ends_with(' ') && normalized.starts_with(' ') {
            last.text.push_str(&normalized[1..]);
        } else {
            last.text.push_str(&normalized);
        }
        return;
    }
    spans.push(InlineSpan::styled(normalized, style));
}

fn trim_mobi_spans(mut spans: Vec<InlineSpan>) -> Vec<InlineSpan> {
    while let Some(first) = spans.first_mut() {
        let trimmed = first
            .text
            .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
        if trimmed.is_empty() {
            spans.remove(0);
        } else {
            if trimmed.len() != first.text.len() {
                first.text = trimmed.to_string();
            }
            break;
        }
    }
    while let Some(last) = spans.last_mut() {
        let trimmed = last
            .text
            .trim_end_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
        if trimmed.is_empty() {
            spans.pop();
        } else {
            if trimmed.len() != last.text.len() {
                last.text = trimmed.to_string();
            }
            break;
        }
    }
    spans
}

fn spans_to_plain(spans: &[InlineSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        out.push_str(&s.text);
    }
    out
}

#[derive(Default)]
struct HtmlParserState {
    chapters: Vec<Chapter>,
    cur_blocks: Vec<TextBlock>,
    cur_spans: Vec<InlineSpan>,
    style_stack: Vec<(String, InlineStyle)>,
    heading_level: Option<u8>,
    active_align: TextAlign,
    in_blockquote: usize,
    in_list_item: bool,
    in_pre: usize,
    skip_depth: usize,
    in_table: bool,
    table_headers: Vec<String>,
    table_rows: Vec<Vec<String>>,
    table_cur_row: Vec<String>,
    table_row_is_header: bool,
    table_in_cell: bool,
    table_cell_buf: String,
    first_heading: Option<String>,
}

impl HtmlParserState {
    fn current_style(&self) -> InlineStyle {
        self.style_stack.last().map(|(_, s)| *s).unwrap_or_default()
    }

    fn flush_block(&mut self) {
        let spans = trim_mobi_spans(std::mem::take(&mut self.cur_spans));
        let align = std::mem::take(&mut self.active_align);
        if spans.is_empty() {
            return;
        }
        if let Some(level) = self.heading_level {
            if level == 1 && self.first_heading.is_none() {
                let h = spans_to_plain(&spans);
                let trimmed = h.trim();
                if !trimmed.is_empty() {
                    self.first_heading = Some(trimmed.to_string());
                }
            }
            self.cur_blocks.push(TextBlock::Heading { level, spans });
        } else if self.in_pre > 0 {
            self.cur_blocks
                .push(TextBlock::CodeBlock(spans_to_plain(&spans)));
        } else if self.in_blockquote > 0 {
            self.cur_blocks.push(TextBlock::BlockQuote(spans));
        } else if self.in_list_item {
            self.cur_blocks.push(TextBlock::ListItem {
                marker: "•".to_string(),
                spans,
            });
        } else if align != TextAlign::Left {
            self.cur_blocks
                .push(TextBlock::AlignedParagraph { align, spans });
        } else {
            self.cur_blocks.push(TextBlock::Paragraph(spans));
        }
    }

    fn finish_chapter(&mut self) {
        self.flush_block();
        let blocks = std::mem::take(&mut self.cur_blocks);
        let first_h = self.first_heading.take();
        if blocks.is_empty() {
            return;
        }
        let title = first_h.unwrap_or_else(|| format!("第 {} 节", self.chapters.len() + 1));
        self.chapters.push(Chapter {
            title,
            toc_level: 0,
            blocks,
            footnotes: HashMap::new(),
        });
    }

    fn handle_text(&mut self, raw: &str) {
        if self.skip_depth > 0 {
            return;
        }
        let decoded = decode_html_entities(raw);
        if self.table_in_cell {
            self.table_cell_buf.push_str(&decoded);
            return;
        }
        let style = self.current_style();
        let preserve = self.in_pre > 0;
        push_mobi_text(&decoded, style, preserve, &mut self.cur_spans);
    }

    fn handle_open_tag(&mut self, tag: &str, attrs: &str, self_closing: bool) {
        match tag {
            "head" | "style" | "script" => {
                if !self_closing {
                    self.skip_depth += 1;
                }
                return;
            }
            "mbp:pagebreak" => {
                self.finish_chapter();
                return;
            }
            _ => {}
        }
        if self.skip_depth > 0 {
            return;
        }

        match tag {
            "h1" | "h2" | "h3" | "h4" => {
                self.flush_block();
                self.heading_level = Some(match tag {
                    "h1" => 1,
                    "h2" => 2,
                    "h3" => 3,
                    _ => 4,
                });
            }
            "p" | "div" => {
                self.flush_block();
                if let Some(a) = parse_align_attr(attrs) {
                    self.active_align = a;
                }
            }
            "br" => {
                if self.table_in_cell {
                    self.table_cell_buf.push(' ');
                } else if self.in_pre > 0 || self.in_blockquote > 0 {
                    self.cur_spans
                        .push(InlineSpan::styled("\n", self.current_style()));
                } else {
                    self.flush_block();
                }
            }
            "hr" => {
                self.flush_block();
                self.cur_blocks.push(TextBlock::ThematicBreak);
            }
            "blockquote" => {
                self.flush_block();
                if !self_closing {
                    self.in_blockquote += 1;
                }
            }
            "li" => {
                self.flush_block();
                if !self_closing {
                    self.in_list_item = true;
                }
            }
            "pre" => {
                self.flush_block();
                if !self_closing {
                    self.in_pre += 1;
                }
            }
            "table" => {
                self.flush_block();
                self.in_table = !self_closing;
                self.table_headers.clear();
                self.table_rows.clear();
                self.table_cur_row.clear();
                self.table_in_cell = false;
                self.table_cell_buf.clear();
            }
            "tr" if self.in_table => {
                self.table_cur_row.clear();
                self.table_row_is_header = false;
            }
            "th" | "td" if self.in_table => {
                self.table_in_cell = true;
                self.table_cell_buf.clear();
                if tag == "th" {
                    self.table_row_is_header = true;
                }
            }
            "b" | "strong" | "i" | "em" | "code" | "u" | "s" | "del" | "strike" | "sup" | "sub"
                if !self_closing =>
            {
                let mut st = self.current_style();
                match tag {
                    "b" | "strong" => st.bold = true,
                    "i" | "em" => st.italic = true,
                    "code" => st.code = true,
                    "u" => st.underline = true,
                    "s" | "del" | "strike" => st.strike = true,
                    "sup" => st.sup = true,
                    "sub" => st.sub = true,
                    _ => {}
                }
                self.style_stack.push((tag.to_string(), st));
            }
            _ => {}
        }
    }

    fn handle_close_tag(&mut self, tag: &str) {
        match tag {
            "head" | "style" | "script" => {
                self.skip_depth = self.skip_depth.saturating_sub(1);
                return;
            }
            _ => {}
        }
        if self.skip_depth > 0 {
            return;
        }

        if matches!(tag, "p" | "div" | "span")
            && let Some(pos) = self.style_stack.iter().rposition(|(t, _)| t == tag)
        {
            self.style_stack.truncate(pos);
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" => {
                self.flush_block();
                self.heading_level = None;
            }
            "p" | "div" => {
                self.flush_block();
            }
            "blockquote" => {
                self.flush_block();
                self.in_blockquote = self.in_blockquote.saturating_sub(1);
            }
            "li" => {
                self.flush_block();
                self.in_list_item = false;
            }
            "pre" => {
                self.flush_block();
                self.in_pre = self.in_pre.saturating_sub(1);
            }
            "th" | "td" if self.in_table && self.table_in_cell => {
                let cell = self
                    .table_cell_buf
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                self.table_cur_row.push(cell);
                self.table_cell_buf.clear();
                self.table_in_cell = false;
            }
            "tr" if self.in_table => {
                let row = std::mem::take(&mut self.table_cur_row);
                if !row.is_empty() {
                    if self.table_row_is_header && self.table_headers.is_empty() {
                        self.table_headers = row;
                    } else {
                        self.table_rows.push(row);
                    }
                }
            }
            "table" if self.in_table => {
                if !self.table_headers.is_empty() || !self.table_rows.is_empty() {
                    self.cur_blocks.push(TextBlock::Table {
                        headers: std::mem::take(&mut self.table_headers),
                        rows: std::mem::take(&mut self.table_rows),
                    });
                }
                self.in_table = false;
                self.table_in_cell = false;
            }
            "b" | "strong" | "i" | "em" | "code" | "u" | "s" | "del" | "strike" | "sup" | "sub" => {
                if let Some(pos) = self.style_stack.iter().rposition(|(t, _)| t == tag) {
                    self.style_stack.truncate(pos);
                }
            }
            _ => {}
        }
    }
}

fn parse_mobi_html(
    html: &str,
    styles: &ClassStyles,
    mut image: impl FnMut(usize) -> Option<(ImageSource, bool)>,
) -> Vec<Chapter> {
    let mut state = HtmlParserState::default();
    let bytes = html.as_bytes();
    let mut pos = 0usize;

    while pos < bytes.len() {
        let Some(rel_lt) = bytes[pos..].iter().position(|&b| b == b'<') else {
            state.handle_text(&html[pos..]);
            break;
        };
        if rel_lt > 0 {
            state.handle_text(&html[pos..pos + rel_lt]);
        }
        let tag_start = pos + rel_lt + 1;
        if tag_start >= bytes.len() {
            break;
        }
        // Skip HTML comments <!-- ... -->
        if html[tag_start..].starts_with("!--") {
            if let Some(rel_end) = html[tag_start + 3..].find("-->") {
                pos = tag_start + 3 + rel_end + 3;
            } else {
                break;
            }
            continue;
        }
        // Find matching '>' outside quotes.
        let mut cursor = tag_start;
        let mut quote: Option<u8> = None;
        let mut tag_end = None;
        while cursor < bytes.len() {
            let b = bytes[cursor];
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None if b == b'"' || b == b'\'' => quote = Some(b),
                None if b == b'>' => {
                    tag_end = Some(cursor);
                    break;
                }
                None => {}
            }
            cursor += 1;
        }
        let Some(gt) = tag_end else {
            break;
        };
        let raw_tag = html[tag_start..gt].trim();
        pos = gt + 1;

        if raw_tag.is_empty() || raw_tag.starts_with('!') || raw_tag.starts_with('?') {
            continue;
        }
        if let Some(close_rest) = raw_tag.strip_prefix('/') {
            let name = close_rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !name.is_empty() {
                state.handle_close_tag(&name);
            }
        } else {
            let self_closing = raw_tag.ends_with('/');
            let body = raw_tag.trim_end_matches('/').trim();
            let split_idx = body
                .find(|c: char| c.is_whitespace() || c == '/')
                .unwrap_or(body.len());
            let name = body[..split_idx].to_ascii_lowercase();
            let attrs = &body[split_idx..];
            if name.is_empty() {
                continue;
            }
            if matches!(name.as_str(), "img" | "image") && state.skip_depth == 0 {
                if let Some((source, is_jpeg)) = image_offset(attrs).and_then(&mut image) {
                    state.flush_block();
                    let alt = attribute(attrs, "alt")
                        .filter(|s| !s.trim().is_empty())
                        .map(decode_html_entities);
                    state.cur_blocks.push(TextBlock::Image {
                        alt,
                        caption: None,
                        source,
                        is_jpeg,
                    });
                }
                continue;
            }
            state.handle_open_tag(&name, attrs, self_closing);
            if !self_closing
                && state.skip_depth == 0
                && matches!(name.as_str(), "p" | "div" | "span")
            {
                let mut style = state.current_style();
                let rules = attribute(attrs, "class")
                    .unwrap_or_default()
                    .split_whitespace()
                    .filter_map(|c| styles.get(c).map(String::as_str))
                    .chain(attribute(attrs, "style"));
                for css in rules {
                    if let Some(align) = parse_align_attr(css) {
                        state.active_align = align;
                    }
                    for prop in css.split(';') {
                        let Some((key, value)) = prop.split_once(':') else {
                            continue;
                        };
                        match (key.trim(), value.trim()) {
                            ("font-weight", "bold" | "700" | "800" | "900") => style.bold = true,
                            ("font-style", "italic" | "oblique") => style.italic = true,
                            ("text-decoration", "underline") => style.underline = true,
                            ("text-decoration", "line-through") => style.strike = true,
                            _ => {}
                        }
                    }
                }
                state.style_stack.push((name, style));
            }
        }
    }

    state.finish_chapter();
    state.chapters
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_palmdoc_literals(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for chunk in data.chunks(8) {
            out.push(chunk.len() as u8);
            out.extend_from_slice(chunk);
        }
        out
    }

    fn build_minimal_mobi(
        title: &str,
        author: &str,
        html: &str,
        use_lz77: bool,
        version: u32,
    ) -> Vec<u8> {
        let text_bytes = html.as_bytes();
        let compressed = if use_lz77 {
            encode_palmdoc_literals(text_bytes)
        } else {
            text_bytes.to_vec()
        };

        // Build EXTH header: author (100) + title (503).
        let mut exth = Vec::new();
        exth.extend_from_slice(b"EXTH");
        exth.extend_from_slice(&0u32.to_be_bytes()); // patched below
        exth.extend_from_slice(&2u32.to_be_bytes()); // 2 records

        let author_b = author.as_bytes();
        exth.extend_from_slice(&100u32.to_be_bytes());
        exth.extend_from_slice(&((8 + author_b.len()) as u32).to_be_bytes());
        exth.extend_from_slice(author_b);

        let title_b = title.as_bytes();
        exth.extend_from_slice(&503u32.to_be_bytes());
        exth.extend_from_slice(&((8 + title_b.len()) as u32).to_be_bytes());
        exth.extend_from_slice(title_b);

        let exth_len = exth.len() as u32;
        exth[4..8].copy_from_slice(&exth_len.to_be_bytes());

        // Build Record 0: 16B PalmDOC + 232B MOBI + EXTH + full_name.
        let mobi_len = 232usize;
        let full_name_off = 16 + mobi_len + exth.len();
        let mut rec0 = vec![0u8; full_name_off];
        let comp = if use_lz77 {
            COMPRESSION_PALMDOC
        } else {
            COMPRESSION_NONE
        };
        rec0[0..2].copy_from_slice(&comp.to_be_bytes());
        rec0[4..8].copy_from_slice(&(text_bytes.len() as u32).to_be_bytes());
        rec0[8..10].copy_from_slice(&1u16.to_be_bytes()); // 1 text record
        rec0[10..12].copy_from_slice(&4096u16.to_be_bytes());
        rec0[12..14].copy_from_slice(&0u16.to_be_bytes()); // no DRM

        rec0[16..20].copy_from_slice(b"MOBI");
        rec0[20..24].copy_from_slice(&(mobi_len as u32).to_be_bytes());
        rec0[28..32].copy_from_slice(&ENCODING_UTF8.to_be_bytes());
        rec0[36..40].copy_from_slice(&version.to_be_bytes());
        rec0[84..88].copy_from_slice(&(full_name_off as u32).to_be_bytes());
        rec0[88..92].copy_from_slice(&(title_b.len() as u32).to_be_bytes());
        rec0[108..112].copy_from_slice(&u32::MAX.to_be_bytes());
        rec0[128..132].copy_from_slice(&0x40u32.to_be_bytes()); // EXTH flag
        rec0[16 + mobi_len..16 + mobi_len + exth.len()].copy_from_slice(&exth);
        rec0.extend_from_slice(title_b);

        // Assemble PalmDB with 2 records (rec0 + text record).
        let mut pdb = vec![0u8; PALMDB_HEADER_LEN + 2 * 8];
        let name_bytes = b"TestBook";
        pdb[..name_bytes.len()].copy_from_slice(name_bytes);
        pdb[60..68].copy_from_slice(b"BOOKMOBI");
        pdb[76..78].copy_from_slice(&2u16.to_be_bytes());

        let r0_off = pdb.len() as u32;
        let r1_off = r0_off + rec0.len() as u32;
        pdb[PALMDB_HEADER_LEN..PALMDB_HEADER_LEN + 4].copy_from_slice(&r0_off.to_be_bytes());
        pdb[PALMDB_HEADER_LEN + 8..PALMDB_HEADER_LEN + 12].copy_from_slice(&r1_off.to_be_bytes());
        pdb.extend_from_slice(&rec0);
        pdb.extend_from_slice(&compressed);
        pdb
    }

    fn palmdb(records: &[&[u8]]) -> Vec<u8> {
        let mut bytes = vec![0; PALMDB_HEADER_LEN + records.len() * 8];
        bytes[60..68].copy_from_slice(b"BOOKMOBI");
        bytes[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
        for (index, record) in records.iter().enumerate() {
            let offset = bytes.len() as u32;
            let pos = PALMDB_HEADER_LEN + index * 8;
            bytes[pos..pos + 4].copy_from_slice(&offset.to_be_bytes());
            bytes.extend_from_slice(record);
        }
        bytes
    }

    fn header(version: u32) -> Vec<u8> {
        let data = build_minimal_mobi("样本", "作者", "", false, version);
        let (_, ranges) = parse_palmdb_records(&data, data.len()).unwrap();
        data[ranges[0].0..ranges[0].1].to_vec()
    }

    fn dictionaries(first: &[u8]) -> Vec<Vec<u8>> {
        // Short codes 0xff, 0xfe, 0xfd select phrases 0, 1, 2 respectively.
        let mut huff = vec![0; 1304];
        huff[..8].copy_from_slice(b"HUFF\0\0\0\x18");
        huff[8..12].copy_from_slice(&24u32.to_be_bytes());
        huff[12..16].copy_from_slice(&1048u32.to_be_bytes());
        for entry in huff[24..1048].as_chunks_mut::<4>().0 {
            entry.copy_from_slice(&0xff88u32.to_be_bytes());
        }
        // 0000000000 uses the second table, refining length 9 to 10.
        huff[24..28].copy_from_slice(&9u32.to_be_bytes());
        huff[1112..1116].copy_from_slice(&1u32.to_be_bytes());
        huff[1124..1128].copy_from_slice(&1u32.to_be_bytes());
        let mut records = vec![huff];
        let phrases = [
            (first, false),
            (r#"<p>春"#.as_bytes(), true),
            (r#"日</p>"#.as_bytes(), true),
        ];
        for chunk in phrases.chunks(2) {
            let mut cdic = b"CDIC\0\0\0\x10\0\0\0\x03\0\0\0\x01".to_vec();
            cdic.resize(16 + chunk.len() * 2, 0);
            for (i, &(data, literal)) in chunk.iter().enumerate() {
                let offset = (cdic.len() - 16) as u16;
                cdic[16 + 2 * i..18 + 2 * i].copy_from_slice(&offset.to_be_bytes());
                let flags = data.len() as u16 | if literal { 0x8000 } else { 0 };
                cdic.extend_from_slice(&flags.to_be_bytes());
                cdic.extend_from_slice(data);
            }
            records.push(cdic);
        }
        records
    }

    #[test]
    fn huff_recursive_phrases_span_cdic_records_and_long_codes() {
        let dict = dictionaries(&[0xfe, 0xfd]);
        let mut h = header(6);
        h[0..2].copy_from_slice(&COMPRESSION_HUFF_CDIC.to_be_bytes());
        h[112..116].copy_from_slice(&2u32.to_be_bytes());
        h[116..120].copy_from_slice(&3u32.to_be_bytes());
        let data = palmdb(&[&h, &[0xff, 0xff], &dict[0], &dict[1], &dict[2]]);
        let book = parse_mobi_bytes(String::new(), &data).unwrap();
        assert_eq!(book.search("春日", 10).len(), 2);
        let mut decoder = huff::Decoder::new(&dict).unwrap();
        let mut result = Vec::new();
        decoder.unpack(&[0, 0], &mut result).unwrap();
        assert_eq!(result, r#"<p>春"#.as_bytes());
    }

    #[test]
    fn huff_rejects_cycles_and_bad_offsets() {
        let mut dict = dictionaries(&[0xff]);
        assert!(
            huff::Decoder::new(&dict)
                .unwrap()
                .unpack(&[0xff], &mut Vec::new())
                .is_err()
        );
        dict[1][16..18].copy_from_slice(&u16::MAX.to_be_bytes());
        assert!(huff::Decoder::new(&dict).is_err());
        dict[0][8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(huff::Decoder::new(&dict).is_err());
    }

    #[test]
    fn mobi_inline_images_use_one_based_indices_and_file_backed_records() {
        let mut h = header(6);
        h[108..112].copy_from_slice(&2u32.to_be_bytes());
        let html = r#"<p>前<img recindex="0001" alt="图一">后</p><img src='kindle:embed:0002?mime=image/jpg'/><img recindex=3><img recindex='0'/>"#;
        let png = b"\x89PNG\r\n\x1a\n";
        let jpg = b"\xff\xd8\xff\xe0";
        let data = palmdb(&[&h, html.as_bytes(), png, jpg, b"invalid"]);
        let path =
            std::env::temp_dir().join(format!("folio_illustrated_{}.azw3", std::process::id()));
        std::fs::write(&path, data).unwrap();
        let book = Book::from_file(&path).unwrap();
        let images: Vec<_> = book.chapters[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                TextBlock::Image {
                    source, is_jpeg, ..
                } => Some((source, *is_jpeg)),
                _ => None,
            })
            .collect();
        assert_eq!(images.len(), 2);
        assert!(matches!(images[0], (ImageSource::MobiRecord { .. }, false)));
        assert_eq!(images[0].0.load_bytes().unwrap(), png);
        assert!(images[1].1);
        assert_eq!(images[1].0.load_bytes().unwrap(), jpg);
        assert_eq!(
            image_offset("src='kindle:embed:000A?mime=image/png'"),
            Some(9)
        );
        std::fs::remove_file(path).unwrap();
        assert!(images[0].0.load_bytes().is_err());
    }

    #[test]
    fn joint_mobi_prefers_kf8_and_uses_shared_images_and_css_flows() {
        let mut legacy = header(6);
        legacy[108..112].copy_from_slice(&2u32.to_be_bytes());
        let mut modern = header(8);
        modern[192..196].copy_from_slice(&2u32.to_be_bytes());
        modern[196..200].copy_from_slice(&2u32.to_be_bytes());
        let html = r#"<p class="lead">新版</p><img src="kindle:embed:0001"/>"#;
        let raw = format!("{html}.lead {{font-style:italic;}}");
        let mut fdst = b"FDST".to_vec();
        for n in [12, 2, 0, html.len(), html.len(), raw.len()] {
            fdst.extend_from_slice(&(n as u32).to_be_bytes());
        }
        let read = |flows: &[u8]| {
            let data = palmdb(&[
                &legacy,
                r#"<p>旧版</p>"#.as_bytes(),
                b"\xff\xd8\xff",
                b"BOUNDARY",
                &modern,
                raw.as_bytes(),
                flows,
            ]);
            parse_mobi_bytes(String::new(), &data).unwrap()
        };
        let book = read(&fdst);
        assert!(book.search("旧版", 1).is_empty());
        assert!(book.search("font-style", 1).is_empty());
        assert!(
            matches!(&book.chapters[0].blocks[0], TextBlock::Paragraph(spans) if spans[0].style.italic && spans[0].text=="新版")
        );
        assert!(matches!(
            book.chapters[0].blocks[1],
            TextBlock::Image { is_jpeg: true, .. }
        ));
        assert_eq!(read(b"broken").search("旧版", 1).len(), 1);
    }

    #[test]
    fn palmdoc_decompresses_literals_spaces_and_backrefs() {
        // "\x02ab" -> "ab"
        // "\xC3"   -> " C"  (0xC3 ^ 0x80 = 0x43 = 'C')
        // "\x80\x20" -> pair=0x8020, dist=4, len=3 -> "ab C"
        // Note: pair = (dist << 3) | (len - 3) = (4 << 3) | 0 = 0x0020; with top bits 0x8000 -> 0x8020
        let input = [0x02, b'a', b'b', 0xC3, 0x80, 0x20];
        let out = decompress_palmdoc(&input);
        assert_eq!(out, b"ab Cab ");
    }

    #[test]
    fn mobi_parser_reads_palmdb_exth_lz77_html_and_reconstructs_chapters() {
        let html = "<html><head><title>Ignored</title></head><body>\
            <p><strong>第1章 起步</strong></p>\
            <p>第一段含 <b>加粗</b> 与 <em>斜体</em>，还有 &ldquo;引号&rdquo;。</p>\
            <p><strong>第2章 远行</strong></p>\
            <blockquote>山重水复疑无路。</blockquote>\
            </body></html>";
        let mobi = build_minimal_mobi("测试书名", "作者甲", html, true, 6);
        let book = parse_mobi_bytes("fallback".to_string(), &mobi).expect("mobi parses");
        assert_eq!(book.title, "测试书名");
        assert_eq!(book.author.as_deref(), Some("作者甲"));
        assert_eq!(book.chapters.len(), 2);
        assert_eq!(book.chapters[0].title, "第1章 起步");
        assert_eq!(book.chapters[1].title, "第2章 远行");
        assert!(matches!(
            &book.chapters[1].blocks[1],
            TextBlock::BlockQuote(_)
        ));
    }
}
