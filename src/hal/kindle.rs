//! Kindle Voyage hardware backend (`/dev/fb0` + `mxcfb` ioctl + `fsr_keypad`).

use std::io;
use std::path::{Path, PathBuf};

use crate::canvas::GrayCanvas;
use crate::hal::{DeviceStatus, Display, Haptic, HardwareControls, RefreshMode};

#[allow(dead_code)]
pub const DEFAULT_FB_PATH: &str = "/dev/fb0";
const VOYAGE_FRONTLIGHT_MAX: u8 = 24;
#[allow(dead_code)]
pub const DRV2667_HAPTICS_DIR: &str = "/sys/devices/system/drv26xx_haptics/drv26xx_haptics0";
/// 187.5 Hz, 200/255 amplitude, 3 cycles (~16 ms), repeat=1 (never 0!), trailing '|' required.
#[allow(dead_code)]
pub const DRV2667_CLICK_PROGRAM_FADE: &str = "1|1|1|18|c8|3|0|";
/// 187.5 Hz, 120/255 amplitude, 2 cycles (~10 ms), repeat=1 (never 0!), trailing '|' required.
#[allow(dead_code)]
pub const DRV2667_SOFT_PROGRAM_FADE: &str = "1|1|1|18|78|2|0|";

/// Return the validated DRV2667 `program_fade` waveform string for a haptic strength level.
#[allow(dead_code)]
pub fn program_fade_for_strength(strength: crate::storage::HapticStrength) -> Option<&'static str> {
    match strength {
        crate::storage::HapticStrength::Off => None,
        crate::storage::HapticStrength::Soft => Some(DRV2667_SOFT_PROGRAM_FADE),
        crate::storage::HapticStrength::Crisp => Some(DRV2667_CLICK_PROGRAM_FADE),
    }
}

/// Validate a TI DRV2667 `program_fade` sysfs string before writing it to the kernel driver.
///
/// Guards against two real-hardware bugs discovered on Kindle Voyage 5.13.6:
/// 1. Field 1 (`repeat_count`) must be `>= 1` (`0` loops indefinitely per DRV2667 SLOS751E §7.5.3.2).
/// 2. The string must end with `'|'` to avoid uninitialized `offset` OOB in `program_fade_store()`.
#[allow(dead_code)]
pub fn validate_drv2667_program_fade(spec: &str) -> bool {
    if !spec.ends_with('|') {
        return false;
    }
    let fields: Vec<&str> = spec.trim_end_matches('|').split('|').collect();
    if fields.len() < 7 {
        return false;
    }
    let mut parsed = Vec::with_capacity(fields.len());
    for f in fields {
        if f.is_empty() {
            return false;
        }
        let Ok(v) = u32::from_str_radix(f, 16) else {
            return false;
        };
        parsed.push(v);
    }
    parsed[1] >= 1
}

/// Treat negative `ioctl` return values as errors and `>= 0` as success.
///
/// On Kindle Voyage (`3.0.35-lab126`), `MXCFB_WAIT_FOR_UPDATE_COMPLETE` returns remaining
/// jiffies (`> 0`) on success rather than strictly `0`, so checking `ret == 0` misreads
/// successful refreshes as errors and reads stale `errno` (e.g. `ENOENT`).
#[allow(dead_code)]
pub fn mxcfb_ioctl_succeeded(ret: i32) -> bool {
    ret >= 0
}

#[allow(dead_code)]
pub fn frontlight_pct_to_raw(pct: u8) -> u8 {
    ((pct.min(100) as f32 * VOYAGE_FRONTLIGHT_MAX as f32) / 100.0).round() as u8
}

#[allow(dead_code)]
pub fn frontlight_raw_to_pct(raw: u8) -> u8 {
    ((raw.min(VOYAGE_FRONTLIGHT_MAX) as f32 * 100.0) / VOYAGE_FRONTLIGHT_MAX as f32).round() as u8
}

/// Scale a `0..=100` frontlight percentage to a raw sysfs brightness value (`0..=max_brightness`).
#[allow(dead_code)]
pub fn scale_frontlight_sysfs(pct: u8, max_brightness: u32) -> u32 {
    if max_brightness == 0 {
        return 0;
    }
    ((pct.min(100) as f64 * max_brightness as f64) / 100.0).round() as u32
}

/// Parse a line emitted by `lipc-wait-event -m com.lab126.powerd goingToScreenSaver,outOfScreenSaver`.
#[allow(dead_code)]
pub fn parse_powerd_event_line(line: &str) -> Option<crate::hal::InputEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("goingToScreenSaver") {
        Some(crate::hal::InputEvent::SystemSuspend)
    } else if trimmed.contains("outOfScreenSaver") {
        Some(crate::hal::InputEvent::SystemResume)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn lipc_get_prop(target: &str, prop: &str) -> Option<String> {
    let output = std::process::Command::new("lipc-get-prop")
        .args([target, prop])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(target_os = "linux")]
fn lipc_set_int_prop(target: &str, prop: &str, value: i32) -> io::Result<()> {
    let status = std::process::Command::new("lipc-set-prop")
        .args(["-i", target, prop, &value.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "lipc-set-prop {target} {prop} {value} failed: {status}"
        )))
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
fn lipc_get_prop(_target: &str, _prop: &str) -> Option<String> {
    None
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
fn lipc_set_int_prop(_target: &str, _prop: &str, _value: i32) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "LIPC is only available on Kindle Linux",
    ))
}

/// Tracks partial page turns and promotes every N-th turn to a ghost-clearing full refresh.
#[allow(dead_code)]
pub struct PageTurnPolicy {
    full_refresh_every: usize,
    partial_count: usize,
}

#[allow(dead_code)]
impl PageTurnPolicy {
    pub fn new(full_refresh_every: usize) -> Self {
        Self {
            full_refresh_every,
            partial_count: 0,
        }
    }

