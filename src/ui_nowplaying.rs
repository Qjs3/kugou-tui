//! Player page ("Now Playing"): strict two-column body + full-width bottom
//! progress bar.
//!
//! ```text
//! ┌──────────────────────┬────────────────────────────────────────────┐
//! │ Name                 │                                            │
//! │ ┌──────────────────┐ │               centered lyric               │
//! │ │   album cover    │ │          (current line highlighted,        │
//! │ └──────────────────┘ │           symmetric around center)         │
//! │      ⏮  ( ⏸ )  ⏭    │                                            │
//! │  ♥ Like  ↻ 列表  +歌单  队列 │                                  │
//! ├──────────────────────┴────────────────────────────────────────────┤
//! │ 00:12 ━━━━━━━━━●────────────────────────────────────────── 00:36  │
//! └───────────────────────────────────────────────────────────────────┘
//! ```
//!
//! No gradients, shadows or decorative effects are used on this page: plain
//! terminal cells, one accent colour from the active theme, flat controls.

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use crate::app::*;
use crate::config::NowPlayingSplit;
use crate::cover::{ascii_art, EffectiveCover, KittyPlacement};
use crate::domain::*;
use crate::lyrics::{marked_chars, word_state, WordState};
use crate::theme::Theme;
use crate::ui::*;

pub fn render_now_playing(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.height < 4 || area.width < 20 {
        return;
    }
    frame.render_widget(Block::default().style(base_style()), area);

    // Bottom: full-width progress row, always the very last row of the page.
    let progress_h: u16 = 1;
    let main_h = area.height.saturating_sub(progress_h);
    let main_rect = Rect::new(area.x, area.y, area.width, main_h);
    let progress_rect = Rect::new(area.x, area.y + main_h, area.width, progress_h);

    // Left column width depends on the configurable split mode; Auto/Cover/
    // Lyrics scale dynamically with the window width (no fixed upper cap).
    let left_w = now_playing_left_width(area.width, app.cfg.ui.nowplaying_split);
    let sep_x = area.x + left_w;
    let left_rect = Rect::new(area.x, area.y, left_w, main_h);
    let right_rect = Rect::new(
        sep_x.saturating_add(1),
        area.y,
        area.x + area.width - sep_x.saturating_add(1),
        main_h,
    );

    // Plain vertical divider between the two columns.
    for y in main_rect.y..main_rect.y + main_rect.height {
        if let Some(cell) = frame.buffer_mut().cell_mut((sep_x, y)) {
            cell.set_symbol("│");
            cell.set_style(Style::default().fg(c_border()).bg(c_bg()));
        }
    }

    render_left_column(frame, app, left_rect);
    render_lyrics_centered(frame, app, right_rect);
    render_bottom_progress(frame, app, progress_rect);
}

/// Compute the Now Playing left column width for a given terminal width and
/// split mode. Both columns stay usable at the 80-column minimum.
pub fn now_playing_left_width(total_width: u16, split: NowPlayingSplit) -> u16 {
    let max_left = total_width.saturating_sub(34).max(24);
    let w = total_width as f32;
    match split {
        NowPlayingSplit::Auto => ((w * 0.35).round() as u16).clamp(28, max_left),
        NowPlayingSplit::Cover => ((w * 0.44).round() as u16).clamp(30, max_left),
        NowPlayingSplit::Lyrics => ((w * 0.28).round() as u16).clamp(24, max_left),
        NowPlayingSplit::Fixed => ((w * 0.35).round() as u16).clamp(28, 46).min(max_left),
    }
}

// ---------------------------------------------------------------------------
// Left column: Name / square cover / transport row / function row
// ---------------------------------------------------------------------------

