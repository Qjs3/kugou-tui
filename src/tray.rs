//! Desktop tray icon (StatusNotifierItem / AppIndicator) backed by `ksni`.
//!
//! Only started when `tray_enabled` is turned on in Settings (default off).
//! Left click opens the main page; right click shows the playback/settings/quit
//! menu. All menu actions are forwarded to the app event loop as
//! [`Msg::Tray`] so playback and configuration stay owned by one thread.

use std::sync::mpsc::Sender;

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;
use ksni::{Category, Icon, MenuItem, Status, ToolTip, Tray};

use crate::app::{Msg, TrayAction};
use crate::mpris::MprisSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrayView {
    playing: bool,
    title: String,
    tooltip: String,
    can_next: bool,
    can_prev: bool,
}

impl TrayView {
    fn from_snapshot(snapshot: &MprisSnapshot) -> Self {
        let title = if snapshot.has_track && !snapshot.title.is_empty() {
            snapshot.title.clone()
        } else {
            "kgm".into()
        };
        let tooltip = if snapshot.has_track && !snapshot.title.is_empty() {
            let artists = snapshot.artists.join(" / ");
            if artists.is_empty() {
                format!("{} · {}", snapshot.title, snapshot.playback_status)
            } else {
                format!("{} — {}", snapshot.title, artists)
            }
        } else {
            "酷狗音乐 TUI".into()
        };
        Self {
            playing: snapshot.playing,
            title,
            tooltip,
            can_next: snapshot.can_go_next,
            can_prev: snapshot.can_go_previous,
        }
    }
}

#[derive(Debug)]
struct KgmTray {
    tx: Sender<Msg>,
    view: TrayView,
}

impl KgmTray {
    fn activate_action(&self, action: TrayAction) {
        let _ = self.tx.send(Msg::Tray(action));
    }
}

impl Tray for KgmTray {
    const MENU_ON_ACTIVATE: bool = false;

    fn id(&self) -> String {
        "kgm".into()
    }

    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn status(&self) -> Status {
        Status::Active
    }

    fn title(&self) -> String {
        self.view.title.clone()
    }

