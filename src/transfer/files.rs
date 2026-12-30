//! Safe, zero-async file manager API for Folio's Wireless Companion.
//!
//! Exposes six clear areas: `books`, `fonts`, `wallpapers`, optional shared `sleepwall`
//! (VoyagerOS / Readom), read-only stock `documents` (`/mnt/us/documents`), and `logs`.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use super::{
    ParsedRequest, UPLOAD_CHUNK_BYTES, UploadKind, classify_and_sanitize, json_error,
    percent_decode, query_param, read_small_body, write_response,
};
use crate::storage::{
    AppState, default_readonly_book_dirs, default_shared_wallpaper_dirs, is_supported_book_path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileArea {
    Books,
    Fonts,
    Wallpapers,
    Dicts,
    Sleepwall,
    Documents,
    Logs,
}

impl FileArea {
    pub const ALL: [Self; 7] = [
        Self::Books,
        Self::Fonts,
        Self::Wallpapers,
        Self::Dicts,
        Self::Sleepwall,
        Self::Documents,
        Self::Logs,
    ];

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "books" => Some(Self::Books),
            "fonts" => Some(Self::Fonts),
            "wallpapers" => Some(Self::Wallpapers),
            "dicts" => Some(Self::Dicts),
            "sleepwall" => Some(Self::Sleepwall),
            "documents" => Some(Self::Documents),
            "logs" => Some(Self::Logs),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Books => "books",
            Self::Fonts => "fonts",
            Self::Wallpapers => "wallpapers",
            Self::Dicts => "dicts",
            Self::Sleepwall => "sleepwall",
            Self::Documents => "documents",
            Self::Logs => "logs",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Books => "书籍",
            Self::Fonts => "字体",
            Self::Wallpapers => "壁纸",
            Self::Dicts => "词典",
            Self::Sleepwall => "共享壁纸",
            Self::Documents => "原厂书库",
            Self::Logs => "日志",
        }
    }

    pub fn writable(self) -> bool {
        !matches!(self, Self::Documents)
    }

    pub fn dir(self, base_dir: &Path) -> Option<PathBuf> {
        match self {
            Self::Books => Some(base_dir.join("books")),
            Self::Fonts => Some(base_dir.join("fonts")),
            Self::Wallpapers => Some(base_dir.join("wallpapers")),
            Self::Dicts => Some(crate::dict::default_dicts_dir(base_dir)),
            Self::Logs => Some(base_dir.join("logs")),
            Self::Sleepwall => default_shared_wallpaper_dirs().into_iter().next(),
            Self::Documents => default_readonly_book_dirs().into_iter().next(),
        }
    }

    fn allows_path(self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        if name.starts_with('.') {
            return false;
        }
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".part") || lower.ends_with(".tmp") {
            return false;
        }
        match self {
            Self::Books | Self::Documents => is_supported_book_path(path),
            Self::Fonts => {
                lower.ends_with(".ttf") || lower.ends_with(".otf") || lower.ends_with(".ttc")
            }
            Self::Wallpapers | Self::Sleepwall => {
                lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg")
            }
            Self::Dicts => {
                lower.ends_with(".ifo")
                    || lower.ends_with(".idx")
                    || lower.ends_with(".idx.gz")
                    || lower.ends_with(".dict")
                    || lower.ends_with(".dict.dz")
            }
            Self::Logs => {
                lower.ends_with(".log") || lower.ends_with(".txt") || lower.ends_with(".json")
            }
        }
    }
}

