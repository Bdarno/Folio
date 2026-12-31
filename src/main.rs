mod app;
mod book;
mod canvas;
mod dict;
mod fb2;
mod font;
mod hal;
mod layout;
mod mobi;
mod pdf;
mod screensaver;
mod storage;
mod transfer;
mod txt;
mod ui;

use std::env;
use std::io;
use std::path::{Path, PathBuf};

use app::{App, View};
use book::Book;
use font::{FontFace, discover_available_fonts};
use hal::{Display, Haptic, RefreshMode};
use layout::TypographyPreset;
use screensaver::{StandbyCard, render_image_screensaver};
use storage::{AppState, DEFAULT_BOOKS_DIR, DEFAULT_STATE_PATH};

#[cfg(not(any(feature = "sim", feature = "kindle")))]
compile_error!("Enable at least one backend feature: `sim` or `kindle`.");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewArg {
    Reader,
    Select,
    Menu,
    Home,
    Toc,
    TocJump,
    Fonts,
    Highlights,
    Files,
    Standby,
    Transfer,
}

struct CliOptions {
    book_path: Option<PathBuf>,
    font_spec: Option<String>,
    preset: Option<TypographyPreset>,
    chapter: Option<usize>,
    page: Option<usize>,
    out_path: PathBuf,
    dump_all_dir: Option<PathBuf>,
    search_query: Option<String>,
    dict_query: Option<String>,
    view: ViewArg,
    menu_tab: Option<ui::MenuTab>,
    preview_turn: Option<storage::PageTurnAnim>,
    invert: bool,
    landscape: bool,
    wallpaper_path: Option<PathBuf>,
    standby_json: Option<PathBuf>,
    standby_mode: Option<storage::StandbyMode>,
    list_fonts: bool,
    probe: bool,
    serve: bool,
    window: bool,
    once: bool,
}

impl Default for CliOptions {
    fn default() -> Self {
        Self {
            book_path: None,
            font_spec: None,
            preset: None,
            chapter: None,
            page: None,
            out_path: PathBuf::from("target/sim_preview.png"),
            dump_all_dir: None,
            search_query: None,
            dict_query: None,
            view: ViewArg::Reader,
            menu_tab: None,
            preview_turn: None,
            invert: false,
            landscape: false,
            wallpaper_path: None,
            standby_json: None,
            standby_mode: None,
            list_fonts: false,
            probe: false,
            serve: false,
            window: false,
            once: false,
        }
    }
}

