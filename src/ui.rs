//! Minimalist E-Ink UI views: Home shelf (with dithered cover thumbnail), Table of Contents,
//! and Reader quick menu overlay.
//!
//! Pure white background, hairline black rules, generous whitespace — no shadows or gradients.

use crate::book::Book;
use crate::canvas::{GrayCanvas, SCREEN_HEIGHT, SCREEN_WIDTH};
use crate::font::FontFace;
use crate::hal::DeviceStatus;
use crate::layout::{draw_text_left, draw_text_right, measure_text_width, truncate_to_width};
use crate::storage::{Bookmark, Highlight, TapZoneMode, UiLang, tr};
use crate::transfer::{ReceivedFile, WifiNetwork, draw_qr_code, format_bytes};

#[allow(dead_code)]
pub const MENU_ITEMS: usize = 4;
#[allow(dead_code)]
pub const SELECT_Y: usize = SCREEN_HEIGHT - 117;
pub const SELECT_BUTTON_W: usize = 196;

pub const HOME_MARGIN_X: usize = 76;
pub const HOME_CARD_Y: usize = 214;
pub const HOME_CARD_H: usize = 264;
pub const HOME_SHELF_TOP: usize = HOME_CARD_Y + HOME_CARD_H + 72;
pub const HOME_SHELF_ROW_Y: usize = HOME_SHELF_TOP + 22;
pub const HOME_SHELF_ROW_H: usize = 98;
pub const HOME_SHELF_PAGE_SIZE: usize = 6;
pub const HOME_SORT_X: usize = 510;
pub const HOME_SORT_W: usize = 200;
pub const HOME_FILTER_W: usize = 96;
pub const HOME_VIEW_W: usize = 104;

pub fn home_sort_x(total_pages: usize) -> usize {
    if total_pages > 1 {
        HOME_SORT_X
    } else {
        SCREEN_WIDTH - HOME_MARGIN_X - HOME_SORT_W
    }
}

pub fn home_view_btn_rect(total_pages: usize) -> (usize, usize, usize, usize) {
    let sort_x = home_sort_x(total_pages);
    (
        sort_x.saturating_sub(HOME_VIEW_W + 12),
        HOME_SHELF_TOP - 37,
        HOME_VIEW_W,
        51,
    )
}

pub fn home_filter_btn_rect(total_pages: usize) -> (usize, usize, usize, usize) {
    let (vx, vy, _, vh) = home_view_btn_rect(total_pages);
    (vx.saturating_sub(HOME_FILTER_W + 12), vy, HOME_FILTER_W, vh)
}

pub fn home_folder_btn_rect(total_pages: usize) -> (usize, usize, usize, usize) {
    let (fx, fy, _, vh) = home_filter_btn_rect(total_pages);
    let w = 112usize;
    (fx.saturating_sub(w + 12), fy, w, vh)
}

pub fn home_search_btn_rect() -> (usize, usize, usize, usize) {
    let w = 96usize;
    (
        HOME_QUIT_BTN_X.saturating_sub(w + 12),
        HOME_QUIT_BTN_Y,
        w,
        HOME_QUIT_BTN_H,
    )
}

pub const HOME_GRID_COLS: usize = 3;
pub const HOME_GRID_ROWS: usize = 2;
pub const HOME_GRID_GAP_X: usize = 25;
pub const HOME_GRID_GAP_Y: usize = 22;
pub const HOME_GRID_Y: usize = HOME_SHELF_ROW_Y + 22;
pub const HOME_GRID_CARD_W: usize =
    (SCREEN_WIDTH - HOME_MARGIN_X * 2 - HOME_GRID_GAP_X * (HOME_GRID_COLS - 1)) / HOME_GRID_COLS;
pub const HOME_GRID_CARD_H: usize = 304;

pub fn home_grid_card_rect(slot: usize) -> (usize, usize, usize, usize) {
    let row = slot / HOME_GRID_COLS;
    let col = slot % HOME_GRID_COLS;
    let x = HOME_MARGIN_X + col * (HOME_GRID_CARD_W + HOME_GRID_GAP_X);
    let y = HOME_GRID_Y + row * (HOME_GRID_CARD_H + HOME_GRID_GAP_Y);
    (x, y, HOME_GRID_CARD_W, HOME_GRID_CARD_H)
}

/// Returns `(slot_index, hit_manage_corner)` for the 3x2 bookshelf cover wall.
pub fn home_grid_slot_at(x: usize, y: usize) -> Option<(usize, bool)> {
    for slot in 0..HOME_SHELF_PAGE_SIZE {
        let r = home_grid_card_rect(slot);
        if rect_contains(r, x, y) {
            let hit_manage = x >= r.0 + r.2.saturating_sub(78) && y >= r.1 + r.3.saturating_sub(54);
            return Some((slot, hit_manage));
        }
    }
    None
}
pub const HOME_MANAGE_X: usize = SCREEN_WIDTH - HOME_MARGIN_X - 100;
pub const HOME_SHELF_PREV_X: usize = SCREEN_WIDTH - HOME_MARGIN_X - 248;
pub const HOME_SHELF_NEXT_X: usize = SCREEN_WIDTH - HOME_MARGIN_X - 104;
pub const HOME_DOCK_Y: usize = 1326;
pub const HOME_DOCK_H: usize = 66;
pub const HOME_DOCK_GAP: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeDockAction {
    Transfer,
    Highlights,
    Files,
    Standby,
    VoyagerOs,
}

pub fn home_dock_rect(index: usize) -> (usize, usize) {
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let w = (inner_w - HOME_DOCK_GAP * 4) / 5;
    let x = HOME_MARGIN_X + index * (w + HOME_DOCK_GAP);
    (x, w)
}

pub const HOME_QUIT_BTN_W: usize = 138;
pub const HOME_QUIT_BTN_H: usize = 54;
pub const HOME_QUIT_BTN_X: usize = SCREEN_WIDTH - HOME_MARGIN_X - HOME_QUIT_BTN_W;
pub const HOME_QUIT_BTN_Y: usize = 86;

pub fn home_quit_hit(x: usize, y: usize) -> bool {
    (HOME_QUIT_BTN_X..HOME_QUIT_BTN_X + HOME_QUIT_BTN_W).contains(&x)
        && (HOME_QUIT_BTN_Y..HOME_QUIT_BTN_Y + HOME_QUIT_BTN_H).contains(&y)
}

pub fn home_dock_at(x: usize, y: usize) -> Option<HomeDockAction> {
    if !(HOME_DOCK_Y..HOME_DOCK_Y + HOME_DOCK_H).contains(&y) {
        return None;
    }
    let actions = [
        HomeDockAction::Transfer,
        HomeDockAction::Highlights,
        HomeDockAction::Files,
        HomeDockAction::Standby,
        HomeDockAction::VoyagerOs,
    ];
    for (i, act) in actions.into_iter().enumerate() {
        let (rx, rw) = home_dock_rect(i);
        if (rx..rx + rw).contains(&x) {
            return Some(act);
        }
    }
    None
}

pub const HANDOFF_BTN_Y: usize = 820;
pub const HANDOFF_BTN_H: usize = 74;
pub const HANDOFF_BTN_W: usize = 260;
pub const HANDOFF_BTN_GAP: usize = 36;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffButton {
    Cancel,
    Confirm,
}

pub fn handoff_button_at(has_script: bool, x: usize, y: usize) -> Option<HandoffButton> {
    if !(HANDOFF_BTN_Y..HANDOFF_BTN_Y + HANDOFF_BTN_H).contains(&y) {
        return None;
    }
    if has_script {
        let total = HANDOFF_BTN_W * 2 + HANDOFF_BTN_GAP;
        let start_x = (SCREEN_WIDTH - total) / 2;
        if (start_x..start_x + HANDOFF_BTN_W).contains(&x) {
            return Some(HandoffButton::Cancel);
        }
        let confirm_x = start_x + HANDOFF_BTN_W + HANDOFF_BTN_GAP;
        if (confirm_x..confirm_x + HANDOFF_BTN_W).contains(&x) {
            return Some(HandoffButton::Confirm);
        }
    } else {
        let start_x = (SCREEN_WIDTH - HANDOFF_BTN_W) / 2;
        if (start_x..start_x + HANDOFF_BTN_W).contains(&x) {
            return Some(HandoffButton::Cancel);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TocFooterAction {
    PrevPage,
    NextPage,
    Back,
}

const FOOTER_BAR_Y: usize = SCREEN_HEIGHT - 122;
pub(crate) const FOOTER_BTN_Y: usize = FOOTER_BAR_Y + 20;
const FOOTER_BTN_H: usize = 54;
const FOOTER_BACK_W: usize = 152;
const FOOTER_PAGE_BTN_W: usize = 112;

pub(crate) fn footer_back_rect() -> (usize, usize) {
    let x = SCREEN_WIDTH - HOME_MARGIN_X - FOOTER_BACK_W;
    (x, FOOTER_BACK_W)
}

fn footer_next_rect() -> (usize, usize) {
    let (bx, _) = footer_back_rect();
    (bx - 12 - FOOTER_PAGE_BTN_W, FOOTER_PAGE_BTN_W)
}

fn footer_prev_rect() -> (usize, usize) {
    let (nx, _) = footer_next_rect();
    (nx - 10 - FOOTER_PAGE_BTN_W, FOOTER_PAGE_BTN_W)
}

pub fn toc_footer_at(x: usize, y: usize, total_pages: usize) -> Option<TocFooterAction> {
    if !(FOOTER_BTN_Y.saturating_sub(10)..FOOTER_BTN_Y + FOOTER_BTN_H + 10).contains(&y) {
        return None;
    }
    let (bx, bw) = footer_back_rect();
    if (bx..bx + bw).contains(&x) {
        return Some(TocFooterAction::Back);
    }
    if total_pages > 1 {
        let (nx, nw) = footer_next_rect();
        if (nx..nx + nw).contains(&x) {
            return Some(TocFooterAction::NextPage);
        }
        let (px, pw) = footer_prev_rect();
        if (px..px + pw).contains(&x) {
            return Some(TocFooterAction::PrevPage);
        }
    }
    None
}

pub fn highlights_footer_at(x: usize, y: usize, total_pages: usize) -> Option<TocFooterAction> {
    toc_footer_at(x, y, total_pages)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HighlightsTab {
    #[default]
    Highlights,
    Bookmarks,
}

pub const HIGHLIGHTS_TAB_Y: usize = 172;
pub const HIGHLIGHTS_TAB_H: usize = 56;
pub const HIGHLIGHTS_SCOPE_RECT: (usize, usize, usize, usize) =
    (SCREEN_WIDTH - HOME_MARGIN_X - 246, 86, 134, 48);

pub fn highlights_tab_rect(index: usize) -> (usize, usize) {
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let gap = 16usize;
    let w = (inner_w - gap) / 2;
    let x = HOME_MARGIN_X + index * (w + gap);
    (x, w)
}

pub fn highlights_tab_at(x: usize, y: usize) -> Option<HighlightsTab> {
    if !(HIGHLIGHTS_TAB_Y..HIGHLIGHTS_TAB_Y + HIGHLIGHTS_TAB_H).contains(&y) {
        return None;
    }
    for (i, tab) in [HighlightsTab::Highlights, HighlightsTab::Bookmarks]
        .into_iter()
        .enumerate()
    {
        let (tx, tw) = highlights_tab_rect(i);
        if (tx..tx + tw).contains(&x) {
            return Some(tab);
        }
    }
    None
}

pub const TOC_ROW_Y: usize = 180;
pub const TOC_ROW_H: usize = 96;
pub const TOC_MAX_ROWS: usize = 10;
pub const TOC_SCRUB_Y: usize = TOC_ROW_Y + TOC_MAX_ROWS * TOC_ROW_H + 34;
pub const TOC_SCRUB_H: usize = 68;
pub const TOC_SCRUB_STOPS: [u8; 5] = [10, 25, 50, 75, 90];
pub const TOC_JUMP_BTN_Y: usize = 84;
pub const TOC_JUMP_BTN_H: usize = 52;
pub const TOC_BREADCRUMB_Y: usize = 160;
pub const TOC_BREADCRUMB_H: usize = 44;
pub const TOC_NESTED_ROW_Y: usize = 210;
pub const TOC_NESTED_ROW_H: usize = 88;
pub const TOC_ROW_TOGGLE_W: usize = 158;

pub fn toc_row_metrics(has_hierarchy: bool) -> (usize, usize) {
    if has_hierarchy {
        (TOC_NESTED_ROW_Y, TOC_NESTED_ROW_H)
    } else {
        (TOC_ROW_Y, TOC_ROW_H)
    }
}

fn draw_triangle_icon(canvas: &mut GrayCanvas, cx: usize, cy: usize, expanded: bool, color: u8) {
    if expanded {
        // Down-pointing triangle (14px wide, 9px tall)
        for dy in 0..9usize {
            let half = (8 - dy) * 7 / 8;
            let x0 = cx.saturating_sub(half);
            let w = half * 2 + 1;
            canvas.fill_rect(x0, cy.saturating_sub(4) + dy, w, 1, color);
        }
    } else {
        // Right-pointing triangle (9px wide, 14px tall)
        for dx in 0..9usize {
            let half = (8 - dx) * 7 / 8;
            let y0 = cy.saturating_sub(half);
            let h = half * 2 + 1;
            canvas.fill_rect(cx.saturating_sub(4) + dx, y0, 1, h, color);
        }
    }
}

pub const KEYPAD_X: usize = 186;
pub const KEYPAD_Y: usize = 460;
pub const KEYPAD_BTN_W: usize = 216;
pub const KEYPAD_BTN_H: usize = 128;
pub const KEYPAD_GAP: usize = 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeypadKey {
    Digit(u8),
    Backspace,
    Confirm,
}

pub fn keypad_key_at(x: usize, y: usize) -> Option<KeypadKey> {
    if x < KEYPAD_X || y < KEYPAD_Y {
        return None;
    }
    let rel_x = x - KEYPAD_X;
    let rel_y = y - KEYPAD_Y;
    let cell_w = KEYPAD_BTN_W + KEYPAD_GAP;
    let cell_h = KEYPAD_BTN_H + KEYPAD_GAP;
    let col = rel_x / cell_w;
    let row = rel_y / cell_h;
    if col >= 3 || row >= 4 {
        return None;
    }
    if rel_x % cell_w >= KEYPAD_BTN_W || rel_y % cell_h >= KEYPAD_BTN_H {
        return None;
    }
    Some(match (row, col) {
        (0, 0) => KeypadKey::Digit(1),
        (0, 1) => KeypadKey::Digit(2),
        (0, 2) => KeypadKey::Digit(3),
        (1, 0) => KeypadKey::Digit(4),
        (1, 1) => KeypadKey::Digit(5),
        (1, 2) => KeypadKey::Digit(6),
        (2, 0) => KeypadKey::Digit(7),
        (2, 1) => KeypadKey::Digit(8),
        (2, 2) => KeypadKey::Digit(9),
        (3, 0) => KeypadKey::Backspace,
        (3, 1) => KeypadKey::Digit(0),
        (3, 2) => KeypadKey::Confirm,
        _ => return None,
    })
}

pub const DICT_TERM_Y: usize = 188;
pub const DICT_TERM_H: usize = 56;
pub const DICT_TERM_GAP: usize = 14;
pub const DICT_TERM_COLS: usize = 3;
pub const DICT_TERM_MAX_ROWS: usize = 4;

pub struct DictContext<'a> {
    pub lang: UiLang,
    pub terms: &'a [String],
    pub selected_term: usize,
    pub hits: &'a [crate::dict::DictHit],
    pub has_dicts: bool,
}

pub fn dict_term_at(x: usize, y: usize, count: usize) -> Option<usize> {
    if count == 0 || x < HOME_MARGIN_X || y < DICT_TERM_Y {
        return None;
    }
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let btn_w = (inner_w - DICT_TERM_GAP * (DICT_TERM_COLS - 1)) / DICT_TERM_COLS;
    let cell_w = btn_w + DICT_TERM_GAP;
    let cell_h = DICT_TERM_H + DICT_TERM_GAP;
    let rel_x = x - HOME_MARGIN_X;
    let rel_y = y - DICT_TERM_Y;
    let col = rel_x / cell_w;
    let row = rel_y / cell_h;
    if col >= DICT_TERM_COLS || row >= DICT_TERM_MAX_ROWS {
        return None;
    }
    if rel_x % cell_w >= btn_w || rel_y % cell_h >= DICT_TERM_H {
        return None;
    }
    let idx = row * DICT_TERM_COLS + col;
    (idx < count).then_some(idx)
}

pub const MENU_PAD_X: usize = 56;
pub const MENU_TOP_H: usize = 180;
pub const MENU_BOTTOM_Y: usize = 898;
pub const MENU_ROW_H: usize = 84;
pub const MENU_CTRL_Y: usize = 1072;
pub const MENU_TAB_Y: usize = 998;
pub const MENU_TAB_H: usize = 56;
pub const MENU_SCRUB_Y: usize = 916;
pub const MENU_SCRUB_H: usize = 68;
pub const MENU_SCRUB_TRACK_X: usize = 216;
pub const MENU_SCRUB_TRACK_W: usize = 640;

pub const FL_MINUS_X: usize = 136;
pub const FL_MINUS_W: usize = 64;
pub const FL_TRACK_X: usize = 216;
pub const FL_TRACK_W: usize = 380;
pub const FL_VAL_CX: f32 = 644.0;
pub const FL_PLUS_X: usize = 690;
pub const FL_PLUS_W: usize = 64;
pub const FL_AUTO_X: usize = 770;

pub fn frontlight_pct_from_track_x(x: usize) -> u8 {
    let track_end = FL_TRACK_X + FL_TRACK_W;
    if x <= FL_TRACK_X + 12 {
        return 0;
    }
    if x >= track_end - 12 {
        return 100;
    }
    let frac = (x.saturating_sub(FL_TRACK_X) as f32 / FL_TRACK_W as f32).clamp(0.0, 1.0);
    let step = (frac * 20.0).round().clamp(0.0, 20.0) as u8;
    step * 5
}

fn hit_frontlight_slider_row(x: usize, right_edge: usize) -> MenuHit {
    if (FL_MINUS_X..FL_MINUS_X + FL_MINUS_W).contains(&x) {
        MenuHit::Action(MenuAction::FrontlightDelta(-10))
    } else if (FL_TRACK_X.saturating_sub(12)..=FL_TRACK_X + FL_TRACK_W + 12).contains(&x) {
        MenuHit::Action(MenuAction::SetFrontlight(frontlight_pct_from_track_x(x)))
    } else if (FL_PLUS_X..FL_PLUS_X + FL_PLUS_W).contains(&x) {
        MenuHit::Action(MenuAction::FrontlightDelta(10))
    } else if (FL_AUTO_X..=right_edge).contains(&x) {
        MenuHit::Action(MenuAction::ToggleAutoFrontlight)
    } else {
        MenuHit::None
    }
}

pub fn menu_drag_hit(start_x: usize, start_y: usize, end_x: usize, tab: MenuTab) -> MenuHit {
    if (MENU_SCRUB_Y..MENU_SCRUB_Y + MENU_SCRUB_H).contains(&start_y)
        && (MENU_SCRUB_TRACK_X.saturating_sub(24)..=MENU_SCRUB_TRACK_X + MENU_SCRUB_TRACK_W + 24)
            .contains(&start_x)
    {
        let clamped = end_x.clamp(MENU_SCRUB_TRACK_X, MENU_SCRUB_TRACK_X + MENU_SCRUB_TRACK_W);
        let frac = (clamped - MENU_SCRUB_TRACK_X) as f32 / MENU_SCRUB_TRACK_W as f32;
        let pct = (frac * 100.0).round().clamp(0.0, 100.0) as u8;
        return MenuHit::ScrubPercent(pct);
    }
    if matches!(tab, MenuTab::Display | MenuTab::System)
        && (MENU_CTRL_Y..MENU_CTRL_Y + MENU_ROW_H).contains(&start_y)
        && (FL_TRACK_X.saturating_sub(24)..=FL_TRACK_X + FL_TRACK_W + 24).contains(&start_x)
    {
        return MenuHit::Action(MenuAction::SetFrontlight(frontlight_pct_from_track_x(
            end_x,
        )));
    }
    MenuHit::None
}

#[allow(clippy::too_many_arguments)]
fn draw_frontlight_slider_row(
    canvas: &mut GrayCanvas,
    y0: usize,
    inner_w: usize,
    pad: usize,
    left_x: usize,
    right_edge: usize,
    fl_pct: u8,
    auto_frontlight: bool,
    lang: UiLang,
    font: &mut FontFace,
) {
    draw_text_left(
        canvas,
        tr(lang, "前光", "Light"),
        left_x as f32,
        (y0 + 50) as f32,
        24.0,
        0x33,
        1.15,
        font,
    );
    draw_pill_btn(
        canvas,
        FL_MINUS_X,
        y0 + 13,
        FL_MINUS_W,
        58,
        "−",
        false,
        28.0,
        font,
    );
    let track_y = y0 + 33;
    let track_h = 18usize;
    let clamped_pct = fl_pct.min(100);
    canvas.draw_rect_outline(FL_TRACK_X, track_y, FL_TRACK_W, track_h, 2, 0x33);
    // Subtle quarter tick marks so exact brightness steps are easy to eyeball.
    for q in [25usize, 50, 75] {
        let tx = FL_TRACK_X + (FL_TRACK_W * q) / 100;
        canvas.fill_rect(tx, track_y + track_h + 3, 2, 6, 0x99);
    }
    let fill = (FL_TRACK_W.saturating_sub(4) * clamped_pct as usize) / 100;
    if fill > 0 {
        canvas.fill_rect(FL_TRACK_X + 2, track_y + 2, fill, track_h - 4, 0x11);
    }
    // Tactile draggable thumb knob.
    let knob_w = 16usize;
    let knob_h = 38usize;
    let knob_center = FL_TRACK_X + (FL_TRACK_W * clamped_pct as usize) / 100;
    let knob_x = knob_center
        .saturating_sub(knob_w / 2)
        .clamp(FL_TRACK_X, FL_TRACK_X + FL_TRACK_W - knob_w);
    let knob_y = track_y + track_h / 2 - knob_h / 2;
    canvas.fill_rect(knob_x, knob_y, knob_w, knob_h, 0x00);
    canvas.fill_rect(knob_x + knob_w / 2 - 1, knob_y + 8, 2, knob_h - 16, 0xFF);

    let fl_lbl = if clamped_pct == 0 {
        tr(lang, "关闭", "Off").to_string()
    } else {
        format!("{clamped_pct}%")
    };
    draw_text_centered(
        canvas,
        &fl_lbl,
        FL_VAL_CX,
        (y0 + 50) as f32,
        22.0,
        0x11,
        1.15,
        font,
    );
    draw_pill_btn(
        canvas,
        FL_PLUS_X,
        y0 + 13,
        FL_PLUS_W,
        58,
        "+",
        false,
        28.0,
        font,
    );
    draw_pill_btn(
        canvas,
        FL_AUTO_X,
        y0 + 13,
        right_edge - FL_AUTO_X,
        58,
        if auto_frontlight {
            tr(lang, "自动亮度 · 开", "Auto · On")
        } else {
            tr(lang, "自动亮度 · 关", "Auto · Off")
        },
        auto_frontlight,
        22.0,
        font,
    );
    canvas.draw_hline(pad, y0 + MENU_ROW_H, inner_w, 1, 0xE6);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuTab {
    #[default]
    Typography,
    Display,
    Controls,
    System,
    Stats,
}

impl MenuTab {
    pub const ALL: [Self; 5] = [
        Self::Typography,
        Self::Display,
        Self::Controls,
        Self::System,
        Self::Stats,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Typography => tr(lang, "排版", "Type"),
            Self::Display => tr(lang, "显示", "Display"),
            Self::Controls => tr(lang, "交互", "Controls"),
            Self::System => tr(lang, "系统", "System"),
            Self::Stats => tr(lang, "统计", "Stats"),
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "typography" | "typo" => Some(Self::Typography),
            "display" => Some(Self::Display),
            "controls" | "control" => Some(Self::Controls),
            "system" | "sys" => Some(Self::System),
            "stats" | "stat" => Some(Self::Stats),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MenuAction {
    FontSizeDelta(i8),
    CyclePreset,
    LineSpacingDelta(i8),
    CycleMargin,
    OpenFontPicker,
    InkDelta(f32),
    ToggleAutoCrop,
    FrontlightDelta(i8),
    SetFrontlight(u8),
    ToggleAutoFrontlight,
    SetIdleStandby(u64),
    OpenWifi,
    ToggleEcoMode,
    ToggleLanguage,
    OpenSystemTools,
    #[allow(dead_code)]
    ToggleWifi,
    #[allow(dead_code)]
    ToggleAutoWifiOff,
    ToggleInvert,
    ToggleLandscape,
    ToggleComicSplitSpreads,
    CycleFullRefresh,
    CycleWaveform,
    CyclePageTurnAnim,
    SetTapZone(TapZoneMode),
    ToggleLeftHanded,
    ToggleEdgeBrightness,
    ToggleHaptic,
    CycleFooterMode,
    ToggleFooterTapCycles,
    ToggleMangaRtl,
    CycleStandbyMode,
    OpenStandby,
    OpenTransfer,
    OpenHighlights,
    OpenVoyagerOs,
    QuitFolio,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MenuHit {
    Close,
    TopHome,
    TopToc,
    TopSelect,
    TopBookmark,
    TopJumpOrHighlights,
    TopFullRefresh,
    PrevChapter,
    NextChapter,
    ScrubPercent(u8),
    SelectTab(MenuTab),
    Action(MenuAction),
    None,
}

pub fn menu_top_btn_rect(index: usize) -> (usize, usize) {
    let w = 180usize;
    let gap = 15usize;
    let x = MENU_PAD_X + index * (w + gap);
    (x, w)
}

pub fn menu_tab_rect(index: usize) -> (usize, usize) {
    let inner_w = SCREEN_WIDTH - MENU_PAD_X * 2;
    let gap = 12usize;
    let count = MenuTab::ALL.len();
    let w = (inner_w - gap * (count - 1)) / count;
    let x = MENU_PAD_X + index * (w + gap);
    (x, w)
}

fn menu_row_y(row: usize) -> usize {
    MENU_CTRL_Y + row * MENU_ROW_H
}

pub fn menu_hit_at(x: usize, y: usize, tab: MenuTab, _can_jump_back: bool) -> MenuHit {
    // Open live preview band between Top Bar and Bottom Panel closes the menu.
    if y > MENU_TOP_H && y < MENU_BOTTOM_Y {
        return MenuHit::Close;
    }

    // Top bar.
    if y <= MENU_TOP_H {
        if (18..78).contains(&y) && (MENU_PAD_X..MENU_PAD_X + 150).contains(&x) {
            return MenuHit::TopHome;
        }
        if (92..162).contains(&y) {
            let hits = [
                MenuHit::TopToc,
                MenuHit::TopSelect,
                MenuHit::TopBookmark,
                MenuHit::TopJumpOrHighlights,
                MenuHit::TopFullRefresh,
            ];
            for (i, hit) in hits.into_iter().enumerate() {
                let (bx, bw) = menu_top_btn_rect(i);
                if (bx..bx + bw).contains(&x) {
                    return hit;
                }
            }
        }
        return MenuHit::None;
    }

    // Progress scrubber strip.
    if (MENU_SCRUB_Y..MENU_SCRUB_Y + MENU_SCRUB_H).contains(&y) {
        if (MENU_PAD_X..MENU_PAD_X + 140).contains(&x) {
            return MenuHit::PrevChapter;
        }
        if (SCREEN_WIDTH - MENU_PAD_X - 140..=SCREEN_WIDTH - MENU_PAD_X).contains(&x) {
            return MenuHit::NextChapter;
        }
        if (MENU_SCRUB_TRACK_X..MENU_SCRUB_TRACK_X + MENU_SCRUB_TRACK_W).contains(&x) {
            let frac = (x - MENU_SCRUB_TRACK_X) as f32 / MENU_SCRUB_TRACK_W as f32;
            let pct = (frac * 100.0).round().clamp(0.0, 100.0) as u8;
            return MenuHit::ScrubPercent(pct);
        }
        return MenuHit::None;
    }

    // 4 category tabs.
    if (MENU_TAB_Y..MENU_TAB_Y + MENU_TAB_H).contains(&y) {
        for (i, t) in MenuTab::ALL.into_iter().enumerate() {
            let (tx, tw) = menu_tab_rect(i);
            if (tx..tx + tw).contains(&x) {
                return MenuHit::SelectTab(t);
            }
        }
        return MenuHit::None;
    }

    let left_x = MENU_PAD_X;
    let right_edge = SCREEN_WIDTH - MENU_PAD_X;
    let half_gap = 20usize;
    let half_w = (right_edge - left_x - half_gap) / 2;
    let right_col_x = left_x + half_w + half_gap;

    match tab {
        MenuTab::Typography => {
            if !(MENU_CTRL_Y..MENU_CTRL_Y + 4 * MENU_ROW_H).contains(&y) {
                return MenuHit::None;
            }
            let row = (y - MENU_CTRL_Y) / MENU_ROW_H;
            match row {
                0 => {
                    if (156..226).contains(&x) {
                        MenuHit::Action(MenuAction::FontSizeDelta(-2))
                    } else if (338..408).contains(&x) {
                        MenuHit::Action(MenuAction::FontSizeDelta(2))
                    } else if (right_col_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::CyclePreset)
                    } else {
                        MenuHit::None
                    }
                }
                1 => {
                    if (156..226).contains(&x) {
                        MenuHit::Action(MenuAction::LineSpacingDelta(-1))
                    } else if (338..408).contains(&x) {
                        MenuHit::Action(MenuAction::LineSpacingDelta(1))
                    } else if (right_col_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::CycleMargin)
                    } else {
                        MenuHit::None
                    }
                }
                2 => {
                    if (left_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::OpenFontPicker)
                    } else {
                        MenuHit::None
                    }
                }
                3 => {
                    if (220..290).contains(&x) {
                        MenuHit::Action(MenuAction::InkDelta(-0.10))
                    } else if (402..472).contains(&x) {
                        MenuHit::Action(MenuAction::InkDelta(0.10))
                    } else if (right_col_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleAutoCrop)
                    } else {
                        MenuHit::None
                    }
                }
                _ => MenuHit::None,
            }
        }
        MenuTab::Display => {
            if !(MENU_CTRL_Y..MENU_CTRL_Y + 4 * MENU_ROW_H).contains(&y) {
                return MenuHit::None;
            }
            let row = (y - MENU_CTRL_Y) / MENU_ROW_H;
            match row {
                0 => hit_frontlight_slider_row(x, right_edge),
                1 => {
                    if (220..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleInvert)
                    } else {
                        MenuHit::None
                    }
                }
                2 => {
                    if (left_x..left_x + half_w).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleLandscape)
                    } else if (right_col_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleComicSplitSpreads)
                    } else {
                        MenuHit::None
                    }
                }
                3 => {
                    let btn_w = 310usize;
                    let gap = 15usize;
                    if (left_x..left_x + btn_w).contains(&x) {
                        MenuHit::Action(MenuAction::CycleFullRefresh)
                    } else if (left_x + btn_w + gap..left_x + btn_w * 2 + gap).contains(&x) {
                        MenuHit::Action(MenuAction::CycleWaveform)
                    } else if (left_x + (btn_w + gap) * 2..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::CyclePageTurnAnim)
                    } else {
                        MenuHit::None
                    }
                }
                _ => MenuHit::None,
            }
        }
        MenuTab::Controls => {
            if !(MENU_CTRL_Y..MENU_CTRL_Y + 4 * MENU_ROW_H).contains(&y) {
                return MenuHit::None;
            }
            let row = (y - MENU_CTRL_Y) / MENU_ROW_H;
            match row {
                0 => {
                    let seg_x = 220usize;
                    let seg_w = (right_edge - seg_x - 24) / 3;
                    for (i, mode) in [
                        TapZoneMode::Standard,
                        TapZoneMode::OneHand,
                        TapZoneMode::Vertical,
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let bx = seg_x + i * (seg_w + 12);
                        if (bx..bx + seg_w).contains(&x) {
                            return MenuHit::Action(MenuAction::SetTapZone(mode));
                        }
                    }
                    MenuHit::None
                }
                1 => {
                    if (left_x..left_x + half_w).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleLeftHanded)
                    } else if (right_col_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleEdgeBrightness)
                    } else {
                        MenuHit::None
                    }
                }
                2 => {
                    if (left_x..left_x + half_w).contains(&x) {
                        MenuHit::Action(MenuAction::CycleFooterMode)
                    } else if (right_col_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleHaptic)
                    } else {
                        MenuHit::None
                    }
                }
                3 => {
                    if (left_x..left_x + half_w).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleFooterTapCycles)
                    } else if (right_col_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleMangaRtl)
                    } else {
                        MenuHit::None
                    }
                }
                _ => MenuHit::None,
            }
        }
        MenuTab::System => {
            if !(MENU_CTRL_Y..MENU_CTRL_Y + 4 * MENU_ROW_H).contains(&y) {
                return MenuHit::None;
            }
            let row = (y - MENU_CTRL_Y) / MENU_ROW_H;
            match row {
                0 => hit_frontlight_slider_row(x, right_edge),
                1 => {
                    let seg_x = 220usize;
                    let seg_gap = 12usize;
                    let seg_w = (right_edge - seg_x - seg_gap * 4) / 5;
                    let secs: [u64; 5] = [300, 600, 900, 1800, 0];
                    for (i, s) in secs.into_iter().enumerate() {
                        let bx = seg_x + i * (seg_w + seg_gap);
                        if (bx..bx + seg_w).contains(&x) {
                            return MenuHit::Action(MenuAction::SetIdleStandby(s));
                        }
                    }
                    MenuHit::None
                }
                2 => {
                    let gap = 14usize;
                    let col_w = (right_edge - left_x - gap * 2) / 3;
                    if (left_x..left_x + col_w).contains(&x) {
                        MenuHit::Action(MenuAction::OpenWifi)
                    } else if (left_x + col_w + gap..left_x + col_w * 2 + gap).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleEcoMode)
                    } else if (left_x + (col_w + gap) * 2..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleLanguage)
                    } else {
                        MenuHit::None
                    }
                }
                3 => {
                    let gap = 14usize;
                    let col_w = (right_edge - left_x - gap * 2) / 3;
                    if (left_x..left_x + col_w).contains(&x) {
                        MenuHit::Action(MenuAction::CycleStandbyMode)
                    } else if (left_x + col_w + gap..left_x + col_w * 2 + gap).contains(&x) {
                        MenuHit::Action(MenuAction::OpenSystemTools)
                    } else if (left_x + (col_w + gap) * 2..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::OpenStandby)
                    } else {
                        MenuHit::None
                    }
                }
                _ => MenuHit::None,
            }
        }
        MenuTab::Stats => {
            if (1340..1408).contains(&y) {
                let btn_w = 231usize;
                let gap = 12usize;
                if (left_x..left_x + btn_w).contains(&x) {
                    return MenuHit::Action(MenuAction::OpenTransfer);
                }
                if (left_x + btn_w + gap..left_x + btn_w * 2 + gap).contains(&x) {
                    return MenuHit::Action(MenuAction::OpenHighlights);
                }
                if (left_x + (btn_w + gap) * 2..left_x + btn_w * 3 + gap * 2).contains(&x) {
                    return MenuHit::Action(MenuAction::OpenVoyagerOs);
                }
                if (left_x + (btn_w + gap) * 3..=right_edge).contains(&x) {
                    return MenuHit::Action(MenuAction::QuitFolio);
                }
            }
            MenuHit::None
        }
    }
}

