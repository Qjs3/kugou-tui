//! Cover art pipeline helpers: protocol detection, decoding/sampling for
//! Unicode fallbacks and Kitty graphics protocol escape generation.

use std::path::{Path, PathBuf};

use base64::Engine;
use image::RgbaImage;

use crate::config::CoverProtocol;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveCover {
    Kitty,
    Halfblock,
    Tile,
    Ascii,
    Off,
}

impl EffectiveCover {
    pub fn label(self) -> &'static str {
        match self {
            EffectiveCover::Kitty => "Kitty 图片",
            EffectiveCover::Halfblock => "Unicode 半块",
            EffectiveCover::Tile => "首字母色块",
            EffectiveCover::Ascii => "ASCII",
            EffectiveCover::Off => "关闭",
        }
    }
}

pub fn env_claims_kitty() -> bool {
    if std::env::var("KGM_FORCE_KITTY").ok().as_deref() == Some("1") {
        return true;
    }
    if std::env::var("KITTY_WINDOW_ID").map(|v| !v.is_empty()).unwrap_or(false) {
        return true;
    }
    if std::env::var("TERM_PROGRAM").map(|v| v.eq_ignore_ascii_case("kitty")).unwrap_or(false) {
        return true;
    }
    std::env::var("TERM")
        .map(|v| v.contains("kitty") || v.contains("ghostty") || v.contains("wezterm"))
        .unwrap_or(false)
}

pub fn env_claims_truecolor() -> bool {
    std::env::var("COLORTERM")
        .map(|v| v.contains("truecolor") || v.contains("24bit"))
        .unwrap_or(false)
}

/// Resolve the configured preference against runtime capabilities.
///
/// `Auto` uses Kitty pixel graphics when the terminal is detected as Kitty
/// (verified working in real kitty 0.51); otherwise it renders the cover with
/// Unicode half-blocks (24-bit ANSI colours work in virtually every terminal,
/// without relying on `COLORTERM` detection). Explicit modes are honored;
/// `KGM_FORCE_KITTY=1` also forces Kitty for `auto`.
pub fn effective_protocol(pref: CoverProtocol, kitty_env: bool, _truecolor: bool) -> EffectiveCover {
    let force_kitty = std::env::var("KGM_FORCE_KITTY").ok().as_deref() == Some("1");
    match pref {
        CoverProtocol::Auto => {
            if kitty_env || force_kitty {
                EffectiveCover::Kitty
            } else {
                EffectiveCover::Halfblock
            }
        }
        CoverProtocol::Halfblock => EffectiveCover::Halfblock,
        CoverProtocol::Kitty => EffectiveCover::Kitty,
        CoverProtocol::Tile => EffectiveCover::Tile,
        CoverProtocol::Ascii => EffectiveCover::Ascii,
        CoverProtocol::Off => EffectiveCover::Off,
    }
}

/// Decoded cover kept in memory. `png` is the original bytes (used for Kitty)
/// and `rgba` is decoded pixels (used for the Unicode fallbacks).
#[derive(Debug, Clone)]
pub struct DecodedCover {
    pub key: String,
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub accent: (u8, u8, u8),
}

impl DecodedCover {
    pub fn image(&self) -> Option<RgbaImage> {
        RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
    }
}

/// Decode image bytes off the UI thread. Never panics on bad input.
///
/// The Kitty graphics protocol transport in this app uses `f=100` (PNG data),
/// so any non-PNG input (e.g. online Kugou JPEG/WebP covers) is re-encoded to
/// PNG here. `rgba` keeps the decoded pixels for half-block / ASCII fallbacks.
pub fn decode_cover(key: &str, bytes: Vec<u8>) -> Result<DecodedCover, String> {
    let img = image::load_from_memory(&bytes).map_err(|e| format!("封面解码失败: {e}"))?;
    let rgba_img = img.to_rgba8();
    let (width, height) = rgba_img.dimensions();
    let png = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        bytes
    } else {
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(rgba_img.clone())
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .map_err(|e| format!("封面转 PNG 失败: {e}"))?;
        out
    };
    let raw = rgba_img.into_raw();
    let accent = dominant_color(&raw, width, height);
    Ok(DecodedCover { key: key.to_string(), png, width, height, rgba: raw, accent })
}

