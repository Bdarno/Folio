//! Kindle Voyage (i.MX6SL / Lab126) `mxcfb` framebuffer and 32-bit `input_event` ABI.
//!
//! Struct layouts and ioctl numbers match `eink/mxcfb-kindle.h` from FBInk / Kindle 5.x kernels.

use crate::canvas::{SCREEN_HEIGHT, SCREEN_WIDTH};
use crate::hal::{InputEvent, PagePressButton, PressKind, RefreshMode, SwipeDir};

#[repr(C)]
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MxcfbRect {
    pub top: u32,
    pub left: u32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MxcfbAltBufferData {
    pub phys_addr: u32,
    pub width: u32,
    pub height: u32,
    pub alt_update_region: MxcfbRect,
}

#[repr(C)]
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MxcfbUpdateData {
    pub update_region: MxcfbRect,
    pub waveform_mode: u32,
    pub update_mode: u32,
    pub update_marker: u32,
    pub hist_bw_waveform_mode: u32,
    pub hist_gray_waveform_mode: u32,
    pub temp: i32,
    pub flags: u32,
    pub alt_buffer_data: MxcfbAltBufferData,
}

#[repr(C)]
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MxcfbUpdateMarkerData {
    pub update_marker: u32,
    pub collision_test: u32,
}

/// Linux `struct input_event` on 32-bit ARM Kindle kernels (32-bit `timeval`).
///
/// Using explicit `i32` timestamps avoids ABI mismatch when compiling with musl 1.2+
/// where `time_t` is 64-bit.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RawInputEvent32 {
    pub tv_sec: i32,
    pub tv_usec: i32,
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

#[allow(dead_code)]
pub const FBIOGET_VSCREENINFO: u32 = 0x4600;
#[allow(dead_code)]
pub const FBIOGET_FSCREENINFO: u32 = 0x4602;

/// `_IOW('F', 0x2E, struct mxcfb_update_data)` (size 72 bytes)
#[allow(dead_code)]
pub const MXCFB_SEND_UPDATE: u32 = 0x4048_462E;
/// `_IOWR('F', 0x2F, struct mxcfb_update_marker_data)` (size 8 bytes)
#[allow(dead_code)]
pub const MXCFB_WAIT_FOR_UPDATE_COMPLETE: u32 = 0xC008_462F;

#[allow(dead_code)]
pub const GRAYSCALE_8BIT_INVERTED: u32 = 0x2;

#[allow(dead_code)]
pub const UPDATE_MODE_PARTIAL: u32 = 0x0;
#[allow(dead_code)]
pub const UPDATE_MODE_FULL: u32 = 0x1;

#[allow(dead_code)]
pub const WAVEFORM_MODE_DU: u32 = 0x1;
#[allow(dead_code)]
pub const WAVEFORM_MODE_GC16: u32 = 0x2;
#[allow(dead_code)]
pub const WAVEFORM_MODE_GC16_FAST: u32 = 0x3;
#[allow(dead_code)]
pub const WAVEFORM_MODE_A2: u32 = 0x4;
#[allow(dead_code)]
pub const WAVEFORM_MODE_GL16: u32 = 0x5;
#[allow(dead_code)]
pub const WAVEFORM_MODE_REAGL: u32 = 0x8;
#[allow(dead_code)]
pub const WAVEFORM_MODE_REAGLD: u32 = 0x9;
#[allow(dead_code)]
pub const WAVEFORM_MODE_AUTO: u32 = 257;

#[allow(dead_code)]
pub const TEMP_USE_AMBIENT: i32 = 0x1000;
#[allow(dead_code)]
pub const TEMP_USE_AUTO: i32 = 0x1001;

#[allow(dead_code)]
pub const EPDC_FLAG_FORCE_MONOCHROME: u32 = 0x02;
#[allow(dead_code)]
pub const EPDC_FLAG_USE_REAGLD: u32 = 0x1000;

#[allow(dead_code)]
pub const EV_SYN: u16 = 0x00;
#[allow(dead_code)]
pub const SYN_REPORT: u16 = 0x00;
#[allow(dead_code)]
pub const EV_KEY: u16 = 0x01;
#[allow(dead_code)]
pub const EV_ABS: u16 = 0x03;
#[allow(dead_code)]
pub const EV_SW: u16 = 0x05;
#[allow(dead_code)]
pub const KEY_PAGEUP: u16 = 104;
#[allow(dead_code)]
pub const KEY_PAGEDOWN: u16 = 109;
#[allow(dead_code)]
pub const KEY_VOLUMEDOWN: u16 = 114;
#[allow(dead_code)]
pub const KEY_VOLUMEUP: u16 = 115;
#[allow(dead_code)]
pub const KEY_POWER: u16 = 116;
#[allow(dead_code)]
pub const KEY_SLEEP: u16 = 142;
#[allow(dead_code)]
pub const SW_LID: u16 = 0x00;
#[allow(dead_code)]
pub const BTN_TOUCH: u16 = 0x14A;

#[allow(dead_code)]
pub const ABS_X: u16 = 0x00;
#[allow(dead_code)]
pub const ABS_Y: u16 = 0x01;
#[allow(dead_code)]
pub const ABS_MT_SLOT: u16 = 0x2F;
#[allow(dead_code)]
pub const ABS_MT_POSITION_X: u16 = 0x35;
#[allow(dead_code)]
pub const ABS_MT_POSITION_Y: u16 = 0x36;
#[allow(dead_code)]
pub const ABS_MT_TRACKING_ID: u16 = 0x39;

/// `_IOR('E', 0x06, char[64])`
#[allow(dead_code)]
pub const EVIOCGNAME_64: u32 = 0x8040_4506;
/// `_IOR('E', 0x20 + EV_KEY, uint8_t[32])`
#[allow(dead_code)]
pub const EVIOCGBIT_KEY_32: u32 = 0x8020_4521;
/// `_IOR('E', 0x20 + EV_ABS, uint8_t[8])`
#[allow(dead_code)]
pub const EVIOCGBIT_ABS: u32 = 0x8008_4523;
/// `_IOR('E', 0x20 + EV_SW, uint8_t[8])`
#[allow(dead_code)]
pub const EVIOCGBIT_SW_8: u32 = 0x8008_4525;
/// `_IOR('E', 0x40 + code, struct input_absinfo)` (size 24 bytes)
#[allow(dead_code)]
pub const EVIOCGABS_X: u32 = 0x8018_4540;
#[allow(dead_code)]
pub const EVIOCGABS_Y: u32 = 0x8018_4541;
#[allow(dead_code)]
pub const EVIOCGABS_MT_X: u32 = 0x8018_4575;
#[allow(dead_code)]
pub const EVIOCGABS_MT_Y: u32 = 0x8018_4576;

/// Linux `struct input_absinfo` (24 bytes on 32-bit and 64-bit targets).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub struct InputAbsInfo {
    pub value: i32,
    pub minimum: i32,
    pub maximum: i32,
    pub fuzz: i32,
    pub flat: i32,
    pub resolution: i32,
}

