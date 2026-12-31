//! Pure-Rust TTF/OTF/TTC font loader, native bold/italic/mono slots, optical Latin pairing,
//! lazy multilingual fallback chain, kerning lookup, and glyph rasterization cache.

use std::collections::{HashMap, VecDeque};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ab_glyph_rasterizer::{Point, Rasterizer, point};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

use crate::book::InlineStyle;

/// Glyph bounding box and horizontal advance in pixels (baseline-relative, `y` up).
#[derive(Debug, Clone, Copy, Default)]
pub struct Metrics {
    pub xmin: i32,
    pub ymin: i32,
    pub width: usize,
    pub height: usize,
    pub advance_width: f32,
}

/// Zero-overhead font holder that stores only raw TTF/OTF/TTC bytes and parses/rasterizes
/// glyphs on demand via `ttf-parser` + `ab_glyph_rasterizer`.
///
/// Compared to `fontdue::Font::from_bytes` (which eagerly pre-parses every CJK glyph outline
/// onto the heap, inflating a 10–25 MB font to 400–770 MB RSS and OOM-killing Kindle Voyage),
/// this keeps RAM usage roughly equal to the raw font file size (~1× instead of ~35×).
struct OwnedFont {
    bytes: Box<[u8]>,
    face_index: u32,
    units_per_em: f32,
}

struct OutlineSink {
    ras: Rasterizer,
    scale: f32,
    xmin: f32,
    ymax: f32,
    start: Option<Point>,
    last: Point,
}

impl OutlineSink {
    #[inline]
    fn map(&self, x: f32, y: f32) -> Point {
        point(x * self.scale - self.xmin, self.ymax - y * self.scale)
    }
}

impl OutlineBuilder for OutlineSink {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        self.start = Some(p);
        self.last = p;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        self.ras.draw_line(self.last, p);
        self.last = p;
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let c = self.map(x1, y1);
        let p = self.map(x, y);
        self.ras.draw_quad(self.last, c, p);
        self.last = p;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let c1 = self.map(x1, y1);
        let c2 = self.map(x2, y2);
        let p = self.map(x, y);
        self.ras.draw_cubic(self.last, c1, c2, p);
        self.last = p;
    }

    fn close(&mut self) {
        if let Some(s) = self.start.take()
            && (s.x != self.last.x || s.y != self.last.y)
        {
            self.ras.draw_line(self.last, s);
            self.last = s;
        }
    }
}

impl OwnedFont {
    fn from_bytes(bytes: Vec<u8>, face_index: u32) -> Result<Self, String> {
        let face = Face::parse(&bytes, face_index).map_err(|e| e.to_string())?;
        let upem = face.units_per_em();
        let units_per_em = if upem == 0 { 1000.0 } else { upem as f32 };
        Ok(Self {
            bytes: bytes.into_boxed_slice(),
            face_index,
            units_per_em,
        })
    }

