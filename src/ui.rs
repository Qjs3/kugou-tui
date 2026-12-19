//! Rendering: main shell, top bar, sidebar, player bar, list pages, search.
//! All functions are pure w.r.t. state except for recording hit regions,
//! cover placement plans and scroll offsets back into `App`.

use std::sync::Arc;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::*;
use crate::domain::*;
use crate::theme::Theme;
use crate::cover::{sample_halfblocks, DecodedCover, EffectiveCover, KittyPlacement};

pub const C_BG: Color = Color::Rgb(15, 23, 42);
pub const C_PANEL: Color = Color::Rgb(22, 31, 51);
pub const C_PANEL_HI: Color = Color::Rgb(30, 41, 59);
pub const C_BORDER: Color = Color::Rgb(51, 65, 85);
pub const C_TEXT: Color = Color::Rgb(226, 232, 240);
pub const C_MUTED: Color = Color::Rgb(148, 163, 184);
pub const C_DIM: Color = Color::Rgb(100, 116, 139);
pub const C_ACCENT: Color = Color::Rgb(56, 189, 248);
pub const C_ACCENT2: Color = Color::Rgb(167, 139, 250);
pub const C_GOOD: Color = Color::Rgb(74, 222, 128);
pub const C_WARN: Color = Color::Rgb(251, 191, 36);
pub const C_ERROR: Color = Color::Rgb(248, 113, 113);
pub const C_PINK: Color = Color::Rgb(244, 114, 182);
pub const C_SEL: Color = Color::Rgb(30, 58, 95);
pub const C_HOVER: Color = Color::Rgb(32, 45, 68);
pub const C_DARK: Color = Color::Rgb(15, 23, 42);

pub fn rgb(c: (u8, u8, u8)) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// Dynamic palette accessors: these read the active theme set at the start of
/// `render`, so every component follows the MD3-style dynamic colour scheme.
pub fn c_bg() -> Color { crate::theme::active_theme().bg }
pub fn c_panel() -> Color { crate::theme::active_theme().panel }
pub fn c_panel_hi() -> Color { crate::theme::active_theme().panel_hi }
pub fn c_border() -> Color { crate::theme::active_theme().border }
pub fn c_text() -> Color { crate::theme::active_theme().text }
pub fn c_muted() -> Color { crate::theme::active_theme().muted }
pub fn c_dim() -> Color { crate::theme::active_theme().dim }
pub fn c_accent() -> Color { crate::theme::active_theme().accent }
pub fn c_accent2() -> Color { crate::theme::active_theme().accent2 }
pub fn c_good() -> Color { crate::theme::active_theme().good }
pub fn c_warn() -> Color { crate::theme::active_theme().warn }
pub fn c_error() -> Color { crate::theme::active_theme().error }
pub fn c_pink() -> Color { crate::theme::active_theme().pink }
pub fn c_hover() -> Color { crate::theme::active_theme().hover }
pub fn c_sel() -> Color { crate::theme::active_theme().sel }

pub fn base_style() -> Style {
    Style::default().fg(c_text()).bg(c_bg())
}

pub fn panel_style() -> Style {
    Style::default().fg(c_text()).bg(c_panel())
}

pub fn accent_style() -> Style {
    Style::default().fg(c_accent()).add_modifier(Modifier::BOLD)
}
// ---- dynamic palette accessors end ----

/// Visual treatment for clickable text / tabs / buttons under the mouse.
pub fn hoverize(style: Style) -> Style {
    style.add_modifier(Modifier::REVERSED | Modifier::BOLD)
}

// ---------------------------------------------------------------------------
// Width-aware string helpers
// ---------------------------------------------------------------------------

pub fn sw(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

pub fn truncate_display(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if sw(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(ch);
        w += cw;
    }
    if max > 0 {
        out.push('…');
    }
    out
}

pub fn pad_right(s: &str, width: usize) -> String {
    let mut out = truncate_display(s, width);
    let w = sw(&out);
    if w < width {
        out.push_str(&" ".repeat(width - w));
    }
    out
}

/// Hard-wrap by display width (character level; good enough for CJK + Latin).
pub fn wrap_display(s: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return vec![];
    }
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > width && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            w = 0;
        }
        cur.push(ch);
        w += cw;
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

// ---------------------------------------------------------------------------
// Incremental line builder that records mouse hit regions
// ---------------------------------------------------------------------------

pub struct LineBuild {
    pub x: u16,
    pub y: u16,
    pub max: u16,
    pub spans: Vec<Span<'static>>,
}

impl LineBuild {
    pub fn new(x: u16, y: u16, width: u16) -> Self {
        Self { x, y, max: x.saturating_add(width), spans: Vec::new() }
    }

    pub fn plain(&mut self, s: impl Into<String>, style: Style) -> u16 {
        if self.x >= self.max {
            return 0;
        }
        let s = s.into();
        let avail = (self.max - self.x) as usize;
        let t = truncate_display(&s, avail);
        let w = sw(&t) as u16;
        if w == 0 {
            return 0;
        }
        self.spans.push(Span::styled(t, style));
        self.x += w;
        w
    }

    pub fn raw(&mut self, s: impl Into<String>, style: Style) {
        let s = s.into();
        let w = sw(&s) as u16;
        self.spans.push(Span::styled(s, style));
        self.x = self.x.saturating_add(w);
    }

    pub fn space(&mut self, n: usize, style: Style) {
        if self.x >= self.max {
            return;
        }
        let n = n.min((self.max - self.x) as usize);
        if n > 0 {
            self.spans.push(Span::styled(" ".repeat(n), style));
            self.x += n as u16;
        }
    }

    /// Clickable text: registers a hit region covering the printed text and
    /// automatically applies the hover treatment when the pointer is over it.
    pub fn click(&mut self, s: impl Into<String>, style: Style, app: &mut App, action: HitAction) -> u16 {
        if self.x >= self.max {
            return 0;
        }
        let start = self.x;
        let avail = (self.max - start) as usize;
        let s = s.into();
        let t = truncate_display(&s, avail);
        let w = sw(&t) as u16;
        if w == 0 {
            return 0;
        }
        let rect = Rect::new(start, self.y, w, 1);
        let style = if app.pointer_in(rect) { hoverize(style) } else { style };
        self.spans.push(Span::styled(t, style));
        self.x += w;
        app.hit_regions.push(HitRegion { rect, action });
        w
    }