fn render_left_column(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.width < 14 || area.height < 8 {
        return;
    }
    let theme = app.theme;
    let pad_x: u16 = 2;
    let inner_x = area.x + pad_x;
    let inner_w = area.width.saturating_sub(pad_x * 2);
    if inner_w < 12 {
        return;
    }

    let viz_on = app.cfg.visualizer.enabled && app.viz_supported;
    // rows after the cover: gap + transport + gap + function (+ gap + 3 viz rows)
    let viz_extra: u16 = if viz_on { 4 } else { 0 };
    let non_cover: u16 = 1 /* name */ + 1 /* gap */ + 1 /* gap after cover */ + 1 /* transport */ + 1 /* gap */ + 1 /* function */ + viz_extra;

    // Interior cover must be a square in pixels: terminal cells are ~1:2 (w:h),
    // so interior_cols = 2 * interior_rows. The outer border adds 1 cell per side.
    let max_inner_rows_by_width = (inner_w.saturating_sub(2)) / 2;
    let max_outer_h = area.height.saturating_sub(non_cover);
    let inner_rows = max_inner_rows_by_width
        .min(max_outer_h.saturating_sub(2))
        .max(2);
    let inner_cols = inner_rows * 2;
    let outer_w = inner_cols + 2;
    let outer_h = inner_rows + 2;
    let total_h = non_cover + outer_h;
    let top = area.y + area.height.saturating_sub(total_h) / 2;

    let current_song = app.player.current_song_id().and_then(|id| app.songs.get(id)).cloned();

    // 1) Top: song name, centered in the column, no decorative styling.
    {
        let (name, style) = match &current_song {
            Some(s) => (s.title.clone(), Style::default().fg(c_text()).bg(c_bg()).add_modifier(Modifier::BOLD)),
            None => ("未在播放".to_string(), Style::default().fg(c_muted()).bg(c_bg()).add_modifier(Modifier::BOLD)),
        };
        let text = truncate_display(&name, inner_w as usize);
        let lead = (inner_w as usize).saturating_sub(sw(&text)) / 2;
        let line = Line::styled(format!("{}{}", " ".repeat(lead), text), style);
        frame.render_widget(Paragraph::new(line).style(base_style()), Rect::new(inner_x, top, inner_w, 1));
    }

    // 2) Square album cover placeholder with a plain single-line border.
    let cover_x = inner_x + inner_w.saturating_sub(outer_w) / 2;
    let cover_y = top + 2;
    let outer_rect = Rect::new(cover_x, cover_y, outer_w, outer_h);
    let border = Block::bordered().border_style(Style::default().fg(c_border()).bg(c_bg())).style(base_style());
    frame.render_widget(border, outer_rect);
    let interior = Rect::new(cover_x + 1, cover_y + 1, inner_cols, inner_rows);
    draw_cover_interior(frame, app, interior, "np");

    // 3) Transport row: previous · play/pause (centered, in parentheses) · next.
    let y_transport = cover_y + outer_h + 1;
    render_transport_row(frame, app, inner_x, inner_w, y_transport, theme);

    // 4) Function row: Like · playmode · +playlist · queue (exact order).
    let y_functions = y_transport + 2;
    render_function_row(frame, app, inner_x, inner_w, y_functions, theme);

    // Optional visualizer: flat colours, tucked below the function row so the
    // required top-to-bottom order is never disturbed.
    if viz_on {
        let y_viz = y_functions + 2;
        let avail = (area.y + area.height).saturating_sub(y_viz);
        let h = avail.min(3);
        if h >= 1 {
            render_viz_flat(
                frame,
                app,
                Rect::new(inner_x, y_viz, inner_w, h),
                theme,
            );
        }
    }
}

fn draw_cover_interior(frame: &mut Frame, app: &mut App, rect: Rect, key_prefix: &str) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    frame.render_widget(Block::default().style(base_style()), rect);
    let loaded = app.cover_loaded.clone();
    match app.cover_protocol {
        EffectiveCover::Kitty => {
            if let Some(cover) = loaded {
                app.cover_plan = Some(KittyPlacement {
                    key: format!("{key_prefix}:{}:{}x{}", cover.key, rect.width, rect.height),
                    png: cover.png.clone(),
                    cols: rect.width,
                    rows: rect.height,
                    x: rect.x,
                    y: rect.y,
                });
                // leave the interior blank; the image is written after the frame
            } else {
                draw_cover_placeholder(frame, app, rect);
            }
        }
        EffectiveCover::Halfblock => {
            if let Some(cover) = loaded {
                render_halfblock_cover(frame, &cover, rect.width, rect.height, rect.x, rect.y);
            } else {
                draw_cover_placeholder(frame, app, rect);
            }
        }
        EffectiveCover::Ascii => {
            if let Some(cover) = loaded {
                if let Some(img) = cover.image() {
                    let lines: Vec<Line<'static>> = ascii_art(&img, rect.width, rect.height)
                        .into_iter()
                        .map(|l| Line::styled(l, Style::default().fg(app.theme.accent).bg(c_bg())))
                        .collect();
                    frame.render_widget(Paragraph::new(lines).style(base_style()), rect);
                }
            } else {
                draw_cover_placeholder(frame, app, rect);
            }
        }
        // Tile / Off: a plain placeholder region (no coloured tile, no effects).
        EffectiveCover::Tile | EffectiveCover::Off => draw_cover_placeholder(frame, app, rect),
    }
}

/// Plain-text square placeholder: centered label only, no fills or effects.
fn draw_cover_placeholder(frame: &mut Frame, app: &App, rect: Rect) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let label = if app.cover_pending.is_some() && app.cover_loaded.is_none() {
        "加载中…"
    } else if app.cover_error.is_some() {
        "无封面"
    } else {
        "专辑封面"
    };
    let y = rect.y + rect.height / 2;
    frame.render_widget(
        Paragraph::new(Line::styled(
            truncate_display(label, rect.width as usize),
            Style::default().fg(c_dim()).bg(c_bg()),
        ))
        .alignment(Alignment::Center)
        .style(base_style()),
        Rect::new(rect.x, y, rect.width, 1),
    );
}