    #[inline]
    fn face(&self) -> Option<Face<'_>> {
        Face::parse(&self.bytes, self.face_index).ok()
    }

    #[inline]
    fn lookup_glyph_index(&self, ch: char) -> u16 {
        self.face()
            .and_then(|f| f.glyph_index(ch))
            .map(|g| g.0)
            .unwrap_or(0)
    }

    fn metrics_for_gid(&self, face: &Face<'_>, gid: GlyphId, px: f32) -> Metrics {
        let scale = px / self.units_per_em;
        let advance_width = face.glyph_hor_advance(gid).unwrap_or(0) as f32 * scale;
        if let Some(bb) = face.glyph_bounding_box(gid) {
            let xmin = (bb.x_min as f32 * scale).floor() as i32;
            let xmax = (bb.x_max as f32 * scale).ceil() as i32;
            let ymin = (bb.y_min as f32 * scale).floor() as i32;
            let ymax = (bb.y_max as f32 * scale).ceil() as i32;
            let width = (xmax - xmin).clamp(0, 2048) as usize;
            let height = (ymax - ymin).clamp(0, 2048) as usize;
            Metrics {
                xmin,
                ymin,
                width,
                height,
                advance_width,
            }
        } else {
            Metrics {
                xmin: 0,
                ymin: 0,
                width: 0,
                height: 0,
                advance_width,
            }
        }
    }

    fn metrics(&self, ch: char, px: f32) -> Metrics {
        let Some(face) = self.face() else {
            return Metrics::default();
        };
        let gid = face.glyph_index(ch).unwrap_or(GlyphId(0));
        self.metrics_for_gid(&face, gid, px)
    }

    fn horizontal_kern(&self, left: char, right: char, px: f32) -> Option<f32> {
        let face = self.face()?;
        let kern = face.tables().kern?;
        let l = face.glyph_index(left)?;
        let r = face.glyph_index(right)?;
        let scale = px / self.units_per_em;
        for subtable in kern.subtables {
            if subtable.horizontal
                && !subtable.variable
                && let Some(val) = subtable.glyphs_kerning(l, r)
            {
                return Some(val as f32 * scale);
            }
        }
        None
    }

    fn rasterize(&self, ch: char, px: f32) -> (Metrics, Vec<u8>) {
        let Some(face) = self.face() else {
            return (Metrics::default(), Vec::new());
        };
        let gid = face.glyph_index(ch).unwrap_or(GlyphId(0));
        let metrics = self.metrics_for_gid(&face, gid, px);
        if metrics.width == 0 || metrics.height == 0 {
            return (metrics, Vec::new());
        }
        let scale = px / self.units_per_em;
        let mut sink = OutlineSink {
            ras: Rasterizer::new(metrics.width, metrics.height),
            scale,
            xmin: metrics.xmin as f32,
            ymax: (metrics.ymin + metrics.height as i32) as f32,
            start: None,
            last: point(0.0, 0.0),
        };
        face.outline_glyph(gid, &mut sink);
        let mut bitmap = vec![0u8; metrics.width * metrics.height];
        sink.ras.for_each_pixel_2d(|x, y, cov| {
            let idx = y as usize * metrics.width + x as usize;
            if let Some(slot) = bitmap.get_mut(idx) {
                *slot = (cov.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        });
        (metrics, bitmap)
    }
}

pub const SLOT_PRIMARY: usize = 0;
pub const SLOT_PRIMARY_BOLD: usize = 1;
pub const SLOT_LATIN: usize = 2;
pub const SLOT_LATIN_BOLD: usize = 3;
pub const SLOT_LATIN_ITALIC: usize = 4;
pub const SLOT_LATIN_BOLD_ITALIC: usize = 5;
pub const SLOT_MONO: usize = 6;
pub const SLOT_FALLBACK_BASE: usize = 7;
const DEFAULT_MAX_RASTER_CACHE: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontEntry {
    pub id: String,
    pub label: String,
    pub style_hint: String,
    pub is_local: bool,
    pub path: PathBuf,
}

/// Map a font filename stem or id to a clear display name and style hint in the chosen UI language.
pub fn friendly_font_meta_for(
    stem_or_id: &str,
    lang: crate::storage::UiLang,
) -> (String, &'static str) {
    use crate::storage::tr;
    let trimmed = stem_or_id.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("lxgwneozhisong") || lower.contains("neozhisong") {
        (
            tr(lang, "霞鹜新致宋", "LXGW NeoZhiSong").to_string(),
            tr(lang, "宋体 · 书卷衬线", "Serif · Bookish CJK"),
        )
    } else if lower.contains("lxgwwenkai") || lower.contains("wenkai") {
        (
            tr(lang, "霞鹜文楷", "LXGW WenKai").to_string(),
            tr(lang, "楷体 · 温润手写", "Kai · Warm Handwritten"),
        )
    } else if lower.contains("lxgwneoxihei") || lower.contains("neoxihei") {
        (
            tr(lang, "霞鹜新晰黑", "LXGW NeoXiHei").to_string(),
            tr(lang, "黑体 · 类苹方无衬线", "Sans · Clean CJK"),
        )
    } else if lower.contains("pingfang") {
        (
            tr(lang, "苹方", "PingFang SC").to_string(),
            tr(lang, "黑体 · 现代无衬线", "Sans · Modern CJK"),
        )
    } else if lower.contains("stsong") || lower.contains("songti") {
        (
            tr(lang, "华文宋体", "Songti SC").to_string(),
            tr(lang, "宋体 · 经典衬线", "Serif · Classic CJK"),
        )
    } else if lower.contains("myinghei")
        || lower.contains("mhei")
        || lower.contains("stheiti")
        || lower.contains("heiti")
    {
        (
            tr(lang, "华文黑体", "Heiti SC").to_string(),
            tr(lang, "黑体 · 现代无衬线", "Sans · Modern CJK"),
        )
    } else if lower.contains("hiragino") {
        (
            tr(lang, "冬青黑体", "Hiragino Sans").to_string(),
            tr(lang, "黑体 · 现代无衬线", "Sans · Crisp CJK"),
        )
    } else if lower.contains("stkaiti") || lower.contains("kaiti") {
        (
            tr(lang, "华文楷体", "Kaiti SC").to_string(),
            tr(lang, "楷体 · 手写楷书", "Kai · Calligraphic"),
        )
    } else if lower.contains("styuan") || lower.contains("yuan") {
        (
            tr(lang, "华文圆体", "Yuanti SC").to_string(),
            tr(lang, "圆体 · 柔和圆角", "Rounded · Soft CJK"),
        )
    } else if lower.contains("sourcehansans")
        || lower.contains("notosanscjk")
        || lower.contains("notosanssc")
    {
        (
            tr(lang, "思源黑体", "Noto Sans CJK").to_string(),
            tr(lang, "黑体 · 现代无衬线", "Sans · Modern CJK"),
        )
    } else if lower.contains("sourcehanserif")
        || lower.contains("notoserifcjk")
        || lower.contains("notoserifsc")
    {
        (
            tr(lang, "思源宋体", "Noto Serif CJK").to_string(),
            tr(lang, "宋体 · 经典衬线", "Serif · Classic CJK"),
        )
    } else if lower.contains("fangsong") || lower.contains("stfangsong") {
        (
            tr(lang, "仿宋", "FangSong").to_string(),
            tr(lang, "仿宋 · 古籍书卷", "FangSong · Editorial"),
        )
    } else if lower.contains("bookerly") {
        (
            tr(lang, "Bookerly（英文衬线）", "Bookerly").to_string(),
            tr(lang, "英文衬线 · 亚马逊内置", "Serif · Amazon Built-in"),
        )
    } else if lower.contains("caecilia") {
        (
            tr(lang, "Caecilia（经典衬线）", "Caecilia").to_string(),
            tr(lang, "英文衬线 · 经典书体", "Serif · Classic Book"),
        )
    } else if lower.contains("ember") {
        (
            tr(lang, "Amazon Ember（英文黑体）", "Amazon Ember").to_string(),
            tr(lang, "英文无衬线 · 亚马逊内置", "Sans · Amazon Built-in"),
        )
    } else if lower.contains("baskerville") {
        (
            tr(lang, "Baskerville（英文衬线）", "Baskerville").to_string(),
            tr(lang, "英文衬线 · 古典书体", "Serif · Transitional"),
        )
    } else if lower.contains("palatino") {
        (
            tr(lang, "Palatino（英文衬线）", "Palatino").to_string(),
            tr(lang, "英文衬线 · 文艺衬线", "Serif · Literary"),
        )
    } else if lower.contains("futura") {
        (
            tr(lang, "Futura（英文几何黑）", "Futura").to_string(),
            tr(lang, "英文无衬线 · 几何体", "Sans · Geometric"),
        )
    } else if lower.contains("helvetica") {
        (
            tr(lang, "Helvetica（英文黑体）", "Helvetica").to_string(),
            tr(lang, "英文无衬线 · 经典体", "Sans · Classic"),
        )
    } else if lower.contains("opendyslexic") {
        (
            "OpenDyslexic".to_string(),
            tr(lang, "易读体 · 辅助阅读", "Accessible · Dyslexia-friendly"),
        )
    } else if lower.contains("code2000") {
        (
            tr(lang, "Code2000（全字库）", "Code2000").to_string(),
            tr(lang, "全字符 · Unicode 兼容", "Fallback · Broad Unicode"),
        )
    } else if lower.contains("dejavu") {
        (
            tr(lang, "DejaVu Sans（英文黑体）", "DejaVu Sans").to_string(),
            tr(lang, "英文无衬线 · 系统内置", "Sans · System Built-in"),
        )
    } else if lower.contains("arial") {
        (
            tr(lang, "Arial Unicode（全字库）", "Arial Unicode").to_string(),
            tr(lang, "全字符 · Unicode 兼容", "Fallback · Broad Unicode"),
        )
    } else {
        (trimmed.to_string(), tr(lang, "自定义字体", "Custom Font"))
    }
}

/// Map a font filename stem or id to a clear Chinese display name and style hint.
pub fn friendly_font_meta(stem_or_id: &str) -> (String, &'static str) {
    friendly_font_meta_for(stem_or_id, crate::storage::UiLang::Zh)
}

#[derive(Debug, Clone, Copy)]
pub struct GlyphMeasure {
    pub font_slot: usize,
    pub effective_px: f32,
    pub metrics: Metrics,
    pub kern: f32,
    pub needs_faux_bold: bool,
    pub needs_faux_italic: bool,
}

pub struct RasterizedGlyph {
    pub metrics: Metrics,
    pub bitmap: Vec<u8>,
}

struct LazyFont {
    path: PathBuf,
    prefer_bold: bool,
    prefer_italic: bool,
    loaded: Option<Option<OwnedFont>>,
}

impl LazyFont {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            prefer_bold: false,
            prefer_italic: false,
            loaded: None,
        }
    }

    fn with_style(path: PathBuf, prefer_bold: bool, prefer_italic: bool) -> Self {
        Self {
            path,
            prefer_bold,
            prefer_italic,
            loaded: None,
        }
    }

    fn get(&mut self) -> Option<&OwnedFont> {
        if self.loaded.is_none() {
            let parsed =
                load_font_styled_from_path(&self.path, 0, self.prefer_bold, self.prefer_italic)
                    .ok()
                    .map(|(f, _)| f);
            self.loaded = Some(parsed);
        }
        self.loaded.as_ref().and_then(|opt| opt.as_ref())
    }
}

pub struct FontFace {
    primary: OwnedFont,
    primary_bold: Option<LazyFont>,
    latin_font: Option<OwnedFont>,
    latin_bold: Option<LazyFont>,
    latin_italic: Option<LazyFont>,
    latin_bold_italic: Option<LazyFont>,
    latin_scale: f32,
    mono_font: Option<LazyFont>,
    fallbacks: Vec<LazyFont>,
    cache: HashMap<(usize, char, u16), RasterizedGlyph>,
    cache_order: VecDeque<(usize, char, u16)>,
    max_cache_entries: usize,
    source_name: String,
    display_label: String,
}

