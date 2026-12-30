//! Local desktop simulator backend (writes PNG or binary PGM frames for inspection).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::canvas::GrayCanvas;
use crate::hal::{Display, Haptic, RefreshMode};

pub const DEFAULT_PREVIEW_PATH: &str = "target/sim_preview.png";

pub struct SimDisplay {
    output_path: PathBuf,
}

impl SimDisplay {
    pub fn new(output_path: impl Into<PathBuf>) -> Self {
        Self {
            output_path: output_path.into(),
        }
    }

    #[allow(dead_code)]
    pub fn output_path(&self) -> &Path {
        &self.output_path
    }
}

impl Default for SimDisplay {
    fn default() -> Self {
        Self::new(DEFAULT_PREVIEW_PATH)
    }
}

impl Display for SimDisplay {
    fn flush(&mut self, canvas: &GrayCanvas, mode: RefreshMode) -> io::Result<()> {
        if let Some(parent) = self.output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let is_pgm = self
            .output_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("pgm"));
        let bytes = if is_pgm {
            canvas.to_pgm_bytes()
        } else {
            canvas.to_png_bytes()?
        };
        fs::write(&self.output_path, &bytes)?;
        println!(
            "[sim/display] flushed {}x{} ({} bytes, {:?}) -> {}",
            canvas.width(),
            canvas.height(),
            bytes.len(),
            mode,
            self.output_path.display()
        );
        Ok(())
    }
}

#[derive(Default)]
pub struct SimHaptic;

impl Haptic for SimHaptic {
    fn pulse(&mut self, duration_ms: u16) -> io::Result<()> {
        println!("[sim/haptic] pulse {duration_ms}ms");
        Ok(())
    }
}