    /// Clickable region with a fixed width (padded text).
    pub fn click_width(&mut self, s: impl Into<String>, width: u16, style: Style, app: &mut App, action: HitAction) {
        let start = self.x;
        let s = s.into();
        let w = width.min(self.max.saturating_sub(start));
        let text = pad_right(&s, width as usize);
        let rect = Rect::new(start, self.y, w, 1);
        let style = if w > 0 && app.pointer_in(rect) { hoverize(style) } else { style };
        self.raw(text, style);
        if w > 0 {
            app.hit_regions.push(HitRegion { rect, action });
        }
    }

    pub fn pad_to(&mut self, end_x: u16, style: Style) {
        let target = end_x.min(self.max);
        if target > self.x {
            let n = (target - self.x) as usize;
            self.spans.push(Span::styled(" ".repeat(n), style));
            self.x = target;
        }
    }

    pub fn line(self) -> Line<'static> {
        Line::from(self.spans)
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

pub fn render(frame: &mut Frame, app: &mut App) {
    crate::theme::set_active_theme(app.theme);
    let area = frame.area();
    app.last_area = area;
    app.hit_regions.clear();
    app.cover_plans.clear();
    app.hover_layer = HoverLayer::Base;

    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        render_too_small(frame, area);
        return;
    }

    frame.render_widget(Block::default().style(base_style()), area);

    // Main pages reserve the bottom row for the dynamic key-hint bar. The player
    // page uses its own full-height layout with the progress bar as the very
    // bottom row; its hint bar is only shown while a modal overlay is open.
    let now_playing = app.route == Route::NowPlaying;
    let show_hint = !now_playing || app.overlay.is_some();
    let content_area = if show_hint {
        Rect::new(area.x, area.y, area.width, area.height.saturating_sub(1))
    } else {
        area
    };
    let hint_area = Rect::new(area.x, area.y + area.height.saturating_sub(1), area.width, 1);

    if now_playing {
        crate::ui_nowplaying::render_now_playing(frame, app, content_area);
    } else {
        render_main(frame, app, content_area);
    }

    if app.overlay.is_some() {
        // Overlays sit above everything; drop any Kitty image so it cannot bleed through.
        app.cover_plans.clear();
        app.hover_layer = HoverLayer::Overlay;
        crate::ui_overlay::render_overlay(frame, app, area);
    }

    if show_hint {
        // Hint bar last so it always reflects the active overlay / focus / nav mode.
        app.hover_layer = if app.overlay.is_some() { HoverLayer::Overlay } else { HoverLayer::Base };
        crate::ui_hints::render_hint_bar(frame, app, hint_area, content_area);
    }
    crate::ui_overlay::render_toast(frame, app, content_area);
}

fn render_too_small(frame: &mut Frame, area: Rect) {
    frame.render_widget(Block::default().style(base_style()), area);
    let lines = vec![
        Line::styled("终端尺寸过小", Style::default().fg(c_error()).add_modifier(Modifier::BOLD)),
        Line::raw(""),
        Line::styled(
            format!("当前：{} × {}    最低要求：{} × {}", area.width, area.height, MIN_WIDTH, MIN_HEIGHT),
            Style::default().fg(c_text()),
        ),
        Line::styled("请放大终端窗口后继续（不会丢失播放状态）。", Style::default().fg(c_muted())),
    ];
    let w = area.width.saturating_sub(2).min(60);
    let h = lines.len() as u16;
    let rect = Rect::new(area.x + area.width.saturating_sub(w) / 2, area.y + area.height.saturating_sub(h) / 2, w, h);
    frame.render_widget(Paragraph::new(lines).style(base_style()).alignment(ratatui::layout::Alignment::Center), rect);
}

fn render_main(frame: &mut Frame, app: &mut App, area: Rect) {
    // Taller top bar (2 rows) and bottom player bar (4 rows) for a more
    // comfortable layout and larger click targets.
    let [top, body, bar] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(0),
        Constraint::Length(4),
    ])
    .areas(area);

    render_top_bar(frame, app, top);

    let expanded = !app.sidebar_collapsed;
    let sb_w: u16 = if area.width >= 110 {
        if expanded {
            24
        } else {
            4
        }
    } else if expanded {
        4
    } else {
        0
    };
    let [sb, content] = Layout::horizontal([Constraint::Length(sb_w), Constraint::Min(0)]).areas(body);
    if sb_w > 0 {
        render_sidebar(frame, app, sb, sb_w >= 20);
    }
    let inner = Rect::new(
        content.x.saturating_add(1),
        content.y,
        content.width.saturating_sub(2),
        content.height,
    );
    let content_rect = if inner.width >= 10 && inner.height >= 3 { inner } else { content };
    render_content(frame, app, content_rect);

    render_player_bar(frame, app, bar);
}

// ---------------------------------------------------------------------------
// Top bar
// ---------------------------------------------------------------------------

fn render_top_bar(frame: &mut Frame, app: &mut App, area: Rect) {
    frame.render_widget(Block::default().style(panel_style()), area);
    let theme = app.theme;
    let y = area.y;
    let mut b = LineBuild::new(area.x + 1, y, area.width.saturating_sub(1));
    let dim = Style::default().fg(c_dim()).bg(c_panel());
    let norm = Style::default().fg(c_text()).bg(c_panel());
    let panel = Style::default().bg(c_panel());

    b.click(" ☰ ", Style::default().fg(theme.accent).bg(c_panel()), app, HitAction::SidebarToggle);
    let back_style = if app.back.is_empty() { dim } else { Style::default().fg(c_text()).bg(c_panel()) };
    b.click("◀", back_style, app, HitAction::TopBack);
    b.space(1, norm);
    let fwd_style = if app.forward.is_empty() { dim } else { Style::default().fg(c_text()).bg(c_panel()) };
    b.click("▶", fwd_style, app, HitAction::TopForward);
    b.space(1, norm);
    b.plain("│", Style::default().fg(c_border()).bg(c_panel()));
    b.space(1, norm);

    // Page-tab switcher: ‹ previous / next page tab › (same order as digits 1..8)
    let arrow_style = Style::default().fg(c_muted()).bg(c_panel());
    b.click("‹", arrow_style, app, HitAction::PageTabPrev);
    b.space(1, norm);
    let crumb = app.route_title();
    b.plain(truncate_display(&crumb, 24), Style::default().fg(theme.accent2).bg(c_panel()).add_modifier(Modifier::BOLD));
    b.space(1, norm);
    b.click("›", arrow_style, app, HitAction::PageTabNext);

    let width = area.width as usize;
    let net = "● 在线";
    let user = if app.vip_identity().is_some() { "已登录" } else { "未登录" };
    let cache = format!("队列{}", app.player.queue.len());
    if width >= 104 {
        let status = format!("{net} · {user} · {cache} · {}", app.audio_label);
        let status_w = sw(&status);
        let search_w: usize = 22;
        let search_x = (area.x as usize + width).saturating_sub(1 + status_w + 2 + search_w);
        let min_x = b.x as usize + 3;
        if search_x > min_x {
            b.pad_to(search_x as u16, norm);
            b.click_width(
                "⌕ 搜索歌曲/歌词… (/)",
                search_w as u16,
                Style::default().fg(c_muted()).bg(c_panel_hi()),
                app,
                HitAction::TopSearch,
            );
            b.space(2, norm);
            let st = Style::default().fg(c_muted()).bg(c_panel());
            b.plain(pad_right(&status, status_w), st);
        } else {
            b.space(2, panel);
        }
    } else {
        let compact = format!("{net}·{user}·{}", app.player.queue.len());
        let cw = sw(&compact);
        let end = area.x + area.width - 1;
        if (b.x as usize + cw + 1) < end as usize {
            b.pad_to((end as usize - cw) as u16, norm);
            b.plain(compact, Style::default().fg(c_muted()).bg(c_panel()));
        }
    }
    let line = b.line();
    frame.render_widget(Paragraph::new(line).style(panel_style()), Rect::new(area.x, area.y, area.width, 1));
    if area.height > 1 {
        let rule = "─".repeat(area.width as usize);
        frame.render_widget(
            Paragraph::new(Line::styled(rule, Style::default().fg(c_border()).bg(c_panel()))),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );
    }
}