fn is_hangul_char(ch: char) -> bool {
    ('\u{AC00}'..='\u{D7AF}').contains(&ch) || ('\u{3130}'..='\u{318F}').contains(&ch)
}

impl FontFace {
    pub fn from_file(path: &Path, collection_index: u32) -> io::Result<Self> {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("自定义字体");
        let (fallback_label, _) = friendly_font_meta(stem);
        Self::from_file_with_label(path, collection_index, fallback_label)
    }

    pub fn from_file_with_label(
        path: &Path,
        collection_index: u32,
        display_label: impl Into<String>,
    ) -> io::Result<Self> {
        let (primary, source_name) =
            load_font_styled_from_path(path, collection_index, false, false)?;
        let display_label = display_label.into();

        // Lazy-load native bold face from the same TTC if it exists.
        let primary_bold = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ttc"))
            .then(|| LazyFont::with_style(path.to_path_buf(), true, false));

        let (latin_font, latin_path, latin_scale) = pair_latin_font(&display_label, &source_name);
        let (latin_bold, latin_italic, latin_bold_italic) = if let Some(lp) = latin_path {
            let is_ttc = lp
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ttc"));
            if is_ttc {
                (
                    Some(LazyFont::with_style(lp.clone(), true, false)),
                    Some(LazyFont::with_style(lp.clone(), false, true)),
                    Some(LazyFont::with_style(lp, true, true)),
                )
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };

        let mono_font = default_mono_font_path().map(LazyFont::new);
        let fallbacks = default_fallback_paths(&source_name);

        Ok(Self {
            primary,
            primary_bold,
            latin_font,
            latin_bold,
            latin_italic,
            latin_bold_italic,
            latin_scale,
            mono_font,
            fallbacks,
            cache: HashMap::new(),
            cache_order: VecDeque::new(),
            max_cache_entries: DEFAULT_MAX_RASTER_CACHE,
            source_name,
            display_label,
        })
    }

    /// Resolve a font alias (e.g. `pingfang`, `songti`, `kaiti`, `heiti`, `苹方`, `宋体`)
    /// or direct file path.
    pub fn load_by_spec(spec: &str) -> io::Result<Self> {
        let trimmed = spec.trim();
        let lower = trimmed.to_ascii_lowercase();
        let normalized_ids: &[&str] = match lower.as_str() {
            "pingfang" | "pf" | "pingfang-sc" | "苹方" => &["pingfang", "lxgwneoxihei"],
            "songti" | "song" | "宋体" => &["songti", "lxgwneozhisong", "stsong"],
            "kaiti" | "kai" | "楷体" => &["kaiti", "lxgwwenkai", "stkaiti"],
            "heiti" | "hiragino" | "冬青黑体" | "黑体" => {
                &["heiti", "lxgwneoxihei", "stheiti", "myinghei"]
            }
            _ => &[],
        };

        let entries = discover_available_fonts();
        for target_id in normalized_ids {
            if let Some(entry) = entries.iter().find(|e| e.id == *target_id) {
                return Self::from_file_with_label(&entry.path, 0, entry.label.clone());
            }
        }
        if let Some(entry) = entries
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(trimmed) || e.label == trimmed)
        {
            return Self::from_file_with_label(&entry.path, 0, entry.label.clone());
        }

        let path = Path::new(trimmed);
        if path.is_file() {
            return Self::from_file(path, 0);
        }

        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Font '{trimmed}' not found (use --list-fonts to inspect available fonts)."),
        ))
    }

    pub fn load_default() -> io::Result<Self> {
        if let Ok(env_spec) = env::var("FOLIO_FONT")
            && !env_spec.trim().is_empty()
            && let Ok(face) = Self::load_by_spec(&env_spec)
        {
            return Ok(face);
        }

        let entries = discover_available_fonts();
        for entry in entries {
            if let Ok(face) = Self::from_file_with_label(&entry.path, 0, entry.label.clone()) {
                return Ok(face);
            }
        }

        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No usable font found. Set FOLIO_FONT or pass --font <path>.",
        ))
    }

    pub fn source_name(&self) -> &str {
        &self.source_name
    }

    pub fn display_label(&self) -> &str {
        &self.display_label
    }

    #[cfg(test)]
    pub fn has_paired_latin(&self) -> bool {
        self.latin_font.is_some()
    }

    pub fn resolve_glyph(
        &mut self,
        ch: char,
        px: f32,
        prev: Option<(usize, char)>,
    ) -> GlyphMeasure {
        self.resolve_styled_glyph(ch, px, InlineStyle::default(), prev)
    }

    /// Select the best font slot honoring inline styles (bold, italic, monospace),
    /// paired optical Latin serif, Hangul routing, lazy fallbacks, and pairwise kerning.
    pub fn resolve_styled_glyph(
        &mut self,
        ch: char,
        px: f32,
        style: InlineStyle,
        prev: Option<(usize, char)>,
    ) -> GlyphMeasure {
        // 0. Monospace font for inline `<code>` and `<pre>` blocks.
        if style.code
            && let Some(mono_lazy) = &mut self.mono_font
            && let Some(mono) = mono_lazy.get()
            && mono.lookup_glyph_index(ch) != 0
        {
            let eff_px = px * 0.94;
            let metrics = mono.metrics(ch, eff_px);
            return GlyphMeasure {
                font_slot: SLOT_MONO,
                effective_px: eff_px,
                metrics,
                kern: 0.0,
                needs_faux_bold: style.bold,
                needs_faux_italic: style.italic,
            };
        }

        // 1. Optical Latin serif pairing with native Bold/Italic/BoldItalic faces.
        if is_latin_pair_char(ch) && self.latin_font.is_some() {
            let eff_px = px * self.latin_scale;
            if style.bold
                && style.italic
                && let Some(lazy) = &mut self.latin_bold_italic
                && let Some(f) = lazy.get()
                && f.lookup_glyph_index(ch) != 0
            {
                let metrics = f.metrics(ch, eff_px);
                let kern = prev
                    .filter(|(s, _)| *s == SLOT_LATIN_BOLD_ITALIC)
                    .and_then(|(_, pc)| f.horizontal_kern(pc, ch, eff_px))
                    .unwrap_or(0.0);
                return GlyphMeasure {
                    font_slot: SLOT_LATIN_BOLD_ITALIC,
                    effective_px: eff_px,
                    metrics,
                    kern,
                    needs_faux_bold: false,
                    needs_faux_italic: false,
                };
            }
            if style.bold
                && let Some(lazy) = &mut self.latin_bold
                && let Some(f) = lazy.get()
                && f.lookup_glyph_index(ch) != 0
            {
                let metrics = f.metrics(ch, eff_px);
                let kern = prev
                    .filter(|(s, _)| *s == SLOT_LATIN_BOLD)
                    .and_then(|(_, pc)| f.horizontal_kern(pc, ch, eff_px))
                    .unwrap_or(0.0);
                return GlyphMeasure {
                    font_slot: SLOT_LATIN_BOLD,
                    effective_px: eff_px,
                    metrics,
                    kern,
                    needs_faux_bold: false,
                    needs_faux_italic: style.italic,
                };
            }
            if style.italic
                && let Some(lazy) = &mut self.latin_italic
                && let Some(f) = lazy.get()
                && f.lookup_glyph_index(ch) != 0
            {
                let metrics = f.metrics(ch, eff_px);
                let kern = prev
                    .filter(|(s, _)| *s == SLOT_LATIN_ITALIC)
                    .and_then(|(_, pc)| f.horizontal_kern(pc, ch, eff_px))
                    .unwrap_or(0.0);
                return GlyphMeasure {
                    font_slot: SLOT_LATIN_ITALIC,
                    effective_px: eff_px,
                    metrics,
                    kern,
                    needs_faux_bold: style.bold,
                    needs_faux_italic: false,
                };
            }
            if let Some(latin) = &self.latin_font
                && latin.lookup_glyph_index(ch) != 0
            {
                let metrics = latin.metrics(ch, eff_px);
                let kern = prev
                    .filter(|(s, _)| *s == SLOT_LATIN)
                    .and_then(|(_, pc)| latin.horizontal_kern(pc, ch, eff_px))
                    .unwrap_or(0.0);
                return GlyphMeasure {
                    font_slot: SLOT_LATIN,
                    effective_px: eff_px,
                    metrics,
                    kern,
                    needs_faux_bold: style.bold,
                    needs_faux_italic: style.italic,
                };
            }
        }

        // 2. Primary CJK font (try native Bold face when style.bold is set; skip Hangul).
        if !is_hangul_char(ch) {
            if style.bold
                && let Some(bold_lazy) = &mut self.primary_bold
                && let Some(bold_font) = bold_lazy.get()
                && bold_font.lookup_glyph_index(ch) != 0
            {
                let metrics = bold_font.metrics(ch, px);
                let kern = prev
                    .filter(|(s, _)| *s == SLOT_PRIMARY_BOLD)
                    .and_then(|(_, pc)| bold_font.horizontal_kern(pc, ch, px))
                    .unwrap_or(0.0);
                return GlyphMeasure {
                    font_slot: SLOT_PRIMARY_BOLD,
                    effective_px: px,
                    metrics,
                    kern,
                    needs_faux_bold: false,
                    needs_faux_italic: style.italic,
                };
            }

            if self.primary.lookup_glyph_index(ch) != 0 {
                let metrics = self.primary.metrics(ch, px);
                let kern = prev
                    .filter(|(s, _)| *s == SLOT_PRIMARY)
                    .and_then(|(_, pc)| self.primary.horizontal_kern(pc, ch, px))
                    .unwrap_or(0.0);
                return GlyphMeasure {
                    font_slot: SLOT_PRIMARY,
                    effective_px: px,
                    metrics,
                    kern,
                    needs_faux_bold: style.bold,
                    needs_faux_italic: style.italic,
                };
            }
        }

        // 3. Lazy multilingual fallback chain (Hangul, Kana, Cyrillic, Greek, symbols).
        for (idx, lazy) in self.fallbacks.iter_mut().enumerate() {
            if let Some(fb) = lazy.get()
                && fb.lookup_glyph_index(ch) != 0
            {
                let slot = SLOT_FALLBACK_BASE + idx;
                let metrics = fb.metrics(ch, px);
                let kern = prev
                    .filter(|(prev_slot, _)| *prev_slot == slot)
                    .and_then(|(_, prev_ch)| fb.horizontal_kern(prev_ch, ch, px))
                    .unwrap_or(0.0);
                return GlyphMeasure {
                    font_slot: slot,
                    effective_px: px,
                    metrics,
                    kern,
                    needs_faux_bold: style.bold,
                    needs_faux_italic: style.italic,
                };
            }
        }

        // 4. Last resort: primary `.notdef`.
        GlyphMeasure {
            font_slot: SLOT_PRIMARY,
            effective_px: px,
            metrics: self.primary.metrics(ch, px),
            kern: 0.0,
            needs_faux_bold: style.bold,
            needs_faux_italic: style.italic,
        }
    }

    pub fn rasterize_slot_cached(
        &mut self,
        slot: usize,
        ch: char,
        effective_px: f32,
    ) -> &RasterizedGlyph {
        let key = (
            slot,
            ch,
            (effective_px * 10.0).round().clamp(1.0, u16::MAX as f32) as u16,
        );
        if !self.cache.contains_key(&key) {
            let limit = self.max_cache_entries.max(1);
            while self.cache.len() >= limit {
                let Some(oldest) = self.cache_order.pop_front() else {
                    break;
                };
                self.cache.remove(&oldest);
            }
            let font = match slot {
                SLOT_PRIMARY => &self.primary,
                SLOT_PRIMARY_BOLD => self
                    .primary_bold
                    .as_mut()
                    .and_then(|l| l.get())
                    .unwrap_or(&self.primary),
                SLOT_LATIN => self.latin_font.as_ref().unwrap_or(&self.primary),
                SLOT_LATIN_BOLD => self
                    .latin_bold
                    .as_mut()
                    .and_then(|l| l.get())
                    .or(self.latin_font.as_ref())
                    .unwrap_or(&self.primary),
                SLOT_LATIN_ITALIC => self
                    .latin_italic
                    .as_mut()
                    .and_then(|l| l.get())
                    .or(self.latin_font.as_ref())
                    .unwrap_or(&self.primary),
                SLOT_LATIN_BOLD_ITALIC => self
                    .latin_bold_italic
                    .as_mut()
                    .and_then(|l| l.get())
                    .or(self.latin_font.as_ref())
                    .unwrap_or(&self.primary),
                SLOT_MONO => self
                    .mono_font
                    .as_mut()
                    .and_then(|l| l.get())
                    .unwrap_or(&self.primary),
                s if s >= SLOT_FALLBACK_BASE => self
                    .fallbacks
                    .get_mut(s - SLOT_FALLBACK_BASE)
                    .and_then(|lazy| lazy.get())
                    .unwrap_or(&self.primary),
                _ => &self.primary,
            };
            let (metrics, bitmap) = font.rasterize(ch, effective_px);
            self.cache.insert(key, RasterizedGlyph { metrics, bitmap });
            self.cache_order.push_back(key);
        }
        &self.cache[&key]
    }

    #[allow(dead_code)]
    pub fn raster_cache_len(&self) -> usize {
        self.cache.len()
    }

    #[allow(dead_code)]
    pub fn clear_raster_cache(&mut self) {
        self.cache.clear();
        self.cache_order.clear();
    }

    #[cfg(test)]
    pub fn set_max_cache_entries(&mut self, limit: usize) {
        self.max_cache_entries = limit.max(1);
    }

    #[cfg(test)]
    pub fn glyph_index_in_slot(&mut self, slot: usize, ch: char) -> u16 {
        match slot {
            SLOT_PRIMARY => self.primary.lookup_glyph_index(ch),
            SLOT_PRIMARY_BOLD => self
                .primary_bold
                .as_mut()
                .and_then(|l| l.get())
                .map(|f| f.lookup_glyph_index(ch))
                .unwrap_or(0),
            SLOT_LATIN => self
                .latin_font
                .as_ref()
                .map(|f| f.lookup_glyph_index(ch))
                .unwrap_or(0),
            SLOT_LATIN_BOLD => self
                .latin_bold
                .as_mut()
                .and_then(|l| l.get())
                .map(|f| f.lookup_glyph_index(ch))
                .unwrap_or(0),
            SLOT_LATIN_ITALIC => self
                .latin_italic
                .as_mut()
                .and_then(|l| l.get())
                .map(|f| f.lookup_glyph_index(ch))
                .unwrap_or(0),
            SLOT_LATIN_BOLD_ITALIC => self
                .latin_bold_italic
                .as_mut()
                .and_then(|l| l.get())
                .map(|f| f.lookup_glyph_index(ch))
                .unwrap_or(0),
            SLOT_MONO => self
                .mono_font
                .as_mut()
                .and_then(|l| l.get())
                .map(|f| f.lookup_glyph_index(ch))
                .unwrap_or(0),
            s if s >= SLOT_FALLBACK_BASE => self
                .fallbacks
                .get_mut(s - SLOT_FALLBACK_BASE)
                .and_then(|lazy| lazy.get())
                .map(|f| f.lookup_glyph_index(ch))
                .unwrap_or(0),
            _ => 0,
        }
    }
}

