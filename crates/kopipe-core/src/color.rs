use crate::model::ColorValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorFormat {
    Hex,
    Rgb,
    Hsl,
    Oklch,
}

impl ColorFormat {
    pub const ALL: [ColorFormat; 4] = [Self::Hex, Self::Rgb, Self::Hsl, Self::Oklch];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hex => "HEX",
            Self::Rgb => "RGB",
            Self::Hsl => "HSL",
            Self::Oklch => "OKLCH",
        }
    }
}

impl ColorValue {
    pub fn to_rgb_css(&self) -> String {
        if self.a == u8::MAX {
            format!("rgb({}, {}, {})", self.r, self.g, self.b)
        } else {
            let alpha = self.a as f64 / 255.0;
            format!("rgba({}, {}, {}, {:.2})", self.r, self.g, self.b, alpha)
        }
    }

    pub fn to_hsl(&self) -> (f64, f64, f64) {
        let r = self.r as f64 / 255.0;
        let g = self.g as f64 / 255.0;
        let b = self.b as f64 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) / 2.0;
        let d = max - min;
        if d.abs() < 1e-9 {
            return (0.0, 0.0, l * 100.0);
        }
        let s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        let mut h = if (max - r).abs() < 1e-9 {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if (max - g).abs() < 1e-9 {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h *= 60.0;
        (h, s * 100.0, l * 100.0)
    }

    pub fn to_hsl_css(&self) -> String {
        let (h, s, l) = self.to_hsl();
        if self.a == u8::MAX {
            format!("hsl({}, {}%, {}%)", h.round() as i32, s.round() as i32, l.round() as i32)
        } else {
            let alpha = self.a as f64 / 255.0;
            format!(
                "hsla({}, {}%, {}%, {:.2})",
                h.round() as i32,
                s.round() as i32,
                l.round() as i32,
                alpha
            )
        }
    }

    /// Converts sRGB to OKLCH `(L, C, H_deg)` using Björn Ottosson's OKLab matrices.
    pub fn to_oklch(&self) -> (f64, f64, f64) {
        let r = srgb_to_linear(self.r as f64 / 255.0);
        let g = srgb_to_linear(self.g as f64 / 255.0);
        let b = srgb_to_linear(self.b as f64 / 255.0);

        let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
        let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
        let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;

        let l_ = l.cbrt();
        let m_ = m.cbrt();
        let s_ = s.cbrt();

        let big_l = 0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_;
        let a = 1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_;
        let b_lab = 0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_;

        let c = (a * a + b_lab * b_lab).sqrt();
        let mut h = b_lab.atan2(a).to_degrees();
        if h < 0.0 {
            h += 360.0;
        }
        if c < 1e-6 {
            h = 0.0;
        }
        (big_l.clamp(0.0, 1.0), c.max(0.0), h)
    }

    pub fn to_oklch_css(&self) -> String {
        let (l, c, h) = self.to_oklch();
        if self.a == u8::MAX {
            format!("oklch({l:.3} {c:.3} {h:.1})")
        } else {
            let alpha = self.a as f64 / 255.0;
            format!("oklch({l:.3} {c:.3} {h:.1} / {alpha:.2})")
        }
    }

    pub fn format_as(&self, fmt: ColorFormat) -> String {
        match fmt {
            ColorFormat::Hex => self.to_hex(),
            ColorFormat::Rgb => self.to_rgb_css(),
            ColorFormat::Hsl => self.to_hsl_css(),
            ColorFormat::Oklch => self.to_oklch_css(),
        }
    }

    pub fn to_u32_rgb(&self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    /// Adjusts Hue (`dh` degrees), Saturation (`ds` percentage points), and Lightness (`dl` percentage points).
    pub fn adjust_hsl(&self, dh: f64, ds: f64, dl: f64) -> Self {
        let (h, s, l) = self.to_hsl();
        let nh = (h + dh).rem_euclid(360.0);
        let ns = (s + ds).clamp(0.0, 100.0);
        let nl = (l + dl).clamp(0.0, 100.0);
        let css = format!("hsl({nh:.2}, {ns:.2}%, {nl:.2}%)");
        let mut out = parse_color(&css).unwrap_or_else(|| self.clone());
        out.a = self.a;
        out
    }
}

/// Parses `#RGB`, `#RRGGBB`, `#RRGGBBAA`, `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)`,
/// and `oklch(...)` CSS color strings.
pub fn parse_color(raw: &str) -> Option<ColorValue> {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = strip_fn(&lower, "rgb").or_else(|| strip_fn(&lower, "rgba")) {
        return parse_rgb_fn(inner);
    }
    if let Some(inner) = strip_fn(&lower, "hsl").or_else(|| strip_fn(&lower, "hsla")) {
        return parse_hsl_fn(inner);
    }
    if let Some(inner) = strip_fn(&lower, "oklch") {
        return parse_oklch_fn(inner);
    }
    None
}

fn strip_fn<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(name)?;
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    Some(inner.trim())
}

fn parse_hex(hex: &str) -> Option<ColorValue> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some(ColorValue { r, g, b, a: 255 })
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(ColorValue { r, g, b, a: 255 })
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some(ColorValue { r, g, b, a })
        }
        _ => None,
    }
}

fn split_color_args(inner: &str) -> Vec<&str> {
    inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .collect()
}