fn render_transport_row(frame: &mut Frame, app: &mut App, inner_x: u16, inner_w: u16, y: u16, theme: Theme) {
    let has_track = app.player.current.is_some();
    let icon = if has_track { play_state_icon(app) } else { "▶" };
    // Prev/next buttons are padded one cell left and right for easier clicking.
    let prev = " ⏮ ";
    let play = format!("( {icon} )");
    let next = " ⏭ ";
    let group_w = sw(prev) + 1 + sw(&play) + 1 + sw(next);
    if group_w as u16 > inner_w {
        return;
    }
    let start_x = inner_x + (inner_w - group_w as u16) / 2;
    let normal = Style::default().fg(if has_track { c_text() } else { c_dim() }).bg(c_bg()).add_modifier(Modifier::BOLD);
    let primary = Style::default().fg(if has_track { theme.accent } else { c_dim() }).bg(c_bg()).add_modifier(Modifier::BOLD);

    let mut b = LineBuild::new(start_x, y, group_w as u16);
    if has_track {
        b.click(prev, normal, app, HitAction::PlayPrev);
    } else {
        b.plain(prev, normal);
    }
    b.plain(" ", normal);
    if has_track {
        b.click(play.clone(), primary, app, HitAction::PlayToggle);
    } else {
        b.plain(play.clone(), primary);
    }
    b.plain(" ", normal);
    if has_track {
        b.click(next, normal, app, HitAction::PlayNext);
    } else {
        b.plain(next, normal);
    }
    frame.render_widget(
        Paragraph::new(b.line()).style(base_style()),
        Rect::new(start_x, y, group_w as u16, 1),
    );
}

fn render_function_row(frame: &mut Frame, app: &mut App, inner_x: u16, inner_w: u16, y: u16, theme: Theme) {
    let has_track = app.player.current.is_some();
    let fav = app
        .player
        .current_song_id()
        .map(|id| app.library.is_favorite(id))
        .unwrap_or(false);
    let like = if fav { "♥ Like" } else { "♡ Like" };
    let mode = app.player.mode;
    let full_mode = format!("{} {}", mode.icon(), mode.label());
    let short_mode = format!(
        "{} {}",
        mode.icon(),
        match mode {
            PlayMode::Sequential => "顺序",
            PlayMode::RepeatOne => "单曲",
            PlayMode::RepeatAll => "列表",
            PlayMode::Shuffle => "随机",
        }
    );

    // Prefer full labels with wide spacing; fall back to compact labels with a
    // single space so the four buttons always stay on one row at 80 columns.
    let full = [like, full_mode.as_str(), "+ 歌单", "队列"];
    let short = [like, short_mode.as_str(), "+歌单", "队列"];
    let width_of = |labels: &[&str; 4], sep: usize| -> usize {
        labels.iter().map(|l| sw(l)).sum::<usize>() + sep * 3
    };
    let (labels, sep): ([&str; 4], usize) = if width_of(&full, 2) <= inner_w as usize {
        (full, 2)
    } else if width_of(&short, 1) <= inner_w as usize {
        (short, 1)
    } else {
        ([like, mode.icon(), "+", "队列"], 1)
    };
    let total = width_of(&labels, sep);
    if total > inner_w as usize || total == 0 {
        return;
    }
    let start_x = inner_x + (inner_w - total as u16) / 2;
    let btn = Style::default().fg(c_text()).bg(c_bg()).add_modifier(Modifier::BOLD);
    let dis = Style::default().fg(c_dim()).bg(c_bg());
    let like_style = if fav {
        Style::default().fg(c_pink()).bg(c_bg()).add_modifier(Modifier::BOLD)
    } else if has_track {
        btn
    } else {
        dis
    };
    let mode_style = if has_track {
        Style::default().fg(theme.accent2).bg(c_bg()).add_modifier(Modifier::BOLD)
    } else {
        dis
    };

    let mut b = LineBuild::new(start_x, y, total as u16);
    // 1) Like
    if has_track {
        b.click(labels[0], like_style, app, HitAction::PlayHeart);
    } else {
        b.plain(labels[0], like_style);
    }
    b.plain(" ".repeat(sep), base_style());
    // 2) playmode
    if has_track {
        b.click(labels[1], mode_style, app, HitAction::PlayMode);
    } else {
        b.plain(labels[1], mode_style);
    }
    b.plain(" ".repeat(sep), base_style());
    // 3) +playlist
    if has_track {
        b.click(labels[2], btn, app, HitAction::PlayAdd);
    } else {
        b.plain(labels[2], dis);
    }
    b.plain(" ".repeat(sep), base_style());
    // 4) queue (always available)
    b.click(labels[3], btn, app, HitAction::PlayQueue);

    frame.render_widget(
        Paragraph::new(b.line()).style(base_style()),
        Rect::new(start_x, y, total as u16, 1),
    );
}