// ---------------------------------------------------------------------------
// Sidebar
// ---------------------------------------------------------------------------

fn sidebar_is_current(app: &App, kind: &SidebarKind) -> bool {
    match kind {
        SidebarKind::Nav(route) => &app.route == route,
        SidebarKind::Playlist(id) => app.route == Route::Playlist(id.clone()),
        SidebarKind::Account => app.route == Route::Account,
        SidebarKind::Settings => app.route == Route::Settings,
        _ => false,
    }
}

fn sidebar_cover_geometry(inner: Rect, full: bool) -> Option<(u16, Rect, Rect)> {
    // Small / compact layouts hide the preview so navigation entries keep room.
    if !full || inner.width < 16 || inner.height < 24 {
        return None;
    }
    // Fill the full sidebar inner width; keep square pixels (terminal cells 1:2)
    // so the cover takes inner_width / 2 rows, with one horizontal divider above.
    let cover_cols = inner.width;
    let cover_rows = (cover_cols / 2).max(3);
    let footer_h = cover_rows + 1;
    if footer_h + 2 > inner.height {
        return None;
    }
    let y = inner.y + inner.height - cover_rows;
    let cover = Rect::new(inner.x, y, cover_cols, cover_rows);
    Some((footer_h, cover, cover))
}

fn sidebar_cover_state(app: &App) -> (Option<Arc<DecodedCover>>, String, bool) {
    // Use the preview target tracked during update() (which has the previous
    // frame's hit regions). Recomputing from `hit_regions` here would fail
    // because render_sidebar runs before render_content rebuilds row hit regions.
    let target_id = app
        .preview_song_id
        .clone()
        .or_else(|| app.player.current_song_id().map(str::to_owned));
    let target_ref = target_id
        .as_deref()
        .and_then(|id| app.songs.get(id))
        .and_then(|s| s.cover.clone());
    let cover = target_ref.as_ref().and_then(|reference| {
        app.cover_loaded
            .as_ref()
            .filter(|c| &c.key == reference)
            .cloned()
            .or_else(|| {
                app.preview_cover_loaded
                    .as_ref()
                    .filter(|c| &c.key == reference)
                    .cloned()
            })
            .or_else(|| app.cover_cache.get(reference).cloned())
    });
    let loading = cover.is_none()
        && target_ref
            .as_deref()
            .map(|r| {
                app.cover_pending.as_deref() == Some(r)
                    || app.preview_cover_pending.as_deref() == Some(r)
            })
            .unwrap_or(false);
    let title = target_id
        .as_deref()
        .and_then(|id| app.songs.get(id))
        .map(|s| s.title.clone())
        .unwrap_or_default();
    (cover, title, loading)
}

fn draw_sidebar_cover(frame: &mut Frame, app: &mut App, interior: Rect, _full: bool) {
    if interior.width == 0 || interior.height == 0 {
        return;
    }
    let (cover, title, loading) = sidebar_cover_state(app);
    let bg = c_panel();
    frame.render_widget(Block::default().style(Style::default().bg(bg)), interior);
    match app.cover_protocol {
        EffectiveCover::Kitty => {
            if let Some(c) = cover.clone() {
                app.cover_plans.push(KittyPlacement {
                    key: format!("sidebar:{}:{}x{}", c.key, interior.width, interior.height),
                    png: c.png.clone(),
                    cols: interior.width,
                    rows: interior.height,
                    x: interior.x,
                    y: interior.y,
                });
            } else {
                let label = if loading { "…" } else { "♪" };
                frame.render_widget(
                    Paragraph::new(Line::styled(
                        truncate_display(label, interior.width as usize),
                        Style::default().fg(c_dim()).bg(bg),
                    )),
                    Rect::new(interior.x, interior.y, interior.width, 1),
                );
            }
        }
        EffectiveCover::Halfblock => {
            if let Some(c) = cover.clone() {
                render_halfblock_cover(frame, &c, interior.width, interior.height, interior.x, interior.y);
            } else {
                let label = if loading { "…" } else { "♪" };
                frame.render_widget(
                    Paragraph::new(Line::styled(
                        truncate_display(label, interior.width as usize),
                        Style::default().fg(c_dim()).bg(bg),
                    )),
                    Rect::new(interior.x, interior.y, interior.width, 1),
                );
            }
        }
        EffectiveCover::Ascii => {
            if let Some(c) = cover.clone() {
                if let Some(img) = c.image() {
                    let lines: Vec<Line<'static>> = crate::cover::ascii_art(&img, interior.width, interior.height)
                        .into_iter()
                        .map(|l| Line::styled(l, Style::default().fg(c_dim()).bg(bg)))
                        .collect();
                    frame.render_widget(Paragraph::new(lines), interior);
                }
            } else {
                let label = if loading { "…" } else { "♪" };
                frame.render_widget(
                    Paragraph::new(Line::styled(
                        truncate_display(label, interior.width as usize),
                        Style::default().fg(c_dim()).bg(bg),
                    )),
                    Rect::new(interior.x, interior.y, interior.width, 1),
                );
            }
        }
        EffectiveCover::Tile => {
            let label = if title.is_empty() {
                "♪".to_string()
            } else {
                title.chars().next().unwrap_or('♪').to_string()
            };
            let color = if matches!(app.theme.name, "terminal16" | "terminal256") {
                app.theme.accent
            } else {
                cover.as_ref().map(|c| rgb(c.accent)).unwrap_or_else(c_accent)
            };
            render_tile(frame, interior, &label, color);
        }
        EffectiveCover::Off => {
            let label = if loading { "…" } else { "♪" };
            frame.render_widget(
                Paragraph::new(Line::styled(
                    truncate_display(label, interior.width as usize),
                    Style::default().fg(c_dim()).bg(bg),
                )),
                Rect::new(interior.x, interior.y, interior.width, 1),
            );
        }
    }
}