fn is_latin_pair_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || ('\u{00C0}'..='\u{024F}').contains(&ch)
        || matches!(
            ch,
            '.' | ','
                | ':'
                | ';'
                | '!'
                | '?'
                | '-'
                | '\''
                | '"'
                | '('
                | ')'
                | '/'
                | '%'
                | '+'
                | '='
                | '&'
                | '@'
                | '#'
                | '_'
                | '['
                | ']'
                | '{'
                | '}'
        )
}

fn is_cjk_serif_primary(display_label: &str, source_name: &str) -> bool {
    let label_l = display_label.to_ascii_lowercase();
    let src_l = source_name.to_ascii_lowercase();
    if label_l.contains("苹方")
        || label_l.contains("黑")
        || src_l.contains("pingfang")
        || src_l.contains("hiragino")
        || src_l.contains("heiti")
        || src_l.contains("sans")
    {
        return false;
    }
    display_label.contains("宋")
        || display_label.contains("楷")
        || display_label.contains("仿宋")
        || src_l.contains("song")
        || src_l.contains("kai")
        || src_l.contains("serif")
        || src_l.contains("wenkai")
        || src_l.contains("ming")
}

fn pair_latin_font(
    display_label: &str,
    source_name: &str,
) -> (Option<OwnedFont>, Option<PathBuf>, f32) {
    if !is_cjk_serif_primary(display_label, source_name) {
        return (None, None, 1.0);
    }

    #[cfg(target_os = "macos")]
    let candidates = [
        find_macos_font("Palatino.ttc"),
        find_macos_font("Iowan Old Style.ttc"),
        find_macos_font("Times.ttc"),
    ];

    #[cfg(target_os = "linux")]
    let candidates = [
        PathBuf::from("/usr/java/lib/fonts/Bookerly-Regular.ttf")
            .is_file()
            .then(|| PathBuf::from("/usr/java/lib/fonts/Bookerly-Regular.ttf")),
        PathBuf::from("/usr/java/lib/fonts/Caecilia_LT_65_Medium.ttf")
            .is_file()
            .then(|| PathBuf::from("/usr/java/lib/fonts/Caecilia_LT_65_Medium.ttf")),
    ];

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let candidates: [Option<PathBuf>; 0] = [];

    for path in candidates.into_iter().flatten() {
        if let Ok((font, _)) = load_font_styled_from_path(&path, 0, false, false) {
            return (Some(font), Some(path), 0.96);
        }
    }
    (None, None, 1.0)
}

