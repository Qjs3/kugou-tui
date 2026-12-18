//! Silent, clock-driven audio backend for tests, headless demos and machines
//! without mpv. Produces the same event stream as a real backend.

use std::time::Instant;

use super::{AudioBackend, AudioEvent};

pub struct MockAudioBackend {
    loaded: bool,
    playing: bool,
    paused: bool,
    position_ms: f64,
    duration_ms: u64,
    speed: f32,
    volume: u8,
    muted: bool,
    last_tick: Instant,
    started_sent: bool,
    last_position_emitted: u64,
    ended: bool,
    pending: Vec<AudioEvent>,
}

impl Default for MockAudioBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockAudioBackend {
    pub fn new() -> Self {
        Self {
            loaded: false,
            playing: false,
            paused: false,
            position_ms: 0.0,
            duration_ms: 180_000,
            speed: 1.0,
            volume: 70,
            muted: false,
            last_tick: Instant::now(),
            started_sent: false,
            last_position_emitted: 0,
            ended: false,
            pending: Vec::new(),
        }
    }

    fn advance(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f64() * 1000.0;
        self.last_tick = now;
        if self.loaded && self.playing && !self.paused && !self.ended {
            self.position_ms += dt * self.speed as f64;
            if self.position_ms >= self.duration_ms as f64 {
                self.position_ms = self.duration_ms as f64;
                self.playing = false;
                self.ended = true;
                self.pending.push(AudioEvent::Ended);
            }
        }
    }
}

impl AudioBackend for MockAudioBackend {
    fn load(&mut self, source: &str, start_ms: u64, duration_hint: Option<u64>) -> Result<(), String> {
        if source.trim().is_empty() {
            return Err("空音源".into());
        }
        if source.contains("mock-fail") {
            return Err(format!("无法打开音源: {source}"));
        }
        self.loaded = true;
        self.playing = true;
        self.paused = false;
        self.ended = false;
        self.started_sent = false;
        self.duration_ms = duration_hint.unwrap_or(180_000).max(1000);
        self.position_ms = start_ms.min(self.duration_ms) as f64;
        self.last_position_emitted = self.position_ms as u64;
        self.last_tick = Instant::now();
        self.pending.push(AudioEvent::Started { duration_ms: Some(self.duration_ms) });
        Ok(())
    }

    fn play(&mut self) -> Result<(), String> {
        if !self.loaded {
            return Err("尚未加载音频".into());
        }
        if self.ended {
            self.position_ms = 0.0;
            self.ended = false;
            self.pending.push(AudioEvent::Started { duration_ms: Some(self.duration_ms) });
        }
        self.playing = true;
        self.paused = false;
        self.last_tick = Instant::now();
        Ok(())
    }

    fn pause(&mut self) -> Result<(), String> {
        self.advance();
        self.paused = true;
        Ok(())
    }

    fn seek(&mut self, pos_ms: u64) -> Result<(), String> {
        self.position_ms = pos_ms.min(self.duration_ms) as f64;
        self.ended = false;
        self.last_tick = Instant::now();
        self.pending.push(AudioEvent::Position(self.position_ms as u64));
        Ok(())
    }

    fn set_volume(&mut self, volume: u8, muted: bool) -> Result<(), String> {
        self.volume = volume.min(100);
        self.muted = muted;
        Ok(())
    }

    fn set_speed(&mut self, speed: f32) -> Result<(), String> {
        self.speed = speed.clamp(0.25, 4.0);
        self.last_tick = Instant::now();
        Ok(())
    }

    fn stop(&mut self) -> Result<(), String> {
        self.loaded = false;
        self.playing = false;
        self.paused = false;
        self.ended = false;
        self.position_ms = 0.0;
        Ok(())
    }

    fn poll(&mut self) -> Vec<AudioEvent> {
        self.advance();
        if self.loaded && !self.started_sent {
            self.started_sent = true;
        }
        let mut out = std::mem::take(&mut self.pending);
        if self.loaded && !self.ended || (self.ended && self.position_ms as u64 != self.last_position_emitted) {
            let pos = self.position_ms as u64;
            if pos != self.last_position_emitted {
                self.last_position_emitted = pos;
                out.push(AudioEvent::Position(pos));
            }
        }
        out
    }

    fn spectrum(&mut self) -> Option<Vec<f32>> {
        // Rate limiting (visualizer.fps) is handled by the audio thread.
        const BANDS: usize = 24;
        let active = self.loaded && self.playing && !self.paused && !self.ended;
        let t = self.position_ms / 1000.0;
        let speed = self.speed.max(0.1) as f64;
        let bands = (0..BANDS)
            .map(|i| {
                if !active {
                    return 0.0;
                }
                let f = i as f64 / BANDS as f64;
                let env = (1.0 - f).powf(0.7) * 0.65 + 0.15;
                let wave = 0.5
                    + 0.28 * ((t * (2.2 + f * 5.0) * speed) + i as f64 * 0.63).sin()
                    + 0.22 * ((t * (4.7 + f * 9.0) * speed) + i as f64 * 1.31).sin();
                (env * wave).clamp(0.03, 1.0) as f32
            })
            .collect();
        Some(bands)
    }
}
