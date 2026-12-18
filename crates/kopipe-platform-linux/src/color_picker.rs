use anyhow::{Context, Result};
use kopipe_core::{ColorPickerBackend, ColorValue, parse_color};
use std::process::Command;

#[derive(Debug, Default, Clone)]
pub struct HyprpickerBackend;

impl ColorPickerBackend for HyprpickerBackend {
    fn pick_color(&self) -> Result<Option<ColorValue>> {
        let output = Command::new("hyprpicker")
            .args(["-n"])
            .output()
            .context("run hyprpicker")?;
        if !output.status.success() {
            return Ok(None);
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let trimmed = stdout.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        Ok(parse_color(trimmed))
    }
}