/// Material-style dominant colour: quantise opaque pixels into coarse RGB
/// buckets, prefer buckets that are both common and saturated, then average the
/// original pixels inside the winning bucket. Falls back to neutral grey for empty images.
pub fn dominant_color(rgba: &[u8], width: u32, height: u32) -> (u8, u8, u8) {
    use std::collections::HashMap;
    let total = (width as usize).saturating_mul(height as usize);
    if total == 0 || rgba.len() < 4 {
        return (128, 128, 128);
    }
    let step = (total / 8192).max(1);
    // key -> (sum r, sum g, sum b, count, score)
    let mut buckets: HashMap<(u8, u8, u8), (u64, u64, u64, u64, f32)> = HashMap::new();
    for i in (0..total).step_by(step) {
        let off = i * 4;
        if off + 3 >= rgba.len() || rgba[off + 3] <= 128 {
            continue;
        }
        let (r, g, b) = (rgba[off], rgba[off + 1], rgba[off + 2]);
        let key = (r >> 5, g >> 5, b >> 5);
        let max = r.max(g).max(b) as f32;
        let min = r.min(g).min(b) as f32;
        let sat = if max > 1.0 { (max - min) / max } else { 0.0 };
        // skip near-black / near-white dominance unless the image is only greys
        let mid_weight = if max > 35.0 && min < 235.0 { 1.0 } else { 0.15 };
        let score = (0.30 + sat * 2.2) * mid_weight;
        let e = buckets.entry(key).or_insert((0, 0, 0, 0, 0.0));
        e.0 += r as u64;
        e.1 += g as u64;
        e.2 += b as u64;
        e.3 += 1;
        e.4 += score;
    }
    let Some((_, (sr, sg, sb, n, _))) = buckets
        .into_iter()
        .filter(|(_, (_, _, _, n, _))| *n > 0)
        .max_by(|a, b| {
            let sa = a.1 .4 * (a.1 .3 as f32).sqrt();
            let sb_ = b.1 .4 * (b.1 .3 as f32).sqrt();
            sa.partial_cmp(&sb_).unwrap_or(std::cmp::Ordering::Equal)
        })
    else {
        return (128, 128, 128);
    };
    ((sr / n) as u8, (sg / n) as u8, (sb / n) as u8)
}

fn sample(image: &RgbaImage, u: f32, v: f32) -> (u8, u8, u8) {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return (128, 128, 128);
    }
    let x = ((u.clamp(0.0, 0.9999)) * w as f32) as u32;
    let y = ((v.clamp(0.0, 0.9999)) * h as f32) as u32;
    let p = image.get_pixel(x, y);
    (p[0], p[1], p[2])
}

/// Top/bottom RGB for every terminal cell of a `cols × rows` half-block cover.
pub fn sample_halfblocks(image: &RgbaImage, cols: u16, rows: u16) -> Vec<Vec<((u8, u8, u8), (u8, u8, u8))>> {
    let mut out = Vec::with_capacity(rows as usize);
    for ry in 0..rows {
        let mut row = Vec::with_capacity(cols as usize);
        for cx in 0..cols {
            let u = (cx as f32 + 0.5) / cols.max(1) as f32;
            let vt = (ry as f32 * 2.0 + 0.5) / (rows.max(1) as f32 * 2.0);
            let vb = (ry as f32 * 2.0 + 1.5) / (rows.max(1) as f32 * 2.0);
            row.push((sample(image, u, vt), sample(image, u, vb)));
        }
        out.push(row);
    }
    out
}

/// Monochrome ASCII version of the cover.
pub fn ascii_art(image: &RgbaImage, cols: u16, rows: u16) -> Vec<String> {
    const RAMP: &[u8] = b" .:-=+*#%@";
    let mut out = Vec::with_capacity(rows as usize);
    for ry in 0..rows {
        let mut line = String::with_capacity(cols as usize);
        for cx in 0..cols {
            let u = (cx as f32 + 0.5) / cols.max(1) as f32;
            let v = (ry as f32 + 0.5) / rows.max(1) as f32;
            let (r, g, b) = sample(image, u, v);
            let lum = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
            let idx = ((lum * (RAMP.len() - 1) as f32).round() as usize).min(RAMP.len() - 1);
            line.push(RAMP[idx] as char);
        }
        out.push(line);
    }
    out
}