fn parse_args() -> io::Result<Option<CliOptions>> {
    let mut opts = CliOptions::default();
    let mut args = env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--book" => opts.book_path = Some(PathBuf::from(next_arg(&mut args, "--book")?)),
            "--font" => opts.font_spec = Some(next_arg(&mut args, "--font")?),
            "--preset" => {
                let val = next_arg(&mut args, "--preset")?;
                opts.preset = Some(TypographyPreset::from_name(&val).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("unknown preset '{val}' (expected classic, crisp, or large)"),
                    )
                })?);
            }
            "--chapter" => {
                opts.chapter = Some(parse_positive_usize(
                    &next_arg(&mut args, "--chapter")?,
                    "--chapter",
                )?);
            }
            "--page" => {
                opts.page = Some(parse_positive_usize(
                    &next_arg(&mut args, "--page")?,
                    "--page",
                )?);
            }
            "--out" => opts.out_path = PathBuf::from(next_arg(&mut args, "--out")?),
            "--dump-all" => {
                opts.dump_all_dir = Some(PathBuf::from(next_arg(&mut args, "--dump-all")?));
            }
            "--search" => {
                opts.search_query = Some(next_arg(&mut args, "--search")?);
            }
            "--dict" => {
                opts.dict_query = Some(next_arg(&mut args, "--dict")?);
            }
            "--landscape" => opts.landscape = true,
            "--view" => {
                let val = next_arg(&mut args, "--view")?;
                opts.view = match val.to_ascii_lowercase().as_str() {
                    "reader" => ViewArg::Reader,
                    "select" => ViewArg::Select,
                    "menu" => ViewArg::Menu,
                    "home" | "shelf" => ViewArg::Home,
                    "toc" => ViewArg::Toc,
                    "toc-jump" | "jump" => ViewArg::TocJump,
                    "fonts" | "font" => ViewArg::Fonts,
                    "highlights" | "notes" => ViewArg::Highlights,
                    "files" | "storage" => ViewArg::Files,
                    "standby" => ViewArg::Standby,
                    "transfer" | "wifi" => ViewArg::Transfer,
                    _ => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!(
                                "unknown view '{val}' (expected reader, select, menu, home, toc, fonts, highlights, files, standby, or transfer)"
                            ),
                        ));
                    }
                };
            }
            "--menu-tab" => {
                let val = next_arg(&mut args, "--menu-tab")?;
                opts.menu_tab = Some(ui::MenuTab::from_str_opt(&val).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "unknown menu tab '{val}' (expected typography, display, controls, system, or stats)"
                        ),
                    )
                })?);
            }
            "--preview-turn" => {
                let val = next_arg(&mut args, "--preview-turn")?;
                opts.preview_turn =
                    Some(storage::PageTurnAnim::from_str_opt(&val).ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!(
                                "unknown preview turn style '{val}' (expected curl, slide, or off)"
                            ),
                        )
                    })?);
            }
            "--invert" => opts.invert = true,
            "--wallpaper" => {
                opts.wallpaper_path = Some(PathBuf::from(next_arg(&mut args, "--wallpaper")?));
            }
            "--standby-json" => {
                opts.standby_json = Some(PathBuf::from(next_arg(&mut args, "--standby-json")?));
            }
            "--standby-mode" => {
                let val = next_arg(&mut args, "--standby-mode")?;
                opts.standby_mode = Some(storage::StandbyMode::from_str_opt(&val).ok_or_else(
                    || {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!(
                                "unknown standby mode '{val}' (expected dashboard, cover, or wallpaper)"
                            ),
                        )
                    },
                )?);
            }
            "--list-fonts" => opts.list_fonts = true,
            "--probe" => opts.probe = true,
            "--serve" => opts.serve = true,
            "--window" => opts.window = true,
            "--once" => opts.once = true,
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unexpected argument '{other}' (try --help)"),
                ));
            }
        }
    }

    Ok(Some(opts))
}

fn next_arg(args: &mut impl Iterator<Item = String>, flag: &str) -> io::Result<String> {
    args.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("missing value for {flag}"),
        )
    })
}

fn parse_positive_usize(val: &str, flag: &str) -> io::Result<usize> {
    let n = val.parse::<usize>().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid integer for {flag}: '{val}'"),
        )
    })?;
    if n == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{flag} must be >= 1"),
        ));
    }
    Ok(n)
}

fn print_usage() {
    println!(
        "Folio v{} — Kindle Voyage native e-ink reader\n\
         \n\
         USAGE:\n\
           folio [OPTIONS]\n\
         \n\
         OPTIONS:\n\
           --book <path>           Open book (default: resume last local book or demo)\n\
           --font <alias|path>     Font alias (songti/pingfang/kaiti/heiti) or file path\n\
           --preset <name>         classic | crisp | large (default: classic)\n\
           --chapter <N>           1-based chapter index\n\
           --page <N>              1-based page index\n\
           --view <name>           reader | select | menu | home | toc | fonts | highlights | files | standby | transfer\n\
           --menu-tab <name>       typography | display | controls | system | stats (with --view menu)\n\
           --preview-turn <style>  [sim] Render mid-transition frame (curl | slide)\n\
           --search <query>        Search current book and print matching snippets\n\
           --invert                Render inverted (white-on-black) mode\n\
           --wallpaper <image>     Process PNG/JPG into 1072x1448 dithered screensaver\n\
           --standby-json <path>   Load daily quote/calendar JSON for standby dashboard\n\
           --standby-mode <name>   dashboard | cover | wallpaper\n\
           --list-fonts            Print discovered local & system fonts and exit\n\
           --probe                 Print hardware, input, font, and LAN diagnostics\n\
           --serve                 Run standalone LAN wireless transfer server\n\
           --out <path>            [sim] Output PNG or PGM path\n\
           --dump-all <dir>        [sim] Render all pages of selected chapter\n\
           --window                [window] Launch interactive desktop simulator window\n\
           --once                  [kindle] Render one frame and exit\n\
           -h, --help              Show this help",
        env!("CARGO_PKG_VERSION")
    );
}

