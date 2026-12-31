//! Minimalist E-Ink UI views: Home shelf (with dithered cover thumbnail), Table of Contents,
//! and Reader quick menu overlay.
//!
//! Pure white background, hairline black rules, generous whitespace — no shadows or gradients.

use crate::book::Book;
use crate::canvas::{GrayCanvas, SCREEN_HEIGHT, SCREEN_WIDTH};
use crate::font::FontFace;
use crate::hal::DeviceStatus;
use crate::layout::{draw_text_left, draw_text_right, measure_text_width, truncate_to_width};
use crate::storage::{Bookmark, Highlight, TapZoneMode};
use crate::transfer::{ReceivedFile, draw_qr_code, format_bytes};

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
pub const HOME_HIGHLIGHTS_CHIP_X: usize = HOME_MARGIN_X + 144;
pub const HOME_SORT_X: usize = 510;
pub const HOME_SORT_W: usize = 216;

pub fn home_sort_x(total_pages: usize) -> usize {
    if total_pages > 1 {
        HOME_SORT_X
    } else {
        SCREEN_WIDTH - HOME_MARGIN_X - HOME_SORT_W
    }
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
    if !(FOOTER_BTN_Y..FOOTER_BTN_Y + FOOTER_BTN_H).contains(&y) {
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
pub const TOC_JUMP_BTN_X: usize = 196;
pub const TOC_JUMP_BTN_W: usize = 116;
pub const TOC_JUMP_BTN_Y: usize = 84;
pub const TOC_JUMP_BTN_H: usize = 52;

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

pub const SELECT_DICT_BTN_W: usize = 136;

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
    font: &mut FontFace,
) {
    draw_text_left(
        canvas,
        "前光",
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
        "关闭".to_string()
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
            "自动亮度 · 开"
        } else {
            "自动亮度 · 关"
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

    pub fn label(self) -> &'static str {
        match self {
            Self::Typography => "排版",
            Self::Display => "显示",
            Self::Controls => "交互",
            Self::System => "系统",
            Self::Stats => "统计",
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
    ToggleWifi,
    ToggleAutoWifiOff,
    ToggleInvert,
    ToggleLandscape,
    CycleFullRefresh,
    CycleWaveform,
    CyclePageTurnAnim,
    SetTapZone(TapZoneMode),
    ToggleLeftHanded,
    ToggleEdgeBrightness,
    ToggleHaptic,
    CycleFooterMode,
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
                    if (220..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleLandscape)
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
                        MenuHit::Action(MenuAction::CycleStandbyMode)
                    } else if (right_col_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::OpenStandby)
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
                    if (left_x..left_x + half_w).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleWifi)
                    } else if (right_col_x..=right_edge).contains(&x) {
                        MenuHit::Action(MenuAction::ToggleAutoWifiOff)
                    } else {
                        MenuHit::None
                    }
                }
                3 => {
                    if (left_x..left_x + half_w).contains(&x) {
                        MenuHit::Action(MenuAction::CycleStandbyMode)
                    } else if (right_col_x..=right_edge).contains(&x) {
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

    pub fn label(self) -> &'static str {
        match self {
            Self::Books => "书籍",
            Self::Fonts => "字体",
            Self::Wallpapers => "壁纸",
            Self::Dicts => "词典",
            Self::Logs => "日志",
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
}

impl ShelfAction {
    fn buttons(self) -> &'static [(ShelfButton, &'static str)] {
        use ShelfButton::*;
        match self {
            Self::Choose => &[(Cancel, "取消"), (Reset, "重置进度"), (Delete, "删除书籍")],
            Self::Reset => &[(Cancel, "取消"), (Confirm, "确认重置")],
            Self::Delete => &[(Cancel, "取消"), (Confirm, "确认删除")],
            Self::Failed(_) => &[(Cancel, "返回")],
        }
    }
}

fn action_x(button: ShelfButton) -> usize {
    // Keep confirmation away from both first-tap targets.
    let index = match button {
        ShelfButton::Cancel => 0,
        ShelfButton::Confirm => 1,
        ShelfButton::Reset => 2,
        ShelfButton::Delete => 3,
    };
    HOME_MARGIN_X + index * (ACTION_W + 28)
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
}