/// Hardware axis range reported by `EVIOCGABS_*`, mapped cleanly onto screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub struct TouchAxisRange {
    pub min: i32,
    pub max: i32,
}

#[allow(dead_code)]
impl TouchAxisRange {
    pub fn scale_to(self, raw: i32, screen_dim: usize) -> usize {
        if screen_dim == 0 {
            return 0;
        }
        let max_px = (screen_dim - 1) as i64;
        if self.max <= self.min {
            return raw.clamp(0, max_px as i32) as usize;
        }
        let clamped = (raw as i64).clamp(self.min as i64, self.max as i64);
        let span = self.max as i64 - self.min as i64;
        let scaled = ((clamped - self.min as i64) * max_px + span / 2) / span;
        scaled.clamp(0, max_px) as usize
    }
}

/// Pure-Rust single-finger touchscreen recognizer supporting both evdev MT Type B
/// (`ABS_MT_TRACKING_ID` / `ABS_MT_POSITION_X/Y`) and single-touch (`BTN_TOUCH` / `ABS_X/Y`).
#[allow(dead_code)]
pub struct TouchRecognizer {
    x_range: TouchAxisRange,
    y_range: TouchAxisRange,
    screen_w: usize,
    screen_h: usize,
    swipe_threshold: i32,
    slot: i32,
    active: bool,
    pending_down: bool,
    pending_up: bool,
    start_x: usize,
    start_y: usize,
    raw_x: i32,
    raw_y: i32,
    swap_xy: bool,
    flip_x: bool,
    flip_y: bool,
    emit_drag: bool,
}

impl Default for TouchRecognizer {
    fn default() -> Self {
        Self::new(
            TouchAxisRange {
                min: 0,
                max: (SCREEN_WIDTH - 1) as i32,
            },
            TouchAxisRange {
                min: 0,
                max: (SCREEN_HEIGHT - 1) as i32,
            },
            SCREEN_WIDTH,
            SCREEN_HEIGHT,
        )
    }
}

#[allow(dead_code)]
impl TouchRecognizer {
    pub fn new(
        x_range: TouchAxisRange,
        y_range: TouchAxisRange,
        screen_w: usize,
        screen_h: usize,
    ) -> Self {
        Self {
            x_range,
            y_range,
            screen_w,
            screen_h,
            swipe_threshold: 90,
            slot: 0,
            active: false,
            pending_down: false,
            pending_up: false,
            start_x: 0,
            start_y: 0,
            raw_x: 0,
            raw_y: 0,
            swap_xy: false,
            flip_x: false,
            flip_y: false,
            emit_drag: false,
        }
    }