// ---------------------------------------------------------------------------
// Flat visualizer (optional) for the left column
// ---------------------------------------------------------------------------

fn render_viz_flat(frame: &mut Frame, app: &mut App, rect: Rect, theme: Theme) {
    if rect.height == 0 || rect.width == 0 {
        return;
    }
    let rows = rect.height as usize;
    let w = rect.width as usize;
    let bands = &app.viz_bands;
    let n = bands.len().max(1);
    let cols: Vec<f32> = (0..w)
        .map(|x| *bands.get((x * n) / w.max(1)).unwrap_or(&0.0))
        .map(|v| v.clamp(0.0, 1.0))
        .collect();
    let style_name = app.cfg.visualizer.style.as_str();
    let color = theme.accent;
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(rows);
    match style_name {
        "braille" => {
            let dot_h = rows * 4;
            let bits_left = [0x01u32, 0x02, 0x04, 0x40];
            let bits_right = [0x08u32, 0x10, 0x20, 0x80];
            for cy in 0..rows {
                let mut spans: Vec<Span<'static>> = Vec::with_capacity(w);
                for level in &cols {
                    let bar_dots = (*level * dot_h as f32).round() as usize;
                    let mut mask = 0u32;
                    for dy in 0..4usize {
                        let from_bottom = dot_h - 1 - (cy * 4 + dy);
                        if from_bottom < bar_dots {
                            mask |= bits_left[dy] | bits_right[dy];
                        }
                    }
                    let ch = if mask == 0 { ' ' } else { char::from_u32(0x2800 + mask).unwrap_or(' ') };
                    spans.push(Span::styled(ch.to_string(), Style::default().fg(color).bg(c_bg())));
                }
                lines.push(Line::from(spans));
            }
        }
        "blocks" => {
            for r in 0..rows {
                let from_bottom = (rows - 1 - r) as f32;
                let mut spans: Vec<Span<'static>> = Vec::with_capacity(w);
                for level in &cols {
                    let fill = level * rows as f32 - from_bottom;
                    let style = Style::default().fg(color).bg(c_bg());
                    if fill >= 1.0 {
                        spans.push(Span::styled("█", style));
                    } else if fill > 0.05 {
                        spans.push(Span::styled(if fill >= 0.5 { "▆" } else { "▄" }, style));
                    } else {
                        spans.push(Span::styled(" ", base_style()));
                    }
                }
                lines.push(Line::from(spans));
            }
        }
        _ => {
            let ramp = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
            for r in 0..rows {
                let from_bottom = (rows - 1 - r) as f32;
                let mut spans: Vec<Span<'static>> = Vec::with_capacity(w);
                for level in &cols {
                    let fill = level * rows as f32 - from_bottom;
                    if fill >= 1.0 {
                        spans.push(Span::styled("█", Style::default().fg(color).bg(c_bg())));
                    } else if fill > 0.0 {
                        let idx = ((fill * 7.0).round() as usize).clamp(0, 7);
                        spans.push(Span::styled(ramp[idx].to_string(), Style::default().fg(color).bg(c_bg())));
                    } else {
                        spans.push(Span::styled(" ", base_style()));
                    }
                }
                lines.push(Line::from(spans));
            }
        }
    }
    frame.render_widget(Paragraph::new(lines).style(base_style()), rect);
}

// ---------------------------------------------------------------------------
// Right column: centered lyrics (horizontal center + vertically balanced
// around the current line)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DispKind {
    Orig,
    Trans,
    Spacer,
}

#[derive(Debug, Clone)]
struct DispRow {
    line_idx: usize,
    text: String,
    kind: DispKind,
    marks: Option<Vec<Option<(u64, u64)>>>,
    line_first: bool,
}

fn spacer_row() -> DispRow {
    DispRow { line_idx: usize::MAX, text: String::new(), kind: DispKind::Spacer, marks: None, line_first: false }
}

