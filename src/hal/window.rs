//! Real-time desktop simulator window (`--features window`, macOS/desktop only).
//!
//! Downscales the 1072×1448 e-ink canvas 2×2 to 536×724 with keyboard bindings mirroring
//! Kindle Voyage PagePress actions and a brief flash on full refreshes.

use std::io;
use std::time::{Duration, Instant};

use minifb::{Key, KeyRepeat, MouseButton, MouseMode, Window, WindowOptions};

use crate::app::{App, AppCommand, View};
use crate::canvas::{GrayCanvas, SCREEN_HEIGHT, SCREEN_WIDTH};
use crate::hal::{InputEvent, RefreshMode, SwipeDir};

const WIN_W: usize = SCREEN_WIDTH / 2;
const WIN_H: usize = SCREEN_HEIGHT / 2;

pub fn run_window_loop(app: &mut App) -> io::Result<()> {
    let mut window = Window::new(
        &app.status_title(),
        WIN_W,
        WIN_H,
        WindowOptions {
            resize: false,
            scale: minifb::Scale::X1,
            ..WindowOptions::default()
        },
    )
    .map_err(|e| io::Error::other(format!("failed to open simulator window: {e}")))?;

    window.set_target_fps(30);
    if app.device_status.frontlight_pct.is_none() {
        app.device_status.frontlight_pct = app.state.frontlight_pct.or(Some(35));
    }

    let mut canvas = app.render();
    let mut fb = downscale_2x2_argb(&canvas, false);
    window
        .update_with_buffer(&fb, WIN_W, WIN_H)
        .map_err(|e| io::Error::other(format!("window blit error: {e}")))?;

    let mut drag_start: Option<(usize, usize)> = None;
    let mut last_transfer_poll = Instant::now();
    while window.is_open() && !app.should_quit {
        let is_mouse_down = window.get_mouse_down(MouseButton::Left);
        let pointer_mode = match (is_mouse_down, drag_start) {
            (true, None) => {
                if let Some((mx, my)) = window.get_mouse_pos(MouseMode::Clamp) {
                    let x = (mx.max(0.0) * 2.0).round() as usize;
                    let y = (my.max(0.0) * 2.0).round() as usize;
                    drag_start = Some((x, y));
                }
                None
            }
            (false, Some((sx, sy))) => {
                drag_start = None;
                let (ex, ey) = window
                    .get_mouse_pos(MouseMode::Clamp)
                    .map(|(mx, my)| {
                        (
                            (mx.max(0.0) * 2.0).round() as usize,
                            (my.max(0.0) * 2.0).round() as usize,
                        )
                    })
                    .unwrap_or((sx, sy));
                let dx = ex as i32 - sx as i32;
                let dy = ey as i32 - sy as i32;
                let ev = if dx.abs() >= 90 && dx.abs() * 10 > dy.abs() * 14 {
                    InputEvent::Drag {
                        start_x: sx,
                        start_y: sy,
                        end_x: ex,
                        end_y: ey,
                    }
                } else if dy.abs() >= 90 && dy.abs() * 10 > dx.abs() * 14 {
                    if sx < crate::canvas::SCREEN_WIDTH / 8 {
                        InputEvent::EdgeSwipe {
                            left_edge: true,
                            up: dy < 0,
                        }
                    } else {
                        InputEvent::Swipe(if dy < 0 { SwipeDir::Up } else { SwipeDir::Down })
                    }
                } else {
                    InputEvent::Tap { x: ex, y: ey }
                };
                app.handle_input(ev)
            }
            _ => None,
        };

        let transfer_refresh = if matches!(app.view, View::Transfer { .. })
            && last_transfer_poll.elapsed() >= Duration::from_millis(300)
        {
            last_transfer_poll = Instant::now();
            app.poll_transfer_updates()
        } else {
            None
        };

        let refresh = pointer_mode.or(transfer_refresh).or_else(|| {
            if window.is_key_pressed(Key::P, KeyRepeat::No)
                || (matches!(app.view, View::Standby { .. })
                    && window.is_key_pressed(Key::Escape, KeyRepeat::No))
            {
                return app.handle_input(InputEvent::PowerToggle);
            }
            poll_command(&window, &app.view).and_then(|c| app.handle_command(c))
        });
        if let Some(mode) = refresh {
            let next_canvas = app.render();
            if let Some((style, dir)) = app.take_page_turn_anim() {
                for &t in &[0.18_f32, 0.36, 0.54, 0.72, 0.88] {
                    let mid = crate::canvas::compose_page_turn_frame(
                        &canvas,
                        &next_canvas,
                        style,
                        dir == crate::app::PageTurnDirection::Next,
                        app.state.landscape,
                        app.state.inverted,
                        t,
                    );
                    let mid_fb = downscale_2x2_argb(&mid, false);
                    let _ = window.update_with_buffer(&mid_fb, WIN_W, WIN_H);
                    std::thread::sleep(Duration::from_millis(18));
                }
            }
            canvas = next_canvas;
            window.set_title(&app.status_title());

            // Simulate subtle e-ink full-refresh flash when clearing ghosting.
            if mode == RefreshMode::Full {
                let flash = downscale_2x2_argb(&canvas, true);
                let _ = window.update_with_buffer(&flash, WIN_W, WIN_H);
                std::thread::sleep(Duration::from_millis(65));
            }
            fb = downscale_2x2_argb(&canvas, false);
            window
                .update_with_buffer(&fb, WIN_W, WIN_H)
                .map_err(|e| io::Error::other(format!("window blit error: {e}")))?;
        } else {
            window.update();
        }
    }

    Ok(())
}