    pub fn with_drag_events(mut self, enabled: bool) -> Self {
        self.emit_drag = enabled;
        self
    }

    pub fn with_calibration(mut self, swap_xy: bool, flip_x: bool, flip_y: bool) -> Self {
        self.set_calibration(swap_xy, flip_x, flip_y);
        self
    }

    pub fn set_calibration(&mut self, swap_xy: bool, flip_x: bool, flip_y: bool) {
        self.reset();
        self.swap_xy = swap_xy;
        self.flip_x = flip_x;
        self.flip_y = flip_y;
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.pending_down = false;
        self.pending_up = false;
    }

    fn mapped_xy(&self) -> (usize, usize) {
        let (mut x, mut y) = if self.swap_xy {
            (
                self.y_range.scale_to(self.raw_y, self.screen_w),
                self.x_range.scale_to(self.raw_x, self.screen_h),
            )
        } else {
            (
                self.x_range.scale_to(self.raw_x, self.screen_w),
                self.y_range.scale_to(self.raw_y, self.screen_h),
            )
        };
        if self.flip_x {
            x = self.screen_w.saturating_sub(1).saturating_sub(x);
        }
        if self.flip_y {
            y = self.screen_h.saturating_sub(1).saturating_sub(y);
        }
        (x, y)
    }

    pub fn push(&mut self, ev: RawInputEvent32) -> Option<InputEvent> {
        match (ev.kind, ev.code) {
            (EV_ABS, ABS_MT_SLOT) => {
                self.slot = ev.value;
            }
            (EV_ABS, ABS_MT_TRACKING_ID) if self.slot == 0 => {
                if ev.value >= 0 {
                    self.pending_down = true;
                } else {
                    self.pending_up = true;
                }
            }
            (EV_ABS, ABS_MT_POSITION_X) if self.slot == 0 => {
                self.raw_x = ev.value;
            }
            (EV_ABS, ABS_MT_POSITION_Y) if self.slot == 0 => {
                self.raw_y = ev.value;
            }
            (EV_ABS, ABS_X) => {
                self.raw_x = ev.value;
            }
            (EV_ABS, ABS_Y) => {
                self.raw_y = ev.value;
            }
            (EV_KEY, BTN_TOUCH) => {
                if ev.value == 1 {
                    self.pending_down = true;
                } else if ev.value == 0 {
                    self.pending_up = true;
                }
            }
            (EV_SYN, SYN_REPORT) => {
                let (cur_x, cur_y) = self.mapped_xy();
                let pending_down = self.pending_down;
                let pending_up = self.pending_up;
                // Always clear pending edge flags on SYN_REPORT so split ABS_MT_TRACKING_ID /
                // BTN_TOUCH packets never leak into the next touch-down as a phantom tap.
                self.pending_down = false;
                self.pending_up = false;

                if pending_down && pending_up {
                    self.active = false;
                    return Some(InputEvent::Tap { x: cur_x, y: cur_y });
                }
                if pending_down && !self.active {
                    self.active = true;
                    self.start_x = cur_x;
                    self.start_y = cur_y;
                }
                if pending_up && self.active {
                    self.active = false;
                    let dx = cur_x as i32 - self.start_x as i32;
                    let dy = cur_y as i32 - self.start_y as i32;
                    if dx.abs() >= self.swipe_threshold && dx.abs() * 10 > dy.abs() * 14 {
                        if self.emit_drag {
                            return Some(InputEvent::Drag {
                                start_x: self.start_x,
                                start_y: self.start_y,
                                end_x: cur_x,
                                end_y: cur_y,
                            });
                        }
                        return Some(InputEvent::Swipe(if dx < 0 {
                            SwipeDir::Left
                        } else {
                            SwipeDir::Right
                        }));
                    }
                    if dy.abs() >= self.swipe_threshold && dy.abs() * 10 > dx.abs() * 14 {
                        if self.start_x < self.screen_w / 8 {
                            return Some(InputEvent::EdgeSwipe {
                                left_edge: true,
                                up: dy < 0,
                            });
                        }
                        return Some(InputEvent::Swipe(if dy < 0 {
                            SwipeDir::Up
                        } else {
                            SwipeDir::Down
                        }));
                    }
                    return Some(InputEvent::Tap { x: cur_x, y: cur_y });
                }
            }
            _ => {}
        }
        None
    }
}