pub const HIGHLIGHTS_PER_PAGE: usize = 5;
pub const HIGHLIGHT_CARD_Y: usize = 252;
pub const HIGHLIGHT_CARD_H: usize = 196;
pub const HIGHLIGHT_DEL_X: usize = SCREEN_WIDTH - HOME_MARGIN_X - 136;

pub const TRANSFER_FOOTER_Y: usize = SCREEN_HEIGHT - 122;

pub const FILES_TAB_Y: usize = 176;
pub const FILES_TAB_H: usize = 56;
pub const FILES_ROW_Y: usize = 258;
pub const FILES_ROW_H: usize = 122;
pub const FILES_PER_PAGE: usize = 7;
pub const FILES_DEL_X: usize = SCREEN_WIDTH - HOME_MARGIN_X - 108;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileTab {
    Books,
    Fonts,
    Wallpapers,
    Dicts,
    Logs,
}

impl FileTab {
    pub const ALL: [Self; 5] = [
        Self::Books,
        Self::Fonts,
        Self::Wallpapers,
        Self::Dicts,
        Self::Logs,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        self.label_for(UiLang::Zh)
    }

    pub fn label_for(self, lang: UiLang) -> &'static str {
        match self {
            Self::Books => tr(lang, "书籍", "Books"),
            Self::Fonts => tr(lang, "字体", "Fonts"),
            Self::Wallpapers => tr(lang, "壁纸", "Walls"),
            Self::Dicts => tr(lang, "词典", "Dicts"),
            Self::Logs => tr(lang, "日志", "Logs"),
        }
    }
}

pub struct FileRow {
    pub name: String,
    pub size_label: String,
    pub meta_label: String,
    pub writable: bool,
    pub active: bool,
}

pub struct FilesContext<'a> {
    pub lang: UiLang,
    pub tab: FileTab,
    pub tab_counts: [usize; 5],
    pub total_size_label: &'a str,
    pub rows: &'a [FileRow],
    pub selected: usize,
    pub page: usize,
    pub total_pages: usize,
    pub confirm_delete: Option<&'a str>,
    pub status_msg: Option<&'a str>,
}

pub fn files_tab_rect(index: usize) -> (usize, usize) {
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let gap = 12usize;
    let w = (inner_w - gap * 4) / 5;
    let x = HOME_MARGIN_X + index * (w + gap);
    (x, w)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShelfAction {
    Choose,
    Reset,
    Delete,
    Failed(&'static str),
}

const ACTION_Y: usize = 1210;
const ACTION_H: usize = 80;
const ACTION_W: usize = 182;

#[derive(Clone, Copy)]
pub enum ShelfButton {
    Cancel,
    Reset,
    Delete,
    Confirm,
    ToggleFinished,
}

impl ShelfAction {
    fn buttons(self) -> &'static [(ShelfButton, &'static str)] {
        self.buttons_for(UiLang::Zh)
    }

    fn buttons_for(self, lang: UiLang) -> &'static [(ShelfButton, &'static str)] {
        use ShelfButton::*;
        match (self, lang) {
            (Self::Choose, UiLang::Zh) => &[
                (Cancel, "取消"),
                (ToggleFinished, "标为已读"),
                (Reset, "重置进度"),
                (Delete, "删除书籍"),
            ],
            (Self::Choose, UiLang::En) => &[
                (Cancel, "Cancel"),
                (ToggleFinished, "Mark Read"),
                (Reset, "Reset"),
                (Delete, "Delete"),
            ],
            (Self::Reset, UiLang::Zh) => &[(Cancel, "取消"), (Confirm, "确认重置")],
            (Self::Reset, UiLang::En) => &[(Cancel, "Cancel"), (Confirm, "Reset")],
            (Self::Delete, UiLang::Zh) => &[(Cancel, "取消"), (Confirm, "确认删除")],
            (Self::Delete, UiLang::En) => &[(Cancel, "Cancel"), (Confirm, "Delete")],
            (Self::Failed(_), UiLang::Zh) => &[(Cancel, "返回")],
            (Self::Failed(_), UiLang::En) => &[(Cancel, "Back")],
        }
    }
}

fn action_x(button: ShelfButton) -> usize {
    // Keep confirmation away from both first-tap targets.
    let index = match button {
        ShelfButton::Cancel => 0,
        ShelfButton::Confirm | ShelfButton::ToggleFinished => 1,
        ShelfButton::Reset => 2,
        ShelfButton::Delete => 3,
    };
    HOME_MARGIN_X + index * (ACTION_W + 28)
}

pub struct ShelfBookDetail<'a> {
    pub title: &'a str,
    pub author: Option<&'a str>,
    pub format: &'a str,
    pub folder: Option<&'a str>,
    pub chapters: usize,
    pub progress_pct: Option<u8>,
    pub finished: bool,
}

pub fn shelf_button_at(action: ShelfAction, x: usize, y: usize) -> Option<ShelfButton> {
    if !(ACTION_Y..ACTION_Y + ACTION_H).contains(&y) {
        return None;
    }
    action.buttons().iter().find_map(|&(button, _)| {
        (action_x(button)..action_x(button) + ACTION_W)
            .contains(&x)
            .then_some(button)
    })
}

pub struct HomeShelfRow {
    pub title: String,
    pub author: Option<String>,
    pub format: String,
    pub progress_pct: Option<u8>,
    pub finished: bool,
    pub cover_thumb: Option<(usize, usize, Vec<u8>)>,
}

pub struct HomeContext<'a> {
    pub lang: UiLang,
    pub recent_title: &'a str,
    pub recent_chapter: &'a str,
    pub recent_pct: u8,
    pub cover_thumb: Option<&'a (usize, usize, Vec<u8>)>,
    pub shelf_rows: &'a [HomeShelfRow],
    pub sort_label: &'static str,
    pub filter_label: &'static str,
    pub folder_label: Option<&'a str>,
    pub grid_mode: bool,
    pub action: Option<ShelfAction>,
    pub action_detail: Option<ShelfBookDetail<'a>>,
    pub shelf_page: usize,
    pub shelf_total_pages: usize,
    pub selected: usize,
    #[allow(dead_code)]
    pub preset_label: &'a str,
    pub font_label: &'a str,
    pub inverted: bool,
    pub device_status: DeviceStatus,
    pub clock_hm: (u8, u8),
    pub highlight_count: usize,
    pub bookmark_count: usize,
    pub stats_summary: Option<&'a str>,
}

#[allow(dead_code)]
fn draw_footer_nav_buttons(
    canvas: &mut GrayCanvas,
    total_pages: usize,
    back_label: &str,
    font: &mut FontFace,
) {
    draw_footer_nav_buttons_lang(canvas, total_pages, back_label, UiLang::Zh, font);
}

fn draw_footer_nav_buttons_lang(
    canvas: &mut GrayCanvas,
    total_pages: usize,
    back_label: &str,
    lang: UiLang,
    font: &mut FontFace,
) {
    if total_pages > 1 {
        let (px, pw) = footer_prev_rect();
        canvas.draw_rect_outline(px, FOOTER_BTN_Y, pw, FOOTER_BTN_H, 1, 0x88);
        draw_text_centered(
            canvas,
            tr(lang, "‹ 上页", "‹ Prev"),
            px as f32 + pw as f32 / 2.0,
            (FOOTER_BTN_Y + 35) as f32,
            22.0,
            0x22,
            1.1,
            font,
        );
        let (nx, nw) = footer_next_rect();
        canvas.draw_rect_outline(nx, FOOTER_BTN_Y, nw, FOOTER_BTN_H, 1, 0x88);
        draw_text_centered(
            canvas,
            tr(lang, "下页 ›", "Next ›"),
            nx as f32 + nw as f32 / 2.0,
            (FOOTER_BTN_Y + 35) as f32,
            22.0,
            0x22,
            1.1,
            font,
        );
    }
    let (bx, bw) = footer_back_rect();
    canvas.draw_rect_outline(bx, FOOTER_BTN_Y, bw, FOOTER_BTN_H, 1, 0x44);
    draw_text_centered(
        canvas,
        back_label,
        bx as f32 + bw as f32 / 2.0,
        (FOOTER_BTN_Y + 35) as f32,
        22.0,
        0x11,
        1.15,
        font,
    );
}

/// Crisp folded-paper dog-ear bookmark indicator in the top-right corner of the page canvas.
pub fn draw_dog_ear_bookmark(canvas: &mut GrayCanvas) {
    let cw = canvas.width();
    let size = 54usize;
    if cw <= size || canvas.height() <= size {
        return;
    }
    let x0 = cw - size;
    for y in 0..size {
        for dx in 0..size {
            let x = x0 + dx;
            if dx > y {
                // Upper-right outer cut triangle (shaded like dark backing).
                canvas.set_pixel(x, y, 0x22);
            } else {
                // Inner folded-down flap (white paper with crisp border).
                let on_edge = dx == 0 || y == size - 1 || dx == y || dx + 1 == y;
                canvas.set_pixel(x, y, if on_edge { 0x11 } else { 0xFF });
            }
        }
    }
}

/// Transient compact HUD pill toast (e.g., edge-swipe frontlight adjustment feedback).
pub fn draw_hud_toast(
    canvas: &mut GrayCanvas,
    text: &str,
    bar_pct: Option<u8>,
    font: &mut FontFace,
) {
    let cw = canvas.width();
    let box_w = if bar_pct.is_some() {
        400usize
    } else {
        280usize
    };
    let box_h = 68usize;
    let bx = cw.saturating_sub(box_w) / 2;
    let by = 66usize;
    canvas.fill_rect(bx, by, box_w, box_h, 0xFF);
    canvas.draw_rect_outline(bx, by, box_w, box_h, 2, 0x11);
    if let Some(pct) = bar_pct {
        draw_text_left(
            canvas,
            text,
            (bx + 24) as f32,
            (by + 43) as f32,
            24.0,
            0x11,
            1.15,
            font,
        );
        let bar_x = bx + 188;
        let bar_w = box_w - 212;
        let bar_y = by + 28;
        canvas.draw_rect_outline(bar_x, bar_y, bar_w, 12, 1, 0x44);
        let fill_w = (bar_w.saturating_sub(2) * pct.min(100) as usize) / 100;
        if fill_w > 0 {
            canvas.fill_rect(bar_x + 1, bar_y + 1, fill_w, 10, 0x11);
        }
    } else {
        draw_text_centered(
            canvas,
            text,
            bx as f32 + box_w as f32 / 2.0,
            (by + 43) as f32,
            24.0,
            0x11,
            1.15,
            font,
        );
    }
    canvas.quantize_16_levels();
}

