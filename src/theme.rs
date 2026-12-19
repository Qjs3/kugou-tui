//! Material Design 3 style dynamic colour theme.
//!
//! `Theme::midnight()` keeps the original fixed dark palette. `Theme::from_cover`
//! derives a full MD3-like tonal scheme from the cover's dominant colour using
//! CIELAB tonal palettes (primary / secondary / tertiary / neutral / error):
//! every surface (background, panels, elevated panels, borders, hover/selection),
//! typography colour, semantic colour and accent is tinted consistently, not
//! just the accent colour.

use std::cell::RefCell;

use ratatui::style::Color;
use serde::{Deserialize, Serialize};

pub type Rgb = (u8, u8, u8);

pub const BG_RGB: Rgb = (15, 23, 42);
pub const PANEL_RGB: Rgb = (22, 31, 51);
/// Bump when the dynamic cover palette algorithm changes so cached palettes
/// from older versions are discarded on startup.
pub const THEME_PALETTE_VERSION: u32 = 3;

/// Serializable snapshot of a fully derived palette so dynamic cover themes can
/// be restored instantly on the next launch (avoiding a flash of midnight).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeCache {
    pub name: String,
    pub follow_cover: bool,
    pub accent: Rgb,
    pub accent2: Rgb,
    pub accent_fg: Rgb,
    pub selection: Rgb,
    pub bg: Rgb,
    pub panel: Rgb,
    pub panel_hi: Rgb,
    pub border: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub dim: Rgb,
    pub good: Rgb,
    pub warn: Rgb,
    pub error: Rgb,
    pub error_container: Rgb,
    pub pink: Rgb,
    pub hover: Rgb,
    pub sel: Rgb,
}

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

    // Full MD3-style role palette used across the whole interface.
    pub bg: Color,
    pub bg_rgb: Rgb,
    pub panel: Color,
    pub panel_rgb: Rgb,
    pub panel_hi: Color,
    pub panel_hi_rgb: Rgb,
    pub border: Color,
    pub border_rgb: Rgb,
    pub text: Color,
    pub text_rgb: Rgb,
    pub muted: Color,
    pub muted_rgb: Rgb,
    pub dim: Color,
    pub dim_rgb: Rgb,
    pub good: Color,
    pub good_rgb: Rgb,
    pub warn: Color,
    pub warn_rgb: Rgb,
    pub error: Color,
    pub error_rgb: Rgb,
    pub error_container: Color,
    pub error_container_rgb: Rgb,
    pub pink: Color,
    pub pink_rgb: Rgb,
    pub hover: Color,
    pub hover_rgb: Rgb,
    pub sel: Color,
    pub sel_rgb: Rgb,
}

thread_local! {
    static ACTIVE_THEME: RefCell<Theme> = RefCell::new(Theme::midnight());
}

/// Set the palette used by UI helpers for the current frame.
pub fn set_active_theme(theme: Theme) {
    ACTIVE_THEME.with(|cell| *cell.borrow_mut() = theme);
}

/// Palette active for the current render (defaults to midnight).
pub fn active_theme() -> Theme {
    ACTIVE_THEME.with(|cell| *cell.borrow())
}

impl Default for Theme {
    fn default() -> Self {
        Self::midnight()
    }
}