fn render_sidebar(frame: &mut Frame, app: &mut App, area: Rect, full: bool) {
    frame.render_widget(Block::default().style(panel_style()), area);
    let entries = app.sidebar_entries();

    // (row, entry, selectable ordinal)
    let mut rows: Vec<(usize, SidebarEntry, Option<usize>)> = Vec::new();
    let mut ordinal = 0usize;
    for (row, e) in entries.into_iter().enumerate() {
        if e.header && !full {
            continue;
        }
        let ord = if e.header {
            None
        } else {
            let o = ordinal;
            ordinal += 1;
            Some(o)
        };
        rows.push((row, e, ord));
    }

    let inner = if full {
        let block = Block::bordered()
            .border_style(Style::default().fg(c_border()).bg(c_panel()))
            .style(panel_style());
        let r = block.inner(area);
        frame.render_widget(block, area);
        r
    } else {
        // rail: leave the right-most column as a separator line
        let buf = frame.buffer_mut();
        let border_style = Style::default().fg(c_border()).bg(c_panel());
        for y in area.y..area.y + area.height {
            buf.set_string(area.x + area.width.saturating_sub(1), y, "│", border_style);
        }
        Rect::new(area.x, area.y, area.width.saturating_sub(1), area.height)
    };
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    // Bottom-left cover footer (current playing song, or hovered/selected song preview).
    let cover_geom = sidebar_cover_geometry(inner, full);
    let footer_h = cover_geom.map(|(h, _, _)| h).unwrap_or(0);
    let visible = inner.height.saturating_sub(footer_h) as usize;

    if visible > 0 {
        let selected_row_pos = rows
            .iter()
            .position(|(_, _, ord)| *ord == Some(app.sidebar_selected))
            .unwrap_or(0);
        let start = if selected_row_pos >= visible {
            selected_row_pos + 1 - visible
        } else {
            0
        };

        let y_start = inner.y;
        for (i, (_row, entry, ord)) in rows.iter().enumerate().skip(start).take(visible) {
            let y = y_start + (i - start) as u16;
            let area_y = Rect::new(inner.x, y, inner.width, 1);
            if entry.header {
                let text = pad_right(&truncate_display(&entry.label, inner.width as usize), inner.width as usize);
                frame.render_widget(
                    Paragraph::new(Line::styled(text, Style::default().fg(c_dim()).bg(c_panel()).add_modifier(Modifier::ITALIC))),
                    area_y,
                );
                continue;
            }
            let ord = ord.unwrap_or(0);
            let selected = ord == app.sidebar_selected;
            let current = sidebar_is_current(app, &entry.kind);
            let hovered = app.pointer_in(area_y);
            let theme = app.theme;
            let mut style = Style::default().fg(c_text()).bg(if hovered { c_hover() } else { c_panel() });
            if current {
                style = style.fg(theme.accent).add_modifier(Modifier::BOLD);
            }
            if selected && app.focus == FocusPane::Sidebar {
                style = style.bg(theme.selection).fg(c_text()).add_modifier(Modifier::BOLD);
            } else if selected {
                style = style.add_modifier(Modifier::BOLD);
            }
            if hovered {
                if !(selected && app.focus == FocusPane::Sidebar) {
                    style = style.bg(c_hover()).fg(if current { theme.accent } else { c_text() });
                }
                style = style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
            }

            let line = if full {
                let marker = if selected { "▌" } else { " " };
                let text = format!("{marker}{} {}", entry.icon, entry.label);
                Line::styled(pad_right(&text, inner.width as usize), style)
            } else {
                let marker = if selected { "▌" } else { " " };
                let text = format!("{marker}{}", entry.icon);
                Line::styled(pad_right(&text, inner.width as usize), style)
            };
            frame.render_widget(Paragraph::new(line).style(Style::default().bg(c_panel())), area_y);
            app.hit_regions.push(HitRegion {
                rect: Rect::new(inner.x, y, inner.width, 1),
                action: HitAction::SidebarEntry(ord),
            });
        }
    }

    if let Some((_h, cover_rect, interior)) = cover_geom {
        // Horizontal divider between navigation entries and the cover preview;
        // the cover itself has no separate frame and fills the sidebar width.
        let divider_y = cover_rect.y.saturating_sub(1);
        frame.render_widget(
            Paragraph::new(Line::styled(
                "─".repeat(inner.width as usize),
                Style::default().fg(c_border()).bg(c_panel()),
            )),
            Rect::new(inner.x, divider_y, inner.width, 1),
        );
        draw_sidebar_cover(frame, app, interior, full);
    }
}

// ---------------------------------------------------------------------------
// Player bar
// ---------------------------------------------------------------------------

pub fn play_state_icon(app: &App) -> &'static str {
    match app.player.state {
        PlayerState::Playing => "⏸",
        PlayerState::Paused => "▶",
        PlayerState::Loading { .. } | PlayerState::Buffering => "…",
        PlayerState::Error { .. } => "↻",
        PlayerState::Idle => "▶",
    }
}

