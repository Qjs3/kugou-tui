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

#[test]
#[ignore]
fn live_cloud_pull_liked_and_playlists() {
    // Read-only: requires a real session file (KUGOU_SESSION_FILE or default data dir).
    let path = std::env::var("KUGOU_SESSION_FILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join(".local/share/kugou-tui/kugou_session.json")
        });
    let Some(session) = KugouSession::load(&path).expect("load session") else {
        println!("no kugou session at {} — skipped", path.display());
        return;
    };
    if !session.is_logged_in() {
        println!("session not logged in — skipped");
        return;
    }
    use kugou_tui::library::Library;
    use kugou_tui::providers::kugou::cloud::{sync_cloud, CloudSyncState};
    use std::collections::HashMap;
    let library = Library::default();
    let songs = HashMap::new();
    let state = CloudSyncState::default();
    let outcome = sync_cloud(&session, &library, &songs, &state, 1_800_000_000).expect("cloud sync");
    println!("cloud summary: {}", outcome.summary);
    println!(
        "favorites={} playlists={} songs={} state_maps={}",
        outcome.favorites.len(),
        outcome.playlists.len(),
        outcome.songs.len(),
        outcome.state.playlists.len()
    );
    for p in outcome.playlists.iter().take(8) {
        println!("  playlist: id={} name={} origin={} songs={}", p.id, p.name, p.origin, p.song_ids.len());
    }
    for f in outcome.favorites.iter().take(3) {
        let s = outcome.songs.iter().find(|s| &s.id == f);
        println!("  fav: {f} -> {:?}", s.map(|x| (&x.title, x.duration_ms, &x.display_artists)));
    }
    // Everything in the test account's library is pulled; this must never be empty.
    assert!(!outcome.favorites.is_empty() || !outcome.playlists.is_empty());
}

#[test]
#[ignore]
fn live_cloud_create_add_remove_delete_roundtrip() {
    let path = std::env::var("KUGOU_SESSION_FILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join(".local/share/kugou-tui/kugou_session.json")
        });
    let Some(session) = KugouSession::load(&path).expect("load session") else {
        println!("no kugou session — skipped");
        return;
    };
    if !session.is_logged_in() {
        return;
    }
    use kugou_tui::providers::kugou::cloud::{CloudAddSong, KugouCloudApi};
    use std::collections::HashSet;
    let api = KugouCloudApi::new(session);
    // Clean leftovers from earlier failed runs.
    for p in api.user_playlists().expect("list before").into_iter().filter(|p| p.name.starts_with("kgm-selftest")) {
        let _ = api.delete_playlist(&p.listid);
        println!("cleaned leftover {} {}", p.listid, p.name);
    }
    let before: HashSet<String> = api.user_playlists().expect("list before").into_iter().map(|p| p.listid).collect();
    let name = format!("kgm-selftest-{}", std::process::id());
    let created = api.create_playlist(&name, &before).expect("create temp playlist");
    println!("created listid={} name={}", created.listid, created.name);
    assert_eq!(created.name, name);
    let song = CloudAddSong {
        name: "小苹果".into(),
        hash: "37A44E655AF023BB08E01384025E62B4".into(),
        album_id: "0".into(),
        mixsongid: "44032870".into(),
    };
    let add_resp = api.add_songs(&created.listid, &[song]).expect("add song");
    println!("add resp: {}", serde_json::to_string(&add_resp).unwrap_or_default().chars().take(700).collect::<String>());
    // Cloud read endpoints can be eventually consistent; poll briefly.
    let mut track = None;
    for _ in 0..12 {
        let tracks = api.tracks(&created.global_id).expect("tracks after add");
        if let Some(t) = tracks.iter().find(|t| t.hash.eq_ignore_ascii_case("37A44E655AF023BB08E01384025E62B4")) {
            track = Some(t.clone());
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    let track = track.expect("added track found");
    println!("track fileid={} title={}", track.fileid, track.title);
    api.remove_tracks(&created.listid, &[track.fileid.clone()]).expect("remove track");
    let mut removed = false;
    for _ in 0..12 {
        let tracks2 = api.tracks(&created.global_id).expect("tracks after remove");
        if tracks2.iter().all(|t| !t.hash.eq_ignore_ascii_case("37A44E655AF023BB08E01384025E62B4")) {
            removed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    assert!(removed, "track still present after remove");
    api.delete_playlist(&created.listid).expect("delete temp playlist");
    let mut gone = false;
    for _ in 0..12 {
        let after = api.user_playlists().expect("list after");
        if after.iter().all(|p| p.listid != created.listid) {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    assert!(gone, "temp playlist still present");
    println!("delete ok; temp playlist cleaned up");
}

#[test]
#[ignore]
fn live_concept_daily_recommend() {
    let p = KugouProvider::new(KugouSession::default());
    let songs = p.everyday_recommend().expect("live concept daily recommend");
    println!("daily songs: {}", songs.len());
    for s in songs.iter().take(5) {
        println!("  {} | {} | {:?} | {}ms | cover={:?}", s.id, s.title, s.display_artists, s.duration_ms, s.cover);
    }
    assert!(!songs.is_empty(), "expected daily recommendations");
    assert!(songs.len() >= 6, "expected a batch of daily recommendations");
    assert!(songs.iter().all(|s| !s.title.is_empty() && !s.display_artists.is_empty()));
}