pub(super) fn sanitize_area_filename(area: FileArea, raw: &str) -> Option<String> {
    match area {
        FileArea::Books | FileArea::Documents => {
            let (kind, name) = classify_and_sanitize(raw)?;
            (kind == UploadKind::Book).then_some(name)
        }
        FileArea::Fonts => {
            let (kind, name) = classify_and_sanitize(raw)?;
            (kind == UploadKind::Font).then_some(name)
        }
        FileArea::Wallpapers | FileArea::Sleepwall => {
            let (kind, name) = classify_and_sanitize(raw)?;
            (kind == UploadKind::Wallpaper).then_some(name)
        }
        FileArea::Dicts => {
            let (kind, name) = classify_and_sanitize(raw)?;
            (kind == UploadKind::Dict).then_some(name)
        }
        FileArea::Logs => {
            let decoded = percent_decode(raw)?;
            let trimmed = decoded.trim();
            if trimmed.is_empty()
                || trimmed == "."
                || trimmed == ".."
                || trimmed.contains('/')
                || trimmed.contains('\\')
                || trimmed.contains("..")
                || trimmed.chars().any(|c| c.is_control() || c == ':')
            {
                return None;
            }
            let path = Path::new(trimmed);
            let stem = path.file_stem()?.to_str()?;
            if stem.is_empty() || stem.starts_with('.') {
                return None;
            }
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            matches!(ext.as_str(), "log" | "txt" | "json").then(|| trimmed.to_string())
        }
    }
}

pub(super) fn resolve_area_file(
    base_dir: &Path,
    area: FileArea,
    safe_name: &str,
) -> Option<PathBuf> {
    let dir = area.dir(base_dir)?;
    if !dir.is_dir() {
        return None;
    }
    let candidate = dir.join(safe_name);
    if candidate.parent() != Some(dir.as_path()) || candidate.is_symlink() {
        return None;
    }
    Some(candidate)
}

#[derive(Serialize)]
struct AreaSummaryJson {
    key: &'static str,
    label: &'static str,
    writable: bool,
    available: bool,
    count: usize,
    total_bytes: u64,
}

#[derive(Serialize)]
struct FileEntryJson {
    name: String,
    bytes: u64,
    mtime_secs: u64,
    writable: bool,
}

#[derive(Serialize)]
struct FilesListResponse {
    areas: Vec<AreaSummaryJson>,
    area: &'static str,
    writable: bool,
    total_bytes: u64,
    entries: Vec<FileEntryJson>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenamePayload {
    area: String,
    old_name: String,
    new_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeletePayload {
    area: String,
    name: String,
}

fn scan_area(base_dir: &Path, area: FileArea) -> (bool, Vec<FileEntryJson>, u64) {
    let Some(dir) = area.dir(base_dir) else {
        return (false, Vec::new(), 0);
    };
    if !dir.is_dir() {
        return (
            matches!(
                area,
                FileArea::Books | FileArea::Fonts | FileArea::Wallpapers | FileArea::Logs
            ),
            Vec::new(),
            0,
        );
    }
    let Ok(rd) = fs::read_dir(&dir) else {
        return (false, Vec::new(), 0);
    };
    let mut entries = Vec::new();
    let mut total_bytes = 0u64;
    for item in rd.flatten() {
        let path = item.path();
        if path.is_symlink() || !path.is_file() || !area.allows_path(&path) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let bytes = meta.len();
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        total_bytes = total_bytes.saturating_add(bytes);
        entries.push(FileEntryJson {
            name: name.to_string(),
            bytes,
            mtime_secs,
            writable: area.writable(),
        });
    }
    entries.sort_by_key(|a| a.name.to_lowercase());
    (true, entries, total_bytes)
}

fn percent_encode_rfc5987(name: &str) -> String {
    let mut out = String::with_capacity(name.len() * 2);
    for &b in name.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub(super) fn handle_list_files(
    stream: &mut TcpStream,
    base_dir: &Path,
    query: Option<&str>,
) -> io::Result<()> {
    let requested = query_param(query, "area")
        .and_then(FileArea::from_key)
        .unwrap_or(FileArea::Books);

    let mut areas = Vec::with_capacity(FileArea::ALL.len());
    let mut selected_entries = Vec::new();
    let mut selected_bytes = 0u64;

    for area in FileArea::ALL {
        let (available, entries, total_bytes) = scan_area(base_dir, area);
        areas.push(AreaSummaryJson {
            key: area.key(),
            label: area.label(),
            writable: area.writable(),
            available,
            count: entries.len(),
            total_bytes,
        });
        if area == requested {
            selected_entries = entries;
            selected_bytes = total_bytes;
        }
    }

    let body = serde_json::to_vec(&FilesListResponse {
        areas,
        area: requested.key(),
        writable: requested.writable(),
        total_bytes: selected_bytes,
        entries: selected_entries,
    })
    .map_err(io::Error::other)?;
    write_response(stream, "200 OK", "application/json; charset=utf-8", &body)
}

pub(super) fn handle_download_file(
    stream: &mut TcpStream,
    base_dir: &Path,
    query: Option<&str>,
) -> io::Result<()> {
    let Some(area) = query_param(query, "area").and_then(FileArea::from_key) else {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("无效的目录参数 area").as_bytes(),
        );
    };
    let Some(raw_name) = query_param(query, "name") else {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("缺少文件名参数 name").as_bytes(),
        );
    };
    let Some(safe_name) = sanitize_area_filename(area, raw_name) else {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("非法文件名或不支持的后缀").as_bytes(),
        );
    };
    let Some(path) = resolve_area_file(base_dir, area, &safe_name) else {
        return write_response(
            stream,
            "404 Not Found",
            "application/json; charset=utf-8",
            json_error("文件不存在").as_bytes(),
        );
    };
    let Ok(mut file) = File::open(&path) else {
        return write_response(
            stream,
            "404 Not Found",
            "application/json; charset=utf-8",
            json_error("文件不存在").as_bytes(),
        );
    };
    let len = file.metadata()?.len();
    let encoded = percent_encode_rfc5987(&safe_name);
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename*=UTF-8''{encoded}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(header.as_bytes())?;
    let mut buf = vec![0u8; UPLOAD_CHUNK_BYTES];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
    }
    stream.flush()
}