/// Word-aware wrapping for centered lyric rows: Latin phrases break at spaces,
/// while unspaced CJK runs fall back to per-character wrapping. Never drops text.
fn wrap_centered(text: &str, wrap_width: usize) -> Vec<String> {
    let width = wrap_width.max(4);
    if sw(text) <= width {
        return vec![text.to_string()];
    }
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0usize;
    let flush_word = |word: &str, out: &mut Vec<String>, cur: &mut String, cur_w: &mut usize| {
        let ww = sw(word);
        if *cur_w > 0 && *cur_w + 1 + ww <= width {
            cur.push(' ');
            cur.push_str(word);
            *cur_w += 1 + ww;
            return;
        }
        if *cur_w > 0 {
            out.push(std::mem::take(cur));
            *cur_w = 0;
        }
        if ww <= width {
            cur.push_str(word);
            *cur_w = ww;
            return;
        }
        // single token longer than the line: break it by display width
        for part in wrap_display(word, width) {
            if !cur.is_empty() {
                out.push(std::mem::take(cur));
                *cur_w = 0;
            }
            cur.push_str(&part);
            *cur_w = sw(&part);
        }
    };
    for word in text.split_whitespace() {
        if cur_w > 0 && cur_w + 1 + sw(word) <= width {
            cur.push(' ');
            cur.push_str(word);
            cur_w += 1 + sw(word);
        } else {
            let flushed = std::mem::take(&mut cur);
            if !flushed.is_empty() {
                out.push(flushed);
            }
            cur_w = 0;
            flush_word(word, &mut out, &mut cur, &mut cur_w);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn wrap_marked(marked: &[(char, Option<(u64, u64)>)], wrap_width: usize) -> Vec<(String, Vec<Option<(u64, u64)>>)> {
    let width = wrap_width.max(4);
    let mut out: Vec<(String, Vec<Option<(u64, u64)>>)> = Vec::new();
    let mut text = String::new();
    let mut marks: Vec<Option<(u64, u64)>> = Vec::new();
    let mut w = 0usize;
    for (ch, mark) in marked {
        let cw = unicode_width::UnicodeWidthChar::width(*ch).unwrap_or(0);
        if w + cw > width && !text.is_empty() {
            out.push((std::mem::take(&mut text), std::mem::take(&mut marks)));
            w = 0;
        }
        text.push(*ch);
        marks.push(*mark);
        w += cw;
    }
    if !text.is_empty() || out.is_empty() {
        out.push((text, marks));
    }
    out
}

fn build_centered_rows(app: &App, wrap_width: usize) -> Vec<DispRow> {
    let mut rows = Vec::new();
    for (idx, line) in app.lyric.doc.lines.iter().enumerate() {
        if idx > 0 {
            rows.push(spacer_row());
        }
        let orig = if line.text.is_empty() { "♪" } else { line.text.as_str() };
        if line.words.is_empty() {
            for (i, part) in wrap_centered(orig, wrap_width).into_iter().enumerate() {
                rows.push(DispRow { line_idx: idx, text: part, kind: DispKind::Orig, marks: None, line_first: i == 0 });
            }
        } else {
            let marked = marked_chars(line);
            for (i, (text, marks)) in wrap_marked(&marked, wrap_width).into_iter().enumerate() {
                rows.push(DispRow { line_idx: idx, text, kind: DispKind::Orig, marks: Some(marks), line_first: i == 0 });
            }
        }
        if app.cfg.lyrics.show_translation {
            if let Some(trans) = &line.translation {
                for (i, part) in wrap_centered(trans, wrap_width).into_iter().enumerate() {
                    rows.push(DispRow { line_idx: idx, text: part, kind: DispKind::Trans, marks: None, line_first: i == 0 });
                }
            }
        }
    }
    rows
}

fn centered_message(frame: &mut Frame, rect: Rect, lines: Vec<Line<'static>>) {
    let h = lines.len() as u16;
    let y = rect.y + rect.height.saturating_sub(h) / 2;
    let area = Rect::new(rect.x, y, rect.width, h.min(rect.height));
    frame.render_widget(
        Paragraph::new(lines).style(base_style()).alignment(Alignment::Center),
        area,
    );
}

fn render_lyrics_centered(frame: &mut Frame, app: &mut App, rect: Rect) {
    if rect.width < 8 || rect.height == 0 {
        return;
    }
    // Reserve the bottom-right cell of the lyrics pane for the translation
    // toggle button (directly above the full-width progress bar).
    let footer_h: u16 = if rect.height >= 4 { 1 } else { 0 };
    let content_h = rect.height.saturating_sub(footer_h);
    let content_rect = Rect::new(rect.x, rect.y, rect.width, content_h);
    render_lyrics_content(frame, app, content_rect);
    if footer_h > 0 {
        render_translation_button(
            frame,
            app,
            Rect::new(rect.x, rect.y + content_h, rect.width, 1),
        );
    }
}

/// Bottom-right clickable button: toggles whether lyric translations are shown.
/// Shortcut: T or Y.
fn render_translation_button(frame: &mut Frame, app: &mut App, rect: Rect) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    frame.render_widget(Paragraph::new("").style(base_style()), rect);
    let on = app.cfg.lyrics.show_translation;
    let label = if on { " 译文：显示 [T/Y] " } else { " 译文：隐藏 [T/Y] " };
    let w = sw(label) as u16;
    if w == 0 || w > rect.width {
        return;
    }
    let x = rect.x + rect.width - w;
    let style = if on {
        Style::default().fg(app.theme.accent_fg).bg(app.theme.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(c_muted()).bg(c_panel_hi())
    };
    let mut b = LineBuild::new(x, rect.y, w);
    b.click(label, style, app, HitAction::ToggleTranslation);
    frame.render_widget(
        Paragraph::new(b.line()).style(Style::default().bg(c_bg())),
        Rect::new(x, rect.y, w, 1),
    );
}

fn render_lyrics_content(frame: &mut Frame, app: &mut App, rect: Rect) {
    if rect.width < 8 || rect.height == 0 {
        return;
    }
    let theme = app.theme;
    frame.render_widget(Block::default().style(base_style()), rect);

    match &app.lyric.status {
        LyricStatus::Idle => {
            centered_message(
                frame,
                rect,
                vec![
                    Line::styled("未在播放", Style::default().fg(c_text()).add_modifier(Modifier::BOLD)),
                    Line::raw(""),
                    Line::styled("播放一首歌后，这里会居中显示同步歌词", Style::default().fg(c_muted())),
                ],
            );
            return;
        }
        LyricStatus::Loading => {
            centered_message(
                frame,
                rect,
                vec![Line::styled("歌词加载中…", Style::default().fg(c_muted()).add_modifier(Modifier::BOLD))],
            );
            return;
        }
        LyricStatus::Empty => {
            centered_message(
                frame,
                rect,
                vec![
                    Line::styled("暂无歌词", Style::default().fg(c_text()).add_modifier(Modifier::BOLD)),
                    Line::raw(""),
                    Line::styled("这首歌没有提供歌词，不影响继续播放", Style::default().fg(c_muted())),
                ],
            );
            return;
        }
        LyricStatus::Instrumental => {
            centered_message(
                frame,
                rect,
                vec![
                    Line::styled("♪  纯音乐，请欣赏  ♪", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
                    Line::raw(""),
                    Line::styled("闭上眼睛，让旋律带路", Style::default().fg(c_muted())),
                ],
            );
            return;
        }
        LyricStatus::Error(e) => {
            centered_message(
                frame,
                rect,
                vec![
                    Line::styled("歌词解析失败", Style::default().fg(c_error()).add_modifier(Modifier::BOLD)),
                    Line::raw(""),
                    Line::styled(truncate_display(e, rect.width.saturating_sub(4) as usize), Style::default().fg(c_muted())),
                    Line::styled("歌词不可用不会影响播放；请检查 LRC / KRC 时间戳", Style::default().fg(c_dim())),
                ],
            );
            return;
        }
        LyricStatus::Ready => {}
    }

    let active = app.lyric.doc.active_index(app.player.position_ms, app.cfg.lyrics.offset_ms);
    let pos_eff = (app.player.position_ms as i64 - app.cfg.lyrics.offset_ms).max(0) as u64;
    let show_banner = !app.lyric.follow;
    let banner_h: u16 = if show_banner { 1 } else { 0 };

    // Follow-paused notice sits at the top of the lyrics pane (not in the middle),
    // and is clickable to resume.
    if show_banner {
        let banner_rect = Rect::new(rect.x, rect.y, rect.width, 1);
        let hovered = app.pointer_in(banner_rect);
        let label = "已暂停跟随 · 按 R 或点击此处恢复跟随";
        let lead = (rect.width as usize).saturating_sub(sw(label)) / 2;
        let style = if hovered {
            Style::default().fg(theme.accent).bg(c_bg()).add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(c_warn()).bg(c_bg()).add_modifier(Modifier::BOLD)
        };
        let line = Line::styled(format!("{}{}", " ".repeat(lead), label), style);
        frame.render_widget(Paragraph::new(line).style(base_style()), banner_rect);
        app.hit_regions.push(HitRegion { rect: banner_rect, action: HitAction::ResumeFollow });
    }

    let lyrics_rect = Rect::new(rect.x, rect.y + banner_h, rect.width, rect.height.saturating_sub(banner_h));
    let vis = lyrics_rect.height as i64;
    if vis <= 0 {
        return;
    }
    let wrap_width = (lyrics_rect.width as usize).saturating_sub(2).max(8);
    let rows = build_centered_rows(app, wrap_width);
    if rows.is_empty() {
        return;
    }

    // Anchor row: first original row of the active line (or the very first row).
    let anchor = active
        .and_then(|a| rows.iter().position(|r| r.line_idx == a && r.kind == DispKind::Orig && r.line_first))
        .unwrap_or(0) as i64;
    // Place the anchor on the vertical center of the pane so lines above and
    // below are distributed symmetrically around it.
    let center_row = vis / 2;
    let min_top = -vis;
    let max_top = (rows.len() as i64 - 1).max(min_top);
    // Smooth scrolling: when following playback the target row is eased toward
    // over ~400ms; the runtime shortens its tick interval while animating.
    let target_row = (anchor - center_row).clamp(min_top, max_top) as f32;
    if app.lyric.follow {
        let now = std::time::Instant::now();
        if !app.lyric_scroll_anim_initialized {
            // First frame after opening the player / loading a new song snaps
            // straight to the centre; only subsequent line changes animate.
            app.lyric_scroll_anim_initialized = true;
            app.lyric_scroll_anim_from = target_row;
            app.lyric_scroll_anim_to = target_row;
            app.lyric_scroll_animating = false;
        } else if (target_row - app.lyric_scroll_anim_to).abs() > 0.01 {
            let current = if app.lyric_scroll_animating {
                app.lyric_scroll_visual(now)
            } else {
                app.lyric_scroll_anim_to
            };
            app.lyric_scroll_anim_from = current;
            app.lyric_scroll_anim_to = target_row;
            app.lyric_scroll_anim_start = now;
            app.lyric_scroll_animating = true;
        }
        let current = if app.lyric_scroll_animating {
            if now.saturating_duration_since(app.lyric_scroll_anim_start).as_millis() >= app.lyric_scroll_anim_ms as u128 {
                app.lyric_scroll_animating = false;
                app.lyric_scroll_anim_from = app.lyric_scroll_anim_to;
                app.lyric_scroll_anim_to
            } else {
                app.lyric_scroll_visual(now)
            }
        } else {
            app.lyric_scroll_anim_to
        };
        app.lyric_scroll = current.round() as i64;
    } else {
        app.lyric_scroll_anim_initialized = false;
        app.lyric_scroll_animating = false;
        app.lyric_scroll = app.lyric_scroll.clamp(min_top, max_top);
        app.lyric_scroll_anim_to = app.lyric_scroll as f32;
    }
    let top = app.lyric_scroll;

    // Clear the lyrics pane (base background).
    {
        let buf = frame.buffer_mut();
        for y in lyrics_rect.y..lyrics_rect.y + lyrics_rect.height {
            for x in lyrics_rect.x..lyrics_rect.x + lyrics_rect.width {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.set_style(base_style());
                    cell.set_symbol(" ");
                }
            }
        }
    }

    for i in 0..vis {
        let idx = top + i;
        if idx < 0 || idx >= rows.len() as i64 {
            continue;
        }
        let row = &rows[idx as usize];
        if row.kind == DispKind::Spacer {
            continue;
        }
        let y = lyrics_rect.y + i as u16;
        let row_rect = Rect::new(lyrics_rect.x, y, lyrics_rect.width, 1);
        let is_active = Some(row.line_idx) == active;
        let distance = match active {
            Some(a) => row.line_idx.abs_diff(a),
            None => 99,
        };
        let text_w = sw(&row.text).min(lyrics_rect.width as usize);
        if text_w == 0 {
            continue;
        }
        let lead = (lyrics_rect.width as usize).saturating_sub(text_w) / 2;
        // Hover/hit target covers only the actual lyric text (not the centered
        // leading padding or the rest of the row), so the underline never
        // stretches to the left and leaves as soon as the cursor moves away.
        let text_rect = Rect::new(lyrics_rect.x + lead as u16, y, text_w as u16, 1);
        let hovered = app.pointer_in(text_rect);

        // Active line with word timings: per-word karaoke colours, still centered.
        if is_active && row.kind == DispKind::Orig {
            if let Some(marks) = &row.marks {
                let base = Style::default().fg(c_text()).bg(c_bg()).add_modifier(Modifier::BOLD);
                let sung = Style::default().fg(theme.accent).bg(c_bg()).add_modifier(Modifier::BOLD);
                let current = Style::default()
                    .fg(theme.accent_fg)
                    .bg(theme.accent)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
                #[derive(PartialEq, Eq, Clone, Copy)]
                enum Class {
                    Upcoming,
                    Sung,
                    Current,
                }
                let mut spans: Vec<Span<'static>> = Vec::new();
                if lead > 0 {
                    spans.push(Span::styled(" ".repeat(lead), base_style()));
                }
                let mut cur_class: Option<Class> = None;
                let mut acc = String::new();
                let flush = |spans: &mut Vec<Span<'static>>, class: Option<Class>, acc: &mut String| {
                    if acc.is_empty() {
                        return;
                    }
                    let mut style = match class {
                        Some(Class::Sung) => sung,
                        Some(Class::Current) => current,
                        _ => base,
                    };
                    if hovered {
                        style = style.add_modifier(Modifier::UNDERLINED);
                    }
                    spans.push(Span::styled(std::mem::take(acc), style));
                };
                for (ci, ch) in row.text.chars().enumerate() {
                    let class = match marks.get(ci).copied().flatten() {
                        Some((ws, we)) => match word_state(pos_eff, ws, we) {
                            WordState::Sung => Class::Sung,
                            WordState::Current => Class::Current,
                            WordState::Upcoming => Class::Upcoming,
                        },
                        None => Class::Upcoming,
                    };
                    if cur_class != Some(class) {
                        flush(&mut spans, cur_class, &mut acc);
                        cur_class = Some(class);
                    }
                    acc.push(ch);
                }
                flush(&mut spans, cur_class, &mut acc);
                frame.render_widget(Paragraph::new(Line::from(spans)).style(base_style()), row_rect);
                app.hit_regions.push(HitRegion { rect: text_rect, action: HitAction::LyricRow(row.line_idx) });
                continue;
            }
        }

        let mut style = match (row.kind, is_active) {
            (DispKind::Orig, true) => Style::default().fg(theme.accent).bg(c_bg()).add_modifier(Modifier::BOLD),
            (DispKind::Orig, false) => Style::default()
                .fg(if distance <= 1 { c_text() } else if distance <= 3 { c_muted() } else { c_dim() })
                .bg(c_bg()),
            (DispKind::Trans, true) => Style::default().fg(theme.accent2).bg(c_bg()).add_modifier(Modifier::BOLD),
            (DispKind::Trans, false) => Style::default()
                .fg(if distance <= 1 { c_muted() } else { c_dim() })
                .bg(c_bg()),
            (DispKind::Spacer, _) => Style::default().bg(c_bg()),
        };
        if hovered {
            style = style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
        }
        // Leading pad is rendered without underline; only the lyric text is
        // styled so the hover underline starts exactly at the first character.
        let mut spans: Vec<Span<'static>> = Vec::new();
        if lead > 0 {
            spans.push(Span::styled(" ".repeat(lead), base_style()));
        }
        spans.push(Span::styled(row.text.clone(), style));
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base_style()), row_rect);
        app.hit_regions.push(HitRegion { rect: text_rect, action: HitAction::LyricRow(row.line_idx) });
    }
}

