//! Screensaver wallpaper processing (1072×1448 crop + contrast + Atkinson dithering)
//! and dynamic Swiss/editorial standby dashboard.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::canvas::{
    GrayCanvas, SCREEN_HEIGHT, SCREEN_WIDTH, decode_image_to_gray, decode_png_to_gray_alpha,
    dither_atkinson_levels, scale_center_crop_gray, scale_center_crop_gray_alpha, stretch_contrast,
};
use crate::font::FontFace;
use crate::layout::{draw_text_left, draw_text_right, truncate_to_width, wrap_text_lines};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandbyCard {
    pub date_day: String,
    pub date_month: String,
    pub weekday: String,
    pub quote: String,
    pub source: String,
    #[serde(default)]
    pub reading_book: Option<String>,
    #[serde(default)]
    pub reading_progress_pct: Option<u8>,
    #[serde(default)]
    pub stats_line: Option<String>,
}

impl StandbyCard {
    pub fn from_json_file(path: &Path) -> io::Result<Self> {
        let text = fs::read_to_string(path)?;
        serde_json::from_str(&text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("standby json: {e}")))
    }

    pub fn save_json_file(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::other(format!("serialize standby json: {e}")))?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }

    pub fn default_for_reading(book_title: Option<&str>, progress_pct: Option<u8>) -> Self {
        Self::default_for_reading_lang(book_title, progress_pct, crate::storage::UiLang::Zh)
    }

    pub fn default_for_reading_lang(
        book_title: Option<&str>,
        progress_pct: Option<u8>,
        lang: crate::storage::UiLang,
    ) -> Self {
        const CN_MONTHS: [&str; 12] = [
            "一月",
            "二月",
            "三月",
            "四月",
            "五月",
            "六月",
            "七月",
            "八月",
            "九月",
            "十月",
            "十一月",
            "十二月",
        ];
        const EN_MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        const CN_WEEKDAYS: [&str; 7] = [
            "星期日",
            "星期一",
            "星期二",
            "星期三",
            "星期四",
            "星期五",
            "星期六",
        ];
        const EN_WEEKDAYS: [&str; 7] = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ];
        const DAILY_QUOTES: [(&str, &str); 12] = [
            (
                "晚来天欲雪，能饮一杯无。好书也是如此，不在页数多少，而在灯下静读的那一刻。",
                "素笺 · 每日书摘",
            ),
            ("行到水穷处，坐看云起时。", "王维 · 终南别业"),
            ("竹杖芒鞋轻胜马，谁怕？一蓑烟雨任平生。", "苏轼 · 定风波"),
            ("读书如饮茶，慢火微焙，方见余甘。", "素笺 · 随笔"),
            ("人生到处知何似，应似飞鸿踏雪泥。", "苏轼 · 和子由渑池怀旧"),
            (
                "纸短情长，字浅意深；夜静灯温，恰宜开卷。",
                "素笺 · 夜间札记",
            ),
            (
                "醉后不知天在水，满船清梦压星河。",
                "唐温如 · 题龙阳县青草湖",
            ),
            ("万物静观皆自得，四时佳兴与人同。", "程颢 · 秋日偶成"),
            (
                "真正的阅读不是追赶页码，而是在某一段话前悄然停步。",
                "素笺 · 编注",
            ),
            ("疏影横斜水清浅，暗香浮动月黄昏。", "林逋 · 山园小梅"),
            ("山中何事？松花酿酒，春水煎茶。", "张可久 · 人月圆"),
            ("把喧嚣留在屏幕之外，把一整页白纸留给思考。", "素笺 · 序言"),
        ];
        const EN_QUOTES: [(&str, &str); 8] = [
            (
                "A room without books is like a body without a soul.",
                "Marcus Tullius Cicero",
            ),
            (
                "Reading is a quiet conversation with the finest minds across time.",
                "Folio · Daily Note",
            ),
            (
                "Keep a quiet page free from noise, and leave the rest of the world outside.",
                "Folio · Preface",
            ),
            (
                "There is no frigate like a book to take us lands away.",
                "Emily Dickinson",
            ),
            (
                "Good reading is not about rushing pages, but pausing where a sentence glows.",
                "Folio · Marginalia",
            ),
            (
                "Words are, of course, the most powerful drug used by mankind.",
                "Rudyard Kipling",
            ),
            (
                "Reading brings us unknown friends and calm company for late nights.",
                "Honore de Balzac",
            ),
            (
                "Read in order to live — unhurried, attentive, and wide awake.",
                "Gustave Flaubert",
            ),
        ];

        let date = crate::storage::current_local_date();
        let day_num =
            crate::storage::days_from_civil(date.year, date.month, date.day).max(0) as usize;
        let (quote, source) = match lang {
            crate::storage::UiLang::Zh => DAILY_QUOTES[day_num % DAILY_QUOTES.len()],
            crate::storage::UiLang::En => EN_QUOTES[day_num % EN_QUOTES.len()],
        };
        let month_idx = (date.month.clamp(1, 12) - 1) as usize;
        let month_name = match lang {
            crate::storage::UiLang::Zh => CN_MONTHS[month_idx],
            crate::storage::UiLang::En => EN_MONTHS[month_idx],
        };
        let weekday_name = match lang {
            crate::storage::UiLang::Zh => CN_WEEKDAYS[(date.weekday % 7) as usize],
            crate::storage::UiLang::En => EN_WEEKDAYS[(date.weekday % 7) as usize],
        };
        Self {
            date_day: format!("{:02}", date.day),
            date_month: format!("{month_name} · {}", date.year),
            weekday: weekday_name.to_string(),
            quote: quote.to_string(),
            source: source.to_string(),
            reading_book: book_title.map(|s| s.to_string()),
            reading_progress_pct: progress_pct,
            stats_line: None,
        }
    }
}