/// Map abstract refresh mode and user partial waveform preference to Kindle Voyage
/// i.MX6SL `(waveform_mode, update_mode)`.
#[allow(dead_code)]
pub fn waveform_for_mode_with(
    mode: RefreshMode,
    partial: crate::storage::PartialWaveform,
) -> (u32, u32) {
    match mode {
        RefreshMode::Full => (WAVEFORM_MODE_GC16, UPDATE_MODE_FULL),
        RefreshMode::Partial => match partial {
            // Hardware-verified on Kindle Voyage 5.13.6: GC16 (0x2) + PARTIAL drives full
            // black-and-white transitions sharply without flashing, whereas hardcoded 0x3/0x8
            // under-drive or speckle on this panel's .wbf waveform table.
            crate::storage::PartialWaveform::Reagl => (WAVEFORM_MODE_GC16, UPDATE_MODE_PARTIAL),
            crate::storage::PartialWaveform::Gl16 => (WAVEFORM_MODE_AUTO, UPDATE_MODE_PARTIAL),
            crate::storage::PartialWaveform::Du => (WAVEFORM_MODE_DU, UPDATE_MODE_PARTIAL),
        },
        // Non-flashing 16-level GC16 for all menus, tabs, lists, toasts, and UI overlays.
        RefreshMode::Fast => (WAVEFORM_MODE_GC16, UPDATE_MODE_PARTIAL),
    }
}

/// Build a Kindle Voyage (Wario) `MxcfbUpdateData` payload matching FBInk / KOReader semantics.
///
/// Setting `hist_bw_waveform_mode` / `hist_gray_waveform_mode` to `0` (`WAVEFORM_MODE_INIT`)
/// clears pixels toward white; populating valid waveforms (`GC16` for gray) and `TEMP_USE_AUTO`
/// avoids washed-out partial UI overlays on Kindle Voyage 5.13.6.
#[allow(dead_code)]
pub fn build_mxcfb_update_data(
    region: MxcfbRect,
    waveform_mode: u32,
    update_mode: u32,
    update_marker: u32,
) -> MxcfbUpdateData {
    let (hist_bw_waveform_mode, hist_gray_waveform_mode) = match waveform_mode {
        WAVEFORM_MODE_REAGL => (WAVEFORM_MODE_REAGL, WAVEFORM_MODE_REAGL),
        WAVEFORM_MODE_GC16 | WAVEFORM_MODE_AUTO => (WAVEFORM_MODE_DU, WAVEFORM_MODE_GC16),
        _ => (WAVEFORM_MODE_DU, WAVEFORM_MODE_GC16_FAST),
    };
    let flags = match waveform_mode {
        WAVEFORM_MODE_REAGLD => EPDC_FLAG_USE_REAGLD,
        WAVEFORM_MODE_DU | WAVEFORM_MODE_A2 => EPDC_FLAG_FORCE_MONOCHROME,
        _ => 0,
    };
    MxcfbUpdateData {
        update_region: region,
        waveform_mode,
        update_mode,
        update_marker,
        hist_bw_waveform_mode,
        hist_gray_waveform_mode,
        temp: TEMP_USE_AUTO,
        flags,
        alt_buffer_data: MxcfbAltBufferData::default(),
    }
}

/// Map abstract refresh mode to Kindle Voyage i.MX6SL `(waveform_mode, update_mode)`.
#[allow(dead_code)]
pub fn waveform_for_mode(mode: RefreshMode) -> (u32, u32) {
    waveform_for_mode_with(mode, crate::storage::PartialWaveform::Reagl)
}

/// Parse Kindle Voyage physical power button (`KEY_POWER` / `KEY_SLEEP`) and magnetic
/// Hall cover switch (`SW_LID`) events.
#[allow(dead_code)]
pub fn parse_power_or_lid_event(ev: RawInputEvent32) -> Option<InputEvent> {
    match (ev.kind, ev.code, ev.value) {
        (EV_KEY, KEY_POWER | KEY_SLEEP, 1) => Some(InputEvent::PowerToggle),
        (EV_SW, SW_LID, 1) => Some(InputEvent::LidClosed),
        (EV_SW, SW_LID, 0) => Some(InputEvent::LidOpened),
        _ => None,
    }
}

/// Convert a raw `fsr_keypad` input event into a Folio `InputEvent`.
///
/// Only key-press (`value == 1`) transitions are emitted; repeats (`value == 2`) are ignored.
#[allow(dead_code)]
pub fn parse_raw_event(ev: RawInputEvent32) -> Option<InputEvent> {
    if ev.kind != EV_KEY || ev.value != 1 {
        return None;
    }
    match ev.code {
        KEY_PAGEUP | KEY_VOLUMEUP => Some(InputEvent::PagePress {
            button: PagePressButton::Left,
            kind: PressKind::Short,
        }),
        KEY_PAGEDOWN | KEY_VOLUMEDOWN => Some(InputEvent::PagePress {
            button: PagePressButton::Right,
            kind: PressKind::Short,
        }),
        _ => None,
    }
}

/// Pure-Rust gesture recognizer for Kindle Voyage PagePress buttons.
///
/// Distinguishes:
/// - `Short`: quick press & release
/// - `Long`: held for >= `long_press_ms` (default 450 ms)
/// - `Double`: two short presses on the same button within `double_tap_ms` (default 320 ms)
#[allow(dead_code)]
pub struct GestureRecognizer {
    long_press_ms: u64,
    double_tap_ms: u64,
    pressed: Option<(PagePressButton, u64)>,
    pending_tap: Option<(PagePressButton, u64)>,
}