    pub fn next_mode(&mut self) -> RefreshMode {
        if self.full_refresh_every == 0 {
            return RefreshMode::Partial;
        }
        self.partial_count += 1;
        if self.partial_count >= self.full_refresh_every {
            self.partial_count = 0;
            RefreshMode::Full
        } else {
            RefreshMode::Partial
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::os::unix::io::AsRawFd;
    use std::ptr;

    use crate::hal::mxcfb::{
        FBIOGET_FSCREENINFO, FBIOGET_VSCREENINFO, GRAYSCALE_8BIT_INVERTED, MXCFB_SEND_UPDATE,
        MXCFB_WAIT_FOR_UPDATE_COMPLETE, MxcfbRect, MxcfbUpdateMarkerData, RawInputEvent32,
        UPDATE_MODE_FULL, build_mxcfb_update_data, waveform_for_mode_with,
    };

    #[repr(C)]
    #[derive(Default)]
    struct FbBitfield {
        offset: u32,
        length: u32,
        msb_right: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct FbVarScreeninfo {
        xres: u32,
        yres: u32,
        xres_virtual: u32,
        yres_virtual: u32,
        xoffset: u32,
        yoffset: u32,
        bits_per_pixel: u32,
        grayscale: u32,
        red: FbBitfield,
        green: FbBitfield,
        blue: FbBitfield,
        transp: FbBitfield,
        nonstd: u32,
        activate: u32,
        height: u32,
        width: u32,
        accel_flags: u32,
        pixclock: u32,
        left_margin: u32,
        right_margin: u32,
        upper_margin: u32,
        lower_margin: u32,
        hsync_len: u32,
        vsync_len: u32,
        sync: u32,
        vmode: u32,
        rotate: u32,
        colorspace: u32,
        reserved: [u32; 4],
    }

    #[repr(C)]
    #[derive(Default)]
    struct FbFixScreeninfo {
        id: [u8; 16],
        smem_start: libc::c_ulong,
        smem_len: u32,
        fb_type: u32,
        type_aux: u32,
        visual: u32,
        xpanstep: u16,
        ypanstep: u16,
        ywrapstep: u16,
        line_length: u32,
        mmio_start: libc::c_ulong,
        mmio_len: u32,
        accel: u32,
        capabilities: u16,
        reserved: [u16; 2],
    }

    pub struct KindleDisplay {
        fb_path: PathBuf,
        file: File,
        mmap_ptr: *mut u8,
        mmap_len: usize,
        xres: usize,
        yres: usize,
        line_length: usize,
        base_offset: usize,
        bpp: u32,
        inverted: bool,
        marker: u32,
        pending_marker: Option<u32>,
        partial_waveform: crate::storage::PartialWaveform,
        last_frame: Option<Vec<u8>>,
        pending_fast_rect: Option<crate::canvas::DirtyRect>,
    }

    impl KindleDisplay {
        pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
            let fb_path = path.into();
            let file = OpenOptions::new().read(true).write(true).open(&fb_path)?;
            let fd = file.as_raw_fd();

            let mut vinfo = FbVarScreeninfo::default();
            let ret_v = unsafe { libc::ioctl(fd, FBIOGET_VSCREENINFO as _, &mut vinfo) };
            if !mxcfb_ioctl_succeeded(ret_v) {
                return Err(io::Error::other(format!(
                    "FBIOGET_VSCREENINFO failed: {}",
                    io::Error::last_os_error()
                )));
            }

            let mut finfo = FbFixScreeninfo::default();
            let ret_f = unsafe { libc::ioctl(fd, FBIOGET_FSCREENINFO as _, &mut finfo) };
            if !mxcfb_ioctl_succeeded(ret_f) {
                return Err(io::Error::other(format!(
                    "FBIOGET_FSCREENINFO failed: {}",
                    io::Error::last_os_error()
                )));
            }

            let base_offset = (vinfo.yoffset as usize)
                .saturating_mul(finfo.line_length as usize)
                .saturating_add(vinfo.xoffset as usize);
            println!(
                "[kindle/display] opened {} ({}x{}, {}bpp, line_length={}, xoffset={}, yoffset={}, inverted={})",
                fb_path.display(),
                vinfo.xres,
                vinfo.yres,
                vinfo.bits_per_pixel,
                finfo.line_length,
                vinfo.xoffset,
                vinfo.yoffset,
                vinfo.grayscale == GRAYSCALE_8BIT_INVERTED,
            );

            let mmap_len = finfo.smem_len as usize;
            if mmap_len == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "framebuffer reports zero smem_len",
                ));
            }

            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    mmap_len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }

