//! Background playback / lock-screen control interface (P1).
//!
//! Terminals do not expose a system media session, so the default
//! [`NoopMediaControls`] does nothing. Desktop integrations (MPRIS on Linux,
//! Windows SMTC, macOS Now Playing) can implement this trait and receive
//! `on_*` calls whenever playback state changes, then forward external
//! Play/Pause/Next/Prev commands back into the app.

use crate::domain::{PlayerState, Song};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    SeekRelative(i64),
    SetVolume(u8),
}

pub trait MediaControls: Send + Sync {
    fn update_now_playing(&self, song: Option<&Song>, state: &PlayerState, position_ms: u64, duration_ms: u64);
    fn poll_commands(&self) -> Vec<MediaCommand> {
        Vec::new()
    }
    /// MPRIS-style capability badge shown in logs / docs.
    fn backend_name(&self) -> &'static str {
        "noop"
    }
}

/// Default implementation for plain terminals.
#[derive(Debug, Default)]
pub struct NoopMediaControls;

impl MediaControls for NoopMediaControls {
    fn update_now_playing(&self, _song: Option<&Song>, _state: &PlayerState, _position_ms: u64, _duration_ms: u64) {}
}

/// In-memory implementation used by tests and as a reference adapter shape.
#[derive(Debug, Default)]
pub struct RecordingMediaControls {
    pub last: std::sync::Mutex<Option<(String, PlayerState, u64, u64)>>,
}

impl MediaControls for RecordingMediaControls {
    fn update_now_playing(&self, song: Option<&Song>, state: &PlayerState, position_ms: u64, duration_ms: u64) {
        if let Ok(mut g) = self.last.lock() {
            *g = Some((song.map(|s| s.title.clone()).unwrap_or_default(), state.clone(), position_ms, duration_ms));
        }
    }
    fn backend_name(&self) -> &'static str {
        "recording"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_adapter_sees_now_playing_updates() {
        let c = RecordingMediaControls::default();
        let song = Song { title: "夜航船".into(), ..Default::default() };
        c.update_now_playing(Some(&song), &PlayerState::Playing, 1200, 36000);
        let last = c.last.lock().unwrap().clone().unwrap();
        assert_eq!(last.0, "夜航船");
        assert_eq!(last.1, PlayerState::Playing);
        assert_eq!(last.2, 1200);
        assert_eq!(last.3, 36000);
        assert!(c.poll_commands().is_empty());
        assert_eq!(NoopMediaControls.backend_name(), "noop");
    }
}
