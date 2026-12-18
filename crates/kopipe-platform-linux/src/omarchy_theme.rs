use anyhow::Result;
use kopipe_core::ThemePalette;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn default_omarchy_colors_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join(".config")
            .join("omarchy")
            .join("current")
            .join("theme")
            .join("colors.toml"),
    )
}

pub fn load_omarchy_theme() -> ThemePalette {
    let Some(path) = default_omarchy_colors_path() else {
        return ThemePalette::default_dark();
    };
    load_omarchy_theme_from_path(&path).unwrap_or_else(|_| ThemePalette::default_dark())
}

pub fn load_omarchy_theme_from_path(path: &Path) -> Result<ThemePalette> {
    let content = std::fs::read_to_string(path)?;
    parse_omarchy_colors_toml(&content)
}

pub fn parse_omarchy_colors_toml(content: &str) -> Result<ThemePalette> {
    let map: BTreeMap<String, toml::Value> = toml::from_str(content)?;
    let fallback = ThemePalette::default_dark();

    let pick = |keys: &[&str], default: u32| -> u32 {
        for key in keys {
            if let Some(val) = map.get(*key).and_then(|v| v.as_str()) {
                if let Some(rgb) = parse_hex_rgb(val) {
                    return rgb;
                }
            }
        }
        default
    };

    let background = pick(&["background", "color0"], fallback.background);
    let foreground = pick(&["foreground", "color7"], fallback.foreground);
    let accent = pick(&["accent", "color4", "color6"], fallback.accent);
    let surface = pick(&["color0", "selection_background"], blend_rgb(background, foreground, 0.06));
    let muted = pick(&["color8"], blend_rgb(background, foreground, 0.55));
    let border = pick(&["color8", "selection_background"], blend_rgb(background, foreground, 0.22));
    let selection_bg = pick(&["selection_background", "color8"], blend_rgb(background, accent, 0.25));
    let selection_fg = pick(&["selection_foreground", "foreground"], foreground);

    Ok(ThemePalette {
        name: "omarchy".to_string(),
        background,
        surface,
        foreground,
        muted,
        accent,
        border,
        selection_bg,
        selection_fg,
    })
}

fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() == 6 {
        u32::from_str_radix(hex, 16).ok()
    } else if hex.len() == 8 {
        u32::from_str_radix(&hex[..6], 16).ok()
    } else {
        None
    }
}

fn blend_rgb(a: u32, b: u32, t: f32) -> u32 {
    let mix = |ca: u32, cb: u32| -> u32 {
        let fa = ca as f32;
        let fb = cb as f32;
        (fa + (fb - fa) * t).clamp(0.0, 255.0).round() as u32
    };
    let r = mix((a >> 16) & 0xff, (b >> 16) & 0xff);
    let g = mix((a >> 8) & 0xff, (b >> 8) & 0xff);
    let bl = mix(a & 0xff, b & 0xff);
    (r << 16) | (g << 8) | bl
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_omarchy_colors_toml() {
        let sample = r##"
accent = "#89b4fa"
cursor = "#f5e0dc"
foreground = "#cdd6f4"
background = "#1e1e2e"
selection_foreground = "#1e1e2e"
selection_background = "#f5e0dc"
color0 = "#45475a"
color8 = "#585b70"
"##;
        let palette = parse_omarchy_colors_toml(sample).expect("parse omarchy colors");
        assert_eq!(palette.background, 0x1e1e2e);
        assert_eq!(palette.foreground, 0xcdd6f4);
        assert_eq!(palette.accent, 0x89b4fa);
        assert_eq!(palette.border, 0x585b70);
    }
}
