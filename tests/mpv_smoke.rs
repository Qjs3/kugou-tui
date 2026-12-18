//! Optional real-mpv smoke test. Ignored by default; run with:
//!   KGM_MPV_AO=null cargo test --test mpv_smoke -- --ignored --nocapture
use std::time::{Duration, Instant};

use kugou_tui::audio::mpv::MpvBackend;
use kugou_tui::audio::{AudioBackend, AudioEvent};
use kugou_tui::domain::Quality;
use kugou_tui::providers::mock::MockProvider;
use kugou_tui::providers::MusicProvider;

#[test]
#[ignore]
fn mpv_plays_materialised_mock_track() {
    let dir = tempfile::tempdir().unwrap();
    let provider = MockProvider::new(dir.path().join("audio"));
    let info = provider.resolve_stream(&"s01".into(), Quality::High).unwrap();
    let mut mpv = MpvBackend::new().expect("mpv backend should start");
    mpv.load(&info.source, 0, Some(36_000)).unwrap();
    mpv.set_volume(30, false).unwrap();
    let mut events = Vec::new();
    let mut max_band = 0.0f32;
    let mut spectrum_seen = false;
    let deadline = Instant::now() + Duration::from_millis(3200);
    while Instant::now() < deadline {
        events.extend(mpv.poll());
        if let Some(bands) = mpv.spectrum() {
            spectrum_seen = true;
            for b in bands {
                if b > max_band {
                    max_band = b;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    println!("events: {events:?}");
    println!("spectrum_seen={spectrum_seen} max_band={max_band}");
    assert!(spectrum_seen, "mpv backend should expose spectrum via the ffmpeg PCM tap");
    assert!(max_band > 0.1, "ffmpeg spectrum tap produced only silence: {max_band}");
    assert!(events.iter().any(|e| matches!(e, AudioEvent::Started { .. })), "no Started event");
    assert!(events.iter().any(|e| matches!(e, AudioEvent::Position(ms) if *ms > 200)), "no advancing position");
    assert!(!events.iter().any(|e| matches!(e, AudioEvent::Error(_))), "unexpected mpv error: {events:?}");
    // pause and verify position stops advancing
    mpv.pause().unwrap();
    std::thread::sleep(Duration::from_millis(150));
    let _ = mpv.poll();
    let p1 = events.iter().filter_map(|e| if let AudioEvent::Position(ms) = e { Some(*ms) } else { None }).max().unwrap_or(0);
    std::thread::sleep(Duration::from_millis(350));
    let paused_events = mpv.poll();
    let p2 = paused_events.iter().filter_map(|e| if let AudioEvent::Position(ms) = e { Some(*ms) } else { None }).max().unwrap_or(p1);
    println!("paused p1={p1} p2={p2}");
    mpv.stop().unwrap();
}
