//! Live-network integration tests against the real Kugou endpoints. Ignored by
//! default; run manually with internet access:
//!   cargo test --test kugou_live -- --ignored --nocapture
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kugou_tui::auth::{AuthBackend, QrKind, QrPoll, QrTicket};
use kugou_tui::domain::*;
use kugou_tui::providers::kugou::{KugouAuthBackend, KugouProvider, KugouSession};
use kugou_tui::providers::MusicProvider;

#[test]
#[ignore]
fn live_search_song_lyrics_and_cover() {
    let p = KugouProvider::new(KugouSession::default());
    let res = p.search(&SearchRequest { query: "夜航船 萨吉".into(), kind: SearchKind::All }).expect("live search");
    assert!(!res.songs.is_empty(), "expected online search results");
    let s = &res.songs[0];
    println!("first song: id={} title={} artists={:?} album={:?} dur={} cover={:?}", s.id, s.title, s.display_artists, s.display_album, s.duration_ms, s.cover);
    assert!(s.id.len() >= 32);
    let raw = p.lyrics(&s.id).expect("live lyrics");
    let text = raw.text.clone().unwrap_or_default();
    let is_krc = kugou_tui::lyrics::looks_like_krc_for_test(&text);
    println!("lyrics: {} chars, krc={} sample={:?}", text.len(), is_krc, text.lines().skip(9).take(4).collect::<Vec<_>>());
    assert!(!text.is_empty(), "expected lyrics content");
    let doc = kugou_tui::lyrics::parse_lyrics(&raw).expect("parse online lyrics");
    let words: usize = doc.lines.iter().map(|l| l.words.len()).sum();
    println!("parsed: lines={} words={} has_translation={} first_text={:?}", doc.lines.len(), words, doc.has_translation, doc.lines.first().map(|l| l.text.clone()));
    assert!(doc.lines.len() > 5, "expected parsed lyric lines");
    assert!(is_krc && words > 20, "online song should yield word-level KRC lyrics");
    if let Some(c) = &s.cover {
        let img = p.cover(c).expect("live cover download");
        println!("cover: {} bytes {}", img.bytes.len(), img.mime);
        assert!(img.bytes.len() > 1000);
    }
    // Anonymous stream resolution of a VIP track may legitimately fail.
    match p.resolve_stream(&s.id, Quality::Standard) {
        Ok(info) => println!("stream ok: {}", &info.source.chars().take(60).collect::<String>()),
        Err(e) => println!("stream (anonymous VIP) -> {e}"),
    }
    // A free track must resolve anonymously to a real CDN URL.
    let free = p.search(&SearchRequest { query: "小苹果 筷子兄弟".into(), kind: SearchKind::Song }).expect("free search");
    println!("free candidates: {:?}", free.songs.iter().map(|s| (&s.id, &s.title)).collect::<Vec<_>>());
    let free_song = free
        .songs
        .iter()
        .find(|s| s.id == "37a44e655af023bb08e01384025e62b4")
        .expect("free track (pay=0)");
    let stream = p.resolve_stream(&free_song.id, Quality::Standard).expect("free stream resolve");
    println!("free stream: {}...", &stream.source.chars().take(80).collect::<String>());
    assert!(stream.source.starts_with("http"));
}

#[test]
#[ignore]
fn live_qr_ticket_creation_and_waiting_poll() {
    let auth = KugouAuthBackend::new(Arc::new(Mutex::new(KugouSession::default())), std::env::temp_dir().join("kgm-live-qr-session.json"));
    let ticket = auth.begin_qr(QrKind::Kugou).expect("live QR ticket");
    assert!(!ticket.ticket.is_empty());
    let m = ticket.matrix.as_ref().expect("QR matrix decoded from qrcode_img PNG");
    println!("QR ticket ok: key_len={} matrix={}x{}", ticket.ticket.len(), m.len(), m[0].len());
    assert!(m.len() >= 21 && m[0].len() >= 21);
    // Poll before scanning: should be Waiting (or Scanned if a human scanned it) — never a transport error.
    std::thread::sleep(Duration::from_millis(300));
    let poll = auth.poll_qr(&ticket).expect("live QR poll");
    match poll {
        QrPoll::Waiting => println!("QR poll: waiting (as expected before scan)"),
        QrPoll::Scanned => println!("QR poll: scanned"),
        QrPoll::Expired => println!("QR poll: expired"),
        QrPoll::Confirmed(_) => println!("QR poll: confirmed"),
    }
    // Also verify helper constructor used by the app compiles.
    let _ = QrTicket { ticket: ticket.ticket.clone(), url: ticket.url.clone(), matrix: None };
}