            Ok(Self {
                fb_path,
                file,
                mmap_ptr: ptr as *mut u8,
                mmap_len,
                xres: vinfo.xres as usize,
                yres: vinfo.yres as usize,
                line_length: finfo.line_length as usize,
                base_offset,
                bpp: vinfo.bits_per_pixel,
                inverted: vinfo.grayscale == GRAYSCALE_8BIT_INVERTED,
                marker: 1,
                pending_marker: None,
                partial_waveform: crate::storage::PartialWaveform::default(),
                last_frame: None,
                pending_fast_rect: None,
            })
        }

        pub fn set_partial_waveform(&mut self, wf: crate::storage::PartialWaveform) {
            self.partial_waveform = wf;
        }

        #[allow(dead_code)]
        pub fn fb_path(&self) -> &Path {
            &self.fb_path
        }

        fn wait_for_marker(fd: libc::c_int, marker: u32) -> io::Result<()> {
            let mut wait = MxcfbUpdateMarkerData {
                update_marker: marker,
                collision_test: 0,
            };
            loop {
                let ret =
                    unsafe { libc::ioctl(fd, MXCFB_WAIT_FOR_UPDATE_COMPLETE as _, &mut wait) };
                if mxcfb_ioctl_succeeded(ret) {
                    return Ok(());
                }
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted {
                    return Err(io::Error::other(format!(
                        "MXCFB_WAIT_FOR_UPDATE_COMPLETE failed: {err}"
                    )));
                }
            }
        }

        fn send_update(&mut self, region: MxcfbRect, mode: RefreshMode) -> io::Result<()> {
            let fd = self.file.as_raw_fd();
            if let Some(prev) = self.pending_marker.take() {
                let _ = Self::wait_for_marker(fd, prev);
            }

            let (waveform_mode, update_mode) = waveform_for_mode_with(mode, self.partial_waveform);
            let marker = self.marker;
            self.marker = self.marker.wrapping_add(1).max(1);

            let mut data = build_mxcfb_update_data(region, waveform_mode, update_mode, marker);

            loop {
                let ret = unsafe { libc::ioctl(fd, MXCFB_SEND_UPDATE as _, &mut data) };
                if mxcfb_ioctl_succeeded(ret) {
                    break;
                }
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted {
                    return Err(io::Error::other(format!("MXCFB_SEND_UPDATE failed: {err}")));
                }
            }

            if update_mode == UPDATE_MODE_FULL {
                if let Err(err) = Self::wait_for_marker(fd, marker) {
                    println!("[kindle/display] wait_for_marker warning: {err}");
                }
            } else {
                self.pending_marker = Some(marker);
            }
            Ok(())
        }
    }

    impl Drop for KindleDisplay {
        fn drop(&mut self) {
            if !self.mmap_ptr.is_null() && self.mmap_len > 0 {
                unsafe {
                    libc::munmap(self.mmap_ptr as *mut libc::c_void, self.mmap_len);
                }
            }
        }
    }

    impl Display for KindleDisplay {
        fn flush(&mut self, canvas: &GrayCanvas, mode: RefreshMode) -> io::Result<()> {
            if self.bpp != 8 {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("expected 8bpp Kindle framebuffer, got {}bpp", self.bpp),
                ));
            }
            let copy_w = canvas.width().min(self.xres);
            let copy_h = canvas.height().min(self.yres);
            let src = canvas.as_slice();
            let cropped: Vec<u8>;
            let curr: &[u8] = if canvas.width() == copy_w {
                &src[..copy_w * copy_h]
            } else {
                let mut tmp = Vec::with_capacity(copy_w * copy_h);
                for y in 0..copy_h {
                    let row_start = y * canvas.width();
                    tmp.extend_from_slice(&src[row_start..row_start + copy_w]);
                }
                cropped = tmp;
                &cropped
            };

            let full_rect = crate::canvas::DirtyRect {
                left: 0,
                top: 0,
                width: copy_w,
                height: copy_h,
            };
            let rect = if mode == RefreshMode::Full || self.last_frame.is_none() {
                self.pending_fast_rect = None;
                full_rect
            } else {
                let diff = self
                    .last_frame
                    .as_deref()
                    .and_then(|prev| crate::canvas::compute_dirty_rect(prev, curr, copy_w, copy_h));
                match mode {
                    RefreshMode::Partial => match (diff, self.pending_fast_rect.take()) {
                        (Some(a), Some(b)) => a.union(b),
                        (Some(a), None) | (None, Some(a)) => a,
                        (None, None) => return Ok(()),
                    },
                    RefreshMode::Fast => {
                        let Some(dirty) = diff else {
                            return Ok(());
                        };
                        self.pending_fast_rect = Some(match self.pending_fast_rect {
                            Some(p) => p.union(dirty),
                            None => dirty,
                        });
                        dirty
                    }
                    RefreshMode::Full => {
                        self.pending_fast_rect = None;
                        full_rect
                    }
                }
            };

            let dst = unsafe { std::slice::from_raw_parts_mut(self.mmap_ptr, self.mmap_len) };
            for y in rect.top..rect.top + rect.height {
                let src_row = y * copy_w;
                let dst_row = self.base_offset + y * self.line_length;
                if dst_row + rect.left + rect.width > dst.len() {
                    break;
                }
                if self.inverted {
                    for x in rect.left..rect.left + rect.width {
                        dst[dst_row + x] = 255 - curr[src_row + x];
                    }
                } else {
                    dst[dst_row + rect.left..dst_row + rect.left + rect.width].copy_from_slice(
                        &curr[src_row + rect.left..src_row + rect.left + rect.width],
                    );
                }
            }

            if let Some(prev) = self.last_frame.as_mut()
                && prev.len() == curr.len()
            {
                for y in rect.top..rect.top + rect.height {
                    let row_start = y * copy_w + rect.left;
                    let row_end = row_start + rect.width;
                    prev[row_start..row_end].copy_from_slice(&curr[row_start..row_end]);
                }
            } else {
                self.last_frame = Some(curr.to_vec());
            }

            let region = MxcfbRect {
                top: rect.top as u32,
                left: rect.left as u32,
                width: rect.width as u32,
                height: rect.height as u32,
            };
            self.send_update(region, mode)
        }
    }

    /// Scan `/dev/input/event0..15` for the Kindle Voyage `fsr_keypad` PagePress device.
    #[allow(dead_code)]
    pub fn discover_fsr_keypad() -> Option<PathBuf> {
        use crate::hal::mxcfb::EVIOCGNAME_64;
        for idx in 0..16 {
            let path = PathBuf::from(format!("/dev/input/event{idx}"));
            let Ok(file) = File::open(&path) else {
                continue;
            };
            let mut name_buf = [0u8; 64];
            let ret =
                unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGNAME_64 as _, name_buf.as_mut_ptr()) };
            if ret > 0 {
                let end = name_buf
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(name_buf.len());
                if let Ok(name) = std::str::from_utf8(&name_buf[..end])
                    && name.contains("fsr_keypad")
                {
                    return Some(path);
                }
            }
        }
        None
    }

    fn bit_is_set(mask: &[u8], code: u16) -> bool {
        let byte_idx = (code / 8) as usize;
        let bit_idx = code % 8;
        byte_idx < mask.len() && (mask[byte_idx] & (1 << bit_idx)) != 0
    }

    fn abs_bit_is_set(mask: &[u8; 8], code: u16) -> bool {
        bit_is_set(mask, code)
    }

    /// Scan `/dev/input/event0..15` for physical power button (`KEY_POWER`/`KEY_SLEEP`) and
    /// magnetic Hall lid sensor (`SW_LID`) devices.
    #[allow(dead_code)]
    pub fn discover_power_and_lid_devices(excluded: &[PathBuf]) -> Vec<PathBuf> {
        use crate::hal::mxcfb::{
            EVIOCGBIT_KEY_32, EVIOCGBIT_SW_8, EVIOCGNAME_64, KEY_POWER, KEY_SLEEP, SW_LID,
        };
        let mut found = Vec::new();
        for idx in 0..16 {
            let path = PathBuf::from(format!("/dev/input/event{idx}"));
            if excluded.contains(&path) {
                continue;
            }
            let Ok(file) = File::open(&path) else {
                continue;
            };
            let fd = file.as_raw_fd();
            let mut matched = false;
            let mut name_buf = [0u8; 64];
            let name_ret = unsafe { libc::ioctl(fd, EVIOCGNAME_64 as _, name_buf.as_mut_ptr()) };
            if name_ret > 0 {
                let end = name_buf
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(name_buf.len());
                if let Ok(name) = std::str::from_utf8(&name_buf[..end]) {
                    let lower = name.to_ascii_lowercase();
                    if lower.contains("gpio-keys")
                        || lower.contains("onkey")
                        || lower.contains("power")
                        || lower.contains("hall")
                        || lower.contains("lid")
                    {
                        matched = true;
                    }
                }
            }
            if !matched {
                let mut key_bits = [0u8; 32];
                let kr = unsafe { libc::ioctl(fd, EVIOCGBIT_KEY_32 as _, key_bits.as_mut_ptr()) };
                if kr >= 0 && (bit_is_set(&key_bits, KEY_POWER) || bit_is_set(&key_bits, KEY_SLEEP))
                {
                    matched = true;
                }
            }
            if !matched {
                let mut sw_bits = [0u8; 8];
                let sr = unsafe { libc::ioctl(fd, EVIOCGBIT_SW_8 as _, sw_bits.as_mut_ptr()) };
                if sr >= 0 && bit_is_set(&sw_bits, SW_LID) {
                    matched = true;
                }
            }
            if matched {
                found.push(path);
            }
        }
        found
    }

    fn query_abs_range(
        fd: libc::c_int,
        ioctl_req: u32,
        fallback_max: i32,
    ) -> crate::hal::mxcfb::TouchAxisRange {
        use crate::hal::mxcfb::{InputAbsInfo, TouchAxisRange};
        let mut info = InputAbsInfo::default();
        let ret = unsafe { libc::ioctl(fd, ioctl_req as _, &mut info) };
        if ret == 0 && info.maximum > info.minimum {
            TouchAxisRange {
                min: info.minimum,
                max: info.maximum,
            }
        } else {
            TouchAxisRange {
                min: 0,
                max: fallback_max,
            }
        }
    }

    /// Scan `/dev/input/event0..15` for the Kindle capacitive touchscreen (`EV_ABS` MT or single-touch).
    #[allow(dead_code)]
    pub fn discover_touchscreen() -> Option<(
        PathBuf,
        crate::hal::mxcfb::TouchAxisRange,
        crate::hal::mxcfb::TouchAxisRange,
    )> {
        use crate::canvas::{SCREEN_HEIGHT, SCREEN_WIDTH};
        use crate::hal::mxcfb::{
            ABS_MT_POSITION_X, ABS_MT_POSITION_Y, ABS_X, ABS_Y, EVIOCGABS_MT_X, EVIOCGABS_MT_Y,
            EVIOCGABS_X, EVIOCGABS_Y, EVIOCGBIT_ABS, EVIOCGNAME_64,
        };

        for idx in 0..16 {
            let path = PathBuf::from(format!("/dev/input/event{idx}"));
            let Ok(file) = File::open(&path) else {
                continue;
            };
            let fd = file.as_raw_fd();
            let mut name_buf = [0u8; 64];
            let name_ret = unsafe { libc::ioctl(fd, EVIOCGNAME_64 as _, name_buf.as_mut_ptr()) };
            if name_ret > 0 {
                let end = name_buf
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(name_buf.len());
                if let Ok(name) = std::str::from_utf8(&name_buf[..end]) {
                    let lower = name.to_ascii_lowercase();
                    if lower.contains("fsr_keypad")
                        || lower.contains("accel")
                        || lower.contains("gyro")
                        || lower.contains("gpio-keys")
                    {
                        continue;
                    }
                }
            }

            let mut abs_bits = [0u8; 8];
            let bit_ret = unsafe { libc::ioctl(fd, EVIOCGBIT_ABS as _, abs_bits.as_mut_ptr()) };
            if bit_ret < 0 {
                continue;
            }
            let has_mt = abs_bit_is_set(&abs_bits, ABS_MT_POSITION_X)
                && abs_bit_is_set(&abs_bits, ABS_MT_POSITION_Y);
            let has_st = abs_bit_is_set(&abs_bits, ABS_X) && abs_bit_is_set(&abs_bits, ABS_Y);
            if !has_mt && !has_st {
                continue;
            }

            let (xr, yr) = if has_mt {
                (
                    query_abs_range(fd, EVIOCGABS_MT_X, (SCREEN_WIDTH - 1) as i32),
                    query_abs_range(fd, EVIOCGABS_MT_Y, (SCREEN_HEIGHT - 1) as i32),
                )
            } else {
                (
                    query_abs_range(fd, EVIOCGABS_X, (SCREEN_WIDTH - 1) as i32),
                    query_abs_range(fd, EVIOCGABS_Y, (SCREEN_HEIGHT - 1) as i32),
                )
            };
            return Some((path, xr, yr));
        }
        None
    }

    #[allow(dead_code)]
    pub fn read_raw_event(file: &mut File) -> io::Result<RawInputEvent32> {
        use std::io::Read;
        let mut buf = [0u8; std::mem::size_of::<RawInputEvent32>()];
        file.read_exact(&mut buf)?;
        let ev = unsafe { std::ptr::read_unaligned(buf.as_ptr() as *const RawInputEvent32) };
        Ok(ev)
    }

    /// Non-blocking subscriber to `com.lab126.powerd` screensaver/suspend lifecycle events.
    struct PowerdEventStream {
        child: std::process::Child,
        stdout: std::process::ChildStdout,
        buf: String,
        closed: bool,
    }

    impl PowerdEventStream {
        fn spawn() -> Option<Self> {
            use std::process::{Command, Stdio};
            let mut child = Command::new("lipc-wait-event")
                .args([
                    "-m",
                    "com.lab126.powerd",
                    "goingToScreenSaver,outOfScreenSaver",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let stdout = child.stdout.take()?;
            let fd = stdout.as_raw_fd();
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags >= 0 {
                    let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
                }
            }
            println!("[kindle/input] subscribed to powerd goingToScreenSaver/outOfScreenSaver");
            Some(Self {
                child,
                stdout,
                buf: String::new(),
                closed: false,
            })
        }

        fn as_raw_fd(&self) -> libc::c_int {
            self.stdout.as_raw_fd()
        }

        fn next_buffered_event(&mut self) -> Option<crate::hal::InputEvent> {
            while let Some(pos) = self.buf.find('\n') {
                let line: String = self.buf.drain(..=pos).collect();
                if let Some(ev) = parse_powerd_event_line(&line) {
                    return Some(ev);
                }
            }
            None
        }

        fn read_event(&mut self) -> Option<crate::hal::InputEvent> {
            use std::io::Read;
            let mut tmp = [0u8; 256];
            loop {
                match self.stdout.read(&mut tmp) {
                    Ok(0) => {
                        self.closed = true;
                        break;
                    }
                    Ok(n) => {
                        if let Ok(chunk) = std::str::from_utf8(&tmp[..n]) {
                            self.buf.push_str(chunk);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        self.closed = true;
                        break;
                    }
                }
            }
            self.next_buffered_event()
        }
    }

    impl Drop for PowerdEventStream {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// RAII guard that ensures `fsr_keypad` `event_enable` is turned on while Folio runs
    /// and restored to its previous state on exit.
    struct FsrKeypadEnableGuard {
        path: PathBuf,
        prev_value: String,
    }

    impl FsrKeypadEnableGuard {
        fn acquire() -> (Option<PathBuf>, Option<Self>) {
            for candidate in [
                "/sys/devices/system/fsr_keypad/fsr_keypad0/event_enable",
                "/sys/devices/platform/fsr_keypad/event_enable",
                "/sys/bus/platform/devices/fsr_keypad/event_enable",
            ] {
                let path = PathBuf::from(candidate);
                let Ok(raw) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let prev = raw.trim().to_string();
                let guard = if prev == "0" && std::fs::write(&path, "1").is_ok() {
                    println!(
                        "[kindle/input] enabled fsr_keypad event_enable at {}",
                        path.display()
                    );
                    Some(Self {
                        path: path.clone(),
                        prev_value: prev,
                    })
                } else {
                    None
                };
                return (Some(path), guard);
            }
            (None, None)
        }
    }

    impl Drop for FsrKeypadEnableGuard {
        fn drop(&mut self) {
            let _ = std::fs::write(&self.path, &self.prev_value);
        }
    }

    /// Linux `EVIOCGRAB` ioctl (`_IOW('E', 0x90, int)`): take exclusive ownership of an evdev node.
    const EVIOCGRAB: u32 = 0x4004_4590;

    fn set_evdev_grab(file: &File, grab: bool) -> bool {
        let arg: libc::c_int = if grab { 1 } else { 0 };
        let ret = unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGRAB as _, arg) };
        mxcfb_ioctl_succeeded(ret)
    }

    fn drain_evdev(file: &mut File) {
        let fd = file.as_raw_fd();
        for _ in 0..256 {
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ret = unsafe { libc::poll(&mut pfd, 1, 0) };
            if ret <= 0 || (pfd.revents & libc::POLLIN) == 0 {
                break;
            }
            if read_raw_event(file).is_err() {
                break;
            }
        }
    }

    /// Multiplexed evdev input reader covering both Kindle Voyage `fsr_keypad` and touchscreen,
    /// plus `com.lab126.powerd` suspend/resume lifecycle events.
    #[allow(dead_code)]
    pub struct KindleInput {
        keypad: Option<(File, crate::hal::mxcfb::GestureRecognizer)>,
        fsr_enable_path: Option<PathBuf>,
        _keypad_enable_guard: Option<FsrKeypadEnableGuard>,
        touch: Option<(File, crate::hal::mxcfb::TouchRecognizer)>,
        powerd_events: Option<PowerdEventStream>,
        power_devices: Vec<File>,
        suspended: bool,
        epoch: std::time::Instant,
    }

    #[allow(dead_code)]
    impl KindleInput {
        pub fn open_auto() -> io::Result<Self> {
            Self::open_auto_calibrated(false, false, false)
        }

        pub fn open_auto_calibrated(swap_xy: bool, flip_x: bool, flip_y: bool) -> io::Result<Self> {
            use crate::canvas::{SCREEN_HEIGHT, SCREEN_WIDTH};

            let mut excluded = Vec::new();
            let (fsr_enable_path, keypad_enable_guard) = FsrKeypadEnableGuard::acquire();
            let keypad = discover_fsr_keypad().and_then(|path| {
                excluded.push(path.clone());
                match File::open(&path) {
                    Ok(file) => {
                        let grabbed = set_evdev_grab(&file, true);
                        println!(
                            "[kindle/input] attached keypad: {} (grab={grabbed})",
                            path.display()
                        );
                        Some((file, crate::hal::mxcfb::GestureRecognizer::default()))
                    }
                    Err(err) => {
                        println!(
                            "[kindle/input] failed to open keypad {}: {err}",
                            path.display()
                        );
                        None
                    }
                }
            });

            let touch = discover_touchscreen().and_then(|(path, xr, yr)| {
                excluded.push(path.clone());
                match File::open(&path) {
                Ok(file) => {
                    let grabbed = set_evdev_grab(&file, true);
                    println!(
                        "[kindle/input] attached touch: {} (x={}..{}, y={}..{}, swap_xy={swap_xy}, flip_x={flip_x}, flip_y={flip_y}, grab={grabbed})",
                        path.display(),
                        xr.min,
                        xr.max,
                        yr.min,
                        yr.max
                    );
                    Some((
                        file,
                        crate::hal::mxcfb::TouchRecognizer::new(
                            xr,
                            yr,
                            SCREEN_WIDTH,
                            SCREEN_HEIGHT,
                        )
                        .with_calibration(swap_xy, flip_x, flip_y)
                        .with_drag_events(true),
                    ))
                }
                Err(err) => {
                    println!(
                        "[kindle/input] failed to open touch {}: {err}",
                        path.display()
                    );
                    None
                }
            }
            });

            let powerd_events = PowerdEventStream::spawn();
            let power_devices: Vec<File> = if powerd_events.is_none() {
                discover_power_and_lid_devices(&excluded)
                    .into_iter()
                    .filter_map(|path| match File::open(&path) {
                        Ok(f) => {
                            println!("[kindle/input] attached power/lid: {}", path.display());
                            Some(f)
                        }
                        Err(err) => {
                            println!(
                                "[kindle/input] failed to open power/lid {}: {err}",
                                path.display()
                            );
                            None
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            };

            if keypad.is_none()
                && touch.is_none()
                && powerd_events.is_none()
                && power_devices.is_empty()
            {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "No Kindle keypad, touchscreen, or power/lid input device found",
                ));
            }

            Ok(Self {
                keypad,
                fsr_enable_path,
                _keypad_enable_guard: keypad_enable_guard,
                touch,
                powerd_events,
                power_devices,
                suspended: false,
                epoch: std::time::Instant::now(),
            })
        }

        pub fn set_suspended(&mut self, suspended: bool) {
            if self.suspended == suspended {
                return;
            }
            self.suspended = suspended;
            if suspended {
                if let Some(path) = &self.fsr_enable_path {
                    let _ = std::fs::write(path, "0");
                }
                if let Some((_, g)) = self.keypad.as_mut() {
                    g.reset();
                }
                if let Some((_, t)) = self.touch.as_mut() {
                    t.reset();
                }
            } else {
                if let Some((f, t)) = self.touch.as_mut() {
                    drain_evdev(f);
                    t.reset();
                }
                if let Some((f, g)) = self.keypad.as_mut() {
                    drain_evdev(f);
                    g.reset();
                }
                if let Some(path) = &self.fsr_enable_path {
                    let _ = std::fs::write(path, "1");
                }
            }
        }

        pub fn has_pending_gesture(&self) -> bool {
            !self.suspended
                && self
                    .keypad
                    .as_ref()
                    .is_some_and(|(_, g)| g.has_pending_gesture())
        }

        pub fn update_calibration(&mut self, cal: crate::storage::TouchCalibration) {
            if let Some((_, touch)) = self.touch.as_mut() {
                touch.set_calibration(cal.swap_xy, cal.flip_x, cal.flip_y);
            }
        }

        pub fn monotonic_ms(&self) -> u64 {
            self.epoch.elapsed().as_millis() as u64
        }

        pub fn poll_event(
            &mut self,
            timeout_ms: i32,
        ) -> io::Result<Option<crate::hal::InputEvent>> {
            if let Some(ev) = self
                .powerd_events
                .as_mut()
                .and_then(|p| p.next_buffered_event())
            {
                return Ok(Some(ev));
            }
            let mut pfds = Vec::with_capacity(3 + self.power_devices.len());
            let powerd_idx = self.powerd_events.as_ref().map(|p| {
                let idx = pfds.len();
                pfds.push(libc::pollfd {
                    fd: p.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                });
                idx
            });
            let keypad_idx = self.keypad.as_ref().map(|(f, _)| {
                let idx = pfds.len();
                pfds.push(libc::pollfd {
                    fd: f.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                });
                idx
            });
            let touch_idx = self.touch.as_ref().map(|(f, _)| {
                let idx = pfds.len();
                pfds.push(libc::pollfd {
                    fd: f.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                });
                idx
            });
            let power_start = pfds.len();
            for f in &self.power_devices {
                pfds.push(libc::pollfd {
                    fd: f.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                });
            }

            let ret = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, timeout_ms) };
            let now_ms = self.monotonic_ms();
            if ret < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    return Ok(self.flush_keypad(now_ms));
                }
                return Err(err);
            }
            if ret == 0 {
                return Ok(self.flush_keypad(now_ms));
            }

            if let Some(idx) = powerd_idx {
                let rev = pfds[idx].revents;
                if (rev & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
                    let (ev, closed) = if let Some(p) = self.powerd_events.as_mut() {
                        let ev = if (rev & libc::POLLIN) != 0 {
                            p.read_event()
                        } else {
                            p.next_buffered_event()
                        };
                        let hup = (rev & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0;
                        (ev, p.closed || hup)
                    } else {
                        (None, false)
                    };
                    if closed {
                        println!("[kindle/input] powerd event stream closed");
                        self.powerd_events = None;
                    }
                    if let Some(ev) = ev {
                        return Ok(Some(ev));
                    }
                }
            }

            for (offset, file) in self.power_devices.iter_mut().enumerate() {
                if (pfds[power_start + offset].revents & libc::POLLIN) != 0 {
                    let raw = read_raw_event(file)?;
                    if let Some(ev) = crate::hal::mxcfb::parse_power_or_lid_event(raw) {
                        return Ok(Some(ev));
                    }
                }
            }

            if let Some(idx) = touch_idx
                && (pfds[idx].revents & libc::POLLIN) != 0
                && let Some((file, recognizer)) = self.touch.as_mut()
            {
                let raw = read_raw_event(file)?;
                if !self.suspended
                    && let Some(ev) = recognizer.push(raw)
                {
                    return Ok(Some(ev));
                }
            }

            if let Some(idx) = keypad_idx
                && (pfds[idx].revents & libc::POLLIN) != 0
                && let Some((file, gestures)) = self.keypad.as_mut()
            {
                let raw = read_raw_event(file)?;
                if !self.suspended {
                    if let Some(ev) = gestures.push(raw, now_ms) {
                        return Ok(Some(ev));
                    }
                    return Ok(gestures.flush(now_ms));
                }
            }

            Ok(self.flush_keypad(now_ms))
        }

        fn flush_keypad(&mut self, now_ms: u64) -> Option<crate::hal::InputEvent> {
            if self.suspended {
                return None;
            }
            self.keypad
                .as_mut()
                .and_then(|(_, gestures)| gestures.flush(now_ms))
        }
    }

    impl Drop for KindleInput {
        fn drop(&mut self) {
            if let Some((file, _)) = &self.keypad {
                let _ = set_evdev_grab(file, false);
            }
            if let Some((file, _)) = &self.touch {
                let _ = set_evdev_grab(file, false);
            }
        }
    }

    /// Blocking/timed wrapper over the Kindle Voyage `fsr_keypad` input device.
    #[allow(dead_code)]
    pub struct KindlePagePress {
        file: File,
        gestures: crate::hal::mxcfb::GestureRecognizer,
        epoch: std::time::Instant,
    }

    #[allow(dead_code)]
    impl KindlePagePress {
        pub fn open_auto() -> io::Result<Self> {
            let path = discover_fsr_keypad().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "Kindle Voyage fsr_keypad input device not found",
                )
            })?;
            let file = File::open(path)?;
            Ok(Self {
                file,
                gestures: crate::hal::mxcfb::GestureRecognizer::default(),
                epoch: std::time::Instant::now(),
            })
        }

        pub fn monotonic_ms(&self) -> u64 {
            self.epoch.elapsed().as_millis() as u64
        }

        /// Wait up to `timeout_ms` for a hardware key event using `poll(2)`, flushing pending
        /// single-tap gestures promptly once the double-tap window expires.
        pub fn poll_event(
            &mut self,
            timeout_ms: i32,
        ) -> io::Result<Option<crate::hal::InputEvent>> {
            let mut pfd = libc::pollfd {
                fd: self.file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ret = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            let now_ms = self.monotonic_ms();
            if ret < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    return Ok(self.gestures.flush(now_ms));
                }
                return Err(err);
            }
            if ret == 0 {
                return Ok(self.gestures.flush(now_ms));
            }
            if (pfd.revents & libc::POLLIN) != 0 {
                let raw = read_raw_event(&mut self.file)?;
                if let Some(ev) = self.gestures.push(raw, now_ms) {
                    return Ok(Some(ev));
                }
                return Ok(self.gestures.flush(now_ms));
            }
            Ok(self.gestures.flush(now_ms))
        }
    }

    static STOP_REQUESTED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    extern "C" fn handle_stop_signal(_sig: libc::c_int) {
        STOP_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[allow(dead_code)]
    pub fn install_signal_handlers() {
        STOP_REQUESTED.store(false, std::sync::atomic::Ordering::SeqCst);
        unsafe {
            libc::signal(
                libc::SIGINT,
                handle_stop_signal as *const () as libc::sighandler_t,
            );
            libc::signal(
                libc::SIGTERM,
                handle_stop_signal as *const () as libc::sighandler_t,
            );
        }
    }

    #[allow(dead_code)]
    pub fn stop_requested() -> bool {
        STOP_REQUESTED.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(target_os = "linux")]
#[allow(unused_imports)]
pub use linux::{
    KindleDisplay, KindleInput, KindlePagePress, install_signal_handlers, stop_requested,
};

#[cfg(not(target_os = "linux"))]
pub struct KindleDisplay {
    fb_path: PathBuf,
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
impl KindleDisplay {
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        Ok(Self {
            fb_path: path.into(),
        })
    }

    pub fn set_partial_waveform(&mut self, _wf: crate::storage::PartialWaveform) {}

    #[allow(dead_code)]
    pub fn fb_path(&self) -> &Path {
        &self.fb_path
    }
}

#[cfg(not(target_os = "linux"))]
impl Display for KindleDisplay {
    fn flush(&mut self, _canvas: &GrayCanvas, _mode: RefreshMode) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "KindleDisplay framebuffer driver is only available on Linux",
        ))
    }
}