/// Renders "00:12 ━━━●──── 03:36" into the area and registers ProgressBar.
pub fn render_progress_row(frame: &mut Frame, app: &mut App, rect: Rect, panel: bool) {
    if rect.width < 16 || rect.height == 0 {
        return;
    }
    let bg = if panel { c_panel() } else { c_bg() };
    let normal = Style::default().fg(c_text()).bg(bg);
    let dim = Style::default().fg(c_dim()).bg(bg);
    let has_track = app.player.current.is_some();
    let duration = app.player.duration_ms;
    let pos = app.player.position_ms.min(if duration > 0 { duration } else { pos_placeholder(app) });

    let theme = app.theme;
    let left_label = if has_track { fmt_ms(pos) } else { "--:--".into() };
    let right_label = if has_track && duration > 0 { fmt_ms(duration) } else { "--:--".into() };
    let time_style = if has_track { Style::default().fg(c_text()).bg(bg) } else { dim };

    let fixed = 5 + 1 + 1 + 5; // left, gap, gap, right
    let bar_w = rect.width.saturating_sub(fixed as u16 + 1) as usize;
    let bar_w = bar_w.max(4);

    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.push(Span::styled(left_label, time_style));
    spans.push(Span::styled(" ", normal));
    let bar_x = rect.x + 6;
    let bar_rect = Rect::new(bar_x, rect.y, bar_w as u16, 1);
    let hovered = has_track && app.pointer_in(bar_rect);
    let filled = if has_track && duration > 0 {
        ((pos as f64 / duration as f64) * (bar_w.saturating_sub(1)) as f64).round() as usize
    } else {
        0
    };
    let filled = filled.min(bar_w.saturating_sub(1));
    if has_track {
        let accent = Style::default()
            .fg(if hovered { c_text() } else { theme.accent })
            .bg(bg)
            .add_modifier(if hovered { Modifier::UNDERLINED | Modifier::BOLD } else { Modifier::empty() });
        let rest = Style::default().fg(if hovered { c_muted() } else { c_border() }).bg(bg);
        let thumb = Style::default().fg(c_text()).bg(bg).add_modifier(Modifier::BOLD);
        spans.push(Span::styled("━".repeat(filled), accent));
        spans.push(Span::styled(if hovered { "◉" } else { "●" }, thumb));
        let rem = bar_w.saturating_sub(filled + 1);
        spans.push(Span::styled("─".repeat(rem), rest));
        if bar_x + bar_w as u16 <= rect.x + rect.width {
            app.hit_regions.push(HitRegion { rect: bar_rect, action: HitAction::ProgressBar });
        }
    } else {
        spans.push(Span::styled("─".repeat(bar_w), Style::default().fg(c_border()).bg(bg)));
    }
    spans.push(Span::styled(" ", normal));
    spans.push(Span::styled(right_label, time_style));

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
        rect,
    );
}

fn pos_placeholder(_app: &App) -> u64 {
    0
}

/// Draw a half-block cover inside `rect` (uses inner rows; leaves rest blank).
pub fn render_halfblock_cover(frame: &mut Frame, cover: &DecodedCover, cols: u16, rows: u16, x: u16, y: u16) {
    let Some(img) = cover.image() else { return };
    let cells = sample_halfblocks(&img, cols, rows);
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(rows as usize);
    for row in cells {
        let spans: Vec<Span<'static>> = row
            .into_iter()
            .map(|(top, bottom)| Span::styled("▀", Style::default().fg(rgb(top)).bg(rgb(bottom))))
            .collect();
        lines.push(Line::from(spans));
    }
    let rect = Rect::new(x, y, cols, rows);
    frame.render_widget(Paragraph::new(lines), rect);
}

/// Tile placeholder (initial letter / icon) with a background derived from `color`.
pub fn render_tile(frame: &mut Frame, rect: Rect, label: &str, color: Color) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let style = Style::default().fg(c_text()).bg(color).add_modifier(Modifier::BOLD);
    let lines: Vec<Line<'static>> = (0..rect.height)
        .map(|i| {
            if i == rect.height / 2 {
                let text = truncate_display(label, rect.width as usize);
                let pad = (rect.width as usize).saturating_sub(sw(&text)) / 2;
                Line::from(vec![
                    Span::styled(" ".repeat(pad), style),
                    Span::styled(text, style),
                ])
            } else {
                Line::styled(" ".repeat(rect.width as usize), style)
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).style(Style::default().bg(color)), rect);
}

fn accent_for(app: &App) -> Color {
    // Terminal palette themes must render exclusively with the terminal's own
    // colours; only the RGB themes use the cover's true-colour accent.
    if matches!(app.theme.name, "terminal16" | "terminal256") {
        return app.theme.accent;
    }
    app.cover_loaded
        .as_ref()
        .map(|c| rgb(c.accent))
        .unwrap_or_else(c_accent)
}