fn shelf_id(path: &Path, books_dir: &Path) -> Option<String> {
    // Match the id used by shelf discovery even when --book used an absolute path.
    if path.parent()?.canonicalize().ok()? != books_dir.canonicalize().ok()?
        || path.is_symlink()
        || !storage::is_supported_book_path(path)
    {
        return None;
    }
    Some(books_dir.join(path.file_name()?).display().to_string())
}

fn resume_book(state: &AppState, books_dir: &Path) -> (Book, String) {
    if let Some(id) = state.last_book.as_deref().filter(|id| *id != "demo") {
        let path = Path::new(id);
        let extra_dirs = storage::default_readonly_book_dirs();
        let allowed = shelf_id(path, books_dir).is_some()
            || extra_dirs.iter().any(|dir| shelf_id(path, dir).is_some());
        if allowed
            && path.metadata().is_ok_and(|m| m.len() > 0)
            && let Ok(book) = Book::from_file_cached(path, Path::new("folio/cache"))
            && !book.chapters.is_empty()
        {
            return (book, id.to_owned());
        }
    }
    (Book::demo(), "demo".to_string())
}

fn normalize_book_id(state: &mut AppState, id: String, books_dir: &Path) -> String {
    let Some(local) = shelf_id(Path::new(&id), books_dir).filter(|local| local != &id) else {
        return id;
    };
    if let Some(saved) = state.progress.remove(&id)
        && state
            .progress
            .get(&local)
            .is_none_or(|p| p.updated_at <= saved.updated_at)
    {
        state.progress.insert(local.clone(), saved);
    }
    if state.last_book.as_deref() == Some(&id) {
        state.last_book = Some(local.clone());
    }
    for h in &mut state.highlights {
        if h.book_id == id {
            h.book_id.clone_from(&local);
        }
    }
    local
}

fn build_app(opts: &CliOptions) -> io::Result<App> {
    let state_path = PathBuf::from(DEFAULT_STATE_PATH);
    let mut state = AppState::load(&state_path);
    if opts.invert {
        state.inverted = true;
    }
    if opts.landscape {
        state.landscape = true;
    }
    if let Some(mode) = opts.standby_mode {
        state.standby_mode = mode;
    }

    let (book, book_id) = match &opts.book_path {
        Some(path) => (
            Book::from_file_cached(path, Path::new("folio/cache"))?,
            path.display().to_string(),
        ),
        None => resume_book(&state, Path::new(DEFAULT_BOOKS_DIR)),
    };

    let book_id = normalize_book_id(&mut state, book_id, Path::new(DEFAULT_BOOKS_DIR));
    let font_spec = opts.font_spec.as_deref().or(state.font_spec.as_deref());
    let font = match font_spec {
        Some(spec) => FontFace::load_by_spec(spec).or_else(|_| FontFace::load_default())?,
        None => FontFace::load_default()?,
    };

    let preset = opts
        .preset
        .or_else(|| TypographyPreset::from_name(&state.preset))
        .unwrap_or(TypographyPreset::Classic);

    let chapter_index = opts
        .chapter
        .map(|c| c - 1)
        .or_else(|| state.progress.get(&book_id).map(|p| p.chapter_index))
        .unwrap_or(0);
    let page_index = opts
        .page
        .map(|p| p - 1)
        .or_else(|| {
            if opts.chapter.is_none() {
                state.progress.get(&book_id).map(|p| p.page_index)
            } else {
                None
            }
        })
        .unwrap_or(0);

    let initial_view = match opts.view {
        ViewArg::Reader => View::Reader {
            show_menu: false,
            menu_selected: 0,
        },
        ViewArg::Select => View::SelectParagraph { selected: 0 },
        ViewArg::Menu => View::Reader {
            show_menu: true,
            menu_selected: 0,
        },
        ViewArg::Home => View::Home { selected: 0 },
        ViewArg::Toc => View::Toc {
            selected: chapter_index.min(book.chapters.len().saturating_sub(1)),
        },
        ViewArg::TocJump => View::TocJump {
            digits: String::new(),
        },
        ViewArg::Fonts => View::FontPicker { selected: 0 },
        ViewArg::Highlights => View::Highlights {
            selected: 0,
            return_to_home: false,
        },
        ViewArg::Files => View::Files {
            tab: ui::FileTab::Books,
            selected: 0,
            confirm_delete: false,
            status_msg: None,
        },
        ViewArg::Standby => View::Standby {
            return_to_home: false,
        },
        ViewArg::Transfer => View::Transfer {
            return_to_home: false,
        },
    };

    let mut app = App::new(
        state,
        state_path,
        std::path::Path::new(DEFAULT_BOOKS_DIR),
        book,
        book_id,
        font,
        preset,
        chapter_index,
        page_index,
        initial_view,
    );

    if let Some(tab) = opts.menu_tab {
        app.set_menu_tab(tab);
    }
    if let Some(json_path) = &opts.standby_json {
        app.standby_card = Some(StandbyCard::from_json_file(json_path)?);
    }

    Ok(app)
}