pub fn render_home(ctx: &HomeContext<'_>, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;

    // Header.
    let lang = ctx.lang;
    draw_text_left(
        &mut canvas,
        tr(lang, "Folio · 素笺", "Folio"),
        margin_x as f32,
        128.0,
        52.0,
        0x00,
        1.2,
        font,
    );
    let mode_text = if ctx.inverted {
        tr(lang, "反色", "Dark")
    } else {
        tr(lang, "日间", "Light")
    };
    let bat_part = match ctx.device_status.battery_pct {
        Some(pct) => format!(
            " · {}{}%",
            if ctx.device_status.charging {
                tr(lang, "充电 ", "Chg ")
            } else {
                ""
            },
            pct
        ),
        None => String::new(),
    };
    let fl_part = match ctx.device_status.frontlight_pct {
        Some(pct) if pct > 0 => format!(" · {} {pct}%", tr(lang, "光", "BL")),
        _ => String::new(),
    };
    let header_meta = format!(
        "{:02}:{:02} · {} · {}{}{}",
        ctx.clock_hm.0, ctx.clock_hm.1, ctx.font_label, mode_text, bat_part, fl_part
    );
    let search_r = home_search_btn_rect();
    let meta_truncated = truncate_to_width(&header_meta, font, 21.0, 320.0);
    draw_text_right(
        &mut canvas,
        &meta_truncated,
        search_r.0 as f32 - 16.0,
        122.0,
        21.0,
        0x66,
        1.05,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        search_r.0,
        search_r.1,
        search_r.2,
        search_r.3,
        tr(lang, "搜书", "Find"),
        false,
        22.0,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        HOME_QUIT_BTN_X,
        HOME_QUIT_BTN_Y,
        HOME_QUIT_BTN_W,
        HOME_QUIT_BTN_H,
        tr(lang, "退出原厂", "Exit"),
        false,
        22.0,
        font,
    );
    canvas.draw_hline(margin_x, 158, inner_w, 2, 0x11);

    // Recent reading card (with optional 16-level dithered cover thumbnail on the left).
    let card_y = HOME_CARD_Y;
    let card_h = HOME_CARD_H;
    canvas.draw_rect_outline(margin_x, card_y, inner_w, card_h, 2, 0x11);
    if ctx.selected == 0 {
        canvas.fill_rect(margin_x, card_y, 10, card_h, 0x00);
    }

    let text_left_x = if let Some((tw, th, pixels)) = ctx.cover_thumb {
        let thumb_x = margin_x + 34;
        let thumb_y = card_y + (card_h.saturating_sub(*th)) / 2;
        canvas.blit_gray(thumb_x, thumb_y, *tw, *th, pixels);
        canvas.draw_rect_outline(thumb_x, thumb_y, *tw, *th, 1, 0x44);
        thumb_x + *tw + 38
    } else {
        margin_x + 42
    };
    let text_avail_w = (SCREEN_WIDTH - margin_x - 38).saturating_sub(text_left_x) as f32;

    draw_text_left(
        &mut canvas,
        tr(lang, "最近阅读", "Continue Reading"),
        text_left_x as f32,
        (card_y + 62) as f32,
        24.0,
        0x66,
        1.05,
        font,
    );
    draw_text_right(
        &mut canvas,
        &format!("{}%", ctx.recent_pct),
        right_x - 36.0,
        (card_y + 62) as f32,
        26.0,
        0x33,
        1.1,
        font,
    );
    let title = truncate_to_width(ctx.recent_title, font, 42.0, text_avail_w);
    draw_text_left(
        &mut canvas,
        &title,
        text_left_x as f32,
        (card_y + 132) as f32,
        42.0,
        0x00,
        1.2,
        font,
    );
    let chapter = truncate_to_width(ctx.recent_chapter, font, 28.0, text_avail_w);
    draw_text_left(
        &mut canvas,
        &chapter,
        text_left_x as f32,
        (card_y + 184) as f32,
        28.0,
        0x55,
        1.1,
        font,
    );
    let bar_w = (text_avail_w - 168.0).max(60.0) as usize;
    let bar_y = card_y + 216;
    canvas.fill_rect(text_left_x, bar_y, bar_w, 4, 0xDD);
    canvas.fill_rect(
        text_left_x,
        bar_y,
        (bar_w * ctx.recent_pct.min(100) as usize) / 100,
        4,
        0x11,
    );
    let cont_x = (SCREEN_WIDTH - margin_x - 180) as f32;
    draw_text_right(
        &mut canvas,
        tr(lang, "继续阅读 ›", "Resume ›"),
        right_x - 36.0,
        (bar_y + 9) as f32,
        22.0,
        0x11,
        1.15,
        font,
    );
    let _ = cont_x;

    // Local shelf header: title + format filter + grid/list toggle + sort + pager.
    let shelf_top = HOME_SHELF_TOP;
    draw_text_left(
        &mut canvas,
        tr(lang, "本地书架", "Library"),
        margin_x as f32,
        shelf_top as f32,
        26.0,
        0x66,
        1.05,
        font,
    );
    if let Some(folder_lbl) = ctx.folder_label {
        let fr = home_folder_btn_rect(ctx.shelf_total_pages);
        let active = folder_lbl != "全部目录" && folder_lbl != "All Folders";
        draw_pill_btn(
            &mut canvas,
            fr.0,
            fr.1,
            fr.2,
            fr.3,
            folder_lbl,
            active,
            19.0,
            font,
        );
    }
    let filter_r = home_filter_btn_rect(ctx.shelf_total_pages);
    let filter_active = ctx.filter_label != "全部" && ctx.filter_label != "All";
    draw_pill_btn(
        &mut canvas,
        filter_r.0,
        filter_r.1,
        filter_r.2,
        filter_r.3,
        ctx.filter_label,
        filter_active,
        21.0,
        font,
    );
    let view_r = home_view_btn_rect(ctx.shelf_total_pages);
    draw_pill_btn(
        &mut canvas,
        view_r.0,
        view_r.1,
        view_r.2,
        view_r.3,
        if ctx.grid_mode {
            tr(lang, "列表", "List")
        } else {
            tr(lang, "封面墙", "Covers")
        },
        ctx.grid_mode,
        21.0,
        font,
    );
    let sort_x = home_sort_x(ctx.shelf_total_pages);
    canvas.draw_rect_outline(sort_x, shelf_top - 37, HOME_SORT_W, 51, 1, 0x88);
    draw_text_centered(
        &mut canvas,
        &format!("{} · {}", tr(lang, "排序", "Sort"), ctx.sort_label),
        (sort_x + HOME_SORT_W / 2) as f32,
        shelf_top as f32 - 2.0,
        21.0,
        0x22,
        1.12,
        font,
    );
    if ctx.shelf_total_pages > 1 {
        let pager = match lang {
            UiLang::Zh => format!(
                "‹ 上页   {}/{}   下页 ›",
                ctx.shelf_page + 1,
                ctx.shelf_total_pages
            ),
            UiLang::En => format!(
                "‹ Prev   {}/{}   Next ›",
                ctx.shelf_page + 1,
                ctx.shelf_total_pages
            ),
        };
        draw_text_right(
            &mut canvas,
            &pager,
            right_x,
            shelf_top as f32,
            22.0,
            0x44,
            1.1,
            font,
        );
    }
    canvas.draw_hline(margin_x, HOME_SHELF_ROW_Y, inner_w, 1, 0xCC);

    let mut row_y = HOME_SHELF_ROW_Y;
    let row_h = HOME_SHELF_ROW_H;
    let page_start = ctx.shelf_page * HOME_SHELF_PAGE_SIZE;

    if ctx.grid_mode {
        for (slot, (local_idx, row)) in ctx
            .shelf_rows
            .iter()
            .enumerate()
            .skip(page_start)
            .take(HOME_SHELF_PAGE_SIZE)
            .enumerate()
        {
            let item_index = local_idx + 1;
            let is_selected = ctx.selected == item_index;
            let (cx, cy, cw, ch) = home_grid_card_rect(slot);
            canvas.fill_rect(cx, cy, cw, ch, 0xFC);
            canvas.draw_rect_outline(
                cx,
                cy,
                cw,
                ch,
                if is_selected { 2 } else { 1 },
                if is_selected { 0x00 } else { 0xCC },
            );

            // Hardcover book frame centered in upper card.
            let cover_w = 142usize;
            let cover_h = 186usize;
            let cover_x = cx + (cw.saturating_sub(cover_w)) / 2;
            let cover_y = cy + 16;
            if let Some((tw, th, ref pixels)) = row.cover_thumb {
                let bx = cover_x + (cover_w.saturating_sub(tw)) / 2;
                let by = cover_y + (cover_h.saturating_sub(th)) / 2;
                canvas.blit_gray(bx, by, tw, th, pixels);
                canvas.draw_rect_outline(bx, by, tw, th, 1, 0x33);
            } else {
                canvas.fill_rect(cover_x, cover_y, cover_w, cover_h, 0xF2);
                canvas.fill_rect(cover_x, cover_y, 8, cover_h, 0x33);
                canvas.draw_rect_outline(cover_x, cover_y, cover_w, cover_h, 1, 0x55);
                let ct = truncate_to_width(&row.title, font, 20.0, cover_w as f32 - 26.0);
                draw_text_centered(
                    &mut canvas,
                    &ct,
                    (cover_x + cover_w / 2 + 3) as f32,
                    (cover_y + 88) as f32,
                    20.0,
                    0x22,
                    1.15,
                    font,
                );
                draw_text_centered(
                    &mut canvas,
                    &row.format,
                    (cover_x + cover_w / 2 + 3) as f32,
                    (cover_y + 150) as f32,
                    17.0,
                    0x66,
                    1.05,
                    font,
                );
            }

            let disp = truncate_to_width(&row.title, font, 22.0, cw as f32 - 24.0);
            draw_text_centered(
                &mut canvas,
                &disp,
                (cx + cw / 2) as f32,
                (cy + 236) as f32,
                22.0,
                0x11,
                1.15,
                font,
            );
            let pct_label = row
                .progress_pct
                .map(|p| format!("{p}%"))
                .unwrap_or_else(|| row.format.clone());
            draw_text_left(
                &mut canvas,
                &pct_label,
                (cx + 16) as f32,
                (cy + ch - 20) as f32,
                18.0,
                0x66,
                1.05,
                font,
            );
            if item_index < ctx.shelf_rows.len() {
                draw_text_right(
                    &mut canvas,
                    tr(lang, "管理", "More"),
                    (cx + cw - 16) as f32,
                    (cy + ch - 20) as f32,
                    18.0,
                    0x44,
                    1.08,
                    font,
                );
            }
        }
        row_y = HOME_GRID_Y + HOME_GRID_ROWS * (HOME_GRID_CARD_H + HOME_GRID_GAP_Y);
    } else {
        for (local_idx, row) in ctx
            .shelf_rows
            .iter()
            .enumerate()
            .skip(page_start)
            .take(HOME_SHELF_PAGE_SIZE)
        {
            let item_index = local_idx + 1;
            let is_selected = ctx.selected == item_index;
            if is_selected {
                canvas.fill_rect(margin_x, row_y + 18, 6, row_h - 36, 0x00);
            }
            let text_x = (margin_x + if is_selected { 28 } else { 12 }) as f32;
            let label_w = HOME_MANAGE_X as f32 - 186.0 - text_x;
            let disp = truncate_to_width(&row.title, font, 32.0, label_w);
            draw_text_left(
                &mut canvas,
                &disp,
                text_x,
                (row_y + 44) as f32,
                32.0,
                if is_selected { 0x00 } else { 0x22 },
                1.15,
                font,
            );
            let pct_label = if row.finished {
                tr(lang, "已读完", "Done").to_string()
            } else {
                row.progress_pct
                    .map(|p| format!("{p}%"))
                    .unwrap_or_else(|| tr(lang, "未读", "New").to_string())
            };
            draw_text_right(
                &mut canvas,
                &pct_label,
                HOME_MANAGE_X as f32 - 32.0,
                (row_y + 44) as f32,
                24.0,
                if is_selected { 0x11 } else { 0x55 },
                1.05,
                font,
            );
            let badge = row.format.as_str();
            let badge_w = (measure_text_width(badge, font, 17.0) + 18.0).round() as usize;
            let badge_x = text_x.round() as usize;
            let badge_y = row_y + 58;
            canvas.draw_rect_outline(badge_x, badge_y, badge_w, 26, 1, 0xAA);
            draw_text_centered(
                &mut canvas,
                badge,
                badge_x as f32 + badge_w as f32 / 2.0,
                (badge_y + 19) as f32,
                17.0,
                0x44,
                1.05,
                font,
            );
            if let Some(author) = &row.author
                && !author.is_empty()
            {
                let auth_x = (badge_x + badge_w + 12) as f32;
                let auth_w = (label_w - (badge_w + 12) as f32).max(20.0);
                let sub_disp = truncate_to_width(author, font, 20.0, auth_w);
                draw_text_left(
                    &mut canvas,
                    &sub_disp,
                    auth_x,
                    (row_y + 78) as f32,
                    20.0,
                    0x77,
                    1.05,
                    font,
                );
            }
            let bar_x = HOME_MANAGE_X - 158;
            canvas.fill_rect(bar_x, row_y + 65, 126, 5, 0xDD);
            if let Some(pct) = row.progress_pct {
                canvas.fill_rect(bar_x, row_y + 65, 126 * pct as usize / 100, 5, 0x22);
            }
            if item_index < ctx.shelf_rows.len() {
                canvas.draw_rect_outline(HOME_MANAGE_X, row_y + 19, 100, 60, 1, 0xAA);
                draw_text_centered(
                    &mut canvas,
                    tr(lang, "管理", "More"),
                    (HOME_MANAGE_X + 50) as f32,
                    (row_y + 58) as f32,
                    23.0,
                    0x33,
                    1.1,
                    font,
                );
            }
            row_y += row_h;
            canvas.draw_hline(margin_x, row_y, inner_w, 1, 0xE0);
        }
    }

    if ctx.shelf_rows.len() <= 1 {
        draw_text_left(
            &mut canvas,
            tr(
                lang,
                "将 EPUB / PDF / CBZ / FB2 / MOBI / AZW3 / TXT / MD 拷入 folio/books/",
                "Copy EPUB / PDF / CBZ / FB2 / MOBI / AZW3 / TXT / MD to folio/books/",
            ),
            margin_x as f32,
            (row_y + 58) as f32,
            23.0,
            0x77,
            1.05,
            font,
        );
    }

    if let Some(action) = ctx.action {
        if let Some(ref d) = ctx.action_detail {
            let card_y = ACTION_Y.saturating_sub(154);
            let card_h = 138usize;
            canvas.fill_rect(margin_x, card_y, inner_w, card_h, 0xFA);
            canvas.draw_rect_outline(margin_x, card_y, inner_w, card_h, 2, 0x22);
            let dt = truncate_to_width(d.title, font, 28.0, inner_w as f32 - 48.0);
            draw_text_left(
                &mut canvas,
                &dt,
                (margin_x + 24) as f32,
                (card_y + 46) as f32,
                28.0,
                0x00,
                1.2,
                font,
            );
            let auth = d.author.unwrap_or("—");
            let prog = if d.finished {
                tr(lang, "已读完", "Finished").to_string()
            } else {
                d.progress_pct
                    .map(|p| format!("{p}%"))
                    .unwrap_or_else(|| tr(lang, "未读", "Unread").to_string())
            };
            let folder_part = d.folder.map(|f| format!(" · {f}")).unwrap_or_default();
            let meta = match lang {
                UiLang::Zh => format!(
                    "{auth} · {}{folder_part} · {} 章 · {prog}",
                    d.format, d.chapters
                ),
                UiLang::En => format!(
                    "{auth} · {}{folder_part} · {} ch · {prog}",
                    d.format, d.chapters
                ),
            };
            draw_text_left(
                &mut canvas,
                &truncate_to_width(&meta, font, 21.0, inner_w as f32 - 48.0),
                (margin_x + 24) as f32,
                (card_y + 98) as f32,
                21.0,
                0x55,
                1.08,
                font,
            );
        }
        let message = match action {
            ShelfAction::Choose => "",
            ShelfAction::Reset => tr(
                lang,
                "将从头开始阅读，保留书摘",
                "Reset progress (keep notes)",
            ),
            ShelfAction::Delete => tr(lang, "永久删除文件，保留书摘", "Delete file (keep notes)"),
            ShelfAction::Failed(reason) => reason,
        };
        draw_text_right(
            &mut canvas,
            message,
            right_x,
            (ACTION_Y + 50) as f32,
            24.0,
            0x11,
            1.15,
            font,
        );
        for &(button, default_label) in action.buttons_for(lang) {
            let label = match (
                button,
                ctx.action_detail.as_ref().is_some_and(|d| d.finished),
            ) {
                (ShelfButton::ToggleFinished, true) => tr(lang, "标为未读", "Unread"),
                _ => default_label,
            };
            let x = action_x(button);
            canvas.fill_rect(x, ACTION_Y, ACTION_W, ACTION_H, 0xFF);
            canvas.draw_rect_outline(x, ACTION_Y, ACTION_W, ACTION_H, 2, 0x44);
            draw_text_centered(
                &mut canvas,
                label,
                (x + ACTION_W / 2) as f32,
                (ACTION_Y + 50) as f32,
                24.0,
                0x11,
                1.15,
                font,
            );
        }
    }

    // Stats hint + touch-first 5-button bottom dock.
    let dock_rule_y = HOME_DOCK_Y - 22;
    canvas.draw_hline(margin_x, dock_rule_y, inner_w, 1, 0xBB);
    if ctx.action.is_none()
        && let Some(summary) = ctx.stats_summary
    {
        draw_text_left(
            &mut canvas,
            summary,
            margin_x as f32,
            (dock_rule_y - 16) as f32,
            21.0,
            0x66,
            1.05,
            font,
        );
    }
    let notes_label = if ctx.highlight_count + ctx.bookmark_count > 0 {
        format!(
            "{} · {}",
            tr(lang, "书摘", "Notes"),
            ctx.highlight_count + ctx.bookmark_count
        )
    } else {
        tr(lang, "书摘书签", "Notes").to_string()
    };
    let dock_labels = [
        tr(lang, "无线传书", "Wi-Fi Sync"),
        notes_label.as_str(),
        tr(lang, "文件管理", "Files"),
        tr(lang, "休眠看板", "Sleep"),
        tr(lang, "安卓系统", "Android"),
    ];
    for (idx, label) in dock_labels.into_iter().enumerate() {
        let (dx, dw) = home_dock_rect(idx);
        canvas.draw_rect_outline(dx, HOME_DOCK_Y, dw, HOME_DOCK_H, 1, 0x77);
        draw_text_centered(
            &mut canvas,
            label,
            dx as f32 + dw as f32 / 2.0,
            (HOME_DOCK_Y + 41) as f32,
            22.0,
            0x11,
            1.15,
            font,
        );
    }

    canvas.quantize_16_levels();
    canvas
}

#[derive(Debug, Clone, Copy)]
pub struct TocHeaderLayout {
    pub jump_rect: (usize, usize, usize, usize),
    pub search_rect: (usize, usize, usize, usize),
    pub aux_rect: Option<(usize, usize, usize, usize)>,
    pub fold_rect: Option<(usize, usize, usize, usize)>,
    pub title_max_w: f32,
}

pub fn toc_header_layout(has_hierarchy: bool, has_aux: bool) -> TocHeaderLayout {
    let y = TOC_JUMP_BTN_Y;
    let h = TOC_JUMP_BTN_H;
    let gap = 10usize;
    let jump_rect = (182, y, 88, h);
    let search_rect = (jump_rect.0 + jump_rect.2 + gap, y, 88, h);
    let mut next_x = search_rect.0 + search_rect.2 + gap;
    let aux_rect = if has_aux {
        let r = (next_x, y, 122, h);
        next_x += r.2 + gap;
        Some(r)
    } else {
        None
    };
    let fold_rect = if has_hierarchy {
        let r = (next_x, y, 128, h);
        next_x += r.2 + gap;
        Some(r)
    } else {
        None
    };
    let right_edge = SCREEN_WIDTH - HOME_MARGIN_X;
    let title_max_w = (right_edge.saturating_sub(next_x + 20) as f32).max(110.0);
    TocHeaderLayout {
        jump_rect,
        search_rect,
        aux_rect,
        fold_rect,
        title_max_w,
    }
}

pub fn rect_contains(r: (usize, usize, usize, usize), x: usize, y: usize) -> bool {
    (r.0..r.0 + r.2).contains(&x) && (r.1..r.1 + r.3).contains(&y)
}