    fn icon_name(&self) -> String {
        "audio-x-generic".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        tray_icons()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            icon_name: "audio-x-generic".into(),
            icon_pixmap: Vec::new(),
            title: "kgm".into(),
            description: self.view.tooltip.clone(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.activate_action(TrayAction::OpenMain);
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.activate_action(TrayAction::OpenMain);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let toggle_label = if self.view.playing { "暂停" } else { "继续" };
        let toggle_icon = if self.view.playing {
            "media-playback-pause"
        } else {
            "media-playback-start"
        };
        vec![
            StandardItem {
                label: toggle_label.into(),
                icon_name: toggle_icon.into(),
                activate: Box::new(|tray: &mut Self| tray.activate_action(TrayAction::TogglePlay)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "下一首".into(),
                icon_name: "media-skip-forward".into(),
                enabled: self.view.can_next,
                activate: Box::new(|tray: &mut Self| tray.activate_action(TrayAction::Next)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "上一首".into(),
                icon_name: "media-skip-backward".into(),
                enabled: self.view.can_prev,
                activate: Box::new(|tray: &mut Self| tray.activate_action(TrayAction::Prev)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "设置".into(),
                icon_name: "preferences-system".into(),
                activate: Box::new(|tray: &mut Self| tray.activate_action(TrayAction::Settings)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "退出".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|tray: &mut Self| tray.activate_action(TrayAction::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Handle to the running tray service. Dropping/shutting down removes the icon.
pub struct TrayService {
    handle: Handle<KgmTray>,
    view: TrayView,
}

impl TrayService {
    pub fn start(tx: Sender<Msg>, snapshot: &MprisSnapshot) -> Result<Self, String> {
        let view = TrayView::from_snapshot(snapshot);
        let tray = KgmTray { tx, view: view.clone() };
        let handle = tray.spawn().map_err(|e| e.to_string())?;
        Ok(Self { handle, view })
    }

    pub fn update(&mut self, snapshot: &MprisSnapshot) {
        let view = TrayView::from_snapshot(snapshot);
        if view == self.view {
            return;
        }
        let next = view.clone();
        self.handle.update(move |tray: &mut KgmTray| {
            tray.view = next;
        });
        self.view = view;
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    pub fn shutdown(self) {
        self.handle.shutdown().wait();
    }
}

/// Crisp 64px/32px ARGB32 icon (blue rounded square + white beamed music note).
fn tray_icons() -> Vec<Icon> {
    vec![make_icon(64), make_icon(32)]
}

fn make_icon(size: u32) -> Icon {
    let s = size as f32;
    let mut data = vec![0u8; (size * size * 4) as usize];
    let radius = s * 0.22;
    let note_head = s * 0.105;
    let head_a = (s * 0.37, s * 0.70);
    let head_b = (s * 0.69, s * 0.61);
    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            // Rounded square background
            let qx = (px - s * 0.5).abs() - (s * 0.5 - radius);
            let qy = (py - s * 0.5).abs() - (s * 0.5 - radius);
            let dist = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius;
            if dist > 0.6 {
                continue;
            }
            // Diagonal blue gradient
            let t = (px + py) / (2.0 * s);
            let bg = (
                (18.0 + 28.0 * t) as u8,
                (150.0 + 50.0 * t) as u8,
                (235.0 + 20.0 * t) as u8,
            );
            let mut color = bg;
            let mut alpha = 255u8;
            // Note heads
            let in_head = |c: (f32, f32)| ((px - c.0).powi(2) + (py - c.1).powi(2)).sqrt() <= note_head;
            let stem_w = (s * 0.045).max(1.5);
            let in_stem_a = (px - s * 0.445).abs() <= stem_w && py >= s * 0.24 && py <= head_a.1;
            let in_stem_b = (px - s * 0.765).abs() <= stem_w && py >= s * 0.17 && py <= head_b.1;
            // Slanted beam connecting stem tops
            let beam_top_l = (s * 0.445, s * 0.24);
            let beam_top_r = (s * 0.765, s * 0.17);
            let beam_bot_l = (s * 0.445, s * 0.36);
            let beam_bot_r = (s * 0.765, s * 0.29);
            let in_beam = {
                let t = ((px - beam_top_l.0) / (beam_top_r.0 - beam_top_l.0)).clamp(0.0, 1.0);
                let top = beam_top_l.1 + t * (beam_top_r.1 - beam_top_l.1);
                let bot = beam_bot_l.1 + t * (beam_bot_r.1 - beam_bot_l.1);
                px >= beam_top_l.0 && px <= beam_top_r.0 && py >= top && py <= bot
            };
            if in_head(head_a) || in_head(head_b) || in_stem_a || in_stem_b || in_beam {
                color = (248, 250, 255);
            }
            // Anti-aliased outer edge
            if dist > -0.6 {
                alpha = (((0.6 - dist) / 1.2).clamp(0.0, 1.0) * 255.0) as u8;
            }
            let idx = ((y * size + x) * 4) as usize;
            data[idx] = alpha;
            data[idx + 1] = color.0;
            data[idx + 2] = color.1;
            data[idx + 3] = color.2;
        }
    }
    Icon { width: size as i32, height: size as i32, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_view_reflects_playback_and_menu_labels() {
        let mut snap = MprisSnapshot::default();
        let view = TrayView::from_snapshot(&snap);
        assert!(!view.playing);
        assert_eq!(view.tooltip, "酷狗音乐 TUI");

        snap.has_track = true;
        snap.title = "夜航船".into();
        snap.artists = vec!["陈默".into(), "林深".into()];
        snap.playing = true;
        snap.can_go_next = true;
        snap.can_go_previous = true;
        let view = TrayView::from_snapshot(&snap);
        assert!(view.playing);
        assert_eq!(view.title, "夜航船");
        assert_eq!(view.tooltip, "夜航船 — 陈默 / 林深");
        assert!(view.can_next && view.can_prev);
    }

    #[test]
    fn generated_icons_have_valid_argb_dimensions() {
        for icon in tray_icons() {
            assert_eq!(icon.width, icon.height);
            assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
            // Some pixels are opaque and some are transparent (rounded corners).
            assert!(icon.data.chunks_exact(4).any(|p| p[0] == 255));
            assert!(icon.data.chunks_exact(4).any(|p| p[0] == 0));
        }
    }
}