#[allow(dead_code)]
impl Default for GestureRecognizer {
    fn default() -> Self {
        Self::new(450, 320)
    }
}

#[allow(dead_code)]
impl GestureRecognizer {
    pub fn new(long_press_ms: u64, double_tap_ms: u64) -> Self {
        Self {
            long_press_ms,
            double_tap_ms,
            pressed: None,
            pending_tap: None,
        }
    }

    /// Feed a raw input event with timestamp `now_ms`.
    pub fn push(&mut self, ev: RawInputEvent32, now_ms: u64) -> Option<InputEvent> {
        if ev.kind != EV_KEY {
            return None;
        }
        let button = match ev.code {
            KEY_PAGEUP | KEY_VOLUMEUP => PagePressButton::Left,
            KEY_PAGEDOWN | KEY_VOLUMEDOWN => PagePressButton::Right,
            _ => return None,
        };

        match ev.value {
            // Press down
            1 => {
                self.pressed = Some((button, now_ms));
                None
            }
            // Release
            0 => {
                let (down_btn, down_ms) = self.pressed.take()?;
                if down_btn != button {
                    return None;
                }
                let held = now_ms.saturating_sub(down_ms);
                if held >= self.long_press_ms {
                    self.pending_tap = None;
                    return Some(InputEvent::PagePress {
                        button,
                        kind: PressKind::Long,
                    });
                }
                if let Some((prev_btn, prev_ms)) = self.pending_tap
                    && prev_btn == button
                    && now_ms.saturating_sub(prev_ms) <= self.double_tap_ms
                {
                    self.pending_tap = None;
                    return Some(InputEvent::PagePress {
                        button,
                        kind: PressKind::Double,
                    });
                }
                self.pending_tap = Some((button, now_ms));
                None
            }
            // Ignore key repeats (2)
            _ => None,
        }
    }

    /// Flush a pending single tap once the double-tap window has elapsed.
    pub fn flush(&mut self, now_ms: u64) -> Option<InputEvent> {
        if let Some((btn, tap_ms)) = self.pending_tap
            && now_ms.saturating_sub(tap_ms) > self.double_tap_ms
        {
            self.pending_tap = None;
            return Some(InputEvent::PagePress {
                button: btn,
                kind: PressKind::Short,
            });
        }
        None
    }

    pub fn has_pending_gesture(&self) -> bool {
        self.pressed.is_some() || self.pending_tap.is_some()
    }

