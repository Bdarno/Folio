//! Local persistent reader state (`folio/state.json`) and bookshelf discovery.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const DEFAULT_STATE_PATH: &str = "folio/state.json";
pub const DEFAULT_BOOKS_DIR: &str = "folio/books";
#[allow(dead_code)]
pub const DEFAULT_WALLPAPERS_DIR: &str = "folio/wallpapers";
#[allow(dead_code)]
pub const DEFAULT_STANDBY_JSON_PATH: &str = "folio/standby.json";
#[allow(dead_code)]
pub const DEFAULT_LIBRARY_CACHE_PATH: &str = "folio/library_cache.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingStats {
    pub last_day_id: u64,
    pub today_pages: u32,
    pub today_secs: u64,
    pub total_pages: u64,
    pub total_secs: u64,
    pub streak_days: u32,
}

impl ReadingStats {
    pub fn record_page_turn(&mut self, day_id: u64, elapsed_secs: u64) {
        let delta = elapsed_secs.min(180);
        if self.last_day_id == 0 {
            self.last_day_id = day_id;
            self.streak_days = 1;
            self.today_pages = 1;
            self.today_secs = delta;
        } else if day_id == self.last_day_id {
            self.today_pages = self.today_pages.saturating_add(1);
            self.today_secs = self.today_secs.saturating_add(delta);
        } else if day_id > self.last_day_id {
            self.streak_days = if day_id == self.last_day_id + 1 {
                self.streak_days.saturating_add(1).max(1)
            } else {
                1
            };
            self.last_day_id = day_id;
            self.today_pages = 1;
            self.today_secs = delta;
        }
        self.total_pages = self.total_pages.saturating_add(1);
        self.total_secs = self.total_secs.saturating_add(delta);
    }

    pub fn pages_per_hour(&self) -> Option<u32> {
        self.avg_secs_per_page()
            .map(|spp| (3600.0 / spp).round() as u32)
    }

    pub fn avg_secs_per_page(&self) -> Option<f32> {
        if self.total_pages >= 5 && self.total_secs >= 30 {
            Some((self.total_secs as f32 / self.total_pages as f32).clamp(10.0, 180.0))
        } else if self.today_pages >= 3 && self.today_secs >= 15 {
            Some((self.today_secs as f32 / self.today_pages as f32).clamp(10.0, 180.0))
        } else {
            None
        }
    }

    #[allow(dead_code)]
    pub fn summary_line(&self, day_id: u64) -> Option<String> {
        self.summary_line_for(day_id, UiLang::Zh)
    }

