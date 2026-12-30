//! 16-level grayscale framebuffer canvas sized for Kindle Voyage (1072×1448).

use std::io::{self, Cursor};

use zune_jpeg::JpegDecoder;

pub const SCREEN_WIDTH: usize = 1072;
pub const SCREEN_HEIGHT: usize = 1448;

/// Grayscale pixel buffer (1 byte per pixel, `0` = black, `255` = white).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrayCanvas {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl GrayCanvas {
    pub fn new(fill: u8) -> Self {
        Self::with_size(SCREEN_WIDTH, SCREEN_HEIGHT, fill)
    }

    pub fn with_size(width: usize, height: usize, fill: u8) -> Self {
        Self {
            width,
            height,
            pixels: vec![fill; width * height],
        }
    }

    pub fn from_gray_pixels(width: usize, height: usize, pixels: Vec<u8>) -> Self {
        debug_assert_eq!(pixels.len(), width * height);
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Invert grayscale values (`0` <-> `255`) for night/dark reading mode.
    pub fn invert(&mut self) {
        for px in &mut self.pixels {
            *px = 255 - *px;
        }
    }

    /// Rotate the canvas 90° clockwise (`W × H` -> `H × W`) for landscape e-ink reading.
    pub fn rotate_90_cw(&self) -> Self {
        let dst_w = self.height;
        let dst_h = self.width;
        let mut out = vec![0xFFu8; dst_w * dst_h];
        for y in 0..self.height {
            let dst_x = self.height - 1 - y;
            for x in 0..self.width {
                let dst_y = x;
                out[dst_y * dst_w + dst_x] = self.pixels[y * self.width + x];
            }
        }
        Self {
            width: dst_w,
            height: dst_h,
            pixels: out,
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    #[allow(dead_code)]
    pub fn as_slice(&self) -> &[u8] {
        &self.pixels
    }

    pub fn set_pixel(&mut self, x: usize, y: usize, gray: u8) {
        if x < self.width && y < self.height {
            self.pixels[y * self.width + x] = gray;
        }
    }

    #[allow(dead_code)]
    pub fn get_pixel(&self, x: usize, y: usize) -> Option<u8> {
        if x < self.width && y < self.height {
            Some(self.pixels[y * self.width + x])
        } else {
            None
        }
    }

    pub fn draw_hline(&mut self, x: usize, y: usize, len: usize, thickness: usize, gray: u8) {
        let x_end = x.saturating_add(len).min(self.width);
        let y_end = y.saturating_add(thickness).min(self.height);
        for py in y..y_end {
            for px in x..x_end {
                self.set_pixel(px, py, gray);
            }
        }
    }

    #[allow(dead_code)]
    pub fn draw_vline(&mut self, x: usize, y: usize, len: usize, thickness: usize, gray: u8) {
        let x_end = x.saturating_add(thickness).min(self.width);
        let y_end = y.saturating_add(len).min(self.height);
        for py in y..y_end {
            for px in x..x_end {
                self.set_pixel(px, py, gray);
            }
        }
    }

    #[allow(dead_code)]
    pub fn draw_rect_outline(
        &mut self,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        thickness: usize,
        gray: u8,
    ) {
        if w == 0 || h == 0 || thickness == 0 {
            return;
        }
        let t = thickness.min(w).min(h);
        self.draw_hline(x, y, w, t, gray);
        self.draw_hline(x, y.saturating_add(h - t), w, t, gray);
        self.draw_vline(x, y, h, t, gray);
        self.draw_vline(x.saturating_add(w - t), y, h, t, gray);
    }

    pub fn fill_rect(&mut self, x: usize, y: usize, w: usize, h: usize, gray: u8) {
        self.draw_hline(x, y, w, h, gray);
    }

    /// Blend an 8-bit glyph coverage bitmap onto the canvas with e-ink ink-weight gamma.
    ///
    /// Values of `ink_gamma > 1.0` darken and slightly thicken thin strokes so fonts stay
    /// legible on 16-level grayscale e-ink panels.
    #[allow(clippy::too_many_arguments)]
    pub fn blend_glyph(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        coverage: &[u8],
        ink_gamma: f32,
        foreground: u8,
    ) {
        self.blend_glyph_styled(x, y, w, h, coverage, ink_gamma, foreground, false, 0.0);
    }

    /// Blend a glyph bitmap with optional faux-bold thickening and affine italic shear.
    #[allow(clippy::too_many_arguments)]
    pub fn blend_glyph_styled(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        coverage: &[u8],
        ink_gamma: f32,
        foreground: u8,
        faux_bold: bool,
        italic_shear: f32,
    ) {
        if w == 0 || h == 0 || coverage.len() < w * h {
            return;
        }
        let effective_gamma = if faux_bold {
            (ink_gamma + 0.35).max(0.2)
        } else {
            ink_gamma.max(0.2)
        };
        let inv_gamma = 1.0 / effective_gamma;
        let fg = foreground as f32;
        let max_w = self.width as i32;
        let max_h = self.height as i32;
        let has_shear = italic_shear.abs() > 0.001;

        for row in 0..h {
            let py = y + row as i32;
            if py < 0 || py >= max_h {
                continue;
            }
            let shear_x = if has_shear {
                ((h.saturating_sub(1) - row) as f32 * italic_shear).round() as i32
            } else {
                0
            };
            let dst_row = py as usize * self.width;
            let src_row = row * w;
            for col in 0..w {
                let cov = coverage[src_row + col];
                if cov == 0 {
                    continue;
                }
                let c = cov as f32 / 255.0;
                let alpha = if (effective_gamma - 1.0).abs() < f32::EPSILON {
                    c
                } else {
                    c.powf(inv_gamma).clamp(0.0, 1.0)
                };
                let px = x + col as i32 + shear_x;
                if px >= 0 && px < max_w {
                    let dst = self.pixels[dst_row + px as usize] as f32;
                    let blended = dst * (1.0 - alpha) + fg * alpha;
                    self.pixels[dst_row + px as usize] = blended.round().clamp(0.0, 255.0) as u8;
                }
                if faux_bold {
                    let px2 = px + 1;
                    if px2 >= 0 && px2 < max_w {
                        let a2 = (alpha * 0.55).clamp(0.0, 1.0);
                        let dst = self.pixels[dst_row + px2 as usize] as f32;
                        let blended = dst * (1.0 - a2) + fg * a2;
                        self.pixels[dst_row + px2 as usize] =
                            blended.round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }

    /// Blit an 8-bit grayscale image buffer onto the canvas with bounds clipping.
    pub fn blit_gray(&mut self, x: usize, y: usize, w: usize, h: usize, pixels: &[u8]) {
        if w == 0 || h == 0 || pixels.len() < w * h {
            return;
        }
        let copy_w = w.min(self.width.saturating_sub(x));
        let copy_h = h.min(self.height.saturating_sub(y));
        for row in 0..copy_h {
            let src_start = row * w;
            let dst_start = (y + row) * self.width + x;
            self.pixels[dst_start..dst_start + copy_w]
                .copy_from_slice(&pixels[src_start..src_start + copy_w]);
        }
    }

    /// Snap 8-bit grayscale values onto a 16-level e-ink palette (`0x00, 0x11, ..., 0xFF`).
    pub fn quantize_16_levels(&mut self) {
        for px in &mut self.pixels {
            *px = (*px & 0xF0) | (*px >> 4);
        }
    }

    /// Encode the canvas as binary PGM (P5) bytes for quick desktop preview.
    #[allow(dead_code)]
    pub fn to_pgm_bytes(&self) -> Vec<u8> {
        let header = format!("P5\n{} {}\n255\n", self.width, self.height);
        let mut out = Vec::with_capacity(header.len() + self.pixels.len());
        out.extend_from_slice(header.as_bytes());
        out.extend_from_slice(&self.pixels);
        out
    }

    /// Encode the canvas as an 8-bit grayscale PNG byte stream.
    #[allow(dead_code)]
    pub fn to_png_bytes(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
            encoder.set_color(png::ColorType::Grayscale);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|e| io::Error::other(format!("png header error: {e}")))?;
            writer
                .write_image_data(&self.pixels)
                .map_err(|e| io::Error::other(format!("png write error: {e}")))?;
        }
        Ok(out)
    }
}

/// Decode PNG or JPEG bytes into 8-bit BT.601 grayscale pixels.
pub fn decode_image_to_gray(bytes: &[u8], is_jpeg: bool) -> io::Result<(usize, usize, Vec<u8>)> {
    if is_jpeg {
        decode_jpeg_to_gray(bytes)
    } else {
        decode_png_to_gray(bytes)
    }
}

pub type DecodedPngGrayAlpha = (usize, usize, Vec<u8>, Option<Vec<u8>>);

/// Decode PNG bytes into 8-bit grayscale plus optional alpha channel (only returned when at least
/// one pixel is non-opaque, so opaque PNGs keep the fast contrast-stretch + dither path).
pub fn decode_png_to_gray_alpha(bytes: &[u8]) -> io::Result<DecodedPngGrayAlpha> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("png decode: {e}")))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("png frame: {e}")))?;
    let raw = &buf[..info.buffer_size()];
    let w = info.width as usize;
    let h = info.height as usize;

    match info.color_type {
        png::ColorType::Grayscale => Ok((w, h, raw[..w * h].to_vec(), None)),
        png::ColorType::Rgb => {
            let gray = raw
                .as_chunks::<3>()
                .0
                .iter()
                .map(|c| bt601_luma(c[0], c[1], c[2]))
                .collect();
            Ok((w, h, gray, None))
        }
        png::ColorType::GrayscaleAlpha => {
            let mut gray = Vec::with_capacity(w * h);
            let mut alpha = Vec::with_capacity(w * h);
            let mut has_alpha = false;
            for c in raw.as_chunks::<2>().0 {
                gray.push(c[0]);
                alpha.push(c[1]);
                if c[1] < 255 {
                    has_alpha = true;
                }
            }
            Ok((w, h, gray, has_alpha.then_some(alpha)))
        }
        png::ColorType::Rgba => {
            let mut gray = Vec::with_capacity(w * h);
            let mut alpha = Vec::with_capacity(w * h);
            let mut has_alpha = false;
            for c in raw.as_chunks::<4>().0 {
                gray.push(bt601_luma(c[0], c[1], c[2]));
                alpha.push(c[3]);
                if c[3] < 255 {
                    has_alpha = true;
                }
            }
            Ok((w, h, gray, has_alpha.then_some(alpha)))
        }
        other => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("unsupported png color type: {other:?}"),
        )),
    }
}