// ---------------------------------------------------------------------------
// Kitty graphics protocol
// ---------------------------------------------------------------------------

/// KitKitty "transmit and display" PNG payload split into 4096-byte base64 chunks.
pub fn kitty_transmit_and_place(id: u32, png: &[u8], cols: u16, rows: u16, z: i32) -> Vec<u8> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(png);
    let chunk_size = 4096; // multiple of 4, as required by the protocol
    let chunks: Vec<&str> = b64
        .as_bytes()
        .chunks(chunk_size)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect();
    let mut out = String::new();
    let total = chunks.len().max(1);
    for (i, chunk) in chunks.iter().enumerate() {
        let more = if i + 1 < total { 1 } else { 0 };
        if i == 0 {
            out.push_str(&format!(
                "\x1b_Ga=T,f=100,q=2,i={id},c={cols},r={rows},C=1,z={z},m={more};{chunk}\x1b\\"
            ));
        } else {
            out.push_str(&format!("\x1b_Gm={more};{chunk}\x1b\\"));
        }
    }
    out.into_bytes()
}

pub fn kitty_delete(id: u32) -> Vec<u8> {
    format!("\x1b_Ga=d,d=i,i={id},q=2\x1b\\").into_bytes()
}

pub fn kitty_delete_all() -> Vec<u8> {
    b"\x1b_Ga=d,d=A,q=2\x1b\\".to_vec()
}

/// Persistent disk cache for decoded cover images (`$XDG_CACHE_HOME/kgm/covers`).
/// Covers are stored as normalized PNG bytes keyed by a stable hash of the
/// cover reference, so they survive restarts and network hiccups.
pub fn cover_cache_path(cache_dir: &Path, reference: &str) -> PathBuf {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in reference.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    cache_dir.join("covers").join(format!("{h:016x}.png"))
}

pub fn load_cached_cover(cache_dir: &Path, reference: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(cover_cache_path(cache_dir, reference)).ok()?;
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some(bytes)
    } else {
        None
    }
}