fn parse_alpha(tok: Option<&&str>) -> Option<u8> {
    let Some(t) = tok else {
        return Some(255);
    };
    let a = if let Some(pct) = t.strip_suffix('%') {
        pct.parse::<f64>().ok()? / 100.0
    } else {
        t.parse::<f64>().ok()?
    };
    Some((a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn parse_rgb_fn(inner: &str) -> Option<ColorValue> {
    let parts = split_color_args(inner);
    if parts.len() < 3 || parts.len() > 4 {
        return None;
    }
    let parse_chan = |s: &str| -> Option<u8> {
        if let Some(pct) = s.strip_suffix('%') {
            let v = pct.parse::<f64>().ok()?;
            Some((v.clamp(0.0, 100.0) * 2.55).round() as u8)
        } else {
            let v = s.parse::<f64>().ok()?;
            Some(v.clamp(0.0, 255.0).round() as u8)
        }
    };
    let r = parse_chan(parts[0])?;
    let g = parse_chan(parts[1])?;
    let b = parse_chan(parts[2])?;
    let a = parse_alpha(parts.get(3))?;
    Some(ColorValue { r, g, b, a })
}

fn parse_hsl_fn(inner: &str) -> Option<ColorValue> {
    let parts = split_color_args(inner);
    if parts.len() < 3 || parts.len() > 4 {
        return None;
    }
    let h_str = parts[0].strip_suffix("deg").unwrap_or(parts[0]);
    let h = h_str.parse::<f64>().ok()?.rem_euclid(360.0);
    let s = parts[1].strip_suffix('%')?.parse::<f64>().ok()?.clamp(0.0, 100.0) / 100.0;
    let l = parts[2].strip_suffix('%')?.parse::<f64>().ok()?.clamp(0.0, 100.0) / 100.0;
    let a = parse_alpha(parts.get(3))?;

    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    Some(ColorValue {
        r: ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        g: ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        b: ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        a,
    })
}

fn parse_oklch_fn(inner: &str) -> Option<ColorValue> {
    let parts = split_color_args(inner);
    if parts.len() < 3 || parts.len() > 4 {
        return None;
    }
    let big_l = if let Some(pct) = parts[0].strip_suffix('%') {
        pct.parse::<f64>().ok()? / 100.0
    } else {
        parts[0].parse::<f64>().ok()?
    };
    let c = parts[1].parse::<f64>().ok()?;
    let h_deg = parts[2]
        .strip_suffix("deg")
        .unwrap_or(parts[2])
        .parse::<f64>()
        .ok()?;
    let a_alpha = parse_alpha(parts.get(3))?;

    let h_rad = h_deg.to_radians();
    let a = c * h_rad.cos();
    let b_lab = c * h_rad.sin();

    let l_ = big_l + 0.3963377774 * a + 0.2158037573 * b_lab;
    let m_ = big_l - 0.1055613458 * a - 0.0638541728 * b_lab;
    let s_ = big_l - 0.0894841775 * a - 1.2914855480 * b_lab;

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    let r_lin = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    let g_lin = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    let b_lin = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;

    Some(ColorValue {
        r: (linear_to_srgb(r_lin) * 255.0).round().clamp(0.0, 255.0) as u8,
        g: (linear_to_srgb(g_lin) * 255.0).round().clamp(0.0, 255.0) as u8,
        b: (linear_to_srgb(b_lin) * 255.0).round().clamp(0.0, 255.0) as u8,
        a: a_alpha,
    })
}

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f64) -> f64 {
    let clamped = c.clamp(0.0, 1.0);
    if clamped <= 0.0031308 {
        12.92 * clamped
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_rgb_hsl_and_oklch() {
        let hex = parse_color("#89B4FA").expect("parse hex");
        assert_eq!(hex, ColorValue { r: 137, g: 180, b: 250, a: 255 });
        assert_eq!(hex.to_rgb_css(), "rgb(137, 180, 250)");

        let rgb = parse_color("rgb(137, 180, 250)").expect("parse rgb");
        assert_eq!(rgb, hex);

        let hsl_css = hex.to_hsl_css();
        let hsl = parse_color(&hsl_css).expect("parse hsl");
        assert!((hsl.r as i32 - hex.r as i32).abs() <= 2);
        assert!((hsl.g as i32 - hex.g as i32).abs() <= 2);
        assert!((hsl.b as i32 - hex.b as i32).abs() <= 2);

        let oklch_css = hex.to_oklch_css();
        let oklch = parse_color(&oklch_css).expect("parse oklch");
        assert!((oklch.r as i32 - hex.r as i32).abs() <= 2);
        assert!((oklch.g as i32 - hex.g as i32).abs() <= 2);
        assert!((oklch.b as i32 - hex.b as i32).abs() <= 2);
    }

    #[test]
    fn rejects_non_color_strings() {
        assert!(parse_color("hello world").is_none());
        assert!(parse_color("#12345").is_none());
    }

    #[test]
    fn adjusts_hsl_lightness_and_hue() {
        let base = parse_color("#3366CC").unwrap();
        let lighter = base.adjust_hsl(0.0, 0.0, 15.0);
        assert!(lighter.to_hsl().2 > base.to_hsl().2 + 10.0);
        let shifted = base.adjust_hsl(30.0, 0.0, 0.0);
        assert!((shifted.to_hsl().0 - (base.to_hsl().0 + 30.0).rem_euclid(360.0)).abs() < 2.0);
    }
}