fn decode_png_to_gray(bytes: &[u8]) -> io::Result<(usize, usize, Vec<u8>)> {
    let (w, h, gray, _) = decode_png_to_gray_alpha(bytes)?;
    Ok((w, h, gray))
}

fn decode_jpeg_to_gray(bytes: &[u8]) -> io::Result<(usize, usize, Vec<u8>)> {
    let mut decoder = JpegDecoder::new(bytes);
    let pixels = decoder
        .decode()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("jpeg decode: {e:?}")))?;
    let info = decoder
        .info()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing jpeg metadata"))?;
    let w = info.width as usize;
    let h = info.height as usize;
    let expected = w * h;

    let gray = if pixels.len() == expected {
        pixels
    } else if pixels.len() == expected * 3 {
        pixels
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| bt601_luma(c[0], c[1], c[2]))
            .collect()
    } else if pixels.len() == expected * 4 {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| bt601_luma(c[0], c[1], c[2]))
            .collect()
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unexpected jpeg pixel buffer size: {}", pixels.len()),
        ));
    };
    Ok((w, h, gray))
}

fn bt601_luma(r: u8, g: u8, b: u8) -> u8 {
    ((77u32 * r as u32 + 150u32 * g as u32 + 29u32 * b as u32) >> 8) as u8
}