/// Decode PNG or JPEG bytes into grayscale, center-crop to 1072×1448, enhance contrast,
/// and apply 16-level Atkinson dithering for crisp paper-like e-ink display.
///
/// When `bytes` is a transparent PNG (`alpha < 255`), transparent pixels preserve `backdrop`
/// verbatim (or pure white when no backdrop is provided) so the user's last reading page
/// remains razor sharp behind sleep-screen badges or illustrations.
pub fn render_image_bytes_screensaver_over(
    bytes: &[u8],
    is_jpeg: bool,
    backdrop: Option<&GrayCanvas>,
) -> io::Result<GrayCanvas> {
    if !is_jpeg {
        let (src_w, src_h, gray, alpha_opt) = decode_png_to_gray_alpha(bytes)?;
        if let Some(alpha) = alpha_opt {
            let (mut fg_gray, fg_alpha) = scale_center_crop_gray_alpha(
                &gray,
                &alpha,
                src_w,
                src_h,
                SCREEN_WIDTH,
                SCREEN_HEIGHT,
            );
            dither_atkinson_levels(&mut fg_gray, SCREEN_WIDTH, SCREEN_HEIGHT, 16);
            let bg_pixels = backdrop
                .filter(|b| b.width() == SCREEN_WIDTH && b.height() == SCREEN_HEIGHT)
                .map(GrayCanvas::as_slice);
            let mut out = vec![0xFFu8; SCREEN_WIDTH * SCREEN_HEIGHT];
            for i in 0..out.len() {
                let a = fg_alpha[i] as u32;
                let bg = bg_pixels.map_or(0xFFu8, |p| p[i]);
                if a == 0 {
                    out[i] = bg;
                } else if a == 255 {
                    out[i] = fg_gray[i];
                } else {
                    let blended = ((fg_gray[i] as u32 * a + bg as u32 * (255 - a) + 127) / 255)
                        .min(255) as u8;
                    out[i] = (blended / 17) * 17;
                }
            }
            return Ok(GrayCanvas::from_gray_pixels(
                SCREEN_WIDTH,
                SCREEN_HEIGHT,
                out,
            ));
        }
    }

    let (src_w, src_h, gray) = decode_image_to_gray(bytes, is_jpeg)?;
    let mut scaled = scale_center_crop_gray(&gray, src_w, src_h, SCREEN_WIDTH, SCREEN_HEIGHT);
    stretch_contrast(&mut scaled, 0.02, 0.98);
    dither_atkinson_levels(&mut scaled, SCREEN_WIDTH, SCREEN_HEIGHT, 16);
    Ok(GrayCanvas::from_gray_pixels(
        SCREEN_WIDTH,
        SCREEN_HEIGHT,
        scaled,
    ))
}