fn render_player_bar(frame: &mut Frame, app: &mut App, area: Rect) {
    frame.render_widget(Block::default().style(panel_style()), area);
    // Four rows inside the bar: top hairline + info / progress / controls.
    if area.height > 0 {
        let rule = "─".repeat(area.width as usize);
        frame.render_widget(
            Paragraph::new(Line::styled(rule, Style::default().fg(c_border()).bg(c_panel()))),
            Rect::new(area.x, area.y, area.width, 1),
        );
    }
    let inner_x = area.x + 1;
    let inner_w = area.width.saturating_sub(2);
    let row0 = Rect::new(inner_x, area.y + 1, inner_w, 1);
    let row1 = Rect::new(inner_x, area.y + 2, inner_w, 1);
    let row2 = Rect::new(inner_x, area.y + 3, inner_w, 1);

    let panel = panel_style();
    let theme = app.theme;
    let dim = Style::default().fg(c_dim()).bg(c_panel());
    let has_track = app.player.current.is_some();
    let current_song = app.player.current_song_id().and_then(|id| app.songs.get(id)).cloned();

    // ---- row 0: thumbnail + title/artist + badges ----
    let mut b = LineBuild::new(row0.x, row0.y, row0.width);
    let thumb_rect = Rect::new(row0.x, row0.y, 2, 1);
    let cover_accent = accent_for(app);
    let kitty_thumb = app.cover_protocol == EffectiveCover::Kitty
        && app.cover_loaded.is_some()
        && row0.width >= 100
        && app.overlay.is_none();
    if kitty_thumb {
        if let Some(c) = &app.cover_loaded {
            app.cover_plans.push(KittyPlacement {
                key: format!("bar:{}:2x1", c.key),
                png: c.png.clone(),
                cols: 2,
                rows: 1,
                x: row0.x,
                y: row0.y,
            });
        }
        b.raw("  ", panel);
    } else if matches!(app.cover_protocol, EffectiveCover::Halfblock | EffectiveCover::Kitty) && app.cover_loaded.is_some() {
        let cover = app.cover_loaded.clone().unwrap();
        render_halfblock_cover(frame, &cover, 2, 1, row0.x, row0.y);
        b.raw("  ", panel);
    } else if has_track {
        let label = current_song.as_ref().map(|s| s.title.chars().next().unwrap_or('♪').to_string()).unwrap_or_else(|| "♪".into());
        render_tile(frame, thumb_rect, &label, cover_accent);
        b.raw("  ", panel);
    } else {
        b.plain("♪ ", dim);
    }
    // thumbnail click region (whole 2 cells) -> NowPlaying
    app.hit_regions.push(HitRegion { rect: thumb_rect, action: HitAction::PlayNowPlaying });
    b.space(1, panel);

    let right_badge = if has_track {
        let fav = current_song.as_ref().map(|s| app.library.is_favorite(&s.id)).unwrap_or(false);
        let state_badge = match &app.player.state {
            PlayerState::Loading { .. } => " · 加载中…",
            PlayerState::Buffering => " · 缓冲中…",
            PlayerState::Error { .. } => " · 播放失败",
            _ => "",
        };
        format!(
            "{}{}{} · {} · 音量{}%{}",
            if fav { "♥ " } else { "" },
            app.audio_label,
            state_badge,
            app.player.mode.label(),
            app.player.volume,
            if app.player.muted { "（静音）" } else { "" }
        )
    } else {
        format!("{} · {}", app.audio_label, app.player.mode.label())
    };
    let right_w = sw(&right_badge).min(row0.width as usize / 3);
    let left_budget = (row0.width as usize).saturating_sub(2 + 1 + right_w + 1);
    let mut used = 0usize;
    if let Some(song) = &current_song {
        let icon = play_state_icon(app);
        let title = format!("{icon} {}", song.title);
        let title_t = truncate_display(&title, left_budget.saturating_sub(2));
        used += sw(&title_t);
        b.plain(title_t, Style::default().fg(theme.accent).bg(c_panel()).add_modifier(Modifier::BOLD));
        let artist = format!(" — {}", app.artist_names(song));
        let rem = left_budget.saturating_sub(used);
        if rem > 2 {
            b.plain(truncate_display(&artist, rem), Style::default().fg(c_muted()).bg(c_panel()));
        }
    } else {
        b.plain("未在播放", Style::default().fg(c_muted()).bg(c_panel()).add_modifier(Modifier::BOLD));
        let hint = " · 按 / 搜索，或从首页选一首歌开始";
        let rem = left_budget.saturating_sub(sw("未在播放"));
        if rem > 2 {
            b.plain(truncate_display(hint, rem), dim);
        }
    }
    let right_x = row0.x + row0.width - right_w as u16;
    if right_x > b.x {
        b.pad_to(right_x, panel);
        let badge_style = if has_track { Style::default().fg(c_muted()).bg(c_panel()) } else { dim };
        b.plain(truncate_display(&right_badge, right_w), badge_style);
    }
    frame.render_widget(Paragraph::new(b.line()).style(panel), row0);
    // The whole top info row of the player bar opens Now Playing (not just the
    // thumbnail at the far left). Push after the row so it is the active hit.
    app.hit_regions.push(HitRegion {
        rect: Rect::new(area.x, row0.y, area.width, 1),
        action: HitAction::PlayNowPlaying,
    });

    // ---- row 1: progress ----
    render_progress_row(frame, app, row1, true);

    // ---- row 2: controls ----
    let right_text = format!("− {}% + {}", app.player.volume, if app.player.muted { "M!" } else { "M" });
    let right_w = sw(&right_text) as u16;
    let left_w = row2.width.saturating_sub(right_w + 1);

    let mut c = LineBuild::new(row2.x, row2.y, left_w);
    let btn = Style::default().fg(c_text()).bg(c_panel()).add_modifier(Modifier::BOLD);
    let btn_dis = Style::default().fg(c_dim()).bg(c_panel());
    let accent = Style::default().fg(theme.accent).bg(c_panel()).add_modifier(Modifier::BOLD);
    let sep = Style::default().fg(c_border()).bg(c_panel());

    let transport_style = if has_track { btn } else { btn_dis };
    // Prev/next have one extra cell of clickable padding on each side.
    if has_track {
        c.click(" ⏮ ", transport_style, app, HitAction::PlayPrev);
    } else {
        c.plain(" ⏮ ", transport_style);
    }
    let toggle_icon = if has_track { play_state_icon(app) } else { "▶" };
    if has_track {
        c.click(toggle_icon, accent, app, HitAction::PlayToggle);
    } else {
        c.plain(toggle_icon, transport_style);
    }
    if has_track {
        c.click(" ⏭ ", transport_style, app, HitAction::PlayNext);
    } else {
        c.plain(" ⏭ ", transport_style);
    }
    c.plain(" ", panel);
    c.plain("│", sep);
    c.plain(" ", panel);
    let mode_style = if has_track { Style::default().fg(theme.accent2).bg(c_panel()).add_modifier(Modifier::BOLD) } else { btn_dis };
    let mode_text = format!("{} {}", app.player.mode.icon(), app.player.mode.label());
    if has_track {
        c.click(mode_text, mode_style, app, HitAction::PlayMode);
    } else {
        c.plain(mode_text, mode_style);
    }
    c.plain(" ", panel);
    c.plain("│", sep);
    c.plain(" ", panel);
    let fav = current_song.as_ref().map(|s| app.library.is_favorite(&s.id)).unwrap_or(false);
    let heart_style = if fav { Style::default().fg(c_pink()).bg(c_panel()).add_modifier(Modifier::BOLD) } else { transport_style };
    if has_track {
        c.click(if fav { "♥" } else { "♡" }, heart_style, app, HitAction::PlayHeart);
    } else {
        c.plain(if fav { "♥" } else { "♡" }, heart_style);
    }
    c.plain(" ", panel);
    if has_track {
        c.click("＋", btn, app, HitAction::PlayAdd);
    } else {
        c.plain("＋", btn_dis);
    }
    c.plain(" ", panel);
    c.click("≡", btn, app, HitAction::PlayQueue);
    c.plain(" ", panel);
    c.click("▣", btn, app, HitAction::PlayNowPlaying);
    c.plain(" ", panel);
    let viz_style = if app.cfg.visualizer.enabled { accent } else { btn };
    c.click("▁▂", viz_style, app, HitAction::PlayViz);
    frame.render_widget(Paragraph::new(c.line()).style(panel), Rect::new(row2.x, row2.y, left_w, 1));

    // Right-aligned volume / mute group with precise hit regions.
    let mut r = LineBuild::new(row2.x + left_w + 1, row2.y, right_w);
    r.click("−", btn, app, HitAction::PlayVolumeDown);
    r.plain(" ", panel);
    r.plain(format!("{}%", app.player.volume), Style::default().fg(c_text()).bg(c_panel()));
    r.plain(" ", panel);
    r.click("+", btn, app, HitAction::PlayVolumeUp);
    r.plain(" ", panel);
    let mute_style = if app.player.muted { Style::default().fg(c_error()).bg(c_panel()).add_modifier(Modifier::BOLD) } else { btn };
    r.click(if app.player.muted { "M!" } else { "M" }, mute_style, app, HitAction::PlayMute);
    frame.render_widget(Paragraph::new(r.line()).style(panel), Rect::new(row2.x + left_w + 1, row2.y, right_w, 1));
}

// ---------------------------------------------------------------------------
// Content pages & generic row list
// ---------------------------------------------------------------------------