/// Scale an 8-bit grayscale image to fit inside `max_w × max_h` without cropping.
pub fn scale_fit_gray(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    max_w: usize,
    max_h: usize,
) -> (usize, usize, Vec<u8>) {
    if src_w == 0 || src_h == 0 || max_w == 0 || max_h == 0 || src.len() < src_w * src_h {
        return (0, 0, Vec::new());
    }
    let scale = (max_w as f32 / src_w as f32).min(max_h as f32 / src_h as f32);
    let dst_w = ((src_w as f32 * scale).round() as usize).clamp(1, max_w);
    let dst_h = ((src_h as f32 * scale).round() as usize).clamp(1, max_h);

    let mut out = vec![0u8; dst_w * dst_h];
    let max_sx = (src_w - 1) as f32;
    let max_sy = (src_h - 1) as f32;

    for dy in 0..dst_h {
        let sy = ((dy as f32 + 0.5) * src_h as f32 / dst_h as f32 - 0.5).clamp(0.0, max_sy);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let fy = sy - y0 as f32;

        for dx in 0..dst_w {
            let sx = ((dx as f32 + 0.5) * src_w as f32 / dst_w as f32 - 0.5).clamp(0.0, max_sx);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let fx = sx - x0 as f32;

            let p00 = src[y0 * src_w + x0] as f32;
            let p10 = src[y0 * src_w + x1] as f32;
            let p01 = src[y1 * src_w + x0] as f32;
            let p11 = src[y1 * src_w + x1] as f32;

            let top = p00 + (p10 - p00) * fx;
            let bottom = p01 + (p11 - p01) * fx;
            out[dy * dst_w + dx] = (top + (bottom - top) * fy).round().clamp(0.0, 255.0) as u8;
        }
    }

    (dst_w, dst_h, out)
}