impl Theme {
    pub fn midnight() -> Self {
        let (accent, accent2, selection, fg) = ((56, 189, 248), (167, 139, 250), (30, 58, 95), (15, 23, 42));
        let bg = BG_RGB;
        let panel = PANEL_RGB;
        let panel_hi = (30, 41, 59);
        let border = (51, 65, 85);
        let text = (226, 232, 240);
        let muted = (148, 163, 184);
        let dim = (100, 116, 139);
        let good = (74, 222, 128);
        let warn = (251, 191, 36);
        let error = (248, 113, 113);
        let error_container = (127, 29, 29);
        let pink = (244, 114, 182);
        let hover = (32, 45, 68);
        let sel = (30, 58, 95);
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
            bg: to_color(bg),
            bg_rgb: bg,
            panel: to_color(panel),
            panel_rgb: panel,
            panel_hi: to_color(panel_hi),
            panel_hi_rgb: panel_hi,
            border: to_color(border),
            border_rgb: border,
            text: to_color(text),
            text_rgb: text,
            muted: to_color(muted),
            muted_rgb: muted,
            dim: to_color(dim),
            dim_rgb: dim,
            good: to_color(good),
            good_rgb: good,
            warn: to_color(warn),
            warn_rgb: warn,
            error: to_color(error),
            error_rgb: error,
            error_container: to_color(error_container),
            error_container_rgb: error_container,
            pink: to_color(pink),
            pink_rgb: pink,
            hover: to_color(hover),
            hover_rgb: hover,
            sel: to_color(sel),
            sel_rgb: sel,
        }
    }

    /// Serializable snapshot of the RGB roles of this theme.
    pub fn to_cache(&self) -> ThemeCache {
        ThemeCache {
            name: self.name.to_string(),
            follow_cover: self.follow_cover,
            accent: self.accent_rgb,
            accent2: self.accent2_rgb,
            accent_fg: self.accent_fg_rgb,
            selection: self.selection_rgb,
            bg: self.bg_rgb,
            panel: self.panel_rgb,
            panel_hi: self.panel_hi_rgb,
            border: self.border_rgb,
            text: self.text_rgb,
            muted: self.muted_rgb,
            dim: self.dim_rgb,
            good: self.good_rgb,
            warn: self.warn_rgb,
            error: self.error_rgb,
            error_container: self.error_container_rgb,
            pink: self.pink_rgb,
            hover: self.hover_rgb,
            sel: self.sel_rgb,
        }
    }

    pub fn from_cache(c: &ThemeCache) -> Self {
        Self {
            name: match c.name.as_str() {
                "terminal16" => "terminal16",
                "terminal256" => "terminal256",
                "midnight" => "midnight",
                _ => "cover",
            },
            follow_cover: c.follow_cover,
            accent: to_color(c.accent),
            accent_rgb: c.accent,
            accent2: to_color(c.accent2),
            accent2_rgb: c.accent2,
            accent_fg: to_color(c.accent_fg),
            accent_fg_rgb: c.accent_fg,
            selection: to_color(c.selection),
            selection_rgb: c.selection,
            bg: to_color(c.bg),
            bg_rgb: c.bg,
            panel: to_color(c.panel),
            panel_rgb: c.panel,
            panel_hi: to_color(c.panel_hi),
            panel_hi_rgb: c.panel_hi,
            border: to_color(c.border),
            border_rgb: c.border,
            text: to_color(c.text),
            text_rgb: c.text,
            muted: to_color(c.muted),
            muted_rgb: c.muted,
            dim: to_color(c.dim),
            dim_rgb: c.dim,
            good: to_color(c.good),
            good_rgb: c.good,
            warn: to_color(c.warn),
            warn_rgb: c.warn,
            error: to_color(c.error),
            error_rgb: c.error,
            error_container: to_color(c.error_container),
            error_container_rgb: c.error_container,
            pink: to_color(c.pink),
            pink_rgb: c.pink,
            hover: to_color(c.hover),
            hover_rgb: c.hover,
            sel: to_color(c.sel),
            sel_rgb: c.sel,
        }
    }

    fn from_palette(
        name: &'static str,
        follow_cover: bool,
        bg: Color,
        panel: Color,
        panel_hi: Color,
        border: Color,
        text: Color,
        muted: Color,
        dim: Color,
        good: Color,
        warn: Color,
        error: Color,
        error_container: Color,
        pink: Color,
        hover: Color,
        sel: Color,
        accent: Color,
        accent2: Color,
        accent_fg: Color,
        selection: Color,
    ) -> Self {
        // Approximate RGBs (only used by tooltips/contrast helpers; actual
        // rendering uses the terminal-palette Color variants directly).
        let rgb_of = |c: Color| -> Rgb {
            match c {
                Color::Black => (0, 0, 0),
                Color::Red => (205, 49, 49),
                Color::Green => (13, 188, 121),
                Color::Yellow => (229, 229, 16),
                Color::Blue => (36, 114, 200),
                Color::Magenta => (188, 63, 188),
                Color::Cyan => (17, 168, 205),
                Color::Gray => (130, 130, 130),
                Color::DarkGray => (80, 80, 80),
                Color::LightRed => (255, 80, 80),
                Color::LightGreen => (35, 209, 139),
                Color::LightYellow => (245, 245, 67),
                Color::LightBlue => (59, 142, 234),
                Color::LightMagenta => (214, 112, 214),
                Color::LightCyan => (41, 184, 219),
                Color::White => (229, 229, 229),
                Color::Indexed(i) => indexed_rgb(i),
                _ => (128, 128, 128),
            }
        };
        let selection_rgb = rgb_of(selection);
        Self {
            name,
            follow_cover,
            accent,
            accent_rgb: rgb_of(accent),
            accent2,
            accent2_rgb: rgb_of(accent2),
            accent_fg,
            accent_fg_rgb: rgb_of(accent_fg),
            selection,
            selection_rgb,
            bg,
            bg_rgb: rgb_of(bg),
            panel,
            panel_rgb: rgb_of(panel),
            panel_hi,
            panel_hi_rgb: rgb_of(panel_hi),
            border,
            border_rgb: rgb_of(border),
            text,
            text_rgb: rgb_of(text),
            muted,
            muted_rgb: rgb_of(muted),
            dim,
            dim_rgb: rgb_of(dim),
            good,
            good_rgb: rgb_of(good),
            warn,
            warn_rgb: rgb_of(warn),
            error,
            error_rgb: rgb_of(error),
            error_container,
            error_container_rgb: rgb_of(error_container),
            pink,
            pink_rgb: rgb_of(pink),
            hover,
            hover_rgb: rgb_of(hover),
            sel,
            sel_rgb: rgb_of(sel),
        }
    }

    /// Theme using only the terminal's 16-colour ANSI palette (0–15 / named
    /// ANSI colours), so it follows the terminal colour scheme.
    pub fn terminal16() -> Self {
        Self::from_palette(
            "terminal16",
            false,
            Color::Black,
            Color::Black,
            Color::DarkGray,
            Color::Blue,
            Color::White,
            Color::Gray,
            Color::DarkGray,
            Color::LightGreen,
            Color::LightYellow,
            Color::LightRed,
            Color::Red,
            Color::LightMagenta,
            Color::DarkGray,
            Color::Blue,
            Color::LightCyan,
            Color::LightMagenta,
            Color::Black,
            Color::Blue,
        )
    }

    /// Theme using the terminal's 256-colour xterm palette (`Color::Indexed`),
    /// so it inherits the terminal's 256-colour scheme.
    pub fn terminal256() -> Self {
        Self::from_palette(
            "terminal256",
            false,
            Color::Indexed(233),
            Color::Indexed(235),
            Color::Indexed(238),
            Color::Indexed(240),
            Color::Indexed(252),
            Color::Indexed(246),
            Color::Indexed(242),
            Color::Indexed(114),
            Color::Indexed(221),
            Color::Indexed(203),
            Color::Indexed(52),
            Color::Indexed(213),
            Color::Indexed(239),
            Color::Indexed(24),
            Color::Indexed(75),
            Color::Indexed(141),
            Color::Indexed(233),
            Color::Indexed(24),
        )
    }

    /// Derive a full Material Design 3-like dark tonal scheme from the cover's
    /// dominant colour (CIELAB tonal palettes; primary / tertiary / neutral /
    /// neutral-variant / error roles mapped to dark-theme tones).
    pub fn from_cover(dominant: Rgb) -> Self {
        let (_, la, lb) = rgb_to_lab(dominant);
        let seed_chroma = (la * la + lb * lb).sqrt();
        // Grayscale / black-and-white / near-neutral covers must stay neutral:
        // never invent a blue fallback hue. The chroma also scales with the
        // seed's saturation so muted covers do not turn into vivid blue themes.
        let neutral = seed_chroma < 4.0;
        let hue = if neutral { 0.0 } else { lb.atan2(la).to_degrees() };
        let strength = if neutral { 0.0 } else { ((seed_chroma - 4.0) / 20.0).clamp(0.0, 1.0) };

        // MD3-style tonal palettes: vivid accents (high chroma, slightly deeper
        // tone) follow the seed hue while surfaces keep only a faint seed tint
        // so photos and neutral covers never turn into a blue cast.
        let primary_c = if neutral { 0.0 } else { 18.0 + 46.0 * strength };
        let secondary_c = if neutral { 0.0 } else { 10.0 + 20.0 * strength };
        let tertiary_c = if neutral { 0.0 } else { 14.0 + 32.0 * strength };
        let neutral_c = if neutral { 0.0 } else { 0.3 + 2.7 * strength };
        let nv_c = if neutral { 0.0 } else { 0.8 + 4.2 * strength };

        let primary = tone(hue, primary_c, if neutral { 90.0 } else { 70.0 });
        let on_primary = tone(hue, primary_c, if neutral { 15.0 } else { 18.0 });
        let primary_container = tone(hue, primary_c, 30.0);
        let tertiary = tone(hue + 45.0, tertiary_c, if neutral { 90.0 } else { 70.0 });
        let secondary = tone(hue + 6.0, secondary_c, 80.0);

        // Dark scheme surfaces: neutral tones 6/10/15 with a subtle seed tint.
        let bg = tone(hue, neutral_c, 6.0);
        let panel = tone(hue, neutral_c, 10.0);
        let panel_hi = tone(hue, neutral_c, 15.0);
        let hover = tone(hue, nv_c, 20.0);
        let border = tone(hue, nv_c, 30.0);
        let text = tone(hue, neutral_c, 92.0);
        let muted = tone(hue, nv_c, 80.0);
        let dim = tone(hue, nv_c, 60.0);

        let good = tone(145.0, 36.0, 80.0);
        let warn = tone(80.0, 58.0, 80.0);
        let error = tone(28.0, 68.0, 80.0);
        let error_container = tone(28.0, 68.0, 30.0);

        Self {
            name: "cover",
            follow_cover: true,
            accent: to_color(primary),
            accent_rgb: primary,
            accent2: to_color(tertiary),
            accent2_rgb: tertiary,
            accent_fg: to_color(on_primary),
            accent_fg_rgb: on_primary,
            selection: to_color(primary_container),
            selection_rgb: primary_container,
            bg: to_color(bg),
            bg_rgb: bg,
            panel: to_color(panel),
            panel_rgb: panel,
            panel_hi: to_color(panel_hi),
            panel_hi_rgb: panel_hi,
            border: to_color(border),
            border_rgb: border,
            text: to_color(text),
            text_rgb: text,
            muted: to_color(muted),
            muted_rgb: muted,
            dim: to_color(dim),
            dim_rgb: dim,
            good: to_color(good),
            good_rgb: good,
            warn: to_color(warn),
            warn_rgb: warn,
            error: to_color(error),
            error_rgb: error,
            error_container: to_color(error_container),
            error_container_rgb: error_container,
            pink: to_color(secondary),
            pink_rgb: secondary,
            hover: to_color(hover),
            hover_rgb: hover,
            sel: to_color(primary_container),
            sel_rgb: primary_container,
        }
    }
}