pub fn store_cached_cover(cache_dir: &Path, reference: &str, png: &[u8]) -> Result<(), String> {
    if !png.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Err("封面缓存仅接受 PNG 数据".into());
    }
    let path = cover_cache_path(cache_dir, reference);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建封面缓存目录失败: {e}"))?;
    }
    let tmp = path.with_extension("png.tmp");
    std::fs::write(&tmp, png).map_err(|e| format!("写入封面缓存失败: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("保存封面缓存失败: {e}"))?;
    Ok(())
}

/// Placement descriptor produced by the renderer for the compositor.
#[derive(Debug, Clone)]
pub struct KittyPlacement {
    pub key: String, // cover key + dimensions; change => re-emit
    pub png: Vec<u8>,
    pub cols: u16,
    pub rows: u16,
    pub x: u16, // 0-based terminal cell column
    pub y: u16, // 0-based terminal cell row
}

/// Stateful diffing compositor: emits Kitty escapes only when the placement
/// changes, and deletes stale images when covers are hidden/overlaid.
#[derive(Debug, Default)]
pub struct KittyCompositor {
    current: Vec<Placed>,
    next_id: u32,
}

#[derive(Debug)]
struct Placed {
    placement: KittyPlacement,
    id: u32,
}

impl KittyCompositor {
    pub fn new() -> Self {
        Self { current: Vec::new(), next_id: 1000 }
    }

    /// Compute escape bytes to write after the frame for all visible placements
    /// (e.g. sidebar cover + player-bar thumbnail simultaneously). `None` means
    /// nothing changed.
    pub fn sync(&mut self, desired: &[KittyPlacement]) -> Option<Vec<u8>> {
        let mut used = vec![false; self.current.len()];
        let mut out = Vec::new();
        let mut new_current = Vec::with_capacity(desired.len());
        for des in desired {
            let existing = self.current.iter().enumerate().find(|(i, old)| {
                !used[*i]
                    && old.placement.key == des.key
                    && old.placement.cols == des.cols
                    && old.placement.rows == des.rows
                    && old.placement.x == des.x
                    && old.placement.y == des.y
                    && old.placement.png == des.png
            });
            if let Some((i, old)) = existing {
                used[i] = true;
                new_current.push(Placed { placement: des.clone(), id: old.id });
            } else {
                self.next_id = self.next_id.wrapping_add(1).max(1000);
                let id = self.next_id;
                // CUP: 1-based row;col
                out.extend(format!("\x1b[{};{}H", des.y + 1, des.x + 1).into_bytes());
                out.extend(kitty_transmit_and_place(id, &des.png, des.cols, des.rows, 0));
                new_current.push(Placed { placement: des.clone(), id });
            }
        }
        for (i, old) in self.current.iter().enumerate() {
            if !used[i] {
                out.extend(kitty_delete(old.id));
            }
        }
        self.current = new_current;
        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }

    /// Clear all placements when leaving the alternate screen / quitting.
    pub fn clear_escape(&mut self) -> Option<Vec<u8>> {
        self.sync(&[])
    }

    /// Forget the current placements after a terminal resize: Kitty clears or
    /// reflows graphics on resize, so the next `sync` must re-emit the images
    /// even if the computed geometry happens to be unchanged.
    pub fn invalidate(&mut self) -> Option<Vec<u8>> {
        if self.current.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        for old in self.current.drain(..) {
            out.extend(kitty_delete(old.id));
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_uses_kitty_when_detected_else_halfblock() {
        // Auto: Kitty pixel graphics when kitty env is present, otherwise a real
        // half-block image (never a flat tile and never blank).
        assert_eq!(effective_protocol(CoverProtocol::Auto, true, false), EffectiveCover::Kitty);
        assert_eq!(effective_protocol(CoverProtocol::Auto, true, true), EffectiveCover::Kitty);
        assert_eq!(effective_protocol(CoverProtocol::Auto, false, true), EffectiveCover::Halfblock);
        assert_eq!(effective_protocol(CoverProtocol::Auto, false, false), EffectiveCover::Halfblock);
        // Explicit half-block never silently degrades to a flat tile.
        assert_eq!(effective_protocol(CoverProtocol::Halfblock, false, false), EffectiveCover::Halfblock);
        // Kitty pixel graphics are honored explicitly too.
        assert_eq!(effective_protocol(CoverProtocol::Kitty, true, true), EffectiveCover::Kitty);
        assert_eq!(effective_protocol(CoverProtocol::Kitty, false, false), EffectiveCover::Kitty);
        assert_eq!(effective_protocol(CoverProtocol::Tile, true, true), EffectiveCover::Tile);
        assert_eq!(effective_protocol(CoverProtocol::Off, true, true), EffectiveCover::Off);
        assert_eq!(effective_protocol(CoverProtocol::Ascii, true, true), EffectiveCover::Ascii);
    }

    #[test]
    fn disk_cover_cache_roundtrips_png_and_rejects_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let png = b"\x89PNG\r\n\x1a\nfake-png-data";
        assert!(load_cached_cover(dir.path(), "https://example.com/a.jpg").is_none());
        store_cached_cover(dir.path(), "https://example.com/a.jpg", png).unwrap();
        assert_eq!(load_cached_cover(dir.path(), "https://example.com/a.jpg").as_deref(), Some(&png[..]));
        assert!(load_cached_cover(dir.path(), "https://example.com/b.jpg").is_none());
        assert!(store_cached_cover(dir.path(), "bad", b"not png").is_err());
        // Corrupted cache file is ignored instead of failing the app.
        std::fs::write(cover_cache_path(dir.path(), "badref"), b"garbage").unwrap();
        assert!(load_cached_cover(dir.path(), "badref").is_none());
    }

    #[test]
    fn kitty_escape_is_chunked_and_well_formed() {
        // 5000 raw bytes -> 6668 base64 chars -> 2 chunks
        let png = vec![7u8; 5000];
        let bytes = kitty_transmit_and_place(77, &png, 12, 6, 0);
        let s = String::from_utf8(bytes).unwrap();
        assert!(s.starts_with("\x1b_Ga=T,f=100,q=2,i=77,c=12,r=6,C=1,z=0,m=1;"));
        assert!(s.contains("\x1b\\\x1b_Gm=0;"));
        assert!(s.ends_with("\x1b\\"));
        assert_eq!(s.matches("\x1b_G").count(), 2);
    }

    #[test]
    fn kitty_single_chunk_has_m_zero() {
        let s = String::from_utf8(kitty_transmit_and_place(1, b"abc", 2, 1, 0)).unwrap();
        assert!(s.contains("m=0;"));
        assert_eq!(s.matches("\x1b_G").count(), 1);
    }

    #[test]
    fn compositor_reemits_after_invalidate_for_resize() {
        let mut c = KittyCompositor::new();
        let p = KittyPlacement {
            key: "np:cover:10x5".into(),
            png: b"\x89PNG fake".to_vec(),
            cols: 10,
            rows: 5,
            x: 2,
            y: 2,
        };
        let first = c.sync(&[p.clone()]).expect("first emission");
        assert!(first.windows(3).any(|w| w == b"a=T"));
        assert!(c.sync(&[p.clone()]).is_none(), "same placement is deduped");
        // After a resize the terminal may have discarded the image; invalidate
        // forces a fresh delete + transmit even with identical geometry.
        let del = c.invalidate().expect("delete escape on invalidate");
        assert!(String::from_utf8_lossy(&del).contains("a=d"));
        let again = c.sync(&[p]).expect("re-emitted after resize");
        assert!(again.windows(3).any(|w| w == b"a=T"));
    }

    #[test]
    fn compositor_dedupes_and_clears() {
        let mut c = KittyCompositor::new();
        let p = KittyPlacement { key: "s01:8x4".into(), png: vec![1, 2, 3], cols: 8, rows: 4, x: 2, y: 3 };
        let first = c.sync(&[p.clone()]).expect("first placement emits");
        let s = String::from_utf8(first).unwrap();
        assert!(s.contains("\x1b[4;3H")); // y+1 ; x+1
        assert!(c.sync(&[p.clone()]).is_none(), "identical frame must not re-emit");
        let moved = KittyPlacement { x: 4, ..p.clone() };
        assert!(c.sync(&[moved]).is_some());
        let cleared = String::from_utf8(c.clear_escape().unwrap()).unwrap();
        assert!(cleared.contains("a=d,d=i"));
        assert!(c.clear_escape().is_none());
    }

    #[test]
    fn halfblock_and_ascii_sizes_are_exact() {
        let img = RgbaImage::from_pixel(16, 16, image::Rgba([200, 100, 50, 255]));
        let hb = sample_halfblocks(&img, 8, 4);
        assert_eq!(hb.len(), 4);
        assert_eq!(hb[0].len(), 8);
        assert_eq!(hb[0][0], ((200, 100, 50), (200, 100, 50)));
        let art = ascii_art(&img, 10, 5);
        assert_eq!(art.len(), 5);
        assert_eq!(art[0].chars().count(), 10);
    }

    #[test]
    fn dominant_colour_prefers_the_vivid_majority_cluster() {
        use image::{Rgba, RgbaImage};
        let mut img = RgbaImage::from_pixel(20, 20, Rgba([30, 30, 30, 255]));
        for y in 0..20 {
            for x in 0..20 {
                if x < 14 {
                    img.put_pixel(x, y, Rgba([220, 40, 60, 255]));
                }
            }
        }
        let raw = img.into_raw();
        let c = dominant_color(&raw, 20, 20);
        assert!(c.0 > 180 && c.1 < 90 && c.2 < 110, "expected red-dominant, got {c:?}");
        assert_eq!(dominant_color(&[], 0, 0), (128, 128, 128));
    }

    #[test]
    fn decode_cover_converts_jpeg_to_png_for_kitty() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 8, image::Rgb([200, 40, 80])));
        let mut jpeg = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        assert!(!jpeg.starts_with(&[0x89, b'P', b'N', b'G']));
        let decoded = decode_cover("online-cover", jpeg).unwrap();
        assert!(decoded.png.starts_with(&[0x89, b'P', b'N', b'G']), "Kitty payload must be PNG even for JPEG input");
        assert_eq!((decoded.width, decoded.height), (8, 8));
        let decoded_png = image::load_from_memory(&decoded.png).unwrap();
        assert_eq!(decoded_png.width(), 8);
        // RGBA pixels remain available for half-block mode.
        assert!(decoded.image().is_some());
    }

    #[test]
    fn decode_cover_rejects_garbage() {
        assert!(decode_cover("bad", b"not an image".to_vec()).is_err());
    }
}