#[allow(dead_code)]
pub fn render_image_bytes_screensaver(bytes: &[u8], is_jpeg: bool) -> io::Result<GrayCanvas> {
    render_image_bytes_screensaver_over(bytes, is_jpeg, None)
}

/// Decode a PNG or JPEG image file into a full-screen 1072×1448 dithered screensaver,
/// optionally compositing transparent PNG pixels over the provided `backdrop` frame.
pub fn render_image_screensaver_over(
    path: &Path,
    backdrop: Option<&GrayCanvas>,
) -> io::Result<GrayCanvas> {
    let bytes = fs::read(path)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let is_jpeg = matches!(ext.as_str(), "jpg" | "jpeg");
    render_image_bytes_screensaver_over(&bytes, is_jpeg, backdrop)
}

/// Decode a PNG or JPEG image file into a full-screen 1072×1448 dithered screensaver.
pub fn render_image_screensaver(path: &Path) -> io::Result<GrayCanvas> {
    render_image_screensaver_over(path, None)
}

/// Render the active book's cover as a full-screen dithered e-ink screensaver with a crisp
/// reading-progress caption band at the bottom. Falls back to the editorial dashboard when
/// the book has no cover image.
#[allow(dead_code)]
pub fn render_book_cover_screensaver(
    book: &crate::book::Book,
    progress_pct: u8,
    font: &mut FontFace,
) -> GrayCanvas {
    render_book_cover_screensaver_lang(book, progress_pct, crate::storage::UiLang::Zh, font)
}

pub fn render_book_cover_screensaver_lang(
    book: &crate::book::Book,
    progress_pct: u8,
    lang: crate::storage::UiLang,
    font: &mut FontFace,
) -> GrayCanvas {
    if let Some((source, is_jpeg)) = &book.cover
        && let Ok(bytes) = source.load_bytes()
        && let Ok(mut canvas) = render_image_bytes_screensaver(&bytes, *is_jpeg)
    {
        let band_h = 132usize;
        let band_y = SCREEN_HEIGHT - band_h;
        let margin_x = 64usize;
        let inner_w = SCREEN_WIDTH - margin_x * 2;
        canvas.fill_rect(0, band_y, SCREEN_WIDTH, band_h, 0xFF);
        canvas.draw_hline(0, band_y, SCREEN_WIDTH, 2, 0x11);

        let title = truncate_to_width(&book.title, font, 32.0, inner_w as f32 - 140.0);
        draw_text_left(
            &mut canvas,
            &title,
            margin_x as f32,
            (band_y + 62) as f32,
            32.0,
            0x00,
            1.2,
            font,
        );
        let pct = progress_pct.min(100);
        draw_text_right(
            &mut canvas,
            &format!("{pct}%"),
            (SCREEN_WIDTH - margin_x) as f32,
            (band_y + 62) as f32,
            28.0,
            0x33,
            1.15,
            font,
        );
        let bar_y = band_y + 92;
        canvas.fill_rect(margin_x, bar_y, inner_w, 3, 0xDD);
        canvas.fill_rect(margin_x, bar_y, (inner_w * pct as usize) / 100, 3, 0x00);
        canvas.quantize_16_levels();
        return canvas;
    }

    let card = StandbyCard::default_for_reading_lang(Some(&book.title), Some(progress_pct), lang);
    render_standby_dashboard_lang(&card, lang, font)
}

/// Render a minimalist editorial daily calendar + book quote standby screen.
#[allow(dead_code)]
pub fn render_standby_dashboard(card: &StandbyCard, font: &mut FontFace) -> GrayCanvas {
    render_standby_dashboard_lang(card, crate::storage::UiLang::Zh, font)
}