/// Kindle Voyage TI DRV2667 piezo haptics controller.
///
/// Programs the safe 187.5 Hz / 16 ms single-shot click waveform (`repeat_count = 1`,
/// trailing `|` required) only when the chip RAM appears unprogrammed (`ram_index == 0`)
/// or when `FOLIO_FORCE_HAPTIC_INIT=1` is set.
#[allow(dead_code)]
pub struct KindleHaptic {
    enabled: bool,
    strength: crate::storage::HapticStrength,
    initialized: bool,
    sysfs_dir: PathBuf,
}

impl Default for KindleHaptic {
    fn default() -> Self {
        Self {
            enabled: true,
            strength: crate::storage::HapticStrength::Crisp,
            initialized: false,
            sysfs_dir: PathBuf::from(DRV2667_HAPTICS_DIR),
        }
    }
}

#[allow(dead_code)]
impl KindleHaptic {
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.strength = crate::storage::HapticStrength::Off;
        } else if self.strength == crate::storage::HapticStrength::Off {
            self.strength = crate::storage::HapticStrength::Crisp;
            self.initialized = false;
        }
    }

    pub fn set_strength(&mut self, strength: crate::storage::HapticStrength) {
        if self.strength != strength {
            self.strength = strength;
            self.enabled = strength.is_enabled();
            if self.enabled {
                self.initialized = false;
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn ensure_initialized(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        if !self.sysfs_dir.is_dir() {
            return;
        }
        let Some(program_fade) = program_fade_for_strength(self.strength) else {
            return;
        };
        if validate_drv2667_program_fade(program_fade) {
            let _ = std::fs::write(self.sysfs_dir.join("program_fade"), program_fade);
            let gain = match self.strength {
                crate::storage::HapticStrength::Soft => "0",
                _ => "1",
            };
            let _ = std::fs::write(self.sysfs_dir.join("gain_setting"), gain);
        }
    }
}

impl Haptic for KindleHaptic {
    fn pulse(&mut self, duration_ms: u16) -> io::Result<()> {
        if !self.enabled || duration_ms == 0 {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        {
            self.ensure_initialized();
            for node in ["go", "trigger"] {
                let path = self.sysfs_dir.join(node);
                if path.exists() {
                    let _ = std::fs::write(&path, "1");
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

/// Kindle Voyage battery & frontlight controller with cached LIPC metadata so
/// per-page-turn `status()` calls only touch fast kernel sysfs (zero subprocesses).
#[derive(Default)]
#[allow(dead_code)]
pub struct KindleControls {
    cached_lipc_fl: Option<u8>,
    cached_auto_fl: Option<bool>,
    cached_wifi: Option<bool>,
}

fn read_battery_sysfs() -> (Option<u8>, bool) {
    let wario_cap = "/sys/devices/system/wario_battery/wario_battery0/battery_capacity";
    if let Ok(raw) = std::fs::read_to_string(wario_cap)
        && let Ok(pct) = raw.trim().trim_end_matches('%').trim().parse::<u8>()
    {
        let wario_chg = "/sys/devices/system/wario_charger/wario_charger0/charging";
        let charging = std::fs::read_to_string(wario_chg).ok().is_some_and(|st| {
            let s = st.trim();
            s == "1" || s.eq_ignore_ascii_case("charging")
        });
        return (Some(pct.min(100)), charging);
    }
    for dir in [
        "/sys/class/power_supply/max77696-battery",
        "/sys/class/power_supply/battery",
        "/sys/class/power_supply/BAT0",
    ] {
        let cap_path = Path::new(dir).join("capacity");
        if let Ok(raw) = std::fs::read_to_string(&cap_path)
            && let Ok(pct) = raw.trim().parse::<u8>()
        {
            let st_path = Path::new(dir).join("status");
            let charging = std::fs::read_to_string(&st_path)
                .ok()
                .is_some_and(|st| st.trim().eq_ignore_ascii_case("charging"));
            return (Some(pct.min(100)), charging);
        }
    }
    (None, false)
}

fn read_frontlight_sysfs_fallback() -> Option<u8> {
    if let Ok(raw) =
        std::fs::read_to_string("/sys/devices/system/fl_tps6116x/fl_tps6116x0/fl_intensity")
        && let Ok(val) = raw.trim().parse::<u8>()
    {
        return Some(frontlight_raw_to_pct(val));
    }
    if let Ok(raw) = std::fs::read_to_string("/sys/class/backlight/max77696-bl/brightness")
        && let Ok(val) = raw.trim().parse::<u32>()
    {
        let max_bl = std::fs::read_to_string("/sys/class/backlight/max77696-bl/max_brightness")
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&m| m > 0)
            .unwrap_or(4095);
        return Some(((val.min(max_bl) as f64 * 100.0) / max_bl as f64).round() as u8);
    }
    None
}

impl HardwareControls for KindleControls {
    fn status(&self) -> DeviceStatus {
        let (battery_pct, charging) = read_battery_sysfs();
        let sysfs_bl_zero = std::fs::read_to_string("/sys/class/backlight/max77696-bl/brightness")
            .ok()
            .is_some_and(|s| s.trim() == "0");
        let frontlight_pct = if sysfs_bl_zero {
            Some(0)
        } else {
            self.cached_lipc_fl.or_else(read_frontlight_sysfs_fallback)
        };
        DeviceStatus {
            battery_pct,
            charging,
            frontlight_pct,
            auto_frontlight: self.cached_auto_fl,
            wifi_enabled: self.cached_wifi,
        }
    }

    fn sync_status(&mut self) -> DeviceStatus {
        let sysfs_bl_zero = std::fs::read_to_string("/sys/class/backlight/max77696-bl/brightness")
            .ok()
            .is_some_and(|s| s.trim() == "0");
        if let Some(fl_raw) =
            lipc_get_prop("com.lab126.powerd", "flIntensity").and_then(|s| s.parse::<u8>().ok())
        {
            self.cached_lipc_fl = Some(if sysfs_bl_zero {
                0
            } else {
                frontlight_raw_to_pct(fl_raw)
            });
        } else {
            self.cached_lipc_fl = read_frontlight_sysfs_fallback();
        }
        self.cached_auto_fl =
            lipc_get_prop("com.lab126.powerd", "flAuto").and_then(|s| match s.as_str() {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            });
        #[cfg(target_os = "linux")]
        {
            self.cached_wifi = crate::transfer::probe_wifi_status().enabled;
        }
        self.status()
    }

    fn set_frontlight(&mut self, pct: u8) -> io::Result<()> {
        let pct = pct.min(100);
        let raw_level = frontlight_pct_to_raw(pct);
        let lipc_res = lipc_set_int_prop("com.lab126.powerd", "flIntensity", raw_level as i32);
        if pct == 0 {
            // On Kindle Voyage (`canTurnFrontlightOff = false`), explicitly zero sysfs
            // backlight so LEDs turn completely off instead of staying dimly lit.
            for fl_path in [
                "/sys/class/backlight/max77696-bl/brightness",
                "/sys/devices/system/fl_tps6116x/fl_tps6116x0/fl_intensity",
            ] {
                if Path::new(fl_path).exists() {
                    let _ = std::fs::write(fl_path, "0");
                }
            }
        }
        if lipc_res.is_ok() {
            self.cached_lipc_fl = Some(pct);
            return Ok(());
        }
        let tps_path = "/sys/devices/system/fl_tps6116x/fl_tps6116x0/fl_intensity";
        if Path::new(tps_path).exists() {
            std::fs::write(tps_path, raw_level.to_string())?;
            self.cached_lipc_fl = Some(pct);
            return Ok(());
        }
        let bl_path = "/sys/class/backlight/max77696-bl/brightness";
        if Path::new(bl_path).exists() {
            let max_bl = std::fs::read_to_string("/sys/class/backlight/max77696-bl/max_brightness")
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .filter(|&m| m > 0)
                .unwrap_or(4095);
            std::fs::write(bl_path, scale_frontlight_sysfs(pct, max_bl).to_string())?;
            self.cached_lipc_fl = Some(pct);
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Kindle frontlight sysfs node not found",
        ))
    }

    fn set_auto_frontlight(&mut self, enabled: bool) -> io::Result<()> {
        let res = lipc_set_int_prop("com.lab126.powerd", "flAuto", if enabled { 1 } else { 0 });
        if res.is_ok() {
            self.cached_auto_fl = Some(enabled);
        }
        res
    }

    fn set_pagepress_sensitivity(
        &mut self,
        sens: crate::storage::PagePressSensitivity,
    ) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            let val = sens.sysfs_value();
            for candidate in [
                "/sys/devices/system/fsr_keypad/fsr_keypad0/sensitivity",
                "/sys/devices/platform/fsr_keypad/sensitivity",
                "/sys/bus/platform/devices/fsr_keypad/sensitivity",
            ] {
                let path = Path::new(candidate);
                if path.exists() {
                    let _ = std::fs::write(path, val);
                }
            }
            let lipc_val = match sens {
                crate::storage::PagePressSensitivity::Light => 1,
                crate::storage::PagePressSensitivity::Medium => 2,
                crate::storage::PagePressSensitivity::Firm => 3,
            };
            let _ = lipc_set_int_prop("com.lab126.powerd", "fsrSensitivity", lipc_val);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = sens;
        Ok(())
    }

    fn set_pagepress_locked(&mut self, locked: bool) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            let val = if locked { "0" } else { "1" };
            for candidate in [
                "/sys/devices/system/fsr_keypad/fsr_keypad0/event_enable",
                "/sys/devices/platform/fsr_keypad/event_enable",
                "/sys/bus/platform/devices/fsr_keypad/event_enable",
            ] {
                let path = Path::new(candidate);
                if path.exists() {
                    let _ = std::fs::write(path, val);
                    break;
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = locked;
        Ok(())
    }

    fn request_system_suspend(&mut self) -> io::Result<()> {
        if lipc_set_int_prop("com.lab126.powerd", "powerButton", 1).is_ok() {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        {
            let status = std::process::Command::new("powerd_test")
                .arg("-p")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(io::Error::other(format!("powerd_test -p failed: {status}")))
            }
        }
        #[cfg(not(target_os = "linux"))]
        Ok(())
    }

    fn set_prevent_screensaver(&mut self, prevent: bool) -> io::Result<()> {
        lipc_set_int_prop(
            "com.lab126.powerd",
            "preventScreenSaver",
            if prevent { 1 } else { 0 },
        )
    }

    fn reset_idle_timer(&mut self) {
        let _ = lipc_set_int_prop("com.lab126.powerd", "touchScreenSaverTimeout", 1);
    }

    fn reboot_device(&mut self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            let _ = std::process::Command::new("sync").status();
            let _ = std::process::Command::new("reboot").status();
        }
        Ok(())
    }
}

/// Generate a human-readable hardware & asset diagnostic report for `--probe`.
pub fn probe_hardware_report() -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = writeln!(out, "Folio v{} hardware probe", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(
        out,
        "os={} arch={}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = writeln!(out, "lan_ip={}", crate::transfer::detect_lan_ip());
    let _ = writeln!(
        out,
        "fonts_discovered={}",
        crate::font::discover_available_fonts().len()
    );
    let _ = writeln!(
        out,
        "books_local={}",
        crate::storage::discover_local_books(Path::new(crate::storage::DEFAULT_BOOKS_DIR)).len()
    );
    let _ = writeln!(
        out,
        "wallpapers_local={}",
        crate::storage::discover_wallpapers(Path::new(crate::storage::DEFAULT_WALLPAPERS_DIR))
            .len()
    );

    #[cfg(target_os = "linux")]
    {
        use std::fs::File;
        use std::os::unix::io::AsRawFd;

        let _ = writeln!(out, "\n[framebuffer]");
        match File::open(DEFAULT_FB_PATH) {
            Ok(file) => {
                let fd = file.as_raw_fd();
                let mut vinfo_bytes = [0u8; 160];
                let mut finfo_bytes = [0u8; 68];
                let rv = unsafe {
                    libc::ioctl(
                        fd,
                        crate::hal::mxcfb::FBIOGET_VSCREENINFO as _,
                        vinfo_bytes.as_mut_ptr(),
                    )
                };
                let rf = unsafe {
                    libc::ioctl(
                        fd,
                        crate::hal::mxcfb::FBIOGET_FSCREENINFO as _,
                        finfo_bytes.as_mut_ptr(),
                    )
                };
                if rv == 0 && rf == 0 {
                    let read_u32 = |buf: &[u8], off: usize| {
                        u32::from_ne_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
                    };
                    let xres = read_u32(&vinfo_bytes, 0);
                    let yres = read_u32(&vinfo_bytes, 4);
                    let bpp = read_u32(&vinfo_bytes, 24);
                    let grayscale = read_u32(&vinfo_bytes, 28);
                    let smem_len = read_u32(&finfo_bytes, 20);
                    let line_len = read_u32(&finfo_bytes, 44);
                    let _ = writeln!(
                        out,
                        "path={DEFAULT_FB_PATH} res={}x{} bpp={bpp} grayscale={grayscale} inverted={} line_length={line_len} smem_len={smem_len}",
                        xres,
                        yres,
                        grayscale == crate::hal::mxcfb::GRAYSCALE_8BIT_INVERTED
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "path={DEFAULT_FB_PATH} ioctl_error=vinfo:{rv},finfo:{rf} ({})",
                        io::Error::last_os_error()
                    );
                }
            }
            Err(err) => {
                let _ = writeln!(out, "path={DEFAULT_FB_PATH} unavailable ({err})");
            }
        }

        let _ = writeln!(out, "\n[input]");
        let mut found_any = false;
        for idx in 0..16 {
            let path = format!("/dev/input/event{idx}");
            let Ok(file) = File::open(&path) else {
                continue;
            };
            found_any = true;
            let fd = file.as_raw_fd();
            let mut name_buf = [0u8; 64];
            let ret = unsafe {
                libc::ioctl(
                    fd,
                    crate::hal::mxcfb::EVIOCGNAME_64 as _,
                    name_buf.as_mut_ptr(),
                )
            };
            let name = if ret > 0 {
                let end = name_buf
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(name_buf.len());
                String::from_utf8_lossy(&name_buf[..end]).to_string()
            } else {
                "<unknown>".to_string()
            };
            let mut abs_bits = [0u8; 8];
            let bit_ret = unsafe {
                libc::ioctl(
                    fd,
                    crate::hal::mxcfb::EVIOCGBIT_ABS as _,
                    abs_bits.as_mut_ptr(),
                )
            };
            let has_bit = |code: u16| -> bool {
                let bi = (code / 8) as usize;
                let bit = code % 8;
                bit_ret >= 0 && bi < abs_bits.len() && (abs_bits[bi] & (1 << bit)) != 0
            };
            let has_mt = has_bit(crate::hal::mxcfb::ABS_MT_POSITION_X)
                && has_bit(crate::hal::mxcfb::ABS_MT_POSITION_Y);
            let has_st = has_bit(crate::hal::mxcfb::ABS_X) && has_bit(crate::hal::mxcfb::ABS_Y);
            let role = if name.contains("fsr_keypad") {
                "keypad"
            } else if has_mt {
                "touch-mt"
            } else if has_st {
                "touch-st"
            } else {
                let lower = name.to_ascii_lowercase();
                if lower.contains("gpio-keys")
                    || lower.contains("onkey")
                    || lower.contains("power")
                    || lower.contains("hall")
                    || lower.contains("lid")
                {
                    "power/lid"
                } else {
                    "other"
                }
            };
            let _ = writeln!(out, "{path}: name=\"{name}\" role={role}");
            if has_mt || has_st {
                let (x_req, y_req) = if has_mt {
                    (
                        crate::hal::mxcfb::EVIOCGABS_MT_X,
                        crate::hal::mxcfb::EVIOCGABS_MT_Y,
                    )
                } else {
                    (
                        crate::hal::mxcfb::EVIOCGABS_X,
                        crate::hal::mxcfb::EVIOCGABS_Y,
                    )
                };
                let mut xi = crate::hal::mxcfb::InputAbsInfo::default();
                let mut yi = crate::hal::mxcfb::InputAbsInfo::default();
                let rx = unsafe { libc::ioctl(fd, x_req as _, &mut xi) };
                let ry = unsafe { libc::ioctl(fd, y_req as _, &mut yi) };
                if rx == 0 && ry == 0 {
                    let _ = writeln!(
                        out,
                        "  abs_range: x={}..{} y={}..{}",
                        xi.minimum, xi.maximum, yi.minimum, yi.maximum
                    );
                }
            }
        }
        if !found_any {
            let _ = writeln!(out, "no readable /dev/input/event* devices");
        }

        let _ = writeln!(out, "\n[sysfs]");
        for node in [
            "/sys/class/power_supply/max77696-battery/capacity",
            "/sys/class/power_supply/max77696-battery/status",
            "/sys/devices/system/fl_tps6116x/fl_tps6116x0/fl_intensity",
            "/sys/class/backlight/max77696-bl/brightness",
            "/sys/class/backlight/max77696-bl/max_brightness",
            "/sys/devices/system/fsr_keypad/fsr_keypad0/event_enable",
            "/sys/devices/platform/fsr_keypad/event_enable",
            "/sys/devices/system/drv26xx_haptics/drv26xx_haptics0/program_fade",
            "/sys/devices/system/drv26xx_haptics/drv26xx_haptics0/gain_setting",
            "/sys/devices/system/drv26xx_haptics/drv26xx_haptics0/ram_index",
            "/sys/devices/system/drv26xx_haptics/drv26xx_haptics0/go",
            "/sys/devices/platform/imx-i2c.1/i2c-1/1-004a/max44009_lux",
            "/sys/devices/system/max44009/max440090/lux",
        ] {
            let path = Path::new(node);
            if path.exists() {
                let val = std::fs::read_to_string(path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                let _ = writeln!(out, "{node}: exists=true val=\"{val}\"");
            } else {
                let _ = writeln!(out, "{node}: exists=false");
            }
        }
        let st = KindleControls::default().sync_status();
        let _ = writeln!(
            out,
            "status: battery={:?}% charging={} frontlight={:?}% auto_fl={:?} wifi={:?}",
            st.battery_pct, st.charging, st.frontlight_pct, st.auto_frontlight, st.wifi_enabled
        );
        let _ = writeln!(out, "\n[powerd]");
        for prop in [
            "flIntensity",
            "flAuto",
            "alsLux",
            "preventScreenSaver",
            "state",
        ] {
            let val =
                lipc_get_prop("com.lab126.powerd", prop).unwrap_or_else(|| "<unavailable>".into());
            let _ = writeln!(out, "com.lab126.powerd.{prop}={val}");
        }

        let _ = writeln!(out, "\n[dual_boot]");
        for path_str in [
            "/mnt/us/documents/VoyagerOS.sh",
            "/mnt/us/documents/Readom.sh",
            "/mnt/us/documents",
            "/mnt/us/sleepwall",
        ] {
            let _ = writeln!(out, "{path_str}: exists={}", Path::new(path_str).exists());
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = writeln!(
            out,
            "kind=host-simulator (Linux /dev/fb0 and /dev/input probes run on Kindle hardware)"
        );
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontlight_scaling_round_trips() {
        assert_eq!(frontlight_pct_to_raw(0), 0);
        assert_eq!(frontlight_pct_to_raw(50), 12);
        assert_eq!(frontlight_pct_to_raw(100), 24);
        assert_eq!(frontlight_raw_to_pct(0), 0);
        assert_eq!(frontlight_raw_to_pct(12), 50);
        assert_eq!(frontlight_raw_to_pct(24), 100);
    }

    #[test]
    fn probe_hardware_report_contains_core_fields() {
        let report = probe_hardware_report();
        assert!(report.contains("hardware probe"));
        assert!(report.contains("lan_ip="));
        assert!(report.contains("fonts_discovered="));
        assert!(report.contains("books_local="));
        assert!(report.contains("wallpapers_local="));
    }

    #[test]
    fn drv2667_validator_rejects_infinite_repeat_and_missing_trailing_pipe() {
        assert!(validate_drv2667_program_fade(DRV2667_CLICK_PROGRAM_FADE));
        assert!(validate_drv2667_program_fade(DRV2667_SOFT_PROGRAM_FADE));
        assert_eq!(
            program_fade_for_strength(crate::storage::HapticStrength::Off),
            None
        );
        assert_eq!(
            program_fade_for_strength(crate::storage::HapticStrength::Soft),
            Some(DRV2667_SOFT_PROGRAM_FADE)
        );
        assert_eq!(
            program_fade_for_strength(crate::storage::HapticStrength::Crisp),
            Some(DRV2667_CLICK_PROGRAM_FADE)
        );
        assert!(!validate_drv2667_program_fade("1|0|1|18|c8|3|0|"));
        assert!(!validate_drv2667_program_fade("1|1|1|18|c8|3|0"));
        assert!(!validate_drv2667_program_fade("1|1|1|18|"));
        assert!(!validate_drv2667_program_fade("1|1|1|zz|c8|3|0|"));
    }

    #[test]
    fn mxcfb_ioctl_succeeded_accepts_zero_and_positive_jiffies() {
        assert!(!mxcfb_ioctl_succeeded(-1));
        assert!(mxcfb_ioctl_succeeded(0));
        assert!(mxcfb_ioctl_succeeded(450));
    }

    #[test]
    fn scale_frontlight_sysfs_matches_max_brightness() {
        assert_eq!(scale_frontlight_sysfs(0, 4095), 0);
        assert_eq!(scale_frontlight_sysfs(50, 4095), 2048);
        assert_eq!(scale_frontlight_sysfs(100, 4095), 4095);
        assert_eq!(scale_frontlight_sysfs(120, 24), 24);
        assert_eq!(scale_frontlight_sysfs(50, 0), 0);
    }

    #[test]
    fn parse_powerd_event_line_maps_suspend_and_resume() {
        assert_eq!(
            parse_powerd_event_line("goingToScreenSaver 2"),
            Some(crate::hal::InputEvent::SystemSuspend)
        );
        assert_eq!(
            parse_powerd_event_line("outOfScreenSaver 6\n"),
            Some(crate::hal::InputEvent::SystemResume)
        );
        assert_eq!(parse_powerd_event_line("t1TimerReset"), None);
        assert_eq!(parse_powerd_event_line("   "), None);
    }
}
