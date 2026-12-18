//! Colour theme with optional Material-style derivation from cover art.
//!
//! The cover's dominant colour is boosted to a vivid accent, its relative
//! luminance is constrained so that both "accent as foreground on the dark
//! background" and "accent as button background with dark text" reach WCAG AA
//! contrast (>= 4.5:1). A hue-rotated accent2 and a tinted selection colour are
//! derived from the same source.

use ratatui::style::Color;

pub type Rgb = (u8, u8, u8);

pub const BG_RGB: Rgb = (15, 23, 42);
pub const PANEL_RGB: Rgb = (22, 31, 51);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub name: &'static str,
    pub follow_cover: bool,
    pub accent: Color,
    pub accent_rgb: Rgb,
    pub accent2: Color,
    pub accent2_rgb: Rgb,
    pub accent_fg: Color,
    pub accent_fg_rgb: Rgb,
    pub selection: Color,
    pub selection_rgb: Rgb,
}

impl Default for Theme {
    fn default() -> Self {
        Self::midnight()
    }
}

impl Theme {
    pub fn midnight() -> Self {
        let (accent, accent2, selection, fg) = ((56, 189, 248), (167, 139, 250), (30, 58, 95), (15, 23, 42));
        Self {
            name: "midnight",
            follow_cover: false,
            accent: to_color(accent),
            accent_rgb: accent,
            accent2: to_color(accent2),
            accent2_rgb: accent2,
            accent_fg: to_color(fg),
            accent_fg_rgb: fg,
            selection: to_color(selection),
            selection_rgb: selection,
        }
    }

    /// Derive a readable palette from a cover's dominant colour.
    pub fn from_cover(dominant: Rgb) -> Self {
        // 1) make the accent vivid (push saturation) and bring its relative
        //    luminance into a band where contrast with both the dark background
        //    and dark-on-accent text is comfortably >= 4.5:1.
        let vivid = vivid_rgb(dominant);
        let accent = fit_luminance(vivid, 0.27, 0.70);
        // 2) second accent: hue-shifted and readable as foreground on dark panels.
        let shifted = rotate_hue(accent, 48.0);
        let accent2 = fit_luminance(boost_saturation(shifted, 0.15), 0.30, 0.78);
        // 3) text drawn on top of accent-filled widgets: pick the higher-contrast
        //    of near-black and white, then nudge the accent if necessary.
        let dark_fg: Rgb = (15, 23, 42);
        let light_fg: Rgb = (248, 250, 252);
        let (mut accent, fg) = if contrast_ratio(accent, dark_fg) >= contrast_ratio(accent, light_fg) {
            (accent, dark_fg)
        } else {
            (accent, light_fg)
        };
        if contrast_ratio(accent, fg) < 4.5 {
            // extremely rare after the luminance fit; move away from fg until AA is met
            for _ in 0..24 {
                if contrast_ratio(accent, fg) >= 4.5 {
                    break;
                }
                accent = if relative_luminance(fg) > 0.5 {
                    scale_rgb(accent, 0.94)
                } else {
                    blend(accent, (255, 255, 255), 0.08)
                };
            }
        }
        // tinted panel colour that keeps light text readable
        let selection = blend(BG_RGB, accent, 0.30);
        Self {
            name: "cover",
            follow_cover: true,
            accent: to_color(accent),
            accent_rgb: accent,
            accent2: to_color(accent2),
            accent2_rgb: accent2,
            accent_fg: to_color(fg),
            accent_fg_rgb: fg,
            selection: to_color(selection),
            selection_rgb: selection,
        }
    }
}

pub fn to_color(c: Rgb) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