pub fn ensure_scroll(scroll: &mut usize, sel: usize, rows: &[PageRow], height: usize, follow_selection: bool) -> usize {
    if height == 0 || rows.is_empty() {
        *scroll = 0;
        return 0;
    }
    let mut s = *scroll;
    if follow_selection {
        if let Some(row_idx) = selected_row_index(rows, sel) {
            if row_idx < s {
                s = row_idx;
            }
            if row_idx >= s + height {
                s = row_idx + 1 - height;
            }
        }
    }
    let max_scroll = rows.len().saturating_sub(height);
    if s > max_scroll {
        s = max_scroll;
    }
    *scroll = s;
    s
}

pub fn row_line(row: &PageRow, selected: bool, width: usize, theme: &Theme, hovered: bool, playing: bool) -> Line<'static> {
    let width = width.max(4);
    let base_bg = if selected {
        theme.selection
    } else if hovered {
        c_hover()
    } else if playing {
        // Whole-row light highlight for the currently playing song.
        theme.panel_hi
    } else {
        c_bg()
    };
    let prefix_style = Style::default().fg(if selected || playing { theme.accent } else { c_dim() }).bg(base_bg).add_modifier(Modifier::BOLD);
    let mut title_mods = Modifier::BOLD;
    if hovered {
        title_mods |= Modifier::UNDERLINED;
    }
    let title_style = Style::default()
        .fg(c_text())
        .bg(base_bg)
        .add_modifier(title_mods);
    let sub_style = Style::default().fg(if selected || hovered || playing { c_text() } else { c_muted() }).bg(base_bg);
    let right_style = Style::default().fg(if selected || playing { theme.accent } else { c_dim() }).bg(base_bg);

    let inner = width.saturating_sub(2);
    let mut spans = Vec::new();
    spans.push(Span::styled(if selected { "▌ " } else { "  " }, prefix_style));

    match &row.kind {
        RowKind::Header => {
            let text = pad_right(&row.title, inner);
            spans.push(Span::styled(
                text,
                Style::default().fg(theme.accent2).bg(c_bg()).add_modifier(Modifier::BOLD),
            ));
            return Line::from(spans);
        }
        _ => {}
    }

    let check_w = if row.check.is_some() { 4 } else { 0 };
    if let Some(checked) = row.check {
        let check_style = Style::default()
            .fg(if checked { theme.accent } else { c_dim() })
            .bg(base_bg)
            .add_modifier(Modifier::BOLD);
        spans.push(Span::styled(if checked { "[x] " } else { "[ ] " }, check_style));
    }
    let content_inner = inner.saturating_sub(check_w);
    let right = truncate_display(&row.right, content_inner / 3);
    let rw = sw(&right);
    let left_w = content_inner.saturating_sub(if rw > 0 { rw + 2 } else { 0 });
    let title_full = sw(&row.title);
    let sub_full = sw(&row.subtitle);
    let has_sub = sub_full > 0;
    let gap = if has_sub { 2 } else { 0 };

    let title_w = if title_full + gap + sub_full <= left_w {
        title_full
    } else if left_w > 30 {
        (left_w * 52 / 100).clamp(14, title_full.max(14)).min(left_w)
    } else {
        left_w.min(title_full.max(left_w.saturating_sub(gap).min(title_full)))
    };
    let title_t = truncate_display(&row.title, title_w);
    let tw = sw(&title_t);
    spans.push(Span::styled(title_t, title_style));
    let mut used = tw;
    if has_sub && used + gap < left_w {
        let remain = left_w - used - gap;
        let sub_t = truncate_display(&row.subtitle, remain);
        let stw = sw(&sub_t);
        if stw > 0 {
            spans.push(Span::styled("  ", sub_style));
            spans.push(Span::styled(sub_t, sub_style));
            used += 2 + stw;
        }
    }
    if used < left_w {
        spans.push(Span::styled(" ".repeat(left_w - used), Style::default().bg(base_bg)));
    }
    if rw > 0 {
        spans.push(Span::styled("  ", Style::default().bg(base_bg)));
        spans.push(Span::styled(right, right_style));
    }
    // Account for wide-char rounding so the selection background fills the row.
    let total_w = 2 + check_w + left_w + if rw > 0 { rw + 2 } else { 0 };
    if total_w < width {
        spans.push(Span::styled(" ".repeat(width - total_w), Style::default().bg(base_bg)));
    }
    Line::from(spans)
}

pub fn render_empty_state(frame: &mut Frame, rect: Rect, icon: &str, title: &str, hints: &[&str]) {
    let mut lines = vec![
        Line::raw(""),
        Line::styled(format!("{icon}  {title}"), Style::default().fg(c_text()).add_modifier(Modifier::BOLD)),
        Line::raw(""),
    ];
    for h in hints {
        lines.push(Line::styled(format!("  {h}"), Style::default().fg(c_muted())));
    }
    let y = rect.y + rect.height.saturating_sub(lines.len() as u16 + 3) / 2;
    let area = Rect::new(rect.x, y, rect.width, (lines.len() as u16).min(rect.height));
    frame.render_widget(
        Paragraph::new(lines).style(base_style()).wrap(Wrap { trim: false }),
        area,
    );
}

/// Render a PageRow list with selection, scrolling and hit regions.
pub fn render_rows(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    rows: &[PageRow],
    sel: usize,
    scroll_in: usize,
    follow_selection: bool,
) -> usize {
    if area.height == 0 || area.width == 0 {
        return 0;
    }
    let height = area.height as usize;
    app.content_viewport_height = height;
    let mut scroll = scroll_in;
    let scroll = ensure_scroll(&mut scroll, sel, rows, height, follow_selection);
    let buf = frame.buffer_mut();
    // paint base background
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_style(base_style());
                cell.set_symbol(" ");
            }
        }
    }
    let theme = app.theme;
    let current_song = app.player.current_song_id().map(str::to_owned);
    let mut selectable_ordinal = rows.iter().take(scroll).filter(|r| r.is_selectable()).count();
    for (i, row) in rows.iter().skip(scroll).take(height).enumerate() {
        let y = area.y + i as u16;
        let rect = Rect::new(area.x, y, area.width, 1);
        let selected = row.is_selectable() && selectable_ordinal == sel;
        let hovered = row.is_selectable() && app.pointer_in(rect);
        let playing = current_song.as_deref().map(|cur| match &row.kind {
            RowKind::Song(id) => id == cur,
            RowKind::QueueItem(uid) => app
                .player
                .queue
                .iter()
                .find(|q| &q.uid == uid)
                .map(|q| q.song_id == cur)
                .unwrap_or(false),
            _ => false,
        }).unwrap_or(false);
        let line = row_line(row, selected, area.width as usize, &theme, hovered, playing);
        frame.render_widget(Paragraph::new(line).style(base_style()), rect);
        if row.is_selectable() {
            app.hit_regions.push(HitRegion { rect, action: HitAction::PageRow(selectable_ordinal) });
            selectable_ordinal += 1;
        }
    }
    scroll
}