#[allow(clippy::too_many_arguments, dead_code)]
pub fn render_toc(
    book: &Book,
    current_chapter: usize,
    selected: usize,
    progress_pct: u8,
    visible_rows: &[usize],
    collapsed: &std::collections::HashSet<usize>,
    hide_aux: bool,
    font: &mut FontFace,
) -> GrayCanvas {
    render_toc_lang(
        book,
        current_chapter,
        selected,
        progress_pct,
        visible_rows,
        collapsed,
        hide_aux,
        UiLang::Zh,
        font,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_toc_lang(
    book: &Book,
    current_chapter: usize,
    selected: usize,
    progress_pct: u8,
    visible_rows: &[usize],
    collapsed: &std::collections::HashSet<usize>,
    hide_aux: bool,
    lang: UiLang,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_edge = SCREEN_WIDTH - margin_x;
    let right_x = right_edge as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let sections = book.toc_section_indices();
    let has_hierarchy = !sections.is_empty();
    let has_aux = book.toc_has_auxiliary_rows();
    let layout = toc_header_layout(has_hierarchy, has_aux);

    draw_text_left(
        &mut canvas,
        tr(lang, "目录", "TOC"),
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        layout.jump_rect.0,
        layout.jump_rect.1,
        layout.jump_rect.2,
        layout.jump_rect.3,
        tr(lang, "跳章", "Go"),
        false,
        22.0,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        layout.search_rect.0,
        layout.search_rect.1,
        layout.search_rect.2,
        layout.search_rect.3,
        tr(lang, "搜书", "Find"),
        false,
        22.0,
        font,
    );
    if let Some(ar) = layout.aux_rect {
        draw_pill_btn(
            &mut canvas,
            ar.0,
            ar.1,
            ar.2,
            ar.3,
            if hide_aux {
                tr(lang, "只看正文", "Main Only")
            } else {
                tr(lang, "藏辅文", "Hide Aux")
            },
            hide_aux,
            21.0,
            font,
        );
    }
    if let Some(fr) = layout.fold_rect {
        let any_expanded = sections.iter().any(|s| !collapsed.contains(s));
        let fold_label = if any_expanded {
            tr(lang, "收起全卷", "Collapse")
        } else {
            tr(lang, "展开全卷", "Expand")
        };
        draw_pill_btn(
            &mut canvas,
            fr.0,
            fr.1,
            fr.2,
            fr.3,
            fold_label,
            false,
            21.0,
            font,
        );
    }

    let bk = truncate_to_width(&book.title, font, 23.0, layout.title_max_w);
    draw_text_right(&mut canvas, &bk, right_x, 118.0, 23.0, 0x66, 1.05, font);
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    let max_rows = TOC_MAX_ROWS;
    let safe_selected = if visible_rows.is_empty() {
        0
    } else {
        selected.min(visible_rows.len() - 1)
    };
    let page_start = (safe_selected / max_rows) * max_rows;
    let (row_y_start, row_h) = toc_row_metrics(has_hierarchy);

    // Sticky parent-book breadcrumb bar for anthologies and multi-volume books.
    if has_hierarchy {
        canvas.fill_rect(margin_x, TOC_BREADCRUMB_Y, inner_w, TOC_BREADCRUMB_H, 0xF4);
        let in_volume = visible_rows
            .get(page_start)
            .and_then(|&first_ch| book.toc_parent_of(first_ch));
        let root_count = book
            .chapters
            .iter()
            .enumerate()
            .filter(|&(i, c)| c.toc_level == 0 && book.toc_child_count(i) > 0)
            .count();
        let crumb_text = if let Some(parent_idx) = in_volume {
            if let Some(root_idx) = book.toc_root_of(parent_idx) {
                format!(
                    "{}{} › {}",
                    tr(lang, "当前：", "In: "),
                    book.chapters[root_idx].title,
                    book.chapters[parent_idx].title
                )
            } else {
                let child_count = book.toc_child_count(parent_idx);
                match lang {
                    UiLang::Zh => format!(
                        "当前书卷：{}（{} 章）",
                        book.chapters[parent_idx].title, child_count
                    ),
                    UiLang::En => format!(
                        "Volume: {} ({child_count} ch)",
                        book.chapters[parent_idx].title
                    ),
                }
            }
        } else {
            let shown = if root_count > 0 {
                root_count
            } else {
                sections.len()
            };
            match lang {
                UiLang::Zh => format!("合集目录 · 共 {shown} 部（点书名展开，展开后再点直达）"),
                UiLang::En => format!("Anthology · {shown} volumes (tap to expand)"),
            }
        };
        let hint_reserve = if in_volume.is_some() { 132.0 } else { 0.0 };
        let crumb_fit = truncate_to_width(
            &crumb_text,
            font,
            21.0,
            inner_w as f32 - 28.0 - hint_reserve,
        );
        draw_text_left(
            &mut canvas,
            &crumb_fit,
            (margin_x + 14) as f32,
            (TOC_BREADCRUMB_Y + 30) as f32,
            21.0,
            0x33,
            1.1,
            font,
        );
        if in_volume.is_some() {
            draw_text_right(
                &mut canvas,
                tr(lang, "收起回总览", "Overview"),
                (margin_x + inner_w - 14) as f32,
                (TOC_BREADCRUMB_Y + 30) as f32,
                20.0,
                0x55,
                1.08,
                font,
            );
        }
        canvas.draw_hline(
            margin_x,
            TOC_BREADCRUMB_Y + TOC_BREADCRUMB_H,
            inner_w,
            1,
            0xDD,
        );
    }

    let mut row_y = row_y_start;
    for (vis_idx, &ch_idx) in visible_rows
        .iter()
        .enumerate()
        .skip(page_start)
        .take(max_rows)
    {
        let chapter = &book.chapters[ch_idx];
        let is_selected = vis_idx == safe_selected;
        let is_current = ch_idx == current_chapter;
        let child_count = book.toc_child_count(ch_idx);
        let is_section = child_count > 0;
        let display_child_count = if hide_aux && is_section {
            (ch_idx + 1..ch_idx + 1 + child_count)
                .filter(|&ci| {
                    book.toc_child_count(ci) > 0
                        || ci == current_chapter
                        || !crate::book::is_auxiliary_matter_title(&book.chapters[ci].title)
                })
                .count()
        } else {
            child_count
        };
        let section_has_current = is_section && book.toc_section_contains(ch_idx, current_chapter);

        if is_section {
            let is_expanded = !collapsed.contains(&ch_idx);
            let is_sub_vol = chapter.toc_level > 0;
            let row_bg = if is_sub_vol { 0xF8 } else { 0xF2 };
            if is_sub_vol {
                canvas.fill_rect(margin_x + 22, row_y, 2, row_h, 0xCC);
                canvas.fill_rect(
                    margin_x + 42,
                    row_y + 1,
                    inner_w - 42,
                    row_h.saturating_sub(2),
                    row_bg,
                );
            } else {
                canvas.fill_rect(
                    margin_x,
                    row_y + 1,
                    inner_w,
                    row_h.saturating_sub(2),
                    row_bg,
                );
            }
            if is_selected {
                canvas.fill_rect(margin_x, row_y + 14, 6, row_h - 28, 0x00);
            }
            let base_indent = if is_sub_vol { 42 } else { 0 };
            let icon_cx = margin_x + base_indent + if is_selected { 28 } else { 20 };
            draw_triangle_icon(&mut canvas, icon_cx, row_y + row_h / 2, is_expanded, 0x11);

            let badge_reserve = TOC_ROW_TOGGLE_W + if section_has_current { 86 } else { 24 };
            let text_x = icon_cx + 22;
            let max_w = (right_edge - badge_reserve).saturating_sub(text_x) as f32;
            let title_size = if is_sub_vol { 27.0 } else { 30.0 };
            if let Some(sub) = book.toc_row_subtitle(ch_idx) {
                let label =
                    truncate_to_width(&chapter.title, font, title_size - 2.0, max_w.max(100.0));
                let sub_fit = truncate_to_width(&sub, font, 20.0, max_w.max(100.0));
                draw_text_left(
                    &mut canvas,
                    &label,
                    text_x as f32,
                    (row_y + 36) as f32,
                    title_size - 2.0,
                    0x00,
                    1.28,
                    font,
                );
                draw_text_left(
                    &mut canvas,
                    &sub_fit,
                    text_x as f32,
                    (row_y + 68) as f32,
                    20.0,
                    0x55,
                    1.08,
                    font,
                );
            } else {
                let label = truncate_to_width(&chapter.title, font, title_size, max_w.max(100.0));
                draw_text_left(
                    &mut canvas,
                    &label,
                    text_x as f32,
                    (row_y + row_h / 2 + 10) as f32,
                    title_size,
                    0x00,
                    if is_sub_vol { 1.24 } else { 1.32 },
                    font,
                );
            }
            if section_has_current {
                draw_text_right(
                    &mut canvas,
                    tr(lang, "当前", "Now"),
                    (right_edge - TOC_ROW_TOGGLE_W - 14) as f32,
                    (row_y + row_h / 2 + 8) as f32,
                    20.0,
                    0x22,
                    1.15,
                    font,
                );
            }
            let pill_x = right_edge - TOC_ROW_TOGGLE_W;
            let pill_y = row_y + (row_h - 46) / 2;
            let toggle_txt = match (lang, is_expanded) {
                (UiLang::Zh, true) => format!("{display_child_count}章 收起"),
                (UiLang::Zh, false) => format!("{display_child_count}章 展开"),
                (UiLang::En, true) => format!("{display_child_count} ▴"),
                (UiLang::En, false) => format!("{display_child_count} ▾"),
            };
            draw_pill_btn(
                &mut canvas,
                pill_x,
                pill_y,
                TOC_ROW_TOGGLE_W,
                46,
                &toggle_txt,
                is_expanded,
                20.0,
                font,
            );
        } else if chapter.toc_level > 0 {
            let level = chapter.toc_level.min(2) as usize;
            // Draw outer stem for level 2 as well so 3-level nesting reads like a tree.
            for d in 0..level {
                let sx = margin_x + 22 + d * 28;
                canvas.fill_rect(sx, row_y, 2, row_h, 0xCC);
            }
            let stem_x = margin_x + 22 + (level - 1) * 28;
            canvas.fill_rect(stem_x, row_y + row_h / 2, 16, 2, 0xCC);
            if is_selected {
                canvas.fill_rect(margin_x, row_y + 16, 6, row_h - 32, 0x00);
            }
            let text_x = stem_x + 26;
            let max_w = (right_edge - if is_current { 86 } else { 18 }).saturating_sub(text_x);
            let font_size = if level >= 2 { 26.0 } else { 28.0 };
            let is_aux = crate::book::is_auxiliary_matter_title(&chapter.title);
            if let Some(sub) = book.toc_row_subtitle(ch_idx) {
                let label = truncate_to_width(&chapter.title, font, font_size, max_w as f32);
                let sub_fit = truncate_to_width(
                    &sub,
                    font,
                    21.0,
                    (right_edge - 18).saturating_sub(text_x) as f32,
                );
                draw_text_left(
                    &mut canvas,
                    &label,
                    text_x as f32,
                    (row_y + 35) as f32,
                    font_size,
                    if is_selected || is_current {
                        0x00
                    } else if is_aux {
                        0x77
                    } else {
                        0x22
                    },
                    if is_current { 1.3 } else { 1.2 },
                    font,
                );
                draw_text_left(
                    &mut canvas,
                    &sub_fit,
                    text_x as f32,
                    (row_y + 68) as f32,
                    21.0,
                    0x66,
                    1.08,
                    font,
                );
            } else {
                let label = truncate_to_width(&chapter.title, font, font_size, max_w as f32);
                draw_text_left(
                    &mut canvas,
                    &label,
                    text_x as f32,
                    (row_y + row_h / 2 + 10) as f32,
                    font_size,
                    if is_selected || is_current {
                        0x00
                    } else if is_aux {
                        0x77
                    } else {
                        0x33
                    },
                    if is_current { 1.28 } else { 1.12 },
                    font,
                );
            }
            if is_current {
                draw_text_right(
                    &mut canvas,
                    tr(lang, "当前", "Now"),
                    right_x - 8.0,
                    (row_y + 34) as f32,
                    21.0,
                    0x22,
                    1.1,
                    font,
                );
            }
        } else {
            if is_selected {
                canvas.fill_rect(margin_x, row_y + 18, 6, row_h - 36, 0x00);
            }
            let text_x = margin_x + if is_selected { 28 } else { 12 };
            let max_w = (right_edge - if is_current { 92 } else { 18 }).saturating_sub(text_x);
            if let Some(sub) = book.toc_row_subtitle(ch_idx) {
                let label = truncate_to_width(&chapter.title, font, 30.0, max_w as f32);
                let sub_fit = truncate_to_width(
                    &sub,
                    font,
                    21.0,
                    (right_edge - 18).saturating_sub(text_x) as f32,
                );
                draw_text_left(
                    &mut canvas,
                    &label,
                    text_x as f32,
                    (row_y + 36) as f32,
                    30.0,
                    if is_selected || is_current {
                        0x00
                    } else {
                        0x22
                    },
                    1.26,
                    font,
                );
                draw_text_left(
                    &mut canvas,
                    &sub_fit,
                    text_x as f32,
                    (row_y + 69) as f32,
                    21.0,
                    0x66,
                    1.08,
                    font,
                );
            } else {
                let font_size = 33.0;
                let label = truncate_to_width(&chapter.title, font, font_size, max_w as f32);
                draw_text_left(
                    &mut canvas,
                    &label,
                    text_x as f32,
                    (row_y + row_h / 2 + 12) as f32,
                    font_size,
                    if is_selected || is_current {
                        0x00
                    } else {
                        0x44
                    },
                    if is_current || has_hierarchy {
                        1.26
                    } else {
                        1.15
                    },
                    font,
                );
            }
            if is_current {
                draw_text_right(
                    &mut canvas,
                    tr(lang, "当前", "Now"),
                    right_x - 8.0,
                    (row_y + 36) as f32,
                    22.0,
                    0x33,
                    1.05,
                    font,
                );
            }
        }
        row_y += row_h;
        canvas.draw_hline(margin_x, row_y, inner_w, 1, 0xE2);
    }

    // Progress quick-jump scrubber pills.
    draw_text_left(
        &mut canvas,
        tr(lang, "快速跳转", "Jump To"),
        margin_x as f32,
        (TOC_SCRUB_Y + 42) as f32,
        24.0,
        0x55,
        1.1,
        font,
    );
    let strip_x = margin_x + 150;
    let strip_w = (SCREEN_WIDTH - margin_x).saturating_sub(strip_x);
    let gap = 16usize;
    let pill_w =
        (strip_w.saturating_sub(gap * (TOC_SCRUB_STOPS.len() - 1))) / TOC_SCRUB_STOPS.len();
    let closest_idx = TOC_SCRUB_STOPS
        .iter()
        .enumerate()
        .min_by_key(|(_, s)| s.abs_diff(progress_pct))
        .map(|(i, _)| i)
        .unwrap_or(0);
    for (idx, stop) in TOC_SCRUB_STOPS.iter().enumerate() {
        let px = strip_x + idx * (pill_w + gap);
        let is_near = idx == closest_idx;
        canvas.draw_rect_outline(
            px,
            TOC_SCRUB_Y,
            pill_w,
            TOC_SCRUB_H,
            if is_near { 2 } else { 1 },
            if is_near { 0x00 } else { 0xBB },
        );
        draw_text_centered(
            &mut canvas,
            &format!("{stop}%"),
            px as f32 + pill_w as f32 / 2.0,
            (TOC_SCRUB_Y + 43) as f32,
            24.0,
            if is_near { 0x00 } else { 0x44 },
            if is_near { 1.2 } else { 1.05 },
            font,
        );
    }

    let footer_y = SCREEN_HEIGHT - 122;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    let total_toc_pages = visible_rows.len().max(1).div_ceil(max_rows);
    let cur_toc_page = (safe_selected / max_rows) + 1;
    let footer_left = match (lang, has_hierarchy, total_toc_pages > 1) {
        (UiLang::Zh, true, true) => format!(
            "共 {} 部 · {} 章 · 当前 {}% · 第 {}/{} 页",
            sections.len(),
            book.chapters.len(),
            progress_pct,
            cur_toc_page,
            total_toc_pages
        ),
        (UiLang::Zh, true, false) => format!(
            "共 {} 部 · {} 章 · 当前 {}%",
            sections.len(),
            book.chapters.len(),
            progress_pct
        ),
        (UiLang::Zh, false, true) => format!(
            "共 {} 章 · 当前 {}% · 第 {}/{} 页",
            book.chapters.len(),
            progress_pct,
            cur_toc_page,
            total_toc_pages
        ),
        (UiLang::Zh, false, false) => {
            format!("共 {} 章 · 当前 {}%", book.chapters.len(), progress_pct)
        }
        (UiLang::En, true, true) => format!(
            "{} vol · {} ch · {}% · {}/{}",
            sections.len(),
            book.chapters.len(),
            progress_pct,
            cur_toc_page,
            total_toc_pages
        ),
        (UiLang::En, true, false) => format!(
            "{} vol · {} ch · {}%",
            sections.len(),
            book.chapters.len(),
            progress_pct
        ),
        (UiLang::En, false, true) => format!(
            "{} ch · {}% · {}/{}",
            book.chapters.len(),
            progress_pct,
            cur_toc_page,
            total_toc_pages
        ),
        (UiLang::En, false, false) => format!("{} ch · {}%", book.chapters.len(), progress_pct),
    };
    draw_text_left(
        &mut canvas,
        &footer_left,
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x66,
        1.05,
        font,
    );
    draw_footer_nav_buttons_lang(
        &mut canvas,
        total_toc_pages,
        tr(lang, "返回阅读", "Back"),
        lang,
        font,
    );

    canvas.quantize_16_levels();
    canvas
}

pub const FONT_ROW_Y: usize = 188;
pub const FONT_ROW_H: usize = 132;
pub const FONT_MAX_ROWS: usize = 8;

pub struct FontPickerRow<'a> {
    pub label: &'a str,
    pub style_hint: &'a str,
    pub source_tag: &'a str,
    pub is_current: bool,
}

#[allow(dead_code)]
pub fn render_font_picker(
    rows: &[FontPickerRow<'_>],
    current_label: &str,
    selected: usize,
    font: &mut FontFace,
) -> GrayCanvas {
    render_font_picker_lang(rows, current_label, selected, UiLang::Zh, font)
}

pub fn render_font_picker_lang(
    rows: &[FontPickerRow<'_>],
    current_label: &str,
    selected: usize,
    lang: UiLang,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;

    draw_text_left(
        &mut canvas,
        tr(lang, "选择字体", "Fonts"),
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    let cur_info = truncate_to_width(
        &format!("{} · {current_label}", tr(lang, "当前", "Active")),
        font,
        24.0,
        inner_w as f32 * 0.56,
    );
    draw_text_right(
        &mut canvas,
        &cur_info,
        right_x,
        120.0,
        24.0,
        0x55,
        1.05,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    let max_rows = FONT_MAX_ROWS;
    let total_pages = rows.len().max(1).div_ceil(max_rows);
    let safe_selected = if rows.is_empty() {
        0
    } else {
        selected.min(rows.len() - 1)
    };
    let page_start = (safe_selected / max_rows) * max_rows;
    let cur_page = (safe_selected / max_rows) + 1;

    if rows.is_empty() {
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "未找到可用字体，请将 .ttf 放入 folio/fonts/",
                "No fonts found. Copy .ttf files into folio/fonts/",
            ),
            SCREEN_WIDTH as f32 / 2.0,
            660.0,
            28.0,
            0x55,
            1.1,
            font,
        );
    } else {
        let mut row_y = FONT_ROW_Y;
        let badge_w = 148usize;
        let badge_h = 54usize;
        let badge_x = SCREEN_WIDTH - margin_x - badge_w;
        for (idx, row) in rows.iter().enumerate().skip(page_start).take(max_rows) {
            let is_selected = idx == safe_selected;
            if is_selected {
                canvas.fill_rect(margin_x, row_y + 18, 6, FONT_ROW_H - 36, 0x00);
            }
            let text_x = (margin_x + if is_selected { 28 } else { 12 }) as f32;
            let name = truncate_to_width(row.label, font, 34.0, inner_w as f32 - 230.0);
            draw_text_left(
                &mut canvas,
                &name,
                text_x,
                (row_y + 54) as f32,
                34.0,
                if is_selected || row.is_current {
                    0x00
                } else {
                    0x22
                },
                if row.is_current { 1.25 } else { 1.15 },
                font,
            );
            let sub = if row.source_tag == "系统内置" && row.style_hint.contains("内置") {
                row.style_hint.to_string()
            } else {
                format!("{} · {}", row.style_hint, row.source_tag)
            };
            let sub_disp = truncate_to_width(&sub, font, 22.0, inner_w as f32 - 230.0);
            draw_text_left(
                &mut canvas,
                &sub_disp,
                text_x,
                (row_y + 98) as f32,
                22.0,
                0x55,
                1.05,
                font,
            );
            if row.is_current {
                draw_pill_btn(
                    &mut canvas,
                    badge_x,
                    row_y + 37,
                    badge_w,
                    badge_h,
                    tr(lang, "当前使用", "Active"),
                    true,
                    22.0,
                    font,
                );
            } else if is_selected {
                draw_pill_btn(
                    &mut canvas,
                    badge_x,
                    row_y + 37,
                    badge_w,
                    badge_h,
                    tr(lang, "点按选用", "Use"),
                    false,
                    21.0,
                    font,
                );
            }
            row_y += FONT_ROW_H;
            canvas.draw_hline(margin_x, row_y, inner_w, 1, 0xE2);
        }
    }

    let footer_y = SCREEN_HEIGHT - 122;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    let footer_left = match (lang, total_pages > 1) {
        (UiLang::Zh, true) => format!(
            "共 {} 款字体 · 第 {}/{} 页",
            rows.len(),
            cur_page,
            total_pages
        ),
        (UiLang::Zh, false) => format!("共 {} 款字体 · 点按即切", rows.len()),
        (UiLang::En, true) => format!("{} fonts · {cur_page}/{total_pages}", rows.len()),
        (UiLang::En, false) => format!("{} fonts · tap to apply", rows.len()),
    };
    draw_text_left(
        &mut canvas,
        &footer_left,
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x66,
        1.05,
        font,
    );
    draw_footer_nav_buttons_lang(
        &mut canvas,
        total_pages,
        tr(lang, "返回菜单", "Back"),
        lang,
        font,
    );

    canvas.quantize_16_levels();
    canvas
}

#[allow(dead_code)]
pub fn render_toc_jump(book: &Book, digits: &str, font: &mut FontFace) -> GrayCanvas {
    render_toc_jump_lang(book, digits, UiLang::Zh, font)
}

pub fn render_toc_jump_lang(
    book: &Book,
    digits: &str,
    lang: UiLang,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        tr(lang, "跳转章节", "Go to Chapter"),
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    draw_text_right(
        &mut canvas,
        &match lang {
            UiLang::Zh => format!("共 {} 章", book.chapters.len()),
            UiLang::En => format!("{} chapters", book.chapters.len()),
        },
        right_x,
        120.0,
        24.0,
        0x66,
        1.05,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    let box_x = KEYPAD_X;
    let box_w = KEYPAD_BTN_W * 3 + KEYPAD_GAP * 2;
    let box_y = 228usize;
    let box_h = 112usize;
    canvas.draw_rect_outline(box_x, box_y, box_w, box_h, 2, 0x11);
    let display_digits = if digits.is_empty() {
        tr(lang, "输入章节序号", "Chapter #")
    } else {
        digits
    };
    let num_color = if digits.is_empty() { 0x88 } else { 0x00 };
    let num_size = if digits.is_empty() { 34.0 } else { 62.0 };
    draw_text_centered(
        &mut canvas,
        display_digits,
        center_x,
        (box_y + if digits.is_empty() { 68 } else { 78 }) as f32,
        num_size,
        num_color,
        1.2,
        font,
    );

    let preview = match digits.parse::<usize>() {
        Ok(n) if n >= 1 && n <= book.chapters.len() => {
            truncate_to_width(&book.chapters[n - 1].title, font, 28.0, box_w as f32)
        }
        Ok(0) => tr(
            lang,
            "请输入 1 到总章数之间的编号",
            "Enter a number from 1 to max",
        )
        .to_string(),
        Ok(_) => match lang {
            UiLang::Zh => format!("超出范围（1 – {}）", book.chapters.len()),
            UiLang::En => format!("Out of range (1 – {})", book.chapters.len()),
        },
        Err(_) => tr(
            lang,
            "点按下方数字键直达指定章节",
            "Tap digits below to jump directly",
        )
        .to_string(),
    };
    draw_text_centered(
        &mut canvas,
        &preview,
        center_x,
        (box_y + box_h + 62) as f32,
        26.0,
        0x55,
        1.1,
        font,
    );

    let labels = [
        ["1", "2", "3"],
        ["4", "5", "6"],
        ["7", "8", "9"],
        [tr(lang, "退格", "Del"), "0", tr(lang, "跳转", "Go")],
    ];
    for (r, row) in labels.iter().enumerate() {
        for (c, label) in row.iter().enumerate() {
            let x = KEYPAD_X + c * (KEYPAD_BTN_W + KEYPAD_GAP);
            let y = KEYPAD_Y + r * (KEYPAD_BTN_H + KEYPAD_GAP);
            let is_go = r == 3 && c == 2;
            if is_go {
                canvas.fill_rect(x, y, KEYPAD_BTN_W, KEYPAD_BTN_H, 0x11);
            } else {
                canvas.draw_rect_outline(x, y, KEYPAD_BTN_W, KEYPAD_BTN_H, 2, 0x66);
            }
            draw_text_centered(
                &mut canvas,
                label,
                x as f32 + KEYPAD_BTN_W as f32 / 2.0,
                (y + if r == 3 && c != 1 { 76 } else { 82 }) as f32,
                if r == 3 && c != 1 { 32.0 } else { 48.0 },
                if is_go { 0xFF } else { 0x11 },
                1.2,
                font,
            );
        }
    }

    let footer_y = TRANSFER_FOOTER_Y;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    draw_text_left(
        &mut canvas,
        tr(
            lang,
            "输入章号后轻触「跳转」直达",
            "Tap Go after entering a chapter #",
        ),
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x66,
        1.05,
        font,
    );
    draw_footer_nav_buttons_lang(&mut canvas, 1, tr(lang, "返回目录", "Back"), lang, font);
    let _ = right_x;

    canvas.quantize_16_levels();
    canvas
}

pub fn render_dictionary(ctx: &DictContext<'_>, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let lang = ctx.lang;
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        tr(lang, "离线词典", "Dictionary"),
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    let active_word = ctx
        .terms
        .get(ctx.selected_term)
        .map(String::as_str)
        .unwrap_or(tr(lang, "未选词", "None"));
    let right_lbl = truncate_to_width(active_word, font, 26.0, inner_w as f32 * 0.5);
    draw_text_right(
        &mut canvas,
        &right_lbl,
        right_x,
        120.0,
        26.0,
        0x44,
        1.1,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    let btn_w = (inner_w - DICT_TERM_GAP * (DICT_TERM_COLS - 1)) / DICT_TERM_COLS;
    let max_terms = DICT_TERM_COLS * DICT_TERM_MAX_ROWS;
    for (idx, term) in ctx.terms.iter().take(max_terms).enumerate() {
        let r = idx / DICT_TERM_COLS;
        let c = idx % DICT_TERM_COLS;
        let x = HOME_MARGIN_X + c * (btn_w + DICT_TERM_GAP);
        let y = DICT_TERM_Y + r * (DICT_TERM_H + DICT_TERM_GAP);
        let is_sel = idx == ctx.selected_term;
        if is_sel {
            canvas.fill_rect(x, y, btn_w, DICT_TERM_H, 0x11);
        } else {
            canvas.draw_rect_outline(x, y, btn_w, DICT_TERM_H, 1, 0x99);
        }
        let disp = truncate_to_width(term, font, 24.0, btn_w as f32 - 20.0);
        draw_text_centered(
            &mut canvas,
            &disp,
            x as f32 + btn_w as f32 / 2.0,
            (y + 37) as f32,
            24.0,
            if is_sel { 0xFF } else { 0x22 },
            1.15,
            font,
        );
    }

    let rows_used = ctx
        .terms
        .len()
        .min(max_terms)
        .div_ceil(DICT_TERM_COLS)
        .max(1);
    let body_rule_y = DICT_TERM_Y + rows_used * (DICT_TERM_H + DICT_TERM_GAP) + 18;
    canvas.draw_hline(margin_x, body_rule_y, inner_w, 1, 0xBB);

    if !ctx.has_dicts {
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "尚未安装 StarDict 离线词典",
                "No StarDict dictionaries installed",
            ),
            center_x,
            (body_rule_y + 150) as f32,
            32.0,
            0x44,
            1.15,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "可在无线伴侣「文件」页上传 .ifo / .idx(.gz) / .dict(.dz) 至 folio/dicts/",
                "Upload .ifo / .idx(.gz) / .dict(.dz) to folio/dicts/ via Wi-Fi Sync",
            ),
            center_x,
            (body_rule_y + 210) as f32,
            22.0,
            0x66,
            1.05,
            font,
        );
    } else if ctx.hits.is_empty() {
        draw_text_centered(
            &mut canvas,
            &match lang {
                UiLang::Zh => format!("未找到「{active_word}」的释义"),
                UiLang::En => format!("No entry found for \"{active_word}\""),
            },
            center_x,
            (body_rule_y + 150) as f32,
            30.0,
            0x55,
            1.1,
            font,
        );
    } else {
        let mut cy = body_rule_y + 58;
        let max_y = TRANSFER_FOOTER_Y - 30;
        for hit in ctx.hits {
            if cy >= max_y {
                break;
            }
            let head = truncate_to_width(
                &format!("{}  ·  {}", hit.word, hit.dict_name),
                font,
                28.0,
                inner_w as f32,
            );
            draw_text_left(
                &mut canvas,
                &head,
                margin_x as f32,
                cy as f32,
                28.0,
                0x00,
                1.2,
                font,
            );
            cy += 44;
            for para in hit.definition.lines() {
                let lines = wrap_ui_lines(para, font, 26.0, inner_w as f32, 6);
                for line in lines {
                    if cy >= max_y {
                        break;
                    }
                    draw_text_left(
                        &mut canvas,
                        &line,
                        margin_x as f32,
                        cy as f32,
                        26.0,
                        0x22,
                        1.1,
                        font,
                    );
                    cy += 40;
                }
            }
            cy += 24;
            if cy < max_y {
                canvas.draw_hline(margin_x, cy - 12, inner_w, 1, 0xE2);
            }
        }
    }

    let footer_y = TRANSFER_FOOTER_Y;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    draw_text_left(
        &mut canvas,
        tr(
            lang,
            "点选词条或用翻页键切换查询",
            "Tap a term or press PagePress to switch",
        ),
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x66,
        1.05,
        font,
    );
    draw_footer_nav_buttons_lang(&mut canvas, 1, tr(lang, "返回阅读", "Back"), lang, font);
    let _ = right_x;

    canvas.quantize_16_levels();
    canvas
}

/// `[cancel, dict, search, save]` button rects `(x, w)` for `render_selection` & `handle_tap`.
pub fn select_bar_rects(canvas_w: usize) -> [(usize, usize); 4] {
    let cancel_w = 128usize;
    let dict_w = 128usize;
    let search_w = 148usize;
    let save_w = SELECT_BUTTON_W;
    let gap = 12usize;
    let cancel_x = HOME_MARGIN_X;
    let dict_x = cancel_x + cancel_w + gap;
    let search_x = dict_x + dict_w + gap;
    let save_x = canvas_w.saturating_sub(HOME_MARGIN_X + save_w);
    [
        (cancel_x, cancel_w),
        (dict_x, dict_w),
        (search_x, search_w),
        (save_x, save_w),
    ]
}

pub fn select_sentence_pill_rect(canvas_w: usize, canvas_h: usize) -> (usize, usize, usize, usize) {
    let w = 220usize;
    let h = 50usize;
    let x = canvas_w.saturating_sub(HOME_MARGIN_X + w);
    let y = canvas_h.saturating_sub(176);
    (x, y, w, h)
}

#[allow(dead_code)]
pub fn render_selection(
    canvas: &mut GrayCanvas,
    page: &crate::layout::Page,
    selected: usize,
    margin: usize,
    font: &mut FontFace,
) {
    render_selection_full(canvas, page, selected, margin, UiLang::Zh, None, None, font);
}

#[allow(dead_code)]
pub fn render_selection_lang(
    canvas: &mut GrayCanvas,
    page: &crate::layout::Page,
    selected: usize,
    margin: usize,
    lang: UiLang,
    font: &mut FontFace,
) {
    render_selection_full(canvas, page, selected, margin, lang, None, None, font);
}

#[allow(clippy::too_many_arguments)]
pub fn render_selection_full(
    canvas: &mut GrayCanvas,
    page: &crate::layout::Page,
    selected: usize,
    margin: usize,
    lang: UiLang,
    sentence_label: Option<&str>,
    sentence_preview: Option<&str>,
    font: &mut FontFace,
) {
    let cw = canvas.width();
    let ch = canvas.height();
    let select_y = ch.saturating_sub(117);
    let region = page.paragraphs.get(selected);
    if let Some(r) = region {
        let x = margin.saturating_sub(24);
        let y = r.top.saturating_sub(7);
        let h = r.bottom + 7 - y;
        canvas.draw_rect_outline(x, y, cw.saturating_sub(x * 2), h, 2, 0x22);
        canvas.fill_rect(x, y, 8, h, 0x11);
    }
    if region.is_some()
        && let Some(slbl) = sentence_label
    {
        let strip_y = ch.saturating_sub(186);
        canvas.fill_rect(0, strip_y, cw, 69, 0xFA);
        canvas.draw_hline(0, strip_y, cw, 1, 0xCC);
        let pill = select_sentence_pill_rect(cw, ch);
        if let Some(prev) = sentence_preview {
            let max_w = pill.0.saturating_sub(HOME_MARGIN_X + 20) as f32;
            let fit = truncate_to_width(prev, font, 21.0, max_w.max(80.0));
            draw_text_left(
                canvas,
                &fit,
                HOME_MARGIN_X as f32,
                (strip_y + 42) as f32,
                21.0,
                0x22,
                1.1,
                font,
            );
        }
        draw_pill_btn(
            canvas,
            pill.0,
            pill.1,
            pill.2,
            pill.3,
            slbl,
            sentence_preview.is_some(),
            20.0,
            font,
        );
    }
    canvas.fill_rect(0, select_y, cw, ch.saturating_sub(select_y), 0xFF);
    let label = if region.is_some() {
        match lang {
            UiLang::Zh => format!("选段 {} / {}", selected + 1, page.paragraphs.len()),
            UiLang::En => format!("Para {} / {}", selected + 1, page.paragraphs.len()),
        }
    } else {
        tr(lang, "此页没有可摘录的段落", "No selectable paragraphs").to_string()
    };
    draw_text_centered(
        canvas,
        &label,
        (cw / 2 + 64) as f32,
        (select_y + 61) as f32,
        22.0,
        0x22,
        1.15,
        font,
    );
    let rects = select_bar_rects(cw);
    for (idx, ((x, w), text, active)) in [
        (rects[0], tr(lang, "取消", "Cancel"), false),
        (rects[1], tr(lang, "查词", "Dict"), false),
        (rects[2], tr(lang, "全书搜", "Search"), false),
        (rects[3], tr(lang, "保存整段", "Save"), true),
    ]
    .into_iter()
    .enumerate()
    {
        if idx > 0 && region.is_none() {
            continue;
        }
        if active {
            canvas.fill_rect(x, select_y + 12, w, 76, 0x11);
        } else {
            canvas.draw_rect_outline(x, select_y + 12, w, 76, 2, 0x33);
        }
        draw_text_centered(
            canvas,
            text,
            x as f32 + w as f32 / 2.0,
            (select_y + 60) as f32,
            24.0,
            if active { 0xFF } else { 0x11 },
            1.15,
            font,
        );
    }
    canvas.quantize_16_levels();
}

pub struct MenuOverlay<'a> {
    pub lang: UiLang,
    pub tab: MenuTab,
    #[allow(dead_code)]
    pub selected: usize,
    pub clock_hm: (u8, u8),
    pub book_title: &'a str,
    #[allow(dead_code)]
    pub chapter_title: &'a str,
    pub chapter_index: usize,
    pub chapter_count: usize,
    pub progress_pct: u8,
    pub is_bookmarked: bool,
    pub can_jump_back: bool,
    pub highlight_count: usize,
    pub bookmark_count: usize,
    pub preset_label: &'a str,
    pub font_size_px: u16,
    pub font_label: &'a str,
    pub line_height_ratio: f32,
    pub page_margin: &'static str,
    pub ink_gamma: f32,
    pub inverted: bool,
    pub landscape: bool,
    pub comic_split_spreads: bool,
    pub manga_rtl: bool,
    pub footer_tap_cycles: bool,
    pub full_refresh_every: usize,
    pub partial_waveform_label: &'static str,
    pub page_turn_anim_label: &'static str,
    pub tap_zone_mode: TapZoneMode,
    pub left_handed: bool,
    pub edge_brightness: bool,
    pub auto_crop_margins: bool,
    pub haptic_strength_label: &'static str,
    pub haptic_enabled: bool,
    pub eco_mode: bool,
    pub footer_mode_label: &'static str,
    pub standby_mode_label: &'a str,
    pub auto_frontlight: bool,
    pub idle_standby_secs: u64,
    #[allow(dead_code)]
    pub auto_wifi_off: bool,
    pub wifi_enabled: Option<bool>,
    pub wifi_ssid: Option<&'a str>,
    pub device_status: DeviceStatus,
    pub today_mins: u32,
    pub today_pages: u32,
    pub streak_days: u32,
    pub total_pages: u64,
    pub pages_per_hour: Option<u32>,
    pub chapter_rem_mins: usize,
}

#[allow(clippy::too_many_arguments)]
fn draw_pill_btn(
    canvas: &mut GrayCanvas,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    label: &str,
    active: bool,
    font_size: f32,
    font: &mut FontFace,
) {
    if active {
        canvas.fill_rect(x, y, w, h, 0x11);
    } else {
        canvas.draw_rect_outline(x, y, w, h, 1, 0x77);
    }
    let disp = truncate_to_width(label, font, font_size, (w as f32 - 14.0).max(20.0));
    draw_text_centered(
        canvas,
        &disp,
        x as f32 + w as f32 / 2.0,
        (y + h / 2 + 8) as f32,
        font_size,
        if active { 0xFF } else { 0x22 },
        1.12,
        font,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_stepper(
    canvas: &mut GrayCanvas,
    minus_x: usize,
    y: usize,
    h: usize,
    value: &str,
    font: &mut FontFace,
) {
    let btn_w = 70usize;
    let val_w = 112usize;
    let plus_x = minus_x + btn_w + val_w;
    draw_pill_btn(canvas, minus_x, y, btn_w, h, "−", false, 28.0, font);
    draw_text_centered(
        canvas,
        value,
        (minus_x + btn_w + val_w / 2) as f32,
        (y + h / 2 + 8) as f32,
        24.0,
        0x11,
        1.15,
        font,
    );
    draw_pill_btn(canvas, plus_x, y, btn_w, h, "+", false, 28.0, font);
}

pub fn render_reader_menu_overlay(
    canvas: &mut GrayCanvas,
    menu: &MenuOverlay<'_>,
    font: &mut FontFace,
) {
    let lang = menu.lang;
    let pad = MENU_PAD_X;
    let right_x = (SCREEN_WIDTH - pad) as f32;
    let inner_w = SCREEN_WIDTH - pad * 2;

    // --- 1. Top Quick-Action Bar (y = 0..180) ---
    canvas.fill_rect(0, 0, SCREEN_WIDTH, MENU_TOP_H, 0xFF);
    draw_pill_btn(
        canvas,
        pad,
        20,
        150,
        56,
        tr(lang, "‹ 书架", "‹ Library"),
        false,
        23.0,
        font,
    );

    let title = truncate_to_width(menu.book_title, font, 26.0, 460.0);
    draw_text_centered(
        canvas,
        &title,
        SCREEN_WIDTH as f32 / 2.0,
        56.0,
        26.0,
        0x00,
        1.2,
        font,
    );

    let bat_txt = match menu.device_status.battery_pct {
        Some(pct) => format!(" · {pct}%"),
        None => String::new(),
    };
    let fl_txt = match menu.device_status.frontlight_pct {
        Some(pct) if pct > 0 => format!(" · {} {pct}%", tr(lang, "光", "BL")),
        _ => String::new(),
    };
    let status = format!(
        "{:02}:{:02}{}{}",
        menu.clock_hm.0, menu.clock_hm.1, bat_txt, fl_txt
    );
    draw_text_right(canvas, &status, right_x, 56.0, 22.0, 0x44, 1.1, font);

    let third_label = if menu.is_bookmarked {
        tr(lang, "已加书签", "Bookmarked")
    } else {
        tr(lang, "折角书签", "Bookmark")
    };
    let fourth_label = if menu.can_jump_back {
        tr(lang, "‹ 跳回", "‹ Jump Back").to_string()
    } else if menu.highlight_count + menu.bookmark_count > 0 {
        format!(
            "{} {}",
            tr(lang, "书摘", "Notes"),
            menu.highlight_count + menu.bookmark_count
        )
    } else {
        tr(lang, "书摘书签", "Notes").to_string()
    };
    let top_btns: [(&str, bool); 5] = [
        (tr(lang, "目录", "TOC"), false),
        (tr(lang, "摘录 / 查词", "Select / Dict"), false),
        (third_label, menu.is_bookmarked),
        (fourth_label.as_str(), false),
        (tr(lang, "全刷清残影", "Full Refresh"), false),
    ];
    for (i, (label, active)) in top_btns.into_iter().enumerate() {
        let (bx, bw) = menu_top_btn_rect(i);
        draw_pill_btn(canvas, bx, 96, bw, 58, label, active, 22.0, font);
    }
    canvas.draw_hline(0, MENU_TOP_H - 2, SCREEN_WIDTH, 2, 0x11);

    // --- 2. Bottom Tabbed Panel (y = 898..1448) ---
    canvas.fill_rect(
        0,
        MENU_BOTTOM_Y,
        SCREEN_WIDTH,
        SCREEN_HEIGHT - MENU_BOTTOM_Y,
        0xFF,
    );
    canvas.draw_hline(0, MENU_BOTTOM_Y, SCREEN_WIDTH, 2, 0x11);

    // Progress scrubber strip.
    draw_pill_btn(
        canvas,
        pad,
        920,
        140,
        56,
        tr(lang, "‹ 上章", "‹ Prev"),
        false,
        22.0,
        font,
    );
    draw_pill_btn(
        canvas,
        SCREEN_WIDTH - pad - 140,
        920,
        140,
        56,
        tr(lang, "下章 ›", "Next ›"),
        false,
        22.0,
        font,
    );
    let ch_num = menu.chapter_index + 1;
    let ch_total = menu.chapter_count.max(1);
    let prog_label = match lang {
        UiLang::Zh => format!("第 {ch_num}/{ch_total} 章 · 全书 {}%", menu.progress_pct),
        UiLang::En => format!("Ch {ch_num}/{ch_total} · {}% Book", menu.progress_pct),
    };
    draw_text_centered(
        canvas,
        &prog_label,
        (MENU_SCRUB_TRACK_X + MENU_SCRUB_TRACK_W / 2) as f32,
        941.0,
        22.0,
        0x22,
        1.1,
        font,
    );
    let bar_y = 956usize;
    let bar_h = 12usize;
    canvas.draw_rect_outline(
        MENU_SCRUB_TRACK_X,
        bar_y,
        MENU_SCRUB_TRACK_W,
        bar_h,
        1,
        0x66,
    );
    let fill_w = (MENU_SCRUB_TRACK_W.saturating_sub(2) * menu.progress_pct.min(100) as usize) / 100;
    if fill_w > 0 {
        canvas.fill_rect(MENU_SCRUB_TRACK_X + 1, bar_y + 1, fill_w, bar_h - 2, 0x11);
    }
    let knob_x = (MENU_SCRUB_TRACK_X + fill_w).min(MENU_SCRUB_TRACK_X + MENU_SCRUB_TRACK_W - 10);
    canvas.fill_rect(knob_x, bar_y - 6, 10, bar_h + 12, 0x00);

    // 5 category tabs.
    for (i, t) in MenuTab::ALL.into_iter().enumerate() {
        let (tx, tw) = menu_tab_rect(i);
        draw_pill_btn(
            canvas,
            tx,
            MENU_TAB_Y,
            tw,
            MENU_TAB_H,
            t.label_for(lang),
            t == menu.tab,
            24.0,
            font,
        );
    }

    let left_x = pad;
    let right_edge = SCREEN_WIDTH - pad;
    let half_gap = 20usize;
    let half_w = (right_edge - left_x - half_gap) / 2;
    let right_col_x = left_x + half_w + half_gap;

    match menu.tab {
        MenuTab::Typography => {
            // Row 0: Font size + Preset
            let y0 = menu_row_y(0);
            draw_text_left(
                canvas,
                tr(lang, "字号", "Size"),
                left_x as f32,
                (y0 + 50) as f32,
                24.0,
                0x33,
                1.15,
                font,
            );
            draw_stepper(
                canvas,
                156,
                y0 + 13,
                58,
                &format!("{}px", menu.font_size_px),
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y0 + 13,
                half_w,
                58,
                &format!("{} · {}", tr(lang, "预设", "Preset"), menu.preset_label),
                false,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y0 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 1: Line spacing + Margin
            let y1 = menu_row_y(1);
            draw_text_left(
                canvas,
                tr(lang, "行距", "Lead"),
                left_x as f32,
                (y1 + 50) as f32,
                24.0,
                0x33,
                1.15,
                font,
            );
            draw_stepper(
                canvas,
                156,
                y1 + 13,
                58,
                &format!("{:.2}", menu.line_height_ratio),
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y1 + 13,
                half_w,
                58,
                &format!("{} · {}", tr(lang, "边距", "Margin"), menu.page_margin),
                false,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y1 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 2: Font selector
            let y2 = menu_row_y(2);
            draw_text_left(
                canvas,
                tr(lang, "字体", "Font"),
                left_x as f32,
                (y2 + 50) as f32,
                24.0,
                0x33,
                1.15,
                font,
            );
            let font_disp = truncate_to_width(menu.font_label, font, 24.0, 420.0);
            draw_text_left(
                canvas,
                &font_disp,
                156.0,
                (y2 + 50) as f32,
                24.0,
                0x11,
                1.15,
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x + 150,
                y2 + 13,
                half_w - 150,
                58,
                tr(lang, "选择字体 ›", "Change Font ›"),
                false,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y2 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 3: Ink weight / gamma
            let y3 = menu_row_y(3);
            draw_text_left(
                canvas,
                tr(lang, "墨色加墨", "Ink"),
                left_x as f32,
                (y3 + 50) as f32,
                24.0,
                0x33,
                1.15,
                font,
            );
            draw_stepper(
                canvas,
                220,
                y3 + 13,
                58,
                &format!("{:.2}", menu.ink_gamma),
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y3 + 13,
                half_w,
                58,
                if menu.auto_crop_margins {
                    tr(lang, "裁白边 · 开", "Auto Crop · On")
                } else {
                    tr(lang, "裁白边 · 关", "Auto Crop · Off")
                },
                menu.auto_crop_margins,
                23.0,
                font,
            );
        }
        MenuTab::Display => {
            // Row 0: Interactive frontlight progress bar + Auto-brightness toggle
            let fl_pct = menu.device_status.frontlight_pct.unwrap_or(0).min(100);
            draw_frontlight_slider_row(
                canvas,
                menu_row_y(0),
                inner_w,
                pad,
                left_x,
                right_edge,
                fl_pct,
                menu.auto_frontlight,
                lang,
                font,
            );

            // Row 1: Day/Night segmented toggle
            let y1 = menu_row_y(1);
            draw_text_left(
                canvas,
                tr(lang, "显示模式", "Theme"),
                left_x as f32,
                (y1 + 50) as f32,
                24.0,
                0x33,
                1.15,
                font,
            );
            let seg_w = (right_edge - 220 - 16) / 2;
            draw_pill_btn(
                canvas,
                220,
                y1 + 13,
                seg_w,
                58,
                tr(lang, "日间白底", "Day (Light)"),
                !menu.inverted,
                23.0,
                font,
            );
            draw_pill_btn(
                canvas,
                220 + seg_w + 16,
                y1 + 13,
                seg_w,
                58,
                tr(lang, "夜间反色", "Night (Dark)"),
                menu.inverted,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y1 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 2: Orientation + comic spread split
            let y2 = menu_row_y(2);
            draw_pill_btn(
                canvas,
                left_x,
                y2 + 13,
                half_w,
                58,
                if menu.landscape {
                    tr(lang, "横屏 90° · 切竖屏", "Landscape · Rotate")
                } else {
                    tr(lang, "竖屏阅读 · 切横屏", "Portrait · Rotate")
                },
                menu.landscape,
                23.0,
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y2 + 13,
                half_w,
                58,
                if menu.comic_split_spreads {
                    tr(lang, "双页拆分 · 开", "Split Spreads · On")
                } else {
                    tr(lang, "双页拆分 · 关", "Split Spreads · Off")
                },
                menu.comic_split_spreads,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y2 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 3: Full refresh + waveform + page-turn animation
            let y3 = menu_row_y(3);
            let btn_w = 310usize;
            let gap = 15usize;
            let refresh_lbl = if menu.full_refresh_every == 0 {
                tr(lang, "全刷 · 关闭", "Full Ref · Off").to_string()
            } else {
                match lang {
                    UiLang::Zh => format!("全刷 · 每 {} 页", menu.full_refresh_every),
                    UiLang::En => format!("Full Ref · {}p", menu.full_refresh_every),
                }
            };
            draw_pill_btn(
                canvas,
                left_x,
                y3 + 13,
                btn_w,
                58,
                &refresh_lbl,
                false,
                22.0,
                font,
            );
            draw_pill_btn(
                canvas,
                left_x + btn_w + gap,
                y3 + 13,
                btn_w,
                58,
                &format!(
                    "{} · {}",
                    tr(lang, "波形", "Wave"),
                    menu.partial_waveform_label
                ),
                false,
                22.0,
                font,
            );
            let (anim_text, anim_on) = match (lang, menu.page_turn_anim_label) {
                (UiLang::Zh, "关闭") => ("动画 · 已关", false),
                (UiLang::Zh, "折角微翻") => ("动画 · 折角", true),
                (UiLang::Zh, "纸页拂过") => ("动画 · 滑动", true),
                (UiLang::En, "Off" | "关闭") => ("Anim · Off", false),
                (UiLang::En, "Curl" | "折角微翻") => ("Anim · Curl", true),
                (UiLang::En, "Slide" | "纸页拂过") => ("Anim · Slide", true),
                (_, other) => (other, true),
            };
            draw_pill_btn(
                canvas,
                left_x + (btn_w + gap) * 2,
                y3 + 13,
                right_edge - (left_x + (btn_w + gap) * 2),
                58,
                anim_text,
                anim_on,
                22.0,
                font,
            );
        }
        MenuTab::Controls => {
            // Row 0: Tap zone 3-way selector
            let y0 = menu_row_y(0);
            draw_text_left(
                canvas,
                tr(lang, "点击翻页", "Tap Zone"),
                left_x as f32,
                (y0 + 50) as f32,
                24.0,
                0x33,
                1.15,
                font,
            );
            let seg_x = 220usize;
            let seg_w = (right_edge - seg_x - 24) / 3;
            for (i, mode) in [
                TapZoneMode::Standard,
                TapZoneMode::OneHand,
                TapZoneMode::Vertical,
            ]
            .into_iter()
            .enumerate()
            {
                let bx = seg_x + i * (seg_w + 12);
                draw_pill_btn(
                    canvas,
                    bx,
                    y0 + 13,
                    seg_w,
                    58,
                    mode.label_for(lang),
                    menu.tap_zone_mode == mode,
                    22.0,
                    font,
                );
            }
            canvas.draw_hline(pad, y0 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 1: Left-hand + Edge brightness
            let y1 = menu_row_y(1);
            draw_pill_btn(
                canvas,
                left_x,
                y1 + 13,
                half_w,
                58,
                if menu.left_handed {
                    tr(lang, "左手模式 · 开", "Left-Handed · On")
                } else {
                    tr(lang, "左手模式 · 关", "Left-Handed · Off")
                },
                menu.left_handed,
                23.0,
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y1 + 13,
                half_w,
                58,
                if menu.edge_brightness {
                    tr(lang, "左边缘滑动调光 · 开", "Edge Light Slide · On")
                } else {
                    tr(lang, "左边缘滑动调光 · 关", "Edge Light Slide · Off")
                },
                menu.edge_brightness,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y1 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 2: Footer mode + 3-level Haptic
            let y2 = menu_row_y(2);
            draw_pill_btn(
                canvas,
                left_x,
                y2 + 13,
                half_w,
                58,
                &format!(
                    "{} · {}",
                    tr(lang, "页脚", "Footer"),
                    menu.footer_mode_label
                ),
                false,
                23.0,
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y2 + 13,
                half_w,
                58,
                &format!(
                    "{} · {}",
                    tr(lang, "压感震动", "Haptics"),
                    menu.haptic_strength_label
                ),
                menu.haptic_enabled,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y2 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 3: Footer tap lock + manga RTL flip direction
            let y3 = menu_row_y(3);
            draw_pill_btn(
                canvas,
                left_x,
                y3 + 13,
                half_w,
                58,
                if menu.footer_tap_cycles {
                    tr(lang, "点底栏切换 · 开", "Footer Tap · On")
                } else {
                    tr(lang, "点底栏切换 · 关", "Footer Tap · Off")
                },
                menu.footer_tap_cycles,
                23.0,
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y3 + 13,
                half_w,
                58,
                if menu.manga_rtl {
                    tr(lang, "漫画翻页 · 日漫右→左", "Manga Dir · RTL")
                } else {
                    tr(lang, "漫画翻页 · 左→右", "Manga Dir · LTR")
                },
                menu.manga_rtl,
                22.0,
                font,
            );
        }
        MenuTab::System => {
            // Row 0: Interactive frontlight progress bar + Auto-brightness toggle
            let fl_pct = menu.device_status.frontlight_pct.unwrap_or(0).min(100);
            draw_frontlight_slider_row(
                canvas,
                menu_row_y(0),
                inner_w,
                pad,
                left_x,
                right_edge,
                fl_pct,
                menu.auto_frontlight,
                lang,
                font,
            );

            // Row 1: Auto-sleep timeout segmented selector
            let y1 = menu_row_y(1);
            draw_text_left(
                canvas,
                tr(lang, "自动休眠", "Auto Sleep"),
                left_x as f32,
                (y1 + 50) as f32,
                24.0,
                0x33,
                1.15,
                font,
            );
            let seg_x = 220usize;
            let seg_gap = 12usize;
            let seg_w = (right_edge - seg_x - seg_gap * 4) / 5;
            let timeouts: [(u64, &str); 5] = [
                (300, tr(lang, "5分", "5m")),
                (600, tr(lang, "10分", "10m")),
                (900, tr(lang, "15分", "15m")),
                (1800, tr(lang, "30分", "30m")),
                (0, tr(lang, "永不", "Never")),
            ];
            for (i, (secs, label)) in timeouts.into_iter().enumerate() {
                let bx = seg_x + i * (seg_w + seg_gap);
                draw_pill_btn(
                    canvas,
                    bx,
                    y1 + 13,
                    seg_w,
                    58,
                    label,
                    menu.idle_standby_secs == secs,
                    22.0,
                    font,
                );
            }
            canvas.draw_hline(pad, y1 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 2: Wi-Fi Manager | Eco / Flight Mode | Language
            let y2 = menu_row_y(2);
            let gap = 14usize;
            let col_w = (right_edge - left_x - gap * 2) / 3;
            let col2_x = left_x + col_w + gap;
            let col3_x = left_x + (col_w + gap) * 2;
            let col3_w = right_edge - col3_x;
            let wifi_lbl = match (menu.wifi_enabled, menu.wifi_ssid) {
                (Some(true), Some(ssid)) if !ssid.is_empty() => {
                    format!(
                        "Wi-Fi · {}",
                        truncate_to_width(ssid, font, 20.0, col_w as f32 - 110.0)
                    )
                }
                (Some(true), _) => tr(lang, "Wi-Fi · 已开", "Wi-Fi · On").to_string(),
                (Some(false), _) => tr(lang, "Wi-Fi · 已关", "Wi-Fi · Off").to_string(),
                (None, _) => tr(lang, "Wi-Fi ›", "Wi-Fi ›").to_string(),
            };
            draw_pill_btn(
                canvas,
                left_x,
                y2 + 13,
                col_w,
                58,
                &wifi_lbl,
                menu.wifi_enabled == Some(true),
                21.0,
                font,
            );
            draw_pill_btn(
                canvas,
                col2_x,
                y2 + 13,
                col_w,
                58,
                if menu.eco_mode {
                    tr(lang, "省电模式 · 开", "Eco Mode · On")
                } else {
                    tr(lang, "省电模式 · 关", "Eco Mode · Off")
                },
                menu.eco_mode,
                21.0,
                font,
            );
            draw_pill_btn(
                canvas,
                col3_x,
                y2 + 13,
                col3_w,
                58,
                match lang {
                    UiLang::Zh => "语言 · 中文/EN",
                    UiLang::En => "Lang · EN/中文",
                },
                lang.is_en(),
                21.0,
                font,
            );
            canvas.draw_hline(pad, y2 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 3: Standby screen style | System Tools › | Deep sleep now
            let y3 = menu_row_y(3);
            draw_pill_btn(
                canvas,
                left_x,
                y3 + 13,
                col_w,
                58,
                &format!(
                    "{} · {}",
                    tr(lang, "休眠", "Sleep"),
                    menu.standby_mode_label
                ),
                false,
                21.0,
                font,
            );
            draw_pill_btn(
                canvas,
                col2_x,
                y3 + 13,
                col_w,
                58,
                tr(lang, "硬件与维护 ›", "System Tools ›"),
                false,
                21.0,
                font,
            );
            draw_pill_btn(
                canvas,
                col3_x,
                y3 + 13,
                col3_w,
                58,
                tr(lang, "立即休眠", "Sleep Now"),
                true,
                21.0,
                font,
            );
        }
        MenuTab::Stats => {
            let card_w = half_w;
            let card_h = 110usize;
            let cards = [
                (
                    tr(lang, "今日阅读", "Today"),
                    match lang {
                        UiLang::Zh => format!("{} 分钟", menu.today_mins),
                        UiLang::En => format!("{} min", menu.today_mins),
                    },
                    match lang {
                        UiLang::Zh => format!("已翻 {} 页", menu.today_pages),
                        UiLang::En => format!("{} pages", menu.today_pages),
                    },
                ),
                (
                    tr(lang, "连续坚持", "Streak"),
                    match lang {
                        UiLang::Zh => format!(
                            "{} 天",
                            menu.streak_days
                                .max(if menu.total_pages > 0 { 1 } else { 0 })
                        ),
                        UiLang::En => format!(
                            "{} days",
                            menu.streak_days
                                .max(if menu.total_pages > 0 { 1 } else { 0 })
                        ),
                    },
                    match lang {
                        UiLang::Zh => format!("累计已读 {} 页", menu.total_pages),
                        UiLang::En => format!("{} total", menu.total_pages),
                    },
                ),
                (
                    tr(lang, "阅读节奏", "Pace"),
                    menu.pages_per_hour
                        .map(|p| match lang {
                            UiLang::Zh => format!("{p} 页/时"),
                            UiLang::En => format!("{p} p/hr"),
                        })
                        .unwrap_or_else(|| tr(lang, "统计中", "Measuring").to_string()),
                    match lang {
                        UiLang::Zh => format!("本章约剩 {} 分钟", menu.chapter_rem_mins),
                        UiLang::En => format!("~{}m left in ch", menu.chapter_rem_mins),
                    },
                ),
                (
                    tr(lang, "全书进度", "Progress"),
                    format!("{}%", menu.progress_pct),
                    match lang {
                        UiLang::Zh => format!(
                            "摘录 {} · 书签 {}",
                            menu.highlight_count, menu.bookmark_count
                        ),
                        UiLang::En => {
                            format!(
                                "{} notes · {} bm",
                                menu.highlight_count, menu.bookmark_count
                            )
                        }
                    },
                ),
            ];
            for (i, (label, big, sub)) in cards.iter().enumerate() {
                let col = i % 2;
                let row = i / 2;
                let cx = left_x + col * (card_w + half_gap);
                let cy = 1076 + row * (card_h + 20);
                canvas.draw_rect_outline(cx, cy, card_w, card_h, 1, 0x99);
                draw_text_left(
                    canvas,
                    label,
                    (cx + 22) as f32,
                    (cy + 34) as f32,
                    20.0,
                    0x66,
                    1.05,
                    font,
                );
                draw_text_left(
                    canvas,
                    big,
                    (cx + 22) as f32,
                    (cy + 74) as f32,
                    30.0,
                    0x00,
                    1.2,
                    font,
                );
                draw_text_right(
                    canvas,
                    sub,
                    (cx + card_w - 22) as f32,
                    (cy + 72) as f32,
                    20.0,
                    0x55,
                    1.05,
                    font,
                );
            }
            let btn_w = 231usize;
            let gap = 12usize;
            draw_pill_btn(
                canvas,
                left_x,
                1340,
                btn_w,
                64,
                tr(lang, "无线伴侣", "Wi-Fi Sync"),
                false,
                21.0,
                font,
            );
            draw_pill_btn(
                canvas,
                left_x + btn_w + gap,
                1340,
                btn_w,
                64,
                &format!(
                    "{}({})",
                    tr(lang, "书摘书签", "Notes"),
                    menu.highlight_count + menu.bookmark_count
                ),
                false,
                21.0,
                font,
            );
            draw_pill_btn(
                canvas,
                left_x + (btn_w + gap) * 2,
                1340,
                btn_w,
                64,
                tr(lang, "切换安卓", "Android"),
                true,
                21.0,
                font,
            );
            draw_pill_btn(
                canvas,
                left_x + (btn_w + gap) * 3,
                1340,
                right_edge - (left_x + (btn_w + gap) * 3),
                64,
                tr(lang, "退出原厂", "Exit"),
                false,
                21.0,
                font,
            );
        }
    }
}

#[allow(dead_code)]
pub fn render_handoff_confirm(script_path: Option<&str>, font: &mut FontFace) -> GrayCanvas {
    render_handoff_confirm_lang(script_path, UiLang::Zh, font)
}

pub fn render_handoff_confirm_lang(
    script_path: Option<&str>,
    lang: UiLang,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        tr(
            lang,
            "切换到安卓系统（VoyagerOS）",
            "Switch to Android (VoyagerOS)",
        ),
        margin_x as f32,
        126.0,
        40.0,
        0x00,
        1.2,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    if let Some(path) = script_path {
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "将直接退出 Folio 并启动 VoyagerOS",
                "Exit Folio and boot into VoyagerOS",
            ),
            center_x,
            560.0,
            34.0,
            0x00,
            1.15,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "跳过原厂桌面，跨内核冷启动约需 1 分钟",
                "Cold boot takes about 1 minute",
            ),
            center_x,
            628.0,
            26.0,
            0x44,
            1.1,
            font,
        );
        let disp = truncate_to_width(path, font, 21.0, inner_w as f32);
        draw_text_centered(&mut canvas, &disp, center_x, 694.0, 21.0, 0x77, 1.05, font);

        let total = HANDOFF_BTN_W * 2 + HANDOFF_BTN_GAP;
        let start_x = (SCREEN_WIDTH - total) / 2;
        draw_pill_btn(
            &mut canvas,
            start_x,
            HANDOFF_BTN_Y,
            HANDOFF_BTN_W,
            HANDOFF_BTN_H,
            tr(lang, "取消返回", "Cancel"),
            false,
            26.0,
            font,
        );
        draw_pill_btn(
            &mut canvas,
            start_x + HANDOFF_BTN_W + HANDOFF_BTN_GAP,
            HANDOFF_BTN_Y,
            HANDOFF_BTN_W,
            HANDOFF_BTN_H,
            tr(lang, "确认切换", "Switch"),
            true,
            26.0,
            font,
        );
    } else {
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "未检测到 VoyagerOS 入口脚本",
                "VoyagerOS script not found",
            ),
            center_x,
            580.0,
            34.0,
            0x00,
            1.15,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "请将 VoyagerOS.sh 放入 /mnt/us/documents/ 后重试",
                "Place VoyagerOS.sh in /mnt/us/documents/ and retry",
            ),
            center_x,
            648.0,
            24.0,
            0x55,
            1.1,
            font,
        );
        let start_x = (SCREEN_WIDTH - HANDOFF_BTN_W) / 2;
        draw_pill_btn(
            &mut canvas,
            start_x,
            HANDOFF_BTN_Y,
            HANDOFF_BTN_W,
            HANDOFF_BTN_H,
            tr(lang, "返回", "Back"),
            true,
            26.0,
            font,
        );
    }

    canvas.quantize_16_levels();
    canvas
}

#[allow(dead_code)]
pub fn render_handoff_launching(font: &mut FontFace) -> GrayCanvas {
    render_handoff_launching_lang(UiLang::Zh, font)
}

#[allow(dead_code)]
pub fn render_handoff_launching_lang(lang: UiLang, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let center_x = SCREEN_WIDTH as f32 / 2.0;
    draw_text_centered(
        &mut canvas,
        tr(lang, "正在切换到安卓系统…", "Switching to Android…"),
        center_x,
        660.0,
        40.0,
        0x00,
        1.2,
        font,
    );
    draw_text_centered(
        &mut canvas,
        tr(
            lang,
            "VoyagerOS 启动约需 1 分钟，请稍候",
            "VoyagerOS boot takes about 1 minute…",
        ),
        center_x,
        732.0,
        26.0,
        0x55,
        1.1,
        font,
    );
    canvas.quantize_16_levels();
    canvas
}

#[allow(dead_code)]
pub fn render_rebooting(lang: UiLang, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let center_x = SCREEN_WIDTH as f32 / 2.0;
    draw_text_centered(
        &mut canvas,
        tr(lang, "正在安全重启 Kindle…", "Safely rebooting Kindle…"),
        center_x,
        660.0,
        40.0,
        0x00,
        1.2,
        font,
    );
    draw_text_centered(
        &mut canvas,
        tr(lang, "已保存阅读进度与设置", "Progress and settings saved"),
        center_x,
        732.0,
        26.0,
        0x55,
        1.1,
        font,
    );
    canvas.quantize_16_levels();
    canvas
}

pub struct TransferContext<'a> {
    pub lang: UiLang,
    pub url: &'a str,
    pub received: &'a [ReceivedFile],
    pub error_msg: Option<&'a str>,
    pub wifi: &'a crate::transfer::WifiStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferFooterAction {
    ToggleWifi,
    RefreshNet,
    Back,
}

fn transfer_footer_rects() -> [(usize, usize); 3] {
    let margin_x = HOME_MARGIN_X;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let gap = 20usize;
    let w = (inner_w - gap * 2) / 3;
    [
        (margin_x, w),
        (margin_x + w + gap, w),
        (margin_x + (w + gap) * 2, inner_w - (w + gap) * 2),
    ]
}

pub fn transfer_footer_at(x: usize, y: usize) -> Option<TransferFooterAction> {
    let btn_y = TRANSFER_FOOTER_Y + 18;
    let btn_h = 56usize;
    if !(btn_y..btn_y + btn_h).contains(&y) {
        return None;
    }
    let rects = transfer_footer_rects();
    if (rects[0].0..rects[0].0 + rects[0].1).contains(&x) {
        Some(TransferFooterAction::ToggleWifi)
    } else if (rects[1].0..rects[1].0 + rects[1].1).contains(&x) {
        Some(TransferFooterAction::RefreshNet)
    } else if (rects[2].0..rects[2].0 + rects[2].1).contains(&x) {
        Some(TransferFooterAction::Back)
    } else {
        None
    }
}

pub fn render_transfer(ctx: &TransferContext<'_>, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let lang = ctx.lang;
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH / 2;

    // Header.
    draw_text_left(
        &mut canvas,
        tr(lang, "无线伴侣", "Wi-Fi Sync"),
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    let wifi_label = if ctx.wifi.connected {
        match ctx.wifi.ssid.as_deref() {
            Some(ssid) => format!("Wi-Fi · {ssid}"),
            None => tr(lang, "Wi-Fi 已连接", "Wi-Fi Connected").to_string(),
        }
    } else {
        tr(lang, "Wi-Fi 未连接", "Wi-Fi Disconnected").to_string()
    };
    let wifi_disp = truncate_to_width(&wifi_label, font, 24.0, inner_w as f32 * 0.56);
    draw_text_right(
        &mut canvas,
        &wifi_disp,
        right_x,
        120.0,
        24.0,
        if ctx.wifi.connected { 0x11 } else { 0x66 },
        1.1,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    // QR Code, disconnected guide, or startup error block.
    let qr_top = 208usize;
    let mut after_qr_y = qr_top + 420;
    let disconnected_guide = ctx.error_msg.is_none() && !ctx.wifi.connected;
    if let Some(err) = ctx.error_msg {
        let box_w = 620usize;
        let box_h = 260usize;
        let box_x = center_x - box_w / 2;
        canvas.draw_rect_outline(box_x, qr_top + 60, box_w, box_h, 2, 0x22);
        draw_text_centered(
            &mut canvas,
            tr(lang, "传输服务启动失败", "Sync Server Error"),
            center_x as f32,
            (qr_top + 160) as f32,
            34.0,
            0x00,
            1.2,
            font,
        );
        let msg = truncate_to_width(err, font, 24.0, box_w as f32 - 64.0);
        draw_text_centered(
            &mut canvas,
            &msg,
            center_x as f32,
            (qr_top + 225) as f32,
            24.0,
            0x55,
            1.05,
            font,
        );
        after_qr_y = qr_top + 380;
    } else if disconnected_guide {
        let box_w = inner_w;
        let box_h = 310usize;
        let box_x = margin_x;
        let box_y = qr_top + 48;
        canvas.draw_rect_outline(box_x, box_y, box_w, box_h, 2, 0x33);
        draw_text_centered(
            &mut canvas,
            tr(lang, "当前未连接 Wi-Fi", "Not Connected to Wi-Fi"),
            center_x as f32,
            (box_y + 104) as f32,
            36.0,
            0x00,
            1.2,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "若已保存网络：点下方「开启 Wi-Fi」或「刷新网络」",
                "Saved network: tap Enable Wi-Fi or Refresh below",
            ),
            center_x as f32,
            (box_y + 178) as f32,
            25.0,
            0x33,
            1.1,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "连接新网络：可在「系统 → Wi-Fi」中选择并输入密码",
                "New network: open System → Wi-Fi to join",
            ),
            center_x as f32,
            (box_y + 230) as f32,
            23.0,
            0x66,
            1.05,
            font,
        );
        after_qr_y = box_y + box_h + 24;
    } else if let Some(qr_h) = draw_qr_code(&mut canvas, ctx.url, center_x, qr_top, 420) {
        after_qr_y = qr_top + qr_h;
    }

    if !disconnected_guide {
        // URL pill in monospace for effortless typing fallback.
        let url_baseline = (after_qr_y + 72) as f32;
        let url_w = measure_mono_width(ctx.url, font, 32.0);
        let pill_pad_x = 34.0;
        let pill_w = (url_w + pill_pad_x * 2.0).min(inner_w as f32);
        let pill_x = (center_x as f32 - pill_w / 2.0).round().max(0.0) as usize;
        let pill_y = (url_baseline - 40.0).round().max(0.0) as usize;
        canvas.fill_rect(pill_x, pill_y, pill_w as usize, 58, 0xEE);
        canvas.draw_rect_outline(pill_x, pill_y, pill_w as usize, 58, 1, 0xBB);
        draw_mono_centered(
            &mut canvas,
            ctx.url,
            center_x as f32,
            url_baseline,
            32.0,
            0x00,
            1.2,
            font,
        );

        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "手机与 Kindle 连接同一 Wi-Fi，扫码或访问上方地址",
                "Scan QR or visit the address above on the same Wi-Fi",
            ),
            center_x as f32,
            (after_qr_y + 132) as f32,
            26.0,
            0x22,
            1.1,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "手机端可传书、搜索当前书籍、批注书摘和调整阅读设置",
                "Upload books, search, add notes & adjust settings from phone",
            ),
            center_x as f32,
            (after_qr_y + 172) as f32,
            21.0,
            0x66,
            1.05,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "请在可信网络中使用，离开此页或跳转阅读后将停止服务",
                "Use on a trusted network; server stops when leaving this page",
            ),
            center_x as f32,
            (after_qr_y + 202) as f32,
            20.0,
            0x77,
            1.05,
            font,
        );
    }

    // Recent received files panel.
    let panel_y = 858usize;
    let panel_h = 416usize;
    canvas.draw_rect_outline(margin_x, panel_y, inner_w, panel_h, 2, 0x22);
    draw_text_left(
        &mut canvas,
        tr(lang, "本次接收", "Received"),
        (margin_x + 32) as f32,
        (panel_y + 52) as f32,
        26.0,
        0x11,
        1.15,
        font,
    );
    let count_label = if ctx.received.is_empty() {
        tr(lang, "等待上传", "Idle").to_string()
    } else {
        match lang {
            UiLang::Zh => format!("共 {} 项", ctx.received.len()),
            UiLang::En => format!("{} files", ctx.received.len()),
        }
    };
    draw_text_right(
        &mut canvas,
        &count_label,
        right_x - 32.0,
        (panel_y + 52) as f32,
        22.0,
        0x66,
        1.05,
        font,
    );
    canvas.draw_hline(margin_x + 28, panel_y + 74, inner_w - 56, 1, 0xCC);

    if ctx.received.is_empty() {
        draw_text_centered(
            &mut canvas,
            tr(lang, "等待接收文件…", "Waiting for uploads…"),
            center_x as f32,
            (panel_y + 226) as f32,
            30.0,
            0x66,
            1.1,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "在手机页面中选择或拖入文件，上传后将自动归类并刷新书架",
                "Files uploaded from your browser are auto-sorted into Folio",
            ),
            center_x as f32,
            (panel_y + 276) as f32,
            22.0,
            0x88,
            1.05,
            font,
        );
    } else {
        let mut row_y = panel_y + 74;
        let row_h = 66usize;
        for (idx, item) in ctx.received.iter().rev().take(5).enumerate() {
            let name = truncate_to_width(&item.name, font, 26.0, inner_w as f32 - 270.0);
            draw_text_left(
                &mut canvas,
                &name,
                (margin_x + 32) as f32,
                (row_y + 42) as f32,
                26.0,
                0x11,
                1.15,
                font,
            );
            let meta = format!(
                "{} · {}",
                item.kind.badge_for(lang),
                format_bytes(item.bytes)
            );
            draw_text_right(
                &mut canvas,
                &meta,
                right_x - 32.0,
                (row_y + 42) as f32,
                22.0,
                0x55,
                1.05,
                font,
            );
            row_y += row_h;
            if idx < 4 && idx + 1 < ctx.received.len() {
                canvas.draw_hline(margin_x + 32, row_y, inner_w - 64, 1, 0xE6);
            }
        }
    }

    // Footer action pills: Wi-Fi toggle, Refresh network, Back.
    canvas.draw_hline(margin_x, TRANSFER_FOOTER_Y, inner_w, 1, 0xBB);
    let rects = transfer_footer_rects();
    let btn_y = TRANSFER_FOOTER_Y + 18;
    let btn_h = 56usize;
    let wifi_on = ctx.wifi.enabled == Some(true) || ctx.wifi.connected;
    draw_pill_btn(
        &mut canvas,
        rects[0].0,
        btn_y,
        rects[0].1,
        btn_h,
        if wifi_on {
            tr(lang, "关闭 Wi-Fi", "Disable Wi-Fi")
        } else {
            tr(lang, "开启 Wi-Fi", "Enable Wi-Fi")
        },
        wifi_on,
        23.0,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        rects[1].0,
        btn_y,
        rects[1].1,
        btn_h,
        tr(lang, "刷新网络", "Refresh"),
        false,
        23.0,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        rects[2].0,
        btn_y,
        rects[2].1,
        btn_h,
        tr(lang, "返回", "Back"),
        false,
        23.0,
        font,
    );

    canvas.quantize_16_levels();
    canvas
}

#[allow(dead_code)]
pub fn render_highlights(
    tab: HighlightsTab,
    highlights: &[Highlight],
    bookmarks: &[Bookmark],
    selected: usize,
    current_book_only: bool,
    font: &mut FontFace,
) -> GrayCanvas {
    render_highlights_lang(
        tab,
        highlights,
        bookmarks,
        selected,
        current_book_only,
        UiLang::Zh,
        font,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_highlights_lang(
    tab: HighlightsTab,
    highlights: &[Highlight],
    bookmarks: &[Bookmark],
    selected: usize,
    current_book_only: bool,
    lang: UiLang,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        tr(lang, "书摘与书签", "Notes & Bookmarks"),
        margin_x as f32,
        126.0,
        44.0,
        0x00,
        1.2,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        HIGHLIGHTS_SCOPE_RECT.0,
        HIGHLIGHTS_SCOPE_RECT.1,
        HIGHLIGHTS_SCOPE_RECT.2,
        HIGHLIGHTS_SCOPE_RECT.3,
        if current_book_only {
            tr(lang, "仅本书", "This Book")
        } else {
            tr(lang, "全部书籍", "All Books")
        },
        current_book_only,
        21.0,
        font,
    );
    draw_text_right(
        &mut canvas,
        &match lang {
            UiLang::Zh => format!("共 {} 项", highlights.len() + bookmarks.len()),
            UiLang::En => format!("{} items", highlights.len() + bookmarks.len()),
        },
        right_x,
        120.0,
        22.0,
        0x66,
        1.05,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    let tabs = [
        (
            HighlightsTab::Highlights,
            format!("{} {}", tr(lang, "书摘", "Notes"), highlights.len()),
        ),
        (
            HighlightsTab::Bookmarks,
            format!("{} {}", tr(lang, "书签", "Bookmarks"), bookmarks.len()),
        ),
    ];
    for (i, (t, label)) in tabs.into_iter().enumerate() {
        let (tx, tw) = highlights_tab_rect(i);
        draw_pill_btn(
            &mut canvas,
            tx,
            HIGHLIGHTS_TAB_Y,
            tw,
            HIGHLIGHTS_TAB_H,
            &label,
            t == tab,
            24.0,
            font,
        );
    }
    canvas.draw_hline(margin_x, HIGHLIGHT_CARD_Y, inner_w, 1, 0xCC);

    let total_pages = match tab {
        HighlightsTab::Highlights => {
            if highlights.is_empty() {
                draw_text_centered(
                    &mut canvas,
                    tr(lang, "尚未收藏书摘", "No highlights yet"),
                    center_x,
                    640.0,
                    34.0,
                    0x55,
                    1.15,
                    font,
                );
                draw_text_centered(
                    &mut canvas,
                    tr(
                        lang,
                        "阅读时轻触中央 →「摘录 / 查词」→ 点选段落保存",
                        "Tap center while reading → Select / Dict → Save",
                    ),
                    center_x,
                    702.0,
                    23.0,
                    0x77,
                    1.05,
                    font,
                );
                1
            } else {
                let total = highlights.len();
                let safe_sel = selected.min(total - 1);
                let page_start = (safe_sel / HIGHLIGHTS_PER_PAGE) * HIGHLIGHTS_PER_PAGE;
                let mut card_y = HIGHLIGHT_CARD_Y;

                for display_idx in page_start..(page_start + HIGHLIGHTS_PER_PAGE).min(total) {
                    let real_idx = total - 1 - display_idx;
                    let h = &highlights[real_idx];
                    let is_selected = display_idx == safe_sel;

                    if is_selected {
                        canvas.fill_rect(margin_x, card_y + 20, 6, HIGHLIGHT_CARD_H - 40, 0x00);
                    }
                    let text_x = (margin_x + if is_selected { 28 } else { 14 }) as f32;
                    let lines = wrap_ui_lines(&h.excerpt, font, 27.0, inner_w as f32 - 56.0, 2);
                    for (li, line) in lines.iter().enumerate() {
                        draw_text_left(
                            &mut canvas,
                            line,
                            text_x,
                            (card_y + 56 + li * 42) as f32,
                            27.0,
                            if is_selected { 0x00 } else { 0x22 },
                            1.15,
                            font,
                        );
                    }
                    if let Some(note) = &h.note {
                        let note = truncate_to_width(
                            &format!("{} · {}", tr(lang, "批注", "Note"), note.replace('\n', " ")),
                            font,
                            20.0,
                            inner_w as f32 - 210.0,
                        );
                        draw_text_left(
                            &mut canvas,
                            &note,
                            text_x,
                            (card_y + 132) as f32,
                            20.0,
                            0x33,
                            1.1,
                            font,
                        );
                    }
                    let src_label = format!("《{}》 · {}", h.book_title, h.chapter_title);
                    let src_disp =
                        truncate_to_width(&src_label, font, 20.0, inner_w as f32 - 210.0);
                    draw_text_left(
                        &mut canvas,
                        &src_disp,
                        text_x,
                        (card_y + HIGHLIGHT_CARD_H - 30) as f32,
                        20.0,
                        0x66,
                        1.05,
                        font,
                    );
                    if is_selected {
                        let del_w = (right_x as usize).saturating_sub(HIGHLIGHT_DEL_X);
                        let del_h = 44usize;
                        let del_y = card_y + HIGHLIGHT_CARD_H - 60;
                        draw_pill_btn(
                            &mut canvas,
                            HIGHLIGHT_DEL_X,
                            del_y,
                            del_w,
                            del_h,
                            tr(lang, "删除", "Delete"),
                            false,
                            21.0,
                            font,
                        );
                    }
                    card_y += HIGHLIGHT_CARD_H;
                    canvas.draw_hline(margin_x, card_y, inner_w, 1, 0xE2);
                }
                total.div_ceil(HIGHLIGHTS_PER_PAGE)
            }
        }
        HighlightsTab::Bookmarks => {
            if bookmarks.is_empty() {
                draw_text_centered(
                    &mut canvas,
                    tr(lang, "尚未添加折角书签", "No bookmarks yet"),
                    center_x,
                    640.0,
                    34.0,
                    0x55,
                    1.15,
                    font,
                );
                draw_text_centered(
                    &mut canvas,
                    tr(
                        lang,
                        "阅读时轻点屏幕右上角，或打开菜单点「折角书签」",
                        "Tap the top-right corner while reading to add a bookmark",
                    ),
                    center_x,
                    702.0,
                    23.0,
                    0x77,
                    1.05,
                    font,
                );
                1
            } else {
                let total = bookmarks.len();
                let safe_sel = selected.min(total - 1);
                let page_start = (safe_sel / HIGHLIGHTS_PER_PAGE) * HIGHLIGHTS_PER_PAGE;
                let mut card_y = HIGHLIGHT_CARD_Y;

                for display_idx in page_start..(page_start + HIGHLIGHTS_PER_PAGE).min(total) {
                    let real_idx = total - 1 - display_idx;
                    let b = &bookmarks[real_idx];
                    let is_selected = display_idx == safe_sel;

                    if is_selected {
                        canvas.fill_rect(margin_x, card_y + 20, 6, HIGHLIGHT_CARD_H - 40, 0x00);
                    }
                    let text_x = (margin_x + if is_selected { 28 } else { 14 }) as f32;
                    let head = match lang {
                        UiLang::Zh => format!(
                            "第 {} 章 · 第 {} 页  ·  {}",
                            b.chapter_index + 1,
                            b.page_index + 1,
                            b.chapter_title
                        ),
                        UiLang::En => format!(
                            "Ch {} · P. {}  ·  {}",
                            b.chapter_index + 1,
                            b.page_index + 1,
                            b.chapter_title
                        ),
                    };
                    let head_disp = truncate_to_width(&head, font, 26.0, inner_w as f32 - 200.0);
                    draw_text_left(
                        &mut canvas,
                        &head_disp,
                        text_x,
                        (card_y + 62) as f32,
                        26.0,
                        if is_selected { 0x00 } else { 0x22 },
                        1.15,
                        font,
                    );
                    let lines = wrap_ui_lines(&b.excerpt, font, 22.0, inner_w as f32 - 210.0, 2);
                    for (li, line) in lines.iter().enumerate() {
                        draw_text_left(
                            &mut canvas,
                            line,
                            text_x,
                            (card_y + 112 + li * 36) as f32,
                            22.0,
                            0x55,
                            1.05,
                            font,
                        );
                    }
                    if is_selected {
                        let del_w = (right_x as usize).saturating_sub(HIGHLIGHT_DEL_X);
                        let del_h = 44usize;
                        let del_y = card_y + HIGHLIGHT_CARD_H - 60;
                        draw_pill_btn(
                            &mut canvas,
                            HIGHLIGHT_DEL_X,
                            del_y,
                            del_w,
                            del_h,
                            tr(lang, "删除", "Delete"),
                            false,
                            21.0,
                            font,
                        );
                    }
                    card_y += HIGHLIGHT_CARD_H;
                    canvas.draw_hline(margin_x, card_y, inner_w, 1, 0xE2);
                }
                total.div_ceil(HIGHLIGHTS_PER_PAGE)
            }
        }
    };

    let footer_y = SCREEN_HEIGHT - 122;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    let total_items = match tab {
        HighlightsTab::Highlights => highlights.len(),
        HighlightsTab::Bookmarks => bookmarks.len(),
    };
    let left_hint = if total_items == 0 {
        tr(
            lang,
            "可在无线伴侣中批注并导出 Markdown",
            "Annotate & export Markdown via Wi-Fi Sync",
        )
        .to_string()
    } else {
        let cur_page = (selected.min(total_items - 1) / HIGHLIGHTS_PER_PAGE) + 1;
        match lang {
            UiLang::Zh => format!("点击条目跳回原文 · 第 {cur_page}/{total_pages} 页"),
            UiLang::En => format!("Tap item to jump · {cur_page}/{total_pages}"),
        }
    };
    draw_text_left(
        &mut canvas,
        &left_hint,
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x66,
        1.05,
        font,
    );
    draw_footer_nav_buttons_lang(
        &mut canvas,
        total_pages,
        tr(lang, "返回", "Back"),
        lang,
        font,
    );

    canvas.quantize_16_levels();
    canvas
}

fn wrap_ui_lines(
    text: &str,
    font: &mut FontFace,
    font_size: f32,
    max_width: f32,
    max_lines: usize,
) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    let clean: String = text
        .chars()
        .take(512)
        .map(|c| if c == '\n' { ' ' } else { c })
        .collect();
    let chars: Vec<char> = clean.trim().chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }

    let mut lines = Vec::new();
    let mut start = 0usize;
    while start < chars.len() && lines.len() < max_lines {
        let is_last = lines.len() + 1 == max_lines;
        let remaining: String = chars[start..].iter().collect();
        if measure_text_width(&remaining, font, font_size) <= max_width {
            lines.push(remaining);
            break;
        }
        if is_last {
            lines.push(truncate_to_width(&remaining, font, font_size, max_width));
            break;
        }
        let mut end = start;
        let mut cur = String::new();
        while end < chars.len() {
            let mut next = cur.clone();
            next.push(chars[end]);
            if measure_text_width(&next, font, font_size) > max_width && !cur.is_empty() {
                break;
            }
            cur = next;
            end += 1;
        }
        lines.push(cur);
        start = end;
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn draw_text_centered(
    canvas: &mut GrayCanvas,
    text: &str,
    center_x: f32,
    baseline_y: f32,
    font_size: f32,
    ink_color: u8,
    ink_gamma: f32,
    font: &mut FontFace,
) {
    let w = measure_text_width(text, font, font_size);
    draw_text_left(
        canvas,
        text,
        center_x - w / 2.0,
        baseline_y,
        font_size,
        ink_color,
        ink_gamma,
        font,
    );
}

fn measure_mono_width(text: &str, font: &mut FontFace, font_size: f32) -> f32 {
    let style = crate::book::InlineStyle {
        code: true,
        ..Default::default()
    };
    let mut w = 0.0f32;
    let mut prev: Option<(usize, char)> = None;
    for ch in text.chars() {
        let gm = font.resolve_styled_glyph(ch, font_size, style, prev);
        prev = Some((gm.font_slot, ch));
        w += gm.kern + gm.metrics.advance_width;
    }
    w
}

pub fn render_files(ctx: &FilesContext<'_>, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let lang = ctx.lang;
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        tr(lang, "文件管理", "Files"),
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    draw_text_right(
        &mut canvas,
        &match lang {
            UiLang::Zh => format!("{} 项 · {}", ctx.rows.len(), ctx.total_size_label),
            UiLang::En => format!("{} items · {}", ctx.rows.len(), ctx.total_size_label),
        },
        right_x,
        120.0,
        24.0,
        0x66,
        1.05,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    for (idx, tab) in FileTab::ALL.into_iter().enumerate() {
        let (tx, tw) = files_tab_rect(idx);
        let active = tab == ctx.tab;
        if active {
            canvas.fill_rect(tx, FILES_TAB_Y, tw, FILES_TAB_H, 0x11);
        } else {
            canvas.draw_rect_outline(tx, FILES_TAB_Y, tw, FILES_TAB_H, 1, 0x99);
        }
        draw_text_centered(
            &mut canvas,
            &format!("{} {}", tab.label_for(lang), ctx.tab_counts[idx]),
            tx as f32 + tw as f32 / 2.0,
            (FILES_TAB_Y + 36) as f32,
            22.0,
            if active { 0xFF } else { 0x33 },
            1.15,
            font,
        );
    }
    canvas.draw_hline(margin_x, FILES_ROW_Y, inner_w, 1, 0xCC);

    if ctx.rows.is_empty() {
        draw_text_centered(
            &mut canvas,
            tr(lang, "此目录暂无文件", "No files in this folder"),
            center_x,
            640.0,
            34.0,
            0x55,
            1.15,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "可通过「无线伴侣」从手机或电脑上传",
                "Upload files from your phone via Wi-Fi Sync",
            ),
            center_x,
            702.0,
            23.0,
            0x77,
            1.05,
            font,
        );
    } else {
        let page_start = ctx.page * FILES_PER_PAGE;
        let mut row_y = FILES_ROW_Y;
        for (idx, row) in ctx
            .rows
            .iter()
            .enumerate()
            .skip(page_start)
            .take(FILES_PER_PAGE)
        {
            let is_selected = idx == ctx.selected;
            if is_selected {
                canvas.fill_rect(margin_x, row_y + 20, 6, FILES_ROW_H - 40, 0x00);
            }
            let text_x = (margin_x + if is_selected { 28 } else { 14 }) as f32;
            let max_w = FILES_DEL_X as f32 - 36.0 - text_x;
            let name_disp = truncate_to_width(&row.name, font, 28.0, max_w);
            draw_text_left(
                &mut canvas,
                &name_disp,
                text_x,
                (row_y + 52) as f32,
                28.0,
                if is_selected { 0x00 } else { 0x22 },
                1.15,
                font,
            );
            let sub = if row.active {
                format!(
                    "{} · {} · {}",
                    row.size_label,
                    row.meta_label,
                    tr(lang, "当前使用", "Active")
                )
            } else {
                format!("{} · {}", row.size_label, row.meta_label)
            };
            let sub_disp = truncate_to_width(&sub, font, 21.0, max_w);
            draw_text_left(
                &mut canvas,
                &sub_disp,
                text_x,
                (row_y + 92) as f32,
                21.0,
                0x66,
                1.05,
                font,
            );

            if row.writable {
                let del_w = (right_x as usize).saturating_sub(FILES_DEL_X);
                let del_y = row_y + 34;
                let del_h = 54usize;
                canvas.draw_rect_outline(FILES_DEL_X, del_y, del_w, del_h, 1, 0x99);
                draw_text_centered(
                    &mut canvas,
                    tr(lang, "删除", "Delete"),
                    FILES_DEL_X as f32 + del_w as f32 / 2.0,
                    (del_y + 36) as f32,
                    22.0,
                    0x33,
                    1.1,
                    font,
                );
            } else {
                draw_text_right(
                    &mut canvas,
                    tr(lang, "只读", "RO"),
                    right_x,
                    (row_y + 68) as f32,
                    21.0,
                    0x77,
                    1.05,
                    font,
                );
            }
            row_y += FILES_ROW_H;
            canvas.draw_hline(margin_x, row_y, inner_w, 1, 0xE2);
        }
    }

    if let Some(target_name) = ctx.confirm_delete {
        canvas.fill_rect(margin_x, ACTION_Y - 16, inner_w, ACTION_H + 32, 0xFF);
        canvas.draw_hline(margin_x, ACTION_Y - 16, inner_w, 1, 0x33);
        let prompt = truncate_to_width(
            &match lang {
                UiLang::Zh => format!("永久删除「{target_name}」？"),
                UiLang::En => format!("Delete \"{target_name}\"?"),
            },
            font,
            24.0,
            right_x - (action_x(ShelfButton::Confirm) + ACTION_W + 24) as f32,
        );
        draw_text_right(
            &mut canvas,
            &prompt,
            right_x,
            (ACTION_Y + 50) as f32,
            24.0,
            0x11,
            1.15,
            font,
        );
        for (btn, label) in [
            (ShelfButton::Cancel, tr(lang, "取消", "Cancel")),
            (ShelfButton::Confirm, tr(lang, "确认删除", "Delete")),
        ] {
            let x = action_x(btn);
            canvas.draw_rect_outline(x, ACTION_Y, ACTION_W, ACTION_H, 2, 0x22);
            draw_text_centered(
                &mut canvas,
                label,
                (x + ACTION_W / 2) as f32,
                (ACTION_Y + 50) as f32,
                25.0,
                0x11,
                1.15,
                font,
            );
        }
    }

    let footer_y = TRANSFER_FOOTER_Y;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    let left_text = match ctx.status_msg {
        Some(msg) => msg.to_string(),
        None => match lang {
            UiLang::Zh => format!("第 {}/{} 页", ctx.page + 1, ctx.total_pages.max(1)),
            UiLang::En => format!("Page {}/{}", ctx.page + 1, ctx.total_pages.max(1)),
        },
    };
    let left_disp = truncate_to_width(&left_text, font, 22.0, inner_w as f32 - 260.0);
    draw_text_left(
        &mut canvas,
        &left_disp,
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x44,
        1.1,
        font,
    );
    draw_footer_nav_buttons_lang(
        &mut canvas,
        ctx.total_pages,
        tr(lang, "返回书架", "Back"),
        lang,
        font,
    );

    canvas.quantize_16_levels();
    canvas
}

#[allow(clippy::too_many_arguments)]
fn draw_mono_centered(
    canvas: &mut GrayCanvas,
    text: &str,
    center_x: f32,
    baseline_y: f32,
    font_size: f32,
    ink_color: u8,
    ink_gamma: f32,
    font: &mut FontFace,
) {
    let style = crate::book::InlineStyle {
        code: true,
        ..Default::default()
    };
    let w = measure_mono_width(text, font, font_size);
    let mut cursor_x = center_x - w / 2.0;
    let base_y = baseline_y.round() as i32;
    let mut prev: Option<(usize, char)> = None;
    for ch in text.chars() {
        let gm = font.resolve_styled_glyph(ch, font_size, style, prev);
        prev = Some((gm.font_slot, ch));
        cursor_x += gm.kern;
        if ch != ' ' {
            let glyph = font.rasterize_slot_cached(gm.font_slot, ch, gm.effective_px);
            if glyph.metrics.width > 0 && glyph.metrics.height > 0 {
                let gx = cursor_x.round() as i32 + glyph.metrics.xmin;
                let gy = base_y - glyph.metrics.height as i32 - glyph.metrics.ymin;
                canvas.blend_glyph(
                    gx,
                    gy,
                    glyph.metrics.width,
                    glyph.metrics.height,
                    &glyph.bitmap,
                    ink_gamma,
                    ink_color,
                );
            }
        }
        cursor_x += gm.metrics.advance_width;
    }
}

pub const SEARCH_QUERY_Y: usize = 166;
pub const SEARCH_QUERY_H: usize = 66;
pub const SEARCH_CHIP_Y: usize = 248;
pub const SEARCH_CHIP_H: usize = 48;
pub const SEARCH_CHIP_ROW_GAP: usize = 12;
pub const SEARCH_CHIP_ROWS: usize = 2;
pub const SEARCH_CHIP_PER_ROW: usize = 4;
pub const SEARCH_RESULTS_Y: usize = 376;
pub const SEARCH_RESULT_H: usize = 148;
pub const SEARCH_KEYPAD_Y: usize = 890;
pub const SEARCH_KEY_H: usize = 82;
pub const SEARCH_KEY_GAP: usize = 10;

pub struct SearchContext<'a> {
    pub lang: UiLang,
    pub book_title: &'a str,
    pub query: &'a str,
    pub keywords: &'a [String],
    pub hits: &'a [crate::book::SearchHit],
    pub selected: usize,
    pub keyboard_open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchHeaderAction {
    Clear,
    ToggleKeyboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKey {
    Char(char),
    Space,
    Backspace,
    Search,
}

pub fn search_results_per_page(keyboard_open: bool) -> usize {
    if keyboard_open { 3 } else { 6 }
}

pub fn search_header_at(x: usize, y: usize) -> Option<SearchHeaderAction> {
    if !(SEARCH_QUERY_Y..SEARCH_QUERY_Y + SEARCH_QUERY_H).contains(&y) {
        return None;
    }
    let right_edge = SCREEN_WIDTH - HOME_MARGIN_X;
    let kb_w = 108usize;
    let clear_w = 96usize;
    let kb_x = right_edge - kb_w;
    let clear_x = kb_x - 10 - clear_w;
    if (kb_x..=right_edge).contains(&x) {
        Some(SearchHeaderAction::ToggleKeyboard)
    } else if (clear_x..clear_x + clear_w).contains(&x) {
        Some(SearchHeaderAction::Clear)
    } else {
        None
    }
}

pub fn search_chip_rect(idx: usize) -> (usize, usize, usize, usize) {
    let row = idx / SEARCH_CHIP_PER_ROW;
    let col = idx % SEARCH_CHIP_PER_ROW;
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let gap = 12usize;
    let w = (inner_w - gap * (SEARCH_CHIP_PER_ROW - 1)) / SEARCH_CHIP_PER_ROW;
    let x = HOME_MARGIN_X + col * (w + gap);
    let y = SEARCH_CHIP_Y + row * (SEARCH_CHIP_H + SEARCH_CHIP_ROW_GAP);
    (x, y, w, SEARCH_CHIP_H)
}

pub fn search_chip_at(x: usize, y: usize, chip_count: usize) -> Option<usize> {
    let max_chips = chip_count.min(SEARCH_CHIP_ROWS * SEARCH_CHIP_PER_ROW);
    (0..max_chips).find(|&i| rect_contains(search_chip_rect(i), x, y))
}

pub fn search_result_at(x: usize, y: usize, keyboard_open: bool, total: usize) -> Option<usize> {
    if !(HOME_MARGIN_X..SCREEN_WIDTH - HOME_MARGIN_X).contains(&x) || total == 0 {
        return None;
    }
    let per_page = search_results_per_page(keyboard_open);
    let list_h = per_page * SEARCH_RESULT_H;
    if !(SEARCH_RESULTS_Y..SEARCH_RESULTS_Y + list_h).contains(&y) {
        return None;
    }
    let slot = (y - SEARCH_RESULTS_Y) / SEARCH_RESULT_H;
    (slot < per_page).then_some(slot)
}

fn search_keyboard_rows() -> [&'static [SearchKey]; 4] {
    const R0: [SearchKey; 10] = [
        SearchKey::Char('1'),
        SearchKey::Char('2'),
        SearchKey::Char('3'),
        SearchKey::Char('4'),
        SearchKey::Char('5'),
        SearchKey::Char('6'),
        SearchKey::Char('7'),
        SearchKey::Char('8'),
        SearchKey::Char('9'),
        SearchKey::Char('0'),
    ];
    const R1: [SearchKey; 10] = [
        SearchKey::Char('q'),
        SearchKey::Char('w'),
        SearchKey::Char('e'),
        SearchKey::Char('r'),
        SearchKey::Char('t'),
        SearchKey::Char('y'),
        SearchKey::Char('u'),
        SearchKey::Char('i'),
        SearchKey::Char('o'),
        SearchKey::Char('p'),
    ];
    const R2: [SearchKey; 9] = [
        SearchKey::Char('a'),
        SearchKey::Char('s'),
        SearchKey::Char('d'),
        SearchKey::Char('f'),
        SearchKey::Char('g'),
        SearchKey::Char('h'),
        SearchKey::Char('j'),
        SearchKey::Char('k'),
        SearchKey::Char('l'),
    ];
    const R3: [SearchKey; 10] = [
        SearchKey::Char('z'),
        SearchKey::Char('x'),
        SearchKey::Char('c'),
        SearchKey::Char('v'),
        SearchKey::Char('b'),
        SearchKey::Char('n'),
        SearchKey::Char('m'),
        SearchKey::Space,
        SearchKey::Backspace,
        SearchKey::Search,
    ];
    [&R0, &R1, &R2, &R3]
}

fn search_key_rect(row: usize, col: usize, row_len: usize) -> (usize, usize, usize, usize) {
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let total_gap = SEARCH_KEY_GAP * (row_len - 1);
    let kw = (inner_w - total_gap) / row_len;
    let x = HOME_MARGIN_X + col * (kw + SEARCH_KEY_GAP);
    let y = SEARCH_KEYPAD_Y + row * (SEARCH_KEY_H + SEARCH_KEY_GAP);
    (x, y, kw, SEARCH_KEY_H)
}

pub fn search_key_at(x: usize, y: usize) -> Option<SearchKey> {
    let rows = search_keyboard_rows();
    for (r, keys) in rows.iter().enumerate() {
        for (c, &key) in keys.iter().enumerate() {
            if rect_contains(search_key_rect(r, c, keys.len()), x, y) {
                return Some(key);
            }
        }
    }
    None
}

pub fn render_search(ctx: &SearchContext<'_>, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let lang = ctx.lang;
    let margin_x = HOME_MARGIN_X;
    let right_edge = SCREEN_WIDTH - margin_x;
    let inner_w = SCREEN_WIDTH - margin_x * 2;

    draw_text_left(
        &mut canvas,
        tr(lang, "书内搜索", "Search Book"),
        margin_x as f32,
        122.0,
        44.0,
        0x00,
        1.2,
        font,
    );
    let bk = truncate_to_width(ctx.book_title, font, 23.0, inner_w as f32 * 0.56);
    draw_text_right(
        &mut canvas,
        &bk,
        right_edge as f32,
        118.0,
        23.0,
        0x66,
        1.05,
        font,
    );
    canvas.draw_hline(margin_x, 148, inner_w, 2, 0x11);

    // Query bar + Clear + Keyboard toggle.
    let kb_w = 108usize;
    let clear_w = 96usize;
    let kb_x = right_edge - kb_w;
    let clear_x = kb_x - 10 - clear_w;
    let box_w = clear_x.saturating_sub(margin_x + 12);
    canvas.fill_rect(margin_x, SEARCH_QUERY_Y, box_w, SEARCH_QUERY_H, 0xF6);
    canvas.draw_rect_outline(margin_x, SEARCH_QUERY_Y, box_w, SEARCH_QUERY_H, 2, 0x22);
    let q_disp = if ctx.query.is_empty() {
        tr(lang, "点下方词条或用键盘输入…", "Tap a term or type below…")
    } else {
        ctx.query
    };
    let q_fit = truncate_to_width(q_disp, font, 28.0, box_w as f32 - 28.0);
    draw_text_left(
        &mut canvas,
        &q_fit,
        (margin_x + 16) as f32,
        (SEARCH_QUERY_Y + 43) as f32,
        28.0,
        if ctx.query.is_empty() { 0x77 } else { 0x00 },
        if ctx.query.is_empty() { 1.05 } else { 1.2 },
        font,
    );
    draw_pill_btn(
        &mut canvas,
        clear_x,
        SEARCH_QUERY_Y,
        clear_w,
        SEARCH_QUERY_H,
        tr(lang, "清空", "Clear"),
        false,
        22.0,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        kb_x,
        SEARCH_QUERY_Y,
        kb_w,
        SEARCH_QUERY_H,
        if ctx.keyboard_open {
            tr(lang, "收起", "Hide")
        } else {
            tr(lang, "键盘", "Keys")
        },
        ctx.keyboard_open,
        22.0,
        font,
    );

    // Quick keyword chips strip.
    for (i, kw) in ctx
        .keywords
        .iter()
        .take(SEARCH_CHIP_ROWS * SEARCH_CHIP_PER_ROW)
        .enumerate()
    {
        let (cx, cy, cw, ch) = search_chip_rect(i);
        let active = !ctx.query.is_empty() && ctx.query.eq_ignore_ascii_case(kw);
        let label = truncate_to_width(kw, font, 21.0, cw as f32 - 16.0);
        draw_pill_btn(&mut canvas, cx, cy, cw, ch, &label, active, 21.0, font);
    }
    canvas.draw_hline(margin_x, SEARCH_RESULTS_Y - 12, inner_w, 1, 0xDD);

    // Results list.
    let per_page = search_results_per_page(ctx.keyboard_open);
    let safe_sel = if ctx.hits.is_empty() {
        0
    } else {
        ctx.selected.min(ctx.hits.len() - 1)
    };
    let page_start = (safe_sel / per_page) * per_page;
    let total_pages = ctx.hits.len().max(1).div_ceil(per_page);

    if ctx.hits.is_empty() {
        let msg = if ctx.query.is_empty() {
            tr(
                lang,
                "请选择推荐词条，或使用键盘输入英文/数字检索",
                "Pick a suggested term or type with the keyboard",
            )
        } else {
            tr(lang, "未找到匹配内容，换个关键词试试", "No matches found")
        };
        draw_text_centered(
            &mut canvas,
            msg,
            SCREEN_WIDTH as f32 / 2.0,
            (SEARCH_RESULTS_Y + 120) as f32,
            24.0,
            0x77,
            1.08,
            font,
        );
    } else {
        let mut ry = SEARCH_RESULTS_Y;
        for (idx, hit) in ctx.hits.iter().enumerate().skip(page_start).take(per_page) {
            let is_sel = idx == safe_sel;
            if is_sel {
                canvas.fill_rect(margin_x, ry + 4, inner_w, SEARCH_RESULT_H - 12, 0xF3);
                canvas.fill_rect(margin_x, ry + 16, 6, SEARCH_RESULT_H - 36, 0x00);
            }
            let head = truncate_to_width(&hit.chapter_title, font, 25.0, inner_w as f32 - 44.0);
            let snip = truncate_to_width(&hit.snippet, font, 22.0, inner_w as f32 - 44.0);
            draw_text_left(
                &mut canvas,
                &head,
                (margin_x + 22) as f32,
                (ry + 44) as f32,
                25.0,
                0x11,
                1.22,
                font,
            );
            draw_text_left(
                &mut canvas,
                &snip,
                (margin_x + 22) as f32,
                (ry + 92) as f32,
                22.0,
                0x44,
                1.08,
                font,
            );
            ry += SEARCH_RESULT_H;
            canvas.draw_hline(margin_x, ry - 4, inner_w, 1, 0xE2);
        }
    }

    // Optional compact on-screen keyboard.
    if ctx.keyboard_open {
        canvas.draw_hline(margin_x, SEARCH_KEYPAD_Y - 14, inner_w, 1, 0xBB);
        let rows = search_keyboard_rows();
        for (r, keys) in rows.iter().enumerate() {
            for (c, &key) in keys.iter().enumerate() {
                let (kx, ky, kw, kh) = search_key_rect(r, c, keys.len());
                let (label, active) = match key {
                    SearchKey::Char(ch) => (ch.to_ascii_uppercase().to_string(), false),
                    SearchKey::Space => (tr(lang, "空格", "Space").to_string(), false),
                    SearchKey::Backspace => (tr(lang, "退格", "Del").to_string(), false),
                    SearchKey::Search => (tr(lang, "搜", "Go").to_string(), true),
                };
                draw_pill_btn(&mut canvas, kx, ky, kw, kh, &label, active, 24.0, font);
            }
        }
    }

    // Standard footer with strict right-side navigation buttons.
    let footer_y = TRANSFER_FOOTER_Y;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    let summary = if ctx.hits.is_empty() {
        tr(lang, "共 0 条匹配", "0 matches").to_string()
    } else {
        match lang {
            UiLang::Zh => format!(
                "共 {} 条 · 第 {}/{} 页",
                ctx.hits.len(),
                page_start / per_page + 1,
                total_pages
            ),
            UiLang::En => format!(
                "{} matches · {}/{}",
                ctx.hits.len(),
                page_start / per_page + 1,
                total_pages
            ),
        }
    };
    draw_text_left(
        &mut canvas,
        &summary,
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x55,
        1.08,
        font,
    );
    draw_footer_nav_buttons_lang(
        &mut canvas,
        total_pages,
        tr(lang, "返回阅读", "Back"),
        lang,
        font,
    );

    canvas.quantize_16_levels();
    canvas
}

// ---------------------------------------------------------------------------
// Built-in Wi-Fi Manager (`View::Wifi`)
// ---------------------------------------------------------------------------

pub const WIFI_CTRL_Y: usize = 176;
pub const WIFI_CTRL_H: usize = 58;
pub const WIFI_LIST_Y: usize = 264;
pub const WIFI_ROW_H: usize = 132;
pub const WIFI_PER_PAGE: usize = 7;

pub const WIFI_PW_BOX_Y: usize = 330;
pub const WIFI_PW_BOX_H: usize = 74;
pub const WIFI_KB_Y: usize = 680;
pub const WIFI_KEY_H: usize = 92;
pub const WIFI_KEY_GAP: usize = 10;

pub struct WifiContext<'a> {
    pub lang: UiLang,
    pub wifi: &'a crate::transfer::WifiStatus,
    #[allow(dead_code)]
    pub auto_wifi_off: bool,
    pub networks: &'a [WifiNetwork],
    pub selected: usize,
    pub password_target: Option<&'a str>,
    pub password: &'a str,
    pub show_password: bool,
    pub shift: bool,
    pub symbols: bool,
    pub status_msg: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiTopAction {
    ToggleRadio,
    Scan,
    ToggleAutoOff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiPwAction {
    ToggleShow,
    Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiKey {
    Char(char),
    Shift,
    Symbols,
    Space,
    Backspace,
    Connect,
}

pub fn wifi_top_rect(index: usize) -> (usize, usize, usize, usize) {
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let gap = 14usize;
    let w = (inner_w - gap * 2) / 3;
    let x = HOME_MARGIN_X + index * (w + gap);
    (x, WIFI_CTRL_Y, w, WIFI_CTRL_H)
}

pub fn wifi_top_at(x: usize, y: usize) -> Option<WifiTopAction> {
    if rect_contains(wifi_top_rect(0), x, y) {
        Some(WifiTopAction::ToggleRadio)
    } else if rect_contains(wifi_top_rect(1), x, y) {
        Some(WifiTopAction::Scan)
    } else if rect_contains(wifi_top_rect(2), x, y) {
        Some(WifiTopAction::ToggleAutoOff)
    } else {
        None
    }
}

/// Returns `(row_slot, hit_forget_btn)` for the Wi-Fi network list.
pub fn wifi_list_row_at(x: usize, y: usize, count: usize) -> Option<(usize, bool)> {
    let right_edge = SCREEN_WIDTH - HOME_MARGIN_X;
    if !(HOME_MARGIN_X..right_edge).contains(&x) || count == 0 {
        return None;
    }
    let max_h = WIFI_PER_PAGE * WIFI_ROW_H;
    if !(WIFI_LIST_Y..WIFI_LIST_Y + max_h).contains(&y) {
        return None;
    }
    let slot = (y - WIFI_LIST_Y) / WIFI_ROW_H;
    if slot >= count {
        return None;
    }
    let forget_x = right_edge.saturating_sub(148);
    let hit_forget = x >= forget_x;
    Some((slot, hit_forget))
}

pub fn wifi_pw_action_at(x: usize, y: usize) -> Option<WifiPwAction> {
    if !(WIFI_PW_BOX_Y..WIFI_PW_BOX_Y + WIFI_PW_BOX_H).contains(&y) {
        return None;
    }
    let right_edge = SCREEN_WIDTH - HOME_MARGIN_X;
    let clear_w = 104usize;
    let show_w = 112usize;
    let clear_x = right_edge - clear_w;
    let show_x = clear_x - 10 - show_w;
    if (clear_x..=right_edge).contains(&x) {
        Some(WifiPwAction::Clear)
    } else if (show_x..show_x + show_w).contains(&x) {
        Some(WifiPwAction::ToggleShow)
    } else {
        None
    }
}

fn wifi_keyboard_rows(symbols: bool) -> [&'static [WifiKey]; 4] {
    const L0: [WifiKey; 10] = [
        WifiKey::Char('1'),
        WifiKey::Char('2'),
        WifiKey::Char('3'),
        WifiKey::Char('4'),
        WifiKey::Char('5'),
        WifiKey::Char('6'),
        WifiKey::Char('7'),
        WifiKey::Char('8'),
        WifiKey::Char('9'),
        WifiKey::Char('0'),
    ];
    const L1: [WifiKey; 10] = [
        WifiKey::Char('q'),
        WifiKey::Char('w'),
        WifiKey::Char('e'),
        WifiKey::Char('r'),
        WifiKey::Char('t'),
        WifiKey::Char('y'),
        WifiKey::Char('u'),
        WifiKey::Char('i'),
        WifiKey::Char('o'),
        WifiKey::Char('p'),
    ];
    const L2: [WifiKey; 9] = [
        WifiKey::Char('a'),
        WifiKey::Char('s'),
        WifiKey::Char('d'),
        WifiKey::Char('f'),
        WifiKey::Char('g'),
        WifiKey::Char('h'),
        WifiKey::Char('j'),
        WifiKey::Char('k'),
        WifiKey::Char('l'),
    ];
    const L3: [WifiKey; 10] = [
        WifiKey::Shift,
        WifiKey::Char('z'),
        WifiKey::Char('x'),
        WifiKey::Char('c'),
        WifiKey::Char('v'),
        WifiKey::Char('b'),
        WifiKey::Char('n'),
        WifiKey::Char('m'),
        WifiKey::Backspace,
        WifiKey::Symbols,
    ];
    const S0: [WifiKey; 10] = [
        WifiKey::Char('!'),
        WifiKey::Char('@'),
        WifiKey::Char('#'),
        WifiKey::Char('$'),
        WifiKey::Char('%'),
        WifiKey::Char('^'),
        WifiKey::Char('&'),
        WifiKey::Char('*'),
        WifiKey::Char('('),
        WifiKey::Char(')'),
    ];
    const S1: [WifiKey; 10] = [
        WifiKey::Char('-'),
        WifiKey::Char('_'),
        WifiKey::Char('='),
        WifiKey::Char('+'),
        WifiKey::Char('.'),
        WifiKey::Char(','),
        WifiKey::Char('/'),
        WifiKey::Char(':'),
        WifiKey::Char(';'),
        WifiKey::Char('?'),
    ];
    const S2: [WifiKey; 8] = [
        WifiKey::Char('['),
        WifiKey::Char(']'),
        WifiKey::Char('~'),
        WifiKey::Char('\''),
        WifiKey::Char('"'),
        WifiKey::Char('\\'),
        WifiKey::Char('|'),
        WifiKey::Char('`'),
    ];
    const S3: [WifiKey; 4] = [
        WifiKey::Symbols,
        WifiKey::Space,
        WifiKey::Backspace,
        WifiKey::Connect,
    ];
    if symbols {
        [&S0, &S1, &S2, &S3]
    } else {
        [&L0, &L1, &L2, &L3]
    }
}

fn wifi_key_rect(row: usize, col: usize, row_len: usize) -> (usize, usize, usize, usize) {
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let total_gap = WIFI_KEY_GAP * (row_len - 1);
    let kw = (inner_w - total_gap) / row_len;
    let x = HOME_MARGIN_X + col * (kw + WIFI_KEY_GAP);
    let y = WIFI_KB_Y + row * (WIFI_KEY_H + WIFI_KEY_GAP);
    (x, y, kw, WIFI_KEY_H)
}

pub fn wifi_bottom_bar_rects() -> [(usize, usize, usize, usize); 2] {
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let gap = 14usize;
    let space_w = (inner_w - gap) * 62 / 100;
    let y = WIFI_KB_Y + 4 * (WIFI_KEY_H + WIFI_KEY_GAP);
    [
        (HOME_MARGIN_X, y, space_w, WIFI_KEY_H),
        (
            HOME_MARGIN_X + space_w + gap,
            y,
            inner_w - space_w - gap,
            WIFI_KEY_H,
        ),
    ]
}

pub fn wifi_key_at(x: usize, y: usize, symbols: bool) -> Option<WifiKey> {
    let rows = wifi_keyboard_rows(symbols);
    for (r, keys) in rows.iter().enumerate() {
        for (c, &key) in keys.iter().enumerate() {
            if rect_contains(wifi_key_rect(r, c, keys.len()), x, y) {
                return Some(key);
            }
        }
    }
    if !symbols {
        let [space_r, join_r] = wifi_bottom_bar_rects();
        if rect_contains(space_r, x, y) {
            return Some(WifiKey::Space);
        }
        if rect_contains(join_r, x, y) {
            return Some(WifiKey::Connect);
        }
    }
    None
}

fn wifi_signal_label(dbm: i32) -> &'static str {
    if dbm >= -55 {
        "▂▄▆█"
    } else if dbm >= -67 {
        "▂▄▆"
    } else if dbm >= -78 {
        "▂▄"
    } else if dbm > -100 {
        "▂"
    } else {
        "—"
    }
}

pub fn render_wifi(ctx: &WifiContext<'_>, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let lang = ctx.lang;
    let margin_x = HOME_MARGIN_X;
    let right_edge = SCREEN_WIDTH - margin_x;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        tr(lang, "Wi-Fi 网络", "Wi-Fi Networks"),
        margin_x as f32,
        126.0,
        44.0,
        0x00,
        1.2,
        font,
    );
    let status_text = if ctx.wifi.connected {
        match (ctx.wifi.ssid.as_deref(), ctx.wifi.ip.as_deref()) {
            (Some(ssid), Some(ip)) => format!("{ssid} · {ip}"),
            (Some(ssid), None) => ssid.to_string(),
            (None, Some(ip)) => ip.to_string(),
            (None, None) => tr(lang, "已连接", "Connected").to_string(),
        }
    } else if ctx.wifi.enabled == Some(false) {
        tr(lang, "Wi-Fi 已关闭", "Radio Off").to_string()
    } else {
        tr(lang, "未连接", "Not Connected").to_string()
    };
    let status_fit = truncate_to_width(&status_text, font, 22.0, inner_w as f32 * 0.54);
    draw_text_right(
        &mut canvas,
        &status_fit,
        right_edge as f32,
        120.0,
        22.0,
        if ctx.wifi.connected { 0x11 } else { 0x66 },
        1.08,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    let wifi_on = ctx.wifi.enabled == Some(true) || ctx.wifi.connected;
    let r0 = wifi_top_rect(0);
    let r1 = wifi_top_rect(1);
    let r2 = wifi_top_rect(2);
    draw_pill_btn(
        &mut canvas,
        r0.0,
        r0.1,
        r0.2,
        r0.3,
        if wifi_on {
            tr(lang, "关闭 Wi-Fi", "Wi-Fi · On")
        } else {
            tr(lang, "开启 Wi-Fi", "Wi-Fi · Off")
        },
        wifi_on,
        22.0,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        r1.0,
        r1.1,
        r1.2,
        r1.3,
        tr(lang, "扫描附近网络", "Scan Networks"),
        false,
        22.0,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        r2.0,
        r2.1,
        r2.2,
        r2.3,
        if ctx.auto_wifi_off {
            tr(lang, "阅读自动关 · 开", "Auto-Off · On")
        } else {
            tr(lang, "阅读自动关 · 关", "Auto-Off · Off")
        },
        ctx.auto_wifi_off,
        21.0,
        font,
    );
    canvas.draw_hline(margin_x, WIFI_LIST_Y - 10, inner_w, 1, 0xCC);

    let total_pages = if ctx.password_target.is_some() {
        1
    } else {
        ctx.networks.len().max(1).div_ceil(WIFI_PER_PAGE)
    };

    if let Some(target_ssid) = ctx.password_target {
        // Password entry sub-mode.
        draw_text_left(
            &mut canvas,
            &format!(
                "{}  {}",
                tr(lang, "连接至网络：", "Join Network:"),
                truncate_to_width(target_ssid, font, 30.0, inner_w as f32 - 210.0)
            ),
            margin_x as f32,
            298.0,
            30.0,
            0x00,
            1.2,
            font,
        );
        let clear_w = 104usize;
        let show_w = 112usize;
        let clear_x = right_edge - clear_w;
        let show_x = clear_x - 10 - show_w;
        let box_w = show_x.saturating_sub(margin_x + 12);
        canvas.fill_rect(margin_x, WIFI_PW_BOX_Y, box_w, WIFI_PW_BOX_H, 0xF7);
        canvas.draw_rect_outline(margin_x, WIFI_PW_BOX_Y, box_w, WIFI_PW_BOX_H, 2, 0x11);
        let masked = if ctx.password.is_empty() {
            tr(
                lang,
                "请输入 Wi-Fi 密码（留空可连开放网络）",
                "Enter password (blank for open)",
            )
            .to_string()
        } else if ctx.show_password {
            ctx.password.to_string()
        } else {
            "•".repeat(ctx.password.chars().count())
        };
        let pw_fit = truncate_to_width(&masked, font, 28.0, box_w as f32 - 28.0);
        draw_text_left(
            &mut canvas,
            &pw_fit,
            (margin_x + 16) as f32,
            (WIFI_PW_BOX_Y + 46) as f32,
            28.0,
            if ctx.password.is_empty() { 0x77 } else { 0x00 },
            1.15,
            font,
        );
        draw_pill_btn(
            &mut canvas,
            show_x,
            WIFI_PW_BOX_Y,
            show_w,
            WIFI_PW_BOX_H,
            if ctx.show_password {
                tr(lang, "隐藏", "Hide")
            } else {
                tr(lang, "显示", "Show")
            },
            ctx.show_password,
            22.0,
            font,
        );
        draw_pill_btn(
            &mut canvas,
            clear_x,
            WIFI_PW_BOX_Y,
            clear_w,
            WIFI_PW_BOX_H,
            tr(lang, "清空", "Clear"),
            false,
            22.0,
            font,
        );

        let hint = ctx.status_msg.unwrap_or(tr(
            lang,
            "支持大小写 Shift 与常用密码符号（!@#$…）",
            "Supports Shift uppercase & password symbols",
        ));
        draw_text_left(
            &mut canvas,
            hint,
            margin_x as f32,
            458.0,
            22.0,
            0x55,
            1.08,
            font,
        );

        let rows = wifi_keyboard_rows(ctx.symbols);
        for (r, keys) in rows.iter().enumerate() {
            for (c, &key) in keys.iter().enumerate() {
                let (kx, ky, kw, kh) = wifi_key_rect(r, c, keys.len());
                let (label, active) = match key {
                    WifiKey::Char(ch) => {
                        let c_out = if ctx.shift && ch.is_ascii_alphabetic() {
                            ch.to_ascii_uppercase()
                        } else {
                            ch
                        };
                        (c_out.to_string(), false)
                    }
                    WifiKey::Shift => (tr(lang, "大写", "Shift").to_string(), ctx.shift),
                    WifiKey::Symbols => (
                        if ctx.symbols { "ABC" } else { "#+=" }.to_string(),
                        ctx.symbols,
                    ),
                    WifiKey::Space => (tr(lang, "空格", "Space").to_string(), false),
                    WifiKey::Backspace => (tr(lang, "退格", "Del").to_string(), false),
                    WifiKey::Connect => (tr(lang, "连接", "Join").to_string(), true),
                };
                draw_pill_btn(&mut canvas, kx, ky, kw, kh, &label, active, 25.0, font);
            }
        }
        if !ctx.symbols {
            let [space_r, join_r] = wifi_bottom_bar_rects();
            draw_pill_btn(
                &mut canvas,
                space_r.0,
                space_r.1,
                space_r.2,
                space_r.3,
                tr(lang, "空格", "Space"),
                false,
                25.0,
                font,
            );
            draw_pill_btn(
                &mut canvas,
                join_r.0,
                join_r.1,
                join_r.2,
                join_r.3,
                tr(lang, "连接此网络", "Join Network"),
                true,
                26.0,
                font,
            );
        }
    } else if ctx.networks.is_empty() {
        draw_text_centered(
            &mut canvas,
            tr(lang, "暂未发现附近 Wi-Fi 网络", "No Wi-Fi networks listed"),
            center_x,
            600.0,
            34.0,
            0x44,
            1.15,
            font,
        );
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "点上方「扫描附近网络」刷新（仅 Kindle 真机支持 wpa_cli 扫描）",
                "Tap Scan Networks above (requires Kindle Linux wpa_cli)",
            ),
            center_x,
            664.0,
            23.0,
            0x77,
            1.05,
            font,
        );
    } else {
        let safe_sel = ctx.selected.min(ctx.networks.len() - 1);
        let page_start = (safe_sel / WIFI_PER_PAGE) * WIFI_PER_PAGE;
        let mut ry = WIFI_LIST_Y;
        for (idx, net) in ctx
            .networks
            .iter()
            .enumerate()
            .skip(page_start)
            .take(WIFI_PER_PAGE)
        {
            let is_sel = idx == safe_sel;
            if is_sel {
                canvas.fill_rect(margin_x, ry + 18, 6, WIFI_ROW_H - 36, 0x00);
            }
            let text_x = (margin_x + if is_sel { 28 } else { 14 }) as f32;
            let name = truncate_to_width(&net.ssid, font, 30.0, inner_w as f32 - 280.0);
            draw_text_left(
                &mut canvas,
                &name,
                text_x,
                (ry + 54) as f32,
                30.0,
                if net.connected || is_sel { 0x00 } else { 0x22 },
                if net.connected { 1.25 } else { 1.12 },
                font,
            );
            let state_txt = if net.connected {
                tr(lang, "已连接", "Connected")
            } else if net.saved {
                tr(lang, "已保存", "Saved")
            } else if net.secured {
                tr(lang, "加密 WPA", "Secured")
            } else {
                tr(lang, "开放网络", "Open")
            };
            let sig = if net.signal_dbm > -100 {
                format!(
                    "{} {} dBm",
                    wifi_signal_label(net.signal_dbm),
                    net.signal_dbm
                )
            } else {
                tr(lang, "不在范围", "Out of range").to_string()
            };
            draw_text_left(
                &mut canvas,
                &format!("{state_txt} · {sig}"),
                text_x,
                (ry + 98) as f32,
                21.0,
                0x66,
                1.05,
                font,
            );
            if net.saved {
                let fw = 128usize;
                draw_pill_btn(
                    &mut canvas,
                    right_edge - fw,
                    ry + 39,
                    fw,
                    54,
                    tr(lang, "忘记", "Forget"),
                    false,
                    21.0,
                    font,
                );
            } else if is_sel {
                let fw = 128usize;
                draw_pill_btn(
                    &mut canvas,
                    right_edge - fw,
                    ry + 39,
                    fw,
                    54,
                    tr(lang, "连接", "Join"),
                    true,
                    21.0,
                    font,
                );
            }
            ry += WIFI_ROW_H;
            canvas.draw_hline(margin_x, ry, inner_w, 1, 0xE2);
        }
    }

    let footer_y = TRANSFER_FOOTER_Y;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    let left_hint = ctx.status_msg.map(str::to_string).unwrap_or_else(|| {
        if ctx.password_target.is_some() {
            tr(lang, "轻触「取消」返回网络列表", "Tap Cancel to return").to_string()
        } else {
            match lang {
                UiLang::Zh => format!("共 {} 个网络 · 点选连接", ctx.networks.len()),
                UiLang::En => format!("{} networks · tap to join", ctx.networks.len()),
            }
        }
    });
    let left_fit = truncate_to_width(&left_hint, font, 22.0, inner_w as f32 - 360.0);
    draw_text_left(
        &mut canvas,
        &left_fit,
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x55,
        1.08,
        font,
    );
    draw_footer_nav_buttons_lang(
        &mut canvas,
        total_pages,
        if ctx.password_target.is_some() {
            tr(lang, "取消", "Cancel")
        } else {
            tr(lang, "返回", "Back")
        },
        lang,
        font,
    );

    canvas.quantize_16_levels();
    canvas
}

// ---------------------------------------------------------------------------
// System Hardware & Maintenance (`View::SystemTools`)
// ---------------------------------------------------------------------------

pub const SYSTOOLS_STATS_Y: usize = 178;
pub const SYSTOOLS_STATS_H: usize = 136;
pub const SYSTOOLS_GRID_Y: usize = 354;
pub const SYSTOOLS_ROW_H: usize = 122;
pub const SYSTOOLS_BTN_H: usize = 92;
pub const SYSTOOLS_CONFIRM_Y: usize = 1090;

pub struct SystemToolsContext<'a> {
    pub lang: UiLang,
    pub device_status: DeviceStatus,
    pub wifi: &'a crate::transfer::WifiStatus,
    pub eco_mode: bool,
    #[allow(dead_code)]
    pub auto_wifi_off: bool,
    pub pagepress_locked: bool,
    pub pagepress_sensitivity: crate::storage::PagePressSensitivity,
    pub haptic_strength: crate::storage::HapticStrength,
    pub tz_offset_mins: i32,
    pub clock_hm: (u8, u8),
    pub standby_mode_label: &'a str,
    pub cache_files: usize,
    pub cache_bytes: u64,
    pub free_mb: Option<u64>,
    pub book_count: usize,
    pub confirm_reboot: bool,
    pub status_msg: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemToolsAction {
    OpenWifi,
    ToggleLanguage,
    ToggleEcoMode,
    ToggleAutoWifiOff,
    TogglePagePressLock,
    CyclePagePressSensitivity,
    CycleHapticStrength,
    TimezoneMinus,
    TimezonePlus,
    CycleStandbyMode,
    ClearCache,
    RequestReboot,
    ConfirmReboot,
    CancelReboot,
}

fn systools_cell_rect(row: usize, col: usize) -> (usize, usize, usize, usize) {
    let inner_w = SCREEN_WIDTH - HOME_MARGIN_X * 2;
    let gap = 22usize;
    let w = (inner_w - gap) / 2;
    let x = HOME_MARGIN_X + col * (w + gap);
    let y = SYSTOOLS_GRID_Y + row * SYSTOOLS_ROW_H;
    (x, y, w, SYSTOOLS_BTN_H)
}

pub fn systools_action_at(x: usize, y: usize, confirm_reboot: bool) -> Option<SystemToolsAction> {
    if confirm_reboot && (SYSTOOLS_CONFIRM_Y..SYSTOOLS_CONFIRM_Y + 78).contains(&y) {
        let gap = 24usize;
        let btn_w = 240usize;
        let total = btn_w * 2 + gap;
        let sx = (SCREEN_WIDTH - total) / 2;
        if (sx..sx + btn_w).contains(&x) {
            return Some(SystemToolsAction::CancelReboot);
        }
        if (sx + btn_w + gap..sx + total).contains(&x) {
            return Some(SystemToolsAction::ConfirmReboot);
        }
        return None;
    }
    for row in 0..5 {
        for col in 0..2 {
            let r = systools_cell_rect(row, col);
            if rect_contains(r, x, y) {
                return match (row, col) {
                    (0, 0) => Some(SystemToolsAction::OpenWifi),
                    (0, 1) => Some(SystemToolsAction::ToggleLanguage),
                    (1, 0) => Some(SystemToolsAction::ToggleEcoMode),
                    (1, 1) => Some(SystemToolsAction::ToggleAutoWifiOff),
                    (2, 0) => Some(SystemToolsAction::TogglePagePressLock),
                    (2, 1) => Some(SystemToolsAction::CyclePagePressSensitivity),
                    (3, 0) => Some(SystemToolsAction::CycleHapticStrength),
                    (3, 1) => {
                        let mid = r.0 + r.2 / 2;
                        if x < mid {
                            Some(SystemToolsAction::TimezoneMinus)
                        } else {
                            Some(SystemToolsAction::TimezonePlus)
                        }
                    }
                    (4, 0) => Some(SystemToolsAction::ClearCache),
                    (4, 1) => Some(SystemToolsAction::RequestReboot),
                    _ => None,
                };
            }
        }
    }
    // Row 5 col 0: standby mode shortcut.
    if rect_contains(systools_cell_rect(5, 0), x, y) {
        return Some(SystemToolsAction::CycleStandbyMode);
    }
    None
}

pub fn render_system_tools(ctx: &SystemToolsContext<'_>, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let lang = ctx.lang;
    let margin_x = HOME_MARGIN_X;
    let right_edge = SCREEN_WIDTH - margin_x;
    let inner_w = SCREEN_WIDTH - margin_x * 2;

    draw_text_left(
        &mut canvas,
        tr(lang, "系统硬件与维护", "System & Hardware"),
        margin_x as f32,
        126.0,
        44.0,
        0x00,
        1.2,
        font,
    );
    let tz_str = crate::storage::format_tz_offset(ctx.tz_offset_mins);
    draw_text_right(
        &mut canvas,
        &format!("{:02}:{:02} · {tz_str}", ctx.clock_hm.0, ctx.clock_hm.1),
        right_edge as f32,
        120.0,
        23.0,
        0x55,
        1.08,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    // Compact device overview strip.
    canvas.fill_rect(margin_x, SYSTOOLS_STATS_Y, inner_w, SYSTOOLS_STATS_H, 0xF5);
    canvas.draw_rect_outline(
        margin_x,
        SYSTOOLS_STATS_Y,
        inner_w,
        SYSTOOLS_STATS_H,
        1,
        0x99,
    );
    let bat = ctx
        .device_status
        .battery_pct
        .map(|p| {
            format!(
                "{p}%{}",
                if ctx.device_status.charging {
                    tr(lang, " 充电", " Chg")
                } else {
                    ""
                }
            )
        })
        .unwrap_or_else(|| "—".to_string());
    let free = ctx
        .free_mb
        .map(|mb| {
            if mb >= 1024 {
                format!("{:.1} GB", mb as f32 / 1024.0)
            } else {
                format!("{mb} MB")
            }
        })
        .unwrap_or_else(|| "—".to_string());
    let wifi_s = if ctx.wifi.connected {
        ctx.wifi
            .ssid
            .as_deref()
            .unwrap_or(tr(lang, "已连", "Connected"))
    } else {
        tr(lang, "未连", "Offline")
    };
    let line1 = format!(
        "{} {bat}   ·   {} {wifi_s}   ·   {} {free}",
        tr(lang, "电量", "Battery"),
        tr(lang, "网络", "Wi-Fi"),
        tr(lang, "可用", "Free"),
    );
    let line2 = match lang {
        UiLang::Zh => format!(
            "本地书库 {} 本   ·   解析缓存 {} 项（{}）",
            ctx.book_count,
            ctx.cache_files,
            format_bytes(ctx.cache_bytes)
        ),
        UiLang::En => format!(
            "Library {} books   ·   Cache {} files ({})",
            ctx.book_count,
            ctx.cache_files,
            format_bytes(ctx.cache_bytes)
        ),
    };
    draw_text_left(
        &mut canvas,
        &truncate_to_width(&line1, font, 24.0, inner_w as f32 - 56.0),
        (margin_x + 28) as f32,
        (SYSTOOLS_STATS_Y + 52) as f32,
        24.0,
        0x11,
        1.18,
        font,
    );
    draw_text_left(
        &mut canvas,
        &truncate_to_width(&line2, font, 22.0, inner_w as f32 - 56.0),
        (margin_x + 28) as f32,
        (SYSTOOLS_STATS_Y + 100) as f32,
        22.0,
        0x55,
        1.08,
        font,
    );

    // 2-column grid of large e-ink controls.
    let items: [(usize, usize, String, bool); 10] = [
        (
            0,
            0,
            match (ctx.wifi.connected, ctx.wifi.ssid.as_deref()) {
                (true, Some(ssid)) => format!(
                    "{} · {} ›",
                    tr(lang, "Wi-Fi", "Wi-Fi"),
                    truncate_to_width(ssid, font, 22.0, 220.0)
                ),
                (true, None) => tr(lang, "Wi-Fi 管理 · 已连 ›", "Wi-Fi · Connected ›").to_string(),
                (false, _) => tr(lang, "Wi-Fi 管理 ›", "Wi-Fi Networks ›").to_string(),
            },
            ctx.wifi.connected,
        ),
        (
            0,
            1,
            format!("{} · {}", tr(lang, "界面语言", "Language"), lang.label()),
            lang.is_en(),
        ),
        (
            1,
            0,
            if ctx.eco_mode {
                tr(lang, "飞行省电模式 · 开", "Eco / Flight · On").to_string()
            } else {
                tr(lang, "飞行省电模式 · 关", "Eco / Flight · Off").to_string()
            },
            ctx.eco_mode,
        ),
        (
            1,
            1,
            if ctx.auto_wifi_off {
                tr(lang, "阅读自动关 Wi-Fi · 开", "Auto Wi-Fi Off · On").to_string()
            } else {
                tr(lang, "阅读自动关 Wi-Fi · 关", "Auto Wi-Fi Off · Off").to_string()
            },
            ctx.auto_wifi_off,
        ),
        (
            2,
            0,
            if ctx.pagepress_locked {
                tr(lang, "压感防误触锁定 · 开", "PagePress Lock · On").to_string()
            } else {
                tr(lang, "压感防误触锁定 · 关", "PagePress Lock · Off").to_string()
            },
            ctx.pagepress_locked,
        ),
        (
            2,
            1,
            format!(
                "{} · {}",
                tr(lang, "压感灵敏度", "PagePress"),
                ctx.pagepress_sensitivity.label_for(lang)
            ),
            false,
        ),
        (
            3,
            0,
            format!(
                "{} · {}",
                tr(lang, "震动反馈", "Haptics"),
                ctx.haptic_strength.label_for(lang)
            ),
            ctx.haptic_strength.is_enabled(),
        ),
        (
            4,
            0,
            match lang {
                UiLang::Zh => format!("清理缓存（{}）", format_bytes(ctx.cache_bytes)),
                UiLang::En => format!("Clear Cache ({})", format_bytes(ctx.cache_bytes)),
            },
            false,
        ),
        (
            4,
            1,
            tr(lang, "安全重启 Kindle", "Safe Reboot Kindle").to_string(),
            ctx.confirm_reboot,
        ),
        (
            5,
            0,
            format!(
                "{} · {}",
                tr(lang, "休眠画面", "Standby"),
                ctx.standby_mode_label
            ),
            false,
        ),
    ];

    for (row, col, label, active) in items {
        let r = systools_cell_rect(row, col);
        draw_pill_btn(&mut canvas, r.0, r.1, r.2, r.3, &label, active, 24.0, font);
    }

    // Timezone stepper cell (row 3, col 1): left half −30m, right half +30m.
    let tz_r = systools_cell_rect(3, 1);
    canvas.draw_rect_outline(tz_r.0, tz_r.1, tz_r.2, tz_r.3, 1, 0x77);
    draw_text_left(
        &mut canvas,
        "−",
        (tz_r.0 + 30) as f32,
        (tz_r.1 + tz_r.3 / 2 + 10) as f32,
        32.0,
        0x22,
        1.15,
        font,
    );
    draw_text_centered(
        &mut canvas,
        &format!("{} · {tz_str}", tr(lang, "时区", "TZ")),
        tz_r.0 as f32 + tz_r.2 as f32 / 2.0,
        (tz_r.1 + tz_r.3 / 2 + 8) as f32,
        24.0,
        0x11,
        1.18,
        font,
    );
    draw_text_right(
        &mut canvas,
        "+",
        (tz_r.0 + tz_r.2 - 30) as f32,
        (tz_r.1 + tz_r.3 / 2 + 10) as f32,
        32.0,
        0x22,
        1.15,
        font,
    );

    if ctx.confirm_reboot {
        let gap = 24usize;
        let btn_w = 240usize;
        let total = btn_w * 2 + gap;
        let sx = (SCREEN_WIDTH - total) / 2;
        draw_text_centered(
            &mut canvas,
            tr(
                lang,
                "确认要安全重启 Kindle 吗？",
                "Reboot Kindle safely now?",
            ),
            SCREEN_WIDTH as f32 / 2.0,
            (SYSTOOLS_CONFIRM_Y - 22) as f32,
            24.0,
            0x00,
            1.18,
            font,
        );
        draw_pill_btn(
            &mut canvas,
            sx,
            SYSTOOLS_CONFIRM_Y,
            btn_w,
            72,
            tr(lang, "取消", "Cancel"),
            false,
            24.0,
            font,
        );
        draw_pill_btn(
            &mut canvas,
            sx + btn_w + gap,
            SYSTOOLS_CONFIRM_Y,
            btn_w,
            72,
            tr(lang, "确认重启", "Reboot"),
            true,
            24.0,
            font,
        );
    }

    let footer_y = TRANSFER_FOOTER_Y;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    let hint = ctx.status_msg.unwrap_or(tr(
        lang,
        "修改将即时生效并自动保存至 folio/state.json",
        "Changes take effect immediately and persist",
    ));
    draw_text_left(
        &mut canvas,
        &truncate_to_width(hint, font, 22.0, inner_w as f32 - 220.0),
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x55,
        1.08,
        font,
    );
    draw_footer_nav_buttons_lang(&mut canvas, 1, tr(lang, "返回", "Back"), lang, font);

    canvas.quantize_16_levels();
    canvas
}

// ---------------------------------------------------------------------------
// Image Lightbox (`View::ImageZoom`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageZoomAction {
    Rotate,
    Close,
}

pub fn image_zoom_footer_at(x: usize, y: usize) -> Option<ImageZoomAction> {
    if y < TRANSFER_FOOTER_Y {
        return Some(ImageZoomAction::Close);
    }
    let btn_y = TRANSFER_FOOTER_Y + 18;
    let btn_h = 56usize;
    if !(btn_y..btn_y + btn_h).contains(&y) {
        return None;
    }
    let right_edge = SCREEN_WIDTH - HOME_MARGIN_X;
    let close_w = 180usize;
    let rot_w = 180usize;
    let close_x = right_edge - close_w;
    let rot_x = close_x - 16 - rot_w;
    if (close_x..=right_edge).contains(&x) {
        Some(ImageZoomAction::Close)
    } else if (rot_x..rot_x + rot_w).contains(&x) {
        Some(ImageZoomAction::Rotate)
    } else {
        None
    }
}

pub fn render_image_zoom(
    source: &crate::book::ImageSource,
    is_jpeg: bool,
    caption: Option<&str>,
    rotated: bool,
    lang: UiLang,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_edge = SCREEN_WIDTH - margin_x;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let area_top = 42usize;
    let area_h = TRANSFER_FOOTER_Y.saturating_sub(area_top + 68);
    let (fit_w, fit_h) = if rotated {
        (area_h, SCREEN_WIDTH - 48)
    } else {
        (SCREEN_WIDTH - 48, area_h)
    };

    if let Ok(bytes) = source.load_bytes()
        && let Ok((sw, sh, gray)) = crate::canvas::decode_image_to_gray(&bytes, is_jpeg)
    {
        let (dw, dh, mut fitted) = crate::canvas::scale_fit_gray(&gray, sw, sh, fit_w, fit_h);
        if dw > 0 && dh > 0 {
            crate::canvas::stretch_contrast(&mut fitted, 0.01, 0.99);
            crate::canvas::dither_atkinson_levels(&mut fitted, dw, dh, 16);
            if rotated {
                let mut img = GrayCanvas::from_gray_pixels(dw, dh, fitted);
                img = img.rotate_90_cw();
                let ix = (SCREEN_WIDTH.saturating_sub(img.width())) / 2;
                let iy = area_top + (area_h.saturating_sub(img.height())) / 2;
                canvas.blit_gray(ix, iy, img.width(), img.height(), img.as_slice());
            } else {
                let ix = (SCREEN_WIDTH.saturating_sub(dw)) / 2;
                let iy = area_top + (area_h.saturating_sub(dh)) / 2;
                canvas.blit_gray(ix, iy, dw, dh, &fitted);
            }
        }
    } else {
        draw_text_centered(
            &mut canvas,
            tr(lang, "无法加载原图", "Failed to load image"),
            SCREEN_WIDTH as f32 / 2.0,
            (area_top + area_h / 2) as f32,
            28.0,
            0x66,
            1.1,
            font,
        );
    }

    if let Some(cap) = caption.filter(|s| !s.trim().is_empty()) {
        let fit = truncate_to_width(cap, font, 22.0, inner_w as f32);
        draw_text_centered(
            &mut canvas,
            &fit,
            SCREEN_WIDTH as f32 / 2.0,
            (TRANSFER_FOOTER_Y - 24) as f32,
            22.0,
            0x44,
            1.08,
            font,
        );
    }

    let footer_y = TRANSFER_FOOTER_Y;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    draw_text_left(
        &mut canvas,
        tr(lang, "轻触图片关闭", "Tap image to close"),
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x66,
        1.05,
        font,
    );
    let close_w = 180usize;
    let rot_w = 180usize;
    let close_x = right_edge - close_w;
    let rot_x = close_x - 16 - rot_w;
    draw_pill_btn(
        &mut canvas,
        rot_x,
        footer_y + 18,
        rot_w,
        56,
        tr(lang, "旋转", "Rotate"),
        rotated,
        23.0,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        close_x,
        footer_y + 18,
        close_w,
        56,
        tr(lang, "关闭", "Close"),
        true,
        23.0,
        font,
    );

    canvas.quantize_16_levels();
    canvas
}

// ---------------------------------------------------------------------------
// Library Search (`View::ShelfSearch`)
// ---------------------------------------------------------------------------

pub struct ShelfSearchRow<'a> {
    pub title: &'a str,
    pub author: Option<&'a str>,
    pub format: &'a str,
    pub folder: Option<&'a str>,
}

pub fn shelf_search_result_at(x: usize, y: usize, total: usize) -> Option<usize> {
    if !(HOME_MARGIN_X..SCREEN_WIDTH - HOME_MARGIN_X).contains(&x) || total == 0 {
        return None;
    }
    let start_y = 264usize;
    let row_h = 112usize;
    let max_rows = 5usize;
    if !(start_y..start_y + max_rows * row_h).contains(&y) {
        return None;
    }
    let slot = (y - start_y) / row_h;
    (slot < total).then_some(slot)
}

pub fn render_shelf_search(
    query: &str,
    rows: &[ShelfSearchRow<'_>],
    selected: usize,
    lang: UiLang,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_edge = SCREEN_WIDTH - margin_x;
    let inner_w = SCREEN_WIDTH - margin_x * 2;

    draw_text_left(
        &mut canvas,
        tr(lang, "书架搜索", "Search Library"),
        margin_x as f32,
        122.0,
        44.0,
        0x00,
        1.2,
        font,
    );
    canvas.draw_hline(margin_x, 148, inner_w, 2, 0x11);

    // Query bar + Clear button.
    let clear_w = 116usize;
    let clear_x = right_edge - clear_w;
    let box_w = clear_x.saturating_sub(margin_x + 12);
    canvas.fill_rect(margin_x, SEARCH_QUERY_Y, box_w, SEARCH_QUERY_H, 0xF6);
    canvas.draw_rect_outline(margin_x, SEARCH_QUERY_Y, box_w, SEARCH_QUERY_H, 2, 0x22);
    let q_disp = if query.is_empty() {
        tr(
            lang,
            "输入书名 / 作者 / 文件夹…",
            "Title, author, or folder…",
        )
    } else {
        query
    };
    draw_text_left(
        &mut canvas,
        &truncate_to_width(q_disp, font, 28.0, box_w as f32 - 28.0),
        (margin_x + 16) as f32,
        (SEARCH_QUERY_Y + 43) as f32,
        28.0,
        if query.is_empty() { 0x77 } else { 0x00 },
        if query.is_empty() { 1.05 } else { 1.2 },
        font,
    );
    draw_pill_btn(
        &mut canvas,
        clear_x,
        SEARCH_QUERY_Y,
        clear_w,
        SEARCH_QUERY_H,
        tr(lang, "清空", "Clear"),
        false,
        22.0,
        font,
    );
    canvas.draw_hline(margin_x, 252, inner_w, 1, 0xDD);

    let start_y = 264usize;
    let row_h = 112usize;
    let max_rows = 5usize;
    if rows.is_empty() {
        draw_text_centered(
            &mut canvas,
            tr(lang, "未找到匹配书籍", "No matching books"),
            SCREEN_WIDTH as f32 / 2.0,
            520.0,
            28.0,
            0x77,
            1.1,
            font,
        );
    } else {
        let safe_sel = selected.min(rows.len() - 1);
        let mut ry = start_y;
        for (idx, row) in rows.iter().enumerate().take(max_rows) {
            if idx == safe_sel {
                canvas.fill_rect(margin_x, ry + 6, inner_w, row_h - 14, 0xF3);
                canvas.fill_rect(margin_x, ry + 18, 6, row_h - 38, 0x00);
            }
            let title = truncate_to_width(row.title, font, 28.0, inner_w as f32 - 44.0);
            draw_text_left(
                &mut canvas,
                &title,
                (margin_x + 22) as f32,
                (ry + 46) as f32,
                28.0,
                0x11,
                1.2,
                font,
            );
            let mut meta = row.format.to_string();
            if let Some(f) = row.folder {
                meta = format!("{meta} · {f}");
            }
            if let Some(a) = row.author {
                meta = format!("{meta} · {a}");
            }
            draw_text_left(
                &mut canvas,
                &truncate_to_width(&meta, font, 21.0, inner_w as f32 - 44.0),
                (margin_x + 22) as f32,
                (ry + 86) as f32,
                21.0,
                0x66,
                1.05,
                font,
            );
            ry += row_h;
            canvas.draw_hline(margin_x, ry - 4, inner_w, 1, 0xE2);
        }
    }

    canvas.draw_hline(margin_x, SEARCH_KEYPAD_Y - 14, inner_w, 1, 0xBB);
    let krows = search_keyboard_rows();
    for (r, keys) in krows.iter().enumerate() {
        for (c, &key) in keys.iter().enumerate() {
            let (kx, ky, kw, kh) = search_key_rect(r, c, keys.len());
            let (label, active) = match key {
                SearchKey::Char(ch) => (ch.to_ascii_uppercase().to_string(), false),
                SearchKey::Space => (tr(lang, "空格", "Space").to_string(), false),
                SearchKey::Backspace => (tr(lang, "退格", "Del").to_string(), false),
                SearchKey::Search => (tr(lang, "开", "Open").to_string(), true),
            };
            draw_pill_btn(&mut canvas, kx, ky, kw, kh, &label, active, 24.0, font);
        }
    }

    let footer_y = TRANSFER_FOOTER_Y;
    canvas.draw_hline(margin_x, footer_y, inner_w, 1, 0xBB);
    let summary = match lang {
        UiLang::Zh => format!("共 {} 本匹配", rows.len()),
        UiLang::En => format!("{} matches", rows.len()),
    };
    draw_text_left(
        &mut canvas,
        &summary,
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x55,
        1.08,
        font,
    );
    draw_footer_nav_buttons_lang(&mut canvas, 1, tr(lang, "返回书架", "Back"), lang, font);

    canvas.quantize_16_levels();
    canvas
}