fn poll_command(window: &Window, view: &View) -> Option<AppCommand> {
    if matches!(view, View::TocJump { .. }) {
        for (key, d) in [
            (Key::Key0, 0),
            (Key::Key1, 1),
            (Key::Key2, 2),
            (Key::Key3, 3),
            (Key::Key4, 4),
            (Key::Key5, 5),
            (Key::Key6, 6),
            (Key::Key7, 7),
            (Key::Key8, 8),
            (Key::Key9, 9),
        ] {
            if window.is_key_pressed(key, KeyRepeat::No) {
                return Some(AppCommand::KeypadInput(crate::ui::KeypadKey::Digit(d)));
            }
        }
        if window.is_key_pressed(Key::Backspace, KeyRepeat::No) {
            return Some(AppCommand::KeypadInput(crate::ui::KeypadKey::Backspace));
        }
        if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
            return Some(AppCommand::KeypadInput(crate::ui::KeypadKey::Confirm));
        }
        if window.is_key_pressed(Key::Escape, KeyRepeat::No) {
            return Some(AppCommand::Back);
        }
        return None;
    }
    if window.is_key_pressed(Key::Right, KeyRepeat::Yes)
        || window.is_key_pressed(Key::Space, KeyRepeat::No)
        || window.is_key_pressed(Key::J, KeyRepeat::Yes)
        || window.is_key_pressed(Key::Down, KeyRepeat::Yes)
    {
        return Some(AppCommand::PageNext);
    }
    if window.is_key_pressed(Key::Left, KeyRepeat::Yes)
        || window.is_key_pressed(Key::K, KeyRepeat::Yes)
        || window.is_key_pressed(Key::Up, KeyRepeat::Yes)
    {
        return Some(AppCommand::PagePrev);
    }
    if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
        return Some(AppCommand::Confirm);
    }
    if window.is_key_pressed(Key::M, KeyRepeat::No) {
        return Some(AppCommand::ToggleMenu);
    }
    if window.is_key_pressed(Key::I, KeyRepeat::No) {
        return Some(AppCommand::ToggleInvert);
    }
    if window.is_key_pressed(Key::P, KeyRepeat::No) {
        return Some(AppCommand::CyclePreset);
    }
    if window.is_key_pressed(Key::F, KeyRepeat::No) {
        return Some(AppCommand::CycleFont);
    }
    if window.is_key_pressed(Key::T, KeyRepeat::No) {
        return Some(AppCommand::OpenToc);
    }
    if window.is_key_pressed(Key::N, KeyRepeat::No) {
        return Some(AppCommand::OpenHighlights);
    }
    if window.is_key_pressed(Key::E, KeyRepeat::No) {
        return Some(AppCommand::OpenFiles);
    }
    if window.is_key_pressed(Key::U, KeyRepeat::No) {
        return Some(AppCommand::JumpBack);
    }
    if window.is_key_pressed(Key::Y, KeyRepeat::No) {
        return Some(AppCommand::ToggleLandscape);
    }
    if window.is_key_pressed(Key::V, KeyRepeat::No) {
        return Some(AppCommand::LookupSelected);
    }
    if window.is_key_pressed(Key::R, KeyRepeat::No) {
        return Some(if matches!(view, View::ShelfActions { .. }) {
            AppCommand::ResetSelected
        } else {
            AppCommand::ForceFullRefresh
        });
    }
    if window.is_key_pressed(Key::O, KeyRepeat::No) {
        return Some(AppCommand::CycleShelfSort);
    }
    if window.is_key_pressed(Key::D, KeyRepeat::No)
        || window.is_key_pressed(Key::Backspace, KeyRepeat::No)
        || window.is_key_pressed(Key::Delete, KeyRepeat::No)
    {
        return Some(AppCommand::DeleteSelected);
    }
    if window.is_key_pressed(Key::H, KeyRepeat::No) {
        return Some(AppCommand::OpenHome);
    }
    if window.is_key_pressed(Key::S, KeyRepeat::No) {
        return Some(AppCommand::OpenStandby);
    }
    if window.is_key_pressed(Key::C, KeyRepeat::No) {
        return Some(AppCommand::CycleStandbyMode);
    }
    if window.is_key_pressed(Key::G, KeyRepeat::No) {
        return Some(AppCommand::CycleFooterMode);
    }
    if window.is_key_pressed(Key::Key9, KeyRepeat::Yes) {
        return Some(AppCommand::AdjustFontSize(-2));
    }
    if window.is_key_pressed(Key::Key0, KeyRepeat::Yes) {
        return Some(AppCommand::AdjustFontSize(2));
    }
    if window.is_key_pressed(Key::W, KeyRepeat::No) {
        return Some(AppCommand::OpenTransfer);
    }
    if window.is_key_pressed(Key::L, KeyRepeat::No) {
        return Some(AppCommand::CycleFrontlight);
    }
    if window.is_key_pressed(Key::Comma, KeyRepeat::Yes) {
        return Some(AppCommand::AdjustFrontlight(-10));
    }
    if window.is_key_pressed(Key::Period, KeyRepeat::Yes) {
        return Some(AppCommand::AdjustFrontlight(10));
    }
    if window.is_key_pressed(Key::B, KeyRepeat::No) {
        return Some(AppCommand::ToggleBookmark);
    }
    if window.is_key_pressed(Key::Escape, KeyRepeat::No) {
        return Some(AppCommand::Back);
    }
    if window.is_key_pressed(Key::LeftBracket, KeyRepeat::Yes)
        || window.is_key_pressed(Key::Minus, KeyRepeat::Yes)
    {
        return Some(AppCommand::AdjustInk(-0.10));
    }
    if window.is_key_pressed(Key::RightBracket, KeyRepeat::Yes)
        || window.is_key_pressed(Key::Equal, KeyRepeat::Yes)
    {
        return Some(AppCommand::AdjustInk(0.10));
    }
    if window.is_key_pressed(Key::Q, KeyRepeat::No) {
        return Some(AppCommand::Quit);
    }
    None
}

fn downscale_2x2_argb(canvas: &GrayCanvas, invert: bool) -> Vec<u32> {
    let src = canvas.as_slice();
    let sw = canvas.width();
    let mut out = vec![0u32; WIN_W * WIN_H];

    for y in 0..WIN_H {
        let sy0 = y * 2;
        let sy1 = sy0 + 1;
        for x in 0..WIN_W {
            let sx0 = x * 2;
            let sx1 = sx0 + 1;
            let sum = src[sy0 * sw + sx0] as u32
                + src[sy0 * sw + sx1] as u32
                + src[sy1 * sw + sx0] as u32
                + src[sy1 * sw + sx1] as u32;
            let mut g = (sum / 4) as u8;
            if invert {
                g = 255 - g;
            }
            let r = g as u32;
            out[y * WIN_W + x] = (r << 16) | (r << 8) | r;
        }
    }

    out
}
