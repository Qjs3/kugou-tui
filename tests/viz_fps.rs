//! Verifies that spectrum emission is rate-limited by `visualizer.fps` in the
//! audio thread for both Mock and (structurally) any other backend.
use std::sync::mpsc;
use std::time::{Duration, Instant};

use kugou_tui::audio::mock::MockAudioBackend;
use kugou_tui::audio::{spawn_audio_backend, AudioCmd, AudioEvent};

fn count_spectrum(fps: u8, window: Duration) -> usize {
    let (tx, rx) = mpsc::channel::<AudioEvent>();
    let audio = spawn_audio_backend(MockAudioBackend::new(), move |ev| {
        let _ = tx.send(ev);
    });
    audio.send(AudioCmd::Load {
        source: "mock://viz-fps".into(),
        start_ms: 0,
        duration_hint: Some(60_000),
        volume: 70,
        muted: false,
        speed: 1.0,
    });
    audio.send(AudioCmd::ConfigureViz { enabled: true, fps });
    let deadline = Instant::now() + window;
    let mut spectra = 0usize;
    let mut nonzero = 0usize;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(AudioEvent::Spectrum(bands)) => {
                spectra += 1;
                if bands.iter().any(|&v| v > 0.05) {
                    nonzero += 1;
                }
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }
    audio.send(AudioCmd::Shutdown);
    assert!(nonzero > 0, "spectrum frames should contain non-silent data while playing");
    spectra
}

#[test]
fn spectrum_rate_follows_fps_setting() {
    // 10 fps over 500 ms -> about 5 frames (allow scheduler jitter)
    let low = count_spectrum(10, Duration::from_millis(520));
    assert!((2..=9).contains(&low), "10 fps produced {low} frames in 520ms");
    // 30 fps over 500 ms -> about 15 frames, clearly more than 10 fps
    let high = count_spectrum(30, Duration::from_millis(520));
    assert!((7..=24).contains(&high), "30 fps produced {high} frames in 520ms");
    assert!(high > low, "30 fps ({high}) should emit more frames than 10 fps ({low})");
}