pub fn render_standby_dashboard_lang(
    card: &StandbyCard,
    lang: crate::storage::UiLang,
    font: &mut FontFace,
) -> GrayCanvas {
    use crate::storage::tr;
    let mut canvas = GrayCanvas::new(0xFF);
    let margin = 64usize;
    let inner_w = SCREEN_WIDTH - margin * 2;
    let inner_h = SCREEN_HEIGHT - margin * 2;
    let left_x = margin as f32;
    let right_x = (SCREEN_WIDTH - margin) as f32;

    // Fine outer print-sheet frame.
    canvas.draw_rect_outline(margin, margin, inner_w, inner_h, 2, 0x11);

    // Top colophon bar.
    let pad_x = 56.0;
    let content_left = left_x + pad_x;
    let content_right = right_x - pad_x;
    let content_w = content_right - content_left;

    draw_text_left(
        &mut canvas,
        tr(lang, "FOLIO · 素笺", "FOLIO"),
        content_left,
        margin as f32 + 70.0,
        26.0,
        0x33,
        1.1,
        font,
    );
    let date_meta = format!("{} · {}", card.date_month, card.weekday);
    draw_text_right(
        &mut canvas,
        &date_meta,
        content_right,
        margin as f32 + 70.0,
        24.0,
        0x55,
        1.05,
        font,
    );
    canvas.draw_hline(
        content_left as usize,
        margin + 98,
        content_w as usize,
        1,
        0xBB,
    );

    // Oversized minimalist day numeral.
    draw_text_left(
        &mut canvas,
        &card.date_day,
        content_left - 6.0,
        margin as f32 + 370.0,
        220.0,
        0x00,
        1.15,
        font,
    );
    draw_text_right(
        &mut canvas,
        tr(lang, "今日书摘", "DAILY QUOTE"),
        content_right,
        margin as f32 + 358.0,
        26.0,
        0x77,
        1.05,
        font,
    );

    // Hairline divider separating calendar header from quote.
    let quote_rule_y = margin + 436;
    canvas.draw_hline(
        content_left as usize,
        quote_rule_y,
        content_w as usize,
        2,
        0x22,
    );

    // Wrapped literary quote using kinsoku rules.
    let quote_font_size = 44.0;
    let quote_lines = wrap_text_lines(&card.quote, font, quote_font_size, 1.5, content_w);
    let mut y = quote_rule_y as f32 + 124.0;
    for line in quote_lines.iter().take(7) {
        draw_text_left(
            &mut canvas,
            line,
            content_left,
            y,
            quote_font_size,
            0x11,
            1.25,
            font,
        );
        y += quote_font_size * 1.72;
    }

    let source_label = format!("—— {}", card.source);
    draw_text_right(
        &mut canvas,
        &source_label,
        content_right,
        y + 34.0,
        28.0,
        0x55,
        1.1,
        font,
    );

    // Bottom reading status band.
    let footer_rule_y = SCREEN_HEIGHT - margin - 178;
    canvas.draw_hline(
        content_left as usize,
        footer_rule_y,
        content_w as usize,
        1,
        0xBB,
    );

    if let Some(book_title) = &card.reading_book {
        let pct = card.reading_progress_pct.unwrap_or(0).min(100);
        draw_text_left(
            &mut canvas,
            tr(lang, "正在阅读", "NOW READING"),
            content_left,
            footer_rule_y as f32 + 52.0,
            22.0,
            0x77,
            1.05,
            font,
        );
        if let Some(stats) = &card.stats_line {
            let disp = truncate_to_width(stats, font, 21.0, content_w - 140.0);
            draw_text_right(
                &mut canvas,
                &disp,
                content_right,
                footer_rule_y as f32 + 52.0,
                21.0,
                0x66,
                1.05,
                font,
            );
        }
        let title = truncate_to_width(book_title, font, 34.0, content_w - 140.0);
        draw_text_left(
            &mut canvas,
            &title,
            content_left,
            footer_rule_y as f32 + 102.0,
            34.0,
            0x11,
            1.2,
            font,
        );
        let pct_label = format!("{pct}%");
        draw_text_right(
            &mut canvas,
            &pct_label,
            content_right,
            footer_rule_y as f32 + 102.0,
            30.0,
            0x33,
            1.15,
            font,
        );
        let bar_y = footer_rule_y + 132;
        let bar_w = content_w as usize;
        canvas.fill_rect(content_left as usize, bar_y, bar_w, 3, 0xDD);
        let fill_w = (bar_w * pct as usize) / 100;
        canvas.fill_rect(content_left as usize, bar_y, fill_w, 3, 0x11);
    } else {
        draw_text_left(
            &mut canvas,
            tr(lang, "轻按 PagePress 唤醒阅读", "Press PagePress to resume"),
            content_left,
            footer_rule_y as f32 + 96.0,
            26.0,
            0x66,
            1.05,
            font,
        );
    }

    canvas.quantize_16_levels();
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn standby_card_parses_json() {
        let json = r#"{
            "date_day": "09",
            "date_month": "一月 · 2027",
            "weekday": "星期六",
            "quote": "行到水穷处，坐看云起时。",
            "source": "王维",
            "reading_book": "终南别业",
            "reading_progress_pct": 42
        }"#;
        let card: StandbyCard = serde_json::from_str(json).expect("valid standby json");
        assert_eq!(card.date_day, "09");
        assert_eq!(card.reading_progress_pct, Some(42));
    }

    #[test]
    fn image_screensaver_crops_and_dithers_png() {
        let dir = env::temp_dir().join(format!("folio_screensaver_test_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let img_path = dir.join("sample.png");
        let mut src = GrayCanvas::with_size(64, 48, 0);
        for y in 0..48 {
            for x in 0..64 {
                src.set_pixel(x, y, ((x * 4) % 256) as u8);
            }
        }
        fs::write(&img_path, src.to_png_bytes().unwrap()).unwrap();

        let rendered = render_image_screensaver(&img_path).expect("screensaver should render");
        assert_eq!(rendered.width(), SCREEN_WIDTH);
        assert_eq!(rendered.height(), SCREEN_HEIGHT);
        assert!(rendered.as_slice().iter().all(|&p| p % 17 == 0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn book_cover_screensaver_renders_full_screen_for_demo_book() {
        let Ok(mut font) = FontFace::load_default() else {
            return;
        };
        let book = crate::book::Book::demo();
        let canvas = render_book_cover_screensaver(&book, 42, &mut font);
        assert_eq!(canvas.width(), SCREEN_WIDTH);
        assert_eq!(canvas.height(), SCREEN_HEIGHT);
        assert_eq!(canvas.get_pixel(50, SCREEN_HEIGHT - 132), Some(0x11));
        assert!(canvas.as_slice().iter().all(|&p| p % 17 == 0));
    }

    #[test]
    fn transparent_png_screensaver_preserves_backdrop_and_overlays_opaque_region() {
        // 16×16 RGBA PNG: left half transparent, right half opaque dark gray (0x22).
        let w = 16u32;
        let h = 16u32;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for _y in 0..h {
            for x in 0..w {
                if x < w / 2 {
                    rgba.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
                } else {
                    rgba.extend_from_slice(&[0x22, 0x22, 0x22, 0xFF]);
                }
            }
        }
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&rgba).unwrap();
        }
        let mut backdrop = GrayCanvas::new(0xEE);
        backdrop.fill_rect(50, 50, 20, 20, 0x44);

        let rendered = render_image_bytes_screensaver_over(&png_bytes, false, Some(&backdrop))
            .expect("transparent overlay renders");
        // Transparent left side preserves backdrop pixels verbatim.
        assert_eq!(rendered.get_pixel(10, 10), Some(0xEE));
        assert_eq!(rendered.get_pixel(60, 60), Some(0x44));
        // Opaque right side renders the dark overlay.
        assert_eq!(rendered.get_pixel(SCREEN_WIDTH - 20, 20), Some(0x22));
    }

    #[test]
    fn default_standby_card_uses_valid_local_calendar_date() {
        let card = StandbyCard::default_for_reading(Some("测试"), Some(12));
        assert_eq!(card.date_day.len(), 2);
        assert!(card.date_day.chars().all(|c| c.is_ascii_digit()));
        assert!(card.date_month.contains("月 · "));
        assert!(card.weekday.starts_with("星期"));
        assert!(!card.quote.is_empty());
    }
}