fn render_content(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.route == Route::Search {
        render_search_page(frame, app, area);
        return;
    }

    let rows = app.current_rows();
    let sel = app.current_list_state().sel;
    let empty: Option<(&str, &str, Vec<&str>)> = match app.route {
        Route::Favorites if rows.is_empty() => Some((
            "♡",
            "还没有喜欢的歌曲",
            vec!["在任意页面选中歌曲按 F（或点击播放条 ♥）即可收藏", "收藏采用乐观更新：写入失败会自动回滚并提示", "试试在首页或搜索中选一首歌"],
        )),
        Route::Recent if rows.is_empty() => Some((
            "◷",
            "还没有播放记录",
            vec!["播放任意歌曲后会自动记录在这里", "最近播放会持久化，重启后仍然保留"],
        )),
        Route::Queue if rows.is_empty() => Some((
            "≡",
            "播放队列是空的",
            vec!["在首页 / 搜索选中歌曲按 Enter 播放", "按 A 打开加入歌单弹层（不影响队列）；按 Q 可随时打开队列抽屉"],
        )),
        _ => None,
    };
    if let Some((icon, title, hints)) = empty {
        render_empty_state(frame, area, icon, title, &hints);
        return;
    }

    let state = app.current_list_state();
    let new_scroll = render_rows(frame, app, area, &rows, sel, state.scroll, !state.manual_scroll);
    app.set_current_scroll(new_scroll);
}

// ---------------------------------------------------------------------------
// Search page
// ---------------------------------------------------------------------------

fn render_search_page(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.height < 4 {
        return;
    }
    let theme = app.theme;
    let [input_row, tabs_row, list_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .areas(area);

    // Input row
    let editing = app.search.editing;
    let field_style = if editing {
        Style::default().fg(c_text()).bg(c_panel_hi())
    } else {
        Style::default().fg(c_text()).bg(c_panel())
    };
    let hint = if editing {
        "  Enter 搜索并记入历史 · Esc 退出输入 · Ctrl+U 清空".to_string()
    } else {
        "  / 或点击继续编辑 · O 切分类".to_string()
    };
    let hint_w = sw(&hint).min(area.width as usize / 2);
    let field_w = (area.width as usize).saturating_sub(2 + hint_w + 1).max(12);
    let mut b = LineBuild::new(input_row.x, input_row.y, input_row.width);
    b.plain("⌕ ", Style::default().fg(theme.accent).bg(c_bg()).add_modifier(Modifier::BOLD));
    let text = if app.search.input.is_empty() {
        "输入歌名 / 歌手 / 专辑 / 歌单 / 歌词关键词…".to_string()
    } else if editing {
        let chars: Vec<char> = app.search.input.chars().collect();
        let cur = app.search.cursor.min(chars.len());
        let before: String = chars[..cur].iter().collect();
        let after: String = chars[cur..].iter().collect();
        format!("{before}▏{after}")
    } else {
        app.search.input.clone()
    };
    let placeholder = app.search.input.is_empty();
    let field_x = b.x;
    let field_w_u = field_w.min(area.width.saturating_sub(2) as usize) as u16;
    let field_rect = Rect::new(field_x, input_row.y, field_w_u, 1);
    let hovered = app.pointer_in(field_rect);
    let field_text = pad_right(&text, field_w);
    let mut style = if placeholder && !editing {
        Style::default().fg(c_dim()).bg(c_panel())
    } else {
        field_style
    };
    if hovered {
        style = style.bg(c_hover()).add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
    }
    b.raw(field_text, style);
    app.hit_regions.push(HitRegion { rect: field_rect, action: HitAction::TopSearch });
    if hint_w > 2 {
        b.plain(truncate_display(&hint, hint_w), Style::default().fg(c_dim()).bg(c_bg()));
    }
    frame.render_widget(Paragraph::new(b.line()).style(base_style()), input_row);

    // Tabs row
    let mut t = LineBuild::new(tabs_row.x, tabs_row.y, tabs_row.width);
    t.plain("  ", base_style());
    for kind in SearchKind::ALL {
        let active = app.search.kind == kind;
        let style = if active {
            Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(c_muted()).bg(c_bg())
        };
        let label = format!(" {} ", kind.label());
        t.click(label, style, app, HitAction::SearchTab(kind));
        t.plain(" ", base_style());
    }
    t.plain(
        " O 或 [ ] 切换 · 点击标签",
        Style::default().fg(c_dim()).bg(c_bg()),
    );
    frame.render_widget(Paragraph::new(t.line()).style(base_style()), tabs_row);

    let query = app.search.input.trim().to_string();
    let rows = app.search_visible_rows();
    let sel = app.search.sel;
    let scroll = app.search.scroll;

    // Loading / error / empty states
    if !query.is_empty() && app.search.status == SearchStatus::Loading {
        if rows.is_empty() {
            render_empty_state(frame, list_area, "◌", "搜索中…", &[&format!("关键词：「{query}」")]);
            return;
        }
    }
    if !query.is_empty() && app.search.status == SearchStatus::Error {
        let err = app.search.error.clone().unwrap_or_else(|| "未知错误".into());
        render_empty_state(
            frame,
            list_area,
            "⚠",
            "搜索失败",
            &[&err, "检查网络或 Provider 后按 Enter 重试", "Esc 退出输入 · / 重新输入关键词"],
        );
        return;
    }
    if !query.is_empty() && app.search.status == SearchStatus::Done && rows.is_empty() {
        render_empty_state(
            frame,
            list_area,
            "⌕",
            &format!("没有找到「{query}」的相关结果"),
            &["换个关键词试试，或在搜索页用 O 或 [ ] 切换分类", "支持歌曲、歌手、专辑、歌单、歌词（含译文）关键词", "按 Esc 退出输入后再按 / 修改关键词"],
        );
        return;
    }
    if rows.is_empty() {
        render_empty_state(frame, list_area, "⌕", "输入关键词开始搜索", &["支持歌曲 / 歌手 / 专辑 / 歌单 / 歌词", "也可以从历史记录或热门搜索中快速开始"]);
        return;
    }
    let follow_selection = !app.search.manual_scroll;
    let new_scroll = render_rows(frame, app, list_area, &rows, sel, scroll, follow_selection);
    app.search.scroll = new_scroll;
}