fn default_mono_font_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        find_macos_font("Menlo.ttc").or_else(|| find_macos_font("Courier.ttc"))
    }
    #[cfg(target_os = "linux")]
    {
        let p = PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf");
        if p.is_file() {
            return Some(p);
        }
        None
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

fn is_local_fallback_font_name(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = stem.to_ascii_lowercase();
    [
        "fallback",
        "korean",
        "hangul",
        "batang",
        "myeongjo",
        "nanum",
        "gowun",
        "gothic",
        "notoserifkr",
        "notosanskr",
        "pretendard",
        "maruburi",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn collect_local_fallback_fonts(dirs: &[&Path], primary_source: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut push_unique = |path: PathBuf| {
        if path.is_file()
            && !primary_source.starts_with(&path.display().to_string())
            && !found.iter().any(|existing: &PathBuf| existing == &path)
        {
            found.push(path);
        }
    };

    for dir in dirs {
        let fb_dir = dir.join("fallback");
        if let Ok(rd) = fs::read_dir(&fb_dir) {
            let mut sub: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| is_font_file(p))
                .collect();
            sub.sort();
            for p in sub {
                push_unique(p);
            }
        }
        if let Ok(rd) = fs::read_dir(dir) {
            let mut top: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| is_font_file(p) && is_local_fallback_font_name(p))
                .collect();
            top.sort();
            for p in top {
                push_unique(p);
            }
        }
    }
    found
}

fn primary_font_filename(primary_source: &str) -> Option<String> {
    let base = primary_source
        .split(" [#")
        .next()
        .unwrap_or(primary_source)
        .trim();
    Path::new(base)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
}

fn collect_sibling_local_fonts(dirs: &[&Path], primary_source: &str) -> Vec<PathBuf> {
    let primary_name = primary_font_filename(primary_source);
    let mut found = Vec::new();
    let mut seen_names = Vec::<String>::new();

    for dir in dirs {
        let Ok(rd) = fs::read_dir(dir) else {
            continue;
        };
        let mut top: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| is_font_file(p) && !is_local_fallback_font_name(p))
            .collect();
        top.sort_by_key(|p| {
            let is_wenkai = p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().contains("wenkai"));
            (!is_wenkai, p.clone())
        });
        for p in top {
            if primary_source.starts_with(&p.display().to_string()) {
                continue;
            }
            let Some(name_lower) = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase())
            else {
                continue;
            };
            if primary_name.as_deref() == Some(name_lower.as_str()) {
                continue;
            }
            if seen_names.iter().any(|n| n == &name_lower) {
                continue;
            }
            seen_names.push(name_lower);
            found.push(p);
        }
    }
    found
}

fn default_fallback_paths(primary_source: &str) -> Vec<LazyFont> {
    let primary_name = primary_font_filename(primary_source);
    let mut paths: Vec<LazyFont> = Vec::new();
    let push_if_new = |list: &mut Vec<LazyFont>, opt: Option<PathBuf>| {
        if let Some(p) = opt
            && !primary_source.starts_with(&p.display().to_string())
        {
            let name_lower = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase());
            if let Some(ref nl) = name_lower
                && primary_name.as_deref() == Some(nl.as_str())
            {
                return;
            }
            let already = list.iter().any(|existing| {
                existing.path == p
                    || (name_lower.is_some()
                        && existing
                            .path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(|s| s.to_ascii_lowercase())
                            == name_lower)
            });
            if !already {
                list.push(LazyFont::new(p));
            }
        }
    };

    let local_dirs = [
        Path::new("folio/fonts"),
        Path::new("/mnt/us/extensions/folio/folio/fonts"),
        Path::new("/mnt/us/fonts"),
        Path::new("/mnt/us/documents/folio/fonts"),
    ];
    for p in collect_local_fallback_fonts(&local_dirs, primary_source) {
        push_if_new(&mut paths, Some(p));
    }
    for p in collect_sibling_local_fonts(&local_dirs, primary_source) {
        push_if_new(&mut paths, Some(p));
    }

    #[cfg(target_os = "macos")]
    {
        push_if_new(&mut paths, find_macos_font("AppleSDGothicNeo.ttc"));
        push_if_new(&mut paths, find_macos_font("Hiragino Sans GB.ttc"));
        push_if_new(&mut paths, find_macos_font("HelveticaNeue.ttc"));
        push_if_new(&mut paths, find_macos_font("Arial Unicode.ttf"));
    }

    #[cfg(target_os = "linux")]
    {
        let linux_fallbacks = [
            "/usr/java/lib/fonts/Code2000.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/java/lib/fonts/Symbol.ttf",
            "/usr/java/lib/fonts/STSongMedium.ttf",
            "/usr/java/lib/fonts/MYingHei_18030_C-Medium.ttf",
            "/usr/java/lib/fonts/STHeitiMedium.ttf",
            "/usr/java/lib/fonts/Bookerly-Regular.ttf",
        ];
        for raw in linux_fallbacks {
            let p = PathBuf::from(raw);
            if p.is_file() {
                push_if_new(&mut paths, Some(p));
            }
        }
    }

    let _ = &push_if_new;
    paths
}