    pub fn summary_line_for(&self, day_id: u64, lang: UiLang) -> Option<String> {
        if self.total_pages == 0 {
            return None;
        }
        if self.last_day_id == day_id && self.today_pages > 0 {
            let mins = (self.today_secs / 60).max(1);
            if self.streak_days > 1 {
                Some(match lang {
                    UiLang::Zh => format!(
                        "今日已读 {mins} 分钟（{} 页）· 连续 {} 天",
                        self.today_pages, self.streak_days
                    ),
                    UiLang::En => format!(
                        "{mins} min today ({} pages) · {}-day streak",
                        self.today_pages, self.streak_days
                    ),
                })
            } else {
                Some(match lang {
                    UiLang::Zh => format!("今日已读 {mins} 分钟（{} 页）", self.today_pages),
                    UiLang::En => format!("{mins} min today ({} pages)", self.today_pages),
                })
            }
        } else {
            Some(match lang {
                UiLang::Zh => format!(
                    "累计已读 {} 页 · 连续 {} 天",
                    self.total_pages,
                    self.streak_days.max(1)
                ),
                UiLang::En => format!(
                    "{} pages read · {}-day streak",
                    self.total_pages,
                    self.streak_days.max(1)
                ),
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    /// `0 = Sunday ..= 6 = Saturday`.
    pub weekday: u8,
}

/// Convert days since Unix epoch (`1970-01-01`) into a civil Gregorian date + weekday.
pub fn civil_from_days(z: i64) -> LocalDate {
    let weekday = (z + 4).rem_euclid(7) as u8;
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)) as i32;
    LocalDate {
        year,
        month: m as u8,
        day: d as u8,
        weekday,
    }
}

/// Convert a civil Gregorian date into days since Unix epoch (`1970-01-01`).
pub fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

static TZ_OVERRIDE_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static TZ_OVERRIDE_MINS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

fn system_tz_offset_secs() -> i64 {
    static TZ_OFFSET_SECS: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *TZ_OFFSET_SECS.get_or_init(|| {
        if let Ok(raw) = std::env::var("FOLIO_TZ_OFFSET_SECS")
            && let Ok(secs) = raw.trim().parse::<i64>()
        {
            return secs;
        }
        let Ok(out) = std::process::Command::new("date").arg("+%z").output() else {
            return 0;
        };
        let s = String::from_utf8_lossy(&out.stdout);
        let t = s.trim();
        if t.len() == 5
            && (t.starts_with('+') || t.starts_with('-'))
            && let (Ok(hh), Ok(mm)) = (t[1..3].parse::<i64>(), t[3..5].parse::<i64>())
        {
            let sign = if t.starts_with('-') { -1 } else { 1 };
            return sign * (hh * 3600 + mm * 60);
        }
        0
    })
}

/// Set or clear a live timezone offset override (clamped to `UTC-12:00..=UTC+14:00`).
pub fn set_tz_offset_mins(mins: Option<i32>) {
    match mins {
        Some(m) => {
            let clamped = m.clamp(-720, 840);
            TZ_OVERRIDE_MINS.store(clamped, std::sync::atomic::Ordering::Relaxed);
            TZ_OVERRIDE_ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        None => {
            TZ_OVERRIDE_ACTIVE.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Return the currently effective timezone offset in minutes (`-720..=840`).
pub fn effective_tz_offset_mins() -> i32 {
    (tz_offset_secs() / 60).clamp(-720, 840) as i32
}

/// Format a timezone offset in minutes as `UTC+8`, `UTC-5`, `UTC+5:30`, etc.
pub fn format_tz_offset(mins: i32) -> String {
    let sign = if mins < 0 { '-' } else { '+' };
    let abs = mins.unsigned_abs();
    let h = abs / 60;
    let m = abs % 60;
    if m == 0 {
        format!("UTC{sign}{h}")
    } else {
        format!("UTC{sign}{h}:{m:02}")
    }
}

fn tz_offset_secs() -> i64 {
    if TZ_OVERRIDE_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        i64::from(TZ_OVERRIDE_MINS.load(std::sync::atomic::Ordering::Relaxed)) * 60
    } else {
        system_tz_offset_secs()
    }
}

/// Return the current local calendar date using pure-Rust civil conversion plus the
/// system timezone offset (`FOLIO_TZ_OFFSET_SECS` override or `date +%z`).
/// Avoids `libc::time_t` 32-bit/64-bit ABI mismatch on ARMv7 musl 1.2+.
pub fn current_local_date() -> LocalDate {
    let days = (unix_now_secs() as i64 + tz_offset_secs()).div_euclid(86_400);
    civil_from_days(days)
}

/// Return the current local `(hour, minute)` (`0..24`, `0..60`).
pub fn current_local_hm() -> (u8, u8) {
    let secs_of_day = (unix_now_secs() as i64 + tz_offset_secs()).rem_euclid(86_400);
    let hour = (secs_of_day / 3600) as u8;
    let minute = ((secs_of_day % 3600) / 60) as u8;
    (hour, minute)
}

pub fn current_day_id() -> u64 {
    let d = current_local_date();
    days_from_civil(d.year, d.month, d.day).max(0) as u64
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TouchCalibration {
    pub swap_xy: bool,
    pub flip_x: bool,
    pub flip_y: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiLang {
    #[default]
    Zh,
    En,
}

impl UiLang {
    pub fn toggle(self) -> Self {
        match self {
            Self::Zh => Self::En,
            Self::En => Self::Zh,
        }
    }

    pub fn is_en(self) -> bool {
        self == Self::En
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Zh => "简体中文",
            Self::En => "English",
        }
    }

    #[allow(dead_code)]
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Zh => "中文",
            Self::En => "EN",
        }
    }
}

pub fn tr<'a>(lang: UiLang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        UiLang::Zh => zh,
        UiLang::En => en,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PagePressSensitivity {
    Light,
    #[default]
    Medium,
    Firm,
}

impl PagePressSensitivity {
    pub fn next(self) -> Self {
        match self {
            Self::Light => Self::Medium,
            Self::Medium => Self::Firm,
            Self::Firm => Self::Light,
        }
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Light => tr(lang, "轻", "Light"),
            Self::Medium => tr(lang, "中", "Medium"),
            Self::Firm => tr(lang, "重", "Firm"),
        }
    }

    #[allow(dead_code)]
    pub fn sysfs_value(self) -> &'static str {
        match self {
            Self::Light => "1",
            Self::Medium => "2",
            Self::Firm => "3",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HapticStrength {
    Off,
    Soft,
    #[default]
    Crisp,
}

impl HapticStrength {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Soft,
            Self::Soft => Self::Crisp,
            Self::Crisp => Self::Off,
        }
    }

    pub fn is_enabled(self) -> bool {
        self != Self::Off
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Off => tr(lang, "关", "Off"),
            Self::Soft => tr(lang, "轻柔", "Soft"),
            Self::Crisp => tr(lang, "清脆", "Crisp"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FooterMode {
    #[default]
    Progress,
    BookProgress,
    TimeRemaining,
    BatteryStatus,
    MiniBar,
}

impl FooterMode {
    pub fn next(self) -> Self {
        match self {
            Self::Progress => Self::BookProgress,
            Self::BookProgress => Self::TimeRemaining,
            Self::TimeRemaining => Self::BatteryStatus,
            Self::BatteryStatus => Self::MiniBar,
            Self::MiniBar => Self::Progress,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Progress => tr(lang, "章页进度", "Chapter"),
            Self::BookProgress => tr(lang, "全书进度", "Book %"),
            Self::TimeRemaining => tr(lang, "剩余时间", "Time Left"),
            Self::BatteryStatus => tr(lang, "电量页码", "Battery"),
            Self::MiniBar => tr(lang, "全览状态栏", "Mini Bar"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TapZoneMode {
    #[default]
    Standard,
    OneHand,
    Vertical,
}

#[allow(dead_code)]
impl TapZoneMode {
    pub fn next(self) -> Self {
        match self {
            Self::Standard => Self::OneHand,
            Self::OneHand => Self::Vertical,
            Self::Vertical => Self::Standard,
        }
    }

    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Standard => tr(lang, "标准左右", "Standard"),
            Self::OneHand => tr(lang, "单手右持", "One-Hand"),
            Self::Vertical => tr(lang, "上下翻页", "Vertical"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub book_id: String,
    pub chapter_index: usize,
    pub chapter_title: String,
    pub page_index: usize,
    pub excerpt: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StandbyMode {
    #[default]
    Dashboard,
    Cover,
    Wallpaper,
}

#[allow(dead_code)]
impl StandbyMode {
    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Dashboard => tr(lang, "日历看板", "Dashboard"),
            Self::Cover => tr(lang, "书籍封面", "Cover"),
            Self::Wallpaper => tr(lang, "自定义壁纸", "Wallpaper"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Dashboard => Self::Cover,
            Self::Cover => Self::Wallpaper,
            Self::Wallpaper => Self::Dashboard,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard",
            Self::Cover => "cover",
            Self::Wallpaper => "wallpaper",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dashboard" | "card" => Some(Self::Dashboard),
            "cover" => Some(Self::Cover),
            "wallpaper" | "image" => Some(Self::Wallpaper),
            _ => None,
        }
    }
}

/// Cycle auto-standby timeout presets (seconds; `0` means never sleep automatically).
#[allow(dead_code)]
pub fn cycle_idle_standby_secs(cur: u64) -> u64 {
    match cur {
        300 => 600,
        600 => 900,
        900 => 1800,
        1800 => 0,
        _ => 300,
    }
}

/// Human-readable Chinese label for an auto-standby timeout.
#[allow(dead_code)]
pub fn idle_standby_label(secs: u64) -> &'static str {
    match secs {
        0 => "永不",
        300 => "5 分钟",
        600 => "10 分钟",
        900 => "15 分钟",
        1800 => "30 分钟",
        _ => "自定义",
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShelfFilter {
    #[default]
    All,
    Books,
    Pdf,
    Comics,
    Reading,
    Unread,
    Finished,
}

impl ShelfFilter {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Books,
            Self::Books => Self::Pdf,
            Self::Pdf => Self::Comics,
            Self::Comics => Self::Reading,
            Self::Reading => Self::Unread,
            Self::Unread => Self::Finished,
            Self::Finished => Self::All,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::All => tr(lang, "全部", "All"),
            Self::Books => tr(lang, "书籍", "Books"),
            Self::Pdf => tr(lang, "论文", "PDF"),
            Self::Comics => tr(lang, "漫画", "Comics"),
            Self::Reading => tr(lang, "在读", "Reading"),
            Self::Unread => tr(lang, "未读", "Unread"),
            Self::Finished => tr(lang, "已读", "Done"),
        }
    }

    pub fn matches_format(self, format: &str) -> bool {
        let up = format.to_ascii_uppercase();
        match self {
            Self::All | Self::Reading | Self::Unread | Self::Finished => true,
            Self::Pdf => up == "PDF",
            Self::Comics => up == "CBZ",
            Self::Books => up != "PDF" && up != "CBZ",
        }
    }

    pub fn matches_book(self, format: &str, pct: Option<u8>, finished: bool) -> bool {
        match self {
            Self::All | Self::Books | Self::Pdf | Self::Comics => self.matches_format(format),
            Self::Reading => !finished && pct.is_some_and(|p| p > 0),
            Self::Unread => !finished && pct.is_none_or(|p| p == 0),
            Self::Finished => finished,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookProgress {
    pub chapter_index: usize,
    #[serde(default)]
    pub chapter_count: usize,
    pub page_index: usize,
    pub total_pages: usize,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landscape: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manga_rtl: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comic_split_spreads: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_crop_margins: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size_delta: Option<i8>,
    #[serde(default)]
    pub finished: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShelfSort {
    #[default]
    Recent,
    Title,
    Format,
}

impl ShelfSort {
    pub fn next(self) -> Self {
        match self {
            Self::Recent => Self::Title,
            Self::Title => Self::Format,
            Self::Format => Self::Recent,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Recent => tr(lang, "最近阅读", "Recent"),
            Self::Title => tr(lang, "书名", "Title"),
            Self::Format => tr(lang, "格式", "Format"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlight {
    #[serde(default)]
    pub book_id: String,
    pub book_title: String,
    pub chapter_title: String,
    #[serde(default)]
    pub chapter_index: usize,
    #[serde(default)]
    pub page_index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_index: Option<usize>,
    pub excerpt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfBook {
    pub path: PathBuf,
    pub book_id: String,
    pub title: String,
    pub author: Option<String>,
    pub chapters_hint: usize,
    pub format: String,
    pub folder: Option<String>,
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedBookMeta {
    size: u64,
    mtime_secs: u64,
    title: String,
    author: Option<String>,
    chapters_hint: usize,
    format: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryCache {
    entries: HashMap<String, CachedBookMeta>,
}

impl LibraryCache {
    pub fn load(path: &Path) -> Self {
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&content).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::other(format!("serialize library cache error: {e}")))?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PageMargin {
    Narrow,
    #[default]
    Standard,
    Wide,
}

impl PageMargin {
    pub fn next(self) -> Self {
        match self {
            Self::Standard => Self::Wide,
            Self::Wide => Self::Narrow,
            Self::Narrow => Self::Standard,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Narrow => tr(lang, "窄", "Narrow"),
            Self::Standard => tr(lang, "标准", "Normal"),
            Self::Wide => tr(lang, "宽", "Wide"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PartialWaveform {
    #[default]
    Reagl,
    Gl16,
    Du,
}

#[allow(dead_code)]
impl PartialWaveform {
    pub fn next(self) -> Self {
        match self {
            Self::Reagl => Self::Gl16,
            Self::Gl16 => Self::Du,
            Self::Du => Self::Reagl,
        }
    }

    #[allow(dead_code)]
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Reagl => "REAGL",
            Self::Gl16 => "GL16",
            Self::Du => "DU",
        }
    }

    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Reagl => tr(lang, "REAGL（清晰）", "REAGL (Crisp)"),
            Self::Gl16 => tr(lang, "GL16（稳妥）", "GL16 (Stable)"),
            Self::Du => tr(lang, "DU（极速）", "DU (Fast)"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageTurnAnim {
    #[default]
    Curl,
    Slide,
    Off,
}

#[allow(dead_code)]
impl PageTurnAnim {
    pub fn next(self) -> Self {
        match self {
            Self::Curl => Self::Slide,
            Self::Slide => Self::Off,
            Self::Off => Self::Curl,
        }
    }

    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Curl => tr(lang, "折角微翻", "Curl"),
            Self::Slide => tr(lang, "纸页拂过", "Slide"),
            Self::Off => tr(lang, "关闭", "Off"),
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "curl" | "corner" => Some(Self::Curl),
            "slide" | "wipe" => Some(Self::Slide),
            "off" | "none" => Some(Self::Off),
            _ => None,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub preset: String,
    pub font_spec: Option<String>,
    pub inverted: bool,
    pub ink_gamma_offset: f32,
    pub font_size_delta: i8,
    /// Each step offsets the preset line height by 0.05 em.
    pub line_spacing_delta: i8,
    pub page_margin: PageMargin,
    pub left_handed: bool,
    #[serde(default)]
    pub landscape: bool,
    #[serde(default)]
    pub tap_zone_mode: TapZoneMode,
    #[serde(default = "default_true")]
    pub edge_brightness: bool,
    #[serde(default = "default_true")]
    pub auto_crop_margins: bool,
    #[serde(default = "default_true")]
    pub comic_split_spreads: bool,
    #[serde(default)]
    pub manga_rtl: bool,
    #[serde(default)]
    pub toc_hide_aux: bool,
    #[serde(default = "default_true")]
    pub footer_tap_cycles: bool,
    #[serde(default = "default_true")]
    pub haptic_enabled: bool,
    #[serde(default)]
    pub haptic_strength: Option<HapticStrength>,
    #[serde(default)]
    pub pagepress_locked: bool,
    #[serde(default)]
    pub pagepress_sensitivity: PagePressSensitivity,
    #[serde(default)]
    pub ui_lang: UiLang,
    #[serde(default)]
    pub eco_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eco_prev_standby: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eco_prev_auto_wifi: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eco_prev_frontlight: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz_offset_mins: Option<i32>,
    #[serde(default)]
    pub partial_waveform: PartialWaveform,
    #[serde(default)]
    pub page_turn_anim: PageTurnAnim,
    pub footer_mode: FooterMode,
    pub touch_calibration: TouchCalibration,
    pub full_refresh_every: usize,
    pub frontlight_pct: Option<u8>,
    #[serde(default)]
    pub auto_frontlight: Option<bool>,
    #[serde(default)]
    pub auto_wifi_off: bool,
    pub idle_standby_secs: u64,
    pub standby_mode: StandbyMode,
    pub active_wallpaper: Option<String>,
    pub reading_stats: ReadingStats,
    pub last_book: Option<String>,
    pub shelf_sort: ShelfSort,
    #[serde(default)]
    pub shelf_grid: bool,
    #[serde(default)]
    pub shelf_filter: ShelfFilter,
    #[serde(default)]
    pub highlights_current_book_only: bool,
    pub progress: HashMap<String, BookProgress>,
    pub highlights: Vec<Highlight>,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            preset: "classic".to_string(),
            font_spec: None,
            inverted: false,
            ink_gamma_offset: 0.0,
            font_size_delta: 0,
            line_spacing_delta: 0,
            page_margin: PageMargin::default(),
            left_handed: false,
            landscape: false,
            tap_zone_mode: TapZoneMode::default(),
            edge_brightness: true,
            auto_crop_margins: true,
            comic_split_spreads: true,
            manga_rtl: false,
            toc_hide_aux: false,
            footer_tap_cycles: true,
            haptic_enabled: true,
            haptic_strength: None,
            pagepress_locked: false,
            pagepress_sensitivity: PagePressSensitivity::default(),
            ui_lang: UiLang::default(),
            eco_mode: false,
            eco_prev_standby: None,
            eco_prev_auto_wifi: None,
            eco_prev_frontlight: None,
            tz_offset_mins: None,
            partial_waveform: PartialWaveform::default(),
            page_turn_anim: PageTurnAnim::default(),
            footer_mode: FooterMode::Progress,
            touch_calibration: TouchCalibration::default(),
            full_refresh_every: 10,
            frontlight_pct: None,
            auto_frontlight: None,
            auto_wifi_off: false,
            idle_standby_secs: 600,
            standby_mode: StandbyMode::Dashboard,
            active_wallpaper: None,
            reading_stats: ReadingStats::default(),
            last_book: None,
            shelf_sort: ShelfSort::default(),
            shelf_grid: false,
            shelf_filter: ShelfFilter::default(),
            highlights_current_book_only: false,
            progress: HashMap::new(),
            highlights: Vec::new(),
            bookmarks: Vec::new(),
        }
    }
}

#[allow(dead_code)]
impl AppState {
    pub fn load(path: &Path) -> Self {
        Self::load_checked(path).unwrap_or_default()
    }

    pub fn load_checked(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::other(format!("serialize state error: {e}")))?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }

    pub fn effective_haptic_strength(&self) -> HapticStrength {
        self.haptic_strength.unwrap_or(if self.haptic_enabled {
            HapticStrength::Crisp
        } else {
            HapticStrength::Off
        })
    }

    pub fn set_haptic_strength(&mut self, strength: HapticStrength) {
        self.haptic_strength = Some(strength);
        self.haptic_enabled = strength.is_enabled();
    }

    pub fn sort_shelf(&self, books: &mut [ShelfBook]) {
        let recent = |b: &ShelfBook| self.progress.get(&b.book_id).map(|p| p.updated_at);
        books.sort_by(|a, b| {
            match self.shelf_sort {
                ShelfSort::Recent => recent(b).cmp(&recent(a)).then_with(|| {
                    let is_last =
                        |entry: &ShelfBook| self.last_book.as_ref() == Some(&entry.book_id);
                    is_last(b).cmp(&is_last(a))
                }),
                ShelfSort::Title => std::cmp::Ordering::Equal,
                ShelfSort::Format => a.format.cmp(&b.format),
            }
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.book_id.cmp(&b.book_id))
        });
    }

    pub fn forget_progress(&mut self, book_id: &str) {
        self.progress.remove(book_id);
        if self.last_book.as_deref() == Some(book_id) {
            self.last_book = None;
        }
    }

    pub fn has_bookmark(&self, book_id: &str, chapter_index: usize, page_index: usize) -> bool {
        self.bookmarks.iter().any(|b| {
            b.book_id == book_id && b.chapter_index == chapter_index && b.page_index == page_index
        })
    }

    pub fn toggle_bookmark(
        &mut self,
        book_id: &str,
        chapter_index: usize,
        chapter_title: &str,
        page_index: usize,
        excerpt: String,
    ) -> bool {
        if let Some(pos) = self.bookmarks.iter().position(|b| {
            b.book_id == book_id && b.chapter_index == chapter_index && b.page_index == page_index
        }) {
            self.bookmarks.remove(pos);
            return false;
        }
        if self.bookmarks.len() >= 200 {
            self.bookmarks.remove(0);
        }
        self.bookmarks.push(Bookmark {
            book_id: book_id.to_string(),
            chapter_index,
            chapter_title: chapter_title.to_string(),
            page_index,
            excerpt,
            created_at: unix_now_secs(),
        });
        true
    }

    pub fn remove_bookmark_at(&mut self, index: usize) -> bool {
        if index < self.bookmarks.len() {
            self.bookmarks.remove(index);
            true
        } else {
            false
        }
    }

    pub fn record_progress(
        &mut self,
        book_id: &str,
        chapter_index: usize,
        page_index: usize,
        total_pages: usize,
        chapter_count: usize,
    ) {
        let prev = self.progress.get(book_id).cloned();
        self.last_book = Some(book_id.to_string());
        self.progress.insert(
            book_id.to_string(),
            BookProgress {
                chapter_index,
                chapter_count,
                page_index,
                total_pages: total_pages.max(1),
                updated_at: unix_now_secs(),
                landscape: prev.as_ref().and_then(|p| p.landscape),
                manga_rtl: prev.as_ref().and_then(|p| p.manga_rtl),
                comic_split_spreads: prev.as_ref().and_then(|p| p.comic_split_spreads),
                auto_crop_margins: prev.as_ref().and_then(|p| p.auto_crop_margins),
                preset: prev.as_ref().and_then(|p| p.preset.clone()),
                font_size_delta: prev.as_ref().and_then(|p| p.font_size_delta),
                finished: prev.as_ref().is_some_and(|p| p.finished),
            },
        );
    }

    pub fn toggle_book_finished(&mut self, book_id: &str, chapters_hint: usize) -> bool {
        let entry = self
            .progress
            .entry(book_id.to_string())
            .or_insert_with(|| BookProgress {
                chapter_index: 0,
                chapter_count: chapters_hint.max(1),
                page_index: 0,
                total_pages: 1,
                updated_at: unix_now_secs(),
                landscape: None,
                manga_rtl: None,
                comic_split_spreads: None,
                auto_crop_margins: None,
                preset: None,
                font_size_delta: None,
                finished: false,
            });
        entry.finished = !entry.finished;
        entry.updated_at = unix_now_secs();
        entry.finished
    }

    #[allow(dead_code)]
    pub fn set_book_landscape(&mut self, book_id: &str, landscape: bool) {
        if let Some(p) = self.progress.get_mut(book_id) {
            p.landscape = Some(landscape);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_book_profile(
        &mut self,
        book_id: &str,
        landscape: bool,
        manga_rtl: bool,
        comic_split_spreads: bool,
        auto_crop_margins: bool,
        preset: &str,
        font_size_delta: i8,
    ) {
        if let Some(p) = self.progress.get_mut(book_id) {
            p.landscape = Some(landscape);
            p.manga_rtl = Some(manga_rtl);
            p.comic_split_spreads = Some(comic_split_spreads);
            p.auto_crop_margins = Some(auto_crop_margins);
            p.preset = Some(preset.to_string());
            p.font_size_delta = Some(font_size_delta);
        }
    }

    pub fn add_highlight(
        &mut self,
        book_id: &str,
        book_title: &str,
        chapter_title: &str,
        chapter_index: usize,
        page_index: usize,
        excerpt: String,
    ) {
        self.add_highlight_block(
            book_id,
            book_title,
            chapter_title,
            chapter_index,
            page_index,
            None,
            excerpt,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_highlight_block(
        &mut self,
        book_id: &str,
        book_title: &str,
        chapter_title: &str,
        chapter_index: usize,
        page_index: usize,
        block_index: Option<usize>,
        excerpt: String,
    ) {
        let trimmed = excerpt.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if self.highlights.iter().any(|h| {
            h.book_id == book_id && h.chapter_index == chapter_index && h.excerpt == trimmed
        }) {
            return;
        }
        self.highlights.push(Highlight {
            book_id: book_id.to_string(),
            book_title: book_title.to_string(),
            chapter_title: chapter_title.to_string(),
            chapter_index,
            page_index,
            block_index,
            excerpt: trimmed,
            note: None,
            created_at: unix_now_secs(),
        });
        if self.highlights.len() > 50 {
            let overflow = self.highlights.len() - 50;
            self.highlights.drain(0..overflow);
        }
    }

    pub fn remove_highlight(&mut self, index: usize) -> bool {
        if index < self.highlights.len() {
            self.highlights.remove(index);
            true
        } else {
            false
        }
    }

    pub fn export_highlights_markdown(&self) -> String {
        let en = self.ui_lang == UiLang::En;
        if self.highlights.is_empty() && self.bookmarks.is_empty() {
            return if en {
                "# Folio Highlights\n\n(No highlights saved yet)\n".to_string()
            } else {
                "# Folio · 素笺 书摘\n\n（暂无收藏书摘）\n".to_string()
            };
        }
        let mut order: Vec<String> = Vec::new();
        let mut grouped: HashMap<String, Vec<&Highlight>> = HashMap::new();
        for h in &self.highlights {
            if !grouped.contains_key(&h.book_title) {
                order.push(h.book_title.clone());
            }
            grouped.entry(h.book_title.clone()).or_default().push(h);
        }

        let mut out = if en {
            String::from("# Folio Highlights\n\n")
        } else {
            String::from("# Folio · 素笺 书摘\n\n")
        };
        for title in order {
            if en {
                out.push_str(&format!("## {title}\n\n"));
            } else {
                out.push_str(&format!("## 《{title}》\n\n"));
            }
            if let Some(items) = grouped.get(&title) {
                for h in items {
                    out.push_str(&format!("### {}\n\n", h.chapter_title));
                    for line in h.excerpt.lines() {
                        out.push_str(&format!("> {line}\n"));
                    }
                    out.push('\n');
                    if let Some(note) = h.note.as_deref().filter(|n| !n.trim().is_empty()) {
                        out.push_str(if en { "**Note**\n\n" } else { "**批注**\n\n" });
                        for line in note.lines() {
                            out.push_str(&format!("> {line}\n"));
                        }
                        out.push('\n');
                    }
                }
            }
        }
        if !self.bookmarks.is_empty() {
            out.push_str(if en {
                "## Bookmarks\n\n"
            } else {
                "## 折角书签\n\n"
            });
            for b in &self.bookmarks {
                if en {
                    out.push_str(&format!(
                        "- Ch {} · P. {} ({}): {}\n",
                        b.chapter_index + 1,
                        b.page_index + 1,
                        b.chapter_title,
                        b.excerpt.replace('\n', " ")
                    ));
                } else {
                    out.push_str(&format!(
                        "- 第 {} 章 · 第 {} 页（{}）：{}\n",
                        b.chapter_index + 1,
                        b.page_index + 1,
                        b.chapter_title,
                        b.excerpt.replace('\n', " ")
                    ));
                }
            }
        }
        out
    }
}

/// Count cached files and total bytes inside `base_dir/cache` plus `base_dir/library_cache.json`.
pub fn cache_dir_stats(base_dir: &Path) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    let cache_dir = base_dir.join("cache");
    if let Ok(entries) = fs::read_dir(&cache_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && let Ok(meta) = entry.metadata()
            {
                files += 1;
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    let lib_cache = base_dir.join("library_cache.json");
    if lib_cache.is_file()
        && let Ok(meta) = fs::metadata(&lib_cache)
    {
        files += 1;
        bytes = bytes.saturating_add(meta.len());
    }
    (files, bytes)
}

/// Remove parsed-book cache files (`*.json.gz`, `*.tmp`) and `library_cache.json`.
/// Never touches books, progress, highlights, bookmarks, wallpapers, fonts, or dicts.
pub fn clear_folio_cache(base_dir: &Path) -> (usize, u64) {
    let mut removed = 0usize;
    let mut freed = 0u64;
    let cache_dir = base_dir.join("cache");
    if let Ok(entries) = fs::read_dir(&cache_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if p.is_file() && (name.ends_with(".json.gz") || name.ends_with(".tmp")) {
                let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if fs::remove_file(&p).is_ok() {
                    removed += 1;
                    freed = freed.saturating_add(len);
                }
            }
        }
    }
    let lib_cache = base_dir.join("library_cache.json");
    if lib_cache.is_file() {
        let len = fs::metadata(&lib_cache).map(|m| m.len()).unwrap_or(0);
        if fs::remove_file(&lib_cache).is_ok() {
            removed += 1;
            freed = freed.saturating_add(len);
        }
    }
    (removed, freed)
}

/// Return available free space in MiB on the filesystem hosting `path`.
pub fn storage_free_mb(path: &Path) -> Option<u64> {
    let target = if path.exists() { path } else { Path::new(".") };
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c_path = CString::new(target.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut st) };
        if rc != 0 {
            return None;
        }
        let avail_bytes = (st.f_bavail as u128).saturating_mul(st.f_frsize as u128);
        Some((avail_bytes / (1024 * 1024)) as u64)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let out = std::process::Command::new("df")
            .arg("-k")
            .arg(target)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().nth(1)?;
        let avail_kib: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
        Some(avail_kib / 1024)
    }
}

pub fn book_progress_pct(state: &AppState, book_id: &str, chapters_hint: usize) -> Option<u8> {
    let prog = state.progress.get(book_id)?;
    let ch_count = if prog.chapter_count > 0 {
        prog.chapter_count
    } else {
        chapters_hint
    }
    .max(prog.chapter_index.saturating_add(1));
    let total_pages = prog.total_pages.max(1);
    let ch_frac = prog.page_index.saturating_add(1).min(total_pages) as f32 / total_pages as f32;
    let overall = (prog.chapter_index as f32 + ch_frac) / ch_count as f32;
    Some((overall * 100.0).round().clamp(0.0, 100.0) as u8)
}

pub fn default_readonly_book_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(extra) = std::env::var("FOLIO_EXTRA_BOOKS_DIR") {
        let p = PathBuf::from(extra.trim());
        if !extra.trim().is_empty() && p.is_dir() {
            dirs.push(p);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let stock = PathBuf::from("/mnt/us/documents");
        if stock.is_dir() && !dirs.contains(&stock) {
            dirs.push(stock);
        }
    }
    dirs
}

pub fn default_shared_wallpaper_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(extra) = std::env::var("FOLIO_EXTRA_WALLPAPERS_DIR") {
        let p = PathBuf::from(extra.trim());
        if !extra.trim().is_empty() && p.is_dir() {
            dirs.push(p);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let shared = PathBuf::from("/mnt/us/sleepwall");
        if shared.is_dir() && !dirs.contains(&shared) {
            dirs.push(shared);
        }
    }
    dirs
}

#[allow(dead_code)]
pub fn resolve_shelf_books(books_dir: &Path, cache_path: &Path) -> Vec<ShelfBook> {
    resolve_shelf_books_with_readonly(books_dir, &[], cache_path)
}

pub fn resolve_shelf_books_with_readonly(
    books_dir: &Path,
    readonly_dirs: &[&Path],
    cache_path: &Path,
) -> Vec<ShelfBook> {
    let mut candidates: Vec<(PathBuf, Option<String>, bool)> = discover_local_books(books_dir)
        .into_iter()
        .map(|p| {
            let folder = p
                .parent()
                .filter(|par| *par != books_dir)
                .and_then(|par| par.file_name())
                .map(|n| n.to_string_lossy().to_string());
            (p, folder, false)
        })
        .collect();
    for dir in readonly_dirs {
        for p in discover_local_books(dir) {
            candidates.push((p, None, true));
        }
    }

    let mut cache = LibraryCache::load(cache_path);
    let mut dirty = false;
    let mut active_ids = std::collections::HashSet::with_capacity(candidates.len());
    let mut seen_paths = std::collections::HashSet::with_capacity(candidates.len());
    let mut result = Vec::with_capacity(candidates.len());

    for (path, folder, read_only) in candidates {
        if read_only && path.is_symlink() {
            continue;
        }
        let canon = path.canonicalize().unwrap_or_else(|_| path.clone());
        if !seen_paths.insert(canon) {
            continue;
        }
        let book_id = path.display().to_string();
        active_ids.insert(book_id.clone());
        let (size, mtime_secs) = file_sig(&path);

        let cached_hit = cache
            .entries
            .get(&book_id)
            .filter(|c| c.size == size && c.mtime_secs == mtime_secs)
            .cloned();

        let meta = match cached_hit {
            Some(c) => c,
            None => {
                let extracted = crate::book::extract_book_meta(&path);
                let fresh = CachedBookMeta {
                    size,
                    mtime_secs,
                    title: extracted.title,
                    author: extracted.author,
                    chapters_hint: extracted.chapters_hint,
                    format: extracted.format,
                };
                cache.entries.insert(book_id.clone(), fresh.clone());
                dirty = true;
                fresh
            }
        };

        result.push(ShelfBook {
            path,
            book_id,
            title: meta.title,
            author: meta.author,
            chapters_hint: meta.chapters_hint,
            format: meta.format,
            folder,
            read_only,
        });
    }

    let before_len = cache.entries.len();
    cache.entries.retain(|k, _| active_ids.contains(k));
    if cache.entries.len() != before_len {
        dirty = true;
    }
    if dirty {
        let _ = cache.save(cache_path);
    }

    result
}

fn file_sig(path: &Path) -> (u64, u64) {
    let Ok(meta) = fs::metadata(path) else {
        return (0, 0);
    };
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (size, mtime)
}

pub fn discover_wallpapers(wallpapers_dir: &Path) -> Vec<PathBuf> {
    discover_wallpapers_with_shared(wallpapers_dir, &[])
}

pub fn discover_wallpapers_with_shared(
    wallpapers_dir: &Path,
    extra_dirs: &[&Path],
) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut files = Vec::new();
    for dir in std::iter::once(wallpapers_dir).chain(extra_dirs.iter().copied()) {
        let Ok(read_dir) = fs::read_dir(dir) else {
            continue;
        };
        let mut batch: Vec<PathBuf> = read_dir
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| {
                            ext.eq_ignore_ascii_case("png")
                                || ext.eq_ignore_ascii_case("jpg")
                                || ext.eq_ignore_ascii_case("jpeg")
                        })
            })
            .collect();
        batch.sort();
        for path in batch {
            let canon = path.canonicalize().unwrap_or_else(|_| path.clone());
            if seen.insert(canon) {
                files.push(path);
            }
        }
    }
    files
}

pub fn is_supported_book_path(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    lower.ends_with(".epub")
        || lower.ends_with(".pdf")
        || lower.ends_with(".cbz")
        || lower.ends_with(".fb2")
        || lower.ends_with(".fb2.zip")
        || lower.ends_with(".mobi")
        || lower.ends_with(".azw3")
        || lower.ends_with(".azw")
        || lower.ends_with(".txt")
        || lower.ends_with(".md")
        || lower.ends_with(".markdown")
        || lower.ends_with(".html")
        || lower.ends_with(".htm")
}

pub fn discover_local_books(books_dir: &Path) -> Vec<PathBuf> {
    let Ok(read_dir) = fs::read_dir(books_dir) else {
        return Vec::new();
    };
    let mut books = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_file() && is_supported_book_path(&path) {
            books.push(path);
        } else if path.is_dir()
            && !path.is_symlink()
            && let Ok(sub_dir) = fs::read_dir(&path)
        {
            for sub in sub_dir.flatten() {
                let sp = sub.path();
                let sname = sub.file_name().to_string_lossy().to_string();
                if !sname.starts_with('.') && sp.is_file() && is_supported_book_path(&sp) {
                    books.push(sp);
                }
            }
        }
    }
    books.sort();
    books
}

#[allow(dead_code)]
fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn shelf_sort_orders_by_recency_title_and_format() {
        let mut books =
            [("C", "TXT"), ("A", "TXT"), ("B", "EPUB")].map(|(title, format)| ShelfBook {
                path: PathBuf::from(title),
                book_id: title.into(),
                title: title.into(),
                author: None,
                chapters_hint: 1,
                format: format.into(),
                folder: None,
                read_only: false,
            });
        let mut state: AppState = serde_json::from_str("{}").unwrap();
        state.record_progress("C", 1, 1, 2, 4);
        state.record_progress("B", 0, 0, 3, 1);
        state.progress.get_mut("B").unwrap().updated_at = 0;
        assert_eq!(book_progress_pct(&state, "C", 1), Some(50));
        for (order, expected) in [
            (ShelfSort::Recent, "CBA"),
            (ShelfSort::Title, "ABC"),
            (ShelfSort::Format, "BAC"),
        ] {
            assert_eq!(state.shelf_sort, order);
            state.sort_shelf(&mut books);
            assert_eq!(
                books.iter().map(|b| b.title.as_str()).collect::<String>(),
                expected
            );
            state.shelf_sort = order.next();
        }
    }

    #[test]
    fn app_state_round_trip_save_and_load() {
        let dir = env::temp_dir().join(format!("folio_state_test_{}", std::process::id()));
        let path = dir.join("state.json");

        let mut state = AppState {
            preset: "large".to_string(),
            font_spec: Some("pingfang".to_string()),
            inverted: true,
            ink_gamma_offset: 0.15,
            font_size_delta: 4,
            footer_mode: FooterMode::TimeRemaining,
            touch_calibration: TouchCalibration {
                swap_xy: true,
                flip_x: false,
                flip_y: true,
            },
            full_refresh_every: 8,
            frontlight_pct: Some(40),
            auto_frontlight: Some(false),
            auto_wifi_off: true,
            idle_standby_secs: 300,
            standby_mode: StandbyMode::Cover,
            active_wallpaper: Some("ink.png".to_string()),
            ..AppState::default()
        };
        state.record_progress("demo", 1, 2, 5, 3);
        state.add_highlight(
            "demo",
            "素笺",
            "第一章",
            1,
            2,
            "所谓好纸，是让视线愿意停下来。".to_string(),
        );
        state.save(&path).expect("state save should succeed");

        let loaded = AppState::load(&path);
        assert_eq!(loaded.preset, "large");
        assert_eq!(loaded.font_spec.as_deref(), Some("pingfang"));
        assert!(loaded.inverted);
        assert_eq!(loaded.full_refresh_every, 8);
        assert_eq!(loaded.font_size_delta, 4);
        assert_eq!(loaded.footer_mode, FooterMode::TimeRemaining);
        assert!(loaded.touch_calibration.swap_xy);
        assert!(!loaded.touch_calibration.flip_x);
        assert!(loaded.touch_calibration.flip_y);
        assert_eq!(loaded.frontlight_pct, Some(40));
        assert_eq!(loaded.auto_frontlight, Some(false));
        assert!(loaded.auto_wifi_off);
        assert_eq!(loaded.idle_standby_secs, 300);
        assert_eq!(loaded.standby_mode, StandbyMode::Cover);
        assert_eq!(loaded.active_wallpaper.as_deref(), Some("ink.png"));
        assert_eq!(loaded.last_book.as_deref(), Some("demo"));
        assert_eq!(loaded.highlights.len(), 1);
        assert_eq!(loaded.highlights[0].book_id, "demo");
        assert_eq!(loaded.highlights[0].book_title, "素笺");
        assert_eq!(loaded.highlights[0].chapter_index, 1);
        assert_eq!(loaded.highlights[0].page_index, 2);
        let p = loaded.progress.get("demo").unwrap();
        assert_eq!(p.chapter_index, 1);
        assert_eq!(p.page_index, 2);
        assert_eq!(p.total_pages, 5);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn highlights_remove_and_export_markdown_work() {
        let mut state = AppState::default();
        assert!(state.export_highlights_markdown().contains("暂无收藏书摘"));

        state.add_highlight("b1", "素笺", "第一章", 0, 1, "第一条摘录".to_string());
        state.add_highlight("b1", "素笺", "第二章", 1, 0, "第二条摘录".to_string());
        let md = state.export_highlights_markdown();
        assert!(md.contains("## 《素笺》"));
        assert!(md.contains("### 第一章"));
        assert!(md.contains("> 第一条摘录"));
        assert!(md.contains("> 第二条摘录"));

        assert!(state.remove_highlight(0));
        assert!(!state.remove_highlight(5));
        assert_eq!(state.highlights.len(), 1);
        assert_eq!(state.highlights[0].excerpt, "第二条摘录");

        // Bookmarks also appear in Markdown export; auto_crop_margins defaults to true.
        assert!(state.auto_crop_margins);
        state.toggle_bookmark("b1", 2, "第三章", 4, "折角处".to_string());
        let md_bm = state.export_highlights_markdown();
        assert!(md_bm.contains("## 折角书签"));
        assert!(md_bm.contains("第 3 章 · 第 5 页（第三章）：折角处"));

        let legacy: AppState = serde_json::from_str("{}").unwrap();
        assert!(legacy.auto_crop_margins);
        assert_eq!(legacy.page_turn_anim, PageTurnAnim::Curl);
        assert_eq!(PageTurnAnim::Curl.next(), PageTurnAnim::Slide);
        assert_eq!(PageTurnAnim::Slide.next(), PageTurnAnim::Off);
        assert_eq!(PageTurnAnim::Off.next(), PageTurnAnim::Curl);
        assert_eq!(
            PageTurnAnim::from_str_opt("slide"),
            Some(PageTurnAnim::Slide)
        );
        assert_eq!(PageTurnAnim::from_str_opt("bogus"), None);
    }

    #[test]
    fn resolve_shelf_books_populates_and_reuses_cache() {
        let dir = env::temp_dir().join(format!(
            "folio_lib_cache_test_{}_{}",
            std::process::id(),
            unix_now_secs()
        ));
        let books_dir = dir.join("books");
        let cache_path = dir.join("library_cache.json");
        fs::create_dir_all(&books_dir).unwrap();
        let txt_path = books_dir.join("raw_name.txt");
        fs::write(
            &txt_path,
            "书名：雾港夜航\n作者：林间\n\n第一章 出发\n正文。",
        )
        .unwrap();

        let first = resolve_shelf_books(&books_dir, &cache_path);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].title, "雾港夜航");
        assert_eq!(first[0].author.as_deref(), Some("林间"));
        assert_eq!(first[0].format, "TXT");
        assert!(cache_path.exists());

        let second = resolve_shelf_books(&books_dir, &cache_path);
        assert_eq!(second, first);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reading_stats_tracks_turns_caps_idle_and_computes_streaks() {
        let mut stats = ReadingStats::default();
        assert_eq!(stats.summary_line(100), None);

        stats.record_page_turn(100, 30);
        stats.record_page_turn(100, 999); // capped at 180s
        assert_eq!(stats.today_pages, 2);
        assert_eq!(stats.today_secs, 210);
        assert_eq!(stats.streak_days, 1);
        assert_eq!(
            stats.summary_line(100).as_deref(),
            Some("今日已读 3 分钟（2 页）")
        );

        stats.record_page_turn(101, 60);
        assert_eq!(stats.streak_days, 2);
        assert_eq!(stats.today_pages, 1);
        assert_eq!(stats.total_pages, 3);
        assert_eq!(
            stats.summary_line(101).as_deref(),
            Some("今日已读 1 分钟（1 页）· 连续 2 天")
        );

        // Skipped day resets streak to 1.
        stats.record_page_turn(105, 45);
        assert_eq!(stats.streak_days, 1);
        assert_eq!(stats.total_pages, 4);
    }

    #[test]
    fn reading_stats_avg_secs_per_page_and_book_progress_footer_serde() {
        let mut stats = ReadingStats::default();
        assert_eq!(stats.avg_secs_per_page(), None);

        // Below threshold (only 2 turns).
        stats.record_page_turn(100, 30);
        stats.record_page_turn(100, 30);
        assert_eq!(stats.avg_secs_per_page(), None);

        // Reaches today threshold (3 turns, >= 15s).
        stats.record_page_turn(100, 30);
        assert_eq!(stats.avg_secs_per_page(), Some(30.0));

        // Total threshold (5 turns) normal pace.
        stats.record_page_turn(100, 50);
        stats.record_page_turn(100, 60);
        let avg = stats.avg_secs_per_page().unwrap();
        assert!((avg - 40.0).abs() < 0.01);

        // Fast clamp at 10.0.
        let fast = ReadingStats {
            total_pages: 10,
            total_secs: 40,
            ..ReadingStats::default()
        };
        assert_eq!(fast.avg_secs_per_page(), Some(10.0));

        // Slow clamp at 180.0.
        let slow = ReadingStats {
            total_pages: 5,
            total_secs: 2000,
            ..ReadingStats::default()
        };
        assert_eq!(slow.avg_secs_per_page(), Some(180.0));

        // FooterMode::BookProgress serde round-trip.
        let json = serde_json::to_string(&FooterMode::BookProgress).unwrap();
        assert_eq!(json, "\"bookprogress\"");
        let parsed: FooterMode = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, FooterMode::BookProgress);
    }

    #[test]
    fn bookmarks_tap_zones_minibar_clock_and_pph_work() {
        let mut state = AppState::default();
        assert!(state.toggle_bookmark("demo", 1, "第二章", 3, "片段摘要".to_string()));
        assert!(state.has_bookmark("demo", 1, 3));
        assert!(!state.has_bookmark("demo", 1, 4));
        assert!(!state.toggle_bookmark("demo", 1, "第二章", 3, "片段摘要".to_string()));
        assert!(state.bookmarks.is_empty());

        state.toggle_bookmark("demo", 0, "第一章", 0, "甲".to_string());
        assert!(state.remove_bookmark_at(0));
        assert!(!state.remove_bookmark_at(0));

        assert_eq!(TapZoneMode::Standard.next(), TapZoneMode::OneHand);
        assert_eq!(TapZoneMode::OneHand.next(), TapZoneMode::Vertical);
        assert_eq!(TapZoneMode::Vertical.next(), TapZoneMode::Standard);
        let tz_json = serde_json::to_string(&TapZoneMode::OneHand).unwrap();
        assert_eq!(
            serde_json::from_str::<TapZoneMode>(&tz_json).unwrap(),
            TapZoneMode::OneHand
        );

        let mini_json = serde_json::to_string(&FooterMode::MiniBar).unwrap();
        assert_eq!(
            serde_json::from_str::<FooterMode>(&mini_json).unwrap(),
            FooterMode::MiniBar
        );

        let (h, m) = current_local_hm();
        assert!(h < 24 && m < 60);

        let stats = ReadingStats {
            total_pages: 10,
            total_secs: 600,
            ..ReadingStats::default()
        };
        assert_eq!(stats.pages_per_hour(), Some(60));
    }

    #[test]
    fn readonly_books_and_shared_wallpapers_discover_and_deduplicate() {
        let dir = env::temp_dir().join(format!(
            "folio_shared_dirs_test_{}_{}",
            std::process::id(),
            unix_now_secs()
        ));
        let books_dir = dir.join("books");
        let stock_dir = dir.join("documents");
        let wp_dir = dir.join("wallpapers");
        let sleepwall_dir = dir.join("sleepwall");
        let cache_path = dir.join("library_cache.json");
        fs::create_dir_all(&books_dir).unwrap();
        fs::create_dir_all(&stock_dir).unwrap();
        fs::create_dir_all(&wp_dir).unwrap();
        fs::create_dir_all(&sleepwall_dir).unwrap();

        fs::write(books_dir.join("own.txt"), "书名：自有书\n\n正文。").unwrap();
        fs::write(stock_dir.join("stock.txt"), "书名：原厂书\n\n正文。").unwrap();
        fs::write(stock_dir.join("VoyagerOS.sh"), "#!/bin/sh").unwrap();
        fs::write(wp_dir.join("a.png"), b"png").unwrap();
        fs::write(sleepwall_dir.join("b.png"), b"png").unwrap();

        let books =
            resolve_shelf_books_with_readonly(&books_dir, &[&books_dir, &stock_dir], &cache_path);
        assert_eq!(books.len(), 2);
        let own = books.iter().find(|b| b.title == "自有书").unwrap();
        let stock = books.iter().find(|b| b.title == "原厂书").unwrap();
        assert!(!own.read_only);
        assert!(stock.read_only);

        let wps = discover_wallpapers_with_shared(&wp_dir, &[&wp_dir, &sleepwall_dir]);
        assert_eq!(wps.len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_state_defaults_haptic_and_waveform_for_legacy_json() {
        let state: AppState = serde_json::from_str("{}").unwrap();
        assert!(state.haptic_enabled);
        assert_eq!(state.partial_waveform, PartialWaveform::Reagl);
    }

    #[test]
    fn civil_date_and_days_round_trip_known_dates() {
        let epoch = civil_from_days(0);
        assert_eq!(
            epoch,
            LocalDate {
                year: 1970,
                month: 1,
                day: 1,
                weekday: 4, // Thursday
            }
        );
        assert_eq!(days_from_civil(1970, 1, 1), 0);

        let leap = civil_from_days(days_from_civil(2024, 2, 29));
        assert_eq!(
            leap,
            LocalDate {
                year: 2024,
                month: 2,
                day: 29,
                weekday: 4, // Thursday
            }
        );

        let today = civil_from_days(days_from_civil(2026, 12, 29));
        assert_eq!(
            today,
            LocalDate {
                year: 2026,
                month: 12,
                day: 29,
                weekday: 2, // Tuesday
            }
        );
    }

    #[test]
    fn book_profiles_and_shelf_filter_round_trip() {
        let mut state = AppState::default();
        assert!(!state.shelf_grid);
        assert_eq!(state.shelf_filter, ShelfFilter::All);
        assert!(ShelfFilter::Books.matches_format("EPUB"));
        assert!(ShelfFilter::Books.matches_format("MOBI"));
        assert!(!ShelfFilter::Books.matches_format("PDF"));
        assert!(!ShelfFilter::Books.matches_format("CBZ"));
        assert!(ShelfFilter::Pdf.matches_format("PDF"));
        assert!(ShelfFilter::Comics.matches_format("CBZ"));

        state.record_progress("manga.cbz", 2, 1, 10, 5);
        state.save_book_profile("manga.cbz", false, true, true, true, "classic", 0);
        state.shelf_grid = true;
        state.shelf_filter = ShelfFilter::Comics;
        state.highlights_current_book_only = true;

        let json = serde_json::to_string(&state).unwrap();
        let loaded: AppState = serde_json::from_str(&json).unwrap();
        assert!(loaded.shelf_grid);
        assert_eq!(loaded.shelf_filter, ShelfFilter::Comics);
        assert!(loaded.highlights_current_book_only);
        let p = loaded.progress.get("manga.cbz").unwrap();
        assert_eq!(p.manga_rtl, Some(true));
        assert_eq!(p.comic_split_spreads, Some(true));
        assert_eq!(p.preset.as_deref(), Some("classic"));
        assert_eq!(p.font_size_delta, Some(0));

        // Legacy state JSON without new fields still deserializes cleanly.
        let legacy: AppState = serde_json::from_str(
            r#"{"progress":{"a.epub":{"chapter_index":1,"page_index":0,"total_pages":3,"updated_at":1}}}"#,
        )
        .unwrap();
        assert!(!legacy.shelf_grid);
        assert_eq!(legacy.shelf_filter, ShelfFilter::All);
        assert_eq!(legacy.progress["a.epub"].manga_rtl, None);
    }

    #[test]
    fn tz_offset_override_formats_and_shifts_clock() {
        assert_eq!(format_tz_offset(0), "UTC+0");
        assert_eq!(format_tz_offset(480), "UTC+8");
        assert_eq!(format_tz_offset(-300), "UTC-5");
        assert_eq!(format_tz_offset(330), "UTC+5:30");

        set_tz_offset_mins(Some(0));
        let (h0, _m0) = current_local_hm();
        set_tz_offset_mins(Some(480));
        let (h8, _m8) = current_local_hm();
        assert_eq!(effective_tz_offset_mins(), 480);
        assert_eq!((h8 + 24 - h0) % 24, 8);
        set_tz_offset_mins(Some(9999));
        assert_eq!(effective_tz_offset_mins(), 840);
        set_tz_offset_mins(None);
    }

    #[test]
    fn clear_folio_cache_preserves_books_and_state() {
        let dir = env::temp_dir().join(format!(
            "folio_cache_clear_{}_{}",
            std::process::id(),
            unix_now_secs()
        ));
        let cache_dir = dir.join("cache");
        let books_dir = dir.join("books");
        fs::create_dir_all(&cache_dir).unwrap();
        fs::create_dir_all(&books_dir).unwrap();
        fs::write(cache_dir.join("abc.json.gz"), b"123456").unwrap();
        fs::write(cache_dir.join("stale.tmp"), b"99").unwrap();
        fs::write(dir.join("library_cache.json"), b"{}").unwrap();
        fs::write(dir.join("state.json"), b"{\"ok\":true}").unwrap();
        fs::write(books_dir.join("novel.epub"), b"book").unwrap();

        let (count, bytes) = cache_dir_stats(&dir);
        assert_eq!(count, 3);
        assert_eq!(bytes, 10);

        let (removed, freed) = clear_folio_cache(&dir);
        assert_eq!(removed, 3);
        assert_eq!(freed, 10);
        assert!(dir.join("state.json").exists());
        assert!(books_dir.join("novel.epub").exists());
        assert_eq!(cache_dir_stats(&dir), (0, 0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_local_books_scans_one_level_subfolders_and_tracks_finished_status() {
        let dir = env::temp_dir().join(format!(
            "folio_subfolder_test_{}_{}",
            std::process::id(),
            unix_now_secs()
        ));
        let books_dir = dir.join("books");
        let sub_dir = books_dir.join("novels");
        let cache_path = dir.join("library_cache.json");
        fs::create_dir_all(&sub_dir).unwrap();
        fs::write(books_dir.join("root.txt"), "书名：根目录书\n\n正文。").unwrap();
        fs::write(sub_dir.join("sub.txt"), "书名：子目录书\n\n正文。").unwrap();

        let books = resolve_shelf_books(&books_dir, &cache_path);
        assert_eq!(books.len(), 2);
        let root_b = books.iter().find(|b| b.title == "根目录书").unwrap();
        let sub_b = books.iter().find(|b| b.title == "子目录书").unwrap();
        assert_eq!(root_b.folder, None);
        assert_eq!(sub_b.folder.as_deref(), Some("novels"));

        let mut state = AppState::default();
        assert!(state.toggle_book_finished(&sub_b.book_id, 5));
        assert!(ShelfFilter::Finished.matches_book("TXT", Some(10), true));
        assert!(!ShelfFilter::Reading.matches_book("TXT", Some(10), true));
        assert!(ShelfFilter::Unread.matches_book("TXT", None, false));
        assert!(!state.toggle_book_finished(&sub_b.book_id, 5));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_highlights_markdown_supports_english_ui_lang() {
        let mut state = AppState {
            ui_lang: UiLang::En,
            ..AppState::default()
        };
        assert!(
            state
                .export_highlights_markdown()
                .contains("# Folio Highlights")
        );
        state.add_highlight_block(
            "a.epub",
            "Sample",
            "Chapter 1",
            0,
            2,
            Some(3),
            "Quiet pages.".into(),
        );
        let md = state.export_highlights_markdown();
        assert!(md.contains("## Sample"));
        assert!(md.contains("> Quiet pages."));
        assert!(!md.contains("书摘"));
    }
}