pub struct HomeContext<'a> {
    pub recent_title: &'a str,
    pub recent_chapter: &'a str,
    pub recent_pct: u8,
    pub cover_thumb: Option<&'a (usize, usize, Vec<u8>)>,
    pub shelf_rows: &'a [HomeShelfRow],
    pub sort_label: &'static str,
    pub action: Option<ShelfAction>,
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

fn draw_footer_nav_buttons(
    canvas: &mut GrayCanvas,
    total_pages: usize,
    back_label: &str,
    font: &mut FontFace,
) {
    if total_pages > 1 {
        let (px, pw) = footer_prev_rect();
        canvas.draw_rect_outline(px, FOOTER_BTN_Y, pw, FOOTER_BTN_H, 1, 0x88);
        draw_text_centered(
            canvas,
            "‹ 上页",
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
            "下页 ›",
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
    draw_text_left(
        &mut canvas,
        "Folio · 素笺",
        margin_x as f32,
        128.0,
        52.0,
        0x00,
        1.2,
        font,
    );
    let mode_text = if ctx.inverted { "反色" } else { "日间" };
    let bat_part = match ctx.device_status.battery_pct {
        Some(pct) => format!(
            " · {}{}%",
            if ctx.device_status.charging {
                "充电 "
            } else {
                ""
            },
            pct
        ),
        None => String::new(),
    };
    let fl_part = match ctx.device_status.frontlight_pct {
        Some(pct) if pct > 0 => format!(" · 光 {pct}%"),
        _ => String::new(),
    };
    let header_meta = format!(
        "{:02}:{:02} · {} · {}{}{}",
        ctx.clock_hm.0, ctx.clock_hm.1, ctx.font_label, mode_text, bat_part, fl_part
    );
    let meta_truncated = truncate_to_width(&header_meta, font, 22.0, 420.0);
    draw_text_right(
        &mut canvas,
        &meta_truncated,
        HOME_QUIT_BTN_X as f32 - 20.0,
        122.0,
        22.0,
        0x66,
        1.05,
        font,
    );
    draw_pill_btn(
        &mut canvas,
        HOME_QUIT_BTN_X,
        HOME_QUIT_BTN_Y,
        HOME_QUIT_BTN_W,
        HOME_QUIT_BTN_H,
        "退出原厂",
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
        "最近阅读",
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
        "继续阅读 ›",
        right_x - 36.0,
        (bar_y + 9) as f32,
        22.0,
        0x11,
        1.15,
        font,
    );
    let _ = cont_x;

    // Local shelf list (header with sort pill + pagination controls).
    let shelf_top = HOME_SHELF_TOP;
    draw_text_left(
        &mut canvas,
        "本地书架",
        margin_x as f32,
        shelf_top as f32,
        26.0,
        0x66,
        1.05,
        font,
    );
    let notes_total = ctx.highlight_count + ctx.bookmark_count;
    if notes_total > 0 {
        draw_text_left(
            &mut canvas,
            &format!("· {} 条摘录/书签", notes_total),
            HOME_HIGHLIGHTS_CHIP_X as f32,
            shelf_top as f32,
            22.0,
            0x44,
            1.1,
            font,
        );
    }
    let sort_x = home_sort_x(ctx.shelf_total_pages);
    canvas.draw_rect_outline(sort_x, shelf_top - 37, HOME_SORT_W, 51, 1, 0x88);
    draw_text_centered(
        &mut canvas,
        &format!("排序 · {}", ctx.sort_label),
        (sort_x + HOME_SORT_W / 2) as f32,
        shelf_top as f32 - 2.0,
        23.0,
        0x22,
        1.12,
        font,
    );
    if ctx.shelf_total_pages > 1 {
        let pager = format!(
            "‹ 上页   {}/{}   下页 ›",
            ctx.shelf_page + 1,
            ctx.shelf_total_pages
        );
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
        let pct_label = row
            .progress_pct
            .map(|p| format!("{p}%"))
            .unwrap_or_else(|| "未读".to_string());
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
                "管理",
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

    if ctx.shelf_rows.len() <= 1 {
        draw_text_left(
            &mut canvas,
            "将 EPUB / PDF / CBZ / FB2 / MOBI / AZW3 / TXT / MD 拷入 folio/books/",
            margin_x as f32,
            (row_y + 58) as f32,
            23.0,
            0x77,
            1.05,
            font,
        );
    }

    if let Some(action) = ctx.action {
        let message = match action {
            ShelfAction::Choose => "",
            ShelfAction::Reset => "将从头开始阅读，保留书摘",
            ShelfAction::Delete => "永久删除文件，保留书摘",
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
        for &(button, label) in action.buttons() {
            let x = action_x(button);
            canvas.draw_rect_outline(x, ACTION_Y, ACTION_W, ACTION_H, 2, 0x44);
            draw_text_centered(
                &mut canvas,
                label,
                (x + ACTION_W / 2) as f32,
                (ACTION_Y + 50) as f32,
                26.0,
                0x11,
                1.15,
                font,
            );
        }
    }

    // Stats hint + touch-first 4-button bottom dock.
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
        format!("书摘 · {}", ctx.highlight_count + ctx.bookmark_count)
    } else {
        "书摘书签".to_string()
    };
    let dock_labels = [
        "无线传书",
        notes_label.as_str(),
        "文件管理",
        "休眠看板",
        "安卓系统",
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

pub fn render_toc(
    book: &Book,
    current_chapter: usize,
    selected: usize,
    progress_pct: u8,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;

    draw_text_left(
        &mut canvas,
        "目录",
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    canvas.draw_rect_outline(
        TOC_JUMP_BTN_X,
        TOC_JUMP_BTN_Y,
        TOC_JUMP_BTN_W,
        TOC_JUMP_BTN_H,
        1,
        0x88,
    );
    draw_text_centered(
        &mut canvas,
        "跳章",
        (TOC_JUMP_BTN_X + TOC_JUMP_BTN_W / 2) as f32,
        (TOC_JUMP_BTN_Y + 35) as f32,
        24.0,
        0x22,
        1.15,
        font,
    );
    let bk = truncate_to_width(&book.title, font, 26.0, inner_w as f32 * 0.56);
    draw_text_right(&mut canvas, &bk, right_x, 120.0, 26.0, 0x66, 1.05, font);
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    let max_rows = TOC_MAX_ROWS;
    let page_start = (selected / max_rows) * max_rows;
    let mut row_y = TOC_ROW_Y;
    let row_h = TOC_ROW_H;
    let has_nested = book.chapters.iter().any(|c| c.toc_level > 0);

    for (idx, chapter) in book
        .chapters
        .iter()
        .enumerate()
        .skip(page_start)
        .take(max_rows)
    {
        let is_selected = idx == selected;
        let is_current = idx == current_chapter;
        if is_selected {
            canvas.fill_rect(margin_x, row_y + 18, 6, row_h - 36, 0x00);
        }
        let nested_indent = if chapter.toc_level > 0 { 36 } else { 0 };
        let font_size = if chapter.toc_level > 0 { 30.0 } else { 34.0 };
        let label = truncate_to_width(
            &chapter.title,
            font,
            font_size,
            inner_w as f32 - 140.0 - nested_indent as f32,
        );
        let gamma = if is_current || (has_nested && chapter.toc_level == 0) {
            1.28
        } else {
            1.15
        };
        draw_text_left(
            &mut canvas,
            &label,
            (margin_x + if is_selected { 28 } else { 12 } + nested_indent) as f32,
            (row_y + 60) as f32,
            font_size,
            if is_selected || is_current {
                0x00
            } else {
                0x44
            },
            gamma,
            font,
        );
        if is_current {
            draw_text_right(
                &mut canvas,
                "当前",
                right_x - 8.0,
                (row_y + 56) as f32,
                22.0,
                0x33,
                1.05,
                font,
            );
        }
        row_y += row_h;
        canvas.draw_hline(margin_x, row_y, inner_w, 1, 0xE2);
    }

    // Progress quick-jump scrubber pills.
    draw_text_left(
        &mut canvas,
        "快速跳转",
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
    let total_toc_pages = book.chapters.len().max(1).div_ceil(max_rows);
    let cur_toc_page = (selected / max_rows) + 1;
    let footer_left = if total_toc_pages > 1 {
        format!(
            "共 {} 章 · 当前 {}% · 第 {}/{} 页",
            book.chapters.len(),
            progress_pct,
            cur_toc_page,
            total_toc_pages
        )
    } else {
        format!("共 {} 章 · 当前 {}%", book.chapters.len(), progress_pct)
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
    draw_footer_nav_buttons(&mut canvas, total_toc_pages, "返回阅读", font);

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

pub fn render_font_picker(
    rows: &[FontPickerRow<'_>],
    current_label: &str,
    selected: usize,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;

    draw_text_left(
        &mut canvas,
        "选择字体",
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    let cur_info = truncate_to_width(
        &format!("当前 · {current_label}"),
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
            "未找到可用字体，请将 .ttf 放入 folio/fonts/",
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
                    "当前使用",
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
                    "点按选用",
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
    let footer_left = if total_pages > 1 {
        format!(
            "共 {} 款字体 · 第 {}/{} 页",
            rows.len(),
            cur_page,
            total_pages
        )
    } else {
        format!("共 {} 款字体 · 点按即切", rows.len())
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
    draw_footer_nav_buttons(&mut canvas, total_pages, "返回菜单", font);

    canvas.quantize_16_levels();
    canvas
}

pub fn render_toc_jump(book: &Book, digits: &str, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        "跳转章节",
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    draw_text_right(
        &mut canvas,
        &format!("共 {} 章", book.chapters.len()),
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
        "输入章节序号"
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
        Ok(0) => "请输入 1 到总章数之间的编号".to_string(),
        Ok(_) => format!("超出范围（1 – {}）", book.chapters.len()),
        Err(_) => "点按下方数字键直达指定章节".to_string(),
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
        ["退格", "0", "跳转"],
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
        "输入章号后轻触「前往」跳转",
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x66,
        1.05,
        font,
    );
    draw_footer_nav_buttons(&mut canvas, 1, "返回目录", font);
    let _ = right_x;

    canvas.quantize_16_levels();
    canvas
}

pub fn render_dictionary(ctx: &DictContext<'_>, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        "离线词典",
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
        .unwrap_or("未选词");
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
            "尚未安装 StarDict 离线词典",
            center_x,
            (body_rule_y + 150) as f32,
            32.0,
            0x44,
            1.15,
            font,
        );
        draw_text_centered(
            &mut canvas,
            "可在无线伴侣「文件」页上传 .ifo / .idx(.gz) / .dict(.dz) 至 folio/dicts/",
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
            &format!("未找到「{active_word}」的释义"),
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
        "点选词条或用翻页键切换查询",
        margin_x as f32,
        (footer_y + 54) as f32,
        22.0,
        0x66,
        1.05,
        font,
    );
    draw_footer_nav_buttons(&mut canvas, 1, "返回阅读", font);
    let _ = right_x;

    canvas.quantize_16_levels();
    canvas
}

pub fn render_selection(
    canvas: &mut GrayCanvas,
    page: &crate::layout::Page,
    selected: usize,
    margin: usize,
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
    canvas.fill_rect(0, select_y, cw, ch.saturating_sub(select_y), 0xFF);
    let label = if region.is_some() {
        format!("选段 {} / {}", selected + 1, page.paragraphs.len())
    } else {
        "此页没有可摘录的段落".to_string()
    };
    draw_text_centered(
        canvas,
        &label,
        (cw / 2) as f32,
        (select_y + 61) as f32,
        25.0,
        0x22,
        1.15,
        font,
    );
    let cancel_x = HOME_MARGIN_X;
    let dict_x = HOME_MARGIN_X + SELECT_DICT_BTN_W + 14;
    let save_x = cw.saturating_sub(HOME_MARGIN_X + SELECT_BUTTON_W);
    for (x, w, text, active) in [
        (cancel_x, SELECT_DICT_BTN_W, "取消", false),
        (dict_x, SELECT_DICT_BTN_W, "查词", false),
        (save_x, SELECT_BUTTON_W, "保存整段", true),
    ] {
        if text != "取消" && region.is_none() {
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
            26.0,
            if active { 0xFF } else { 0x11 },
            1.15,
            font,
        );
    }
    canvas.quantize_16_levels();
}

pub struct MenuOverlay<'a> {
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
    pub full_refresh_every: usize,
    pub partial_waveform_label: &'static str,
    pub page_turn_anim_label: &'static str,
    pub tap_zone_mode: TapZoneMode,
    pub left_handed: bool,
    pub edge_brightness: bool,
    pub auto_crop_margins: bool,
    pub haptic_enabled: bool,
    pub footer_mode_label: &'static str,
    pub standby_mode_label: &'a str,
    pub auto_frontlight: bool,
    pub idle_standby_secs: u64,
    pub auto_wifi_off: bool,
    pub wifi_enabled: Option<bool>,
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
    let pad = MENU_PAD_X;
    let right_x = (SCREEN_WIDTH - pad) as f32;
    let inner_w = SCREEN_WIDTH - pad * 2;

    // --- 1. Top Quick-Action Bar (y = 0..180) ---
    canvas.fill_rect(0, 0, SCREEN_WIDTH, MENU_TOP_H, 0xFF);
    draw_pill_btn(canvas, pad, 20, 150, 56, "‹ 书架", false, 23.0, font);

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
        Some(pct) if pct > 0 => format!(" · 光 {pct}%"),
        _ => String::new(),
    };
    let status = format!(
        "{:02}:{:02}{}{}",
        menu.clock_hm.0, menu.clock_hm.1, bat_txt, fl_txt
    );
    draw_text_right(canvas, &status, right_x, 56.0, 22.0, 0x44, 1.1, font);

    let third_label = if menu.is_bookmarked {
        "已加书签"
    } else {
        "折角书签"
    };
    let fourth_label = if menu.can_jump_back {
        "‹ 跳回".to_string()
    } else if menu.highlight_count + menu.bookmark_count > 0 {
        format!("书摘 {}", menu.highlight_count + menu.bookmark_count)
    } else {
        "书摘书签".to_string()
    };
    let top_btns: [(&str, bool); 5] = [
        ("目录", false),
        ("摘录 / 查词", false),
        (third_label, menu.is_bookmarked),
        (fourth_label.as_str(), false),
        ("全刷清残影", false),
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
    draw_pill_btn(canvas, pad, 920, 140, 56, "‹ 上章", false, 22.0, font);
    draw_pill_btn(
        canvas,
        SCREEN_WIDTH - pad - 140,
        920,
        140,
        56,
        "下章 ›",
        false,
        22.0,
        font,
    );
    let ch_num = menu.chapter_index + 1;
    let ch_total = menu.chapter_count.max(1);
    let prog_label = format!("第 {ch_num}/{ch_total} 章 · 全书 {}%", menu.progress_pct);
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

    // 4 category tabs.
    for (i, t) in MenuTab::ALL.into_iter().enumerate() {
        let (tx, tw) = menu_tab_rect(i);
        draw_pill_btn(
            canvas,
            tx,
            MENU_TAB_Y,
            tw,
            MENU_TAB_H,
            t.label(),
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
                "字号",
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
                &format!("预设 · {}", menu.preset_label),
                false,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y0 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 1: Line spacing + Margin
            let y1 = menu_row_y(1);
            draw_text_left(
                canvas,
                "行距",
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
                &format!("边距 · {}", menu.page_margin),
                false,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y1 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 2: Font selector
            let y2 = menu_row_y(2);
            draw_text_left(
                canvas,
                "字体",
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
                "选择字体 ›",
                false,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y2 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 3: Ink weight / gamma
            let y3 = menu_row_y(3);
            draw_text_left(
                canvas,
                "墨色加墨",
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
                    "裁白边 · 开"
                } else {
                    "裁白边 · 关"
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
                font,
            );

            // Row 1: Day/Night segmented toggle
            let y1 = menu_row_y(1);
            draw_text_left(
                canvas,
                "显示模式",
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
                "日间白底",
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
                "夜间反色",
                menu.inverted,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y1 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 2: Orientation segmented toggle
            let y2 = menu_row_y(2);
            draw_text_left(
                canvas,
                "屏幕方向",
                left_x as f32,
                (y2 + 50) as f32,
                24.0,
                0x33,
                1.15,
                font,
            );
            draw_pill_btn(
                canvas,
                220,
                y2 + 13,
                seg_w,
                58,
                "竖屏阅读",
                !menu.landscape,
                23.0,
                font,
            );
            draw_pill_btn(
                canvas,
                220 + seg_w + 16,
                y2 + 13,
                seg_w,
                58,
                "横屏 90°",
                menu.landscape,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y2 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 3: Full refresh + waveform + page-turn animation
            let y3 = menu_row_y(3);
            let btn_w = 310usize;
            let gap = 15usize;
            let refresh_lbl = if menu.full_refresh_every == 0 {
                "全刷 · 关闭".to_string()
            } else {
                format!("全刷 · 每 {} 页", menu.full_refresh_every)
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
                &format!("波形 · {}", menu.partial_waveform_label),
                false,
                22.0,
                font,
            );
            let (anim_text, anim_on) = match menu.page_turn_anim_label {
                "关闭" => ("动画 · 已关", false),
                "折角微翻" => ("动画 · 折角", true),
                "纸页拂过" => ("动画 · 滑动", true),
                other => (other, true),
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
                "点击翻页",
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
                    mode.label(),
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
                    "左手模式 · 开"
                } else {
                    "左手模式 · 关"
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
                    "左边缘滑动调光 · 开"
                } else {
                    "左边缘滑动调光 · 关"
                },
                menu.edge_brightness,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y1 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 2: Footer mode + Haptic
            let y2 = menu_row_y(2);
            draw_pill_btn(
                canvas,
                left_x,
                y2 + 13,
                half_w,
                58,
                &format!("页脚 · {}", menu.footer_mode_label),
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
                if menu.haptic_enabled {
                    "压感震动 · 开"
                } else {
                    "压感震动 · 关"
                },
                menu.haptic_enabled,
                23.0,
                font,
            );
            canvas.draw_hline(pad, y2 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 3: Standby mode + Sleep now
            let y3 = menu_row_y(3);
            draw_pill_btn(
                canvas,
                left_x,
                y3 + 13,
                half_w,
                58,
                &format!("休眠 · {}", menu.standby_mode_label),
                false,
                23.0,
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y3 + 13,
                half_w,
                58,
                "立即深度休眠",
                true,
                23.0,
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
                font,
            );

            // Row 1: Auto-sleep timeout segmented selector
            let y1 = menu_row_y(1);
            draw_text_left(
                canvas,
                "自动休眠",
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
                (300, "5分"),
                (600, "10分"),
                (900, "15分"),
                (1800, "30分"),
                (0, "永不"),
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

            // Row 2: Wi-Fi toggle + Auto Wi-Fi off while reading
            let y2 = menu_row_y(2);
            let wifi_lbl = match menu.wifi_enabled {
                Some(true) => "Wi-Fi · 已开",
                Some(false) => "Wi-Fi · 已关",
                None => "Wi-Fi · 未知",
            };
            draw_pill_btn(
                canvas,
                left_x,
                y2 + 13,
                half_w,
                58,
                wifi_lbl,
                menu.wifi_enabled == Some(true),
                23.0,
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y2 + 13,
                half_w,
                58,
                if menu.auto_wifi_off {
                    "阅读自动关 Wi-Fi · 开"
                } else {
                    "阅读自动关 Wi-Fi · 关"
                },
                menu.auto_wifi_off,
                22.0,
                font,
            );
            canvas.draw_hline(pad, y2 + MENU_ROW_H, inner_w, 1, 0xE6);

            // Row 3: Standby screen style + Deep sleep now
            let y3 = menu_row_y(3);
            draw_pill_btn(
                canvas,
                left_x,
                y3 + 13,
                half_w,
                58,
                &format!("休眠画面 · {}", menu.standby_mode_label),
                false,
                23.0,
                font,
            );
            draw_pill_btn(
                canvas,
                right_col_x,
                y3 + 13,
                half_w,
                58,
                "立即深度休眠",
                true,
                23.0,
                font,
            );
        }
        MenuTab::Stats => {
            let card_w = half_w;
            let card_h = 110usize;
            let cards = [
                (
                    "今日阅读",
                    format!("{} 分钟", menu.today_mins),
                    format!("已翻 {} 页", menu.today_pages),
                ),
                (
                    "连续坚持",
                    format!(
                        "{} 天",
                        menu.streak_days
                            .max(if menu.total_pages > 0 { 1 } else { 0 })
                    ),
                    format!("累计已读 {} 页", menu.total_pages),
                ),
                (
                    "阅读节奏",
                    menu.pages_per_hour
                        .map(|p| format!("{p} 页/时"))
                        .unwrap_or_else(|| "统计中".to_string()),
                    format!("本章约剩 {} 分钟", menu.chapter_rem_mins),
                ),
                (
                    "全书进度",
                    format!("{}%", menu.progress_pct),
                    format!(
                        "摘录 {} · 书签 {}",
                        menu.highlight_count, menu.bookmark_count
                    ),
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
                "无线伴侣",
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
                &format!("书摘书签({})", menu.highlight_count + menu.bookmark_count),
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
                "切换安卓",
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
                "退出原厂",
                false,
                21.0,
                font,
            );
        }
    }
}

pub fn render_handoff_confirm(script_path: Option<&str>, font: &mut FontFace) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        "切换到安卓系统（VoyagerOS）",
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
            "将直接退出 Folio 并启动 VoyagerOS",
            center_x,
            560.0,
            34.0,
            0x00,
            1.15,
            font,
        );
        draw_text_centered(
            &mut canvas,
            "跳过原厂桌面，跨内核冷启动约需 1 分钟",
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
            "取消返回",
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
            "确认切换",
            true,
            26.0,
            font,
        );
    } else {
        draw_text_centered(
            &mut canvas,
            "未检测到 VoyagerOS 入口脚本",
            center_x,
            580.0,
            34.0,
            0x00,
            1.15,
            font,
        );
        draw_text_centered(
            &mut canvas,
            "请将 VoyagerOS.sh 放入 /mnt/us/documents/ 后重试",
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
            "返回",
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
    let mut canvas = GrayCanvas::new(0xFF);
    let center_x = SCREEN_WIDTH as f32 / 2.0;
    draw_text_centered(
        &mut canvas,
        "正在切换到安卓系统…",
        center_x,
        660.0,
        40.0,
        0x00,
        1.2,
        font,
    );
    draw_text_centered(
        &mut canvas,
        "VoyagerOS 启动约需 1 分钟，请稍候",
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
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH / 2;

    // Header.
    draw_text_left(
        &mut canvas,
        "无线伴侣",
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    let wifi_label = if ctx.wifi.connected {
        match ctx.wifi.ssid.as_deref() {
            Some(ssid) => format!("Wi-Fi 已连 · {ssid}"),
            None => "Wi-Fi 已连接".to_string(),
        }
    } else {
        "Wi-Fi 未连接".to_string()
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
            "传输服务启动失败",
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
            "当前未连接 Wi-Fi",
            center_x as f32,
            (box_y + 104) as f32,
            36.0,
            0x00,
            1.2,
            font,
        );
        draw_text_centered(
            &mut canvas,
            "若已保存网络：点下方「开启 Wi-Fi」或「刷新网络」",
            center_x as f32,
            (box_y + 178) as f32,
            25.0,
            0x33,
            1.1,
            font,
        );
        draw_text_centered(
            &mut canvas,
            "若连新网络：点「退出原厂」在系统设置输入密码",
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
            "手机与 Kindle 连接同一 Wi-Fi，扫码或访问上方地址",
            center_x as f32,
            (after_qr_y + 132) as f32,
            26.0,
            0x22,
            1.1,
            font,
        );
        draw_text_centered(
            &mut canvas,
            "手机端可传书、搜索当前书籍、批注书摘和调整阅读设置",
            center_x as f32,
            (after_qr_y + 172) as f32,
            21.0,
            0x66,
            1.05,
            font,
        );
        draw_text_centered(
            &mut canvas,
            "请在可信网络中使用，离开此页或跳转阅读后将停止服务",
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
        "本次接收",
        (margin_x + 32) as f32,
        (panel_y + 52) as f32,
        26.0,
        0x11,
        1.15,
        font,
    );
    let count_label = if ctx.received.is_empty() {
        "等待上传".to_string()
    } else {
        format!("共 {} 项", ctx.received.len())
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
            "等待接收文件…",
            center_x as f32,
            (panel_y + 226) as f32,
            30.0,
            0x66,
            1.1,
            font,
        );
        draw_text_centered(
            &mut canvas,
            "在手机页面中选择或拖入文件，上传后将自动归类并刷新书架",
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
            let meta = format!("{} · {}", item.kind.badge(), format_bytes(item.bytes));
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
            "关闭 Wi-Fi"
        } else {
            "开启 Wi-Fi"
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
        "刷新网络",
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
        "返回",
        false,
        23.0,
        font,
    );

    canvas.quantize_16_levels();
    canvas
}

pub fn render_highlights(
    tab: HighlightsTab,
    highlights: &[Highlight],
    bookmarks: &[Bookmark],
    selected: usize,
    font: &mut FontFace,
) -> GrayCanvas {
    let mut canvas = GrayCanvas::new(0xFF);
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        "书摘与书签",
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    draw_text_right(
        &mut canvas,
        &format!("共 {} 项", highlights.len() + bookmarks.len()),
        right_x,
        120.0,
        24.0,
        0x66,
        1.05,
        font,
    );
    canvas.draw_hline(margin_x, 156, inner_w, 2, 0x11);

    let tabs = [
        (
            HighlightsTab::Highlights,
            format!("书摘 {}", highlights.len()),
        ),
        (
            HighlightsTab::Bookmarks,
            format!("书签 {}", bookmarks.len()),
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
                    "尚未收藏书摘",
                    center_x,
                    640.0,
                    34.0,
                    0x55,
                    1.15,
                    font,
                );
                draw_text_centered(
                    &mut canvas,
                    "阅读时轻触中央 →「摘录 / 查词」→ 点选段落保存",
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
                            &format!("批注 · {}", note.replace('\n', " ")),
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
                            "删除",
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
                    "尚未添加折角书签",
                    center_x,
                    640.0,
                    34.0,
                    0x55,
                    1.15,
                    font,
                );
                draw_text_centered(
                    &mut canvas,
                    "阅读时轻点屏幕右上角，或打开菜单点「折角书签」",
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
                    let head = format!(
                        "第 {} 章 · 第 {} 页  ·  {}",
                        b.chapter_index + 1,
                        b.page_index + 1,
                        b.chapter_title
                    );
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
                            "删除",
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
        "可在无线伴侣中批注并导出 Markdown".to_string()
    } else {
        let cur_page = (selected.min(total_items - 1) / HIGHLIGHTS_PER_PAGE) + 1;
        format!("点击条目跳回原文 · 第 {cur_page}/{total_pages} 页")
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
    draw_footer_nav_buttons(&mut canvas, total_pages, "返回", font);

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
    let margin_x = HOME_MARGIN_X;
    let right_x = (SCREEN_WIDTH - margin_x) as f32;
    let inner_w = SCREEN_WIDTH - margin_x * 2;
    let center_x = SCREEN_WIDTH as f32 / 2.0;

    draw_text_left(
        &mut canvas,
        "文件管理",
        margin_x as f32,
        126.0,
        46.0,
        0x00,
        1.2,
        font,
    );
    draw_text_right(
        &mut canvas,
        &format!("{} 项 · {}", ctx.rows.len(), ctx.total_size_label),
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
            &format!("{} {}", tab.label(), ctx.tab_counts[idx]),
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
            "此目录暂无文件",
            center_x,
            640.0,
            34.0,
            0x55,
            1.15,
            font,
        );
        draw_text_centered(
            &mut canvas,
            "可通过「无线伴侣」从手机或电脑上传",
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
                format!("{} · {} · 当前使用", row.size_label, row.meta_label)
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
                    "删除",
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
                    "只读",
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
            &format!("永久删除「{target_name}」？"),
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
            (ShelfButton::Cancel, "取消"),
            (ShelfButton::Confirm, "确认删除"),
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
        None => format!("第 {}/{} 页", ctx.page + 1, ctx.total_pages.max(1)),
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
    draw_footer_nav_buttons(&mut canvas, ctx.total_pages, "返回书架", font);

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