fn indexed_rgb(i: u8) -> Rgb {
    // Standard xterm 256-colour approximation for metadata/contrast helpers.
    match i {
        0 => (0, 0, 0),
        1 => (205, 49, 49),
        2 => (13, 188, 121),
        3 => (229, 229, 16),
        4 => (36, 114, 200),
        5 => (188, 63, 188),
        6 => (17, 168, 205),
        7 => (229, 229, 229),
        8 => (80, 80, 80),
        9 => (255, 80, 80),
        10 => (35, 209, 139),
        11 => (245, 245, 67),
        12 => (59, 142, 234),
        13 => (214, 112, 214),
        14 => (41, 184, 219),
        15 => (255, 255, 255),
        16..=231 => {
            let i = i - 16;
            let r = i / 36;
            let g = (i % 36) / 6;
            let b = i % 6;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            (level(r), level(g), level(b))
        }
        232..=255 => {
            let v = 8 + (i - 232) * 10;
            (v, v, v)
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

// ---------------------------------------------------------------------------
// WCAG luminance / contrast
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// CIELAB tonal palette (D65) — used for MD3-style dynamic colour roles
// ---------------------------------------------------------------------------

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

fn rgb_to_lab(c: Rgb) -> (f32, f32, f32) {
    let r = srgb_to_linear(c.0 as f32 / 255.0);
    let g = srgb_to_linear(c.1 as f32 / 255.0);
    let b = srgb_to_linear(c.2 as f32 / 255.0);
    let x = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b;
    let f = |t: f32| -> f32 {
        let e = 216.0 / 24389.0;
        let k = 24389.0 / 27.0;
        if t > e { t.cbrt() } else { (k * t + 16.0) / 116.0 }
    };
    let fx = f(x / 0.95047);
    let fy = f(y / 1.0);
    let fz = f(z / 1.08883);
    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

fn lab_to_linear_rgb(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let finv = |t: f32| -> f32 {
        let d = 6.0 / 29.0;
        if t > d { t * t * t } else { 3.0 * d * d * (t - 4.0 / 29.0) }
    };
    let x = 0.95047 * finv(fx);
    let y = 1.0 * finv(fy);
    let z = 1.08883 * finv(fz);
    let r = 3.2404542 * x - 1.5371385 * y - 0.4985314 * z;
    let g = -0.9692660 * x + 1.8760108 * y + 0.0415560 * z;
    let bl = 0.0556434 * x - 0.2040259 * y + 1.0572252 * z;
    (r, g, bl)
}

fn tone(hue_deg: f32, chroma: f32, l: f32) -> Rgb {
    let rad = hue_deg.to_radians();
    let a = chroma * rad.cos();
    let b = chroma * rad.sin();
    let in_gamut = |scale: f32| -> Option<Rgb> {
        let (r, g, bl) = lab_to_linear_rgb(l, a * scale, b * scale);
        let eps = 1e-4;
        if r >= -eps && r <= 1.0 + eps && g >= -eps && g <= 1.0 + eps && bl >= -eps && bl <= 1.0 + eps {
            Some((linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(bl)))
        } else {
            None
        }
    };
    if let Some(c) = in_gamut(1.0) {
        return c;
    }
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..14 {
        let mid = (lo + hi) / 2.0;
        if in_gamut(mid).is_some() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    in_gamut(lo).unwrap_or((128, 128, 128))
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
        assert_eq!(t.bg_rgb, BG_RGB);
        assert_eq!(t.panel_rgb, PANEL_RGB);
        assert!(contrast_ratio(t.accent_rgb, BG_RGB) >= 4.5);
        assert!(contrast_ratio(t.accent_rgb, t.accent_fg_rgb) >= 4.5);
        assert!(contrast_ratio(t.accent2_rgb, BG_RGB) >= 4.5);
        assert!(contrast_ratio((226, 232, 240), t.selection_rgb) >= 4.5);
        assert!(contrast_ratio(t.text_rgb, t.bg_rgb) >= 4.5);
        assert!(contrast_ratio(t.text_rgb, t.panel_rgb) >= 4.5);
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
            // Whole-interface MD3 roles are usable on the derived surfaces.
            assert!(contrast_ratio(t.text_rgb, t.bg_rgb) >= 4.5, "text on bg for {c:?}");
            assert!(contrast_ratio(t.text_rgb, t.panel_rgb) >= 4.5, "text on panel for {c:?}");
            assert!(contrast_ratio(t.muted_rgb, t.panel_rgb) >= 4.5, "muted on panel for {c:?}");
            assert!(contrast_ratio(t.accent_rgb, t.panel_rgb) >= 4.5, "accent on panel for {c:?}");
            assert!(contrast_ratio(t.error_rgb, t.panel_rgb) >= 3.0, "error on panel for {c:?}");
            assert_ne!(t.bg_rgb, t.panel_rgb);
            assert_ne!(t.panel_rgb, t.panel_hi_rgb);
            assert_ne!(t.panel_rgb, t.border_rgb);
        }
    }

    #[test]
    fn grayscale_and_low_chroma_covers_produce_neutral_not_blue_themes() {
        for seed in [(0, 0, 0), (10, 10, 10), (128, 128, 128), (165, 163, 162), (245, 245, 245)] {
            let t = Theme::from_cover(seed);
            // Every neutral surface/accent role should be (near-)achromatic,
            // and in particular never blue-dominated.
            for (name, c) in [
                ("bg", t.bg_rgb),
                ("panel", t.panel_rgb),
                ("panel_hi", t.panel_hi_rgb),
                ("border", t.border_rgb),
                ("accent", t.accent_rgb),
                ("accent2", t.accent2_rgb),
                ("selection", t.selection_rgb),
            ] {
                let max = c.0.max(c.1).max(c.2) as i32;
                let min = c.0.min(c.1).min(c.2) as i32;
                assert!(max - min <= 4, "{name} for seed {seed:?} should be neutral, got {c:?}");
                assert!(c.2 <= c.0.max(c.1) + 2, "{name} for seed {seed:?} must not lean blue: {c:?}");
            }
            assert!(contrast_ratio(t.accent_rgb, t.bg_rgb) >= 4.5);
            assert!(contrast_ratio(t.text_rgb, t.bg_rgb) >= 4.5);
        }
        // A muted warm cover stays warm / low-chroma instead of becoming blue.
        let warm = Theme::from_cover((138, 123, 115));
        assert!(warm.accent_rgb.0 >= warm.accent_rgb.2, "warm muted cover accent: {:?}", warm.accent_rgb);
        assert!(warm.bg_rgb.0 >= warm.bg_rgb.2, "warm muted cover bg: {:?}", warm.bg_rgb);
    }

    #[test]
    fn saturated_covers_produce_vivid_accents() {
        for seed in [(220, 40, 60), (40, 200, 90), (40, 80, 220), (202, 118, 12)] {
            let t = Theme::from_cover(seed);
            let (_, a, b) = rgb_to_lab(t.accent_rgb);
            let chroma = (a * a + b * b).sqrt();
            assert!(chroma >= 40.0, "accent for {seed:?} should be vivid, got {chroma} ({:?})", t.accent_rgb);
            let (_, ta, tb) = rgb_to_lab(t.accent2_rgb);
            assert!((ta * ta + tb * tb).sqrt() >= 25.0, "accent2 should also be colourful for {seed:?}");
        }
    }

    #[test]
    fn dynamic_theme_tints_the_whole_interface_not_only_accent() {
        let red = Theme::from_cover((220, 40, 60));
        let blue = Theme::from_cover((40, 80, 220));
        // Surfaces and text roles all vary with the seed colour.
        assert_ne!(red.bg_rgb, blue.bg_rgb);
        assert_ne!(red.panel_rgb, blue.panel_rgb);
        assert_ne!(red.panel_hi_rgb, blue.panel_hi_rgb);
        assert_ne!(red.border_rgb, blue.border_rgb);
        assert_ne!(red.hover_rgb, blue.hover_rgb);
        // Dynamic surfaces are no longer the fixed midnight slate.
        assert_ne!(red.bg_rgb, BG_RGB);
        assert_ne!(red.panel_rgb, PANEL_RGB);
        // Red seed yields visibly warm surfaces (red channel > blue channel).
        assert!(red.bg_rgb.0 > red.bg_rgb.2, "red-tinted bg: {:?}", red.bg_rgb);
        assert!(blue.bg_rgb.2 > blue.bg_rgb.0, "blue-tinted bg: {:?}", blue.bg_rgb);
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
    fn active_theme_is_thread_local_and_switchable() {
        set_active_theme(Theme::midnight());
        assert_eq!(active_theme().name, "midnight");
        let t = Theme::from_cover((220, 40, 60));
        set_active_theme(t);
        assert_eq!(active_theme(), t);
        set_active_theme(Theme::midnight());
    }

    #[test]
    fn terminal_palette_themes_use_16_and_256_colours_and_roundtrip_cache() {
        let t16 = Theme::terminal16();
        assert_eq!(t16.name, "terminal16");
        assert_eq!(t16.bg, Color::Black);
        assert_eq!(t16.text, Color::White);
        assert_eq!(t16.accent, Color::LightCyan);
        assert_eq!(t16.accent2, Color::LightMagenta);
        assert!(!t16.follow_cover);
        let t256 = Theme::terminal256();
        assert_eq!(t256.name, "terminal256");
        for c in [t256.bg, t256.panel, t256.panel_hi, t256.border, t256.text, t256.muted, t256.dim, t256.accent, t256.accent2, t256.accent_fg, t256.selection, t256.hover, t256.error, t256.good, t256.warn] {
            assert!(matches!(c, Color::Indexed(_)), "terminal256 must only use indexed palette colours, got {c:?}");
        }
        assert!(!t256.follow_cover);
        // Dynamic cover palettes roundtrip through the cache exactly.
        let cover = Theme::from_cover((220, 40, 60));
        let cache = cover.to_cache();
        assert_eq!(Theme::from_cache(&cache), cover);
        let json = serde_json::to_string(&cache).unwrap();
        let back: ThemeCache = serde_json::from_str(&json).unwrap();
        assert_eq!(Theme::from_cache(&back), cover);
        // Midnight uses RGB colours and roundtrips as a snapshot; terminal
        // palette themes are deterministic from their mode (not cached as RGB).
        assert_eq!(Theme::from_cache(&Theme::midnight().to_cache()), Theme::midnight());
        let t256_cache = t256.to_cache();
        assert_eq!(t256_cache.bg, t256.bg_rgb);
        assert_eq!(t256_cache.accent, t256.accent_rgb);
        assert_eq!(Theme::from_cache(&t256_cache).name, "terminal256");
    }

    #[test]
    fn contrast_extremes() {
        assert!((contrast_ratio((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 0.01);
        assert!((contrast_ratio((50, 50, 50), (50, 50, 50)) - 1.0).abs() < 0.001);
    }
}