fn load_font_styled_from_path(
    path: &Path,
    collection_index: u32,
    prefer_bold: bool,
    prefer_italic: bool,
) -> io::Result<(OwnedFont, String)> {
    let bytes = fs::read(path)?;
    let is_ttc = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ttc"));
    let (chosen_idx, chosen_name) = if is_ttc && collection_index == 0 {
        select_ttc_face(&bytes, prefer_bold, prefer_italic)
    } else {
        (collection_index, None)
    };
    let font = OwnedFont::from_bytes(bytes, chosen_idx).map_err(|e| {
        io::Error::new(io::ErrorKind::InvalidData, format!("font parse error: {e}"))
    })?;
    let source_name = if is_ttc {
        match chosen_name {
            Some(n) => format!("{} [#{chosen_idx}: {n}]", path.display()),
            None => format!("{} [#{chosen_idx}]", path.display()),
        }
    } else {
        path.display().to_string()
    };
    Ok((font, source_name))
}

/// Discover bundled, user-installed, and system CJK fonts for the current platform.
pub fn discover_available_fonts() -> Vec<FontEntry> {
    let mut entries: Vec<FontEntry> = Vec::new();
    let mut seen_paths = Vec::<PathBuf>::new();

    let mut push_unique =
        |id: String, label: String, style_hint: &str, is_local: bool, path: PathBuf| {
            if !path.is_file() || seen_paths.iter().any(|p| p == &path) {
                return;
            }
            if !is_local && entries.iter().any(|e| !e.is_local && e.label == label) {
                return;
            }
            seen_paths.push(path.clone());
            entries.push(FontEntry {
                id,
                label,
                style_hint: style_hint.to_string(),
                is_local,
                path,
            });
        };

    for dir_name in [
        "folio/fonts",
        "/mnt/us/fonts",
        "/mnt/us/documents/folio/fonts",
        "/mnt/us/extensions/folio/folio/fonts",
    ] {
        let dir = Path::new(dir_name);
        if let Ok(read_dir) = fs::read_dir(dir) {
            let mut local: Vec<PathBuf> = read_dir
                .flatten()
                .map(|e| e.path())
                .filter(|p| is_font_file(p) && !is_local_fallback_font_name(p))
                .collect();
            local.sort();
            for path in local {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("custom");
                let id = stem.to_ascii_lowercase();
                let (label, hint) = friendly_font_meta(stem);
                push_unique(id, label, hint, true, path);
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(p) = find_macos_font("Songti.ttc") {
            push_unique(
                "songti".to_string(),
                "宋体".to_string(),
                "宋体 · 系统内置",
                false,
                p,
            );
        }
        if let Some(p) = find_macos_font("PingFang.ttc") {
            push_unique(
                "pingfang".to_string(),
                "苹方".to_string(),
                "黑体 · 系统内置",
                false,
                p,
            );
        }
        if let Some(p) = find_macos_font("Kaiti.ttc") {
            push_unique(
                "kaiti".to_string(),
                "楷体".to_string(),
                "楷体 · 系统内置",
                false,
                p,
            );
        }
        if let Some(p) = find_macos_font("Hiragino Sans GB.ttc") {
            push_unique(
                "heiti".to_string(),
                "冬青黑体".to_string(),
                "黑体 · 系统内置",
                false,
                p,
            );
        }
        if let Some(p) = find_macos_font("STHeiti Light.ttc") {
            push_unique(
                "stheiti".to_string(),
                "华文黑体".to_string(),
                "黑体 · 系统内置",
                false,
                p,
            );
        }
        if let Some(p) = find_macos_font("Arial Unicode.ttf") {
            push_unique(
                "arial-unicode".to_string(),
                "Arial Unicode（全字库）".to_string(),
                "全字符 · Unicode 兼容",
                false,
                p,
            );
        }
    }

    #[cfg(target_os = "linux")]
    {
        for (id, label, hint, path) in [
            (
                "stsong",
                "华文宋体",
                "宋体 · 系统内置",
                "/usr/java/lib/fonts/STSongMedium.ttf",
            ),
            (
                "myinghei",
                "华文黑体",
                "黑体 · 系统内置",
                "/usr/java/lib/fonts/MYingHei_18030_C-Medium.ttf",
            ),
            (
                "stheiti",
                "华文黑体",
                "黑体 · 系统内置",
                "/usr/java/lib/fonts/STHeitiMedium.ttf",
            ),
            (
                "stkaiti",
                "华文楷体",
                "楷体 · 系统内置",
                "/usr/java/lib/fonts/STKaitiMedium.ttf",
            ),
            (
                "styuan",
                "华文圆体",
                "圆体 · 系统内置",
                "/usr/java/lib/fonts/STYuanMedium.ttf",
            ),
            (
                "bookerly",
                "Bookerly（英文衬线）",
                "英文衬线 · 亚马逊内置",
                "/usr/java/lib/fonts/Bookerly-Regular.ttf",
            ),
            (
                "caecilia",
                "Caecilia（经典衬线）",
                "英文衬线 · 经典书体",
                "/usr/java/lib/fonts/Caecilia_LT_65_Medium.ttf",
            ),
            (
                "ember",
                "Amazon Ember（英文黑体）",
                "英文无衬线 · 亚马逊内置",
                "/usr/java/lib/fonts/Amazon-Ember-Regular.ttf",
            ),
            (
                "baskerville",
                "Baskerville（英文衬线）",
                "英文衬线 · 古典书体",
                "/usr/java/lib/fonts/Baskerville-Regular.ttf",
            ),
            (
                "palatino",
                "Palatino（英文衬线）",
                "英文衬线 · 文艺衬线",
                "/usr/java/lib/fonts/Palatino-Regular.ttf",
            ),
            (
                "futura",
                "Futura（英文几何黑）",
                "英文无衬线 · 几何体",
                "/usr/java/lib/fonts/Futura-Medium.ttf",
            ),
            (
                "code2000",
                "Code2000（全字库）",
                "全字符 · Unicode 兼容",
                "/usr/java/lib/fonts/Code2000.ttf",
            ),
            (
                "dejavu",
                "DejaVu Sans（英文黑体）",
                "英文无衬线 · 系统内置",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            ),
        ] {
            push_unique(
                id.to_string(),
                label.to_string(),
                hint,
                false,
                PathBuf::from(path),
            );
        }
        if let Ok(read_dir) = fs::read_dir("/usr/java/lib/fonts") {
            let mut extra: Vec<PathBuf> = read_dir
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    is_font_file(p)
                        && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                            let l = n.to_ascii_lowercase();
                            let wanted = l.contains("song")
                                || l.contains("hei")
                                || l.contains("kai")
                                || l.contains("yuan")
                                || l.contains("cjk")
                                || l.contains("noto")
                                || l.contains("han")
                                || l.contains("ming")
                                || l.contains("fang")
                                || l.contains("bookerly")
                                || l.contains("caecilia")
                                || l.contains("ember");
                            let excluded = l.contains("bold")
                                || l.contains("italic")
                                || l.contains("oblique")
                                || l.contains("condensed")
                                || l.contains("mono")
                                || l.contains("symbol")
                                || l.contains("math");
                            wanted && !excluded
                        })
                })
                .collect();
            extra.sort();
            for path in extra {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("system");
                let (label, hint) = friendly_font_meta(stem);
                push_unique(stem.to_ascii_lowercase(), label, hint, false, path);
            }
        }
    }

    entries
}

