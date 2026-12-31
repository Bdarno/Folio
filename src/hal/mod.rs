//! Platform-independent hardware abstraction layer for Folio.

use std::io;

use crate::canvas::GrayCanvas;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum RefreshMode {
    /// Full waveform refresh to clear ghosting.
    Full,
    /// Flashless partial refresh for regular page turns.
    Partial,
    /// Fast monochrome/low-latency refresh for menus and feedback.
    Fast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum PagePressButton {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum PressKind {
    Short,
    Long,
    Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum SwipeDir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum InputEvent {
    PagePress {
        button: PagePressButton,
        kind: PressKind,
    },
    Tap {
        x: usize,
        y: usize,
    },
    Swipe(SwipeDir),
    Drag {
        start_x: usize,
        start_y: usize,
        end_x: usize,
        end_y: usize,
    },
    EdgeSwipe {
        left_edge: bool,
        up: bool,
    },
    PowerToggle,
    LidClosed,
    LidOpened,
    SystemSuspend,
    SystemResume,
    Quit,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeviceStatus {
    pub battery_pct: Option<u8>,
    pub charging: bool,
    pub frontlight_pct: Option<u8>,
    pub auto_frontlight: Option<bool>,
    pub wifi_enabled: Option<bool>,
}

pub trait Display {
    fn flush(&mut self, canvas: &GrayCanvas, mode: RefreshMode) -> io::Result<()>;
}

pub trait Haptic {
    fn pulse(&mut self, duration_ms: u16) -> io::Result<()>;
}

#[allow(dead_code)]
pub trait HardwareControls {
    fn status(&self) -> DeviceStatus;
    fn sync_status(&mut self) -> DeviceStatus {
        self.status()
    }
    fn set_frontlight(&mut self, pct: u8) -> io::Result<()>;
    fn set_auto_frontlight(&mut self, _enabled: bool) -> io::Result<()> {
        Ok(())
    }
    fn set_pagepress_sensitivity(
        &mut self,
        _sens: crate::storage::PagePressSensitivity,
    ) -> io::Result<()> {
        Ok(())
    }
    fn set_pagepress_locked(&mut self, _locked: bool) -> io::Result<()> {
        Ok(())
    }
    fn request_system_suspend(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn reboot_device(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn set_prevent_screensaver(&mut self, _prevent: bool) -> io::Result<()> {
        Ok(())
    }
    fn reset_idle_timer(&mut self) {}
}

pub mod mxcfb;

#[cfg(feature = "sim")]
pub mod sim;

#[cfg(feature = "window")]
pub mod window;

pub mod kindle;