fn print_fonts() {
    let fonts = discover_available_fonts();
    if fonts.is_empty() {
        println!("(no fonts discovered)");
        return;
    }
    for entry in fonts {
        let source = if entry.is_local { "本地" } else { "系统" };
        println!(
            "{:<16} {:<24} {:<18} [{}] {}",
            entry.id,
            entry.label,
            entry.style_hint,
            source,
            entry.path.display()
        );
    }
}

#[cfg(feature = "kindle")]
fn run_kindle(opts: CliOptions) -> io::Result<()> {
    use hal::HardwareControls;

    println!("Folio v{} (kindle backend)", env!("CARGO_PKG_VERSION"));
    if let Some(wp) = &opts.wallpaper_path {
        let mut canvas = render_image_screensaver(wp)?;
        if opts.invert {
            canvas.invert();
        }
        let fb_path = hal::kindle::DEFAULT_FB_PATH;
        match hal::kindle::KindleDisplay::open(fb_path) {
            Ok(mut display) => display.flush(&canvas, RefreshMode::Full)?,
            Err(err) => println!("[kindle/display] {fb_path} unavailable ({err}); skipping"),
        }
        return Ok(());
    }

    let mut controls = hal::kindle::KindleControls::default();
    let mut app = build_app(&opts)?;
    app.device_status = controls.sync_status();
    match app.state.auto_frontlight {
        Some(true) => {
            let _ = controls.set_auto_frontlight(true);
            app.device_status.auto_frontlight = Some(true);
        }
        Some(false) => {
            let _ = controls.set_auto_frontlight(false);
            app.device_status.auto_frontlight = Some(false);
            if let Some(saved_fl) = app.state.frontlight_pct {
                let _ = controls.set_frontlight(saved_fl);
            }
        }
        None => {
            if app.device_status.auto_frontlight != Some(true)
                && let Some(saved_fl) = app.state.frontlight_pct
            {
                let _ = controls.set_frontlight(saved_fl);
            }
        }
    }
    let _ = controls.set_prevent_screensaver(app.state.idle_standby_secs == 0);
    if app.state.auto_wifi_off && !matches!(app.view, View::Transfer { .. }) {
        let _ = transfer::set_wifi_enabled(false);
    }
    app.device_status = controls.sync_status();
    println!(
        "book=\"{}\" chapter=\"{}\" preset={} pages={} font=\"{}\"",
        app.book.title,
        app.book.chapters[app.chapter_index].title,
        app.preset.label(),
        app.pages.len(),
        app.font.source_name()
    );

    let canvas = app.render();
    let fb_path = hal::kindle::DEFAULT_FB_PATH;
    let mut display = match hal::kindle::KindleDisplay::open(fb_path) {
        Ok(d) => d,
        Err(err) => {
            println!("[kindle/display] {fb_path} unavailable ({err}); skipping fb0 loop");
            return Ok(());
        }
    };
    display.set_partial_waveform(app.state.partial_waveform);
    let mut haptic = hal::kindle::KindleHaptic::default();
    haptic.set_strength(app.state.effective_haptic_strength());
    let _ = controls.set_pagepress_sensitivity(app.state.pagepress_sensitivity);
    let _ = controls.set_pagepress_locked(app.state.pagepress_locked);
    display.flush(&canvas, RefreshMode::Full)?;
    haptic.pulse(15)?;

    if opts.once {
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        hal::kindle::install_signal_handlers();
        let mut cal = app.state.touch_calibration;
        let mut input = match hal::kindle::KindleInput::open_auto_calibrated(
            cal.swap_xy,
            cal.flip_x,
            cal.flip_y,
        ) {
            Ok(k) => k,
            Err(err) => {
                println!("[kindle/input] {err}; exiting after initial frame");
                return Ok(());
            }
        };

        let mut last_frame = canvas;
        let mut last_activity = std::time::Instant::now();
        let mut last_keepalive = std::time::Instant::now();
        let mut prev_prevent_ss = app.state.idle_standby_secs == 0;
        let mut was_standby = matches!(app.view, View::Standby { .. });
        let mut prev_show_menu = matches!(
            app.view,
            View::Reader {
                show_menu: true,
                ..
            }
        );
        input.set_suspended(was_standby);

        while !app.should_quit && !hal::kindle::stop_requested() {
            if cal != app.state.touch_calibration {
                cal = app.state.touch_calibration;
                input.update_calibration(cal);
            }
            let prevent_ss = app.state.idle_standby_secs == 0;
            if prevent_ss != prev_prevent_ss {
                let _ = controls.set_prevent_screensaver(prevent_ss);
                prev_prevent_ss = prevent_ss;
            }
            display.set_partial_waveform(app.state.partial_waveform);
            if let Some(hs) = app.take_pending_haptic_strength() {
                haptic.set_strength(hs);
            }
            if let Some(sens) = app.take_pending_pagepress_sensitivity() {
                let _ = controls.set_pagepress_sensitivity(sens);
            }
            if let Some(locked) = app.take_pending_pagepress_locked() {
                let _ = controls.set_pagepress_locked(locked);
            }
            haptic.set_strength(app.state.effective_haptic_strength());
            let idle_secs = last_activity.elapsed().as_secs();
            let timeout_ms =
                app.recommended_poll_timeout_ms(idle_secs, input.has_pending_gesture());
            if let Ok(Some(ev)) = input.poll_event(timeout_ms) {
                let is_sys_suspend = matches!(ev, hal::InputEvent::SystemSuspend);
                let is_sys_resume = matches!(ev, hal::InputEvent::SystemResume);
                if !matches!(
                    ev,
                    hal::InputEvent::SystemSuspend
                        | hal::InputEvent::LidClosed
                        | hal::InputEvent::Quit
                ) {
                    last_activity = std::time::Instant::now();
                }
                let mode = app.handle_input(ev);
                let now_standby = matches!(app.view, View::Standby { .. });
                let now_show_menu = matches!(
                    app.view,
                    View::Reader {
                        show_menu: true,
                        ..
                    }
                );
                let mut need_sync = !prev_show_menu && now_show_menu;
                if was_standby && !now_standby {
                    input.set_suspended(false);
                    if is_sys_resume {
                        println!("[kindle/power] resumed from suspend");
                        std::thread::sleep(std::time::Duration::from_millis(220));
                    }
                    need_sync = true;
                    last_keepalive = std::time::Instant::now();
                } else if !now_standby
                    && app.state.idle_standby_secs != 0
                    && last_keepalive.elapsed() >= std::time::Duration::from_secs(45)
                {
                    controls.reset_idle_timer();
                    last_keepalive = std::time::Instant::now();
                }
                if !was_standby && now_standby && is_sys_suspend {
                    println!("[kindle/power] entering suspend");
                    std::thread::sleep(std::time::Duration::from_millis(180));
                }
                if let Some(auto_fl) = app.take_pending_auto_frontlight() {
                    let _ = controls.set_auto_frontlight(auto_fl);
                    need_sync = true;
                }
                if let Some(pct) = app.take_pending_frontlight() {
                    let _ = controls.set_frontlight(pct);
                }
                if let Some(wifi_on) = app.take_pending_wifi_enabled() {
                    let _ = transfer::set_wifi_enabled(wifi_on);
                    need_sync = true;
                }
                if let Some(hs) = app.take_pending_haptic_strength() {
                    haptic.set_strength(hs);
                }
                if let Some(sens) = app.take_pending_pagepress_sensitivity() {
                    let _ = controls.set_pagepress_sensitivity(sens);
                }
                if let Some(locked) = app.take_pending_pagepress_locked() {
                    let _ = controls.set_pagepress_locked(locked);
                }
                if app.take_pending_reboot() {
                    let frame = ui::render_rebooting(app.state.ui_lang, &mut app.font);
                    let _ = display.flush(&frame, RefreshMode::Full);
                    let _ = controls.reboot_device();
                    return Ok(());
                }
                if let Some(mode) = mode {
                    if !now_standby {
                        haptic.pulse(15)?;
                    }
                    app.device_status = if need_sync {
                        controls.sync_status()
                    } else {
                        controls.status()
                    };
                    let frame = app.render();
                    if !now_standby && let Some((style, dir)) = app.take_page_turn_anim() {
                        let mid = canvas::compose_page_turn_frame(
                            &last_frame,
                            &frame,
                            style,
                            dir == app::PageTurnDirection::Next,
                            app.state.landscape,
                            app.state.inverted,
                            0.50,
                        );
                        display.flush(&mid, RefreshMode::Fast)?;
                    }
                    display.flush(&frame, mode)?;
                    last_frame = frame;
                }
                if !was_standby && now_standby {
                    input.set_suspended(true);
                    if app.take_pending_system_suspend() {
                        let _ = controls.request_system_suspend();
                    }
                }
                was_standby = now_standby;
                prev_show_menu = now_show_menu;
            } else if let Some(mode) = app.poll_transfer_updates() {
                last_activity = std::time::Instant::now();
                display.set_partial_waveform(app.state.partial_waveform);
                haptic.set_strength(app.state.effective_haptic_strength());
                app.device_status = controls.status();
                let frame = app.render();
                display.flush(&frame, mode)?;
                last_frame = frame;
            } else if app.state.idle_standby_secs > 0
                && idle_secs >= app.state.idle_standby_secs
                && let Some(mode) = app.enter_idle_standby()
            {
                if let Some(auto_fl) = app.take_pending_auto_frontlight() {
                    let _ = controls.set_auto_frontlight(auto_fl);
                }
                if let Some(pct) = app.take_pending_frontlight() {
                    let _ = controls.set_frontlight(pct);
                }
                if let Some(wifi_on) = app.take_pending_wifi_enabled() {
                    let _ = transfer::set_wifi_enabled(wifi_on);
                }
                app.device_status = controls.status();
                let frame = app.render();
                display.flush(&frame, mode)?;
                last_frame = frame;
                input.set_suspended(true);
                was_standby = true;
                if app.take_pending_system_suspend() {
                    let _ = controls.request_system_suspend();
                }
            }
        }
        input.set_suspended(false);
        let _ = controls.set_prevent_screensaver(false);
        if app.handoff_voyageros {
            let frame = ui::render_handoff_launching_lang(app.state.ui_lang, &mut app.font);
            let _ = display.flush(&frame, RefreshMode::Full);
            std::process::exit(app::EXIT_CODE_HANDOFF_VOYAGEROS);
        }
    }

    Ok(())
}