pub(super) fn handle_rename_file(
    stream: &mut TcpStream,
    base_dir: &Path,
    change_count: &AtomicUsize,
    req: &ParsedRequest,
) -> io::Result<()> {
    let raw = match read_small_body(stream, req, 4096) {
        Ok(b) => b,
        Err(_) => {
            return write_response(
                stream,
                "400 Bad Request",
                "application/json; charset=utf-8",
                json_error("请求体无效").as_bytes(),
            );
        }
    };
    let Ok(payload) = serde_json::from_slice::<RenamePayload>(&raw) else {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("参数格式错误").as_bytes(),
        );
    };
    let Some(area) = FileArea::from_key(&payload.area) else {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("无效的目录").as_bytes(),
        );
    };
    if !area.writable() {
        return write_response(
            stream,
            "403 Forbidden",
            "application/json; charset=utf-8",
            json_error("原厂书库只读，禁止重命名").as_bytes(),
        );
    }
    let (Some(old_name), Some(new_name)) = (
        sanitize_area_filename(area, &payload.old_name),
        sanitize_area_filename(area, &payload.new_name),
    ) else {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("文件名非法或后缀不匹配该目录").as_bytes(),
        );
    };
    if old_name == new_name {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("新文件名与原文件名相同").as_bytes(),
        );
    }
    let (Some(old_path), Some(new_path)) = (
        resolve_area_file(base_dir, area, &old_name),
        resolve_area_file(base_dir, area, &new_name),
    ) else {
        return write_response(
            stream,
            "404 Not Found",
            "application/json; charset=utf-8",
            json_error("目录不存在").as_bytes(),
        );
    };
    if !old_path.is_file() {
        return write_response(
            stream,
            "404 Not Found",
            "application/json; charset=utf-8",
            json_error("原文件不存在").as_bytes(),
        );
    }
    if new_path.exists() {
        return write_response(
            stream,
            "409 Conflict",
            "application/json; charset=utf-8",
            json_error("目标文件名已存在").as_bytes(),
        );
    }
    if let Err(e) = fs::rename(&old_path, &new_path) {
        return write_response(
            stream,
            "500 Internal Server Error",
            "application/json; charset=utf-8",
            json_error(&format!("重命名失败: {e}")).as_bytes(),
        );
    }

    let state_path = base_dir.join("state.json");
    if let Ok(mut state) = AppState::load_checked(&state_path) {
        let mut dirty = false;
        if area == FileArea::Books {
            let new_id = new_path.display().to_string();
            let old_ids = [
                old_path.display().to_string(),
                format!("folio/books/{old_name}"),
            ];
            for old_id in &old_ids {
                if let Some(prog) = state.progress.remove(old_id) {
                    state.progress.insert(new_id.clone(), prog);
                    dirty = true;
                }
                if state.last_book.as_deref() == Some(old_id.as_str()) {
                    state.last_book = Some(new_id.clone());
                    dirty = true;
                }
                for h in &mut state.highlights {
                    if h.book_id == *old_id {
                        h.book_id = new_id.clone();
                        dirty = true;
                    }
                }
                for b in &mut state.bookmarks {
                    if b.book_id == *old_id {
                        b.book_id = new_id.clone();
                        dirty = true;
                    }
                }
            }
        } else if matches!(area, FileArea::Wallpapers | FileArea::Sleepwall)
            && state.active_wallpaper.as_deref() == Some(old_name.as_str())
        {
            state.active_wallpaper = Some(new_name.clone());
            dirty = true;
        }
        if dirty {
            let _ = state.save(&state_path);
        }
    }

    change_count.fetch_add(1, Ordering::SeqCst);
    let body = serde_json::to_vec(&serde_json::json!({"ok": true, "name": new_name}))
        .map_err(io::Error::other)?;
    write_response(stream, "200 OK", "application/json; charset=utf-8", &body)
}