    pub fn reset(&mut self) {
        self.pressed = None;
        self.pending_tap = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn mxcfb_struct_sizes_match_kindle_voyage_abi() {
        assert_eq!(size_of::<MxcfbRect>(), 16);
        assert_eq!(size_of::<MxcfbAltBufferData>(), 28);
        assert_eq!(size_of::<MxcfbUpdateData>(), 72);
        assert_eq!(size_of::<MxcfbUpdateMarkerData>(), 8);
        assert_eq!(size_of::<RawInputEvent32>(), 16);
    }

    #[test]
    fn ioctl_numbers_match_linux_encodings() {
        const IOC_WRITE: u32 = 1 << 30;
        const IOC_READ: u32 = 2 << 30;
        let send_update =
            IOC_WRITE | ((size_of::<MxcfbUpdateData>() as u32) << 16) | (b'F' as u32) << 8 | 0x2E;
        let wait_complete = IOC_READ
            | IOC_WRITE
            | ((size_of::<MxcfbUpdateMarkerData>() as u32) << 16)
            | (b'F' as u32) << 8
            | 0x2F;
        assert_eq!(MXCFB_SEND_UPDATE, send_update);
        assert_eq!(MXCFB_WAIT_FOR_UPDATE_COMPLETE, wait_complete);
    }

    #[test]
    fn volume_keys_and_partial_waveforms_map_cleanly() {
        let up = RawInputEvent32 {
            tv_sec: 0,
            tv_usec: 0,
            kind: EV_KEY,
            code: KEY_VOLUMEUP,
            value: 1,
        };
        let down = RawInputEvent32 {
            code: KEY_VOLUMEDOWN,
            ..up
        };
        assert_eq!(
            parse_raw_event(up),
            Some(InputEvent::PagePress {
                button: PagePressButton::Left,
                kind: PressKind::Short
            })
        );
        assert_eq!(
            parse_raw_event(down),
            Some(InputEvent::PagePress {
                button: PagePressButton::Right,
                kind: PressKind::Short
            })
        );
        assert_eq!(
            waveform_for_mode_with(RefreshMode::Partial, crate::storage::PartialWaveform::Reagl),
            (WAVEFORM_MODE_GC16, UPDATE_MODE_PARTIAL)
        );
        assert_eq!(
            waveform_for_mode_with(RefreshMode::Partial, crate::storage::PartialWaveform::Gl16),
            (WAVEFORM_MODE_AUTO, UPDATE_MODE_PARTIAL)
        );
        assert_eq!(
            waveform_for_mode_with(RefreshMode::Partial, crate::storage::PartialWaveform::Du),
            (WAVEFORM_MODE_DU, UPDATE_MODE_PARTIAL)
        );
        assert_eq!(
            waveform_for_mode_with(RefreshMode::Full, crate::storage::PartialWaveform::Du),
            (WAVEFORM_MODE_GC16, UPDATE_MODE_FULL)
        );
        assert_eq!(
            waveform_for_mode_with(RefreshMode::Fast, crate::storage::PartialWaveform::Reagl),
            (WAVEFORM_MODE_GC16, UPDATE_MODE_PARTIAL)
        );

        let region = MxcfbRect {
            top: 0,
            left: 0,
            width: 1072,
            height: 1448,
        };
        let reagl = build_mxcfb_update_data(region, WAVEFORM_MODE_REAGL, UPDATE_MODE_FULL, 7);
        assert_eq!(reagl.hist_bw_waveform_mode, WAVEFORM_MODE_REAGL);
        assert_eq!(reagl.hist_gray_waveform_mode, WAVEFORM_MODE_REAGL);
        assert_eq!(reagl.temp, TEMP_USE_AUTO);
        assert_eq!(reagl.flags, 0);

        let gc16 = build_mxcfb_update_data(region, WAVEFORM_MODE_GC16, UPDATE_MODE_FULL, 8);
        assert_eq!(gc16.hist_bw_waveform_mode, WAVEFORM_MODE_DU);
        assert_eq!(gc16.hist_gray_waveform_mode, WAVEFORM_MODE_GC16);
        assert_eq!(gc16.temp, TEMP_USE_AUTO);

        let gl16 = build_mxcfb_update_data(region, WAVEFORM_MODE_GL16, UPDATE_MODE_PARTIAL, 9);
        assert_eq!(gl16.hist_bw_waveform_mode, WAVEFORM_MODE_DU);
        assert_eq!(gl16.hist_gray_waveform_mode, WAVEFORM_MODE_GC16_FAST);
        assert_ne!(gl16.hist_bw_waveform_mode, 0);
        assert_ne!(gl16.hist_gray_waveform_mode, 0);

        let du = build_mxcfb_update_data(region, WAVEFORM_MODE_DU, UPDATE_MODE_PARTIAL, 10);
        assert_eq!(du.hist_bw_waveform_mode, WAVEFORM_MODE_DU);
        assert_eq!(du.hist_gray_waveform_mode, WAVEFORM_MODE_GC16_FAST);
        assert_eq!(du.temp, TEMP_USE_AUTO);
        assert_eq!(du.flags, EPDC_FLAG_FORCE_MONOCHROME);

        let auto = build_mxcfb_update_data(region, WAVEFORM_MODE_AUTO, UPDATE_MODE_PARTIAL, 13);
        assert_eq!(auto.hist_bw_waveform_mode, WAVEFORM_MODE_DU);
        assert_eq!(auto.hist_gray_waveform_mode, WAVEFORM_MODE_GC16);
        assert_eq!(auto.temp, TEMP_USE_AUTO);
        assert_eq!(auto.flags, 0);

        let a2 = build_mxcfb_update_data(region, WAVEFORM_MODE_A2, UPDATE_MODE_PARTIAL, 11);
        assert_eq!(a2.flags, EPDC_FLAG_FORCE_MONOCHROME);

        let reagld = build_mxcfb_update_data(region, WAVEFORM_MODE_REAGLD, UPDATE_MODE_FULL, 12);
        assert_eq!(reagld.flags, EPDC_FLAG_USE_REAGLD);
    }

    #[test]
    fn parse_power_and_lid_events_distinguishes_key_and_switch() {
        let power_down = RawInputEvent32 {
            tv_sec: 0,
            tv_usec: 0,
            kind: EV_KEY,
            code: KEY_POWER,
            value: 1,
        };
        let power_up = RawInputEvent32 {
            value: 0,
            ..power_down
        };
        let sleep_down = RawInputEvent32 {
            code: KEY_SLEEP,
            ..power_down
        };
        let lid_close = RawInputEvent32 {
            kind: EV_SW,
            code: SW_LID,
            value: 1,
            ..power_down
        };
        let lid_open = RawInputEvent32 {
            value: 0,
            ..lid_close
        };
        assert_eq!(
            parse_power_or_lid_event(power_down),
            Some(InputEvent::PowerToggle)
        );
        assert_eq!(parse_power_or_lid_event(power_up), None);
        assert_eq!(
            parse_power_or_lid_event(sleep_down),
            Some(InputEvent::PowerToggle)
        );
        assert_eq!(
            parse_power_or_lid_event(lid_close),
            Some(InputEvent::LidClosed)
        );
        assert_eq!(
            parse_power_or_lid_event(lid_open),
            Some(InputEvent::LidOpened)
        );
    }

    #[test]
    fn parse_fsr_keypad_ignores_repeats_and_releases() {
        let press_down = RawInputEvent32 {
            tv_sec: 0,
            tv_usec: 0,
            kind: EV_KEY,
            code: KEY_PAGEDOWN,
            value: 1,
        };
        let repeat = RawInputEvent32 {
            value: 2,
            ..press_down
        };
        let release = RawInputEvent32 {
            value: 0,
            ..press_down
        };
        assert_eq!(
            parse_raw_event(press_down),
            Some(InputEvent::PagePress {
                button: PagePressButton::Right,
                kind: PressKind::Short,
            })
        );
        assert_eq!(parse_raw_event(repeat), None);
        assert_eq!(parse_raw_event(release), None);
    }

    #[test]
    fn gesture_recognizer_distinguishes_short_long_and_double() {
        let mut g = GestureRecognizer::default();
        let down = RawInputEvent32 {
            tv_sec: 0,
            tv_usec: 0,
            kind: EV_KEY,
            code: KEY_PAGEDOWN,
            value: 1,
        };
        let up = RawInputEvent32 { value: 0, ..down };

        // Short tap flushed after timeout
        assert_eq!(g.push(down, 0), None);
        assert_eq!(g.push(up, 80), None);
        assert_eq!(g.flush(200), None);
        assert_eq!(
            g.flush(500),
            Some(InputEvent::PagePress {
                button: PagePressButton::Right,
                kind: PressKind::Short,
            })
        );

        // Long press fires immediately on release
        assert_eq!(g.push(down, 1000), None);
        assert_eq!(
            g.push(up, 1600),
            Some(InputEvent::PagePress {
                button: PagePressButton::Right,
                kind: PressKind::Long,
            })
        );

        // Double tap within 320 ms
        assert_eq!(g.push(down, 2000), None);
        assert_eq!(g.push(up, 2060), None);
        assert_eq!(g.push(down, 2200), None);
        assert_eq!(
            g.push(up, 2260),
            Some(InputEvent::PagePress {
                button: PagePressButton::Right,
                kind: PressKind::Double,
            })
        );
    }

    fn raw_ev(kind: u16, code: u16, value: i32) -> RawInputEvent32 {
        RawInputEvent32 {
            tv_sec: 0,
            tv_usec: 0,
            kind,
            code,
            value,
        }
    }

    #[test]
    fn touch_abs_info_and_ioctls_match_linux_encodings() {
        const IOC_READ: u32 = 2 << 30;
        assert_eq!(size_of::<InputAbsInfo>(), 24);
        assert_eq!(
            EVIOCGNAME_64,
            IOC_READ | (64 << 16) | ((b'E' as u32) << 8) | 0x06
        );
        assert_eq!(
            EVIOCGBIT_ABS,
            IOC_READ | (8 << 16) | ((b'E' as u32) << 8) | (0x20 + EV_ABS as u32)
        );
        assert_eq!(
            EVIOCGABS_X,
            IOC_READ | ((size_of::<InputAbsInfo>() as u32) << 16) | ((b'E' as u32) << 8) | 0x40
        );
        assert_eq!(
            EVIOCGABS_Y,
            IOC_READ | ((size_of::<InputAbsInfo>() as u32) << 16) | ((b'E' as u32) << 8) | 0x41
        );
        assert_eq!(
            EVIOCGABS_MT_X,
            IOC_READ
                | ((size_of::<InputAbsInfo>() as u32) << 16)
                | ((b'E' as u32) << 8)
                | (0x40 + ABS_MT_POSITION_X as u32)
        );
        assert_eq!(
            EVIOCGABS_MT_Y,
            IOC_READ
                | ((size_of::<InputAbsInfo>() as u32) << 16)
                | ((b'E' as u32) << 8)
                | (0x40 + ABS_MT_POSITION_Y as u32)
        );
    }

    #[test]
    fn touch_axis_range_scales_to_screen_dimensions() {
        let xr = TouchAxisRange { min: 0, max: 4095 };
        let yr = TouchAxisRange { min: 0, max: 4095 };
        assert_eq!(xr.scale_to(0, SCREEN_WIDTH), 0);
        assert_eq!(xr.scale_to(4095, SCREEN_WIDTH), SCREEN_WIDTH - 1);
        assert_eq!(xr.scale_to(5000, SCREEN_WIDTH), SCREEN_WIDTH - 1);
        assert_eq!(xr.scale_to(-10, SCREEN_WIDTH), 0);
        assert_eq!(yr.scale_to(4095, SCREEN_HEIGHT), SCREEN_HEIGHT - 1);
    }

    #[test]
    fn touch_recognizer_handles_mt_tap_swipes_slot_and_fallback() {
        let mut tr = TouchRecognizer::default();

        // MT Type B tap
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, 1)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_X, 500)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_Y, 600)), None);
        assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);

        // Secondary finger on slot 1 should be ignored
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_SLOT, 1)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, 2)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_X, 100)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_Y, 100)), None);
        assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);

        // Back to slot 0 and lift -> Tap at (500, 600)
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_SLOT, 0)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, -1)), None);
        assert_eq!(
            tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)),
            Some(InputEvent::Tap { x: 500, y: 600 })
        );

        // Four swipe directions
        for (sx, sy, ex, ey, expected) in [
            (700, 600, 400, 620, SwipeDir::Left),
            (300, 600, 600, 590, SwipeDir::Right),
            (500, 900, 510, 600, SwipeDir::Up),
            (500, 400, 490, 750, SwipeDir::Down),
        ] {
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, 10)), None);
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_X, sx)), None);
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_Y, sy)), None);
            assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_X, ex)), None);
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_Y, ey)), None);
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, -1)), None);
            assert_eq!(
                tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)),
                Some(InputEvent::Swipe(expected))
            );
        }

        // Single-touch BTN_TOUCH + ABS_X/Y fallback
        assert_eq!(tr.push(raw_ev(EV_KEY, BTN_TOUCH, 1)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_X, 200)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_Y, 300)), None);
        assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);
        assert_eq!(tr.push(raw_ev(EV_KEY, BTN_TOUCH, 0)), None);
        assert_eq!(
            tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)),
            Some(InputEvent::Tap { x: 200, y: 300 })
        );
    }

    #[test]
    fn touch_recognizer_applies_swap_and_flip_calibration() {
        let mut tr = TouchRecognizer::default().with_calibration(true, true, false);
        assert_eq!(tr.push(raw_ev(EV_KEY, BTN_TOUCH, 1)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_X, 100)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_Y, 0)), None);
        assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);
        assert_eq!(tr.push(raw_ev(EV_KEY, BTN_TOUCH, 0)), None);
        // swap_xy: x <- y_range.scale_to(0, 1072) = 0, y <- x_range.scale_to(100, 1448) = 135;
        // flip_x: x <- SCREEN_WIDTH - 1 - 0 = 1071
        assert_eq!(
            tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)),
            Some(InputEvent::Tap {
                x: SCREEN_WIDTH - 1,
                y: 135,
            })
        );
    }

    #[test]
    fn touch_recognizer_emits_left_edge_vertical_swipes() {
        let mut tr = TouchRecognizer::default();
        for (ey, expected_up) in [(500, true), (1100, false)] {
            assert_eq!(tr.push(raw_ev(EV_KEY, BTN_TOUCH, 1)), None);
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_X, 40)), None);
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_Y, 800)), None);
            assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_X, 45)), None);
            assert_eq!(tr.push(raw_ev(EV_ABS, ABS_Y, ey)), None);
            assert_eq!(tr.push(raw_ev(EV_KEY, BTN_TOUCH, 0)), None);
            assert_eq!(
                tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)),
                Some(InputEvent::EdgeSwipe {
                    left_edge: true,
                    up: expected_up,
                })
            );
        }
    }

    #[test]
    fn touch_recognizer_clears_stale_pending_flags_across_split_syn_packets() {
        let mut tr = TouchRecognizer::default();
        // Normal press and lift via MT tracking id.
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, 5)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_X, 500)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_Y, 700)), None);
        assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, -1)), None);
        assert_eq!(
            tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)),
            Some(InputEvent::Tap { x: 500, y: 700 })
        );

        // Trailing BTN_TOUCH=0 in its own SYN_REPORT packet must be ignored and cleared.
        assert_eq!(tr.push(raw_ev(EV_KEY, BTN_TOUCH, 0)), None);
        assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);

        // Next touch-down must start cleanly instead of emitting a phantom tap.
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, 6)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_X, 200)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_Y, 300)), None);
        assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, -1)), None);
        assert_eq!(
            tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)),
            Some(InputEvent::Tap { x: 200, y: 300 })
        );
    }

    #[test]
    fn touch_recognizer_emits_drag_with_coordinates_when_enabled() {
        let mut tr = TouchRecognizer::default().with_drag_events(true);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, 1)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_X, 240)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_Y, 1110)), None);
        assert_eq!(tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_X, 540)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_POSITION_Y, 1114)), None);
        assert_eq!(tr.push(raw_ev(EV_ABS, ABS_MT_TRACKING_ID, -1)), None);
        assert_eq!(
            tr.push(raw_ev(EV_SYN, SYN_REPORT, 0)),
            Some(InputEvent::Drag {
                start_x: 240,
                start_y: 1110,
                end_x: 540,
                end_y: 1114,
            })
        );
    }
}
