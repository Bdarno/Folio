//! Interactive Folio reader state machine decoupled from display/input backends.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const MAX_CACHED_CHAPTERS: usize = 4;

use crate::book::Book;
use crate::canvas::{
    GrayCanvas, SCREEN_HEIGHT, SCREEN_WIDTH, decode_image_to_gray, dither_atkinson_levels,
    scale_fit_gray, stretch_contrast,
};
use crate::font::{FontEntry, FontFace, discover_available_fonts};
use crate::hal::kindle::PageTurnPolicy;
use crate::hal::{DeviceStatus, InputEvent, PagePressButton, PressKind, RefreshMode, SwipeDir};
use crate::layout::{self, LayoutConfig, Page, TypographyPreset};
use crate::screensaver::{StandbyCard, render_image_screensaver_over};
use crate::storage::{
    AppState, FooterMode, ShelfBook, StandbyMode, book_progress_pct, default_readonly_book_dirs,
    default_shared_wallpaper_dirs, discover_wallpapers_with_shared,
    resolve_shelf_books_with_readonly,
};
use crate::transfer::{DEFAULT_TRANSFER_PORT, TransferServer};
use crate::ui::{
    self, HIGHLIGHT_CARD_H, HIGHLIGHT_CARD_Y, HIGHLIGHT_DEL_X, HIGHLIGHTS_PER_PAGE, HOME_CARD_H,
    HOME_CARD_Y, HOME_MARGIN_X, HOME_SHELF_NEXT_X, HOME_SHELF_PAGE_SIZE, HOME_SHELF_PREV_X,
    HOME_SHELF_ROW_H, HOME_SHELF_ROW_Y, HOME_SHELF_TOP, HomeContext, HomeShelfRow, MenuOverlay,
    TOC_MAX_ROWS, TOC_SCRUB_H, TOC_SCRUB_STOPS, TOC_SCRUB_Y, TRANSFER_FOOTER_Y, TransferContext,
};

#[allow(dead_code)]
pub const EXIT_CODE_HANDOFF_VOYAGEROS: i32 = 42;