pub(super) fn handle_delete_file(
    stream: &mut TcpStream,
    base_dir: &Path,
    change_count: &AtomicUsize,
    req: &ParsedRequest,
) -> io::Result<()> {
    let raw = match read_small_body(stream, req, 4096) {
        Ok(b) => b,
        Err(_) => {
            return write_response(
                stream,
                "400 Bad Request",
                "application/json; charset=utf-8",
                json_error("请求体无效").as_bytes(),
            );
        }
    };
    let Ok(payload) = serde_json::from_slice::<DeletePayload>(&raw) else {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("参数格式错误").as_bytes(),
        );
    };
    let Some(area) = FileArea::from_key(&payload.area) else {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("无效的目录").as_bytes(),
        );
    };
    if !area.writable() {
        return write_response(
            stream,
            "403 Forbidden",
            "application/json; charset=utf-8",
            json_error("原厂书库只读，禁止删除").as_bytes(),
        );
    }
    let Some(safe_name) = sanitize_area_filename(area, &payload.name) else {
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            json_error("非法文件名").as_bytes(),
        );
    };
    let Some(path) = resolve_area_file(base_dir, area, &safe_name) else {
        return write_response(
            stream,
            "404 Not Found",
            "application/json; charset=utf-8",
            json_error("文件不存在").as_bytes(),
        );
    };
    if !path.is_file() {
        return write_response(
            stream,
            "404 Not Found",
            "application/json; charset=utf-8",
            json_error("文件不存在").as_bytes(),
        );
    }
    if let Err(e) = fs::remove_file(&path) {
        return write_response(
            stream,
            "500 Internal Server Error",
            "application/json; charset=utf-8",
            json_error(&format!("删除失败: {e}")).as_bytes(),
        );
    }

    let state_path = base_dir.join("state.json");
    if let Ok(mut state) = AppState::load_checked(&state_path) {
        let mut dirty = false;
        if area == FileArea::Books {
            let old_ids = [
                path.display().to_string(),
                format!("folio/books/{safe_name}"),
            ];
            for id in &old_ids {
                if state.progress.contains_key(id) || state.last_book.as_deref() == Some(id) {
                    state.forget_progress(id);
                    dirty = true;
                }
            }
        } else if matches!(area, FileArea::Wallpapers | FileArea::Sleepwall)
            && state.active_wallpaper.as_deref() == Some(safe_name.as_str())
        {
            state.active_wallpaper = None;
            dirty = true;
        }
        if dirty {
            let _ = state.save(&state_path);
        }
    }

    change_count.fetch_add(1, Ordering::SeqCst);
    write_response(
        stream,
        "200 OK",
        "application/json; charset=utf-8",
        br#"{"ok":true}"#,
    )
}