#[cfg(all(not(feature = "kindle"), feature = "sim"))]
fn run_sim(opts: CliOptions) -> io::Result<()> {
    println!("Folio v{} (sim backend)", env!("CARGO_PKG_VERSION"));

    if let Some(wp) = &opts.wallpaper_path {
        let mut canvas = render_image_screensaver(wp)?;
        if opts.invert {
            canvas.invert();
        }
        let mut display = hal::sim::SimDisplay::new(&opts.out_path);
        display.flush(&canvas, RefreshMode::Full)?;
        return Ok(());
    }

    let mut app = build_app(&opts)?;
    if let Some(query) = &opts.dict_query {
        let dict_dir = dict::default_dicts_dir(Path::new("folio"));
        let hits = dict::lookup_in_dir(&dict_dir, query, 5);
        println!("dict=\"{query}\" hits={}", hits.len());
        for hit in hits {
            println!("[{}] {}: {}", hit.dict_name, hit.word, hit.definition);
        }
        return Ok(());
    }
    if let Some(query) = &opts.search_query {
        let hits = app.book.search(query, 20);
        println!("search=\"{query}\" hits={}", hits.len());
        for (i, hit) in hits.iter().enumerate() {
            println!("  {:>2}. [{}] {}", i + 1, hit.chapter_title, hit.snippet);
        }
        return Ok(());
    }
    println!(
        "book=\"{}\" chapter=\"{}\" preset={} pages={} font=\"{}\"",
        app.book.title,
        app.book.chapters[app.chapter_index].title,
        app.preset.label(),
        app.pages.len(),
        app.font.source_name()
    );

    if opts.window {
        #[cfg(feature = "window")]
        {
            return hal::window::run_window_loop(&mut app);
        }
        #[cfg(not(feature = "window"))]
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Rebuild with `--features window` to launch the interactive simulator window.",
            ));
        }
    }

    if let Some(dir) = &opts.dump_all_dir {
        let total = app.pages.len();
        app.view = View::Reader {
            show_menu: false,
            menu_selected: 0,
        };
        for idx in 0..total {
            app.page_index = idx;
            let canvas = app.render();
            let out_file = dir.join(format!("page_{:03}.png", idx + 1));
            let mut display = hal::sim::SimDisplay::new(out_file);
            display.flush(&canvas, RefreshMode::Partial)?;
        }
        return Ok(());
    }

    if let Some(style) = opts.preview_turn {
        let prev = app.render();
        let _ = app.handle_command(app::AppCommand::PageNext);
        let next = app.render();
        let mid = canvas::compose_page_turn_frame(
            &prev,
            &next,
            style,
            true,
            app.state.landscape,
            app.state.inverted,
            0.50,
        );
        let mut display = hal::sim::SimDisplay::new(&opts.out_path);
        display.flush(&mid, RefreshMode::Fast)?;
        return Ok(());
    }

    let canvas = app.render();
    let mut display = hal::sim::SimDisplay::new(&opts.out_path);
    display.flush(&canvas, RefreshMode::Full)?;
    let mut haptic = hal::sim::SimHaptic;
    haptic.pulse(15)?;
    Ok(())
}