// ---------------------------------------------------------------------------
// Bottom: full-width progress bar
// ---------------------------------------------------------------------------

fn render_bottom_progress(frame: &mut Frame, app: &mut App, rect: Rect) {
    if rect.width < 16 || rect.height == 0 {
        return;
    }
    let theme = app.theme;
    frame.render_widget(Block::default().style(base_style()), rect);
    let has_track = app.player.current.is_some();
    let duration = app.player.duration_ms;
    let pos = app.player.position_ms.min(if duration > 0 { duration } else { app.player.position_ms });

    let left_label = if has_track { fmt_ms(pos) } else { "--:--".to_string() };
    let right_label = if has_track && duration > 0 { fmt_ms(duration) } else { "--:--".to_string() };
    let time_style = if has_track { Style::default().fg(c_muted()).bg(c_bg()) } else { Style::default().fg(c_dim()).bg(c_bg()) };

    // "00:12 " + bar + " 00:36" spans the entire page width.
    let fixed = 5 + 1 + 1 + 6;
    let bar_w = rect.width.saturating_sub(fixed).max(4) as usize;
    let bar_x = rect.x + 6;
    let bar_rect = Rect::new(bar_x, rect.y, bar_w as u16, 1);
    let hovered = has_track && app.pointer_in(bar_rect);
    let filled = if has_track && duration > 0 {
        (((pos as f64 / duration as f64) * (bar_w.saturating_sub(1)) as f64).round() as usize).min(bar_w.saturating_sub(1))
    } else {
        0
    };

    let mut spans: Vec<Span<'static>> = Vec::with_capacity(7);
    spans.push(Span::styled(format!("{left_label} "), time_style));
    if has_track {
        let played_style = Style::default()
            .fg(if hovered { c_text() } else { theme.accent })
            .bg(c_bg())
            .add_modifier(Modifier::BOLD);
        let thumb_style = Style::default().fg(c_text()).bg(c_bg()).add_modifier(Modifier::BOLD);
        let rest_style = Style::default().fg(if hovered { c_muted() } else { c_dim() }).bg(c_bg());
        spans.push(Span::styled("━".repeat(filled), played_style));
        spans.push(Span::styled(if hovered { "◉" } else { "●" }.to_string(), thumb_style));
        spans.push(Span::styled("─".repeat(bar_w.saturating_sub(filled + 1)), rest_style));
        app.hit_regions.push(HitRegion { rect: bar_rect, action: HitAction::ProgressBar });
    } else {
        spans.push(Span::styled("─".repeat(bar_w), Style::default().fg(c_border()).bg(c_bg())));
    }
    spans.push(Span::styled(format!(" {right_label}"), time_style));
    frame.render_widget(Paragraph::new(Line::from(spans)).style(base_style()), rect);
}

// Re-export used by other UI modules (cover tile accents).
pub fn accent_for_pub(app: &App) -> Color {
    if matches!(app.theme.name, "terminal16" | "terminal256") {
        return app.theme.accent;
    }
    app.cover_loaded.as_ref().map(|c| rgb(c.accent)).unwrap_or_else(|| crate::theme::active_theme().accent)
}