pub fn blend(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (x as f32 * (1.0 - t) + y as f32 * t).round().clamp(0.0, 255.0) as u8;
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

fn scale_rgb(c: Rgb, f: f32) -> Rgb {
    (
        (c.0 as f32 * f).clamp(0.0, 255.0).round() as u8,
        (c.1 as f32 * f).clamp(0.0, 255.0).round() as u8,
        (c.2 as f32 * f).clamp(0.0, 255.0).round() as u8,
    )
}

/// WCAG 2.x relative luminance of an sRGB colour.
pub fn relative_luminance(c: Rgb) -> f32 {
    fn lin(v: u8) -> f32 {
        let s = v as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

/// WCAG contrast ratio in [1, 21].
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Adjust brightness (mix toward white or black) until relative luminance is
/// within `[min_l, max_l]`.
pub fn fit_luminance(c: Rgb, min_l: f32, max_l: f32) -> Rgb {
    let mut out = c;
    let mut lum = relative_luminance(out);
    if lum < min_l {
        // mix toward white in small steps
        let mut t = 0.0f32;
        while lum < min_l && t < 1.0 {
            t = (t + 0.04).min(1.0);
            out = blend(c, (255, 255, 255), t);
            lum = relative_luminance(out);
        }
        // if still too dark (e.g. pure black input), use a grey with the minimum luminance
        if lum < min_l {
            let mut v = 0u8;
            while relative_luminance((v, v, v)) < min_l && v < 255 {
                v += 1;
            }
            out = (v, v, v);
        }
    } else if lum > max_l {
        let mut t = 0.0f32;
        while lum > max_l && t < 1.0 {
            t = (t + 0.04).min(1.0);
            out = blend(c, (0, 0, 0), t);
            lum = relative_luminance(out);
        }
        if lum > max_l {
            let mut v = 255u8;
            while relative_luminance((v, v, v)) > max_l && v > 0 {
                v -= 1;
            }
            out = (v, v, v);
        }
    }
    out
}

fn rgb_to_hsl(c: Rgb) -> (f32, f32, f32) {
    let (r, g, b) = (c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if (max - r).abs() < 1e-6 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgb {
    if s <= 1e-6 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return (v, v, v);
    }
    fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 1.0 / 2.0 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let h = h.rem_euclid(1.0);
    (
        (hue_to_rgb(p, q, h + 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8,
        (hue_to_rgb(p, q, h) * 255.0).round().clamp(0.0, 255.0) as u8,
        (hue_to_rgb(p, q, h - 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

pub fn rotate_hue(c: Rgb, degrees: f32) -> Rgb {
    let (h, s, l) = rgb_to_hsl(c);
    hsl_to_rgb(h + degrees / 360.0, s, l)
}

fn boost_saturation(c: Rgb, min_s: f32) -> Rgb {
    let (h, s, l) = rgb_to_hsl(c);
    hsl_to_rgb(h, s.max(min_s), l)
}

/// Make a washed-out cover average vivid enough to work as an accent.
fn vivid_rgb(c: Rgb) -> Rgb {
    let (h, s, l) = rgb_to_hsl(c);
    hsl_to_rgb(h, s.max(0.62), l.clamp(0.42, 0.62))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> Vec<Rgb> {
        vec![
            (0, 0, 0),
            (255, 255, 255),
            (20, 30, 80),      // very dark blue
            (250, 240, 180),   // pale yellow
            (220, 40, 60),     // red
            (40, 200, 90),     // green
            (120, 60, 200),    // purple
            (128, 128, 128),   // grey
            (255, 230, 0),     // bright yellow
        ]
    }

    #[test]
    fn midnight_palette_meets_wcag_aa() {
        let t = Theme::midnight();
        assert!(contrast_ratio(t.accent_rgb, BG_RGB) >= 4.5);
        assert!(contrast_ratio(t.accent_rgb, t.accent_fg_rgb) >= 4.5);
        assert!(contrast_ratio(t.accent2_rgb, BG_RGB) >= 4.5);
        assert!(contrast_ratio((226, 232, 240), t.selection_rgb) >= 4.5);
    }

    #[test]
    fn derived_themes_are_readable_for_any_cover_colour() {
        for c in samples() {
            let t = Theme::from_cover(c);
            assert!(t.follow_cover);
            let c1 = contrast_ratio(t.accent_rgb, BG_RGB);
            let c2 = contrast_ratio(t.accent_rgb, t.accent_fg_rgb);
            let c3 = contrast_ratio(t.accent2_rgb, BG_RGB);
            let c4 = contrast_ratio(t.accent2_rgb, PANEL_RGB);
            let c5 = contrast_ratio((226, 232, 240), t.selection_rgb);
            assert!(c1 >= 4.5, "accent on bg for {c:?}: {c1}");
            assert!(c2 >= 4.5, "fg on accent for {c:?}: {c2}");
            assert!(c3 >= 4.5, "accent2 on bg for {c:?}: {c3}");
            assert!(c4 >= 4.5, "accent2 on panel for {c:?}: {c4}");
            assert!(c5 >= 4.5, "text on selection for {c:?}: {c5}");
            assert_ne!(t.accent_rgb, t.selection_rgb);
        }
    }

    #[test]
    fn same_cover_is_deterministic_and_saturated_colours_stay_familiar() {
        let a = Theme::from_cover((220, 40, 60));
        let b = Theme::from_cover((220, 40, 60));
        assert_eq!(a, b);
        // a strong red stays reddish (red channel dominates)
        assert!(a.accent_rgb.0 > a.accent_rgb.1 && a.accent_rgb.0 > a.accent_rgb.2);
    }

    #[test]
    fn contrast_extremes() {
        assert!((contrast_ratio((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 0.01);
        assert!((contrast_ratio((50, 50, 50), (50, 50, 50)) - 1.0).abs() < 0.001);
    }
}
