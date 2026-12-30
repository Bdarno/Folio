//! The HTTP worker reads one immutable book snapshot per transfer session.
//! It owns state.json writes until the reader stops it and drains the last update.
use super::{ParsedRequest, percent_decode, read_small_body, write_response};
use crate::book::Book;
use crate::storage::{
    AppState, FooterMode, PageMargin, PageTurnAnim, PartialWaveform, TapZoneMode, TouchCalibration,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use std::io;
use std::net::TcpStream;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc::SyncSender};

#[derive(Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Jump {
    pub chapter_index: usize,
    pub block_index: Option<usize>,
}

pub(super) struct Companion {
    pub book: Arc<Book>,
    pub jumps: Option<SyncSender<Jump>>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigPatch {
    preset: Option<String>,
    font_size_delta: Option<i8>,
    line_spacing_delta: Option<i8>,
    page_margin: Option<PageMargin>,
    left_handed: Option<bool>,
    landscape: Option<bool>,
    haptic_enabled: Option<bool>,
    partial_waveform: Option<PartialWaveform>,
    page_turn_anim: Option<PageTurnAnim>,
    tap_zone_mode: Option<TapZoneMode>,
    edge_brightness: Option<bool>,
    footer_mode: Option<FooterMode>,
    auto_crop_margins: Option<bool>,
    full_refresh_every: Option<usize>,
    touch_calibration: Option<TouchCalibration>,
}

impl ConfigPatch {
    fn apply(self, state: &mut AppState) -> Result<(), &'static str> {
        if let Some(preset) = self.preset {
            if !matches!(preset.as_str(), "classic" | "crisp" | "large") {
                return Err("未知排版预设");
            }
            state.preset = preset;
        }
        if let Some(delta) = self.font_size_delta {
            if !(-6..=12).contains(&delta) {
                return Err("字号调整超出范围");
            }
            state.font_size_delta = delta;
        }
        if let Some(delta) = self.line_spacing_delta {
            if !(-5..=8).contains(&delta) {
                return Err("行距调整超出范围");
            }
            state.line_spacing_delta = delta;
        }
        if let Some(every) = self.full_refresh_every {
            if !matches!(every, 0 | 6 | 10 | 15) && every != state.full_refresh_every {
                return Err("全刷间隔应为 0、6、10 或 15");
            }
            state.full_refresh_every = every;
        }
        if let Some(margin) = self.page_margin {
            state.page_margin = margin;
        }
        if let Some(left) = self.left_handed {
            state.left_handed = left;
        }
        if let Some(land) = self.landscape {
            state.landscape = land;
        }
        if let Some(haptic) = self.haptic_enabled {
            state.haptic_enabled = haptic;
        }
        if let Some(wf) = self.partial_waveform {
            state.partial_waveform = wf;
        }
        if let Some(anim) = self.page_turn_anim {
            state.page_turn_anim = anim;
        }
        if let Some(tz) = self.tap_zone_mode {
            state.tap_zone_mode = tz;
        }
        if let Some(eb) = self.edge_brightness {
            state.edge_brightness = eb;
        }
        if let Some(fm) = self.footer_mode {
            state.footer_mode = fm;
        }
        if let Some(crop) = self.auto_crop_margins {
            state.auto_crop_margins = crop;
        }
        if let Some(cal) = self.touch_calibration {
            state.touch_calibration = cal;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HighlightEdit {
    index: usize,
    revision: usize,
    note: Option<String>,
}

fn search_text(query: Option<&str>) -> Option<String> {
    let mut values = query?.split('&').filter_map(|part| part.strip_prefix("q="));
    let text = percent_decode(&values.next()?.replace('+', " "))?;
    if values.next().is_some() || text.chars().any(char::is_control) {
        return None;
    }
    let text = text.trim();
    (!text.is_empty() && text.chars().count() <= 64).then(|| text.to_owned())
}

fn respond(stream: &mut TcpStream, status: &str, data: &impl Serialize) -> io::Result<()> {
    let body = serde_json::to_vec(data).map_err(io::Error::other)?;
    write_response(stream, status, "application/json; charset=utf-8", &body)
}

fn error(stream: &mut TcpStream, status: &str, msg: &str) -> io::Result<()> {
    respond(stream, status, &json!({"ok":false, "error":msg}))
}

fn payload<T: DeserializeOwned>(stream: &mut TcpStream, req: &ParsedRequest) -> Option<T> {
    let data = read_small_body(stream, req, 8 * 1024).ok()?;
    serde_json::from_slice(&data).ok()
}

impl Companion {
    pub fn handle(
        &self,
        stream: &mut TcpStream,
        req: &ParsedRequest,
        dir: &Path,
        changes: &AtomicUsize,
    ) -> io::Result<()> {
        let (path, query) = super::split_target(&req.target);
        const BAD: &str = "400 Bad Request";
        const CONFLICT: &str = "409 Conflict";
        const FAILED: &str = "500 Internal Server Error";
        let route = (req.method.as_str(), path);
        match route {
            ("GET", "/api/search") => {
                let Some(text) = search_text(query) else {
                    return error(stream, BAD, "请输入 1 到 64 个字符的关键词");
                };
                let hits = self.book.search(&text, 30);
                return respond(
                    stream,
                    "200 OK",
                    &json!({"book_title":self.book.title,"hits":hits,"live":self.jumps.is_some()}),
                );
            }
            ("GET", "/api/dict") => {
                let Some(text) = search_text(query) else {
                    return error(stream, BAD, "请输入 1 到 64 个字符的词条");
                };
                let dict_dir = crate::dict::default_dicts_dir(dir);
                let dict_count = crate::dict::discover_dicts(&dict_dir).len();
                let hits = crate::dict::lookup_in_dir(&dict_dir, &text, 5);
                return respond(
                    stream,
                    "200 OK",
                    &json!({"query":text,"hits":hits,"dict_count":dict_count}),
                );
            }
            ("POST", "/api/jump") => {
                let Some(sender) = &self.jumps else {
                    return error(stream, CONFLICT, "独立服务未连接阅读器");
                };
                let Some(jump) = payload::<Jump>(stream, req) else {
                    return error(stream, BAD, "跳转参数无效");
                };
                let Some(chapter) = self.book.chapters.get(jump.chapter_index) else {
                    return error(stream, BAD, "章节不存在");
                };
                if jump.block_index.is_some_and(|i| i >= chapter.blocks.len()) {
                    return error(stream, BAD, "段落不存在");
                }
                if sender.try_send(jump).is_err() {
                    return error(stream, CONFLICT, "阅读器正在跳转");
                }
                return respond(stream, "200 OK", &json!({"ok":true}));
            }
            _ => {}
        }
        let state_path = dir.join("state.json");
        let Ok(mut state) = AppState::load_checked(&state_path) else {
            return error(stream, FAILED, "无法读取阅读状态，已保留原文件");
        };
        match route {
            ("GET", "/api/config") => {
                return respond(
                    stream,
                    "200 OK",
                    &json!({
                        "book_title": self.book.title, "live": self.jumps.is_some(),
                        "preset":state.preset, "font_size_delta":state.font_size_delta,
                        "line_spacing_delta":state.line_spacing_delta, "page_margin":state.page_margin,
                        "full_refresh_every":state.full_refresh_every,"left_handed":state.left_handed,
                        "landscape":state.landscape,
                        "haptic_enabled":state.haptic_enabled,"partial_waveform":state.partial_waveform,
                        "page_turn_anim":state.page_turn_anim,
                        "tap_zone_mode":state.tap_zone_mode,"edge_brightness":state.edge_brightness,
                        "footer_mode":state.footer_mode,"auto_crop_margins":state.auto_crop_margins,
                        "touch_calibration":state.touch_calibration
                    }),
                );
            }
            ("POST", "/api/config") => {
                let Some(update) = payload::<ConfigPatch>(stream, req) else {
                    return error(stream, BAD, "无效的阅读设置");
                };
                if let Err(reason) = update.apply(&mut state) {
                    return error(stream, BAD, reason);
                }
            }
            ("GET", "/api/highlights") => {
                #[derive(Serialize)]
                struct Note<'a> {
                    book_title: &'a str,
                    chapter_title: &'a str,
                    excerpt: &'a str,
                    note: Option<&'a str>,
                }
                #[derive(Serialize)]
                struct List<'a> {
                    revision: usize,
                    highlights: Vec<Note<'a>>,
                }
                // Keep local paths and device page coordinates off the wire.
                let highlights = state
                    .highlights
                    .iter()
                    .map(|h| Note {
                        book_title: &h.book_title,
                        chapter_title: &h.chapter_title,
                        excerpt: &h.excerpt,
                        note: h.note.as_deref(),
                    })
                    .collect();
                return respond(
                    stream,
                    "200 OK",
                    &List {
                        revision: changes.load(Ordering::SeqCst),
                        highlights,
                    },
                );
            }
            ("POST", "/api/highlights/note" | "/api/highlights/delete") => {
                let Some(edit) = payload::<HighlightEdit>(stream, req) else {
                    return error(stream, BAD, "书摘参数无效");
                };
                if edit.revision != changes.load(Ordering::SeqCst) {
                    return error(stream, CONFLICT, "内容已变化，请刷新书摘后重试");
                }
                let Some(item) = state.highlights.get_mut(edit.index) else {
                    return error(stream, "404 Not Found", "书摘不存在");
                };
                if path.ends_with("/delete") {
                    state.remove_highlight(edit.index);
                } else {
                    let Some(note) = edit.note else {
                        return error(stream, BAD, "缺少批注内容");
                    };
                    if note.chars().count() > 500 {
                        return error(stream, BAD, "批注最多 500 字");
                    }
                    let note = note.trim();
                    item.note = (!note.is_empty()).then(|| note.to_owned());
                }
            }
            _ => return error(stream, "404 Not Found", "未找到页面"),
        }
        if state.save(&state_path).is_err() {
            return error(stream, FAILED, "写入阅读状态失败");
        }
        let revision = changes.fetch_add(1, Ordering::SeqCst) + 1;
        respond(stream, "200 OK", &json!({"ok":true,"revision":revision}))
    }
}