fn run_serve(opts: &CliOptions) -> io::Result<()> {
    let base_dir = PathBuf::from("folio");
    let book = match &opts.book_path {
        Some(path) => Book::from_file(path)?,
        None => {
            resume_book(
                &AppState::load(Path::new(DEFAULT_STATE_PATH)),
                Path::new(DEFAULT_BOOKS_DIR),
            )
            .0
        }
    };
    let server = transfer::TransferServer::start(
        base_dir.clone(),
        transfer::DEFAULT_TRANSFER_PORT,
        std::sync::Arc::new(book),
        false,
    )?;
    println!(
        "Folio v{} — LAN Wireless Transfer",
        env!("CARGO_PKG_VERSION")
    );
    println!("URL:  {}", server.url());
    println!("Root: {}/{{books,fonts,wallpapers}}/", base_dir.display());
    println!("Press Ctrl+C to stop.");

    let mut seen = 0usize;
    loop {
        let received = server.received();
        if received.len() > seen {
            for item in &received[seen..] {
                println!(
                    "  [+] {} -> {}/ ({})",
                    item.name,
                    item.kind.subdir(),
                    transfer::format_bytes(item.bytes)
                );
            }
            seen = received.len();
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

fn main() -> io::Result<()> {
    let Some(opts) = parse_args()? else {
        return Ok(());
    };

    if opts.list_fonts {
        print_fonts();
        return Ok(());
    }

    if opts.probe {
        print!("{}", hal::kindle::probe_hardware_report());
        return Ok(());
    }

    if opts.serve {
        return run_serve(&opts);
    }

    #[cfg(feature = "kindle")]
    {
        run_kindle(opts)
    }

    #[cfg(all(not(feature = "kindle"), feature = "sim"))]
    {
        run_sim(opts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_only_opens_valid_local_books() {
        let root = env::temp_dir().join(format!("folio_resume_{}", std::process::id()));
        let dir = root.join("books");
        std::fs::create_dir_all(&dir).unwrap();
        let book = dir.join("book.txt");
        let bad = dir.join("bad.epub");
        let outside = root.join("outside.txt");
        std::fs::write(&book, "第一章 雪\n上山。").unwrap();
        std::fs::write(&bad, b"broken").unwrap();
        std::fs::write(&outside, "不能续读").unwrap();
        let mut state = AppState::default();
        assert_eq!(resume_book(&state, &dir).1, "demo");
        for path in [dir.join("missing.txt"), bad, outside, PathBuf::from("demo")] {
            state.last_book = Some(path.display().to_string());
            assert_eq!(resume_book(&state, &dir).1, "demo");
        }
        let id = book.display().to_string();
        state.record_progress(&id, 0, 0, 1, 1);
        assert_eq!(resume_book(&state, &dir).1, id);
        let alias = dir.join("./book.txt").display().to_string();
        state.record_progress(&alias, 1, 3, 6, 4);
        assert_eq!(normalize_book_id(&mut state, alias, &dir), id);
        assert_eq!(state.progress[&id].page_index, 3);
        assert_eq!(state.last_book.as_ref(), Some(&id));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