#[allow(dead_code)]
pub fn discover_voyageros_script() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("FOLIO_VOYAGEROS_SCRIPT") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for candidate in [
        "/mnt/us/documents/VoyagerOS.sh",
        "/mnt/us/documents/Readom.sh",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    Home {
        selected: usize,
    },
    SelectParagraph {
        selected: usize,
    },
    ShelfActions {
        selected: usize,
        action: ui::ShelfAction,
    },
    Reader {
        show_menu: bool,
        menu_selected: usize,
    },
    Toc {
        selected: usize,
    },
    TocJump {
        digits: String,
    },
    Search {
        query: String,
        keywords: Vec<String>,
        hits: Vec<crate::book::SearchHit>,
        selected: usize,
        keyboard_open: bool,
    },
    FontPicker {
        selected: usize,
    },
    Dictionary {
        terms: Vec<String>,
        selected: usize,
        hits: Vec<crate::dict::DictHit>,
        has_dicts: bool,
    },
    Highlights {
        selected: usize,
        return_to_home: bool,
    },
    Files {
        tab: ui::FileTab,
        selected: usize,
        confirm_delete: bool,
        status_msg: Option<&'static str>,
    },
    Standby {
        return_to_home: bool,
    },
    Transfer {
        return_to_home: bool,
    },
    ConfirmHandoff {
        return_to_home: bool,
        script_path: Option<String>,
    },
    Wifi {
        networks: Vec<crate::transfer::WifiNetwork>,
        selected: usize,
        password_target: Option<String>,
        password: String,
        show_password: bool,
        shift: bool,
        symbols: bool,
        status_msg: Option<String>,
        return_to_menu: bool,
    },
    SystemTools {
        confirm_reboot: bool,
        status_msg: Option<String>,
        cache_files: usize,
        cache_bytes: u64,
        free_mb: Option<u64>,
        return_to_menu: bool,
    },
    ImageZoom {
        block_index: usize,
        rotated: bool,
    },
    ShelfSearch {
        query: String,
        selected: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum PageTurnDirection {
    Next,
    Prev,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code)]
pub enum AppCommand {
    PageNext,
    PagePrev,
    ToggleMenu,
    ToggleInvert,
    CyclePreset,
    CycleFont,
    OpenFontPicker,
    SelectFont(usize),
    CycleFooterMode,
    ToggleBookmark,
    ForceFullRefresh,
    PrevChapter,
    NextChapter,
    CycleWaveform,
    CyclePageTurnAnim,
    SetTapZone(crate::storage::TapZoneMode),
    ToggleEdgeBrightness,
    ToggleAutoCrop,
    ToggleHaptic,
    SetFrontlight(u8),
    ToggleAutoFrontlight,
    SetIdleStandby(u64),
    ToggleAutoWifiOff,
    AdjustFontSize(i8),
    AdjustLineSpacing(i8),
    CyclePageMargin,
    CycleFullRefresh,
    ToggleLeftHanded,
    ToggleLandscape,
    ToggleComicSplitSpreads,
    ToggleMangaRtl,
    ToggleFooterTapCycles,
    ToggleTocHideAux,
    OpenTocJump,
    OpenSearch,
    KeypadInput(ui::KeypadKey),
    LookupSelected,
    SearchSelected,
    AdjustFrontlight(i8),
    CycleFrontlight,
    AdjustInk(f32),
    SaveBookmark,
    OpenHome,
    OpenToc,
    OpenHighlights,
    OpenFiles,
    OpenStandby,
    JumpBack,
    CycleStandbyMode,
    OpenTransfer,
    ToggleWifi,
    OpenWifi,
    OpenSystemTools,
    ToggleEcoMode,
    ToggleLanguage,
    TogglePagePressLock,
    CyclePagePressSensitivity,
    CycleHapticStrength,
    AdjustTimezone(i32),
    ClearBookCache,
    RequestReboot,
    ConfirmReboot,
    RefreshTransferNet,
    OpenVoyagerOs,
    DeleteSelected,
    ResetSelected,
    CycleShelfSort,
    ToggleShelfView,
    CycleShelfFilter,
    CycleShelfFolder,
    OpenShelfSearch,
    ToggleBookFinished,
    ToggleHighlightsScope,
    JumpPercent(u8),
    ShelfPageNext,
    ShelfPagePrev,
    Confirm,
    Back,
    Quit,
}

#[allow(dead_code)]
#[derive(Clone)]
struct LocalFileEntry {
    path: PathBuf,
    name: String,
    bytes: u64,
    writable: bool,
    tag: &'static str,
    book_id: Option<String>,
}

pub struct App {
    pub state: AppState,
    state_path: PathBuf,
    base_dir: PathBuf,
    books_dir: PathBuf,
    wallpapers_dir: PathBuf,
    standby_json_path: PathBuf,
    cache_path: PathBuf,
    pub font: FontFace,
    available_fonts: Vec<FontEntry>,
    pub shelf_books: Vec<ShelfBook>,
    wallpapers: Vec<PathBuf>,
    pub book: Arc<Book>,
    pub book_id: String,
    pub chapter_index: usize,
    pub page_index: usize,
    // Keep one copy of the glyphs and dithered illustrations per cached chapter.
    pub pages: Rc<[Page]>,
    chapter_cache: HashMap<usize, Rc<[Page]>>,
    pub view: View,
    pub preset: TypographyPreset,
    pub standby_card: Option<StandbyCard>,
    pub device_status: DeviceStatus,
    cover_thumb: Option<(usize, usize, Vec<u8>)>,
    shelf_thumbs: HashMap<String, Option<(usize, usize, Vec<u8>)>>,
    turn_policy: PageTurnPolicy,
    transfer_server: Option<TransferServer>,
    transfer_error: Option<String>,
    wifi_status: crate::transfer::WifiStatus,
    last_transfer_change: usize,
    pending_frontlight: Option<u8>,
    pending_auto_frontlight: Option<bool>,
    pending_system_suspend: bool,
    pending_wifi_enabled: Option<bool>,
    pending_haptic_strength: Option<crate::storage::HapticStrength>,
    pending_pagepress_locked: Option<bool>,
    pending_pagepress_sensitivity: Option<crate::storage::PagePressSensitivity>,
    pending_reboot: bool,
    saved_frontlight_before_sleep: Option<u8>,
    jump_history: Vec<(usize, usize)>,
    toc_collapsed: std::collections::HashSet<usize>,
    last_page_turn_at: std::time::Instant,
    menu_tab: ui::MenuTab,
    highlights_tab: ui::HighlightsTab,
    select_sentence: Option<usize>,
    shelf_folder: Option<String>,
    hud_toast: Option<(String, Option<u8>)>,
    pending_turn_anim: Option<PageTurnDirection>,
    last_turn_anim_at: Option<std::time::Instant>,
    pub handoff_voyageros: bool,
    pub should_quit: bool,
}

#[allow(dead_code)]
impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        state: AppState,
        state_path: PathBuf,
        books_dir: &Path,
        book: Book,
        book_id: String,
        mut font: FontFace,
        preset: TypographyPreset,
        chapter_index: usize,
        page_index: usize,
        view: View,
    ) -> Self {
        let base_dir = books_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("folio"));
        let cache_path = base_dir.join("library_cache.json");
        let wallpapers_dir = base_dir.join("wallpapers");
        let standby_json_path = base_dir.join("standby.json");
        let available_fonts = discover_available_fonts();
        let ro_dirs = default_readonly_book_dirs();
        let ro_refs: Vec<&Path> = ro_dirs.iter().map(PathBuf::as_path).collect();
        let mut shelf_books = resolve_shelf_books_with_readonly(books_dir, &ro_refs, &cache_path);
        state.sort_shelf(&mut shelf_books);
        let shared_wps = default_shared_wallpaper_dirs();
        let wp_refs: Vec<&Path> = shared_wps.iter().map(PathBuf::as_path).collect();
        let wallpapers = discover_wallpapers_with_shared(&wallpapers_dir, &wp_refs);
        let safe_ch = chapter_index.min(book.chapters.len().saturating_sub(1));
        let config = effective_config(preset, &state);
        let pages: Rc<[Page]> =
            layout::paginate_chapter(&book.chapters[safe_ch], &book.footnotes, &mut font, &config)
                .into();
        let mut chapter_cache = HashMap::new();
        chapter_cache.insert(safe_ch, pages.clone());
        let safe_page = page_index.min(pages.len().saturating_sub(1));
        let full_every = state.full_refresh_every;
        let cover_thumb = build_cover_thumb(&book);
        crate::storage::set_tz_offset_mins(state.tz_offset_mins);

        let mut app = Self {
            state,
            state_path,
            base_dir,
            books_dir: books_dir.to_path_buf(),
            wallpapers_dir,
            standby_json_path,
            cache_path,
            font,
            available_fonts,
            shelf_books,
            wallpapers,
            book: Arc::new(book),
            book_id,
            chapter_index: safe_ch,
            page_index: safe_page,
            pages,
            chapter_cache,
            view,
            preset,
            standby_card: None,
            device_status: DeviceStatus::default(),
            cover_thumb,
            shelf_thumbs: HashMap::new(),
            turn_policy: PageTurnPolicy::new(full_every),
            transfer_server: None,
            transfer_error: None,
            wifi_status: crate::transfer::WifiStatus::default(),
            last_transfer_change: 0,
            pending_frontlight: None,
            pending_auto_frontlight: None,
            pending_system_suspend: false,
            pending_wifi_enabled: None,
            pending_haptic_strength: None,
            pending_pagepress_locked: None,
            pending_pagepress_sensitivity: None,
            pending_reboot: false,
            saved_frontlight_before_sleep: None,
            jump_history: Vec::new(),
            toc_collapsed: std::collections::HashSet::new(),
            last_page_turn_at: std::time::Instant::now(),
            menu_tab: ui::MenuTab::Typography,
            highlights_tab: ui::HighlightsTab::Highlights,
            select_sentence: None,
            shelf_folder: None,
            hud_toast: None,
            pending_turn_anim: None,
            last_turn_anim_at: None,
            handoff_voyageros: false,
            should_quit: false,
        };
        if matches!(app.view, View::Transfer { .. }) {
            app.ensure_transfer_server();
        }
        app.init_toc_collapse_defaults();
        app
    }

    fn init_toc_collapse_defaults(&mut self) {
        self.toc_collapsed.clear();
        if !self.book.has_toc_hierarchy() || self.book.chapters.len() <= TOC_MAX_ROWS {
            return;
        }
        let sections = self.book.toc_section_indices();
        for sec in sections {
            if !self.book.toc_section_contains(sec, self.chapter_index) {
                self.toc_collapsed.insert(sec);
            }
        }
    }

    fn visible_toc_rows(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.book.chapters.len());
        let mut collapsed_depth: Option<u8> = None;
        let hide_aux = self.state.toc_hide_aux;
        for (idx, ch) in self.book.chapters.iter().enumerate() {
            if let Some(d) = collapsed_depth {
                if ch.toc_level > d {
                    continue;
                }
                collapsed_depth = None;
            }
            let is_section = self.book.toc_child_count(idx) > 0;
            if hide_aux
                && !is_section
                && idx != self.chapter_index
                && crate::book::is_auxiliary_matter_title(&ch.title)
            {
                continue;
            }
            out.push(idx);
            if is_section && self.toc_collapsed.contains(&idx) {
                collapsed_depth = Some(ch.toc_level);
            }
        }
        out
    }

    fn open_search_view(&mut self) {
        let keywords = self.book.extract_search_keywords(8);
        self.view = View::Search {
            query: String::new(),
            keywords,
            hits: Vec::new(),
            selected: 0,
            keyboard_open: true,
        };
    }

    fn visible_index_for_chapter(&self, ch_idx: usize) -> usize {
        let visible = self.visible_toc_rows();
        if let Some(pos) = visible.iter().position(|&c| c == ch_idx) {
            return pos;
        }
        if let Some(parent) = self.book.toc_parent_of(ch_idx)
            && let Some(pos) = visible.iter().position(|&c| c == parent)
        {
            return pos;
        }
        0
    }

    fn open_toc_view(&mut self) {
        self.init_toc_collapse_defaults();
        let selected = self.visible_index_for_chapter(self.chapter_index);
        self.view = View::Toc { selected };
    }

    fn toggle_toc_section(&mut self, section_ch_idx: usize) -> usize {
        if !self.toc_collapsed.remove(&section_ch_idx) {
            self.toc_collapsed.insert(section_ch_idx);
        }
        self.visible_index_for_chapter(section_ch_idx)
    }

    fn toggle_all_toc_sections(&mut self, selected_vis: usize) -> usize {
        let visible = self.visible_toc_rows();
        let anchor_ch = visible
            .get(selected_vis)
            .copied()
            .unwrap_or(self.chapter_index);
        let sections = self.book.toc_section_indices();
        let any_expanded = sections.iter().any(|s| !self.toc_collapsed.contains(s));
        self.toc_collapsed.clear();
        if any_expanded {
            for s in sections {
                self.toc_collapsed.insert(s);
            }
        }
        self.visible_index_for_chapter(anchor_ch)
    }

    pub fn set_menu_tab(&mut self, tab: ui::MenuTab) {
        self.menu_tab = tab;
    }

    pub fn effective_config(&self) -> LayoutConfig {
        effective_config(self.preset, &self.state)
    }

    pub fn progress_pct(&self) -> u8 {
        let total_pages = self.pages.len().max(1);
        let ch_count = self.book.chapters.len().max(1);
        let ch_frac = (self.page_index + 1) as f32 / total_pages as f32;
        let overall = (self.chapter_index as f32 + ch_frac) / ch_count as f32;
        (overall * 100.0).round().clamp(0.0, 100.0) as u8
    }

    pub fn status_title(&self) -> String {
        format!(
            "Folio · {} · {} · {} · {}/{}",
            self.book.title,
            self.preset.label(),
            self.font.display_label(),
            self.page_index + 1,
            self.pages.len().max(1)
        )
    }

    /// Map a hardware `InputEvent` (PagePress, Tap, or Swipe) into an `AppCommand` refresh.
    pub fn handle_input(&mut self, event: InputEvent) -> Option<RefreshMode> {
        self.hud_toast = None;
        match event {
            InputEvent::Quit => self.handle_command(AppCommand::Quit),
            InputEvent::Tap { x, y } => self.handle_tap(x, y),
            InputEvent::Swipe(dir) => self.handle_swipe(dir),
            InputEvent::Drag {
                start_x,
                start_y,
                end_x,
                end_y: _,
            } => {
                if matches!(self.view, View::Standby { .. }) {
                    return None;
                }
                if matches!(
                    self.view,
                    View::Reader {
                        show_menu: true,
                        ..
                    }
                ) {
                    let hit = ui::menu_drag_hit(start_x, start_y, end_x, self.menu_tab);
                    if !matches!(hit, ui::MenuHit::None) {
                        return self.execute_menu_hit(hit);
                    }
                }
                self.handle_swipe(if end_x < start_x {
                    SwipeDir::Left
                } else {
                    SwipeDir::Right
                })
            }
            InputEvent::EdgeSwipe { left_edge, up } => {
                if left_edge
                    && self.state.edge_brightness
                    && !self.state.landscape
                    && matches!(
                        self.view,
                        View::Reader {
                            show_menu: false,
                            ..
                        }
                    )
                {
                    let delta = if up { 10 } else { -10 };
                    let switched_from_auto = self.adjust_frontlight(delta);
                    let pct = self.device_status.frontlight_pct.unwrap_or(0);
                    let msg = match self.state.ui_lang {
                        crate::storage::UiLang::Zh => {
                            if switched_from_auto {
                                format!("前光 {pct}% · 手动")
                            } else {
                                format!("前光 {pct}%")
                            }
                        }
                        crate::storage::UiLang::En => {
                            if switched_from_auto {
                                format!("Frontlight {pct}% · Manual")
                            } else {
                                format!("Frontlight {pct}%")
                            }
                        }
                    };
                    self.hud_toast = Some((msg, Some(pct)));
                    Some(RefreshMode::Fast)
                } else {
                    self.handle_swipe(if up { SwipeDir::Up } else { SwipeDir::Down })
                }
            }
            InputEvent::SystemSuspend => {
                if matches!(self.view, View::Standby { .. }) {
                    None
                } else {
                    let return_to_home =
                        matches!(self.view, View::Home { .. } | View::ShelfActions { .. });
                    Some(self.enter_standby(return_to_home, false))
                }
            }
            InputEvent::SystemResume => {
                if let View::Standby { return_to_home } = self.view {
                    Some(self.wake_from_standby(return_to_home))
                } else {
                    Some(RefreshMode::Full)
                }
            }
            InputEvent::PowerToggle => {
                if let View::Standby { return_to_home } = self.view {
                    Some(self.wake_from_standby(return_to_home))
                } else {
                    let return_to_home =
                        matches!(self.view, View::Home { .. } | View::ShelfActions { .. });
                    Some(self.enter_standby(return_to_home, true))
                }
            }
            InputEvent::LidClosed => {
                if matches!(self.view, View::Standby { .. }) {
                    None
                } else {
                    let return_to_home =
                        matches!(self.view, View::Home { .. } | View::ShelfActions { .. });
                    Some(self.enter_standby(return_to_home, true))
                }
            }
            InputEvent::LidOpened => {
                if let View::Standby { return_to_home } = self.view {
                    Some(self.wake_from_standby(return_to_home))
                } else {
                    None
                }
            }
            InputEvent::PagePress { button, kind } => {
                // Never wake from Standby or turn pages when PagePress lock is active.
                if matches!(self.view, View::Standby { .. }) || self.state.pagepress_locked {
                    return None;
                }
                let forward = (button == PagePressButton::Right) != self.state.left_handed;
                self.handle_command(match kind {
                    PressKind::Short if forward => AppCommand::PageNext,
                    PressKind::Short => AppCommand::PagePrev,
                    PressKind::Long if matches!(self.view, View::SelectParagraph { .. }) => {
                        AppCommand::Confirm
                    }
                    PressKind::Long => AppCommand::ToggleMenu,
                    PressKind::Double if forward => AppCommand::ToggleInvert,
                    PressKind::Double => AppCommand::SaveBookmark,
                })
            }
        }
    }

    fn page_list_view(&mut self, forward: bool) -> Option<RefreshMode> {
        match self.view {
            View::Toc { selected } => {
                let total = self.visible_toc_rows().len();
                let cur_page_start = (selected / TOC_MAX_ROWS) * TOC_MAX_ROWS;
                if forward {
                    if cur_page_start + TOC_MAX_ROWS < total {
                        self.view = View::Toc {
                            selected: cur_page_start + TOC_MAX_ROWS,
                        };
                        Some(RefreshMode::Fast)
                    } else {
                        None
                    }
                } else if cur_page_start > 0 {
                    self.view = View::Toc {
                        selected: cur_page_start - TOC_MAX_ROWS,
                    };
                    Some(RefreshMode::Fast)
                } else {
                    None
                }
            }
            View::Search {
                ref hits,
                selected,
                keyboard_open,
                ..
            } => {
                let total = hits.len();
                let per_page = ui::search_results_per_page(keyboard_open);
                let cur_page_start = (selected / per_page) * per_page;
                if forward {
                    if cur_page_start + per_page < total {
                        if let View::Search {
                            ref mut selected, ..
                        } = self.view
                        {
                            *selected = cur_page_start + per_page;
                        }
                        Some(RefreshMode::Fast)
                    } else {
                        None
                    }
                } else if cur_page_start > 0 {
                    if let View::Search {
                        ref mut selected, ..
                    } = self.view
                    {
                        *selected = cur_page_start - per_page;
                    }
                    Some(RefreshMode::Fast)
                } else {
                    None
                }
            }
            View::FontPicker { selected } => {
                let total = self.available_fonts.len();
                let cur_page_start = (selected / ui::FONT_MAX_ROWS) * ui::FONT_MAX_ROWS;
                if forward {
                    if cur_page_start + ui::FONT_MAX_ROWS < total {
                        self.view = View::FontPicker {
                            selected: cur_page_start + ui::FONT_MAX_ROWS,
                        };
                        Some(RefreshMode::Fast)
                    } else {
                        None
                    }
                } else if cur_page_start > 0 {
                    self.view = View::FontPicker {
                        selected: cur_page_start - ui::FONT_MAX_ROWS,
                    };
                    Some(RefreshMode::Fast)
                } else {
                    None
                }
            }
            View::Highlights {
                selected,
                return_to_home,
            } => {
                let total = match self.highlights_tab {
                    ui::HighlightsTab::Highlights => self.state.highlights.len(),
                    ui::HighlightsTab::Bookmarks => self.state.bookmarks.len(),
                };
                let cur_page_start = (selected / HIGHLIGHTS_PER_PAGE) * HIGHLIGHTS_PER_PAGE;
                if forward {
                    if cur_page_start + HIGHLIGHTS_PER_PAGE < total {
                        self.view = View::Highlights {
                            selected: cur_page_start + HIGHLIGHTS_PER_PAGE,
                            return_to_home,
                        };
                        Some(RefreshMode::Fast)
                    } else {
                        None
                    }
                } else if cur_page_start > 0 {
                    self.view = View::Highlights {
                        selected: cur_page_start - HIGHLIGHTS_PER_PAGE,
                        return_to_home,
                    };
                    Some(RefreshMode::Fast)
                } else {
                    None
                }
            }
            View::Files { .. } => self.handle_command(if forward {
                AppCommand::ShelfPageNext
            } else {
                AppCommand::ShelfPagePrev
            }),
            View::Home { .. } if self.home_total_pages() > 1 => self.handle_command(if forward {
                AppCommand::ShelfPageNext
            } else {
                AppCommand::ShelfPagePrev
            }),
            _ => None,
        }
    }

    fn handle_swipe(&mut self, dir: SwipeDir) -> Option<RefreshMode> {
        let logical_dir = if self.state.landscape
            && matches!(
                self.view,
                View::Reader {
                    show_menu: false,
                    ..
                }
            ) {
            match dir {
                SwipeDir::Up => SwipeDir::Left,
                SwipeDir::Down => SwipeDir::Right,
                SwipeDir::Left => SwipeDir::Down,
                SwipeDir::Right => SwipeDir::Up,
            }
        } else {
            dir
        };
        if matches!(self.view, View::Standby { .. }) {
            // Never wake from Standby on casual screen swipe.
            return None;
        }
        match logical_dir {
            SwipeDir::Left => match self.view {
                View::Toc { .. }
                | View::Search { .. }
                | View::FontPicker { .. }
                | View::Highlights { .. }
                | View::Files { .. } => self.page_list_view(true),
                View::Home { .. } if self.home_total_pages() > 1 => self.page_list_view(true),
                View::Reader {
                    show_menu: false, ..
                } if self.state.manga_rtl => self.handle_command(AppCommand::PagePrev),
                _ => self.handle_command(AppCommand::PageNext),
            },
            SwipeDir::Right => match self.view {
                View::Toc { .. }
                | View::Search { .. }
                | View::FontPicker { .. }
                | View::Highlights { .. }
                | View::Files { .. } => self.page_list_view(false),
                View::Home { .. } if self.home_total_pages() > 1 => self.page_list_view(false),
                View::Reader {
                    show_menu: false, ..
                } if self.state.manga_rtl => self.handle_command(AppCommand::PageNext),
                _ => self.handle_command(AppCommand::PagePrev),
            },
            SwipeDir::Up | SwipeDir::Down
                if matches!(
                    self.view,
                    View::SelectParagraph { .. } | View::ShelfActions { .. }
                ) =>
            {
                self.handle_command(AppCommand::Back)
            }
            SwipeDir::Up => match self.view {
                View::Reader {
                    show_menu: false, ..
                } => self.handle_command(AppCommand::ToggleMenu),
                View::Toc { .. }
                | View::Search { .. }
                | View::FontPicker { .. }
                | View::Highlights { .. }
                | View::Files { .. }
                | View::Home { .. } => self.page_list_view(true),
                View::TocJump { .. }
                | View::Dictionary { .. }
                | View::Transfer { .. }
                | View::ConfirmHandoff { .. } => self.handle_command(AppCommand::Back),
                _ => None,
            },
            SwipeDir::Down => match self.view {
                View::Reader {
                    show_menu: true, ..
                } => self.handle_command(AppCommand::ToggleMenu),
                View::Reader {
                    show_menu: false, ..
                } => self.handle_command(AppCommand::OpenHome),
                View::Toc { .. }
                | View::Search { .. }
                | View::FontPicker { .. }
                | View::Highlights { .. }
                | View::Files { .. }
                | View::Home { .. } => self.page_list_view(false),
                View::Transfer { .. } => self.handle_command(AppCommand::Back),
                _ => None,
            },
        }
    }

    pub fn take_pending_frontlight(&mut self) -> Option<u8> {
        self.pending_frontlight.take()
    }

    pub fn take_pending_auto_frontlight(&mut self) -> Option<bool> {
        self.pending_auto_frontlight.take()
    }

    pub fn take_pending_system_suspend(&mut self) -> bool {
        let pending = self.pending_system_suspend;
        self.pending_system_suspend = false;
        pending
    }

    pub fn take_pending_wifi_enabled(&mut self) -> Option<bool> {
        self.pending_wifi_enabled.take()
    }

    pub fn take_pending_haptic_strength(&mut self) -> Option<crate::storage::HapticStrength> {
        self.pending_haptic_strength.take()
    }

    pub fn take_pending_pagepress_locked(&mut self) -> Option<bool> {
        self.pending_pagepress_locked.take()
    }

    pub fn take_pending_pagepress_sensitivity(
        &mut self,
    ) -> Option<crate::storage::PagePressSensitivity> {
        self.pending_pagepress_sensitivity.take()
    }

    pub fn take_pending_reboot(&mut self) -> bool {
        let pending = self.pending_reboot;
        self.pending_reboot = false;
        pending
    }

    fn open_wifi_view(&mut self, return_to_menu: bool) {
        self.wifi_status = crate::transfer::probe_wifi_status();
        let networks = crate::transfer::scan_wifi_networks();
        self.view = View::Wifi {
            networks,
            selected: 0,
            password_target: None,
            password: String::new(),
            show_password: false,
            shift: false,
            symbols: false,
            status_msg: None,
            return_to_menu,
        };
    }

    fn open_system_tools_view(&mut self, return_to_menu: bool) {
        self.wifi_status = crate::transfer::probe_wifi_status();
        let (cache_files, cache_bytes) = crate::storage::cache_dir_stats(&self.base_dir);
        let free_mb = crate::storage::storage_free_mb(&self.base_dir);
        self.view = View::SystemTools {
            confirm_reboot: false,
            status_msg: None,
            cache_files,
            cache_bytes,
            free_mb,
            return_to_menu,
        };
    }

    fn toggle_eco_mode(&mut self) {
        if !self.state.eco_mode {
            self.state.eco_prev_standby = Some(self.state.idle_standby_secs);
            self.state.eco_prev_auto_wifi = Some(self.state.auto_wifi_off);
            let cur_fl = self
                .device_status
                .frontlight_pct
                .or(self.state.frontlight_pct);
            self.state.eco_prev_frontlight = cur_fl;
            self.state.eco_mode = true;
            self.state.auto_wifi_off = true;
            self.state.idle_standby_secs = 300;
            self.device_status.wifi_enabled = Some(false);
            self.pending_wifi_enabled = Some(false);
            if cur_fl.is_some_and(|pct| pct > 25) {
                self.state.auto_frontlight = Some(false);
                self.pending_auto_frontlight = Some(false);
                self.device_status.auto_frontlight = Some(false);
                self.state.frontlight_pct = Some(20);
                self.device_status.frontlight_pct = Some(20);
                self.pending_frontlight = Some(20);
            }
        } else {
            self.state.eco_mode = false;
            if let Some(prev_s) = self.state.eco_prev_standby.take() {
                self.state.idle_standby_secs = prev_s;
            }
            if let Some(prev_w) = self.state.eco_prev_auto_wifi.take() {
                self.state.auto_wifi_off = prev_w;
            }
            if let Some(prev_fl) = self.state.eco_prev_frontlight.take() {
                self.state.frontlight_pct = Some(prev_fl);
                self.device_status.frontlight_pct = Some(prev_fl);
                self.pending_frontlight = Some(prev_fl);
            }
        }
        self.persist_state();
    }

    pub fn effective_auto_frontlight(&self) -> bool {
        self.state
            .auto_frontlight
            .or(self.device_status.auto_frontlight)
            .unwrap_or(false)
    }

    fn execute_menu_hit(&mut self, hit: ui::MenuHit) -> Option<RefreshMode> {
        use ui::{MenuAction, MenuHit};
        match hit {
            MenuHit::Close => {
                self.view = View::Reader {
                    show_menu: false,
                    menu_selected: 0,
                };
                Some(RefreshMode::Partial)
            }
            MenuHit::TopHome => self.handle_command(AppCommand::OpenHome),
            MenuHit::TopToc => self.handle_command(AppCommand::OpenToc),
            MenuHit::TopSelect => {
                self.view = View::SelectParagraph { selected: 0 };
                Some(RefreshMode::Fast)
            }
            MenuHit::TopBookmark => self.handle_command(AppCommand::ToggleBookmark),
            MenuHit::TopJumpOrHighlights => {
                if self.can_jump_back() {
                    self.handle_command(AppCommand::JumpBack)
                } else {
                    self.handle_command(AppCommand::OpenHighlights)
                }
            }
            MenuHit::TopFullRefresh => self.handle_command(AppCommand::ForceFullRefresh),
            MenuHit::PrevChapter => self.handle_command(AppCommand::PrevChapter),
            MenuHit::NextChapter => self.handle_command(AppCommand::NextChapter),
            MenuHit::ScrubPercent(pct) => {
                self.jump_to_percent_keep_menu(pct);
                Some(RefreshMode::Full)
            }
            MenuHit::SelectTab(tab) => {
                self.menu_tab = tab;
                self.view = View::Reader {
                    show_menu: true,
                    menu_selected: 0,
                };
                Some(RefreshMode::Fast)
            }
            MenuHit::Action(act) => match act {
                MenuAction::FontSizeDelta(d) => self.handle_command(AppCommand::AdjustFontSize(d)),
                MenuAction::CyclePreset => self.handle_command(AppCommand::CyclePreset),
                MenuAction::LineSpacingDelta(d) => {
                    self.handle_command(AppCommand::AdjustLineSpacing(d))
                }
                MenuAction::CycleMargin => self.handle_command(AppCommand::CyclePageMargin),
                MenuAction::OpenFontPicker => self.handle_command(AppCommand::OpenFontPicker),
                MenuAction::InkDelta(d) => self.handle_command(AppCommand::AdjustInk(d)),
                MenuAction::ToggleAutoCrop => self.handle_command(AppCommand::ToggleAutoCrop),
                MenuAction::FrontlightDelta(d) => {
                    self.handle_command(AppCommand::AdjustFrontlight(d))
                }
                MenuAction::SetFrontlight(pct) => {
                    self.handle_command(AppCommand::SetFrontlight(pct))
                }
                MenuAction::ToggleAutoFrontlight => {
                    self.handle_command(AppCommand::ToggleAutoFrontlight)
                }
                MenuAction::SetIdleStandby(secs) => {
                    self.handle_command(AppCommand::SetIdleStandby(secs))
                }
                MenuAction::ToggleWifi => self.handle_command(AppCommand::ToggleWifi),
                MenuAction::OpenWifi => self.handle_command(AppCommand::OpenWifi),
                MenuAction::ToggleEcoMode => self.handle_command(AppCommand::ToggleEcoMode),
                MenuAction::ToggleLanguage => self.handle_command(AppCommand::ToggleLanguage),
                MenuAction::OpenSystemTools => self.handle_command(AppCommand::OpenSystemTools),
                MenuAction::ToggleAutoWifiOff => self.handle_command(AppCommand::ToggleAutoWifiOff),
                MenuAction::ToggleInvert => self.handle_command(AppCommand::ToggleInvert),
                MenuAction::ToggleLandscape => self.handle_command(AppCommand::ToggleLandscape),
                MenuAction::ToggleComicSplitSpreads => {
                    self.handle_command(AppCommand::ToggleComicSplitSpreads)
                }
                MenuAction::CycleFullRefresh => self.handle_command(AppCommand::CycleFullRefresh),
                MenuAction::CycleWaveform => self.handle_command(AppCommand::CycleWaveform),
                MenuAction::CyclePageTurnAnim => self.handle_command(AppCommand::CyclePageTurnAnim),
                MenuAction::SetTapZone(mode) => self.handle_command(AppCommand::SetTapZone(mode)),
                MenuAction::ToggleLeftHanded => self.handle_command(AppCommand::ToggleLeftHanded),
                MenuAction::ToggleEdgeBrightness => {
                    self.handle_command(AppCommand::ToggleEdgeBrightness)
                }
                MenuAction::ToggleHaptic => self.handle_command(AppCommand::ToggleHaptic),
                MenuAction::CycleFooterMode => self.handle_command(AppCommand::CycleFooterMode),
                MenuAction::ToggleFooterTapCycles => {
                    self.handle_command(AppCommand::ToggleFooterTapCycles)
                }
                MenuAction::ToggleMangaRtl => self.handle_command(AppCommand::ToggleMangaRtl),
                MenuAction::CycleStandbyMode => self.handle_command(AppCommand::CycleStandbyMode),
                MenuAction::OpenStandby => self.handle_command(AppCommand::OpenStandby),
                MenuAction::OpenTransfer => self.handle_command(AppCommand::OpenTransfer),
                MenuAction::OpenHighlights => self.handle_command(AppCommand::OpenHighlights),
                MenuAction::OpenVoyagerOs => self.handle_command(AppCommand::OpenVoyagerOs),
                MenuAction::QuitFolio => self.handle_command(AppCommand::Quit),
            },
            MenuHit::None => None,
        }
    }

    /// Screen tap hit-testing matching `ui.rs` coordinates 1:1.
    pub fn handle_tap(&mut self, x: usize, y: usize) -> Option<RefreshMode> {
        match self.view {
            View::SelectParagraph { .. } => {
                let (lx, ly, lw, lh) = if self.state.landscape {
                    (
                        y,
                        SCREEN_WIDTH.saturating_sub(1).saturating_sub(x),
                        SCREEN_HEIGHT,
                        SCREEN_WIDTH,
                    )
                } else {
                    (x, y, SCREEN_WIDTH, SCREEN_HEIGHT)
                };
                let select_y = lh.saturating_sub(117);
                let pill_r = ui::select_sentence_pill_rect(lw, lh);
                if ui::rect_contains(pill_r, lx, ly)
                    && let View::SelectParagraph { selected } = self.view
                    && let Some(region) = self.pages[self.page_index].paragraphs.get(selected)
                    && let Some(text) = self.book.chapters[self.chapter_index]
                        .blocks
                        .get(region.block_index)
                        .and_then(|b| b.plain_text())
                {
                    let sents = layout::split_sentences(&text);
                    if sents.len() > 1 {
                        self.select_sentence = match self.select_sentence {
                            None => Some(0),
                            Some(i) if i + 1 < sents.len() => Some(i + 1),
                            Some(_) => None,
                        };
                        return Some(RefreshMode::Fast);
                    }
                    return None;
                }
                if ly >= select_y {
                    let rects = ui::select_bar_rects(lw);
                    if (rects[0].0..rects[0].0 + rects[0].1).contains(&lx) {
                        return self.handle_command(AppCommand::Back);
                    }
                    if (rects[1].0..rects[1].0 + rects[1].1).contains(&lx) {
                        return self.handle_command(AppCommand::LookupSelected);
                    }
                    if (rects[2].0..rects[2].0 + rects[2].1).contains(&lx) {
                        return self.handle_command(AppCommand::SearchSelected);
                    }
                    if (rects[3].0..rects[3].0 + rects[3].1).contains(&lx) {
                        return self.handle_command(AppCommand::Confirm);
                    }
                    return None;
                }
                let selected = self.pages[self.page_index]
                    .paragraphs
                    .iter()
                    .position(|region| (region.top..region.bottom).contains(&ly))?;
                self.select_sentence = None;
                self.view = View::SelectParagraph { selected };
                Some(RefreshMode::Fast)
            }
            // Never wake from Standby on accidental screen touch.
            View::Standby { .. } => None,
            View::Transfer { .. } => match ui::transfer_footer_at(x, y) {
                Some(ui::TransferFooterAction::ToggleWifi) => {
                    self.handle_command(AppCommand::ToggleWifi)
                }
                Some(ui::TransferFooterAction::RefreshNet) => {
                    self.handle_command(AppCommand::RefreshTransferNet)
                }
                Some(ui::TransferFooterAction::Back) => self.handle_command(AppCommand::Back),
                None => None,
            },
            View::ConfirmHandoff {
                ref script_path, ..
            } => {
                let has_script = script_path.is_some();
                match ui::handoff_button_at(has_script, x, y)? {
                    ui::HandoffButton::Cancel => self.handle_command(AppCommand::Back),
                    ui::HandoffButton::Confirm => self.handle_command(AppCommand::Confirm),
                }
            }
            View::Wifi {
                ref networks,
                selected,
                ref password_target,
                ref password,
                show_password,
                shift,
                symbols,
                return_to_menu,
                ..
            } => {
                let lang = self.state.ui_lang;
                if let Some(top_act) = ui::wifi_top_at(x, y) {
                    return match top_act {
                        ui::WifiTopAction::ToggleRadio => {
                            let cur = self
                                .device_status
                                .wifi_enabled
                                .unwrap_or(self.wifi_status.connected);
                            let next = !cur;
                            self.device_status.wifi_enabled = Some(next);
                            self.pending_wifi_enabled = Some(next);
                            self.wifi_status.enabled = Some(next);
                            if !next {
                                self.wifi_status.connected = false;
                                self.wifi_status.ssid = None;
                                self.wifi_status.ip = None;
                            }
                            if let View::Wifi {
                                ref mut status_msg, ..
                            } = self.view
                            {
                                *status_msg = Some(
                                    crate::storage::tr(
                                        lang,
                                        if next {
                                            "正在开启 Wi-Fi…"
                                        } else {
                                            "已关闭 Wi-Fi"
                                        },
                                        if next {
                                            "Enabling Wi-Fi…"
                                        } else {
                                            "Wi-Fi disabled"
                                        },
                                    )
                                    .to_string(),
                                );
                            }
                            Some(RefreshMode::Fast)
                        }
                        ui::WifiTopAction::Scan => {
                            let found = crate::transfer::scan_wifi_networks();
                            self.wifi_status = crate::transfer::probe_wifi_status();
                            let msg = if found.is_empty() {
                                crate::storage::tr(
                                    lang,
                                    "扫描完成，未发现可用网络",
                                    "Scan complete: no networks found",
                                )
                                .to_string()
                            } else {
                                match lang {
                                    crate::storage::UiLang::Zh => {
                                        format!("已发现 {} 个网络", found.len())
                                    }
                                    crate::storage::UiLang::En => {
                                        format!("Found {} networks", found.len())
                                    }
                                }
                            };
                            if let View::Wifi {
                                ref mut networks,
                                ref mut selected,
                                ref mut status_msg,
                                ref mut password_target,
                                ..
                            } = self.view
                            {
                                *networks = found;
                                *selected = 0;
                                *password_target = None;
                                *status_msg = Some(msg);
                            }
                            Some(RefreshMode::Fast)
                        }
                        ui::WifiTopAction::ToggleAutoOff => {
                            self.state.auto_wifi_off = !self.state.auto_wifi_off;
                            self.persist_state();
                            Some(RefreshMode::Fast)
                        }
                    };
                }
                if y >= TRANSFER_FOOTER_Y {
                    let total_pages = if password_target.is_some() {
                        1
                    } else {
                        networks.len().max(1).div_ceil(ui::WIFI_PER_PAGE)
                    };
                    if let Some(foot) = ui::toc_footer_at(x, y, total_pages) {
                        return match foot {
                            ui::TocFooterAction::Back => {
                                if password_target.is_some() {
                                    if let View::Wifi {
                                        ref mut password_target,
                                        ref mut password,
                                        ref mut status_msg,
                                        ..
                                    } = self.view
                                    {
                                        *password_target = None;
                                        password.clear();
                                        *status_msg = None;
                                    }
                                    Some(RefreshMode::Fast)
                                } else {
                                    self.handle_command(AppCommand::Back)
                                }
                            }
                            ui::TocFooterAction::NextPage if !networks.is_empty() => {
                                let next = (selected + ui::WIFI_PER_PAGE).min(networks.len() - 1);
                                if let View::Wifi {
                                    ref mut selected, ..
                                } = self.view
                                {
                                    *selected = next;
                                }
                                Some(RefreshMode::Fast)
                            }
                            ui::TocFooterAction::PrevPage if !networks.is_empty() => {
                                if let View::Wifi {
                                    ref mut selected, ..
                                } = self.view
                                {
                                    *selected = selected.saturating_sub(ui::WIFI_PER_PAGE);
                                }
                                Some(RefreshMode::Fast)
                            }
                            _ => None,
                        };
                    }
                    return None;
                }
                if let Some(target_ssid) = password_target.clone() {
                    if let Some(pw_act) = ui::wifi_pw_action_at(x, y) {
                        if let View::Wifi {
                            ref mut password,
                            ref mut show_password,
                            ..
                        } = self.view
                        {
                            match pw_act {
                                ui::WifiPwAction::ToggleShow => *show_password = !*show_password,
                                ui::WifiPwAction::Clear => password.clear(),
                            }
                        }
                        return Some(RefreshMode::Fast);
                    }
                    if let Some(key) = ui::wifi_key_at(x, y, symbols) {
                        match key {
                            ui::WifiKey::Char(ch) => {
                                let out = if shift && ch.is_ascii_alphabetic() {
                                    ch.to_ascii_uppercase()
                                } else {
                                    ch
                                };
                                if let View::Wifi {
                                    ref mut password, ..
                                } = self.view
                                    && password.len() < 64
                                {
                                    password.push(out);
                                }
                            }
                            ui::WifiKey::Space => {
                                if let View::Wifi {
                                    ref mut password, ..
                                } = self.view
                                    && password.len() < 64
                                {
                                    password.push(' ');
                                }
                            }
                            ui::WifiKey::Backspace => {
                                if let View::Wifi {
                                    ref mut password, ..
                                } = self.view
                                {
                                    password.pop();
                                }
                            }
                            ui::WifiKey::Shift => {
                                if let View::Wifi { ref mut shift, .. } = self.view {
                                    *shift = !*shift;
                                }
                            }
                            ui::WifiKey::Symbols => {
                                if let View::Wifi {
                                    ref mut symbols, ..
                                } = self.view
                                {
                                    *symbols = !*symbols;
                                }
                            }
                            ui::WifiKey::Connect => {
                                let pw_opt = (!password.is_empty()).then_some(password.as_str());
                                let res = crate::transfer::connect_wifi_network(
                                    &target_ssid,
                                    pw_opt,
                                    None,
                                );
                                self.wifi_status = crate::transfer::probe_wifi_status();
                                if let View::Wifi {
                                    ref mut password_target,
                                    ref mut status_msg,
                                    ..
                                } = self.view
                                {
                                    match res {
                                        Ok(()) => {
                                            *password_target = None;
                                            *status_msg = Some(
                                                crate::storage::tr(
                                                    lang,
                                                    "已发起连接，请稍候刷新网络状态",
                                                    "Connecting… refresh in a moment",
                                                )
                                                .to_string(),
                                            );
                                        }
                                        Err(err) => {
                                            *status_msg = Some(err);
                                        }
                                    }
                                }
                            }
                        }
                        let _ = (show_password, return_to_menu);
                        return Some(RefreshMode::Fast);
                    }
                    return None;
                }
                if !networks.is_empty() {
                    let safe_sel = selected.min(networks.len() - 1);
                    let page_start = (safe_sel / ui::WIFI_PER_PAGE) * ui::WIFI_PER_PAGE;
                    let page_count = (networks.len() - page_start).min(ui::WIFI_PER_PAGE);
                    if let Some((slot, hit_forget)) = ui::wifi_list_row_at(x, y, page_count) {
                        let target_idx = page_start + slot;
                        let net = networks[target_idx].clone();
                        if hit_forget && net.saved {
                            if let Some(id) = net.network_id {
                                let res = crate::transfer::forget_wifi_network(id);
                                if let View::Wifi {
                                    ref mut networks,
                                    ref mut selected,
                                    ref mut status_msg,
                                    ..
                                } = self.view
                                {
                                    match res {
                                        Ok(()) => {
                                            networks.remove(target_idx);
                                            *selected =
                                                (*selected).min(networks.len().saturating_sub(1));
                                            *status_msg = Some(
                                                crate::storage::tr(
                                                    lang,
                                                    "已忘记该网络",
                                                    "Network removed",
                                                )
                                                .to_string(),
                                            );
                                        }
                                        Err(err) => *status_msg = Some(err),
                                    }
                                }
                                return Some(RefreshMode::Fast);
                            }
                            return None;
                        }
                        if net.saved {
                            let res = crate::transfer::connect_wifi_network(
                                &net.ssid,
                                None,
                                net.network_id,
                            );
                            if let View::Wifi {
                                ref mut selected,
                                ref mut status_msg,
                                ..
                            } = self.view
                            {
                                *selected = target_idx;
                                *status_msg = Some(match res {
                                    Ok(()) => crate::storage::tr(
                                        lang,
                                        "正在切换至已保存网络…",
                                        "Connecting to saved network…",
                                    )
                                    .to_string(),
                                    Err(err) => err,
                                });
                            }
                        } else if let View::Wifi {
                            ref mut selected,
                            ref mut password_target,
                            ref mut password,
                            ref mut status_msg,
                            ..
                        } = self.view
                        {
                            *selected = target_idx;
                            *password_target = Some(net.ssid);
                            password.clear();
                            *status_msg = None;
                        }
                        return Some(RefreshMode::Fast);
                    }
                }
                None
            }
            View::SystemTools { confirm_reboot, .. } => {
                if y >= TRANSFER_FOOTER_Y {
                    if let Some(ui::TocFooterAction::Back) = ui::toc_footer_at(x, y, 1) {
                        return self.handle_command(AppCommand::Back);
                    }
                    return None;
                }
                match ui::systools_action_at(x, y, confirm_reboot)? {
                    ui::SystemToolsAction::OpenWifi => self.handle_command(AppCommand::OpenWifi),
                    ui::SystemToolsAction::ToggleLanguage => {
                        self.handle_command(AppCommand::ToggleLanguage)
                    }
                    ui::SystemToolsAction::ToggleEcoMode => {
                        self.handle_command(AppCommand::ToggleEcoMode)
                    }
                    ui::SystemToolsAction::ToggleAutoWifiOff => {
                        self.handle_command(AppCommand::ToggleAutoWifiOff)
                    }
                    ui::SystemToolsAction::TogglePagePressLock => {
                        self.handle_command(AppCommand::TogglePagePressLock)
                    }
                    ui::SystemToolsAction::CyclePagePressSensitivity => {
                        self.handle_command(AppCommand::CyclePagePressSensitivity)
                    }
                    ui::SystemToolsAction::CycleHapticStrength => {
                        self.handle_command(AppCommand::CycleHapticStrength)
                    }
                    ui::SystemToolsAction::TimezoneMinus => {
                        self.handle_command(AppCommand::AdjustTimezone(-30))
                    }
                    ui::SystemToolsAction::TimezonePlus => {
                        self.handle_command(AppCommand::AdjustTimezone(30))
                    }
                    ui::SystemToolsAction::CycleStandbyMode => {
                        self.handle_command(AppCommand::CycleStandbyMode)
                    }
                    ui::SystemToolsAction::ClearCache => {
                        self.handle_command(AppCommand::ClearBookCache)
                    }
                    ui::SystemToolsAction::RequestReboot => {
                        self.handle_command(AppCommand::RequestReboot)
                    }
                    ui::SystemToolsAction::ConfirmReboot => {
                        self.handle_command(AppCommand::ConfirmReboot)
                    }
                    ui::SystemToolsAction::CancelReboot => {
                        if let View::SystemTools {
                            ref mut confirm_reboot,
                            ..
                        } = self.view
                        {
                            *confirm_reboot = false;
                        }
                        Some(RefreshMode::Fast)
                    }
                }
            }
            View::Reader {
                show_menu: false, ..
            } => {
                let (lx, ly, lw, lh) = if self.state.landscape {
                    (
                        y,
                        SCREEN_WIDTH.saturating_sub(1).saturating_sub(x),
                        SCREEN_HEIGHT,
                        SCREEN_WIDTH,
                    )
                } else {
                    (x, y, SCREEN_WIDTH, SCREEN_HEIGHT)
                };
                // Top-right corner toggles dog-ear bookmark.
                if lx >= lw.saturating_sub(124) && ly <= 124 {
                    return self.handle_command(AppCommand::ToggleBookmark);
                }
                // Tap an inline figure/illustration (excluding full-bleed comic pages) to inspect full-screen.
                if let Some(img) = self.pages[self.page_index].images.iter().find(|im| {
                    let full_bleed = im.width >= lw * 85 / 100 && im.height >= lh * 75 / 100;
                    !full_bleed
                        && (im.x..im.x + im.width).contains(&lx)
                        && (im.y..im.y + im.height).contains(&ly)
                }) {
                    self.view = View::ImageZoom {
                        block_index: img.block_index,
                        rotated: false,
                    };
                    return Some(RefreshMode::Full);
                }
                if ly >= lh.saturating_sub(92) {
                    return if self.state.footer_tap_cycles {
                        self.handle_command(AppCommand::CycleFooterMode)
                    } else {
                        None
                    };
                }
                let flip_horiz = self.state.left_handed ^ self.state.manga_rtl;
                match self.state.tap_zone_mode {
                    crate::storage::TapZoneMode::Standard => {
                        let left_zone = (lw as f32 * 0.28) as usize;
                        let right_zone = (lw as f32 * 0.72) as usize;
                        if lx < left_zone || lx > right_zone {
                            self.handle_command(if (lx > right_zone) != flip_horiz {
                                AppCommand::PageNext
                            } else {
                                AppCommand::PagePrev
                            })
                        } else {
                            self.handle_command(AppCommand::ToggleMenu)
                        }
                    }
                    crate::storage::TapZoneMode::OneHand => {
                        let top_mid = ly < (lh as f32 * 0.32) as usize
                            && lx >= (lw as f32 * 0.30) as usize
                            && lx <= (lw as f32 * 0.72) as usize;
                        if top_mid {
                            self.handle_command(AppCommand::ToggleMenu)
                        } else if ly < (lh as f32 * 0.50) as usize
                            && ((!flip_horiz && lx < (lw as f32 * 0.30) as usize)
                                || (flip_horiz && lx > (lw as f32 * 0.70) as usize))
                        {
                            self.handle_command(AppCommand::PagePrev)
                        } else {
                            self.handle_command(AppCommand::PageNext)
                        }
                    }
                    crate::storage::TapZoneMode::Vertical => {
                        if ly < (lh as f32 * 0.30) as usize {
                            self.handle_command(if self.state.left_handed {
                                AppCommand::PageNext
                            } else {
                                AppCommand::PagePrev
                            })
                        } else if ly < (lh as f32 * 0.60) as usize {
                            self.handle_command(AppCommand::ToggleMenu)
                        } else {
                            self.handle_command(if self.state.left_handed {
                                AppCommand::PagePrev
                            } else {
                                AppCommand::PageNext
                            })
                        }
                    }
                }
            }
            View::Reader {
                show_menu: true, ..
            } => {
                let hit = ui::menu_hit_at(x, y, self.menu_tab, self.can_jump_back());
                self.execute_menu_hit(hit)
            }
            View::ImageZoom {
                block_index,
                rotated,
            } => match ui::image_zoom_footer_at(x, y) {
                Some(ui::ImageZoomAction::Rotate) => {
                    self.view = View::ImageZoom {
                        block_index,
                        rotated: !rotated,
                    };
                    Some(RefreshMode::Full)
                }
                Some(ui::ImageZoomAction::Close) => {
                    self.view = View::Reader {
                        show_menu: false,
                        menu_selected: 0,
                    };
                    Some(RefreshMode::Full)
                }
                None => None,
            },
            View::ShelfSearch {
                ref query,
                selected,
            } => {
                let mut q = query.clone();
                if ui::toc_footer_at(x, y, 1) == Some(ui::TocFooterAction::Back) {
                    return self.handle_command(AppCommand::Back);
                }
                if (ui::SEARCH_QUERY_Y..ui::SEARCH_QUERY_Y + ui::SEARCH_QUERY_H).contains(&y)
                    && x >= SCREEN_WIDTH - HOME_MARGIN_X - 116
                {
                    q.clear();
                    self.view = View::ShelfSearch {
                        query: q,
                        selected: 0,
                    };
                    return Some(RefreshMode::Fast);
                }
                let matches = self.shelf_search_indices(&q);
                if let Some(slot) = ui::shelf_search_result_at(x, y, matches.len()) {
                    let shelf_idx = matches[slot];
                    self.view = View::Home {
                        selected: shelf_idx + 1,
                    };
                    return self.handle_command(AppCommand::Confirm);
                }
                if let Some(key) = ui::search_key_at(x, y) {
                    match key {
                        ui::SearchKey::Char(ch) => {
                            if q.chars().count() < 28 {
                                q.push(ch);
                            }
                            self.view = View::ShelfSearch {
                                query: q,
                                selected: 0,
                            };
                        }
                        ui::SearchKey::Space => {
                            if !q.is_empty() && q.chars().count() < 28 {
                                q.push(' ');
                            }
                            self.view = View::ShelfSearch {
                                query: q,
                                selected: 0,
                            };
                        }
                        ui::SearchKey::Backspace => {
                            q.pop();
                            self.view = View::ShelfSearch {
                                query: q,
                                selected: 0,
                            };
                        }
                        ui::SearchKey::Search => {
                            if let Some(&shelf_idx) = matches.get(selected) {
                                self.view = View::Home {
                                    selected: shelf_idx + 1,
                                };
                                return self.handle_command(AppCommand::Confirm);
                            }
                        }
                    }
                    return Some(RefreshMode::Fast);
                }
                None
            }
            View::ShelfActions { action, .. } => {
                let cmd = match ui::shelf_button_at(action, x, y)? {
                    ui::ShelfButton::Reset => AppCommand::ResetSelected,
                    ui::ShelfButton::Delete => AppCommand::DeleteSelected,
                    ui::ShelfButton::ToggleFinished => AppCommand::ToggleBookFinished,
                    ui::ShelfButton::Confirm => AppCommand::Confirm,
                    ui::ShelfButton::Cancel => AppCommand::Back,
                };
                self.handle_command(cmd)
            }
            View::Home { selected } => {
                if ui::home_quit_hit(x, y) {
                    return self.handle_command(AppCommand::Quit);
                }
                if ui::rect_contains(ui::home_search_btn_rect(), x, y) {
                    return self.handle_command(AppCommand::OpenShelfSearch);
                }
                if let Some(dock) = ui::home_dock_at(x, y) {
                    return self.handle_command(match dock {
                        ui::HomeDockAction::Transfer => AppCommand::OpenTransfer,
                        ui::HomeDockAction::Highlights => AppCommand::OpenHighlights,
                        ui::HomeDockAction::Files => AppCommand::OpenFiles,
                        ui::HomeDockAction::Standby => AppCommand::OpenStandby,
                        ui::HomeDockAction::VoyagerOs => AppCommand::OpenVoyagerOs,
                    });
                }
                if (HOME_CARD_Y..HOME_CARD_Y + HOME_CARD_H).contains(&y) {
                    self.view = View::Home { selected: 0 };
                    return self.handle_command(AppCommand::Confirm);
                }
                if (HOME_SHELF_TOP.saturating_sub(38)..HOME_SHELF_ROW_Y).contains(&y) {
                    let total_pages = self.home_total_pages();
                    if total_pages > 1 && x >= HOME_SHELF_NEXT_X {
                        return self.handle_command(AppCommand::ShelfPageNext);
                    }
                    if total_pages > 1 && x >= HOME_SHELF_PREV_X {
                        return self.handle_command(AppCommand::ShelfPagePrev);
                    }
                    let sort_x = ui::home_sort_x(total_pages);
                    if (sort_x..sort_x + ui::HOME_SORT_W).contains(&x) {
                        return self.handle_command(AppCommand::CycleShelfSort);
                    }
                    if ui::rect_contains(ui::home_view_btn_rect(total_pages), x, y) {
                        return self.handle_command(AppCommand::ToggleShelfView);
                    }
                    if ui::rect_contains(ui::home_filter_btn_rect(total_pages), x, y) {
                        return self.handle_command(AppCommand::CycleShelfFilter);
                    }
                    if !self.shelf_folders().is_empty()
                        && ui::rect_contains(ui::home_folder_btn_rect(total_pages), x, y)
                    {
                        return self.handle_command(AppCommand::CycleShelfFolder);
                    }
                    return None;
                }
                let filtered = self.filtered_shelf_indices();
                let total_shelf = 1 + filtered.len();
                if self.state.shelf_grid {
                    if let Some((slot, hit_manage)) = ui::home_grid_slot_at(x, y) {
                        let page = home_shelf_page(selected);
                        let global_idx = page * HOME_SHELF_PAGE_SIZE + slot;
                        if global_idx < total_shelf {
                            if global_idx < filtered.len() && hit_manage {
                                let shelf_idx = filtered[global_idx];
                                self.view = View::ShelfActions {
                                    selected: shelf_idx + 1,
                                    action: ui::ShelfAction::Choose,
                                };
                                return Some(RefreshMode::Fast);
                            }
                            let mapped = if global_idx < filtered.len() {
                                filtered[global_idx] + 1
                            } else {
                                self.shelf_books.len() + 1
                            };
                            self.view = View::Home { selected: mapped };
                            return self.handle_command(AppCommand::Confirm);
                        }
                    }
                    return None;
                }
                if (HOME_SHELF_ROW_Y..HOME_SHELF_ROW_Y + HOME_SHELF_PAGE_SIZE * HOME_SHELF_ROW_H)
                    .contains(&y)
                {
                    let row = (y - HOME_SHELF_ROW_Y) / HOME_SHELF_ROW_H;
                    let page = home_shelf_page(selected);
                    let global_idx = page * HOME_SHELF_PAGE_SIZE + row;
                    if global_idx < total_shelf {
                        if global_idx < filtered.len() && x >= ui::HOME_MANAGE_X {
                            let shelf_idx = filtered[global_idx];
                            self.view = View::ShelfActions {
                                selected: shelf_idx + 1,
                                action: ui::ShelfAction::Choose,
                            };
                            return Some(RefreshMode::Fast);
                        }
                        let mapped = if global_idx < filtered.len() {
                            filtered[global_idx] + 1
                        } else {
                            self.shelf_books.len() + 1
                        };
                        self.view = View::Home { selected: mapped };
                        return self.handle_command(AppCommand::Confirm);
                    }
                }
                None
            }
            View::Toc { selected } => {
                let visible = self.visible_toc_rows();
                let has_hierarchy = self.book.has_toc_hierarchy();
                let has_aux = self.book.toc_has_auxiliary_rows();
                let layout = ui::toc_header_layout(has_hierarchy, has_aux);
                let (row_y0, row_h) = ui::toc_row_metrics(has_hierarchy);
                if ui::rect_contains(layout.jump_rect, x, y) {
                    return self.handle_command(AppCommand::OpenTocJump);
                }
                if ui::rect_contains(layout.search_rect, x, y) {
                    return self.handle_command(AppCommand::OpenSearch);
                }
                if let Some(ar) = layout.aux_rect
                    && ui::rect_contains(ar, x, y)
                {
                    return self.handle_command(AppCommand::ToggleTocHideAux);
                }
                if let Some(fr) = layout.fold_rect
                    && ui::rect_contains(fr, x, y)
                {
                    let next_sel = self.toggle_all_toc_sections(selected);
                    self.view = View::Toc { selected: next_sel };
                    return Some(RefreshMode::Fast);
                }
                if has_hierarchy
                    && (ui::TOC_BREADCRUMB_Y..ui::TOC_BREADCRUMB_Y + ui::TOC_BREADCRUMB_H)
                        .contains(&y)
                    && (HOME_MARGIN_X..SCREEN_WIDTH - HOME_MARGIN_X).contains(&x)
                {
                    let page_start = (selected / TOC_MAX_ROWS) * TOC_MAX_ROWS;
                    if let Some(&first_ch) = visible.get(page_start)
                        && let Some(parent_idx) = self.book.toc_parent_of(first_ch)
                    {
                        let next_sel = self.toggle_toc_section(parent_idx);
                        self.view = View::Toc { selected: next_sel };
                        return Some(RefreshMode::Fast);
                    }
                    return None;
                }
                if (row_y0..row_y0 + TOC_MAX_ROWS * row_h).contains(&y)
                    && (HOME_MARGIN_X..SCREEN_WIDTH - HOME_MARGIN_X).contains(&x)
                {
                    let page_start = (selected / TOC_MAX_ROWS) * TOC_MAX_ROWS;
                    let vis_idx = page_start + (y - row_y0) / row_h;
                    if let Some(&ch_idx) = visible.get(vis_idx) {
                        if self.book.toc_child_count(ch_idx) > 0 {
                            let is_collapsed = self.toc_collapsed.contains(&ch_idx);
                            let hit_toggle_pill =
                                x >= SCREEN_WIDTH - HOME_MARGIN_X - ui::TOC_ROW_TOGGLE_W - 12;
                            let indent = if self.book.chapters[ch_idx].toc_level > 0 {
                                42
                            } else {
                                0
                            };
                            let hit_left_arrow = x < HOME_MARGIN_X + indent + 68;
                            if is_collapsed || hit_toggle_pill || hit_left_arrow {
                                let next_sel = self.toggle_toc_section(ch_idx);
                                self.view = View::Toc { selected: next_sel };
                                return Some(RefreshMode::Fast);
                            }
                        }
                        self.view = View::Toc { selected: vis_idx };
                        return self.handle_command(AppCommand::Confirm);
                    }
                }
                let strip_x = HOME_MARGIN_X + 150;
                let strip_w = (SCREEN_WIDTH - HOME_MARGIN_X).saturating_sub(strip_x);
                if (TOC_SCRUB_Y..TOC_SCRUB_Y + TOC_SCRUB_H).contains(&y)
                    && x >= strip_x
                    && x <= SCREEN_WIDTH - HOME_MARGIN_X
                {
                    let idx = (((x - strip_x) * TOC_SCRUB_STOPS.len()) / strip_w.max(1))
                        .min(TOC_SCRUB_STOPS.len() - 1);
                    return self.handle_command(AppCommand::JumpPercent(TOC_SCRUB_STOPS[idx]));
                }
                let total_toc_pages = visible.len().max(1).div_ceil(TOC_MAX_ROWS);
                if let Some(foot) = ui::toc_footer_at(x, y, total_toc_pages) {
                    return match foot {
                        ui::TocFooterAction::Back => self.handle_command(AppCommand::Back),
                        ui::TocFooterAction::NextPage => {
                            let next =
                                (selected + TOC_MAX_ROWS).min(visible.len().saturating_sub(1));
                            self.view = View::Toc { selected: next };
                            Some(RefreshMode::Fast)
                        }
                        ui::TocFooterAction::PrevPage => {
                            let prev = selected.saturating_sub(TOC_MAX_ROWS);
                            self.view = View::Toc { selected: prev };
                            Some(RefreshMode::Fast)
                        }
                    };
                }
                None
            }
            View::TocJump { .. } => {
                if ui::toc_footer_at(x, y, 1) == Some(ui::TocFooterAction::Back) {
                    return self.handle_command(AppCommand::Back);
                }
                if let Some(key) = ui::keypad_key_at(x, y) {
                    return self.handle_command(AppCommand::KeypadInput(key));
                }
                None
            }
            View::Search {
                ref query,
                ref keywords,
                ref hits,
                selected,
                keyboard_open,
            } => {
                let mut query = query.clone();
                let keywords = keywords.clone();
                let mut hits = hits.clone();
                let per_page = ui::search_results_per_page(keyboard_open);
                let total_pages = hits.len().max(1).div_ceil(per_page);

                if let Some(action) = ui::search_header_at(x, y) {
                    match action {
                        ui::SearchHeaderAction::Clear => {
                            query.clear();
                            hits.clear();
                            self.view = View::Search {
                                query,
                                keywords,
                                hits,
                                selected: 0,
                                keyboard_open: true,
                            };
                        }
                        ui::SearchHeaderAction::ToggleKeyboard => {
                            self.view = View::Search {
                                query,
                                keywords,
                                hits,
                                selected,
                                keyboard_open: !keyboard_open,
                            };
                        }
                    }
                    return Some(RefreshMode::Fast);
                }
                if let Some(chip_idx) = ui::search_chip_at(x, y, keywords.len()) {
                    query = keywords[chip_idx].clone();
                    hits = if query == "图表" {
                        self.book.extract_figures_and_tables(40)
                    } else {
                        self.book.search(&query, 40)
                    };
                    self.view = View::Search {
                        query,
                        keywords,
                        hits,
                        selected: 0,
                        keyboard_open: false,
                    };
                    return Some(RefreshMode::Fast);
                }
                if keyboard_open && let Some(key) = ui::search_key_at(x, y) {
                    match key {
                        ui::SearchKey::Char(ch) => {
                            if query.chars().count() < 28 {
                                query.push(ch);
                                hits = self.book.search(&query, 40);
                            }
                            self.view = View::Search {
                                query,
                                keywords,
                                hits,
                                selected: 0,
                                keyboard_open: true,
                            };
                        }
                        ui::SearchKey::Space => {
                            if !query.is_empty() && query.chars().count() < 28 {
                                query.push(' ');
                                hits = self.book.search(&query, 40);
                            }
                            self.view = View::Search {
                                query,
                                keywords,
                                hits,
                                selected: 0,
                                keyboard_open: true,
                            };
                        }
                        ui::SearchKey::Backspace => {
                            query.pop();
                            hits = if query.trim().is_empty() {
                                Vec::new()
                            } else {
                                self.book.search(&query, 40)
                            };
                            self.view = View::Search {
                                query,
                                keywords,
                                hits,
                                selected: 0,
                                keyboard_open: true,
                            };
                        }
                        ui::SearchKey::Search => {
                            hits = self.book.search(&query, 40);
                            self.view = View::Search {
                                query,
                                keywords,
                                hits,
                                selected: 0,
                                keyboard_open: false,
                            };
                        }
                    }
                    return Some(RefreshMode::Fast);
                }
                if let Some(slot) = ui::search_result_at(x, y, keyboard_open, hits.len()) {
                    let safe_sel = if hits.is_empty() {
                        0
                    } else {
                        selected.min(hits.len() - 1)
                    };
                    let page_start = (safe_sel / per_page) * per_page;
                    let idx = page_start + slot;
                    if let Some(hit) = hits.get(idx).cloned() {
                        self.push_jump_history();
                        self.jump_to_chapter(hit.chapter_index, 0);
                        let target_page = self
                            .pages
                            .iter()
                            .position(|p| {
                                p.paragraphs
                                    .iter()
                                    .any(|r| r.block_index == hit.block_index)
                            })
                            .unwrap_or(0);
                        self.page_index = target_page;
                        self.persist_progress();
                        self.view = View::Reader {
                            show_menu: false,
                            menu_selected: 0,
                        };
                        return Some(RefreshMode::Full);
                    }
                }
                if let Some(foot) = ui::toc_footer_at(x, y, total_pages) {
                    return match foot {
                        ui::TocFooterAction::Back => self.handle_command(AppCommand::Back),
                        ui::TocFooterAction::NextPage if !hits.is_empty() => {
                            self.view = View::Search {
                                query,
                                keywords,
                                hits,
                                selected: (selected + per_page).min(selected + per_page),
                                keyboard_open,
                            };
                            if let View::Search {
                                ref hits,
                                ref mut selected,
                                ..
                            } = self.view
                            {
                                *selected = (*selected).min(hits.len().saturating_sub(1));
                            }
                            Some(RefreshMode::Fast)
                        }
                        ui::TocFooterAction::PrevPage if !hits.is_empty() => {
                            self.view = View::Search {
                                query,
                                keywords,
                                hits,
                                selected: selected.saturating_sub(per_page),
                                keyboard_open,
                            };
                            Some(RefreshMode::Fast)
                        }
                        _ => None,
                    };
                }
                None
            }
            View::FontPicker { selected } => {
                if (ui::FONT_ROW_Y..ui::FONT_ROW_Y + ui::FONT_MAX_ROWS * ui::FONT_ROW_H)
                    .contains(&y)
                {
                    let page_start = (selected / ui::FONT_MAX_ROWS) * ui::FONT_MAX_ROWS;
                    let target = page_start + (y - ui::FONT_ROW_Y) / ui::FONT_ROW_H;
                    if target < self.available_fonts.len() {
                        return self.handle_command(AppCommand::SelectFont(target));
                    }
                }
                let total_pages = self
                    .available_fonts
                    .len()
                    .max(1)
                    .div_ceil(ui::FONT_MAX_ROWS);
                if let Some(foot) = ui::toc_footer_at(x, y, total_pages) {
                    return match foot {
                        ui::TocFooterAction::Back => self.handle_command(AppCommand::Back),
                        ui::TocFooterAction::NextPage => {
                            let next = (selected + ui::FONT_MAX_ROWS)
                                .min(self.available_fonts.len().saturating_sub(1));
                            self.view = View::FontPicker { selected: next };
                            Some(RefreshMode::Fast)
                        }
                        ui::TocFooterAction::PrevPage => {
                            let prev = selected.saturating_sub(ui::FONT_MAX_ROWS);
                            self.view = View::FontPicker { selected: prev };
                            Some(RefreshMode::Fast)
                        }
                    };
                }
                None
            }
            View::Dictionary { ref terms, .. } => {
                if ui::toc_footer_at(x, y, 1) == Some(ui::TocFooterAction::Back) {
                    return self.handle_command(AppCommand::Back);
                }
                if let Some(idx) = ui::dict_term_at(x, y, terms.len()) {
                    let word = terms[idx].clone();
                    let terms_clone = terms.clone();
                    let dict_dir = crate::dict::default_dicts_dir(&self.base_dir);
                    let has_dicts = !crate::dict::discover_dicts(&dict_dir).is_empty();
                    let hits = if has_dicts {
                        crate::dict::lookup_in_dir(&dict_dir, &word, 5)
                    } else {
                        Vec::new()
                    };
                    self.view = View::Dictionary {
                        terms: terms_clone,
                        selected: idx,
                        hits,
                        has_dicts,
                    };
                    return Some(RefreshMode::Fast);
                }
                None
            }
            View::Files {
                tab,
                selected,
                confirm_delete,
                ..
            } => {
                if confirm_delete {
                    return match ui::shelf_button_at(ui::ShelfAction::Delete, x, y) {
                        Some(ui::ShelfButton::Confirm) => self.handle_command(AppCommand::Confirm),
                        Some(ui::ShelfButton::Cancel) => self.handle_command(AppCommand::Back),
                        _ => None,
                    };
                }
                if (ui::FILES_TAB_Y..ui::FILES_TAB_Y + ui::FILES_TAB_H).contains(&y) {
                    for (idx, next_tab) in ui::FileTab::ALL.into_iter().enumerate() {
                        let (tx, tw) = ui::files_tab_rect(idx);
                        if (tx..tx + tw).contains(&x) {
                            self.view = View::Files {
                                tab: next_tab,
                                selected: 0,
                                confirm_delete: false,
                                status_msg: None,
                            };
                            return Some(RefreshMode::Fast);
                        }
                    }
                    return None;
                }
                if y >= TRANSFER_FOOTER_Y {
                    let entries = self.list_tab_files(tab);
                    let total_pages = entries.len().div_ceil(ui::FILES_PER_PAGE).max(1);
                    if let Some(foot) = ui::toc_footer_at(x, y, total_pages) {
                        return match foot {
                            ui::TocFooterAction::Back => self.handle_command(AppCommand::Back),
                            ui::TocFooterAction::PrevPage => {
                                self.handle_command(AppCommand::ShelfPagePrev)
                            }
                            ui::TocFooterAction::NextPage => {
                                self.handle_command(AppCommand::ShelfPageNext)
                            }
                        };
                    }
                    return None;
                }
                let entries = self.list_tab_files(tab);
                if !entries.is_empty()
                    && (ui::FILES_ROW_Y..ui::FILES_ROW_Y + ui::FILES_PER_PAGE * ui::FILES_ROW_H)
                        .contains(&y)
                {
                    let safe_sel = selected.min(entries.len() - 1);
                    let page_start = (safe_sel / ui::FILES_PER_PAGE) * ui::FILES_PER_PAGE;
                    let target = page_start + (y - ui::FILES_ROW_Y) / ui::FILES_ROW_H;
                    if target < entries.len() {
                        if x >= ui::FILES_DEL_X {
                            self.view = View::Files {
                                tab,
                                selected: target,
                                confirm_delete: false,
                                status_msg: None,
                            };
                            return self.handle_command(AppCommand::DeleteSelected);
                        }
                        self.view = View::Files {
                            tab,
                            selected: target,
                            confirm_delete: false,
                            status_msg: None,
                        };
                        return self.handle_command(AppCommand::Confirm);
                    }
                }
                None
            }
            View::Highlights {
                selected,
                return_to_home,
            } => {
                if ui::rect_contains(ui::HIGHLIGHTS_SCOPE_RECT, x, y) {
                    return self.handle_command(AppCommand::ToggleHighlightsScope);
                }
                if let Some(next_tab) = ui::highlights_tab_at(x, y) {
                    self.highlights_tab = next_tab;
                    self.view = View::Highlights {
                        selected: 0,
                        return_to_home,
                    };
                    return Some(RefreshMode::Fast);
                }
                let total = match self.highlights_tab {
                    ui::HighlightsTab::Highlights => self.visible_highlight_indices().len(),
                    ui::HighlightsTab::Bookmarks => self.visible_bookmark_indices().len(),
                };
                let total_pages = total.div_ceil(HIGHLIGHTS_PER_PAGE).max(1);
                if let Some(foot) = ui::highlights_footer_at(x, y, total_pages) {
                    return match foot {
                        ui::TocFooterAction::Back => self.handle_command(AppCommand::Back),
                        ui::TocFooterAction::NextPage if total > 0 => {
                            self.view = View::Highlights {
                                selected: (selected + HIGHLIGHTS_PER_PAGE).min(total - 1),
                                return_to_home,
                            };
                            Some(RefreshMode::Fast)
                        }
                        ui::TocFooterAction::PrevPage if total > 0 => {
                            self.view = View::Highlights {
                                selected: selected.saturating_sub(HIGHLIGHTS_PER_PAGE),
                                return_to_home,
                            };
                            Some(RefreshMode::Fast)
                        }
                        _ => None,
                    };
                }
                if total > 0
                    && (HIGHLIGHT_CARD_Y..HIGHLIGHT_CARD_Y + HIGHLIGHTS_PER_PAGE * HIGHLIGHT_CARD_H)
                        .contains(&y)
                {
                    let safe_sel = selected.min(total - 1);
                    let page_start = (safe_sel / HIGHLIGHTS_PER_PAGE) * HIGHLIGHTS_PER_PAGE;
                    let slot = (y - HIGHLIGHT_CARD_Y) / HIGHLIGHT_CARD_H;
                    let target = page_start + slot;
                    if target < total {
                        let local_y = (y - HIGHLIGHT_CARD_Y) % HIGHLIGHT_CARD_H;
                        if target == safe_sel
                            && (HIGHLIGHT_DEL_X..SCREEN_WIDTH - HOME_MARGIN_X).contains(&x)
                            && (HIGHLIGHT_CARD_H - 64..HIGHLIGHT_CARD_H - 16).contains(&local_y)
                        {
                            return self.handle_command(AppCommand::DeleteSelected);
                        }
                        self.view = View::Highlights {
                            selected: target,
                            return_to_home,
                        };
                        return self.handle_command(AppCommand::Confirm);
                    }
                }
                None
            }
        }
    }

    pub fn handle_command(&mut self, cmd: AppCommand) -> Option<RefreshMode> {
        if cmd != AppCommand::ForceFullRefresh {
            self.hud_toast = None;
        }
        let on_shelf = matches!(self.view, View::Home { .. } | View::ShelfActions { .. });
        let refresh = self.dispatch_command(cmd);
        if !on_shelf && matches!(self.view, View::Home { .. }) {
            self.state.sort_shelf(&mut self.shelf_books);
        }
        refresh
    }

    fn dispatch_command(&mut self, cmd: AppCommand) -> Option<RefreshMode> {
        if cmd == AppCommand::Quit {
            self.stop_transfer_server();
            self.persist_state();
            self.should_quit = true;
            return None;
        }

        if matches!(self.view, View::Reader { .. }) {
            match cmd {
                AppCommand::AdjustLineSpacing(delta) => {
                    self.state.line_spacing_delta = self
                        .state
                        .line_spacing_delta
                        .saturating_add(delta)
                        .clamp(-5, 8);
                    self.repaginate_preserving_ratio();
                }
                AppCommand::CyclePageMargin => {
                    self.state.page_margin = self.state.page_margin.next();
                    self.repaginate_preserving_ratio();
                }
                AppCommand::CycleFullRefresh => {
                    self.state.full_refresh_every = match self.state.full_refresh_every {
                        6 => 10,
                        10 => 15,
                        15 => 0,
                        _ => 6,
                    };
                    self.turn_policy = PageTurnPolicy::new(self.state.full_refresh_every);
                }
                AppCommand::ToggleLeftHanded => self.state.left_handed = !self.state.left_handed,
                AppCommand::ToggleLandscape => {
                    self.state.landscape = !self.state.landscape;
                    self.repaginate_preserving_ratio();
                    self.persist_progress();
                    return Some(RefreshMode::Full);
                }
                AppCommand::ToggleAutoCrop => {
                    self.state.auto_crop_margins = !self.state.auto_crop_margins;
                    self.repaginate_preserving_ratio();
                    self.persist_progress();
                    return Some(RefreshMode::Full);
                }
                AppCommand::ToggleComicSplitSpreads => {
                    self.state.comic_split_spreads = !self.state.comic_split_spreads;
                    self.repaginate_preserving_ratio();
                    self.persist_progress();
                    return Some(RefreshMode::Full);
                }
                AppCommand::ToggleMangaRtl => {
                    self.state.manga_rtl = !self.state.manga_rtl;
                    self.repaginate_preserving_ratio();
                    self.persist_progress();
                    return Some(RefreshMode::Full);
                }
                AppCommand::ToggleFooterTapCycles => {
                    self.state.footer_tap_cycles = !self.state.footer_tap_cycles;
                }
                _ => return self.dispatch_view_command(cmd),
            }
            self.persist_state();
            return Some(RefreshMode::Full);
        }
        self.dispatch_view_command(cmd)
    }

    fn dispatch_view_command(&mut self, cmd: AppCommand) -> Option<RefreshMode> {
        match self.view {
            View::SelectParagraph { selected } => {
                let regions = &self.pages[self.page_index].paragraphs;
                let n = regions.len();
                match cmd {
                    AppCommand::PageNext | AppCommand::PagePrev if n > 0 => {
                        let selected = if cmd == AppCommand::PageNext {
                            (selected + 1) % n
                        } else {
                            (selected + n - 1) % n
                        };
                        self.select_sentence = None;
                        self.view = View::SelectParagraph { selected };
                        return Some(RefreshMode::Fast);
                    }
                    AppCommand::Confirm | AppCommand::SaveBookmark => {
                        let region = regions.get(selected)?;
                        let chapter = &self.book.chapters[self.chapter_index];
                        let full = chapter.blocks.get(region.block_index)?.plain_text()?;
                        let excerpt = if let Some(sidx) = self.select_sentence {
                            layout::split_sentences(&full)
                                .get(sidx)
                                .cloned()
                                .unwrap_or(full)
                        } else {
                            full
                        };
                        self.state.add_highlight_block(
                            &self.book_id,
                            &self.book.title,
                            &chapter.title,
                            self.chapter_index,
                            self.page_index,
                            Some(region.block_index),
                            excerpt,
                        );
                        self.select_sentence = None;
                        self.persist_state();
                    }
                    AppCommand::LookupSelected => {
                        let region = regions.get(selected)?;
                        let chapter = &self.book.chapters[self.chapter_index];
                        let excerpt = chapter.blocks.get(region.block_index)?.plain_text()?;
                        let terms = crate::dict::extract_lookup_terms(&excerpt, 12);
                        let dict_dir = crate::dict::default_dicts_dir(&self.base_dir);
                        let has_dicts = !crate::dict::discover_dicts(&dict_dir).is_empty();
                        let hits = if has_dicts {
                            terms
                                .first()
                                .map(|w| crate::dict::lookup_in_dir(&dict_dir, w, 5))
                                .unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        self.view = View::Dictionary {
                            terms,
                            selected: 0,
                            hits,
                            has_dicts,
                        };
                        return Some(RefreshMode::Full);
                    }
                    AppCommand::SearchSelected => {
                        let region = regions.get(selected)?;
                        let chapter = &self.book.chapters[self.chapter_index];
                        let excerpt = chapter.blocks.get(region.block_index)?.plain_text()?;
                        let terms = crate::dict::extract_lookup_terms(&excerpt, 8);
                        let query = terms.first().cloned().unwrap_or_default();
                        let hits = if query.is_empty() {
                            Vec::new()
                        } else {
                            self.book.search(&query, 40)
                        };
                        self.view = View::Search {
                            query,
                            keywords: terms,
                            hits,
                            selected: 0,
                            keyboard_open: false,
                        };
                        return Some(RefreshMode::Full);
                    }
                    AppCommand::Back | AppCommand::ToggleMenu => {
                        self.select_sentence = None;
                    }
                    _ => return None,
                }
                self.select_sentence = None;
                self.view = View::Reader {
                    show_menu: false,
                    menu_selected: 0,
                };
                Some(RefreshMode::Partial)
            }
            View::ImageZoom { .. } => match cmd {
                AppCommand::Back | AppCommand::Confirm | AppCommand::ToggleMenu => {
                    self.view = View::Reader {
                        show_menu: false,
                        menu_selected: 0,
                    };
                    Some(RefreshMode::Full)
                }
                _ => None,
            },
            View::ShelfSearch { .. } => match cmd {
                AppCommand::Back | AppCommand::ToggleMenu => {
                    self.view = View::Home { selected: 0 };
                    Some(RefreshMode::Full)
                }
                _ => None,
            },
            View::ConfirmHandoff {
                return_to_home,
                ref script_path,
            } => {
                let has_script = script_path.is_some();
                match cmd {
                    AppCommand::Confirm if has_script => {
                        self.stop_transfer_server();
                        self.persist_state();
                        self.handoff_voyageros = true;
                        self.should_quit = true;
                        None
                    }
                    AppCommand::Confirm | AppCommand::Back | AppCommand::ToggleMenu => {
                        self.view = if return_to_home {
                            View::Home { selected: 0 }
                        } else {
                            View::Reader {
                                show_menu: false,
                                menu_selected: 0,
                            }
                        };
                        Some(RefreshMode::Full)
                    }
                    _ => None,
                }
            }
            View::Transfer { return_to_home } => match cmd {
                AppCommand::Back | AppCommand::ToggleMenu | AppCommand::Confirm => {
                    self.stop_transfer_server();
                    self.view = if return_to_home {
                        View::Home { selected: 0 }
                    } else {
                        View::Reader {
                            show_menu: false,
                            menu_selected: 0,
                        }
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenHome => {
                    self.stop_transfer_server();
                    self.view = View::Home { selected: 0 };
                    Some(RefreshMode::Full)
                }
                AppCommand::ToggleWifi => {
                    let currently_on =
                        self.wifi_status.enabled == Some(true) || self.wifi_status.connected;
                    let _ = crate::transfer::set_wifi_enabled(!currently_on);
                    #[cfg(target_os = "linux")]
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    self.stop_transfer_server();
                    self.ensure_transfer_server();
                    Some(RefreshMode::Full)
                }
                AppCommand::RefreshTransferNet => {
                    self.stop_transfer_server();
                    self.ensure_transfer_server();
                    Some(RefreshMode::Full)
                }
                AppCommand::ToggleInvert => {
                    self.state.inverted = !self.state.inverted;
                    // Persist once the HTTP writer has stopped.
                    Some(RefreshMode::Full)
                }
                _ => None,
            },
            View::Files {
                tab,
                selected,
                confirm_delete,
                ..
            } => {
                let entries = self.list_tab_files(tab);
                let total = entries.len();
                match cmd {
                    AppCommand::Back | AppCommand::ToggleMenu => {
                        if confirm_delete {
                            self.view = View::Files {
                                tab,
                                selected,
                                confirm_delete: false,
                                status_msg: None,
                            };
                            Some(RefreshMode::Fast)
                        } else {
                            self.view = View::Home { selected: 0 };
                            Some(RefreshMode::Full)
                        }
                    }
                    AppCommand::OpenHome => {
                        self.view = View::Home { selected: 0 };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::PageNext if !confirm_delete && total > 0 => {
                        self.view = View::Files {
                            tab,
                            selected: (selected.min(total - 1) + 1) % total,
                            confirm_delete: false,
                            status_msg: None,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::PagePrev if !confirm_delete && total > 0 => {
                        let cur = selected.min(total - 1);
                        self.view = View::Files {
                            tab,
                            selected: if cur == 0 { total - 1 } else { cur - 1 },
                            confirm_delete: false,
                            status_msg: None,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::ShelfPageNext if !confirm_delete && total > ui::FILES_PER_PAGE => {
                        let pages = total.div_ceil(ui::FILES_PER_PAGE);
                        let cur_page = selected.min(total - 1) / ui::FILES_PER_PAGE;
                        let next_page = (cur_page + 1) % pages;
                        self.view = View::Files {
                            tab,
                            selected: next_page * ui::FILES_PER_PAGE,
                            confirm_delete: false,
                            status_msg: None,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::ShelfPagePrev if !confirm_delete && total > ui::FILES_PER_PAGE => {
                        let pages = total.div_ceil(ui::FILES_PER_PAGE);
                        let cur_page = selected.min(total - 1) / ui::FILES_PER_PAGE;
                        let prev_page = if cur_page == 0 {
                            pages - 1
                        } else {
                            cur_page - 1
                        };
                        self.view = View::Files {
                            tab,
                            selected: prev_page * ui::FILES_PER_PAGE,
                            confirm_delete: false,
                            status_msg: None,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::DeleteSelected if total > 0 => {
                        let safe = selected.min(total - 1);
                        if !entries[safe].writable {
                            self.view = View::Files {
                                tab,
                                selected: safe,
                                confirm_delete: false,
                                status_msg: Some("原厂目录只读，请勿在此删除"),
                            };
                        } else {
                            self.view = View::Files {
                                tab,
                                selected: safe,
                                confirm_delete: true,
                                status_msg: None,
                            };
                        }
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::Confirm if total > 0 => {
                        let safe = selected.min(total - 1);
                        let entry = entries[safe].clone();
                        if confirm_delete {
                            self.delete_file_entry(tab, safe, entry)
                        } else {
                            self.activate_file_entry(tab, safe, entry)
                        }
                    }
                    _ => None,
                }
            }
            View::Highlights {
                selected,
                return_to_home,
            } => {
                if cmd == AppCommand::ToggleHighlightsScope {
                    self.state.highlights_current_book_only =
                        !self.state.highlights_current_book_only;
                    self.view = View::Highlights {
                        selected: 0,
                        return_to_home,
                    };
                    self.persist_state();
                    return Some(RefreshMode::Fast);
                }
                let vis_h = self.visible_highlight_indices();
                let vis_b = self.visible_bookmark_indices();
                let total = match self.highlights_tab {
                    ui::HighlightsTab::Highlights => vis_h.len(),
                    ui::HighlightsTab::Bookmarks => vis_b.len(),
                };
                match cmd {
                    AppCommand::PageNext if total > 0 => {
                        self.view = View::Highlights {
                            selected: (selected + 1) % total,
                            return_to_home,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::PagePrev if total > 0 => {
                        let prev = if selected == 0 {
                            total - 1
                        } else {
                            selected - 1
                        };
                        self.view = View::Highlights {
                            selected: prev,
                            return_to_home,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::Confirm if total > 0 => {
                        let safe_sel = selected.min(total - 1);
                        let cache_dir = self.base_dir.join("cache");
                        match self.highlights_tab {
                            ui::HighlightsTab::Highlights => {
                                let real_idx = vis_h[total - 1 - safe_sel];
                                let h = self.state.highlights[real_idx].clone();
                                if !h.book_id.is_empty() && h.book_id != self.book_id {
                                    if h.book_id == "demo" {
                                        self.open_book(Book::demo(), "demo".to_string());
                                    } else if let Ok(book) =
                                        Book::from_file_cached(Path::new(&h.book_id), &cache_dir)
                                    {
                                        self.open_book(book, h.book_id);
                                    } else {
                                        return None;
                                    }
                                } else {
                                    self.push_jump_history();
                                }
                                self.jump_to_chapter(h.chapter_index, h.page_index);
                            }
                            ui::HighlightsTab::Bookmarks => {
                                let real_idx = vis_b[total - 1 - safe_sel];
                                let b = self.state.bookmarks[real_idx].clone();
                                if !b.book_id.is_empty() && b.book_id != self.book_id {
                                    if b.book_id == "demo" {
                                        self.open_book(Book::demo(), "demo".to_string());
                                    } else if let Ok(book) =
                                        Book::from_file_cached(Path::new(&b.book_id), &cache_dir)
                                    {
                                        self.open_book(book, b.book_id);
                                    } else {
                                        return None;
                                    }
                                } else {
                                    self.push_jump_history();
                                }
                                self.jump_to_chapter(b.chapter_index, b.page_index);
                            }
                        }
                        self.view = View::Reader {
                            show_menu: false,
                            menu_selected: 0,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::DeleteSelected if total > 0 => {
                        let safe_sel = selected.min(total - 1);
                        let next_total = match self.highlights_tab {
                            ui::HighlightsTab::Highlights => {
                                let real_idx = vis_h[total - 1 - safe_sel];
                                self.state.remove_highlight(real_idx);
                                self.visible_highlight_indices().len()
                            }
                            ui::HighlightsTab::Bookmarks => {
                                let real_idx = vis_b[total - 1 - safe_sel];
                                self.state.remove_bookmark_at(real_idx);
                                self.visible_bookmark_indices().len()
                            }
                        };
                        self.persist_state();
                        let next_sel = if next_total == 0 {
                            0
                        } else {
                            safe_sel.min(next_total - 1)
                        };
                        self.view = View::Highlights {
                            selected: next_sel,
                            return_to_home,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::Back | AppCommand::ToggleMenu => {
                        self.view = if return_to_home {
                            View::Home { selected: 0 }
                        } else {
                            View::Reader {
                                show_menu: false,
                                menu_selected: 0,
                            }
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::OpenHome => {
                        self.view = View::Home { selected: 0 };
                        Some(RefreshMode::Full)
                    }
                    _ => None,
                }
            }
            View::Standby { return_to_home } => match cmd {
                AppCommand::PageNext
                | AppCommand::PagePrev
                | AppCommand::Confirm
                | AppCommand::Back
                | AppCommand::ToggleMenu => Some(self.wake_from_standby(return_to_home)),
                AppCommand::OpenHome => {
                    let _ = self.wake_from_standby(true);
                    Some(RefreshMode::Full)
                }
                AppCommand::CycleStandbyMode => {
                    self.state.standby_mode = self.state.standby_mode.next();
                    self.persist_state();
                    Some(RefreshMode::Full)
                }
                AppCommand::ToggleInvert => {
                    self.state.inverted = !self.state.inverted;
                    self.persist_state();
                    Some(RefreshMode::Full)
                }
                _ => None,
            },
            View::Wifi { return_to_menu, .. } => match cmd {
                AppCommand::Back | AppCommand::ToggleMenu => {
                    if return_to_menu {
                        self.view = View::Reader {
                            show_menu: true,
                            menu_selected: 0,
                        };
                    } else {
                        let (cache_files, cache_bytes) =
                            crate::storage::cache_dir_stats(&self.base_dir);
                        let free_mb = crate::storage::storage_free_mb(&self.base_dir);
                        self.view = View::SystemTools {
                            confirm_reboot: false,
                            status_msg: None,
                            cache_files,
                            cache_bytes,
                            free_mb,
                            return_to_menu: true,
                        };
                    }
                    Some(RefreshMode::Full)
                }
                AppCommand::ToggleAutoWifiOff => {
                    self.state.auto_wifi_off = !self.state.auto_wifi_off;
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                _ => None,
            },
            View::SystemTools { return_to_menu, .. } => match cmd {
                AppCommand::Back | AppCommand::ToggleMenu => {
                    self.view = if return_to_menu {
                        View::Reader {
                            show_menu: true,
                            menu_selected: 0,
                        }
                    } else {
                        View::Home { selected: 0 }
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenWifi => {
                    self.open_wifi_view(false);
                    Some(RefreshMode::Full)
                }
                AppCommand::ToggleLanguage => {
                    self.state.ui_lang = self.state.ui_lang.toggle();
                    self.persist_state();
                    Some(RefreshMode::Full)
                }
                AppCommand::ToggleEcoMode => {
                    self.toggle_eco_mode();
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleAutoWifiOff => {
                    self.state.auto_wifi_off = !self.state.auto_wifi_off;
                    if self.state.auto_wifi_off {
                        self.device_status.wifi_enabled = Some(false);
                        self.pending_wifi_enabled = Some(false);
                    }
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::TogglePagePressLock => {
                    let next = !self.state.pagepress_locked;
                    self.state.pagepress_locked = next;
                    self.pending_pagepress_locked = Some(next);
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::CyclePagePressSensitivity => {
                    let next = self.state.pagepress_sensitivity.next();
                    self.state.pagepress_sensitivity = next;
                    self.pending_pagepress_sensitivity = Some(next);
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::CycleHapticStrength => {
                    let next = self.state.effective_haptic_strength().next();
                    self.state.set_haptic_strength(next);
                    self.pending_haptic_strength = Some(next);
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::AdjustTimezone(delta_mins) => {
                    let cur = crate::storage::effective_tz_offset_mins();
                    let next = (cur + delta_mins).clamp(-720, 840);
                    self.state.tz_offset_mins = Some(next);
                    crate::storage::set_tz_offset_mins(Some(next));
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::CycleStandbyMode => {
                    self.state.standby_mode = self.state.standby_mode.next();
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::ClearBookCache => {
                    let (removed, freed) = crate::storage::clear_folio_cache(&self.base_dir);
                    self.shelf_thumbs.clear();
                    let (cache_files, cache_bytes) =
                        crate::storage::cache_dir_stats(&self.base_dir);
                    let free_mb = crate::storage::storage_free_mb(&self.base_dir);
                    let msg = match self.state.ui_lang {
                        crate::storage::UiLang::Zh => format!(
                            "已清理 {removed} 个缓存文件，释放 {}",
                            crate::transfer::format_bytes(freed)
                        ),
                        crate::storage::UiLang::En => format!(
                            "Cleared {removed} cache files ({})",
                            crate::transfer::format_bytes(freed)
                        ),
                    };
                    self.view = View::SystemTools {
                        confirm_reboot: false,
                        status_msg: Some(msg),
                        cache_files,
                        cache_bytes,
                        free_mb,
                        return_to_menu,
                    };
                    Some(RefreshMode::Fast)
                }
                AppCommand::RequestReboot => {
                    if let View::SystemTools {
                        ref mut confirm_reboot,
                        ..
                    } = self.view
                    {
                        *confirm_reboot = true;
                    }
                    Some(RefreshMode::Fast)
                }
                AppCommand::ConfirmReboot => {
                    self.stop_transfer_server();
                    self.persist_state();
                    self.pending_reboot = true;
                    Some(RefreshMode::Full)
                }
                _ => None,
            },
            View::ShelfActions { selected, action } => {
                use ui::ShelfAction;
                match (action, cmd) {
                    (_, AppCommand::Back | AppCommand::ToggleMenu) => {
                        self.view = View::Home { selected }
                    }
                    (ShelfAction::Choose, AppCommand::ResetSelected) => {
                        self.view = View::ShelfActions {
                            selected,
                            action: ShelfAction::Reset,
                        }
                    }
                    (ShelfAction::Choose, AppCommand::DeleteSelected) => {
                        self.view = View::ShelfActions {
                            selected,
                            action: ShelfAction::Delete,
                        }
                    }
                    (ShelfAction::Choose, AppCommand::ToggleBookFinished) => {
                        if let Some(entry) = selected
                            .checked_sub(1)
                            .and_then(|idx| self.shelf_books.get(idx))
                        {
                            let bid = entry.book_id.clone();
                            let ch_hint = entry.chapters_hint;
                            self.state.toggle_book_finished(&bid, ch_hint);
                            self.persist_state();
                        }
                        self.view = View::Home { selected };
                        return Some(RefreshMode::Fast);
                    }
                    (ShelfAction::Reset | ShelfAction::Delete, AppCommand::Confirm) => {
                        self.apply_shelf_action(selected, action);
                        return Some(RefreshMode::Full);
                    }
                    _ => return None,
                }
                Some(RefreshMode::Fast)
            }
            View::Home { selected } => {
                let total_items = 2 + self.shelf_books.len();
                match cmd {
                    AppCommand::CycleShelfSort => {
                        self.state.shelf_sort = self.state.shelf_sort.next();
                        self.state.sort_shelf(&mut self.shelf_books);
                        self.view = View::Home { selected: 0 };
                        self.persist_state();
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::ToggleShelfView => {
                        self.state.shelf_grid = !self.state.shelf_grid;
                        self.persist_state();
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::CycleShelfFilter => {
                        self.state.shelf_filter = self.state.shelf_filter.next();
                        self.view = View::Home { selected: 0 };
                        self.persist_state();
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::CycleShelfFolder => {
                        let folders = self.shelf_folders();
                        self.shelf_folder = match (&self.shelf_folder, folders.is_empty()) {
                            (_, true) => None,
                            (None, false) => folders.first().cloned(),
                            (Some(cur), false) => {
                                let pos = folders.iter().position(|f| f == cur);
                                match pos {
                                    Some(i) if i + 1 < folders.len() => {
                                        Some(folders[i + 1].clone())
                                    }
                                    _ => None,
                                }
                            }
                        };
                        self.view = View::Home { selected: 0 };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::OpenShelfSearch => {
                        self.view = View::ShelfSearch {
                            query: String::new(),
                            selected: 0,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::DeleteSelected | AppCommand::ResetSelected
                        if (1..=self.shelf_books.len()).contains(&selected) =>
                    {
                        let action = if cmd == AppCommand::DeleteSelected {
                            ui::ShelfAction::Delete
                        } else {
                            ui::ShelfAction::Reset
                        };
                        self.view = View::ShelfActions { selected, action };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::PageNext => {
                        self.view = View::Home {
                            selected: (selected + 1) % total_items,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::PagePrev => {
                        let prev = if selected == 0 {
                            total_items - 1
                        } else {
                            selected - 1
                        };
                        self.view = View::Home { selected: prev };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::Confirm => {
                        if selected == 0 {
                            self.view = View::Reader {
                                show_menu: false,
                                menu_selected: 0,
                            };
                            Some(RefreshMode::Full)
                        } else if selected == self.shelf_books.len() + 1 {
                            self.open_book(Book::demo(), "demo".to_string());
                            self.view = View::Reader {
                                show_menu: false,
                                menu_selected: 0,
                            };
                            Some(RefreshMode::Full)
                        } else if let Some(entry) = self.shelf_books.get(selected - 1).cloned() {
                            let cache_dir = self.base_dir.join("cache");
                            let book = match Book::from_file_cached(&entry.path, &cache_dir) {
                                Ok(book) => book,
                                Err(error) => {
                                    let message =
                                        crate::pdf::shelf_message(&error).unwrap_or("无法打开书籍");
                                    self.view = View::ShelfActions {
                                        selected,
                                        action: ui::ShelfAction::Failed(message),
                                    };
                                    return Some(RefreshMode::Fast);
                                }
                            };
                            self.open_book(book, entry.book_id);
                            self.view = View::Reader {
                                show_menu: false,
                                menu_selected: 0,
                            };
                            Some(RefreshMode::Full)
                        } else {
                            None
                        }
                    }
                    AppCommand::ShelfPageNext => {
                        let pages = self.home_total_pages();
                        if pages > 1 {
                            let next_page = (home_shelf_page(selected) + 1) % pages;
                            self.view = View::Home {
                                selected: next_page * HOME_SHELF_PAGE_SIZE + 1,
                            };
                            Some(RefreshMode::Fast)
                        } else {
                            None
                        }
                    }
                    AppCommand::ShelfPagePrev => {
                        let pages = self.home_total_pages();
                        if pages > 1 {
                            let cur = home_shelf_page(selected);
                            let prev_page = if cur == 0 { pages - 1 } else { cur - 1 };
                            self.view = View::Home {
                                selected: prev_page * HOME_SHELF_PAGE_SIZE + 1,
                            };
                            Some(RefreshMode::Fast)
                        } else {
                            None
                        }
                    }
                    AppCommand::OpenHighlights => {
                        self.view = View::Highlights {
                            selected: 0,
                            return_to_home: true,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::OpenFiles => {
                        self.refresh_library();
                        self.view = View::Files {
                            tab: ui::FileTab::Books,
                            selected: 0,
                            confirm_delete: false,
                            status_msg: None,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::Back => {
                        self.view = View::Reader {
                            show_menu: false,
                            menu_selected: 0,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::CyclePreset => {
                        self.cycle_preset();
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::CycleFont => {
                        self.cycle_font();
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::AdjustFrontlight(delta) => {
                        self.adjust_frontlight(delta);
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::CycleFrontlight => {
                        self.cycle_frontlight();
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::ToggleInvert => {
                        self.state.inverted = !self.state.inverted;
                        self.persist_state();
                        Some(RefreshMode::Full)
                    }
                    AppCommand::OpenStandby => Some(self.enter_standby(true, true)),
                    AppCommand::CycleStandbyMode => {
                        self.state.standby_mode = self.state.standby_mode.next();
                        self.persist_state();
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::OpenTransfer => {
                        self.ensure_transfer_server();
                        self.view = View::Transfer {
                            return_to_home: true,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::OpenVoyagerOs => {
                        let script_path =
                            discover_voyageros_script().map(|p| p.display().to_string());
                        self.view = View::ConfirmHandoff {
                            return_to_home: true,
                            script_path,
                        };
                        Some(RefreshMode::Full)
                    }
                    _ => None,
                }
            }
            View::Toc { selected } => {
                let visible = self.visible_toc_rows();
                let count = visible.len().max(1);
                match cmd {
                    AppCommand::PageNext => {
                        self.view = View::Toc {
                            selected: (selected + 1) % count,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::PagePrev => {
                        self.view = View::Toc {
                            selected: if selected == 0 {
                                count - 1
                            } else {
                                selected - 1
                            },
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::Confirm => {
                        let target_ch =
                            visible.get(selected).copied().unwrap_or(self.chapter_index);
                        if target_ch != self.chapter_index {
                            self.push_jump_history();
                        }
                        self.jump_to_chapter(target_ch, 0);
                        self.view = View::Reader {
                            show_menu: false,
                            menu_selected: 0,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::Back | AppCommand::ToggleMenu => {
                        self.view = View::Reader {
                            show_menu: false,
                            menu_selected: 0,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::OpenHome => {
                        self.view = View::Home { selected: 0 };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::JumpPercent(pct) => {
                        self.jump_to_percent(pct);
                        Some(RefreshMode::Full)
                    }
                    AppCommand::OpenTocJump => {
                        self.view = View::TocJump {
                            digits: String::new(),
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::OpenSearch => {
                        self.open_search_view();
                        Some(RefreshMode::Full)
                    }
                    AppCommand::ToggleTocHideAux => {
                        self.state.toc_hide_aux = !self.state.toc_hide_aux;
                        let next_sel = self.visible_index_for_chapter(self.chapter_index);
                        self.view = View::Toc { selected: next_sel };
                        self.persist_state();
                        Some(RefreshMode::Fast)
                    }
                    _ => None,
                }
            }
            View::Search {
                ref hits,
                selected,
                keyboard_open,
                ..
            } => {
                let total = hits.len();
                let per_page = ui::search_results_per_page(keyboard_open);
                match cmd {
                    AppCommand::Back | AppCommand::ToggleMenu => {
                        self.open_toc_view();
                        Some(RefreshMode::Full)
                    }
                    AppCommand::PageNext if total > 0 => {
                        let next = (selected + per_page).min(total - 1);
                        if let View::Search {
                            ref mut selected, ..
                        } = self.view
                        {
                            *selected = next;
                        }
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::PagePrev if total > 0 => {
                        let prev = selected.saturating_sub(per_page);
                        if let View::Search {
                            ref mut selected, ..
                        } = self.view
                        {
                            *selected = prev;
                        }
                        Some(RefreshMode::Fast)
                    }
                    _ => None,
                }
            }
            View::FontPicker { selected } => {
                let count = self.available_fonts.len();
                match cmd {
                    AppCommand::PageNext => {
                        if count == 0 {
                            return None;
                        }
                        self.view = View::FontPicker {
                            selected: (selected + 1) % count,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::PagePrev => {
                        if count == 0 {
                            return None;
                        }
                        self.view = View::FontPicker {
                            selected: if selected == 0 {
                                count - 1
                            } else {
                                selected - 1
                            },
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::Confirm => {
                        if count > 0 {
                            self.select_font(selected);
                        }
                        self.view = View::Reader {
                            show_menu: false,
                            menu_selected: 0,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::SelectFont(idx) => {
                        self.select_font(idx);
                        self.view = View::Reader {
                            show_menu: false,
                            menu_selected: 0,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::Back | AppCommand::ToggleMenu => {
                        self.view = View::Reader {
                            show_menu: true,
                            menu_selected: 0,
                        };
                        Some(RefreshMode::Full)
                    }
                    AppCommand::OpenHome => {
                        self.view = View::Home { selected: 0 };
                        Some(RefreshMode::Full)
                    }
                    _ => None,
                }
            }
            View::TocJump { ref digits } => {
                let mut digits = digits.clone();
                match cmd {
                    AppCommand::KeypadInput(ui::KeypadKey::Digit(d)) => {
                        if digits.len() < 5 {
                            if d != 0 || !digits.is_empty() {
                                digits.push((b'0' + d) as char);
                            }
                            self.view = View::TocJump { digits };
                            return Some(RefreshMode::Fast);
                        }
                        None
                    }
                    AppCommand::KeypadInput(ui::KeypadKey::Backspace) => {
                        digits.pop();
                        self.view = View::TocJump { digits };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::KeypadInput(ui::KeypadKey::Confirm) | AppCommand::Confirm => {
                        if let Ok(n) = digits.parse::<usize>()
                            && n >= 1
                            && n <= self.book.chapters.len()
                        {
                            self.push_jump_history();
                            self.jump_to_chapter(n - 1, 0);
                            self.view = View::Reader {
                                show_menu: false,
                                menu_selected: 0,
                            };
                            return Some(RefreshMode::Full);
                        }
                        self.view = View::TocJump { digits };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::Back | AppCommand::ToggleMenu => {
                        self.open_toc_view();
                        Some(RefreshMode::Full)
                    }
                    _ => None,
                }
            }
            View::Dictionary {
                ref terms,
                selected,
                has_dicts,
                ..
            } => {
                let terms = terms.clone();
                match cmd {
                    AppCommand::PageNext | AppCommand::PagePrev if !terms.is_empty() => {
                        let n = terms.len();
                        let next = if cmd == AppCommand::PageNext {
                            (selected + 1) % n
                        } else {
                            (selected + n - 1) % n
                        };
                        let dict_dir = crate::dict::default_dicts_dir(&self.base_dir);
                        let hits = if has_dicts {
                            crate::dict::lookup_in_dir(&dict_dir, &terms[next], 5)
                        } else {
                            Vec::new()
                        };
                        self.view = View::Dictionary {
                            terms,
                            selected: next,
                            hits,
                            has_dicts,
                        };
                        Some(RefreshMode::Fast)
                    }
                    AppCommand::Back | AppCommand::ToggleMenu | AppCommand::Confirm => {
                        self.view = View::Reader {
                            show_menu: false,
                            menu_selected: 0,
                        };
                        Some(RefreshMode::Full)
                    }
                    _ => None,
                }
            }
            View::Reader {
                show_menu: true,
                menu_selected,
            } => match cmd {
                AppCommand::PageNext => {
                    let idx = ui::MenuTab::ALL
                        .iter()
                        .position(|&t| t == self.menu_tab)
                        .unwrap_or(0);
                    self.menu_tab = ui::MenuTab::ALL[(idx + 1) % ui::MenuTab::ALL.len()];
                    self.view = View::Reader {
                        show_menu: true,
                        menu_selected: 0,
                    };
                    Some(RefreshMode::Fast)
                }
                AppCommand::PagePrev => {
                    let idx = ui::MenuTab::ALL
                        .iter()
                        .position(|&t| t == self.menu_tab)
                        .unwrap_or(0);
                    self.menu_tab = ui::MenuTab::ALL
                        [(idx + ui::MenuTab::ALL.len() - 1) % ui::MenuTab::ALL.len()];
                    self.view = View::Reader {
                        show_menu: true,
                        menu_selected: 0,
                    };
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleMenu | AppCommand::Back => {
                    self.view = View::Reader {
                        show_menu: false,
                        menu_selected,
                    };
                    Some(RefreshMode::Partial)
                }
                AppCommand::Confirm => {
                    self.view = View::Reader {
                        show_menu: false,
                        menu_selected,
                    };
                    Some(RefreshMode::Partial)
                }
                AppCommand::ToggleBookmark => {
                    let added = self.toggle_current_page_bookmark();
                    self.hud_toast = Some((
                        if added {
                            "已添加折角书签".to_string()
                        } else {
                            "已移除折角书签".to_string()
                        },
                        None,
                    ));
                    Some(RefreshMode::Fast)
                }
                AppCommand::ForceFullRefresh => {
                    self.view = View::Reader {
                        show_menu: false,
                        menu_selected: 0,
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::PrevChapter => {
                    if self.chapter_index > 0 {
                        self.push_jump_history();
                        self.jump_to_chapter(self.chapter_index - 1, 0);
                        Some(RefreshMode::Full)
                    } else {
                        None
                    }
                }
                AppCommand::NextChapter => {
                    if self.chapter_index + 1 < self.book.chapters.len() {
                        self.push_jump_history();
                        self.jump_to_chapter(self.chapter_index + 1, 0);
                        Some(RefreshMode::Full)
                    } else {
                        None
                    }
                }
                AppCommand::CycleWaveform => {
                    self.state.partial_waveform = self.state.partial_waveform.next();
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::CyclePageTurnAnim => {
                    self.state.page_turn_anim = self.state.page_turn_anim.next();
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::SetTapZone(mode) => {
                    self.state.tap_zone_mode = mode;
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleEdgeBrightness => {
                    self.state.edge_brightness = !self.state.edge_brightness;
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleHaptic => {
                    let next = self.state.effective_haptic_strength().next();
                    self.state.set_haptic_strength(next);
                    self.pending_haptic_strength = Some(next);
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::OpenWifi => {
                    self.open_wifi_view(true);
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenSystemTools => {
                    self.open_system_tools_view(true);
                    Some(RefreshMode::Full)
                }
                AppCommand::ToggleEcoMode => {
                    self.toggle_eco_mode();
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleLanguage => {
                    self.state.ui_lang = self.state.ui_lang.toggle();
                    self.persist_state();
                    Some(RefreshMode::Full)
                }
                AppCommand::SetFrontlight(pct) => {
                    self.set_manual_frontlight(pct);
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleAutoFrontlight => {
                    self.toggle_auto_frontlight();
                    Some(RefreshMode::Fast)
                }
                AppCommand::SetIdleStandby(secs) => {
                    self.state.idle_standby_secs = secs;
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleWifi => {
                    let cur = self.device_status.wifi_enabled.unwrap_or(false);
                    let next = !cur;
                    self.device_status.wifi_enabled = Some(next);
                    self.pending_wifi_enabled = Some(next);
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleAutoWifiOff => {
                    self.state.auto_wifi_off = !self.state.auto_wifi_off;
                    if self.state.auto_wifi_off {
                        self.device_status.wifi_enabled = Some(false);
                        self.pending_wifi_enabled = Some(false);
                    }
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::CycleFooterMode => {
                    self.state.footer_mode = self.state.footer_mode.next();
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::SaveBookmark => {
                    self.view = View::SelectParagraph { selected: 0 };
                    Some(RefreshMode::Fast)
                }
                AppCommand::CyclePreset => {
                    self.cycle_preset();
                    Some(RefreshMode::Full)
                }
                AppCommand::AdjustFontSize(delta) => {
                    self.adjust_font_size(delta);
                    Some(RefreshMode::Full)
                }
                AppCommand::CycleFont => {
                    self.cycle_font();
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenFontPicker => {
                    self.open_font_picker();
                    Some(RefreshMode::Full)
                }
                AppCommand::AdjustFrontlight(delta) => {
                    self.adjust_frontlight(delta);
                    Some(RefreshMode::Fast)
                }
                AppCommand::CycleFrontlight => {
                    self.cycle_frontlight();
                    Some(RefreshMode::Fast)
                }
                AppCommand::AdjustInk(delta) => {
                    self.state.ink_gamma_offset =
                        (((self.state.ink_gamma_offset + delta).clamp(-0.5, 0.8)) * 100.0).round()
                            / 100.0;
                    self.persist_state();
                    Some(RefreshMode::Full)
                }
                AppCommand::ToggleInvert => {
                    self.state.inverted = !self.state.inverted;
                    self.persist_state();
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenHome => {
                    self.view = View::Home { selected: 0 };
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenToc => {
                    self.open_toc_view();
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenHighlights => {
                    self.view = View::Highlights {
                        selected: 0,
                        return_to_home: false,
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenFiles => {
                    self.refresh_library();
                    self.view = View::Files {
                        tab: ui::FileTab::Books,
                        selected: 0,
                        confirm_delete: false,
                        status_msg: None,
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenStandby => Some(self.enter_standby(false, true)),
                AppCommand::CycleStandbyMode => {
                    self.state.standby_mode = self.state.standby_mode.next();
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::OpenTransfer => {
                    self.ensure_transfer_server();
                    self.view = View::Transfer {
                        return_to_home: false,
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenVoyagerOs => {
                    let script_path = discover_voyageros_script().map(|p| p.display().to_string());
                    self.view = View::ConfirmHandoff {
                        return_to_home: false,
                        script_path,
                    };
                    Some(RefreshMode::Full)
                }
                _ => None,
            },
            View::Reader {
                show_menu: false, ..
            } => match cmd {
                AppCommand::PageNext => self.next_page(),
                AppCommand::PagePrev => self.prev_page(),
                AppCommand::ToggleMenu => {
                    self.view = View::Reader {
                        show_menu: true,
                        menu_selected: 0,
                    };
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleBookmark => {
                    self.toggle_current_page_bookmark();
                    Some(RefreshMode::Fast)
                }
                AppCommand::ForceFullRefresh => Some(RefreshMode::Full),
                AppCommand::PrevChapter => {
                    if self.chapter_index > 0 {
                        self.push_jump_history();
                        self.jump_to_chapter(self.chapter_index - 1, 0);
                        Some(RefreshMode::Full)
                    } else {
                        None
                    }
                }
                AppCommand::NextChapter => {
                    if self.chapter_index + 1 < self.book.chapters.len() {
                        self.push_jump_history();
                        self.jump_to_chapter(self.chapter_index + 1, 0);
                        Some(RefreshMode::Full)
                    } else {
                        None
                    }
                }
                AppCommand::CycleWaveform => {
                    self.state.partial_waveform = self.state.partial_waveform.next();
                    self.persist_state();
                    None
                }
                AppCommand::CyclePageTurnAnim => {
                    self.state.page_turn_anim = self.state.page_turn_anim.next();
                    self.persist_state();
                    None
                }
                AppCommand::SetTapZone(mode) => {
                    self.state.tap_zone_mode = mode;
                    self.persist_state();
                    None
                }
                AppCommand::ToggleEdgeBrightness => {
                    self.state.edge_brightness = !self.state.edge_brightness;
                    self.persist_state();
                    None
                }
                AppCommand::ToggleHaptic => {
                    let next = self.state.effective_haptic_strength().next();
                    self.state.set_haptic_strength(next);
                    self.pending_haptic_strength = Some(next);
                    self.persist_state();
                    None
                }
                AppCommand::SetFrontlight(pct) => {
                    self.set_manual_frontlight(pct);
                    None
                }
                AppCommand::ToggleAutoFrontlight => {
                    self.toggle_auto_frontlight();
                    None
                }
                AppCommand::SetIdleStandby(secs) => {
                    self.state.idle_standby_secs = secs;
                    self.persist_state();
                    None
                }
                AppCommand::ToggleWifi => {
                    let cur = self.device_status.wifi_enabled.unwrap_or(false);
                    let next = !cur;
                    self.device_status.wifi_enabled = Some(next);
                    self.pending_wifi_enabled = Some(next);
                    None
                }
                AppCommand::ToggleAutoWifiOff => {
                    self.state.auto_wifi_off = !self.state.auto_wifi_off;
                    if self.state.auto_wifi_off {
                        self.device_status.wifi_enabled = Some(false);
                        self.pending_wifi_enabled = Some(false);
                    }
                    self.persist_state();
                    None
                }
                AppCommand::SaveBookmark => {
                    self.view = View::SelectParagraph { selected: 0 };
                    Some(RefreshMode::Fast)
                }
                AppCommand::ToggleInvert => {
                    self.state.inverted = !self.state.inverted;
                    self.persist_state();
                    Some(RefreshMode::Full)
                }
                AppCommand::CyclePreset => {
                    self.cycle_preset();
                    Some(RefreshMode::Full)
                }
                AppCommand::CycleFooterMode => {
                    self.state.footer_mode = self.state.footer_mode.next();
                    self.persist_state();
                    Some(RefreshMode::Fast)
                }
                AppCommand::AdjustFontSize(delta) => {
                    self.adjust_font_size(delta);
                    Some(RefreshMode::Full)
                }
                AppCommand::CycleFont => {
                    self.cycle_font();
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenFontPicker => {
                    self.open_font_picker();
                    Some(RefreshMode::Full)
                }
                AppCommand::AdjustFrontlight(delta) => {
                    self.adjust_frontlight(delta);
                    None
                }
                AppCommand::CycleFrontlight => {
                    self.cycle_frontlight();
                    None
                }
                AppCommand::AdjustInk(delta) => {
                    self.state.ink_gamma_offset =
                        (((self.state.ink_gamma_offset + delta).clamp(-0.5, 0.8)) * 100.0).round()
                            / 100.0;
                    self.persist_state();
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenHome | AppCommand::Back => {
                    self.view = View::Home { selected: 0 };
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenToc => {
                    self.open_toc_view();
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenHighlights => {
                    self.view = View::Highlights {
                        selected: 0,
                        return_to_home: false,
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenFiles => {
                    self.refresh_library();
                    self.view = View::Files {
                        tab: ui::FileTab::Books,
                        selected: 0,
                        confirm_delete: false,
                        status_msg: None,
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::JumpPercent(pct) => {
                    self.jump_to_percent(pct);
                    Some(RefreshMode::Full)
                }
                AppCommand::JumpBack => self.jump_back(),
                AppCommand::OpenStandby => Some(self.enter_standby(false, true)),
                AppCommand::CycleStandbyMode => {
                    self.state.standby_mode = self.state.standby_mode.next();
                    self.persist_state();
                    None
                }
                AppCommand::OpenTransfer => {
                    self.ensure_transfer_server();
                    self.view = View::Transfer {
                        return_to_home: false,
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::OpenVoyagerOs => {
                    let script_path = discover_voyageros_script().map(|p| p.display().to_string());
                    self.view = View::ConfirmHandoff {
                        return_to_home: false,
                        script_path,
                    };
                    Some(RefreshMode::Full)
                }
                AppCommand::Confirm => self.next_page(),
                _ => None,
            },
        }
    }

    pub fn render(&mut self) -> GrayCanvas {
        let mut canvas = match self.view {
            View::Home { selected } | View::ShelfActions { selected, .. } => {
                let font_label = self.font.display_label().to_string();
                let filtered = self.filtered_shelf_indices();
                let thumbs: Vec<Option<(usize, usize, Vec<u8>)>> = if self.state.shelf_grid {
                    let entries: Vec<(String, PathBuf)> = filtered
                        .iter()
                        .map(|&i| {
                            (
                                self.shelf_books[i].book_id.clone(),
                                self.shelf_books[i].path.clone(),
                            )
                        })
                        .collect();
                    entries
                        .into_iter()
                        .map(|(bid, path)| self.cached_shelf_thumb(&bid, &path))
                        .collect()
                } else {
                    vec![None; filtered.len()]
                };
                let progress = |id: &str, hint| {
                    if id == self.book_id {
                        self.state
                            .progress
                            .contains_key(id)
                            .then(|| self.progress_pct())
                    } else {
                        book_progress_pct(&self.state, id, hint)
                    }
                };
                let mut shelf_rows = Vec::with_capacity(1 + filtered.len());
                for (pos, &idx) in filtered.iter().enumerate() {
                    let entry = &self.shelf_books[idx];
                    let finished = self
                        .state
                        .progress
                        .get(&entry.book_id)
                        .is_some_and(|p| p.finished);
                    shelf_rows.push(HomeShelfRow {
                        title: entry.title.clone(),
                        author: entry.author.clone(),
                        format: entry.format.clone(),
                        progress_pct: progress(&entry.book_id, entry.chapters_hint),
                        finished,
                        cover_thumb: thumbs[pos].clone(),
                    });
                }
                let lang = self.state.ui_lang;
                shelf_rows.push(HomeShelfRow {
                    title: crate::storage::tr(lang, "素笺 · 试读样章", "Folio · Sample Book")
                        .to_string(),
                    author: Some(
                        crate::storage::tr(lang, "Folio 排版示范", "Typesetting Demo").to_string(),
                    ),
                    format: crate::storage::tr(lang, "内置样章", "Sample").to_string(),
                    progress_pct: progress("demo", 3),
                    finished: self.state.progress.get("demo").is_some_and(|p| p.finished),
                    cover_thumb: None,
                });
                let shelf_page = home_shelf_page(selected);
                let shelf_total_pages = self.home_total_pages();
                let stats_summary = self
                    .state
                    .reading_stats
                    .summary_line_for(crate::storage::current_day_id(), lang);
                let folders = self.shelf_folders();
                let folder_label = if folders.is_empty() {
                    None
                } else {
                    Some(self.shelf_folder.as_deref().unwrap_or(crate::storage::tr(
                        lang,
                        "全部目录",
                        "All Folders",
                    )))
                };
                let action_detail = match self.view {
                    View::ShelfActions { selected, .. } => selected
                        .checked_sub(1)
                        .and_then(|i| self.shelf_books.get(i))
                        .map(|entry| {
                            let finished = self
                                .state
                                .progress
                                .get(&entry.book_id)
                                .is_some_and(|p| p.finished);
                            ui::ShelfBookDetail {
                                title: &entry.title,
                                author: entry.author.as_deref(),
                                format: &entry.format,
                                folder: entry.folder.as_deref(),
                                chapters: entry.chapters_hint,
                                progress_pct: progress(&entry.book_id, entry.chapters_hint),
                                finished,
                            }
                        }),
                    _ => None,
                };
                let ctx = HomeContext {
                    lang,
                    recent_title: &self.book.title,
                    recent_chapter: &self.book.chapters[self.chapter_index].title,
                    recent_pct: progress(&self.book_id, self.book.chapters.len())
                        .unwrap_or_default(),
                    cover_thumb: self.cover_thumb.as_ref(),
                    shelf_rows: &shelf_rows,
                    sort_label: self.state.shelf_sort.label_for(lang),
                    filter_label: self.state.shelf_filter.label_for(lang),
                    folder_label,
                    grid_mode: self.state.shelf_grid,
                    action: match self.view {
                        View::ShelfActions { action, .. } => Some(action),
                        _ => None,
                    },
                    action_detail,
                    shelf_page,
                    shelf_total_pages,
                    selected,
                    preset_label: self.preset.label_for(lang),
                    font_label: &font_label,
                    inverted: self.state.inverted,
                    device_status: self.device_status,
                    clock_hm: crate::storage::current_local_hm(),
                    highlight_count: self.state.highlights.len(),
                    bookmark_count: self.state.bookmarks.len(),
                    stats_summary: stats_summary.as_deref(),
                };
                ui::render_home(&ctx, &mut self.font)
            }
            View::Toc { selected } => {
                let visible = self.visible_toc_rows();
                ui::render_toc_lang(
                    &self.book,
                    self.chapter_index,
                    selected,
                    self.progress_pct(),
                    &visible,
                    &self.toc_collapsed,
                    self.state.toc_hide_aux,
                    self.state.ui_lang,
                    &mut self.font,
                )
            }
            View::TocJump { ref digits } => {
                ui::render_toc_jump_lang(&self.book, digits, self.state.ui_lang, &mut self.font)
            }
            View::Search {
                ref query,
                ref keywords,
                ref hits,
                selected,
                keyboard_open,
            } => {
                let ctx = ui::SearchContext {
                    lang: self.state.ui_lang,
                    book_title: &self.book.title,
                    query,
                    keywords,
                    hits,
                    selected,
                    keyboard_open,
                };
                ui::render_search(&ctx, &mut self.font)
            }
            View::FontPicker { selected } => {
                let current_label = self.font.display_label().to_string();
                let lang = self.state.ui_lang;
                let localized: Vec<(String, &'static str)> = self
                    .available_fonts
                    .iter()
                    .map(|e| crate::font::friendly_font_meta_for(&e.id, lang))
                    .collect();
                let rows: Vec<ui::FontPickerRow<'_>> = self
                    .available_fonts
                    .iter()
                    .zip(localized.iter())
                    .map(|(e, (loc_name, loc_hint))| ui::FontPickerRow {
                        label: if lang.is_en() {
                            loc_name.as_str()
                        } else {
                            e.label.as_str()
                        },
                        style_hint: loc_hint,
                        source_tag: if e.is_local {
                            crate::storage::tr(lang, "本地字体", "Local")
                        } else {
                            crate::storage::tr(lang, "系统内置", "Built-in")
                        },
                        is_current: e.label == current_label,
                    })
                    .collect();
                ui::render_font_picker_lang(&rows, &current_label, selected, lang, &mut self.font)
            }
            View::Dictionary {
                ref terms,
                selected,
                ref hits,
                has_dicts,
            } => {
                let ctx = ui::DictContext {
                    lang: self.state.ui_lang,
                    terms,
                    selected_term: selected,
                    hits,
                    has_dicts,
                };
                ui::render_dictionary(&ctx, &mut self.font)
            }
            View::Highlights { selected, .. } => {
                let h_list: Vec<_> = self
                    .visible_highlight_indices()
                    .into_iter()
                    .map(|i| self.state.highlights[i].clone())
                    .collect();
                let b_list: Vec<_> = self
                    .visible_bookmark_indices()
                    .into_iter()
                    .map(|i| self.state.bookmarks[i].clone())
                    .collect();
                ui::render_highlights_lang(
                    self.highlights_tab,
                    &h_list,
                    &b_list,
                    selected,
                    self.state.highlights_current_book_only,
                    self.state.ui_lang,
                    &mut self.font,
                )
            }
            View::Files {
                tab,
                selected,
                confirm_delete,
                status_msg,
            } => {
                let tab_counts = [
                    self.list_tab_files(ui::FileTab::Books).len(),
                    self.list_tab_files(ui::FileTab::Fonts).len(),
                    self.list_tab_files(ui::FileTab::Wallpapers).len(),
                    self.list_tab_files(ui::FileTab::Dicts).len(),
                    self.list_tab_files(ui::FileTab::Logs).len(),
                ];
                let entries = self.list_tab_files(tab);
                let total_bytes: u64 = entries.iter().map(|e| e.bytes).sum();
                let total_size_label = crate::transfer::format_bytes(total_bytes);
                let safe_sel = if entries.is_empty() {
                    0
                } else {
                    selected.min(entries.len() - 1)
                };
                let page = safe_sel / ui::FILES_PER_PAGE;
                let total_pages = entries.len().div_ceil(ui::FILES_PER_PAGE).max(1);
                let confirm_name = if confirm_delete {
                    entries.get(safe_sel).map(|e| e.name.as_str())
                } else {
                    None
                };
                let rows: Vec<ui::FileRow> = entries
                    .iter()
                    .map(|e| {
                        let active = match tab {
                            ui::FileTab::Books => {
                                e.book_id.as_deref() == Some(self.book_id.as_str())
                            }
                            ui::FileTab::Fonts => {
                                self.state.font_spec.as_deref()
                                    == Some(e.path.to_string_lossy().as_ref())
                            }
                            ui::FileTab::Wallpapers => {
                                self.state.active_wallpaper.as_deref() == Some(e.name.as_str())
                            }
                            ui::FileTab::Dicts | ui::FileTab::Logs => false,
                        };
                        ui::FileRow {
                            name: e.name.clone(),
                            size_label: crate::transfer::format_bytes(e.bytes),
                            meta_label: e.tag.to_string(),
                            writable: e.writable,
                            active,
                        }
                    })
                    .collect();
                let ctx = ui::FilesContext {
                    lang: self.state.ui_lang,
                    tab,
                    tab_counts,
                    total_size_label: &total_size_label,
                    rows: &rows,
                    selected: safe_sel,
                    page,
                    total_pages,
                    confirm_delete: confirm_name,
                    status_msg,
                };
                ui::render_files(&ctx, &mut self.font)
            }
            View::Standby { .. } => self.render_standby(),
            View::ImageZoom {
                block_index,
                rotated,
            } => {
                let block = self.book.chapters[self.chapter_index]
                    .blocks
                    .get(block_index);
                if let Some(crate::book::TextBlock::Image {
                    source,
                    is_jpeg,
                    caption,
                    alt,
                    ..
                }) = block
                {
                    let cap = caption.as_deref().or(alt.as_deref());
                    ui::render_image_zoom(
                        source,
                        *is_jpeg,
                        cap,
                        rotated,
                        self.state.ui_lang,
                        &mut self.font,
                    )
                } else {
                    self.render_reader_page()
                }
            }
            View::ShelfSearch {
                ref query,
                selected,
            } => {
                let indices = self.shelf_search_indices(query);
                let rows: Vec<ui::ShelfSearchRow<'_>> = indices
                    .iter()
                    .map(|&i| {
                        let b = &self.shelf_books[i];
                        ui::ShelfSearchRow {
                            title: &b.title,
                            author: b.author.as_deref(),
                            format: &b.format,
                            folder: b.folder.as_deref(),
                        }
                    })
                    .collect();
                ui::render_shelf_search(query, &rows, selected, self.state.ui_lang, &mut self.font)
            }
            View::ConfirmHandoff {
                ref script_path, ..
            } => ui::render_handoff_confirm_lang(
                script_path.as_deref(),
                self.state.ui_lang,
                &mut self.font,
            ),
            View::Wifi {
                ref networks,
                selected,
                ref password_target,
                ref password,
                show_password,
                shift,
                symbols,
                ref status_msg,
                ..
            } => {
                let ctx = ui::WifiContext {
                    lang: self.state.ui_lang,
                    wifi: &self.wifi_status,
                    auto_wifi_off: self.state.auto_wifi_off,
                    networks,
                    selected,
                    password_target: password_target.as_deref(),
                    password,
                    show_password,
                    shift,
                    symbols,
                    status_msg: status_msg.as_deref(),
                };
                ui::render_wifi(&ctx, &mut self.font)
            }
            View::SystemTools {
                confirm_reboot,
                ref status_msg,
                cache_files,
                cache_bytes,
                free_mb,
                ..
            } => {
                let ctx = ui::SystemToolsContext {
                    lang: self.state.ui_lang,
                    device_status: self.device_status,
                    wifi: &self.wifi_status,
                    eco_mode: self.state.eco_mode,
                    auto_wifi_off: self.state.auto_wifi_off,
                    pagepress_locked: self.state.pagepress_locked,
                    pagepress_sensitivity: self.state.pagepress_sensitivity,
                    haptic_strength: self.state.effective_haptic_strength(),
                    tz_offset_mins: crate::storage::effective_tz_offset_mins(),
                    clock_hm: crate::storage::current_local_hm(),
                    standby_mode_label: self.state.standby_mode.label_for(self.state.ui_lang),
                    cache_files,
                    cache_bytes,
                    free_mb,
                    book_count: self.shelf_books.len(),
                    confirm_reboot,
                    status_msg: status_msg.as_deref(),
                };
                ui::render_system_tools(&ctx, &mut self.font)
            }
            View::Transfer { .. } => {
                let (url, received, error_msg) = match &self.transfer_server {
                    Some(srv) => (srv.url().to_string(), srv.received(), None),
                    None => (
                        "http://127.0.0.1:8088".to_string(),
                        Vec::new(),
                        self.transfer_error.as_deref(),
                    ),
                };
                let ctx = TransferContext {
                    lang: self.state.ui_lang,
                    url: &url,
                    received: &received,
                    error_msg,
                    wifi: &self.wifi_status,
                };
                ui::render_transfer(&ctx, &mut self.font)
            }
            View::Reader { .. } | View::SelectParagraph { .. } => {
                let config = self.effective_config();
                let mut page_canvas = self.render_reader_page();
                if let View::SelectParagraph { selected } = self.view {
                    let lang = self.state.ui_lang;
                    let (sent_lbl, sent_prev) = self.pages[self.page_index]
                        .paragraphs
                        .get(selected)
                        .and_then(|r| {
                            self.book.chapters[self.chapter_index]
                                .blocks
                                .get(r.block_index)
                                .and_then(|b| b.plain_text())
                        })
                        .map(|text| {
                            let sents = layout::split_sentences(&text);
                            if sents.len() <= 1 {
                                (None, None)
                            } else if let Some(idx) =
                                self.select_sentence.filter(|&i| i < sents.len())
                            {
                                let lbl = match lang {
                                    crate::storage::UiLang::Zh => {
                                        format!("句 {}/{} ↻", idx + 1, sents.len())
                                    }
                                    crate::storage::UiLang::En => {
                                        format!("Sent {}/{} ↻", idx + 1, sents.len())
                                    }
                                };
                                (Some(lbl), Some(sents[idx].clone()))
                            } else {
                                let lbl = match lang {
                                    crate::storage::UiLang::Zh => {
                                        format!("整段 · 共{}句", sents.len())
                                    }
                                    crate::storage::UiLang::En => {
                                        format!("Full · {} sents", sents.len())
                                    }
                                };
                                (Some(lbl), None)
                            }
                        })
                        .unwrap_or((None, None));
                    ui::render_selection_full(
                        &mut page_canvas,
                        &self.pages[self.page_index],
                        selected,
                        config.margin_x,
                        lang,
                        sent_lbl.as_deref(),
                        sent_prev.as_deref(),
                        &mut self.font,
                    );
                }
                if self.state.landscape {
                    page_canvas = page_canvas.rotate_90_cw();
                }
                if let View::Reader {
                    show_menu: true,
                    menu_selected,
                } = self.view
                {
                    let font_label = self.font.display_label().to_string();
                    let today_day = crate::storage::current_day_id();
                    let (today_mins, today_pages) =
                        if self.state.reading_stats.last_day_id == today_day {
                            (
                                (self.state.reading_stats.today_secs / 60) as u32,
                                self.state.reading_stats.today_pages,
                            )
                        } else {
                            (0, 0)
                        };
                    let lang = self.state.ui_lang;
                    let haptic_strength = self.state.effective_haptic_strength();
                    let menu = MenuOverlay {
                        lang,
                        tab: self.menu_tab,
                        selected: menu_selected,
                        clock_hm: crate::storage::current_local_hm(),
                        book_title: &self.book.title,
                        chapter_title: &self.book.chapters[self.chapter_index].title,
                        chapter_index: self.chapter_index,
                        chapter_count: self.book.chapters.len(),
                        progress_pct: self.progress_pct(),
                        is_bookmarked: self.is_current_page_bookmarked(),
                        can_jump_back: self.can_jump_back(),
                        highlight_count: self.state.highlights.len(),
                        bookmark_count: self.state.bookmarks.len(),
                        preset_label: self.preset.label_for(lang),
                        font_size_px: config.font_size.round() as u16,
                        font_label: &font_label,
                        line_height_ratio: config.line_height_ratio,
                        page_margin: self.state.page_margin.label_for(lang),
                        ink_gamma: config.ink_gamma,
                        inverted: self.state.inverted,
                        landscape: self.state.landscape,
                        comic_split_spreads: self.state.comic_split_spreads,
                        manga_rtl: self.state.manga_rtl,
                        footer_tap_cycles: self.state.footer_tap_cycles,
                        full_refresh_every: self.state.full_refresh_every,
                        partial_waveform_label: self.state.partial_waveform.short_label(),
                        page_turn_anim_label: self.state.page_turn_anim.label_for(lang),
                        tap_zone_mode: self.state.tap_zone_mode,
                        left_handed: self.state.left_handed,
                        edge_brightness: self.state.edge_brightness,
                        auto_crop_margins: self.state.auto_crop_margins,
                        haptic_strength_label: haptic_strength.label_for(lang),
                        haptic_enabled: haptic_strength.is_enabled(),
                        eco_mode: self.state.eco_mode,
                        footer_mode_label: self.state.footer_mode.label_for(lang),
                        standby_mode_label: self.state.standby_mode.label_for(lang),
                        auto_frontlight: self.effective_auto_frontlight(),
                        idle_standby_secs: self.state.idle_standby_secs,
                        auto_wifi_off: self.state.auto_wifi_off,
                        wifi_enabled: self.device_status.wifi_enabled,
                        wifi_ssid: self.wifi_status.ssid.as_deref(),
                        device_status: self.device_status,
                        today_mins,
                        today_pages,
                        streak_days: self.state.reading_stats.streak_days,
                        total_pages: self.state.reading_stats.total_pages,
                        pages_per_hour: self.state.reading_stats.pages_per_hour(),
                        chapter_rem_mins: self.chapter_remaining_mins(),
                    };
                    ui::render_reader_menu_overlay(&mut page_canvas, &menu, &mut self.font);
                    page_canvas.quantize_16_levels();
                } else if let View::Reader {
                    show_menu: false, ..
                } = self.view
                    && let Some((ref msg, bar_pct)) = self.hud_toast
                {
                    ui::draw_hud_toast(&mut page_canvas, msg, bar_pct, &mut self.font);
                }
                page_canvas
            }
        };

        if self.state.inverted {
            canvas.invert();
            canvas.quantize_16_levels();
        }

        canvas
    }

    pub fn home_total_pages(&self) -> usize {
        (1 + self.filtered_shelf_indices().len())
            .div_ceil(HOME_SHELF_PAGE_SIZE)
            .max(1)
    }

    fn shelf_folders(&self) -> Vec<String> {
        let mut folders: Vec<String> = self
            .shelf_books
            .iter()
            .filter_map(|b| b.folder.clone())
            .collect();
        folders.sort();
        folders.dedup();
        folders
    }

    fn shelf_search_indices(&self, query: &str) -> Vec<usize> {
        let q = query.trim().to_ascii_lowercase();
        self.shelf_books
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                q.is_empty()
                    || b.title.to_ascii_lowercase().contains(&q)
                    || b.format.to_ascii_lowercase().contains(&q)
                    || b.author
                        .as_deref()
                        .is_some_and(|a| a.to_ascii_lowercase().contains(&q))
                    || b.folder
                        .as_deref()
                        .is_some_and(|f| f.to_ascii_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn filtered_shelf_indices(&self) -> Vec<usize> {
        self.shelf_books
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if let Some(ref folder) = self.shelf_folder
                    && e.folder.as_deref() != Some(folder.as_str())
                {
                    return false;
                }
                let pct = if e.book_id == self.book_id {
                    self.state
                        .progress
                        .contains_key(&e.book_id)
                        .then(|| self.progress_pct())
                } else {
                    book_progress_pct(&self.state, &e.book_id, e.chapters_hint)
                };
                let finished = self
                    .state
                    .progress
                    .get(&e.book_id)
                    .is_some_and(|p| p.finished);
                self.state
                    .shelf_filter
                    .matches_book(&e.format, pct, finished)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn visible_highlight_indices(&self) -> Vec<usize> {
        self.state
            .highlights
            .iter()
            .enumerate()
            .filter(|(_, h)| !self.state.highlights_current_book_only || h.book_id == self.book_id)
            .map(|(i, _)| i)
            .collect()
    }

    fn visible_bookmark_indices(&self) -> Vec<usize> {
        self.state
            .bookmarks
            .iter()
            .enumerate()
            .filter(|(_, b)| !self.state.highlights_current_book_only || b.book_id == self.book_id)
            .map(|(i, _)| i)
            .collect()
    }

    fn cached_shelf_thumb(
        &mut self,
        book_id: &str,
        path: &Path,
    ) -> Option<(usize, usize, Vec<u8>)> {
        if let Some(hit) = self.shelf_thumbs.get(book_id) {
            return hit.clone();
        }
        let thumb = if book_id == self.book_id {
            self.cover_thumb.clone()
        } else {
            let cache_dir = self.base_dir.join("cache");
            Book::from_file_cached(path, &cache_dir)
                .ok()
                .and_then(|b| build_cover_thumb(&b))
        };
        if self.shelf_thumbs.len() >= 24 {
            self.shelf_thumbs.clear();
        }
        self.shelf_thumbs.insert(book_id.to_string(), thumb.clone());
        thumb
    }

    pub fn can_jump_back(&self) -> bool {
        !self.jump_history.is_empty()
    }

    fn push_jump_history(&mut self) {
        let cur = (self.chapter_index, self.page_index);
        if self.jump_history.last().copied() == Some(cur) {
            return;
        }
        if self.jump_history.len() >= 32 {
            self.jump_history.remove(0);
        }
        self.jump_history.push(cur);
    }

    fn jump_back(&mut self) -> Option<RefreshMode> {
        let (ch, pg) = self.jump_history.pop()?;
        self.jump_to_chapter(ch, pg);
        self.view = View::Reader {
            show_menu: false,
            menu_selected: 0,
        };
        Some(RefreshMode::Full)
    }

    fn is_current_page_bookmarked(&self) -> bool {
        self.state
            .has_bookmark(&self.book_id, self.chapter_index, self.page_index)
    }

    fn toggle_current_page_bookmark(&mut self) -> bool {
        let excerpt = self.pages[self.page_index]
            .paragraphs
            .first()
            .and_then(|r| {
                self.book.chapters[self.chapter_index]
                    .blocks
                    .get(r.block_index)
                    .and_then(|b| b.plain_text())
            })
            .map(|text| text.chars().take(48).collect::<String>())
            .unwrap_or_else(|| self.book.chapters[self.chapter_index].title.clone());
        let ch_title = self.book.chapters[self.chapter_index].title.clone();
        let added = self.state.toggle_bookmark(
            &self.book_id,
            self.chapter_index,
            &ch_title,
            self.page_index,
            excerpt,
        );
        self.persist_state();
        added
    }

    fn chapter_remaining_mins(&self) -> usize {
        let total = self.pages.len().max(1);
        let current = (self.page_index + 1).min(total);
        let rem_pages = total.saturating_sub(current);
        if rem_pages > 0
            && let Some(spp) = self.state.reading_stats.avg_secs_per_page()
        {
            (((rem_pages as f32 + 0.5) * spp) / 60.0).ceil().max(1.0) as usize
        } else {
            let rem_chars = layout::chapter_remaining_chars(&self.pages, self.page_index);
            (rem_chars as f32 / 400.0).ceil().max(1.0) as usize
        }
    }

    fn jump_to_percent(&mut self, pct: u8) {
        self.jump_to_percent_keep_menu(pct);
        self.view = View::Reader {
            show_menu: false,
            menu_selected: 0,
        };
    }

    fn jump_to_percent_keep_menu(&mut self, pct: u8) {
        self.push_jump_history();
        let ch_count = self.book.chapters.len().max(1);
        let frac = (pct.min(100) as f32) / 100.0;
        let scaled = (frac * ch_count as f32).min((ch_count as f32) - 0.0001);
        let ch_idx = scaled.floor() as usize;
        let intra = scaled - ch_idx as f32;
        self.chapter_index = ch_idx.min(ch_count - 1);
        self.pages = self.paginate_chapter_cached(self.chapter_index);
        let pg_idx = ((self.pages.len().saturating_sub(1)) as f32 * intra).round() as usize;
        self.page_index = pg_idx.min(self.pages.len().saturating_sub(1));
        self.persist_progress();
    }

    fn set_manual_frontlight(&mut self, pct: u8) -> bool {
        let next = pct.min(100);
        let was_auto = self.effective_auto_frontlight();
        self.device_status.frontlight_pct = Some(next);
        self.state.frontlight_pct = Some(next);
        self.pending_frontlight = Some(next);
        if was_auto || self.state.auto_frontlight != Some(false) {
            self.state.auto_frontlight = Some(false);
            self.device_status.auto_frontlight = Some(false);
            self.pending_auto_frontlight = Some(false);
        }
        self.persist_state();
        was_auto
    }

    fn toggle_auto_frontlight(&mut self) {
        let next = !self.effective_auto_frontlight();
        self.state.auto_frontlight = Some(next);
        self.device_status.auto_frontlight = Some(next);
        self.pending_auto_frontlight = Some(next);
        if !next {
            // Lock brightness at the current reading so turning off auto doesn't jump.
            let cur = self
                .device_status
                .frontlight_pct
                .or(self.state.frontlight_pct)
                .unwrap_or(0);
            self.state.frontlight_pct = Some(cur);
            self.device_status.frontlight_pct = Some(cur);
            self.pending_frontlight = Some(cur);
        }
        self.persist_state();
    }

    fn adjust_frontlight(&mut self, delta: i8) -> bool {
        let cur = self
            .device_status
            .frontlight_pct
            .or(self.state.frontlight_pct)
            .unwrap_or(0) as i16;
        let next = (cur + delta as i16).clamp(0, 100) as u8;
        self.set_manual_frontlight(next)
    }

    fn cycle_frontlight(&mut self) {
        const STEPS: [u8; 6] = [0, 15, 35, 55, 75, 100];
        let cur = self
            .device_status
            .frontlight_pct
            .or(self.state.frontlight_pct)
            .unwrap_or(0);
        let next = STEPS.iter().copied().find(|&s| s > cur).unwrap_or(STEPS[0]);
        self.set_manual_frontlight(next);
    }

    fn render_reader_page(&mut self) -> GrayCanvas {
        let config = self.effective_config();
        let mut page_canvas = GrayCanvas::with_size(config.page_width, config.page_height, 0xFF);
        let total = self.pages.len().max(1);
        let current = (self.page_index + 1).min(total);
        let pct = ((current as f32 / total as f32) * 100.0).round() as usize;
        let footer_right = match self.state.footer_mode {
            FooterMode::Progress => format!("{current} / {total} · {pct}%"),
            FooterMode::BookProgress => {
                let ch_num = self.chapter_index + 1;
                let ch_total = self.book.chapters.len().max(1);
                let book_pct = self.progress_pct();
                match self.state.ui_lang {
                    crate::storage::UiLang::Zh => {
                        format!("第 {ch_num}/{ch_total} 章 · 全书 {book_pct}%")
                    }
                    crate::storage::UiLang::En => {
                        format!("Ch {ch_num}/{ch_total} · {book_pct}%")
                    }
                }
            }
            FooterMode::TimeRemaining => {
                let mins = self.chapter_remaining_mins();
                match self.state.ui_lang {
                    crate::storage::UiLang::Zh => format!("本章约剩 {mins} 分钟 · {pct}%"),
                    crate::storage::UiLang::En => format!("~{mins}m left · {pct}%"),
                }
            }
            FooterMode::BatteryStatus => match self.device_status.battery_pct {
                Some(bat) => {
                    let bolt = if self.device_status.charging {
                        crate::storage::tr(self.state.ui_lang, "充电 ", "Chg ")
                    } else {
                        ""
                    };
                    format!("{bolt}{bat}% · {current}/{total}")
                }
                None => format!("{current} / {total} · {pct}%"),
            },
            FooterMode::MiniBar => {
                let (hh, mm) = crate::storage::current_local_hm();
                let ch_num = self.chapter_index + 1;
                let ch_total = self.book.chapters.len().max(1);
                let book_pct = self.progress_pct();
                match (self.state.ui_lang, self.device_status.battery_pct) {
                    (crate::storage::UiLang::Zh, Some(bat)) => {
                        format!(
                            "第 {ch_num}/{ch_total} 章 · {book_pct}% · {hh:02}:{mm:02} · {bat}%"
                        )
                    }
                    (crate::storage::UiLang::Zh, None) => {
                        format!("第 {ch_num}/{ch_total} 章 · {book_pct}% · {hh:02}:{mm:02}")
                    }
                    (crate::storage::UiLang::En, Some(bat)) => {
                        format!("Ch {ch_num}/{ch_total} · {book_pct}% · {hh:02}:{mm:02} · {bat}%")
                    }
                    (crate::storage::UiLang::En, None) => {
                        format!("Ch {ch_num}/{ch_total} · {book_pct}% · {hh:02}:{mm:02}")
                    }
                }
            }
        };
        let header_ch = self.book.display_chapter_title(self.chapter_index);
        layout::render_page(
            &mut page_canvas,
            &self.book.title,
            &header_ch,
            &self.pages[self.page_index],
            self.page_index,
            self.pages.len(),
            self.preset,
            &mut self.font,
            &config,
            Some(&footer_right),
        );
        if self.is_current_page_bookmarked() {
            ui::draw_dog_ear_bookmark(&mut page_canvas);
        }
        // Subtle vertical pencil margin bar for paragraphs already highlighted in this chapter.
        let ch_highlights: Vec<&crate::storage::Highlight> = self
            .state
            .highlights
            .iter()
            .filter(|h| h.book_id == self.book_id && h.chapter_index == self.chapter_index)
            .collect();
        if !ch_highlights.is_empty() {
            for region in &self.pages[self.page_index].paragraphs {
                let matched = ch_highlights.iter().any(|h| {
                    h.block_index == Some(region.block_index)
                        || (h.block_index.is_none()
                            && self.book.chapters[self.chapter_index]
                                .blocks
                                .get(region.block_index)
                                .and_then(|b| b.plain_text())
                                .is_some_and(|t| t.contains(&h.excerpt)))
                });
                if matched {
                    layout::draw_highlight_margin_bar(
                        &mut page_canvas,
                        config.margin_x,
                        region.top,
                        region.bottom,
                    );
                }
            }
        }
        page_canvas
    }

    fn render_standby(&mut self) -> GrayCanvas {
        match self.state.standby_mode {
            StandbyMode::Cover => crate::screensaver::render_book_cover_screensaver_lang(
                &self.book,
                self.progress_pct(),
                self.state.ui_lang,
                &mut self.font,
            ),
            StandbyMode::Wallpaper => {
                let candidate = self
                    .state
                    .active_wallpaper
                    .as_deref()
                    .and_then(|name| {
                        self.wallpapers
                            .iter()
                            .find(|p| p.file_name().and_then(|n| n.to_str()) == Some(name))
                            .cloned()
                            .or_else(|| {
                                let p = self.wallpapers_dir.join(name);
                                p.is_file().then_some(p)
                            })
                    })
                    .or_else(|| self.wallpapers.first().cloned());
                if let Some(path) = candidate {
                    let mut backdrop = self.render_reader_page();
                    if self.state.landscape {
                        backdrop = backdrop.rotate_90_cw();
                    }
                    if let Ok(canvas) = render_image_screensaver_over(&path, Some(&backdrop)) {
                        return canvas;
                    }
                }
                self.render_standby_card()
            }
            StandbyMode::Dashboard => self.render_standby_card(),
        }
    }

    fn render_standby_card(&mut self) -> GrayCanvas {
        let mut card = self
            .standby_card
            .clone()
            .or_else(|| {
                StandbyCard::from_json_file(&self.standby_json_path)
                    .ok()
                    .map(|mut c| {
                        c.reading_book = Some(self.book.title.clone());
                        c.reading_progress_pct = Some(self.progress_pct());
                        c
                    })
            })
            .unwrap_or_else(|| {
                if let Some(h) = self.state.highlights.last() {
                    let mut c = StandbyCard::default_for_reading_lang(
                        Some(&self.book.title),
                        Some(self.progress_pct()),
                        self.state.ui_lang,
                    );
                    c.quote = h.excerpt.clone();
                    c.source = format!("{} · {}", h.book_title, h.chapter_title);
                    c
                } else {
                    StandbyCard::default_for_reading_lang(
                        Some(&self.book.title),
                        Some(self.progress_pct()),
                        self.state.ui_lang,
                    )
                }
            });
        card.stats_line = self
            .state
            .reading_stats
            .summary_line_for(crate::storage::current_day_id(), self.state.ui_lang);
        crate::screensaver::render_standby_dashboard_lang(&card, self.state.ui_lang, &mut self.font)
    }

    fn apply_shelf_action(&mut self, selected: usize, action: ui::ShelfAction) {
        let Some(entry) = selected
            .checked_sub(1)
            .and_then(|idx| self.shelf_books.get(idx))
        else {
            self.view = View::Home { selected: 0 };
            return;
        };
        let deleting = action == ui::ShelfAction::Delete;
        if deleting && (entry.read_only || entry.path.parent() != Some(&self.books_dir)) {
            self.view = View::ShelfActions {
                selected,
                action: ui::ShelfAction::Failed("原厂目录只读，请勿在此删除"),
            };
            return;
        }
        if deleting && std::fs::remove_file(&entry.path).is_err() {
            self.view = View::ShelfActions {
                selected,
                action: ui::ShelfAction::Failed("删除失败，请检查文件"),
            };
            return;
        }
        let id = entry.book_id.clone();
        self.state.forget_progress(&id);
        if id == self.book_id {
            if deleting {
                self.load_book(Book::demo(), "demo".to_owned());
            } else {
                self.chapter_index = 0;
                self.pages = self.paginate_chapter_cached(0);
                self.page_index = 0;
            }
        }
        if deleting {
            self.refresh_library();
        } else {
            self.state.sort_shelf(&mut self.shelf_books);
        }
        let selected = self
            .shelf_books
            .iter()
            .position(|b| b.book_id == id)
            .map_or(0, |i| i + 1);
        self.view = View::Home { selected };
        self.persist_state();
    }

    pub fn refresh_library(&mut self) {
        let ro_dirs = default_readonly_book_dirs();
        let ro_refs: Vec<&Path> = ro_dirs.iter().map(PathBuf::as_path).collect();
        self.shelf_books =
            resolve_shelf_books_with_readonly(&self.books_dir, &ro_refs, &self.cache_path);
        self.state.sort_shelf(&mut self.shelf_books);
        let shared_wps = default_shared_wallpaper_dirs();
        let wp_refs: Vec<&Path> = shared_wps.iter().map(PathBuf::as_path).collect();
        self.wallpapers = discover_wallpapers_with_shared(&self.wallpapers_dir, &wp_refs);
        self.available_fonts = discover_available_fonts();
    }

    fn list_tab_files(&self, tab: ui::FileTab) -> Vec<LocalFileEntry> {
        let mut out = Vec::new();
        match tab {
            ui::FileTab::Books => {
                for b in &self.shelf_books {
                    let bytes = std::fs::metadata(&b.path).map(|m| m.len()).unwrap_or(0);
                    let name = b
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&b.title)
                        .to_string();
                    out.push(LocalFileEntry {
                        path: b.path.clone(),
                        name,
                        bytes,
                        writable: !b.read_only,
                        tag: if b.read_only {
                            "原厂只读"
                        } else {
                            "folio/books"
                        },
                        book_id: Some(b.book_id.clone()),
                    });
                }
            }
            ui::FileTab::Fonts => {
                let dir = self.base_dir.join("fonts");
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for item in rd.flatten() {
                        let path = item.path();
                        if path.is_symlink() || !path.is_file() {
                            continue;
                        }
                        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                            continue;
                        };
                        let lower = name.to_ascii_lowercase();
                        if !(lower.ends_with(".ttf")
                            || lower.ends_with(".otf")
                            || lower.ends_with(".ttc"))
                        {
                            continue;
                        }
                        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        let name = name.to_string();
                        out.push(LocalFileEntry {
                            path,
                            name,
                            bytes,
                            writable: true,
                            tag: "folio/fonts",
                            book_id: None,
                        });
                    }
                    out.sort_by_key(|a| a.name.to_lowercase());
                }
            }
            ui::FileTab::Wallpapers => {
                for path in &self.wallpapers {
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    let in_local = path.parent() == Some(self.wallpapers_dir.as_path());
                    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                    out.push(LocalFileEntry {
                        path: path.clone(),
                        name: name.to_string(),
                        bytes,
                        writable: !path.is_symlink(),
                        tag: if in_local {
                            "folio/wallpapers"
                        } else {
                            "共享 sleepwall"
                        },
                        book_id: None,
                    });
                }
            }
            ui::FileTab::Dicts => {
                let dir = crate::dict::default_dicts_dir(&self.base_dir);
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for item in rd.flatten() {
                        let path = item.path();
                        if path.is_symlink() || !path.is_file() {
                            continue;
                        }
                        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                            continue;
                        };
                        let lower = name.to_ascii_lowercase();
                        if !(lower.ends_with(".ifo")
                            || lower.ends_with(".idx")
                            || lower.ends_with(".idx.gz")
                            || lower.ends_with(".dict")
                            || lower.ends_with(".dict.dz"))
                        {
                            continue;
                        }
                        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        let tag = if lower.ends_with(".ifo") && crate::dict::is_loadable_ifo(&path)
                        {
                            "已就绪词典"
                        } else {
                            "folio/dicts"
                        };
                        let name = name.to_string();
                        out.push(LocalFileEntry {
                            path,
                            name,
                            bytes,
                            writable: true,
                            tag,
                            book_id: None,
                        });
                    }
                    out.sort_by_key(|a| a.name.to_lowercase());
                }
            }
            ui::FileTab::Logs => {
                let dir = self.base_dir.join("logs");
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for item in rd.flatten() {
                        let path = item.path();
                        if path.is_symlink() || !path.is_file() {
                            continue;
                        }
                        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                            continue;
                        };
                        let lower = name.to_ascii_lowercase();
                        if !(lower.ends_with(".log")
                            || lower.ends_with(".txt")
                            || lower.ends_with(".json"))
                        {
                            continue;
                        }
                        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        let name = name.to_string();
                        out.push(LocalFileEntry {
                            path,
                            name,
                            bytes,
                            writable: true,
                            tag: "folio/logs",
                            book_id: None,
                        });
                    }
                    out.sort_by_key(|a| a.name.to_lowercase());
                }
            }
        }
        out
    }

    fn activate_file_entry(
        &mut self,
        tab: ui::FileTab,
        selected: usize,
        entry: LocalFileEntry,
    ) -> Option<RefreshMode> {
        match tab {
            ui::FileTab::Books => {
                let book = match Book::from_file(&entry.path) {
                    Ok(b) => b,
                    Err(err) => {
                        let msg = crate::pdf::shelf_message(&err).unwrap_or("无法打开书籍");
                        self.view = View::Files {
                            tab,
                            selected,
                            confirm_delete: false,
                            status_msg: Some(msg),
                        };
                        return Some(RefreshMode::Fast);
                    }
                };
                let id = entry
                    .book_id
                    .unwrap_or_else(|| entry.path.display().to_string());
                self.open_book(book, id);
                self.view = View::Reader {
                    show_menu: false,
                    menu_selected: 0,
                };
                Some(RefreshMode::Full)
            }
            ui::FileTab::Fonts => {
                let spec = entry.path.to_string_lossy().to_string();
                match FontFace::load_by_spec(&spec) {
                    Ok(face) => {
                        self.font = face;
                        self.state.font_spec = Some(spec);
                        self.repaginate_preserving_ratio();
                        self.persist_state();
                        self.view = View::Files {
                            tab,
                            selected,
                            confirm_delete: false,
                            status_msg: Some("已切换为当前阅读字体"),
                        };
                        Some(RefreshMode::Full)
                    }
                    Err(_) => {
                        self.view = View::Files {
                            tab,
                            selected,
                            confirm_delete: false,
                            status_msg: Some("无法加载该字体文件"),
                        };
                        Some(RefreshMode::Fast)
                    }
                }
            }
            ui::FileTab::Wallpapers => {
                self.state.active_wallpaper = Some(entry.name);
                self.state.standby_mode = StandbyMode::Wallpaper;
                self.persist_state();
                self.view = View::Standby {
                    return_to_home: true,
                };
                Some(RefreshMode::Full)
            }
            ui::FileTab::Dicts => {
                self.view = View::Files {
                    tab,
                    selected,
                    confirm_delete: false,
                    status_msg: Some("阅读时选段点「查词」即可使用离线词典"),
                };
                Some(RefreshMode::Fast)
            }
            ui::FileTab::Logs => {
                self.view = View::Files {
                    tab,
                    selected,
                    confirm_delete: false,
                    status_msg: Some("请在无线伴侣中下载查看完整日志"),
                };
                Some(RefreshMode::Fast)
            }
        }
    }

    fn delete_file_entry(
        &mut self,
        tab: ui::FileTab,
        selected: usize,
        entry: LocalFileEntry,
    ) -> Option<RefreshMode> {
        if !entry.writable || std::fs::remove_file(&entry.path).is_err() {
            self.view = View::Files {
                tab,
                selected,
                confirm_delete: false,
                status_msg: Some("删除失败，请检查文件权限"),
            };
            return Some(RefreshMode::Fast);
        }
        match tab {
            ui::FileTab::Books => {
                if let Some(id) = entry.book_id {
                    self.state.forget_progress(&id);
                    if id == self.book_id {
                        self.load_book(Book::demo(), "demo".to_owned());
                    }
                }
            }
            ui::FileTab::Fonts => {
                let spec = entry.path.to_string_lossy().to_string();
                if self.state.font_spec.as_deref() == Some(spec.as_str()) {
                    self.state.font_spec = None;
                }
            }
            ui::FileTab::Wallpapers => {
                if self.state.active_wallpaper.as_deref() == Some(entry.name.as_str()) {
                    self.state.active_wallpaper = None;
                }
            }
            ui::FileTab::Dicts => {
                crate::dict::clear_cache();
            }
            ui::FileTab::Logs => {}
        }
        self.refresh_library();
        self.persist_state();
        let next_len = self.list_tab_files(tab).len();
        self.view = View::Files {
            tab,
            selected: selected.min(next_len.saturating_sub(1)),
            confirm_delete: false,
            status_msg: Some("已删除文件"),
        };
        Some(RefreshMode::Full)
    }

    fn sync_transfer_state(&mut self, count: usize) {
        if count == self.last_transfer_change {
            return;
        }
        self.last_transfer_change = count;
        if let Ok(fresh) = AppState::load_checked(&self.state_path) {
            let reflow = self.state.preset != fresh.preset
                || self.state.font_size_delta != fresh.font_size_delta
                || self.state.line_spacing_delta != fresh.line_spacing_delta
                || self.state.page_margin != fresh.page_margin
                || self.state.landscape != fresh.landscape
                || self.state.auto_crop_margins != fresh.auto_crop_margins;
            self.state.standby_mode = fresh.standby_mode;
            self.state.active_wallpaper = fresh.active_wallpaper;
            self.state.touch_calibration = fresh.touch_calibration;
            self.state.left_handed = fresh.left_handed;
            self.state.landscape = fresh.landscape;
            self.state.tap_zone_mode = fresh.tap_zone_mode;
            self.state.edge_brightness = fresh.edge_brightness;
            self.state.footer_mode = fresh.footer_mode;
            self.state.auto_crop_margins = fresh.auto_crop_margins;
            self.state.haptic_enabled = fresh.haptic_enabled;
            self.state.partial_waveform = fresh.partial_waveform;
            self.state.page_turn_anim = fresh.page_turn_anim;
            self.state.highlights = fresh.highlights;
            self.state.bookmarks = fresh.bookmarks;
            // Only reconcile books removed by the companion. A temporarily absent
            // file must not lose its saved progress on an unrelated settings edit.
            for entry in &self.shelf_books {
                if !fresh.progress.contains_key(&entry.book_id) && !entry.path.is_file() {
                    self.state.forget_progress(&entry.book_id);
                }
            }
            if self.state.full_refresh_every != fresh.full_refresh_every {
                self.state.full_refresh_every = fresh.full_refresh_every;
                self.turn_policy = PageTurnPolicy::new(fresh.full_refresh_every);
            }
            if reflow {
                self.state.preset = fresh.preset;
                self.preset = TypographyPreset::from_name(&self.state.preset)
                    .unwrap_or(TypographyPreset::Classic);
                self.state.font_size_delta = fresh.font_size_delta;
                self.state.line_spacing_delta = fresh.line_spacing_delta;
                self.state.page_margin = fresh.page_margin;
                self.repaginate_preserving_ratio();
            }
        }
        if self.standby_json_path.is_file() {
            self.standby_card = None;
        }
    }

    pub fn poll_transfer_updates(&mut self) -> Option<RefreshMode> {
        if !matches!(self.view, View::Transfer { .. }) {
            return None;
        }
        let server = self.transfer_server.as_ref()?;
        let count = server.change_count();
        if let Some(jump) = server.take_jump() {
            let old_book = self.book_id.clone();
            self.stop_transfer_server();
            if self.book_id == old_book {
                self.push_jump_history();
                self.chapter_index = jump.chapter_index;
                self.pages = self.paginate_chapter_cached(jump.chapter_index);
                self.page_index = jump
                    .block_index
                    .and_then(|block| {
                        self.pages
                            .iter()
                            .position(|page| page.paragraphs.iter().any(|p| p.block_index == block))
                    })
                    .unwrap_or(0);
                self.persist_progress();
            }
            self.view = View::Reader {
                show_menu: false,
                menu_selected: 0,
            };
            return Some(RefreshMode::Full);
        }
        if count != self.last_transfer_change {
            self.sync_transfer_state(count);
            return Some(RefreshMode::Fast);
        }
        None
    }

    fn ensure_transfer_server(&mut self) {
        if self.state.auto_wifi_off && self.device_status.wifi_enabled == Some(false) {
            self.device_status.wifi_enabled = Some(true);
            self.pending_wifi_enabled = Some(true);
        }
        self.wifi_status = crate::transfer::probe_wifi_status();
        if self.transfer_server.is_some() {
            return;
        }
        match TransferServer::start(
            self.base_dir.clone(),
            DEFAULT_TRANSFER_PORT,
            Arc::clone(&self.book),
            true,
        ) {
            Ok(server) => {
                self.last_transfer_change = 0;
                self.transfer_error = None;
                self.transfer_server = Some(server);
            }
            Err(err) => {
                self.transfer_error = Some(err.to_string());
            }
        }
    }

    fn stop_transfer_server(&mut self) {
        if let Some(mut server) = self.transfer_server.take() {
            server.stop();
            // A POST may have completed just before the user tapped Back.
            self.sync_transfer_state(server.change_count());
            self.refresh_library();
            let path = Path::new(&self.book_id);
            if path.parent() == Some(&self.books_dir) && !path.is_file() {
                self.state.forget_progress(&self.book_id);
                self.load_book(Book::demo(), "demo".to_owned());
            }
            self.persist_state();
        }
        self.last_transfer_change = 0;
        if self.state.auto_wifi_off {
            self.device_status.wifi_enabled = Some(false);
            self.pending_wifi_enabled = Some(false);
        }
    }

    #[allow(dead_code)]
    pub fn cached_chapter_count(&self) -> usize {
        self.chapter_cache.len()
    }

    fn enter_standby(&mut self, return_to_home: bool, request_system_suspend: bool) -> RefreshMode {
        self.stop_transfer_server();
        if self.saved_frontlight_before_sleep.is_none() {
            let cur = self
                .device_status
                .frontlight_pct
                .or(self.state.frontlight_pct)
                .unwrap_or(0);
            if cur > 0 {
                self.saved_frontlight_before_sleep = Some(cur);
            }
        }
        self.device_status.frontlight_pct = Some(0);
        self.pending_frontlight = Some(0);
        self.pending_system_suspend = request_system_suspend;
        self.view = View::Standby { return_to_home };
        RefreshMode::Full
    }

    fn wake_from_standby(&mut self, return_to_home: bool) -> RefreshMode {
        self.pending_system_suspend = false;
        if self.effective_auto_frontlight() {
            let _ = self.saved_frontlight_before_sleep.take();
            self.pending_auto_frontlight = Some(true);
        } else {
            self.pending_auto_frontlight = Some(false);
            if let Some(prev) = self.saved_frontlight_before_sleep.take() {
                self.device_status.frontlight_pct = Some(prev);
                self.pending_frontlight = Some(prev);
            }
        }
        self.view = if return_to_home {
            View::Home { selected: 0 }
        } else {
            View::Reader {
                show_menu: false,
                menu_selected: 0,
            }
        };
        RefreshMode::Full
    }

    #[allow(dead_code)]
    pub fn enter_idle_standby(&mut self) -> Option<RefreshMode> {
        if matches!(self.view, View::Standby { .. } | View::Transfer { .. }) {
            return None;
        }
        let return_to_home = matches!(self.view, View::Home { .. } | View::ShelfActions { .. });
        Some(self.enter_standby(return_to_home, true))
    }

    #[allow(dead_code)]
    pub fn recommended_poll_timeout_ms(&self, idle_secs: u64, has_pending_gesture: bool) -> i32 {
        if has_pending_gesture {
            return 100;
        }
        match self.view {
            View::Transfer { .. } => 300,
            View::Standby { .. } => 60_000,
            _ if self.state.idle_standby_secs > 0 => {
                let rem_secs = self.state.idle_standby_secs.saturating_sub(idle_secs);
                let rem_ms = rem_secs.saturating_mul(1000).min(i32::MAX as u64) as i32;
                rem_ms.clamp(1_000, 30_000)
            }
            _ => 30_000,
        }
    }

    fn paginate_chapter_cached(&mut self, ch_idx: usize) -> Rc<[Page]> {
        if let Some(cached) = self.chapter_cache.get(&ch_idx) {
            return cached.clone();
        }
        let config = self.effective_config();
        let pages: Rc<[Page]> = layout::paginate_chapter(
            &self.book.chapters[ch_idx],
            &self.book.footnotes,
            &mut self.font,
            &config,
        )
        .into();
        self.chapter_cache.insert(ch_idx, pages.clone());
        while self.chapter_cache.len() > MAX_CACHED_CHAPTERS {
            if let Some(evict_key) = self
                .chapter_cache
                .keys()
                .copied()
                .max_by_key(|k| k.abs_diff(ch_idx))
            {
                self.chapter_cache.remove(&evict_key);
            } else {
                break;
            }
        }
        pages
    }

    fn open_book(&mut self, book: Book, book_id: String) {
        self.load_book(book, book_id);
        self.persist_progress();
    }

    fn load_book(&mut self, book: Book, book_id: String) {
        let saved = self.state.progress.get(&book_id).cloned();
        let book_id_lower = book_id.to_ascii_lowercase();
        let is_comic = book_id_lower.ends_with(".cbz")
            || (!book.chapters.is_empty()
                && book.chapters.iter().all(|c| {
                    c.blocks.len() == 1
                        && matches!(c.blocks[0], crate::book::TextBlock::Image { .. })
                }));
        let is_reflow_pdf = book_id_lower.ends_with(".pdf") && !is_comic;

        self.cover_thumb = build_cover_thumb(&book);
        self.chapter_cache.clear();
        self.jump_history.clear();
        self.book = Arc::new(book);
        self.book_id = book_id;
        if let Some(land) = saved.as_ref().and_then(|p| p.landscape) {
            self.state.landscape = land;
        }
        // Per-book reading profile isolation: never leak manga RTL into novels/papers.
        self.state.manga_rtl = saved.as_ref().and_then(|p| p.manga_rtl).unwrap_or(false);
        self.state.comic_split_spreads = saved
            .as_ref()
            .and_then(|p| p.comic_split_spreads)
            .unwrap_or(true);
        self.state.auto_crop_margins = saved
            .as_ref()
            .and_then(|p| p.auto_crop_margins)
            .unwrap_or(true);
        if let Some(p_name) = saved.as_ref().and_then(|p| p.preset.as_deref()) {
            if let Some(preset) = TypographyPreset::from_name(p_name) {
                self.preset = preset;
                self.state.preset = p_name.to_string();
            }
        } else if saved.is_none() && is_reflow_pdf {
            self.preset = TypographyPreset::Crisp;
            self.state.preset = "crisp".to_string();
        }
        if let Some(delta) = saved.as_ref().and_then(|p| p.font_size_delta) {
            self.state.font_size_delta = delta;
        }
        let ch = saved
            .as_ref()
            .map(|p| p.chapter_index)
            .unwrap_or(0)
            .min(self.book.chapters.len().saturating_sub(1));
        let pg = saved.as_ref().map(|p| p.page_index).unwrap_or(0);
        self.chapter_index = ch;
        self.pages = self.paginate_chapter_cached(ch);
        self.page_index = pg.min(self.pages.len().saturating_sub(1));
        self.pending_turn_anim = None;
        self.init_toc_collapse_defaults();
    }

    pub fn take_page_turn_anim(
        &mut self,
    ) -> Option<(crate::storage::PageTurnAnim, PageTurnDirection)> {
        let dir = self.pending_turn_anim.take()?;
        if self.state.page_turn_anim == crate::storage::PageTurnAnim::Off {
            return None;
        }
        let now = std::time::Instant::now();
        if self.last_turn_anim_at.is_some_and(|t| {
            now.saturating_duration_since(t) < std::time::Duration::from_millis(320)
        }) {
            self.last_turn_anim_at = Some(now);
            return None;
        }
        self.last_turn_anim_at = Some(now);
        Some((self.state.page_turn_anim, dir))
    }

    fn record_reading_turn(&mut self) {
        let elapsed = self.last_page_turn_at.elapsed().as_secs();
        self.last_page_turn_at = std::time::Instant::now();
        self.state
            .reading_stats
            .record_page_turn(crate::storage::current_day_id(), elapsed);
    }

    fn next_page(&mut self) -> Option<RefreshMode> {
        if self.page_index + 1 < self.pages.len() {
            self.page_index += 1;
            self.pending_turn_anim = Some(PageTurnDirection::Next);
            self.record_reading_turn();
            self.persist_progress();
            return Some(self.turn_policy.next_mode());
        }
        if self.chapter_index + 1 < self.book.chapters.len() {
            self.record_reading_turn();
            self.jump_to_chapter(self.chapter_index + 1, 0);
            self.pending_turn_anim = Some(PageTurnDirection::Next);
            return Some(self.turn_policy.next_mode());
        }
        None
    }

    fn prev_page(&mut self) -> Option<RefreshMode> {
        if self.page_index > 0 {
            self.page_index -= 1;
            self.pending_turn_anim = Some(PageTurnDirection::Prev);
            self.record_reading_turn();
            self.persist_progress();
            return Some(self.turn_policy.next_mode());
        }
        if self.chapter_index > 0 {
            let prev_ch = self.chapter_index - 1;
            self.chapter_index = prev_ch;
            self.pages = self.paginate_chapter_cached(prev_ch);
            self.page_index = self.pages.len().saturating_sub(1);
            self.pending_turn_anim = Some(PageTurnDirection::Prev);
            self.record_reading_turn();
            self.persist_progress();
            return Some(self.turn_policy.next_mode());
        }
        None
    }

    fn jump_to_chapter(&mut self, chapter_index: usize, page_index: usize) {
        self.chapter_index = chapter_index.min(self.book.chapters.len().saturating_sub(1));
        self.pages = self.paginate_chapter_cached(self.chapter_index);
        self.page_index = page_index.min(self.pages.len().saturating_sub(1));
        self.pending_turn_anim = None;
        self.persist_progress();
    }

    fn adjust_font_size(&mut self, delta: i8) {
        self.state.font_size_delta = self
            .state
            .font_size_delta
            .saturating_add(delta)
            .clamp(-6, 12);
        self.repaginate_preserving_ratio();
        self.persist_progress();
    }

    fn cycle_preset(&mut self) {
        self.preset = match self.preset {
            TypographyPreset::Classic => TypographyPreset::Crisp,
            TypographyPreset::Crisp => TypographyPreset::Large,
            TypographyPreset::Large => TypographyPreset::Classic,
        };
        self.state.preset = match self.preset {
            TypographyPreset::Classic => "classic",
            TypographyPreset::Crisp => "crisp",
            TypographyPreset::Large => "large",
        }
        .to_string();
        self.state.font_size_delta = 0;
        self.repaginate_preserving_ratio();
        self.persist_progress();
    }

    fn open_font_picker(&mut self) {
        self.available_fonts = discover_available_fonts();
        let current_idx = self
            .available_fonts
            .iter()
            .position(|e| e.label == self.font.display_label())
            .unwrap_or(0);
        self.view = View::FontPicker {
            selected: current_idx,
        };
    }

    fn select_font(&mut self, idx: usize) -> bool {
        let Some(entry) = self.available_fonts.get(idx).cloned() else {
            return false;
        };
        if let Ok(new_font) = FontFace::from_file_with_label(&entry.path, 0, entry.label.clone()) {
            self.font = new_font;
            self.state.font_spec = Some(entry.id);
            self.repaginate_preserving_ratio();
            self.persist_state();
            return true;
        }
        false
    }

    fn cycle_font(&mut self) {
        if self.available_fonts.len() <= 1 {
            return;
        }
        let current_idx = self
            .available_fonts
            .iter()
            .position(|e| e.label == self.font.display_label())
            .unwrap_or(0);
        for offset in 1..=self.available_fonts.len() {
            let entry = &self.available_fonts[(current_idx + offset) % self.available_fonts.len()];
            if let Ok(new_font) =
                FontFace::from_file_with_label(&entry.path, 0, entry.label.clone())
            {
                self.font = new_font;
                self.state.font_spec = Some(entry.id.clone());
                self.repaginate_preserving_ratio();
                self.persist_state();
                return;
            }
        }
    }

    fn repaginate_preserving_ratio(&mut self) {
        let ratio = if self.pages.len() <= 1 {
            0.0
        } else {
            self.page_index as f32 / (self.pages.len() - 1) as f32
        };
        self.chapter_cache.clear();
        self.pages = self.paginate_chapter_cached(self.chapter_index);
        self.page_index = ((self.pages.len().saturating_sub(1)) as f32 * ratio).round() as usize;
        if let Some(saved) = self.state.progress.get_mut(&self.book_id) {
            saved.page_index = self.page_index;
            saved.total_pages = self.pages.len();
        }
    }

    fn persist_progress(&mut self) {
        self.state.record_progress(
            &self.book_id,
            self.chapter_index,
            self.page_index,
            self.pages.len(),
            self.book.chapters.len(),
        );
        let preset_name = match self.preset {
            TypographyPreset::Classic => "classic",
            TypographyPreset::Crisp => "crisp",
            TypographyPreset::Large => "large",
        };
        self.state.save_book_profile(
            &self.book_id,
            self.state.landscape,
            self.state.manga_rtl,
            self.state.comic_split_spreads,
            self.state.auto_crop_margins,
            preset_name,
            self.state.font_size_delta,
        );
        self.persist_state();
    }

    fn persist_state(&self) {
        if let Err(err) = self.save_state() {
            eprintln!("[state] {err}");
        }
    }

    fn save_state(&self) -> io::Result<()> {
        self.state.save(&self.state_path)
    }
}

fn build_cover_thumb(book: &Book) -> Option<(usize, usize, Vec<u8>)> {
    let (source, is_jpeg) = book.cover.as_ref()?;
    let bytes = source.load_bytes().ok()?;
    let (sw, sh, gray) = decode_image_to_gray(&bytes, *is_jpeg).ok()?;
    let (tw, th, mut fitted) = scale_fit_gray(&gray, sw, sh, 136, 192);
    if tw == 0 || th == 0 {
        return None;
    }
    stretch_contrast(&mut fitted, 0.01, 0.99);
    dither_atkinson_levels(&mut fitted, tw, th, 16);
    Some((tw, th, fitted))
}

fn home_shelf_page(selected: usize) -> usize {
    if selected <= 1 {
        0
    } else {
        (selected - 1) / HOME_SHELF_PAGE_SIZE
    }
}

fn effective_config(preset: TypographyPreset, state: &AppState) -> LayoutConfig {
    use crate::storage::PageMargin;
    let mut cfg = preset.config();
    cfg.ink_gamma = (cfg.ink_gamma + state.ink_gamma_offset).clamp(0.6, 2.4);
    cfg.font_size = (cfg.font_size + state.font_size_delta as f32).clamp(28.0, 72.0);
    cfg.line_height_ratio += state.line_spacing_delta.clamp(-5, 8) as f32 * 0.05;
    cfg.margin_x = match state.page_margin {
        PageMargin::Narrow => cfg.margin_x - 24,
        PageMargin::Standard => cfg.margin_x,
        PageMargin::Wide => cfg.margin_x + 36,
    };
    if state.landscape {
        cfg.page_width = SCREEN_HEIGHT;
        cfg.page_height = SCREEN_WIDTH;
    }
    cfg.auto_crop_margins = state.auto_crop_margins;
    cfg.comic_split_spreads = state.comic_split_spreads;
    cfg.manga_rtl = state.manga_rtl;
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    fn make_test_app() -> Option<App> {
        let font = FontFace::load_default().ok()?;
        let dir = env::temp_dir().join(format!(
            "folio_app_test_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let state_path = dir.join("state.json");
        Some(App::new(
            AppState::default(),
            state_path,
            &dir.join("books"),
            Book::demo(),
            "demo".to_string(),
            font,
            TypographyPreset::Classic,
            0,
            0,
            View::Reader {
                show_menu: false,
                menu_selected: 0,
            },
        ))
    }

    #[test]
    fn shelf_management_confirms_before_reset_or_delete_and_preserves_excerpts() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        std::fs::create_dir_all(&app.books_dir).unwrap();
        let path = app.books_dir.join("sample.txt");
        std::fs::write(&path, "第一章 试读\n文字。\n第二章 新章\n完。").unwrap();
        app.refresh_library();
        let id = path.display().to_string();
        app.view = View::Home { selected: 0 };
        let sort_x = ui::home_sort_x(app.home_total_pages());
        app.handle_tap(sort_x + 12, HOME_SHELF_TOP);
        assert_eq!(
            AppState::load(&app.state_path).shelf_sort,
            crate::storage::ShelfSort::Title
        );
        app.handle_tap(120, HOME_SHELF_ROW_Y + 30);
        assert_eq!(app.book_id, id);
        app.state
            .add_highlight(&id, "试读", "新章", 0, 0, "完。".into());
        app.handle_command(AppCommand::OpenHome);
        app.handle_tap(ui::HOME_MANAGE_X + 10, HOME_SHELF_ROW_Y + 30);
        app.handle_command(AppCommand::ResetSelected);
        assert!(app.state.progress.contains_key(&id));
        app.handle_command(AppCommand::Confirm);
        assert_eq!((app.chapter_index, app.page_index), (0, 0));
        assert!(!AppState::load(&app.state_path).progress.contains_key(&id));
        assert!(path.exists());
        app.handle_command(AppCommand::DeleteSelected);
        app.handle_command(AppCommand::Back);
        assert!(path.exists());
        app.handle_command(AppCommand::DeleteSelected);
        assert!(path.exists());
        app.handle_command(AppCommand::Confirm);
        assert!(!path.exists());
        assert!(app.shelf_books.is_empty());
        assert_eq!(app.book_id, "demo");
        app.handle_command(AppCommand::Quit);
        let disk = AppState::load(&app.state_path);
        assert_eq!(disk.last_book, None);
        assert!(disk.progress.is_empty());
        assert_eq!(disk.highlights.len(), 1);
        std::fs::remove_dir_all(&app.base_dir).unwrap();
    }

    #[test]
    fn reader_commands_tap_zones_and_bookmarks_work() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        assert!(app.cover_thumb.is_some());
        assert!(app.pages.len() >= 2);

        // Right tap zone turns page forward.
        assert!(app.handle_tap(960, 700).is_some());
        assert_eq!(app.page_index, 1);

        // Left tap zone turns page back.
        assert!(app.handle_tap(100, 700).is_some());
        assert_eq!(app.page_index, 0);
        assert!(app.state.reading_stats.total_pages >= 2);

        // Center tap zone opens quick menu.
        assert_eq!(app.handle_tap(536, 700), Some(RefreshMode::Fast));
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        ));

        // Top bar button 1 ("摘录 / 查词"): select and confirm a whole paragraph, then reopen menu.
        let (sel_x, sel_w) = ui::menu_top_btn_rect(1);
        assert_eq!(
            app.handle_tap(sel_x + sel_w / 2, 120),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(app.view, View::SelectParagraph { selected: 0 }));
        assert!(app.state.highlights.is_empty());
        app.handle_command(AppCommand::Confirm);
        assert_eq!(app.state.highlights.len(), 1);
        app.handle_command(AppCommand::ToggleMenu);

        // Switch to Display tab (index 1) and tap frontlight +/- controls.
        let (disp_x, disp_w) = ui::menu_tab_rect(1);
        assert_eq!(
            app.handle_tap(disp_x + disp_w / 2, ui::MENU_TAB_Y + 20),
            Some(RefreshMode::Fast)
        );
        let fl_y = ui::MENU_CTRL_Y + 40;
        assert_eq!(app.handle_tap(704, fl_y), Some(RefreshMode::Fast));
        assert_eq!(app.device_status.frontlight_pct, Some(10));
        assert_eq!(app.take_pending_frontlight(), Some(10));
        assert_eq!(app.state.auto_frontlight, Some(false));
        assert_eq!(app.take_pending_auto_frontlight(), Some(false));
        assert_eq!(app.handle_tap(185, fl_y), Some(RefreshMode::Fast));
        assert_eq!(app.device_status.frontlight_pct, Some(0));
        assert_eq!(app.take_pending_frontlight(), Some(0));

        // Tap open live-preview band between top bar and bottom panel closes menu.
        assert_eq!(app.handle_tap(200, 400), Some(RefreshMode::Partial));
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: false,
                ..
            }
        ));

        // Swipe gestures mirror touch navigation.
        assert!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Left))
                .is_some()
        );
        assert_eq!(app.page_index, 1);
        assert!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Right))
                .is_some()
        );
        assert_eq!(app.page_index, 0);
        assert_eq!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Up)),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        ));
        assert_eq!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Down)),
            Some(RefreshMode::Partial)
        );
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: false,
                ..
            }
        ));

        // Double invert & standby dashboard uses saved highlight.
        assert_eq!(
            app.handle_command(AppCommand::ToggleInvert),
            Some(RefreshMode::Full)
        );
        assert!(app.state.inverted);
        assert_eq!(
            app.handle_command(AppCommand::OpenStandby),
            Some(RefreshMode::Full)
        );
        let _ = app.render();

        // Highlights manager: open via top bar button 3 ("书摘 1"), jump back, and delete.
        assert_eq!(
            app.handle_command(AppCommand::ToggleInvert),
            Some(RefreshMode::Full)
        );
        app.view = View::Reader {
            show_menu: true,
            menu_selected: 0,
        };
        let (hl_x, hl_w) = ui::menu_top_btn_rect(3);
        assert_eq!(
            app.handle_tap(hl_x + hl_w / 2, 120),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Highlights { .. }));
        let _ = app.render();
        // Tap top highlight card jumps back to saved chapter/page.
        assert_eq!(
            app.handle_tap(300, HIGHLIGHT_CARD_Y + 40),
            Some(RefreshMode::Full)
        );
        assert_eq!((app.chapter_index, app.page_index), (0, 0));

        // TOC progress quick-jump scrubber.
        assert_eq!(
            app.handle_command(AppCommand::OpenToc),
            Some(RefreshMode::Full)
        );
        assert_eq!(
            app.handle_command(AppCommand::JumpPercent(50)),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.chapter_index, 1);

        // Delete highlight from Highlights view.
        assert_eq!(
            app.handle_command(AppCommand::OpenHighlights),
            Some(RefreshMode::Full)
        );
        assert_eq!(
            app.handle_command(AppCommand::DeleteSelected),
            Some(RefreshMode::Fast)
        );
        assert!(app.state.highlights.is_empty());

        // Home shelf pagination handles multi-page lists cleanly.
        app.shelf_books = (0..8)
            .map(|i| ShelfBook {
                path: PathBuf::from(format!("/tmp/b{i}.txt")),
                book_id: format!("/tmp/b{i}.txt"),
                title: format!("书名 {i}"),
                author: Some("作者".to_string()),
                chapters_hint: 2,
                format: "TXT".to_string(),
                folder: None,
                read_only: false,
            })
            .collect();
        assert_eq!(app.home_total_pages(), 2);
        app.view = View::Home { selected: 0 };
        assert_eq!(
            app.handle_command(AppCommand::ShelfPageNext),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.view, View::Home { selected: 7 });
        let _ = app.render();

        // Standby mode cycles Dashboard -> Cover -> Wallpaper -> Dashboard and renders Cover.
        assert_eq!(app.state.standby_mode, StandbyMode::Dashboard);
        assert_eq!(
            app.handle_command(AppCommand::CycleStandbyMode),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.state.standby_mode, StandbyMode::Cover);
        app.view = View::Standby {
            return_to_home: true,
        };
        let cover_canvas = app.render();
        assert_eq!(cover_canvas.get_pixel(50, 1448 - 132), Some(0x11));
        assert_eq!(
            app.handle_command(AppCommand::CycleStandbyMode),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.state.standby_mode, StandbyMode::Wallpaper);
        assert_eq!(
            app.handle_command(AppCommand::CycleStandbyMode),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.state.standby_mode, StandbyMode::Dashboard);
    }

    #[test]
    fn left_hand_reverses_pagepress_and_taps_and_refresh_can_be_disabled() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.handle_command(AppCommand::ToggleMenu);
        // Controls tab (index 2): row 1 left = Left-handed toggle.
        let (ctrl_x, ctrl_w) = ui::menu_tab_rect(2);
        app.handle_tap(ctrl_x + ctrl_w / 2, ui::MENU_TAB_Y + 20);
        app.handle_tap(200, ui::MENU_CTRL_Y + ui::MENU_ROW_H + 40);
        assert!(app.state.left_handed);
        // Display tab (index 1): row 3 left = Full refresh cycle.
        let (disp_x, disp_w) = ui::menu_tab_rect(1);
        app.handle_tap(disp_x + disp_w / 2, ui::MENU_TAB_Y + 20);
        for every in [15, 0, 6, 10] {
            app.handle_tap(200, ui::MENU_CTRL_Y + 3 * ui::MENU_ROW_H + 40);
            assert_eq!(app.state.full_refresh_every, every);
            for _ in 1..if every == 0 { 32 } else { every } {
                assert_eq!(app.turn_policy.next_mode(), RefreshMode::Partial);
            }
            if every > 0 {
                assert_eq!(app.turn_policy.next_mode(), RefreshMode::Full);
            } else {
                app.page_index = app.pages.len() - 1;
                assert_eq!(app.next_page(), Some(RefreshMode::Partial));
                assert_eq!(app.prev_page(), Some(RefreshMode::Partial));
                app.page_index = 0;
            }
        }
        app.handle_command(AppCommand::Back);
        let press = |button| InputEvent::PagePress {
            button,
            kind: PressKind::Short,
        };
        app.handle_input(press(PagePressButton::Left));
        assert_eq!(app.page_index, 1);
        app.handle_input(press(PagePressButton::Right));
        assert_eq!(app.page_index, 0);
        app.handle_tap(45, 450);
        assert_eq!(app.page_index, 1);
        app.handle_tap(990, 450);
        assert_eq!(app.page_index, 0);
    }

    #[test]
    fn line_spacing_and_margin_reflow_and_invalidate_other_chapters() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        for cmd in [
            AppCommand::AdjustLineSpacing(3),
            AppCommand::CyclePageMargin,
        ] {
            app.jump_to_chapter(1, 0);
            app.jump_to_chapter(0, 0);
            assert_eq!(app.cached_chapter_count(), 2);
            let before = app.pages.clone();
            app.handle_command(cmd);
            assert_eq!(app.cached_chapter_count(), 1);
            assert_ne!(before, app.pages);
        }
        let saved = AppState::load(&app.state_path);
        assert_eq!(saved.page_margin, crate::storage::PageMargin::Wide);
        assert_eq!(saved.line_spacing_delta, 3);
    }

    #[test]
    fn paragraph_picker_uses_source_text_even_on_a_continuation_page() {
        use crate::book::{InlineSpan, TextBlock};
        let Some(mut app) = make_test_app() else {
            return;
        };
        let text = "窗外的白雪落在了地上。".repeat(90);
        Arc::make_mut(&mut app.book).chapters[0].blocks = vec![
            TextBlock::Paragraph(vec![InlineSpan::plain("首段。")]),
            TextBlock::Paragraph(vec![InlineSpan::plain(&text), InlineSpan::plain("末尾。")]),
        ];
        app.repaginate_preserving_ratio();
        app.handle_command(AppCommand::SaveBookmark);
        app.handle_command(AppCommand::PageNext);
        assert_eq!(app.view, View::SelectParagraph { selected: 1 });
        app.handle_tap(500, app.pages[0].paragraphs[0].top + 10);
        assert_eq!(app.view, View::SelectParagraph { selected: 0 });
        app.handle_command(AppCommand::Back);
        assert!(app.state.highlights.is_empty());
        app.handle_command(AppCommand::PageNext);
        assert_eq!(app.pages[1].paragraphs[0].block_index, 1);
        app.handle_command(AppCommand::SaveBookmark);
        app.handle_tap(900, ui::SELECT_Y + 48);
        assert_eq!(app.state.highlights[0].excerpt, format!("{text}末尾。"));
        assert_eq!(app.state.highlights[0].page_index, 1);
    }

    #[test]
    fn wireless_updates_reflow_then_jump_to_the_matching_paragraph() {
        use crate::transfer::tests::request;
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.jump_to_chapter(1, 0);
        app.jump_to_chapter(0, 0);
        app.handle_command(AppCommand::OpenTransfer);
        let port = app.transfer_server.as_ref().unwrap().port();
        let config = r#"{"preset":"large","font_size_delta":2,"page_margin":"wide","line_spacing_delta":2,"full_refresh_every":0,"left_handed":true,"touch_calibration":{"swap_xy":true,"flip_y":true}}"#;
        request(port, "/api/config", Some(config), 200);
        let saved = AppState::load(&app.state_path);
        assert!(saved.left_handed && saved.touch_calibration.swap_xy);
        assert_eq!(saved.full_refresh_every, 0);
        assert_eq!(app.poll_transfer_updates(), Some(RefreshMode::Fast));
        assert_eq!(app.preset, TypographyPreset::Large);
        assert_eq!(app.effective_config().font_size, 58.0);
        assert_eq!(app.cached_chapter_count(), 1);
        assert!(app.state.touch_calibration.flip_y);
        assert_eq!(app.poll_transfer_updates(), None);
        let hits = request(port, "/api/search?q=github.com", None, 200);
        let target = &hits["hits"][0];
        let block = target["block_index"].as_u64().unwrap() as usize;
        let jump = serde_json::json!({"chapter_index":target["chapter_index"],"block_index":block});
        request(port, "/api/jump", Some(&jump.to_string()), 200);
        assert_eq!(app.poll_transfer_updates(), Some(RefreshMode::Full));
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: false,
                ..
            }
        ));
        assert!(app.transfer_server.is_none());
        assert_eq!(app.chapter_index, 1);
        assert!(app.page_index > 0);
        assert!(
            app.pages[app.page_index]
                .paragraphs
                .iter()
                .any(|r| r.block_index == block)
        );
        assert_eq!(
            AppState::load(&app.state_path).progress["demo"].page_index,
            app.page_index
        );
        app.handle_command(AppCommand::OpenTransfer);
        let port = app.transfer_server.as_ref().unwrap().port();
        request(port, "/api/config", Some(r#"{"left_handed":false}"#), 200);
        // Back before the next poll must retain a completed POST.
        app.handle_command(AppCommand::Back);
        assert!(!app.state.left_handed);
        assert!(!AppState::load(&app.state_path).left_handed);
        std::fs::remove_dir_all(&app.base_dir).unwrap();
    }

    #[test]
    fn chapter_cache_caches_visits_and_clears_on_preset_change() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        assert_eq!(app.cached_chapter_count(), 1);
        app.jump_to_chapter(1, 0);
        assert_eq!(app.cached_chapter_count(), 2);
        app.jump_to_chapter(0, 0);
        assert_eq!(app.cached_chapter_count(), 2);
        app.cycle_preset();
        assert_eq!(app.cached_chapter_count(), 1);
    }

    #[test]
    fn idle_standby_and_adaptive_poll_timeout_behave_safely() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        assert_eq!(app.recommended_poll_timeout_ms(0, true), 100);
        assert_eq!(app.recommended_poll_timeout_ms(0, false), 30_000);
        assert_eq!(app.recommended_poll_timeout_ms(595, false), 5_000);
        assert_eq!(app.recommended_poll_timeout_ms(600, false), 1_000);

        app.view = View::Transfer {
            return_to_home: false,
        };
        assert_eq!(app.recommended_poll_timeout_ms(120, false), 300);
        assert_eq!(app.enter_idle_standby(), None);

        app.view = View::Reader {
            show_menu: false,
            menu_selected: 0,
        };
        assert_eq!(app.enter_idle_standby(), Some(RefreshMode::Full));
        assert!(app.take_pending_system_suspend());
        assert!(matches!(
            app.view,
            View::Standby {
                return_to_home: false
            }
        ));
        assert_eq!(app.recommended_poll_timeout_ms(0, false), 60_000);
        assert_eq!(app.enter_idle_standby(), None);
    }

    #[test]
    fn standby_ignores_touch_swipe_and_pagepress_and_system_tab_works() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.device_status.frontlight_pct = Some(50);
        app.device_status.auto_frontlight = Some(true);
        app.state.auto_frontlight = Some(true);

        // System-initiated suspend should NOT request powerButton again.
        assert_eq!(
            app.handle_input(InputEvent::SystemSuspend),
            Some(RefreshMode::Full)
        );
        assert!(!app.take_pending_system_suspend());
        assert!(matches!(app.view, View::Standby { .. }));

        // Accidental touch, swipe, and PagePress must NOT wake from Standby.
        assert_eq!(app.handle_input(InputEvent::Tap { x: 500, y: 700 }), None);
        assert_eq!(app.handle_input(InputEvent::Swipe(SwipeDir::Left)), None);
        assert_eq!(app.handle_input(InputEvent::Swipe(SwipeDir::Up)), None);
        assert_eq!(
            app.handle_input(InputEvent::PagePress {
                button: PagePressButton::Right,
                kind: PressKind::Short,
            }),
            None
        );
        assert!(matches!(app.view, View::Standby { .. }));

        // SystemResume wakes cleanly and restores auto-brightness mode.
        assert_eq!(
            app.handle_input(InputEvent::SystemResume),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Reader { .. }));
        assert_eq!(app.take_pending_auto_frontlight(), Some(true));

        // Open menu -> System tab (index 3), toggle auto-brightness off via slider row right pill,
        // tap far-left of brightness track to turn off, drag across track to set exact brightness,
        // set idle standby to 15 min (900s), toggle auto Wi-Fi off, and tap deep sleep.
        app.handle_command(AppCommand::ToggleMenu);
        let (sx, sw) = ui::menu_tab_rect(3);
        app.handle_tap(sx + sw / 2, ui::MENU_TAB_Y + 20);
        assert_eq!(app.menu_tab, ui::MenuTab::System);

        // Toggle auto frontlight off (right pill on Row 0)
        app.handle_tap(890, ui::MENU_CTRL_Y + 40);
        assert_eq!(app.state.auto_frontlight, Some(false));
        assert_eq!(app.take_pending_auto_frontlight(), Some(false));

        // Tap far-left of progress bar -> 0% (off)
        app.handle_tap(ui::FL_TRACK_X + 4, ui::MENU_CTRL_Y + 40);
        assert_eq!(app.state.frontlight_pct, Some(0));
        assert_eq!(app.device_status.frontlight_pct, Some(0));

        // Drag across progress bar -> 80% (and auto_frontlight stays false)
        assert_eq!(
            app.handle_input(InputEvent::Drag {
                start_x: 240,
                start_y: ui::MENU_CTRL_Y + 40,
                end_x: 520,
                end_y: ui::MENU_CTRL_Y + 42,
            }),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.state.frontlight_pct, Some(80));
        assert_eq!(app.device_status.frontlight_pct, Some(80));
        assert_eq!(app.state.auto_frontlight, Some(false));

        // Drag reading progress scrubber bar -> jumps cleanly inside book
        assert_eq!(
            app.handle_input(InputEvent::Drag {
                start_x: ui::MENU_SCRUB_TRACK_X + 40,
                start_y: ui::MENU_SCRUB_Y + 30,
                end_x: ui::MENU_SCRUB_TRACK_X + ui::MENU_SCRUB_TRACK_W / 2,
                end_y: ui::MENU_SCRUB_Y + 32,
            }),
            Some(RefreshMode::Full)
        );

        // Row 1 timeout: 3rd pill = 15 min (900s)
        let seg_x = 220usize;
        let seg_gap = 12usize;
        let seg_w = (SCREEN_WIDTH - ui::MENU_PAD_X - seg_x - seg_gap * 4) / 5;
        app.handle_tap(
            seg_x + 2 * (seg_w + seg_gap) + seg_w / 2,
            ui::MENU_CTRL_Y + ui::MENU_ROW_H + 40,
        );
        assert_eq!(app.state.idle_standby_secs, 900);

        // Row 2 3-pill layout: col 0 = Wi-Fi Manager, col 1 = Eco Mode, col 2 = Language
        let left_x = ui::MENU_PAD_X;
        let right_edge = SCREEN_WIDTH - ui::MENU_PAD_X;
        let col_gap = 14usize;
        let col_w = (right_edge - left_x - col_gap * 2) / 3;
        app.handle_tap(
            left_x + col_w + col_gap + col_w / 2,
            ui::MENU_CTRL_Y + 2 * ui::MENU_ROW_H + 40,
        );
        assert!(app.state.eco_mode);
        assert!(app.state.auto_wifi_off);
        assert_eq!(app.take_pending_wifi_enabled(), Some(false));

        // Row 3 col 2 (right pill): deep sleep now
        app.handle_tap(
            left_x + (col_w + col_gap) * 2 + col_w / 2,
            ui::MENU_CTRL_Y + 3 * ui::MENU_ROW_H + 40,
        );
        assert!(matches!(app.view, View::Standby { .. }));
        assert!(app.take_pending_system_suspend());
    }

    #[test]
    fn footer_tap_cycles_mode_and_font_size_delta_clamps() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        assert_eq!(app.state.footer_mode, FooterMode::Progress);
        assert_eq!(
            app.handle_tap(536, SCREEN_HEIGHT - 60),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.state.footer_mode, FooterMode::BookProgress);
        assert_eq!(
            app.handle_tap(536, SCREEN_HEIGHT - 60),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.state.footer_mode, FooterMode::TimeRemaining);
        assert_eq!(
            app.handle_tap(536, SCREEN_HEIGHT - 60),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.state.footer_mode, FooterMode::BatteryStatus);
        assert_eq!(
            app.handle_tap(536, SCREEN_HEIGHT - 60),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.state.footer_mode, FooterMode::MiniBar);
        assert_eq!(
            app.handle_tap(536, SCREEN_HEIGHT - 60),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.state.footer_mode, FooterMode::Progress);

        assert_eq!(
            app.handle_command(AppCommand::AdjustFontSize(20)),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.state.font_size_delta, 12);
        assert_eq!(
            app.handle_command(AppCommand::AdjustFontSize(-40)),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.state.font_size_delta, -6);
        let _ = app.render();
    }

    #[test]
    fn files_view_switches_tabs_applies_assets_and_confirms_delete() {
        let dir = std::env::temp_dir().join(format!(
            "folio_files_view_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let books_dir = dir.join("books");
        let logs_dir = dir.join("logs");
        let wp_dir = dir.join("wallpapers");
        let dicts_dir = dir.join("dicts");
        std::fs::create_dir_all(&books_dir).unwrap();
        std::fs::create_dir_all(&logs_dir).unwrap();
        std::fs::create_dir_all(&wp_dir).unwrap();
        std::fs::create_dir_all(&dicts_dir).unwrap();
        std::fs::write(books_dir.join("note.txt"), "书名：笔记\n\n正文。").unwrap();
        std::fs::write(logs_dir.join("probe.log"), "ok").unwrap();
        std::fs::write(wp_dir.join("sleep.png"), b"png").unwrap();
        std::fs::write(dicts_dir.join("mini.ifo"), "StarDict's dict ifo file\n").unwrap();
        std::fs::write(dicts_dir.join("mini.idx.gz"), b"gz").unwrap();

        let Ok(font) = FontFace::load_default() else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let mut app = App::new(
            AppState::default(),
            dir.join("state.json"),
            &books_dir,
            Book::demo(),
            "demo".to_string(),
            font,
            TypographyPreset::Classic,
            0,
            0,
            View::Home { selected: 0 },
        );

        assert_eq!(
            app.handle_command(AppCommand::OpenFiles),
            Some(RefreshMode::Full)
        );
        let _ = app.render();
        // Switch to Dicts tab via tap (index 3), confirm .ifo/.idx.gz listed, delete mini.idx.gz.
        let (dx, dw) = ui::files_tab_rect(3);
        assert_eq!(
            app.handle_tap(dx + dw / 2, ui::FILES_TAB_Y + 20),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(
            app.view,
            View::Files {
                tab: ui::FileTab::Dicts,
                ..
            }
        ));
        assert_eq!(app.list_tab_files(ui::FileTab::Dicts).len(), 2);
        assert_eq!(
            app.handle_command(AppCommand::DeleteSelected),
            Some(RefreshMode::Fast)
        );
        assert_eq!(
            app.handle_command(AppCommand::Confirm),
            Some(RefreshMode::Full)
        );
        assert!(!dicts_dir.join("mini.idx.gz").exists());

        // Switch to Logs tab via tap (index 4).
        let (tx, tw) = ui::files_tab_rect(4);
        assert_eq!(
            app.handle_tap(tx + tw / 2, ui::FILES_TAB_Y + 20),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(
            app.view,
            View::Files {
                tab: ui::FileTab::Logs,
                ..
            }
        ));
        // Delete probe.log with confirmation.
        assert_eq!(
            app.handle_command(AppCommand::DeleteSelected),
            Some(RefreshMode::Fast)
        );
        assert_eq!(
            app.handle_command(AppCommand::Confirm),
            Some(RefreshMode::Full)
        );
        assert!(!logs_dir.join("probe.log").exists());

        // Switch to Wallpapers and activate sleep.png -> Standby preview.
        let (wx, ww) = ui::files_tab_rect(2);
        app.handle_tap(wx + ww / 2, ui::FILES_TAB_Y + 20);
        assert_eq!(
            app.handle_command(AppCommand::Confirm),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.state.active_wallpaper.as_deref(), Some("sleep.png"));
        assert_eq!(app.state.standby_mode, StandbyMode::Wallpaper);
        assert!(matches!(app.view, View::Standby { .. }));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn power_and_lid_events_toggle_standby_and_restore_frontlight() {
        let Ok(font) = FontFace::load_default() else {
            return;
        };
        let mut app = App::new(
            AppState::default(),
            PathBuf::from("/tmp/folio_power_test_state.json"),
            Path::new("/tmp"),
            Book::demo(),
            "demo".to_string(),
            font,
            TypographyPreset::Classic,
            0,
            0,
            View::Reader {
                show_menu: false,
                menu_selected: 0,
            },
        );
        app.device_status.frontlight_pct = Some(60);

        assert_eq!(
            app.handle_input(InputEvent::LidClosed),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Standby { .. }));
        assert_eq!(app.take_pending_frontlight(), Some(0));
        assert_eq!(app.device_status.frontlight_pct, Some(0));

        // Duplicate LidClosed is a no-op.
        assert_eq!(app.handle_input(InputEvent::LidClosed), None);

        assert_eq!(
            app.handle_input(InputEvent::LidOpened),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Reader { .. }));
        assert_eq!(app.take_pending_frontlight(), Some(60));
        assert_eq!(app.device_status.frontlight_pct, Some(60));

        assert_eq!(
            app.handle_input(InputEvent::PowerToggle),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Standby { .. }));
        assert_eq!(app.take_pending_frontlight(), Some(0));
        assert_eq!(
            app.handle_input(InputEvent::PowerToggle),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Reader { .. }));
        assert_eq!(app.take_pending_frontlight(), Some(60));
        let _ = std::fs::remove_file("/tmp/folio_power_test_state.json");
    }

    #[test]
    fn jump_history_records_toc_and_percent_jumps_and_returns_to_origin() {
        let Ok(font) = FontFace::load_default() else {
            return;
        };
        let mut app = App::new(
            AppState::default(),
            PathBuf::from("/tmp/folio_jump_test_state.json"),
            Path::new("/tmp"),
            Book::demo(),
            "demo".to_string(),
            font,
            TypographyPreset::Classic,
            0,
            1,
            View::Reader {
                show_menu: false,
                menu_selected: 0,
            },
        );
        assert!(!app.can_jump_back());
        app.view = View::Toc { selected: 2 };
        app.handle_command(AppCommand::Confirm);
        assert_eq!(app.chapter_index, 2);
        assert!(app.can_jump_back());

        app.handle_command(AppCommand::JumpPercent(50));
        let mid_ch = app.chapter_index;
        assert_eq!(
            app.handle_command(AppCommand::JumpBack),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.chapter_index, 2);
        assert_eq!(
            app.handle_command(AppCommand::JumpBack),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.chapter_index, 0);
        assert_eq!(app.page_index, 1);
        assert!(!app.can_jump_back());
        let _ = mid_ch;
        let _ = std::fs::remove_file("/tmp/folio_jump_test_state.json");
    }

    #[test]
    fn toc_numeric_keypad_jumps_to_target_chapter_and_records_history() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.view = View::Toc { selected: 0 };
        app.handle_command(AppCommand::OpenTocJump);
        app.handle_command(AppCommand::KeypadInput(ui::KeypadKey::Digit(3)));
        assert_eq!(
            app.view,
            View::TocJump {
                digits: "3".to_string()
            }
        );
        app.handle_command(AppCommand::KeypadInput(ui::KeypadKey::Confirm));
        assert_eq!(app.chapter_index, 2);
        assert!(app.can_jump_back());
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn landscape_mode_rotates_canvas_and_inverse_maps_reader_taps() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.handle_command(AppCommand::ToggleLandscape);
        assert!(app.state.landscape);
        let cfg = app.effective_config();
        assert_eq!(
            (cfg.page_width, cfg.page_height),
            (SCREEN_HEIGHT, SCREEN_WIDTH)
        );
        let frame = app.render();
        // Physical framebuffer stays 1072×1448 after 90° CW rotation.
        assert_eq!(
            (frame.width(), frame.height()),
            (SCREEN_WIDTH, SCREEN_HEIGHT)
        );
        // Physical bottom tap (y > 0.72 * 1448) maps to logical right-zone next-page tap.
        app.page_index = 0;
        let _ = app.handle_tap(500, SCREEN_HEIGHT - 120);
        assert!(app.page_index >= 1 || app.chapter_index >= 1);
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn landscape_transparent_wallpaper_overlays_rotated_page() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        std::fs::create_dir_all(&app.wallpapers_dir).unwrap();
        let wp_path = app.wallpapers_dir.join("overlay.png");

        // Build a tiny RGBA PNG: top half fully transparent, bottom half opaque dark gray.
        let (w, h) = (8u32, 8u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in h / 2..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = 0x20;
                rgba[i + 1] = 0x20;
                rgba[i + 2] = 0x20;
                rgba[i + 3] = 0xFF;
            }
        }
        {
            let file = std::fs::File::create(&wp_path).unwrap();
            let mut enc = png::Encoder::new(file, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&rgba).unwrap();
        }

        app.refresh_library();
        app.state.landscape = true;
        app.state.standby_mode = StandbyMode::Wallpaper;
        app.state.active_wallpaper = Some("overlay.png".to_string());
        app.view = View::Standby {
            return_to_home: false,
        };

        let frame = app.render();
        assert_eq!(
            (frame.width(), frame.height()),
            (SCREEN_WIDTH, SCREEN_HEIGHT)
        );
        // Transparent top half must preserve dark ink pixels from the rotated landscape page.
        let mut dark_in_top_half = 0usize;
        for y in 0..SCREEN_HEIGHT / 2 {
            for x in 0..SCREEN_WIDTH {
                if frame.get_pixel(x, y).unwrap_or(0xFF) < 0xA0 {
                    dark_in_top_half += 1;
                }
            }
        }
        assert!(
            dark_in_top_half > 200,
            "expected rotated reader text visible through transparent top half, got {dark_in_top_half} dark pixels"
        );
        let _ = std::fs::remove_dir_all(&app.base_dir);
    }

    #[test]
    fn select_paragraph_lookup_opens_stardict_dictionary_view() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.view = View::SelectParagraph { selected: 0 };
        assert_eq!(
            app.handle_command(AppCommand::LookupSelected),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Dictionary { .. }));
        let _ = app.render();
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn dog_ear_bookmark_toggles_from_top_right_corner_and_jumps_from_bookmarks_tab() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        assert!(!app.is_current_page_bookmarked());
        // Tap top-right corner to add dog-ear bookmark.
        assert_eq!(
            app.handle_tap(SCREEN_WIDTH - 40, 40),
            Some(RefreshMode::Fast)
        );
        assert!(app.is_current_page_bookmarked());
        let marked = app.render();
        assert_eq!(marked.get_pixel(SCREEN_WIDTH - 10, 5), Some(0x22));

        // Navigate elsewhere, open Highlights -> Bookmarks tab, tap card to jump back.
        app.jump_to_chapter(1, 0);
        app.handle_command(AppCommand::OpenHighlights);
        let (bx, bw) = ui::highlights_tab_rect(1);
        assert_eq!(
            app.handle_tap(bx + bw / 2, ui::HIGHLIGHTS_TAB_Y + 20),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.highlights_tab, ui::HighlightsTab::Bookmarks);
        let _ = app.render();
        assert_eq!(
            app.handle_tap(300, HIGHLIGHT_CARD_Y + 40),
            Some(RefreshMode::Full)
        );
        assert_eq!((app.chapter_index, app.page_index), (0, 0));

        // Tap top-right corner again to remove dog-ear bookmark.
        app.handle_tap(SCREEN_WIDTH - 40, 40);
        assert!(!app.is_current_page_bookmarked());
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn left_edge_swipe_adjusts_frontlight_and_shows_hud_toast() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        assert_eq!(
            app.handle_input(InputEvent::EdgeSwipe {
                left_edge: true,
                up: true,
            }),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.device_status.frontlight_pct, Some(10));
        assert!(app.hud_toast.is_some());
        let _ = app.render();

        assert_eq!(
            app.handle_input(InputEvent::EdgeSwipe {
                left_edge: true,
                up: false,
            }),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.device_status.frontlight_pct, Some(0));

        // Disabling edge_brightness falls back to normal vertical swipe.
        app.state.edge_brightness = false;
        assert_eq!(
            app.handle_input(InputEvent::EdgeSwipe {
                left_edge: true,
                up: true,
            }),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn tap_zone_presets_route_one_hand_and_vertical_taps() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.state.tap_zone_mode = crate::storage::TapZoneMode::OneHand;
        // Left-bottom area still advances forward in OneHand mode.
        assert!(app.handle_tap(120, 1000).is_some());
        assert_eq!(app.page_index, 1);
        // Top-left goes back.
        assert!(app.handle_tap(120, 300).is_some());
        assert_eq!(app.page_index, 0);
        // Top-middle opens menu.
        assert_eq!(app.handle_tap(536, 260), Some(RefreshMode::Fast));
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        ));
        app.handle_command(AppCommand::ToggleMenu);

        app.state.tap_zone_mode = crate::storage::TapZoneMode::Vertical;
        // Bottom 40% advances forward.
        assert!(app.handle_tap(536, 1100).is_some());
        assert_eq!(app.page_index, 1);
        // Top 30% goes back.
        assert!(app.handle_tap(536, 250).is_some());
        assert_eq!(app.page_index, 0);
        // Middle 30% opens menu.
        assert_eq!(app.handle_tap(536, 650), Some(RefreshMode::Fast));
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn tabbed_reader_menu_switches_tabs_scrubs_progress_and_keeps_live_preview() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.handle_command(AppCommand::ToggleMenu);
        // Scrub to ~50% while keeping menu open.
        assert_eq!(
            app.handle_tap(
                ui::MENU_SCRUB_TRACK_X + ui::MENU_SCRUB_TRACK_W / 2,
                ui::MENU_SCRUB_Y + 30
            ),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.chapter_index, 1);
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        ));

        // Render every menu tab to ensure zero panics and valid dimensions.
        for (i, tab) in ui::MenuTab::ALL.into_iter().enumerate() {
            let (tx, tw) = ui::menu_tab_rect(i);
            assert_eq!(
                app.handle_tap(tx + tw / 2, ui::MENU_TAB_Y + 20),
                Some(RefreshMode::Fast)
            );
            assert_eq!(app.menu_tab, tab);
            let frame = app.render();
            assert_eq!(
                (frame.width(), frame.height()),
                (SCREEN_WIDTH, SCREEN_HEIGHT)
            );
        }

        // Waveform (middle button) and Page-turn anim (right button) inside Display tab row 3.
        let (dx, dw) = ui::menu_tab_rect(1);
        app.handle_tap(dx + dw / 2, ui::MENU_TAB_Y + 20);
        let initial = app.state.partial_waveform;
        app.handle_tap(536, ui::MENU_CTRL_Y + 3 * ui::MENU_ROW_H + 40);
        assert_ne!(app.state.partial_waveform, initial);

        assert_eq!(app.state.page_turn_anim, crate::storage::PageTurnAnim::Curl);
        app.handle_tap(860, ui::MENU_CTRL_Y + 3 * ui::MENU_ROW_H + 40);
        assert_eq!(
            app.state.page_turn_anim,
            crate::storage::PageTurnAnim::Slide
        );
        app.handle_tap(860, ui::MENU_CTRL_Y + 3 * ui::MENU_ROW_H + 40);
        assert_eq!(app.state.page_turn_anim, crate::storage::PageTurnAnim::Off);
        app.handle_tap(860, ui::MENU_CTRL_Y + 3 * ui::MENU_ROW_H + 40);
        assert_eq!(app.state.page_turn_anim, crate::storage::PageTurnAnim::Curl);
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn home_bottom_dock_and_toc_footer_buttons_are_tappable() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.view = View::Home { selected: 0 };
        let _ = app.render();
        // Dock button 2 = Files.
        let (fx, fw) = ui::home_dock_rect(2);
        assert_eq!(
            app.handle_tap(fx + fw / 2, ui::HOME_DOCK_Y + 20),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Files { .. }));
        // Back to Home, dock button 1 = Highlights.
        app.view = View::Home { selected: 0 };
        let (hx, hw) = ui::home_dock_rect(1);
        assert_eq!(
            app.handle_tap(hx + hw / 2, ui::HOME_DOCK_Y + 20),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Highlights { .. }));

        // TOC footer Back button.
        app.view = View::Toc { selected: 0 };
        let _ = app.render();
        assert_eq!(
            app.handle_tap(SCREEN_WIDTH - ui::HOME_MARGIN_X - 40, SCREEN_HEIGHT - 80),
            Some(RefreshMode::Full)
        );
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: false,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn landscape_edge_swipe_turns_page_instead_of_changing_frontlight() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.handle_command(AppCommand::ToggleLandscape);
        let initial_fl = app.device_status.frontlight_pct;
        // In landscape, physical left-edge vertical swipe up maps to logical left swipe (next page),
        // and must NOT adjust frontlight.
        let _ = app.handle_input(InputEvent::EdgeSwipe {
            left_edge: true,
            up: true,
        });
        assert_eq!(app.device_status.frontlight_pct, initial_fl);
        assert!(app.hud_toast.is_none());
        assert!(app.page_index >= 1 || app.chapter_index >= 1);
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn per_book_landscape_orientation_is_remembered_across_book_switches() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        assert!(!app.state.landscape);
        app.open_book(Book::demo(), "comic".to_string());
        app.handle_command(AppCommand::ToggleLandscape);
        assert!(app.state.landscape);

        app.open_book(Book::demo(), "novel".to_string());
        app.handle_command(AppCommand::ToggleLandscape);
        assert!(!app.state.landscape);

        // Switching back restores each book's remembered orientation.
        app.open_book(Book::demo(), "comic".to_string());
        assert!(app.state.landscape);
        app.open_book(Book::demo(), "novel".to_string());
        assert!(!app.state.landscape);

        // Typography row 3 right half toggles auto_crop_margins.
        assert!(app.state.auto_crop_margins);
        app.view = View::Reader {
            show_menu: true,
            menu_selected: 0,
        };
        app.set_menu_tab(ui::MenuTab::Typography);
        assert_eq!(
            app.handle_tap(800, ui::MENU_CTRL_Y + 3 * ui::MENU_ROW_H + 40),
            Some(RefreshMode::Full)
        );
        assert!(!app.state.auto_crop_margins);
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn page_turn_anim_triggers_on_sequential_turns_and_skips_rapid_skimming() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        assert_eq!(app.take_page_turn_anim(), None);
        assert!(app.handle_command(AppCommand::PageNext).is_some());
        assert_eq!(
            app.take_page_turn_anim(),
            Some((crate::storage::PageTurnAnim::Curl, PageTurnDirection::Next))
        );

        // Immediate second turn (< 320 ms) skips transition to stay snappy while skimming.
        assert!(app.handle_command(AppCommand::PagePrev).is_some());
        assert_eq!(app.take_page_turn_anim(), None);

        // After settling > 320 ms, transition triggers again.
        app.last_turn_anim_at =
            Some(std::time::Instant::now() - std::time::Duration::from_millis(400));
        assert!(app.handle_command(AppCommand::PageNext).is_some());
        assert_eq!(
            app.take_page_turn_anim(),
            Some((crate::storage::PageTurnAnim::Curl, PageTurnDirection::Next))
        );

        // Disabled mode never triggers.
        app.state.page_turn_anim = crate::storage::PageTurnAnim::Off;
        app.last_turn_anim_at = None;
        assert!(app.handle_command(AppCommand::PagePrev).is_some());
        assert_eq!(app.take_page_turn_anim(), None);
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn voyageros_handoff_requires_confirmation_and_sets_exit_flag() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        // No script detected: shows notice and Confirm returns safely without exiting.
        app.view = View::ConfirmHandoff {
            return_to_home: true,
            script_path: None,
        };
        let _ = app.render();
        assert_eq!(
            app.handle_command(AppCommand::Confirm),
            Some(RefreshMode::Full)
        );
        assert!(!app.handoff_voyageros);
        assert!(!app.should_quit);
        assert!(matches!(app.view, View::Home { .. }));

        // With script: Cancel returns without exiting.
        app.view = View::ConfirmHandoff {
            return_to_home: false,
            script_path: Some("/mnt/us/documents/VoyagerOS.sh".to_string()),
        };
        let _ = app.render();
        let start_x = (SCREEN_WIDTH - (ui::HANDOFF_BTN_W * 2 + ui::HANDOFF_BTN_GAP)) / 2;
        assert_eq!(
            app.handle_tap(start_x + 40, ui::HANDOFF_BTN_Y + 30),
            Some(RefreshMode::Full)
        );
        assert!(!app.handoff_voyageros);
        assert!(!app.should_quit);
        assert!(matches!(app.view, View::Reader { .. }));

        // With script: Confirm sets handoff flag + should_quit.
        app.view = View::ConfirmHandoff {
            return_to_home: true,
            script_path: Some("/mnt/us/documents/VoyagerOS.sh".to_string()),
        };
        let confirm_x = start_x + ui::HANDOFF_BTN_W + ui::HANDOFF_BTN_GAP + 40;
        assert_eq!(app.handle_tap(confirm_x, ui::HANDOFF_BTN_Y + 30), None);
        assert!(app.handoff_voyageros);
        assert!(app.should_quit);
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn quit_buttons_in_home_and_menu_stats_exit_cleanly() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.view = View::Home { selected: 0 };
        assert_eq!(
            app.handle_tap(ui::HOME_QUIT_BTN_X + 20, ui::HOME_QUIT_BTN_Y + 20),
            None
        );
        assert!(app.should_quit);
        assert!(!app.handoff_voyageros);

        app.should_quit = false;
        app.view = View::Reader {
            show_menu: true,
            menu_selected: 0,
        };
        app.set_menu_tab(ui::MenuTab::Stats);
        let quit_x = ui::MENU_PAD_X + (231 + 12) * 3 + 40;
        assert_eq!(app.handle_tap(quit_x, 1370), None);
        assert!(app.should_quit);
        assert!(!app.handoff_voyageros);
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn font_picker_opens_selects_persists_and_returns() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        if app.available_fonts.len() < 2 {
            let _ = std::fs::remove_dir_all(app.base_dir);
            return;
        }
        app.view = View::Reader {
            show_menu: true,
            menu_selected: 0,
        };
        app.set_menu_tab(ui::MenuTab::Typography);
        assert_eq!(
            app.handle_command(AppCommand::OpenFontPicker),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::FontPicker { .. }));

        // Footer Back returns to Reader menu.
        let (bx, _) = ui::footer_back_rect();
        assert_eq!(
            app.handle_tap(bx + 20, ui::FOOTER_BTN_Y + 20),
            Some(RefreshMode::Full)
        );
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        ));

        // Reopen and tap a different font row.
        assert_eq!(
            app.handle_command(AppCommand::OpenFontPicker),
            Some(RefreshMode::Full)
        );
        let current_idx = app
            .available_fonts
            .iter()
            .position(|e| e.label == app.font.display_label())
            .unwrap_or(0);
        let target_idx = if current_idx == 0 { 1 } else { 0 };
        let expected_id = app.available_fonts[target_idx].id.clone();
        let expected_label = app.available_fonts[target_idx].label.clone();
        let page_start = (current_idx / ui::FONT_MAX_ROWS) * ui::FONT_MAX_ROWS;
        let target_page_start = (target_idx / ui::FONT_MAX_ROWS) * ui::FONT_MAX_ROWS;
        if page_start != target_page_start {
            app.view = View::FontPicker {
                selected: target_idx,
            };
        }
        let slot = target_idx % ui::FONT_MAX_ROWS;
        let tap_y = ui::FONT_ROW_Y + slot * ui::FONT_ROW_H + ui::FONT_ROW_H / 2;
        assert_eq!(app.handle_tap(400, tap_y), Some(RefreshMode::Full));
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: false,
                ..
            }
        ));
        assert_eq!(app.state.font_spec.as_deref(), Some(expected_id.as_str()));
        assert_eq!(app.font.display_label(), expected_label);
        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn toc_and_list_views_turn_pages_on_vertical_and_horizontal_swipes() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        let mut chapters = Vec::new();
        for i in 1..=25 {
            chapters.push(crate::book::Chapter {
                title: format!("第 {i} 章"),
                toc_level: 0,
                blocks: Vec::new(),
                footnotes: HashMap::new(),
            });
        }
        app.book = Arc::new(Book {
            title: "多章测试书".to_string(),
            author: None,
            cover: None,
            chapters,
            footnotes: HashMap::new(),
        });
        app.view = View::Toc { selected: 0 };

        // Swipe Up advances full TOC pages: 0 -> 10 -> 20 -> None.
        assert_eq!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Up)),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(app.view, View::Toc { selected: 10 }));
        assert_eq!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Up)),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(app.view, View::Toc { selected: 20 }));
        assert_eq!(app.handle_input(InputEvent::Swipe(SwipeDir::Up)), None);
        assert!(matches!(app.view, View::Toc { selected: 20 }));

        // Swipe Down goes back full TOC pages: 20 -> 10 -> 0 -> None.
        assert_eq!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Down)),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(app.view, View::Toc { selected: 10 }));
        assert_eq!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Down)),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(app.view, View::Toc { selected: 0 }));
        assert_eq!(app.handle_input(InputEvent::Swipe(SwipeDir::Down)), None);
        assert!(matches!(app.view, View::Toc { selected: 0 }));

        // Horizontal swipes also step full TOC pages: 0 -> 10 -> 0.
        assert_eq!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Left)),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(app.view, View::Toc { selected: 10 }));
        assert_eq!(
            app.handle_input(InputEvent::Swipe(SwipeDir::Right)),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(app.view, View::Toc { selected: 0 }));

        let _ = std::fs::remove_dir_all(app.base_dir);
    }

    #[test]
    fn anthology_toc_collapses_expands_and_updates_reader_header() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        let mk = |title: &str, level: u8| crate::book::Chapter {
            title: title.to_string(),
            toc_level: level,
            blocks: vec![crate::book::TextBlock::Paragraph(vec![
                crate::book::InlineSpan::plain("示例正文内容。"),
            ])],
            footnotes: std::collections::HashMap::new(),
        };
        let mut chapters = vec![mk("总目录", 0)];
        for (book_name, count) in [
            ("秘密", 4),
            ("白夜行", 4),
            ("解忧杂货店", 3),
            ("嫌疑人X的献身", 3),
            ("恶意", 3),
            ("放学后", 3),
        ] {
            chapters.push(mk(book_name, 0));
            for i in 1..=count {
                chapters.push(mk(&i.to_string(), 1));
            }
        }
        let book = Book {
            title: "东野圭吾严选TOP10合集".into(),
            author: Some("东野圭吾".into()),
            chapters,
            footnotes: std::collections::HashMap::new(),
            cover: None,
        };
        app.load_book(book, "anthology_test".into());
        assert!(app.book.has_toc_hierarchy());
        // Sitting on chapter 0 (总目录) collapses all 6 books so every book is visible on page 1.
        assert_eq!(app.visible_toc_rows().len(), 7);
        assert_eq!(app.book.display_chapter_title(2), "秘密 · 1");

        app.open_toc_view();
        assert!(matches!(app.view, View::Toc { selected: 0 }));

        if std::env::var("FOLIO_DUMP_TOC_PREVIEW").ok().as_deref() == Some("1") {
            let collapsed_frame = app.render();
            let _ = std::fs::write(
                "/tmp/folio_toc_anthology_collapsed.png",
                collapsed_frame.to_png_bytes().unwrap(),
            );
        }

        // Tap right toggle pill on row 1 ("秘密") to expand its chapters.
        let (row_y0, row_h) = ui::toc_row_metrics(true);
        let toggle_x = SCREEN_WIDTH - HOME_MARGIN_X - ui::TOC_ROW_TOGGLE_W / 2;
        assert_eq!(
            app.handle_tap(toggle_x, row_y0 + row_h + row_h / 2),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.visible_toc_rows().len(), 11);

        if std::env::var("FOLIO_DUMP_TOC_PREVIEW").ok().as_deref() == Some("1") {
            let expanded_frame = app.render();
            let _ = std::fs::write(
                "/tmp/folio_toc_anthology_expanded.png",
                expanded_frame.to_png_bytes().unwrap(),
            );
        }

        // Tap header "收起全卷" pill to collapse all sections again.
        let fold = ui::toc_header_layout(true, app.book.toc_has_auxiliary_rows())
            .fold_rect
            .unwrap();
        assert_eq!(
            app.handle_tap(fold.0 + fold.2 / 2, fold.1 + fold.3 / 2),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.visible_toc_rows().len(), 7);

        // Tap "展开全卷" pill to expand all 6 books at once.
        assert_eq!(
            app.handle_tap(fold.0 + fold.2 / 2, fold.1 + fold.3 / 2),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.visible_toc_rows().len(), app.book.chapters.len());

        // Tapping left side of book row 1 ("秘密") jumps directly to chapter 1 ("秘密").
        assert_eq!(
            app.handle_tap(HOME_MARGIN_X + 120, row_y0 + row_h + row_h / 2),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.chapter_index, 1);
        assert!(matches!(app.view, View::Reader { .. }));
    }

    #[test]
    fn literary_anthology_renders_2line_previews_and_section_summaries() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        let mk = |title: &str, level: u8, prose: &str| crate::book::Chapter {
            title: title.to_string(),
            toc_level: level,
            blocks: vec![crate::book::TextBlock::Paragraph(vec![
                crate::book::InlineSpan::plain(prose),
            ])],
            footnotes: std::collections::HashMap::new(),
        };
        let chapters = vec![
            mk("第一辑", 0, "中篇精选导读。"),
            mk("小鲍庄", 0, "这天清晨，小鲍庄下了一场透雨，河水泛着青光。"),
            mk("一", 1, "捞渣在河堤边捡回一只漂来的木匣子。"),
            mk("二", 1, "村里老人们围坐在晒谷场商议开春的水渠。"),
            mk("三", 1, "雨停以后，麦苗一夜之间拔高了半寸。"),
            mk("叔叔的故事", 0, "那是八十年代初一个格外安静的秋夜。"),
            mk("一", 1, "叔叔从乡下回城的那天没有下雨，风里带着桂花香。"),
            mk("二", 1, "弄堂里的煤炉升起了淡蓝色烟雾，收音机放着越剧。"),
            mk("第二辑", 0, "短篇精选导读。"),
            mk("逐鹿中街", 0, "冬天来临之前，街角的铺子重新刷了一遍漆。"),
            mk("岗上的世纪", 0, "北方的草场在夕阳下显得格外辽阔。"),
        ];
        let book = Book {
            title: "王安忆作品精选集".into(),
            author: Some("王安忆".into()),
            chapters,
            footnotes: std::collections::HashMap::new(),
            cover: None,
        };
        app.load_book(book, "wang_anyi_demo".into());
        app.open_toc_view();

        assert_eq!(
            app.book.toc_row_subtitle(2).as_deref(),
            Some("捞渣在河堤边捡回一只漂来的木匣子。")
        );
        assert_eq!(app.book.display_chapter_title(2), "小鲍庄 · 一");

        if std::env::var("FOLIO_DUMP_TOC_PREVIEW").ok().as_deref() == Some("1") {
            let expanded = app.render();
            let _ = std::fs::write(
                "/tmp/folio_toc_literary_expanded.png",
                expanded.to_png_bytes().unwrap(),
            );
            // Collapse all sections to inspect overview too.
            let next_sel = app.toggle_all_toc_sections(0);
            app.view = View::Toc { selected: next_sel };
            let collapsed = app.render();
            let _ = std::fs::write(
                "/tmp/folio_toc_literary_collapsed.png",
                collapsed.to_png_bytes().unwrap(),
            );
        }
    }

    #[test]
    fn toc_and_subview_mistouch_guards_and_intuitive_collapse() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        let mk = |title: &str, toc_level: u8, body: &str| crate::book::Chapter {
            title: title.to_string(),
            toc_level,
            blocks: vec![crate::book::TextBlock::Paragraph(vec![
                crate::book::InlineSpan::plain(body),
            ])],
            footnotes: std::collections::HashMap::new(),
        };
        let book = Book {
            title: "合集测试".into(),
            author: None,
            chapters: vec![
                mk("总目录", 0, "合集说明。"),
                mk("秘密", 0, "秘密封面。"),
                mk("1", 1, "没有任何预感。"),
                mk("2", 1, "雪道漫长。"),
                mk("白夜行", 0, "白夜行封面。"),
                mk("1", 1, "一九七三年。"),
                mk("2", 1, "旧大楼。"),
                mk("恶意", 0, "恶意封面。"),
                mk("1", 1, "手记开始。"),
                mk("2", 1, "继续追查。"),
                mk("放学后", 0, "放学后封面。"),
                mk("1", 1, "弓道部。"),
            ],
            footnotes: std::collections::HashMap::new(),
            cover: None,
        };
        app.load_book(book, "mistouch_demo".into());
        app.open_toc_view();

        // 1. Tapping bottom-left stats, margins, or empty space in TOC never exits TOC.
        assert_eq!(app.handle_tap(80, SCREEN_HEIGHT - 60), None);
        assert_eq!(app.handle_tap(20, 400), None);
        assert_eq!(app.handle_tap(400, ui::TOC_SCRUB_Y - 10), None);
        assert!(matches!(app.view, View::Toc { .. }));

        // 2. Tapping the middle title of a COLLAPSED book row expands it instead of exiting.
        let (row_y0, row_h) = ui::toc_row_metrics(true);
        let row1_y = row_y0 + row_h + row_h / 2;
        assert_eq!(
            app.handle_tap(HOME_MARGIN_X + 200, row1_y),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(app.view, View::Toc { .. }));
        assert!(!app.toc_collapsed.contains(&1));

        // 3. Tapping the left ▾ arrow of an EXPANDED book row collapses it back.
        assert_eq!(
            app.handle_tap(HOME_MARGIN_X + 28, row1_y),
            Some(RefreshMode::Fast)
        );
        assert!(app.toc_collapsed.contains(&1));

        // 4. Re-expand via middle tap, then tap middle title again -> jumps into that book.
        assert_eq!(
            app.handle_tap(HOME_MARGIN_X + 200, row1_y),
            Some(RefreshMode::Fast)
        );
        assert_eq!(
            app.handle_tap(HOME_MARGIN_X + 200, row1_y),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.chapter_index, 1);
        assert!(matches!(app.view, View::Reader { .. }));

        // 5. Sticky breadcrumb bar collapses the current volume back to overview.
        let mut long_chapters = vec![
            mk("序言甲", 0, "a"),
            mk("序言乙", 0, "b"),
            mk("序言丙", 0, "c"),
            mk("序言丁", 0, "d"),
            mk("序言戊", 0, "e"),
            mk("序言己", 0, "f"),
            mk("序言庚", 0, "g"),
            mk("序言辛", 0, "h"),
            mk("总目录", 0, "合集说明。"),
            mk("秘密", 0, "秘密封面。"),
        ];
        for n in 1..=6 {
            long_chapters.push(mk(&n.to_string(), 1, "正文内容。"));
        }
        app.load_book(
            Book {
                title: "合集长页测试".into(),
                author: None,
                chapters: long_chapters,
                footnotes: std::collections::HashMap::new(),
                cover: None,
            },
            "mistouch_demo_2".into(),
        );
        app.chapter_index = 10; // 秘密 -> 1
        app.open_toc_view();
        let vis_now = app.visible_toc_rows();
        let sec_pos = vis_now.iter().position(|&c| c == 9).unwrap();
        let child_page_sel = (sec_pos / TOC_MAX_ROWS + 1) * TOC_MAX_ROWS;
        app.view = View::Toc {
            selected: child_page_sel,
        };
        assert!(app.book.toc_parent_of(vis_now[child_page_sel]).is_some());
        assert_eq!(
            app.handle_tap(400, ui::TOC_BREADCRUMB_Y + ui::TOC_BREADCRUMB_H / 2),
            Some(RefreshMode::Fast)
        );
        assert!(app.toc_collapsed.contains(&9));

        // 6. Real bottom-right footer Back button exits TOC cleanly.
        let (bx, bw) = ui::footer_back_rect();
        assert_eq!(
            app.handle_tap(bx + bw / 2, ui::FOOTER_BTN_Y + 20),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Reader { .. }));

        // 7. Subviews ignore bottom-left footer taps outside actual Back button.
        app.view = View::TocJump {
            digits: "12".into(),
        };
        assert_eq!(app.handle_tap(100, SCREEN_HEIGHT - 50), None);
        assert!(matches!(app.view, View::TocJump { .. }));

        app.view = View::Dictionary {
            terms: vec!["测试".into()],
            selected: 0,
            hits: Vec::new(),
            has_dicts: false,
        };
        assert_eq!(app.handle_tap(100, SCREEN_HEIGHT - 50), None);
        assert!(matches!(app.view, View::Dictionary { .. }));

        app.view = View::Highlights {
            selected: 0,
            return_to_home: false,
        };
        assert_eq!(app.handle_tap(100, SCREEN_HEIGHT - 50), None);
        assert!(matches!(app.view, View::Highlights { .. }));

        app.view = View::Files {
            tab: ui::FileTab::Books,
            selected: 0,
            confirm_delete: false,
            status_msg: None,
        };
        assert_eq!(app.handle_tap(SCREEN_WIDTH - 20, SCREEN_HEIGHT - 10), None);
        assert!(matches!(app.view, View::Files { .. }));
    }

    #[test]
    fn search_view_aux_filter_footer_lock_manga_rtl_and_modal_guards() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        let mk = |title: &str, toc_level: u8, body: &str| crate::book::Chapter {
            title: title.to_string(),
            toc_level,
            blocks: vec![crate::book::TextBlock::Paragraph(vec![
                crate::book::InlineSpan::plain(body),
            ])],
            footnotes: std::collections::HashMap::new(),
        };
        let book = Book {
            title: "Search Demo".into(),
            author: None,
            chapters: vec![
                mk("Book One", 0, "Opening cover."),
                mk("版权信息", 1, "Copyright notice."),
                mk("Alpha", 1, "Rust and Kindle e-ink rendering."),
                mk("Beta", 1, "Voyage PagePress haptic feedback."),
                mk("封底", 1, "Back cover."),
            ],
            footnotes: std::collections::HashMap::new(),
            cover: None,
        };
        app.load_book(book, "search_demo".into());

        // 1. TOC aux filter hides 版权信息 and 封底 while keeping real chapters.
        app.open_toc_view();
        assert_eq!(app.visible_toc_rows().len(), 5);
        let aux = ui::toc_header_layout(true, true).aux_rect.unwrap();
        assert_eq!(
            app.handle_tap(aux.0 + aux.2 / 2, aux.1 + aux.3 / 2),
            Some(RefreshMode::Fast)
        );
        assert!(app.state.toc_hide_aux);
        assert_eq!(app.visible_toc_rows().len(), 3);

        // 2. Open Search from TOC [搜书], type "voyage", tap result -> jumps to Beta.
        let srch = ui::toc_header_layout(true, true).search_rect;
        assert_eq!(
            app.handle_tap(srch.0 + srch.2 / 2, srch.1 + srch.3 / 2),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Search { .. }));
        let keywords = app.book.extract_search_keywords(8);
        assert!(!keywords.is_empty());
        // Tap keyword chip 0 triggers immediate search & hides keyboard.
        let chip0 = ui::search_chip_rect(0);
        assert_eq!(
            app.handle_tap(chip0.0 + chip0.2 / 2, chip0.1 + chip0.3 / 2),
            Some(RefreshMode::Fast)
        );
        if let View::Search {
            ref query,
            keyboard_open,
            ..
        } = app.view
        {
            assert_eq!(query, &keywords[0]);
            assert!(!keyboard_open);
        }
        // Directly seed a search result for Beta and tap row 0 -> jumps to chapter 3.
        app.view = View::Search {
            query: "Voyage".into(),
            keywords,
            hits: app.book.search("Voyage", 10),
            selected: 0,
            keyboard_open: false,
        };
        assert_eq!(
            app.handle_tap(HOME_MARGIN_X + 100, ui::SEARCH_RESULTS_Y + 40),
            Some(RefreshMode::Full)
        );
        assert_eq!(app.chapter_index, 3);
        assert!(matches!(app.view, View::Reader { .. }));
        assert!(app.can_jump_back());

        // 3. footer_tap_cycles = false prevents accidental bottom-bar footer cycling.
        let before_mode = app.state.footer_mode;
        app.state.footer_tap_cycles = false;
        assert_eq!(app.handle_tap(536, SCREEN_HEIGHT - 40), None);
        assert_eq!(app.state.footer_mode, before_mode);

        // 4. manga_rtl reverses horizontal Reader tap direction (left tap = next page).
        app.jump_to_chapter(2, 0);
        app.state.manga_rtl = true;
        let _ = app.handle_tap(60, SCREEN_HEIGHT / 2);
        // Either turned to next chapter/page or safely called PageNext (not PagePrev).
        assert!(app.chapter_index >= 2);

        // 5. ShelfActions modal rejects taps outside its buttons.
        app.view = View::ShelfActions {
            selected: 1,
            action: ui::ShelfAction::Delete,
        };
        assert_eq!(app.handle_tap(20, 20), None);
        assert!(matches!(app.view, View::ShelfActions { .. }));
    }

    #[test]
    fn per_book_profiles_select_search_home_grid_and_highlights_scope() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        // 1. Per-book profile isolation: manga RTL does NOT leak when switching to a novel.
        let mk = |title: &str, body: &str| crate::book::Chapter {
            title: title.to_string(),
            toc_level: 0,
            blocks: vec![crate::book::TextBlock::Paragraph(vec![
                crate::book::InlineSpan::plain(body),
            ])],
            footnotes: std::collections::HashMap::new(),
        };
        app.open_book(
            Book {
                title: "One Piece".into(),
                author: None,
                chapters: vec![mk("第 1 页", "Comic text.")],
                footnotes: std::collections::HashMap::new(),
                cover: None,
            },
            "onepiece.cbz".into(),
        );
        app.state.manga_rtl = true;
        app.persist_progress();

        app.open_book(
            Book {
                title: "Novel".into(),
                author: None,
                chapters: vec![
                    mk("Ch1", "Voyage PagePress haptic feedback."),
                    mk("Ch2", "Folio Kindle reading."),
                ],
                footnotes: std::collections::HashMap::new(),
                cover: None,
            },
            "novel.epub".into(),
        );
        assert!(!app.state.manga_rtl, "manga_rtl must not leak to novel");

        // Re-opening manga restores its own manga_rtl = true.
        app.open_book(
            Book {
                title: "One Piece".into(),
                author: None,
                chapters: vec![mk("第 1 页", "Comic text.")],
                footnotes: std::collections::HashMap::new(),
                cover: None,
            },
            "onepiece.cbz".into(),
        );
        assert!(app.state.manga_rtl);

        // 2. SelectParagraph [全书搜] opens View::Search with paragraph terms.
        app.open_book(
            Book {
                title: "Novel".into(),
                author: None,
                chapters: vec![mk("Ch1", "Voyage PagePress haptic feedback.")],
                footnotes: std::collections::HashMap::new(),
                cover: None,
            },
            "novel.epub".into(),
        );
        app.view = View::SelectParagraph { selected: 0 };
        let rects = ui::select_bar_rects(SCREEN_WIDTH);
        assert_eq!(
            app.handle_tap(rects[2].0 + rects[2].1 / 2, SCREEN_HEIGHT - 50),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Search { .. }));

        // 3. Home grid view toggle & format filter pill work and render cleanly.
        app.shelf_books = vec![
            ShelfBook {
                path: PathBuf::from("a.epub"),
                book_id: "a.epub".into(),
                title: "Book A".into(),
                author: None,
                chapters_hint: 1,
                format: "EPUB".into(),
                folder: None,
                read_only: false,
            },
            ShelfBook {
                path: PathBuf::from("b.pdf"),
                book_id: "b.pdf".into(),
                title: "Paper B".into(),
                author: None,
                chapters_hint: 1,
                format: "PDF".into(),
                folder: None,
                read_only: false,
            },
        ];
        app.view = View::Home { selected: 0 };
        let vr = ui::home_view_btn_rect(1);
        assert_eq!(
            app.handle_tap(vr.0 + vr.2 / 2, vr.1 + vr.3 / 2),
            Some(RefreshMode::Fast)
        );
        assert!(app.state.shelf_grid);
        let _ = app.render();
        let fr = ui::home_filter_btn_rect(1);
        assert_eq!(
            app.handle_tap(fr.0 + fr.2 / 2, fr.1 + fr.3 / 2),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.state.shelf_filter, crate::storage::ShelfFilter::Books);
        assert_eq!(app.filtered_shelf_indices(), vec![0]);

        // 4. Highlights current-book scope filter toggles cleanly.
        app.state
            .add_highlight("novel.epub", "Novel", "Ch1", 0, 0, "Mine".into());
        app.state
            .add_highlight("other.epub", "Other", "Ch1", 0, 0, "Theirs".into());
        app.view = View::Highlights {
            selected: 0,
            return_to_home: false,
        };
        assert_eq!(app.visible_highlight_indices().len(), 2);
        let sr = ui::HIGHLIGHTS_SCOPE_RECT;
        assert_eq!(
            app.handle_tap(sr.0 + sr.2 / 2, sr.1 + sr.3 / 2),
            Some(RefreshMode::Fast)
        );
        assert!(app.state.highlights_current_book_only);
        assert_eq!(app.visible_highlight_indices().len(), 1);
        let _ = app.render();
    }

    #[test]
    fn eco_mode_snapshots_and_restores_settings() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.state.idle_standby_secs = 900;
        app.state.auto_wifi_off = false;
        app.state.frontlight_pct = Some(60);
        app.device_status.frontlight_pct = Some(60);
        app.device_status.wifi_enabled = Some(true);

        // Enable Eco mode.
        app.toggle_eco_mode();
        assert!(app.state.eco_mode);
        assert_eq!(app.state.idle_standby_secs, 300);
        assert!(app.state.auto_wifi_off);
        assert_eq!(app.take_pending_wifi_enabled(), Some(false));
        assert_eq!(app.state.frontlight_pct, Some(20));
        assert_eq!(app.take_pending_frontlight(), Some(20));

        // Disable Eco mode restores prior values.
        app.toggle_eco_mode();
        assert!(!app.state.eco_mode);
        assert_eq!(app.state.idle_standby_secs, 900);
        assert!(!app.state.auto_wifi_off);
        assert_eq!(app.state.frontlight_pct, Some(60));
        assert_eq!(app.take_pending_frontlight(), Some(60));
    }

    #[test]
    fn pagepress_lock_ignores_hardware_page_turns_but_allows_touch() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        let initial_page = app.page_index;
        app.state.pagepress_locked = true;
        assert_eq!(
            app.handle_input(InputEvent::PagePress {
                button: PagePressButton::Right,
                kind: PressKind::Short,
            }),
            None
        );
        assert_eq!(app.page_index, initial_page);

        // Touchscreen tap on right zone still works (or opens menu on center).
        assert!(app.handle_tap(536, 700).is_some());
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        ));
    }

    #[test]
    fn wifi_view_password_keyboard_and_navigation() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.view = View::Wifi {
            networks: vec![crate::transfer::WifiNetwork {
                ssid: "StudyRoom".into(),
                signal_dbm: -50,
                secured: true,
                saved: false,
                connected: false,
                network_id: None,
            }],
            selected: 0,
            password_target: None,
            password: String::new(),
            show_password: false,
            shift: false,
            symbols: false,
            status_msg: None,
            return_to_menu: true,
        };
        let _ = app.render();

        // Tap network row opens password prompt.
        assert_eq!(
            app.handle_tap(200, ui::WIFI_LIST_Y + 40),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(
            app.view,
            View::Wifi {
                password_target: Some(_),
                ..
            }
        ));

        // Toggle show_password & Shift, render both lowercase and symbols layouts.
        let show_x = SCREEN_WIDTH - ui::HOME_MARGIN_X - 104 - 10 - 56;
        assert_eq!(
            app.handle_tap(show_x, ui::WIFI_PW_BOX_Y + 30),
            Some(RefreshMode::Fast)
        );
        if let View::Wifi {
            ref mut password,
            ref mut shift,
            ref mut symbols,
            show_password,
            ..
        } = app.view
        {
            assert!(show_password);
            password.push_str("Ab1!");
            *shift = true;
            *symbols = true;
        }
        let _ = app.render();

        // Cancel returns to network list, Back returns to Reader Menu.
        assert_eq!(
            app.handle_tap(
                SCREEN_WIDTH - ui::HOME_MARGIN_X - 60,
                ui::TRANSFER_FOOTER_Y + 44
            ),
            Some(RefreshMode::Fast)
        );
        assert!(matches!(
            app.view,
            View::Wifi {
                password_target: None,
                ..
            }
        ));
        assert_eq!(
            app.handle_tap(
                SCREEN_WIDTH - ui::HOME_MARGIN_X - 60,
                ui::TRANSFER_FOOTER_Y + 44
            ),
            Some(RefreshMode::Full)
        );
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        ));
    }

    #[test]
    fn system_tools_cache_clear_and_two_step_reboot_confirm() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        let cache_dir = app.base_dir.join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::write(cache_dir.join("book1.json.gz"), b"abcdef").unwrap();

        app.open_system_tools_view(true);
        assert!(matches!(
            app.view,
            View::SystemTools {
                confirm_reboot: false,
                cache_files: 1,
                ..
            }
        ));
        let _ = app.render();

        // First clear cache.
        assert_eq!(
            app.handle_command(AppCommand::ClearBookCache),
            Some(RefreshMode::Fast)
        );
        assert!(!cache_dir.join("book1.json.gz").exists());

        // Reboot requires 2 steps.
        assert_eq!(
            app.handle_command(AppCommand::RequestReboot),
            Some(RefreshMode::Fast)
        );
        assert!(!app.take_pending_reboot());
        let _ = app.render();
        assert_eq!(
            app.handle_command(AppCommand::ConfirmReboot),
            Some(RefreshMode::Full)
        );
        assert!(app.take_pending_reboot());

        // Cleanup temp dir.
        let _ = std::fs::remove_dir_all(&app.base_dir);
    }

    #[test]
    fn english_ui_renders_all_views_cleanly() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.state.ui_lang = crate::storage::UiLang::En;
        app.view = View::Home { selected: 0 };
        let _ = app.render();
        for tab in ui::MenuTab::ALL {
            app.menu_tab = tab;
            app.view = View::Reader {
                show_menu: true,
                menu_selected: 0,
            };
            let _ = app.render();
        }
        app.open_toc_view();
        let _ = app.render();
        app.view = View::TocJump { digits: "1".into() };
        let _ = app.render();
        app.open_search_view();
        let _ = app.render();
        app.view = View::Highlights {
            selected: 0,
            return_to_home: false,
        };
        let _ = app.render();
        app.view = View::Files {
            tab: ui::FileTab::Books,
            selected: 0,
            confirm_delete: false,
            status_msg: None,
        };
        let _ = app.render();
        app.open_font_picker();
        let _ = app.render();
        app.view = View::Dictionary {
            terms: vec!["Folio".into()],
            selected: 0,
            hits: Vec::new(),
            has_dicts: false,
        };
        let _ = app.render();
        app.view = View::Transfer {
            return_to_home: false,
        };
        let _ = app.render();
        app.open_wifi_view(true);
        let _ = app.render();
        app.open_system_tools_view(true);
        let _ = app.render();
        app.view = View::ConfirmHandoff {
            return_to_home: false,
            script_path: Some("/mnt/us/documents/VoyagerOS.sh".into()),
        };
        let _ = app.render();
        app.view = View::Standby {
            return_to_home: false,
        };
        let _ = app.render();
    }

    #[test]
    fn image_lightbox_opens_rotates_and_closes_without_blocking_comics() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 64, 48);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&vec![0x88u8; 64 * 48]).unwrap();
        }
        let img_path = std::env::temp_dir().join(format!("folio_zoom_{}.png", std::process::id()));
        std::fs::write(&img_path, &png_bytes).unwrap();
        app.open_book(
            Book {
                title: "Paper".into(),
                author: None,
                cover: None,
                footnotes: HashMap::new(),
                chapters: vec![crate::book::Chapter {
                    title: "Ch1".into(),
                    toc_level: 0,
                    footnotes: HashMap::new(),
                    blocks: vec![
                        crate::book::TextBlock::Paragraph(vec![crate::book::InlineSpan::plain(
                            "Intro text.",
                        )]),
                        crate::book::TextBlock::Image {
                            alt: Some("Fig 1".into()),
                            caption: Some("Figure 1: Sample".into()),
                            source: crate::book::ImageSource::Embedded(png_bytes),
                            is_jpeg: false,
                        },
                    ],
                }],
            },
            "paper.pdf".into(),
        );
        app.view = View::Reader {
            show_menu: false,
            menu_selected: 0,
        };
        assert_eq!(app.pages[0].images.len(), 1);
        let im = &app.pages[0].images[0];
        let cx = im.x + im.width / 2;
        let cy = im.y + im.height / 2;
        assert_eq!(app.handle_tap(cx, cy), Some(RefreshMode::Full));
        assert!(matches!(
            app.view,
            View::ImageZoom {
                block_index: 1,
                rotated: false
            }
        ));
        let _ = app.render();
        // Tap Rotate pill.
        let rot_x = SCREEN_WIDTH - HOME_MARGIN_X - 180 - 16 - 90;
        assert_eq!(
            app.handle_tap(rot_x, TRANSFER_FOOTER_Y + 44),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::ImageZoom { rotated: true, .. }));
        let _ = app.render();
        // Tap body to close.
        assert_eq!(app.handle_tap(500, 500), Some(RefreshMode::Full));
        assert!(matches!(
            app.view,
            View::Reader {
                show_menu: false,
                ..
            }
        ));
        let _ = std::fs::remove_file(&img_path);
    }

    #[test]
    fn highlight_margin_bar_and_sentence_excerpt_selection_work() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.open_book(
            Book {
                title: "Sentences".into(),
                author: None,
                cover: None,
                footnotes: HashMap::new(),
                chapters: vec![crate::book::Chapter {
                    title: "Ch1".into(),
                    toc_level: 0,
                    footnotes: HashMap::new(),
                    blocks: vec![crate::book::TextBlock::Paragraph(vec![
                        crate::book::InlineSpan::plain(
                            "第一句话在这里。第二句话在这里。第三句话在这里。",
                        ),
                    ])],
                }],
            },
            "sents.epub".into(),
        );
        app.view = View::SelectParagraph { selected: 0 };
        let _ = app.render();
        let pill = ui::select_sentence_pill_rect(SCREEN_WIDTH, SCREEN_HEIGHT);
        // Cycle Full -> Sent 1 -> Sent 2 -> Save.
        assert_eq!(
            app.handle_tap(pill.0 + 20, pill.1 + 20),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.select_sentence, Some(0));
        assert_eq!(
            app.handle_tap(pill.0 + 20, pill.1 + 20),
            Some(RefreshMode::Fast)
        );
        assert_eq!(app.select_sentence, Some(1));
        let _ = app.render();
        assert_eq!(
            app.handle_command(AppCommand::Confirm),
            Some(RefreshMode::Partial)
        );
        assert_eq!(app.state.highlights.len(), 1);
        assert_eq!(app.state.highlights[0].excerpt, "第二句话在这里。");
        assert_eq!(app.state.highlights[0].block_index, Some(0));
        // Rendering the page draws the subtle 3px vertical pencil bar in the left margin.
        let canvas = app.render();
        let bar_x = app.effective_config().margin_x.saturating_sub(18);
        let reg = app.pages[0].paragraphs[0];
        assert_eq!(canvas.get_pixel(bar_x, reg.top + 8), Some(0x33));
    }

    #[test]
    fn shelf_search_and_book_detail_mark_finished_work() {
        let Some(mut app) = make_test_app() else {
            return;
        };
        app.shelf_books = vec![
            ShelfBook {
                path: PathBuf::from("novels/dune.epub"),
                book_id: "novels/dune.epub".into(),
                title: "Dune".into(),
                author: Some("Frank Herbert".into()),
                chapters_hint: 12,
                format: "EPUB".into(),
                folder: Some("novels".into()),
                read_only: false,
            },
            ShelfBook {
                path: PathBuf::from("papers/attention.pdf"),
                book_id: "papers/attention.pdf".into(),
                title: "Attention Is All You Need".into(),
                author: Some("Vaswani".into()),
                chapters_hint: 6,
                format: "PDF".into(),
                folder: Some("papers".into()),
                read_only: false,
            },
        ];
        assert_eq!(app.shelf_folders(), vec!["novels", "papers"]);
        assert_eq!(app.shelf_search_indices("herbert"), vec![0]);
        assert_eq!(app.shelf_search_indices("papers"), vec![1]);

        app.view = View::Home { selected: 0 };
        let sr = ui::home_search_btn_rect();
        assert_eq!(
            app.handle_tap(sr.0 + 10, sr.1 + 10),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::ShelfSearch { .. }));
        let _ = app.render();
        assert_eq!(
            app.handle_command(AppCommand::Back),
            Some(RefreshMode::Full)
        );
        assert!(matches!(app.view, View::Home { .. }));

        // Mark Dune finished from detail card (returning from ShelfSearch triggers sort_shelf).
        let dune_idx = app
            .shelf_books
            .iter()
            .position(|b| b.book_id == "novels/dune.epub")
            .unwrap();
        app.view = View::ShelfActions {
            selected: dune_idx + 1,
            action: ui::ShelfAction::Choose,
        };
        let _ = app.render();
        assert_eq!(
            app.handle_command(AppCommand::ToggleBookFinished),
            Some(RefreshMode::Fast)
        );
        assert!(app.state.progress["novels/dune.epub"].finished);
        app.state.shelf_filter = crate::storage::ShelfFilter::Finished;
        assert_eq!(app.filtered_shelf_indices(), vec![dune_idx]);
    }
}
