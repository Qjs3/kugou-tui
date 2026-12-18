//! Audio backend abstraction. Commands are sent over a channel to a dedicated
//! backend thread; events come back through a callback (wired into the app's
//! message channel by the runtime).

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

pub mod mock;
pub mod mpv;

#[derive(Debug, Clone)]
pub enum AudioCmd {
    Load {
        source: String,
        start_ms: u64,
        duration_hint: Option<u64>,
        volume: u8,
        muted: bool,
        speed: f32,
    },
    Play,
    Pause,
    Seek(u64),
    SetVolume { volume: u8, muted: bool },
    SetSpeed(f32),
    Stop,
    /// Enable/disable spectrum emission and cap its rate.
    ConfigureViz { enabled: bool, fps: u8 },
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum AudioEvent {
    Started { duration_ms: Option<u64> },
    Position(u64),
    Buffering(bool),
    Ended,
    Error(String),
    Spectrum(Vec<f32>),
}

pub trait AudioBackend: Send {
    fn load(&mut self, source: &str, start_ms: u64, duration_hint: Option<u64>) -> Result<(), String>;
    fn play(&mut self) -> Result<(), String>;
    fn pause(&mut self) -> Result<(), String>;
    fn seek(&mut self, pos_ms: u64) -> Result<(), String>;
    fn set_volume(&mut self, volume: u8, muted: bool) -> Result<(), String>;
    fn set_speed(&mut self, speed: f32) -> Result<(), String>;
    fn stop(&mut self) -> Result<(), String>;
    fn poll(&mut self) -> Vec<AudioEvent>;
    /// `None` means the backend cannot analyse audio; the UI disables the visualizer.
    fn spectrum(&mut self) -> Option<Vec<f32>> {
        None
    }
}

#[derive(Clone)]
pub struct AudioHandle {
    tx: Sender<AudioCmd>,
}

impl<T: AudioBackend + ?Sized> AudioBackend for Box<T> {
    fn load(&mut self, source: &str, start_ms: u64, duration_hint: Option<u64>) -> Result<(), String> {
        (**self).load(source, start_ms, duration_hint)
    }
    fn play(&mut self) -> Result<(), String> { (**self).play() }
    fn pause(&mut self) -> Result<(), String> { (**self).pause() }
    fn seek(&mut self, pos_ms: u64) -> Result<(), String> { (**self).seek(pos_ms) }
    fn set_volume(&mut self, volume: u8, muted: bool) -> Result<(), String> { (**self).set_volume(volume, muted) }
    fn set_speed(&mut self, speed: f32) -> Result<(), String> { (**self).set_speed(speed) }
    fn stop(&mut self) -> Result<(), String> { (**self).stop() }
    fn poll(&mut self) -> Vec<AudioEvent> { (**self).poll() }
    fn spectrum(&mut self) -> Option<Vec<f32>> { (**self).spectrum() }
}

impl AudioHandle {
    pub fn send(&self, cmd: AudioCmd) {
        let _ = self.tx.send(cmd);
    }

    /// A handle whose receiver is already gone: commands are accepted and
    /// silently dropped. Useful for headless UI tests.
    pub fn null() -> Self {
        let (tx, _rx) = mpsc::channel();
        Self { tx }
    }
}

/// Spawn the backend thread. The closure receives every backend event.
pub fn spawn_audio_backend<B>(mut backend: B, on_event: impl Fn(AudioEvent) + Send + 'static) -> AudioHandle
where
    B: AudioBackend + 'static,
{
    let (tx, rx): (Sender<AudioCmd>, Receiver<AudioCmd>) = mpsc::channel();
    thread::Builder::new()
        .name("kgm-audio".into())
        .spawn(move || {
            let mut viz_enabled = false;
            let mut viz_interval = Duration::from_millis(66);
            let mut last_viz = Instant::now();
            loop {
                let mut shutdown = false;
                match rx.recv_timeout(Duration::from_millis(16)) {
                    Ok(AudioCmd::Shutdown) => shutdown = true,
                    Ok(cmd) => {
                        if let AudioCmd::ConfigureViz { enabled, fps } = cmd {
                            viz_enabled = enabled;
                            let fps = fps.clamp(1, 60) as u64;
                            viz_interval = Duration::from_millis((1000 / fps).max(1));
                            // emit first frame immediately after enabling
                            last_viz = Instant::now() - viz_interval;
                        } else {
                            let res = match cmd {
                                AudioCmd::Load { source, start_ms, duration_hint, volume, muted, speed } => {
                                    let r = backend.load(&source, start_ms, duration_hint);
                                    if r.is_ok() {
                                        let _ = backend.set_volume(volume, muted);
                                        let _ = backend.set_speed(speed);
                                    }
                                    r
                                }
                                AudioCmd::Play => backend.play(),
                                AudioCmd::Pause => backend.pause(),
                                AudioCmd::Seek(ms) => backend.seek(ms),
                                AudioCmd::SetVolume { volume, muted } => backend.set_volume(volume, muted),
                                AudioCmd::SetSpeed(s) => backend.set_speed(s),
                                AudioCmd::Stop => backend.stop(),
                                AudioCmd::ConfigureViz { .. } | AudioCmd::Shutdown => Ok(()),
                            };
                            if let Err(e) = res {
                                on_event(AudioEvent::Error(e));
                            }
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                for ev in backend.poll() {
                    on_event(ev);
                }
                // Spectrum frames are rate-limited centrally so `visualizer.fps`
                // applies to every backend (Mock, mpv, future backends).
                if viz_enabled && last_viz.elapsed() >= viz_interval {
                    last_viz = Instant::now();
                    if let Some(bands) = backend.spectrum() {
                        on_event(AudioEvent::Spectrum(bands));
                    }
                }
                if shutdown {
                    let _ = backend.stop();
                    break;
                }
            }
        })
        .expect("spawn audio thread");
    AudioHandle { tx }
}