fn is_font_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("ttf")
                    || ext.eq_ignore_ascii_case("otf")
                    || ext.eq_ignore_ascii_case("ttc")
            })
}

#[cfg(target_os = "macos")]
fn find_macos_font(filename: &str) -> Option<PathBuf> {
    for dir in [
        "/System/Library/Fonts",
        "/System/Library/Fonts/Supplemental",
    ] {
        let candidate = Path::new(dir).join(filename);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    let assets_root = Path::new("/System/Library/AssetsV2");
    let mut asset_groups: Vec<PathBuf> = fs::read_dir(assets_root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("com_apple_MobileAsset_Font"))
        })
        .collect();
    asset_groups.sort();
    asset_groups.reverse();

    for group in asset_groups {
        let Ok(children) = fs::read_dir(&group) else {
            continue;
        };
        for child in children.flatten() {
            let candidate = child.path().join("AssetData").join(filename);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

fn select_ttc_face(bytes: &[u8], prefer_bold: bool, prefer_italic: bool) -> (u32, Option<String>) {
    let count = ttf_parser::fonts_in_collection(bytes).unwrap_or(1);
    let mut best: Option<(i32, u32, Option<String>)> = None;
    for idx in 0..count {
        let Ok(face) = ttf_parser::Face::parse(bytes, idx) else {
            continue;
        };
        let name = face
            .names()
            .into_iter()
            .find(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME && n.is_unicode())
            .and_then(|n| n.to_string())
            .or_else(|| {
                face.names()
                    .into_iter()
                    .find(|n| n.name_id == ttf_parser::name_id::FULL_NAME && n.is_unicode())
                    .and_then(|n| n.to_string())
            });
        let score =
            score_face_name_styled(name.as_deref().unwrap_or(""), prefer_bold, prefer_italic);
        if best
            .as_ref()
            .is_none_or(|(best_score, _, _)| score > *best_score)
        {
            best = Some((score, idx, name));
        }
    }
    best.map(|(_, idx, name)| (idx, name)).unwrap_or((0, None))
}

fn score_face_name_styled(name: &str, prefer_bold: bool, prefer_italic: bool) -> i32 {
    let lower = name.to_ascii_lowercase();
    let mut score = 0;

    let is_sc = lower.contains("pingfangsc")
        || lower.contains("-sc")
        || lower.contains(" sc")
        || lower.contains("hans")
        || lower.contains("gb");
    let is_other_region = lower.contains("pingfangtc")
        || lower.contains("pingfanghk")
        || lower.contains("pingfangmo")
        || lower.contains("-tc")
        || lower.contains("-hk")
        || lower.contains("-mo")
        || lower.contains(" tc")
        || lower.contains(" hk")
        || lower.contains(" mo")
        || lower.contains("hant");

    if is_sc {
        score += 45;
    }
    if is_other_region {
        score -= 20;
    }

    let is_bold = lower.contains("bold") || lower.contains("semibold") || lower.contains("demi");
    let is_black =
        lower.contains("black") || lower.contains("heavy") || lower.contains("extrabold");
    let is_italic = lower.contains("italic") || lower.contains("oblique");
    let is_regular = lower.contains("regular")
        || lower.contains("roman")
        || lower.contains("w3")
        || lower.contains("book");

    if prefer_bold {
        if is_bold && !is_black {
            score += 50;
        } else if is_black {
            score += 10;
        } else if is_regular {
            score -= 25;
        }
    } else {
        if is_regular {
            score += 35;
        }
        if lower.contains("medium") || (lower.contains("light") && !lower.contains("ultralight")) {
            score += 5;
        }
        if lower.contains("ultralight") || lower.contains("thin") || is_bold || is_black {
            score -= 30;
        }
    }

    if prefer_italic {
        if is_italic {
            score += 50;
        } else {
            score -= 30;
        }
    } else if is_italic {
        score -= 40;
    }

    score
}

#[cfg(test)]
fn score_face_name(name: &str) -> i32 {
    score_face_name_styled(name, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_prefers_pingfang_sc_regular() {
        let regular = score_face_name("PingFangSC-Regular");
        assert!(regular > score_face_name("PingFangSC-Ultralight"));
        assert!(regular > score_face_name("PingFangSC-Thin"));
        assert!(regular > score_face_name("PingFangSC-Light"));
        assert!(regular > score_face_name("PingFangSC-Medium"));
        assert!(regular > score_face_name("PingFangSC-Semibold"));
        assert!(regular > score_face_name("PingFangTC-Regular"));
        assert!(regular > score_face_name("PingFangHK-Regular"));
        assert!(regular > score_face_name("PingFangMO-Regular"));
    }

    #[test]
    fn score_prefers_songti_sc_regular_and_roman_over_italic() {
        assert!(score_face_name("STSongti-SC-Regular") > score_face_name("STSongti-SC-Black"));
        assert!(score_face_name("STSongti-SC-Regular") > score_face_name("STSongti-TC-Regular"));
        assert!(score_face_name("Palatino-Roman") > score_face_name("Palatino-Italic"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn songti_pairs_latin_serif_and_pingfang_does_not() {
        let songti = FontFace::load_by_spec("songti").expect("Songti should exist on macOS");
        assert!(
            songti.has_paired_latin(),
            "Songti should pair a Latin serif"
        );

        let pf = FontFace::load_by_spec("pingfang").expect("PingFang should exist on macOS");
        assert!(
            !pf.has_paired_latin(),
            "PingFang should keep its own unified sans Latin"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn resolves_native_bold_italic_and_mono_slots() {
        let mut songti = FontFace::load_by_spec("songti").unwrap();
        let bold_han = songti.resolve_styled_glyph(
            '汉',
            44.0,
            InlineStyle {
                bold: true,
                ..InlineStyle::default()
            },
            None,
        );
        assert_eq!(bold_han.font_slot, SLOT_PRIMARY_BOLD);
        assert!(!bold_han.needs_faux_bold);

        let italic_a = songti.resolve_styled_glyph(
            'A',
            44.0,
            InlineStyle {
                italic: true,
                ..InlineStyle::default()
            },
            None,
        );
        assert_eq!(italic_a.font_slot, SLOT_LATIN_ITALIC);
        assert!(!italic_a.needs_faux_italic);

        let mono_f = songti.resolve_styled_glyph(
            'f',
            44.0,
            InlineStyle {
                code: true,
                ..InlineStyle::default()
            },
            None,
        );
        assert_eq!(mono_f.font_slot, SLOT_MONO);

        let mut pf = FontFace::load_by_spec("pingfang").unwrap();
        let pf_bold = pf.resolve_styled_glyph(
            '汉',
            44.0,
            InlineStyle {
                bold: true,
                ..InlineStyle::default()
            },
            None,
        );
        assert_eq!(pf_bold.font_slot, SLOT_PRIMARY_BOLD);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn resolves_multilingual_glyphs_without_tofu() {
        let samples = ['汉', 'A', 'é', 'ü', 'あ', 'ア', '한', 'α', 'Ж'];
        for spec in ["songti", "pingfang"] {
            let mut face = FontFace::load_by_spec(spec).unwrap();
            for ch in samples {
                let gm = face.resolve_glyph(ch, 44.0, None);
                let gid = face.glyph_index_in_slot(gm.font_slot, ch);
                assert_ne!(
                    gid, 0,
                    "font '{spec}' missing glyph for U+{:04X} ('{ch}')",
                    ch as u32
                );
            }
        }
    }

    #[test]
    fn raster_cache_enforces_upper_bound_via_fifo() {
        let Ok(mut face) = FontFace::load_default() else {
            return;
        };
        face.set_max_cache_entries(4);
        for ch in ['一', '二', '三', '四', '五', '六'] {
            let _ = face.rasterize_slot_cached(SLOT_PRIMARY, ch, 32.0);
            assert!(face.raster_cache_len() <= 4);
        }
        assert_eq!(face.raster_cache_len(), 4);
        face.clear_raster_cache();
        assert_eq!(face.raster_cache_len(), 0);
    }

    #[test]
    fn bundled_fonts_cover_all_ui_and_footer_glyphs() {
        let dir = Path::new("folio/fonts");
        let Ok(read_dir) = fs::read_dir(dir) else {
            return;
        };
        let samples = [
            "充电 97% · 1/2",
            "光 50%",
            "‹ 跳回",
            "‹ 上页",
            "下页 ›",
            "动画 · 已关",
            "自动亮度 · 开",
            "自动亮度 · 关",
            "关闭",
            "自动休眠 · 5分 10分 15分 30分 永不",
            "关灯 暗光 25% 室内 50% 明亮 80%",
            "Wi-Fi · 已开 已关 未知 阅读自动关",
            "休眠画面 · 立即深度休眠",
            "收起全卷 展开全卷 当前书卷 合集 部 展开 收起 含：",
            "收起回总览点书名展开后再直达节",
            "搜书 藏辅文 只看正文 书内搜索 清空 键盘 空格 退格 搜 双页拆分 点底栏切换 漫画翻页 日漫右→左",
            "全书搜 封面墙 列表 书籍 论文 漫画 仅本书 全部书籍 图表",
            "省电模式 语言 硬件与维护 立即休眠 飞行省电模式 压感防误触锁定 压感灵敏度 轻 中 重 震动反馈 轻柔 清脆 时区 清理缓存 安全重启",
            "扫描附近网络 阅读自动关 连接至网络 加密 开放网络 已保存 不在范围 忘记 大写 显示 隐藏 取消 确认重启",
            "正在安全重启 已保存阅读进度与设置 界面语言 简体中文 可用 网络 电量 本地书库 解析缓存",
            "旋转 整段 句 标为已读 标为未读 已读完 已读 在读 未读 书架搜索 文件夹 目录",
            "−",
            "…",
            "—",
            "•",
        ];
        let mut checked = 0usize;
        for entry in read_dir.flatten() {
            let path = entry.path();
            if !is_font_file(&path) || is_local_fallback_font_name(&path) {
                continue;
            }
            let Ok(mut face) = FontFace::from_file(&path, 0) else {
                continue;
            };
            checked += 1;
            for s in samples {
                for ch in s.chars().filter(|c| !c.is_whitespace()) {
                    let gm = face.resolve_glyph(ch, 24.0, None);
                    let gid = face.glyph_index_in_slot(gm.font_slot, ch);
                    assert_ne!(
                        gid,
                        0,
                        "bundled font {} missing UI glyph '{}' (U+{:04X})",
                        path.display(),
                        ch,
                        ch as u32
                    );
                }
            }
        }
        assert!(checked > 0, "expected at least one bundled font");
    }

    #[test]
    fn friendly_font_meta_translates_known_fonts() {
        assert_eq!(
            friendly_font_meta("LXGWNeoZhiSong"),
            ("霞鹜新致宋".to_string(), "宋体 · 书卷衬线")
        );
        assert_eq!(
            friendly_font_meta("LXGWWenKai-Regular"),
            ("霞鹜文楷".to_string(), "楷体 · 温润手写")
        );
        assert_eq!(
            friendly_font_meta("LXGWNeoXiHei"),
            ("霞鹜新晰黑".to_string(), "黑体 · 类苹方无衬线")
        );
        assert_eq!(
            friendly_font_meta("MYingHei_18030_C-Medium"),
            ("华文黑体".to_string(), "黑体 · 现代无衬线")
        );
        assert_eq!(
            friendly_font_meta("Bookerly-Regular"),
            ("Bookerly（英文衬线）".to_string(), "英文衬线 · 亚马逊内置")
        );
        assert_eq!(
            friendly_font_meta("SomeCustomFont"),
            ("SomeCustomFont".to_string(), "自定义字体")
        );
        assert_eq!(
            friendly_font_meta_for("LXGWNeoZhiSong", crate::storage::UiLang::En),
            ("LXGW NeoZhiSong".to_string(), "Serif · Bookish CJK")
        );
        assert_eq!(
            friendly_font_meta_for("Bookerly-Regular", crate::storage::UiLang::En),
            ("Bookerly".to_string(), "Serif · Amazon Built-in")
        );
    }

    #[test]
    fn lxgw_xihei_resolves_florette_dingbat_via_sibling_fallback() {
        let xihei_path = Path::new("folio/fonts/LXGWNeoXiHei.ttf");
        let wenkai_path = Path::new("folio/fonts/LXGWWenKai-Regular.ttf");
        if !xihei_path.is_file() || !wenkai_path.is_file() {
            return;
        }
        let mut face = FontFace::from_file(xihei_path, 0).expect("xihei should load");
        let gm = face.resolve_glyph('❀', 48.0, None);
        assert!(
            gm.font_slot >= SLOT_FALLBACK_BASE,
            "expected '❀' (U+2740) to resolve via fallback chain, got slot {}",
            gm.font_slot
        );
        assert_ne!(
            face.glyph_index_in_slot(gm.font_slot, '❀'),
            0,
            "expected non-zero glyph id for '❀' (U+2740)"
        );
    }

    #[test]
    fn collect_local_fallback_fonts_discovers_fallback_subdir_and_korean_fonts() {
        let dir = env::temp_dir().join(format!("folio_fb_fonts_{}", std::process::id()));
        let fb_dir = dir.join("fallback");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&fb_dir).unwrap();

        let sub_font = fb_dir.join("CustomExtra.ttf");
        let kr_font = dir.join("GowunBatang-Regular.ttf");
        let primary_font = dir.join("LXGWNeoZhiSong.ttf");
        fs::write(&sub_font, b"stub").unwrap();
        fs::write(&kr_font, b"stub").unwrap();
        fs::write(&primary_font, b"stub").unwrap();

        let found =
            collect_local_fallback_fonts(&[dir.as_path()], &primary_font.display().to_string());
        assert_eq!(found, vec![sub_font, kr_font]);

        let _ = fs::remove_dir_all(&dir);
    }
}