/// Automatically trim uniform white borders around scanned PDF/CBZ pages, keeping ~2%
/// safe padding. Guards against over-cropping sparse pages (e.g., blank page with only
/// a page number) by preserving the original image if the ink box is smaller than 35%.
pub fn auto_crop_white_margins(src: &[u8], w: usize, h: usize) -> (usize, usize, Vec<u8>) {
    if w < 16 || h < 16 || src.len() < w * h {
        return (w, h, src.to_vec());
    }
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut found = false;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        for (x, &px) in row.iter().enumerate() {
            if px < 0xE8 {
                found = true;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if !found {
        return (w, h, src.to_vec());
    }
    let ink_w = max_x - min_x + 1;
    let ink_h = max_y - min_y + 1;
    if ink_w < (w * 35) / 100 || ink_h < (h * 35) / 100 {
        return (w, h, src.to_vec());
    }
    let pad_x = (w / 50).max(2);
    let pad_y = (h / 50).max(2);
    let x0 = min_x.saturating_sub(pad_x);
    let y0 = min_y.saturating_sub(pad_y);
    let x1 = (max_x + 1 + pad_x).min(w);
    let y1 = (max_y + 1 + pad_y).min(h);
    let crop_w = x1 - x0;
    let crop_h = y1 - y0;
    if crop_w + 4 >= w && crop_h + 4 >= h {
        return (w, h, src.to_vec());
    }
    let mut out = Vec::with_capacity(crop_w * crop_h);
    for y in y0..y1 {
        out.extend_from_slice(&src[y * w + x0..y * w + x1]);
    }
    (crop_w, crop_h, out)
}

/// Center-crop an 8-bit grayscale image to match `dst_w:dst_h` aspect ratio and resize
/// using bilinear interpolation.
pub fn scale_center_crop_gray(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Vec<u8> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || src.len() < src_w * src_h {
        return vec![0xFF; dst_w * dst_h];
    }

    let src_aspect = src_w as f32 / src_h as f32;
    let dst_aspect = dst_w as f32 / dst_h as f32;

    let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > dst_aspect {
        let cw = src_h as f32 * dst_aspect;
        ((src_w as f32 - cw) * 0.5, 0.0, cw, src_h as f32)
    } else {
        let ch = src_w as f32 / dst_aspect;
        (0.0, (src_h as f32 - ch) * 0.5, src_w as f32, ch)
    };

    let mut out = vec![0u8; dst_w * dst_h];
    let max_sx = (src_w - 1) as f32;
    let max_sy = (src_h - 1) as f32;

    for dy in 0..dst_h {
        let v = (dy as f32 + 0.5) / dst_h as f32;
        let sy = (crop_y + v * crop_h - 0.5).clamp(0.0, max_sy);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let fy = sy - y0 as f32;

        for dx in 0..dst_w {
            let u = (dx as f32 + 0.5) / dst_w as f32;
            let sx = (crop_x + u * crop_w - 0.5).clamp(0.0, max_sx);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let fx = sx - x0 as f32;

            let p00 = src[y0 * src_w + x0] as f32;
            let p10 = src[y0 * src_w + x1] as f32;
            let p01 = src[y1 * src_w + x0] as f32;
            let p11 = src[y1 * src_w + x1] as f32;

            let top = p00 + (p10 - p00) * fx;
            let bottom = p01 + (p11 - p01) * fx;
            let val = top + (bottom - top) * fy;
            out[dy * dst_w + dx] = val.round().clamp(0.0, 255.0) as u8;
        }
    }

    out
}

/// Center-crop and bilinear-resize both grayscale and alpha buffers in lockstep.
pub fn scale_center_crop_gray_alpha(
    gray: &[u8],
    alpha: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> (Vec<u8>, Vec<u8>) {
    if src_w == 0
        || src_h == 0
        || dst_w == 0
        || dst_h == 0
        || gray.len() < src_w * src_h
        || alpha.len() < src_w * src_h
    {
        return (vec![0xFF; dst_w * dst_h], vec![0u8; dst_w * dst_h]);
    }
    let out_gray = scale_center_crop_gray(gray, src_w, src_h, dst_w, dst_h);
    let out_alpha = scale_center_crop_gray(alpha, src_w, src_h, dst_w, dst_h);
    (out_gray, out_alpha)
}

/// Histogram percentile contrast stretch for crisp e-ink tonal separation.
pub fn stretch_contrast(pixels: &mut [u8], low_pct: f32, high_pct: f32) {
    if pixels.is_empty() {
        return;
    }
    let mut hist = [0usize; 256];
    for &p in pixels.iter() {
        hist[p as usize] += 1;
    }
    let total = pixels.len() as f32;
    let low_target = (total * low_pct.clamp(0.0, 0.49)).floor() as usize;
    let high_target = (total * high_pct.clamp(0.51, 1.0)).ceil() as usize;

    let mut acc = 0usize;
    let mut lo = 0u8;
    for (i, &count) in hist.iter().enumerate() {
        acc += count;
        if count > 0 && acc >= low_target.max(1) {
            lo = i as u8;
            break;
        }
    }

    let mut acc_hi = 0usize;
    let mut hi = 255u8;
    for (i, &count) in hist.iter().enumerate() {
        acc_hi += count;
        if acc_hi >= high_target {
            hi = i as u8;
            break;
        }
    }

    if hi <= lo {
        return;
    }
    let span = (hi - lo) as f32;
    for p in pixels.iter_mut() {
        let norm = ((*p as f32) - lo as f32) / span;
        *p = (norm.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
}

/// Atkinson error-diffusion dithering quantized onto `levels` grayscale steps (2..=255).
///
/// Atkinson diffuses `6/8` of quantization error, producing crisp, print-like highlights and
/// shadows well suited to 16-level e-ink screens.
pub fn dither_atkinson_levels(pixels: &mut [u8], width: usize, height: usize, levels: u8) {
    if width == 0 || height == 0 || pixels.len() < width * height {
        return;
    }
    let levels = levels.max(2);
    let step = 255.0 / (levels - 1) as f32;
    let mut buf: Vec<f32> = pixels.iter().map(|&p| p as f32).collect();

    let neighbors: [(isize, isize); 6] = [(1, 0), (2, 0), (-1, 1), (0, 1), (1, 1), (0, 2)];

    for y in 0..height {
        for x in 0..width {
            let idx = y * width + x;
            let old = buf[idx].clamp(0.0, 255.0);
            let q = (old / step).round() * step;
            let quantized = q.clamp(0.0, 255.0);
            let err = (old - quantized) / 8.0;
            buf[idx] = quantized;

            for (dx, dy) in neighbors {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx >= 0 && nx < width as isize && ny >= 0 && ny < height as isize {
                    let nidx = ny as usize * width + nx as usize;
                    buf[nidx] += err;
                }
            }
        }
    }

    for (dst, &src) in pixels.iter_mut().zip(buf.iter()) {
        *dst = src.round().clamp(0.0, 255.0) as u8;
    }
}

/// Axis-aligned framebuffer dirty rectangle with 4-byte aligned horizontal bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub struct DirtyRect {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

#[allow(dead_code)]
impl DirtyRect {
    pub fn union(self, other: Self) -> Self {
        let left = self.left.min(other.left);
        let top = self.top.min(other.top);
        let right = (self.left + self.width).max(other.left + other.width);
        let bottom = (self.top + self.height).max(other.top + other.height);
        Self {
            left,
            top,
            width: right - left,
            height: bottom - top,
        }
    }
}

/// Compute the minimal 4-byte-aligned bounding box covering all changed pixels between
/// two row-tight grayscale frames. Returns `None` when frames are identical.
#[allow(dead_code)]
pub fn compute_dirty_rect(
    prev: &[u8],
    curr: &[u8],
    width: usize,
    height: usize,
) -> Option<DirtyRect> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected = width * height;
    if prev.len() != expected || curr.len() != expected {
        return Some(DirtyRect {
            left: 0,
            top: 0,
            width,
            height,
        });
    }

    let mut min_x = width;
    let mut max_x = 0usize;
    let mut min_y = height;
    let mut max_y = 0usize;

    for y in 0..height {
        let start = y * width;
        let end = start + width;
        let prev_row = &prev[start..end];
        let curr_row = &curr[start..end];
        if prev_row == curr_row {
            continue;
        }
        let first = prev_row
            .iter()
            .zip(curr_row.iter())
            .position(|(a, b)| a != b);
        let last = prev_row
            .iter()
            .zip(curr_row.iter())
            .rposition(|(a, b)| a != b);
        if let (Some(lx), Some(rx)) = (first, last) {
            min_x = min_x.min(lx);
            max_x = max_x.max(rx);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }

    if min_y == height {
        return None;
    }

    let left = min_x & !3;
    let right = ((max_x + 4) & !3).min(width);
    Some(DirtyRect {
        left,
        top: min_y,
        width: right - left,
        height: max_y - min_y + 1,
    })
}

/// Composite an e-ink-friendly intermediate page-turn frame between `prev` and `next`.
///
/// - `PageTurnAnim::Curl`: lifts only the trailing corner (`~13%` area at `t = 0.5`) so untouched
///   pixels stay bit-identical to `prev`, letting Kindle's dirty-rect `DU` flush stay fast and
///   power-efficient.
/// - `PageTurnAnim::Slide`: sweeps a crisp vertical (portrait) or horizontal (landscape) paper
///   seam with a soft cast shadow across the underlying page.
#[allow(dead_code)]
pub fn compose_page_turn_frame(
    prev: &GrayCanvas,
    next: &GrayCanvas,
    style: crate::storage::PageTurnAnim,
    forward: bool,
    landscape: bool,
    inverted: bool,
    progress: f32,
) -> GrayCanvas {
    let w = prev.width();
    let h = prev.height();
    if style == crate::storage::PageTurnAnim::Off
        || w == 0
        || h == 0
        || w != next.width()
        || h != next.height()
        || progress <= 0.0
    {
        return prev.clone();
    }
    if progress >= 1.0 {
        return next.clone();
    }

    let t = progress.clamp(0.05, 0.95);
    let edge_ink: u8 = if inverted { 0xEE } else { 0x11 };
    let flap_base: u8 = if inverted { 0x22 } else { 0xF4 };
    let shade = |px: u8, factor: f32| -> u8 {
        if inverted {
            (255.0 - (255.0 - px as f32) * factor)
                .round()
                .clamp(0.0, 255.0) as u8
        } else {
            (px as f32 * factor).round().clamp(0.0, 255.0) as u8
        }
    };

    match style {
        crate::storage::PageTurnAnim::Off => prev.clone(),
        crate::storage::PageTurnAnim::Slide => {
            let mut out = prev.clone();
            if !landscape {
                let seam_x = if forward {
                    ((1.0 - t) * w as f32).round() as usize
                } else {
                    (t * w as f32).round() as usize
                }
                .min(w.saturating_sub(1));
                for y in 0..h {
                    for x in 0..w {
                        let from_next = if forward { x >= seam_x } else { x < seam_x };
                        let px = if from_next {
                            next.pixels[y * w + x]
                        } else {
                            prev.pixels[y * w + x]
                        };
                        let val = if x >= seam_x && x < seam_x.saturating_add(2) {
                            edge_ink
                        } else if x >= seam_x.saturating_add(2) && x < seam_x.saturating_add(20) {
                            let d = (x - (seam_x + 2)) as f32 / 18.0;
                            shade(px, 0.72 + 0.28 * d)
                        } else {
                            px
                        };
                        out.pixels[y * w + x] = val;
                    }
                }
            } else {
                let seam_y = if forward {
                    ((1.0 - t) * h as f32).round() as usize
                } else {
                    (t * h as f32).round() as usize
                }
                .min(h.saturating_sub(1));
                for y in 0..h {
                    let from_next = if forward { y >= seam_y } else { y < seam_y };
                    let is_edge = y >= seam_y && y < seam_y.saturating_add(2);
                    let in_shadow = y >= seam_y.saturating_add(2) && y < seam_y.saturating_add(20);
                    let shadow_f = if in_shadow {
                        0.72 + 0.28 * ((y - (seam_y + 2)) as f32 / 18.0)
                    } else {
                        1.0
                    };
                    for x in 0..w {
                        let px = if from_next {
                            next.pixels[y * w + x]
                        } else {
                            prev.pixels[y * w + x]
                        };
                        out.pixels[y * w + x] = if is_edge {
                            edge_ink
                        } else if in_shadow {
                            shade(px, shadow_f)
                        } else {
                            px
                        };
                    }
                }
            }
            out.quantize_16_levels();
            out
        }
        crate::storage::PageTurnAnim::Curl => {
            let mut out = prev.clone();
            let len = ((w.min(h) as f32) * (0.20 + 0.42 * t)).round() as usize;
            let len = len.max(12).min(w.min(h).saturating_sub(2));
            let outer = len.saturating_add(12);

            // Anchor corner matches physical bottom-right (portrait) or logical bottom-right (landscape).
            let (ax, ay) = match (landscape, forward) {
                (false, true) => (w - 1, h - 1),
                (false, false) => (0, h - 1),
                (true, true) => (0, h - 1),
                (true, false) => (0, 0),
            };
            let y_start = ay.saturating_sub(outer);
            let y_end = ay.saturating_add(outer).min(h - 1);
            let x_start = ax.saturating_sub(outer);
            let x_end = ax.saturating_add(outer).min(w - 1);

            for y in y_start..=y_end {
                let v = y.abs_diff(ay);
                for x in x_start..=x_end {
                    let u = x.abs_diff(ax);
                    if u > outer || v > outer {
                        continue;
                    }
                    let idx = y * w + x;
                    let sum = u + v;
                    if sum < len {
                        // Exposed incoming page triangle with soft drop shadow near fold crease.
                        let px = next.pixels[idx];
                        let dist = len - sum;
                        out.pixels[idx] = if dist < 14 {
                            shade(px, 0.70 + 0.30 * (dist as f32 / 14.0))
                        } else {
                            px
                        };
                    } else if u <= len && v <= len {
                        // Lifted paper-back flap triangle: crisp diagonal fold crease, delicate
                        // outer paper edges, and subtle crease shading near the fold line.
                        let on_crease = sum <= len.saturating_add(1);
                        let on_straight = u + 1 >= len || v + 1 >= len;
                        if on_crease {
                            out.pixels[idx] = edge_ink;
                        } else if on_straight {
                            out.pixels[idx] = if inverted { 0x88 } else { 0x66 };
                        } else {
                            let crease_dist = sum - len;
                            let f = if crease_dist < 42 {
                                0.87 + 0.13 * (crease_dist as f32 / 42.0)
                            } else {
                                1.0
                            };
                            out.pixels[idx] = shade(flap_base, f);
                        }
                    } else if (u > len && u <= len + 10 && v <= len)
                        || (v > len && v <= len + 10 && u <= len)
                    {
                        // Subtle cast shadow onto previous page outside the flap straight edges.
                        let d = if u > len { u - len } else { v - len };
                        let f = 0.80 + 0.20 * (d as f32 / 10.0);
                        out.pixels[idx] = shade(prev.pixels[idx], f);
                    }
                }
            }
            out.quantize_16_levels();
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_dimensions_match_kindle_voyage() {
        let canvas = GrayCanvas::new(0xFF);
        assert_eq!(canvas.width(), 1072);
        assert_eq!(canvas.height(), 1448);
        assert_eq!(canvas.as_slice().len(), 1072 * 1448);
        assert_eq!(canvas.get_pixel(0, 0), Some(0xFF));
        assert_eq!(canvas.get_pixel(1072, 0), None);
        assert_eq!(canvas.get_pixel(0, 1448), None);
    }

    #[test]
    fn out_of_bounds_set_pixel_is_ignored() {
        let mut canvas = GrayCanvas::with_size(8, 8, 255);
        canvas.set_pixel(8, 0, 0);
        canvas.set_pixel(0, 8, 0);
        canvas.set_pixel(999, 999, 0);
        assert!(canvas.as_slice().iter().all(|&p| p == 255));
    }

    #[test]
    fn draw_rect_outline_paints_edges_only() {
        let mut canvas = GrayCanvas::with_size(10, 10, 255);
        canvas.draw_rect_outline(2, 2, 6, 6, 1, 0);
        assert_eq!(canvas.get_pixel(2, 2), Some(0));
        assert_eq!(canvas.get_pixel(7, 7), Some(0));
        assert_eq!(canvas.get_pixel(4, 2), Some(0));
        assert_eq!(canvas.get_pixel(2, 4), Some(0));
        assert_eq!(canvas.get_pixel(4, 4), Some(255));
    }

    #[test]
    fn quantize_16_levels_snaps_palette() {
        let mut canvas = GrayCanvas::with_size(4, 1, 0);
        canvas.set_pixel(0, 0, 0x05);
        canvas.set_pixel(1, 0, 0x7A);
        canvas.set_pixel(2, 0, 0x8F);
        canvas.set_pixel(3, 0, 0xF0);
        canvas.quantize_16_levels();
        assert_eq!(canvas.as_slice(), &[0x00, 0x77, 0x88, 0xFF]);
    }

    #[test]
    fn blend_glyph_clips_and_applies_ink_gamma() {
        let mut neutral = GrayCanvas::with_size(4, 4, 255);
        let mut inked = GrayCanvas::with_size(4, 4, 255);
        let bitmap = [128u8, 255, 64, 128];

        neutral.blend_glyph(-1, -1, 2, 2, &bitmap, 1.0, 0);
        inked.blend_glyph(-1, -1, 2, 2, &bitmap, 1.5, 0);

        // Only bottom-right pixel (index 3, cov 128) lands at (0, 0).
        let p_neutral = neutral.get_pixel(0, 0).unwrap();
        let p_inked = inked.get_pixel(0, 0).unwrap();
        assert!(p_inked < p_neutral, "ink_gamma > 1.0 should darken strokes");
        assert_eq!(neutral.get_pixel(1, 0), Some(255));
        assert_eq!(neutral.get_pixel(0, 1), Some(255));
    }

    #[test]
    fn pgm_bytes_contains_valid_header_and_payload() {
        let canvas = GrayCanvas::with_size(4, 3, 128);
        let pgm = canvas.to_pgm_bytes();
        let expected_header = b"P5\n4 3\n255\n";
        assert!(pgm.starts_with(expected_header));
        assert_eq!(pgm.len(), expected_header.len() + 12);
        assert!(pgm[expected_header.len()..].iter().all(|&b| b == 128));
    }

    #[test]
    fn png_bytes_has_valid_signature() {
        let canvas = GrayCanvas::with_size(8, 6, 240);
        let png = canvas.to_png_bytes().expect("png encoding should succeed");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() > 24);
    }

    #[test]
    fn invert_flips_grayscale_values() {
        let mut canvas = GrayCanvas::from_gray_pixels(2, 1, vec![0, 200]);
        canvas.invert();
        assert_eq!(canvas.as_slice(), &[255, 55]);
    }

    #[test]
    fn scale_center_crop_preserves_dimensions_and_center() {
        // 4x2 wide image with bright center columns (x=1,2) and dark outer columns (x=0,3).
        let src = vec![0, 255, 255, 0, 0, 255, 255, 0];
        let out = scale_center_crop_gray(&src, 4, 2, 2, 2);
        assert_eq!(out.len(), 4);
        assert!(out.iter().all(|&p| p == 255));
    }

    #[test]
    fn stretch_contrast_expands_narrow_range() {
        let mut px = vec![100u8, 110, 120, 130, 140, 150];
        stretch_contrast(&mut px, 0.0, 1.0);
        assert_eq!(*px.first().unwrap(), 0);
        assert_eq!(*px.last().unwrap(), 255);
    }

    #[test]
    fn atkinson_dither_quantizes_to_expected_palette() {
        let mut px = (0..16).map(|i| (i * 17) as u8).collect::<Vec<_>>();
        dither_atkinson_levels(&mut px, 4, 4, 16);
        assert!(px.iter().all(|&v| v % 17 == 0));
    }

    #[test]
    fn styled_glyph_applies_faux_bold_and_italic_shear() {
        let bitmap = [200u8; 4];
        let mut plain = GrayCanvas::with_size(8, 8, 255);
        let mut bold = GrayCanvas::with_size(8, 8, 255);
        plain.blend_glyph_styled(2, 2, 2, 2, &bitmap, 1.0, 0, false, 0.0);
        bold.blend_glyph_styled(2, 2, 2, 2, &bitmap, 1.0, 0, true, 0.0);
        // Faux bold spills a second strike to x+1=4.
        assert_eq!(plain.get_pixel(4, 2), Some(255));
        assert!(bold.get_pixel(4, 2).unwrap() < 255);

        let mut sheared = GrayCanvas::with_size(12, 12, 255);
        let tall = [255u8; 8]; // 1x8 vertical stroke
        sheared.blend_glyph_styled(2, 2, 1, 8, &tall, 1.0, 0, false, 0.25);
        // Top pixel leans right while bottom pixel stays anchored at x=2.
        assert_eq!(sheared.get_pixel(2, 9), Some(0));
        assert!(sheared.get_pixel(4, 2).unwrap() < 255);
    }

    #[test]
    fn scale_fit_gray_preserves_aspect_ratio() {
        let src = vec![128u8; 200 * 100];
        let (w, h, out) = scale_fit_gray(&src, 200, 100, 100, 100);
        assert_eq!((w, h), (100, 50));
        assert_eq!(out.len(), 5000);

        let tall = vec![128u8; 100 * 200];
        let (tw, th, tout) = scale_fit_gray(&tall, 100, 200, 100, 100);
        assert_eq!((tw, th), (50, 100));
        assert_eq!(tout.len(), 5000);
    }

    #[test]
    fn auto_crop_white_margins_trims_borders_and_guards_sparse_pages() {
        let (w, h) = (100usize, 100usize);
        let mut page = vec![0xFFu8; w * h];
        // Content box x: 20..80, y: 20..80 (60% x 60%).
        for y in 20..80 {
            for x in 20..80 {
                page[y * w + x] = 0x20;
            }
        }
        let (cw, ch, cropped) = auto_crop_white_margins(&page, w, h);
        // Padding is (100/50)=2 on each side => 64x64.
        assert_eq!((cw, ch), (64, 64));
        assert_eq!(cropped.len(), 64 * 64);
        assert_eq!(cropped[0], 0xFF);
        assert_eq!(cropped[2 * cw + 2], 0x20);

        // Sparse page (small speck only < 35%) must NOT be cropped.
        let mut sparse = vec![0xFFu8; w * h];
        sparse[90 * w + 50] = 0x10;
        let (sw, sh, kept) = auto_crop_white_margins(&sparse, w, h);
        assert_eq!((sw, sh), (w, h));
        assert_eq!(kept.len(), w * h);
    }

    #[test]
    fn dirty_rect_none_for_identical_frames() {
        let frame = vec![0xFFu8; 32 * 24];
        assert_eq!(compute_dirty_rect(&frame, &frame, 32, 24), None);
        assert_eq!(compute_dirty_rect(&[], &[], 0, 0), None);
    }

    #[test]
    fn dirty_rect_bounds_and_aligns_partial_region() {
        let prev = vec![0xFFu8; 32 * 24];
        let mut curr = prev.clone();
        curr[5 * 32 + 7] = 0x00;
        curr[12 * 32 + 18] = 0x11;
        // min_x=7 -> 4, max_x=18 -> (22 & !3) = 20 -> width 16
        assert_eq!(
            compute_dirty_rect(&prev, &curr, 32, 24),
            Some(DirtyRect {
                left: 4,
                top: 5,
                width: 16,
                height: 8,
            })
        );
    }

    #[test]
    fn rotate_90_cw_swaps_dimensions_and_maps_corners() {
        let mut c = GrayCanvas::with_size(3, 2, 0xFF);
        c.set_pixel(0, 0, 0x10);
        c.set_pixel(2, 1, 0x20);
        let r = c.rotate_90_cw();
        assert_eq!((r.width(), r.height()), (2, 3));
        assert_eq!(r.get_pixel(1, 0), Some(0x10));
        assert_eq!(r.get_pixel(0, 2), Some(0x20));
    }

    #[test]
    fn page_turn_curl_keeps_dirty_rect_localized_to_corner() {
        let prev = GrayCanvas::with_size(200, 300, 0xFF);
        let next = GrayCanvas::with_size(200, 300, 0xCC);
        let mid = compose_page_turn_frame(
            &prev,
            &next,
            crate::storage::PageTurnAnim::Curl,
            true,
            false,
            false,
            0.5,
        );
        // Bottom-right corner reveals `next` (0xCC, shaded near crease).
        assert_eq!(mid.get_pixel(195, 295), Some(0xCC));
        // Top half stays untouched (bit-identical to `prev`).
        assert_eq!(mid.get_pixel(10, 10), Some(0xFF));
        let dirty = compute_dirty_rect(&prev.pixels, &mid.pixels, 200, 300).unwrap();
        assert!(dirty.top > 150);
        assert!(dirty.width * dirty.height < (200 * 300) / 4);
    }

    #[test]
    fn page_turn_slide_splits_prev_and_next_in_portrait_and_landscape() {
        let prev = GrayCanvas::with_size(200, 300, 0xFF);
        let next = GrayCanvas::with_size(200, 300, 0xAA);
        let p_mid = compose_page_turn_frame(
            &prev,
            &next,
            crate::storage::PageTurnAnim::Slide,
            true,
            false,
            false,
            0.5,
        );
        assert_eq!(p_mid.get_pixel(20, 150), Some(0xFF));
        assert_eq!(p_mid.get_pixel(180, 150), Some(0xAA));

        let l_mid = compose_page_turn_frame(
            &prev,
            &next,
            crate::storage::PageTurnAnim::Slide,
            true,
            true,
            false,
            0.5,
        );
        assert_eq!(l_mid.get_pixel(100, 20), Some(0xFF));
        assert_eq!(l_mid.get_pixel(100, 280), Some(0xAA));
    }

    #[test]
    fn dirty_rect_union_covers_fast_du_region_for_slide_settle() {
        let prev = GrayCanvas::with_size(200, 300, 0xFF);
        let next = GrayCanvas::with_size(200, 300, 0xAA);
        let mid = compose_page_turn_frame(
            &prev,
            &next,
            crate::storage::PageTurnAnim::Slide,
            true,
            false,
            false,
            0.5,
        );
        let dirty_fast = compute_dirty_rect(&prev.pixels, &mid.pixels, 200, 300).unwrap();
        let dirty_settle = compute_dirty_rect(&mid.pixels, &next.pixels, 200, 300).unwrap();
        // Right half was drawn during DU fast frame, so raw settle diff stops around seam.
        assert!(dirty_settle.width < 200);
        // Union with pending fast DU rect covers the entire 200×300 page for 16-level settle.
        let combined = dirty_fast.union(dirty_settle);
        assert_eq!(
            combined,
            DirtyRect {
                left: 0,
                top: 0,
                width: 200,
                height: 300,
            }
        );
    }
}
