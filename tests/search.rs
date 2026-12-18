use kugou_tui::domain::*;
use kugou_tui::providers::mock::MockProvider;
use kugou_tui::providers::{MusicProvider, ProviderError};

fn provider() -> (MockProvider, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (MockProvider::new(dir.path().join("audio")), dir)
}

fn search(p: &MockProvider, q: &str, kind: SearchKind) -> SearchResults {
    p.search(&SearchRequest { query: q.into(), kind }).unwrap()
}

#[test]
fn catalogue_is_complete_and_deterministic() {
    let (p, _d) = provider();
    assert_eq!(p.id(), "mock");
    assert_eq!(p.all_songs().len(), 12);
    assert_eq!(p.all_artists().len(), 6);
    assert_eq!(p.all_albums().len(), 6);
    assert_eq!(p.all_playlists().len(), 5);
    assert_eq!(p.all_charts().len(), 3);
    assert_eq!(p.hot_searches().unwrap().len(), 7);
    let home = p.home().unwrap();
    assert_eq!(home.playlists.len(), 5);
    assert_eq!(home.charts.len(), 3);
    assert!(!home.new_songs.is_empty());
    // s05 is the intentionally unplayable demo track
    let s05 = p.song(&"s05".into()).unwrap();
    assert!(!s05.playable);
    let s01 = p.song(&"s01".into()).unwrap();
    assert!(s01.playable);
    assert!(p.song(&"nope".into()).is_err());
}

#[test]
fn search_songs_artists_albums_playlists() {
    let (p, _d) = provider();
    let r = search(&p, "夜航", SearchKind::Song);
    assert_eq!(r.songs[0].id, "s01");
    assert!(r.artists.is_empty() && r.albums.is_empty() && r.playlists.is_empty());

    let r = search(&p, "林深", SearchKind::Artist);
    assert_eq!(r.artists.len(), 1);
    assert_eq!(r.artists[0].name, "林深");
    // in 综合 mode the same query also finds songs and albums by that artist
    let all = search(&p, "林深", SearchKind::All);
    assert!(all.songs.iter().any(|s| s.id == "s01"));
    assert!(all.albums.iter().any(|a| a.id == "al1"));
    assert_eq!(all.artists.len(), 1);

    let r = search(&p, "潮汐", SearchKind::Album);
    assert_eq!(r.albums[0].id, "al2");
    assert!(r.albums[0].song_ids.contains(&"s02".to_string()));

    let r = search(&p, "治愈", SearchKind::Playlist);
    assert!(r.playlists.iter().any(|pl| pl.id == "pl1"));

    // case-insensitive + tag matching
    let r = search(&p, "citypop", SearchKind::Playlist);
    assert!(r.playlists.iter().any(|pl| pl.id == "pl4"));

    let empty = search(&p, "   ", SearchKind::All);
    assert!(empty.is_empty());
    let none = search(&p, "zzzz-not-found", SearchKind::All);
    assert!(none.is_empty());
}

#[test]
fn search_lyrics_matches_original_and_translation() {
    let (p, _d) = provider();
    let r = search(&p, "灯塔", SearchKind::Lyric);
    assert_eq!(r.lyrics.len(), 1);
    assert_eq!(r.lyrics[0].song.id, "s01");
    assert!(r.lyrics[0].line.contains("灯塔"));
    assert_eq!(r.lyrics[0].start_ms, 9000);
    assert!(!r.lyrics[0].matched_translation);

    // English query hits the translation of s01
    let r = search(&p, "harbor", SearchKind::Lyric);
    assert!(r.lyrics.iter().any(|h| h.song.id == "s01" && h.matched_translation));

    // 综合 search union includes song + lyric hit etc. without duplicates per song in lyrics
    let r = search(&p, "南方", SearchKind::All);
    assert!(r.songs.iter().any(|s| s.id == "s06"));
    assert!(r.lyrics.iter().any(|h| h.song.id == "s06"));
    // broken lyrics file (s11) and instrumental (s03) never crash lyric search
    let _ = search(&p, "唱片", SearchKind::Lyric);
    let _ = search(&p, "纯音乐", SearchKind::Lyric);
}

#[test]
fn lyrics_raw_shapes() {
    let (p, _d) = provider();
    let s01 = p.lyrics(&"s01".into()).unwrap();
    assert!(s01.text.is_some() && s01.translation.is_some() && !s01.instrumental);
    let s03 = p.lyrics(&"s03".into()).unwrap();
    assert!(s03.instrumental);
    let s04 = p.lyrics(&"s04".into()).unwrap();
    assert!(s04.text.is_none() && !s04.instrumental);
    let s11 = p.lyrics(&"s11".into()).unwrap();
    let parsed = kugou_tui::lyrics::parse_lyrics(&s11);
    assert!(parsed.is_err(), "broken lyrics should surface as a parse error");
    let doc = kugou_tui::lyrics::parse_lyrics(&s01).unwrap();
    assert!(doc.has_translation && doc.lines.len() >= 8);
    let s02 = p.lyrics(&"s02".into()).unwrap();
    let doc2 = kugou_tui::lyrics::parse_lyrics(&s02).unwrap();
    assert!(doc2.lines.iter().all(|l| !l.words.is_empty()));
}

#[test]
fn stream_resolution_materialises_audio_and_reports_restrictions() {
    let (p, d) = provider();
    let info = p.resolve_stream(&"s01".into(), Quality::Lossless).unwrap();
    assert_eq!(info.quality, Quality::Lossless);
    let path = std::path::Path::new(&info.source);
    assert!(path.exists());
    assert!(std::fs::metadata(path).unwrap().len() > 50_000);
    assert_eq!(std::fs::read(path).unwrap().starts_with(b"OggS"), true);

    // second resolution reuses the file
    let info2 = p.resolve_stream(&"s01".into(), Quality::High).unwrap();
    assert_eq!(info2.source, info.source);

    // unplayable song
    let err = p.resolve_stream(&"s05".into(), Quality::High).unwrap_err();
    assert!(matches!(err, ProviderError::Restricted(_)));
    assert!(err.to_string().contains("会员专享"));

    // one-shot simulated network failure
    *p.fail_stream_for.lock().unwrap() = Some("s02".into());
    let err = p.resolve_stream(&"s02".into(), Quality::High).unwrap_err();
    assert!(matches!(err, ProviderError::Network(_)));
    let ok = p.resolve_stream(&"s02".into(), Quality::High).unwrap();
    assert!(std::path::Path::new(&ok.source).exists());
    let _ = d;
}

#[test]
fn detail_pages_are_consistent() {
    let (p, _d) = provider();
    let pl = p.playlist(&"pl1".into()).unwrap();
    assert_eq!(pl.playlist.name, "深夜电台");
    assert_eq!(pl.songs.len(), pl.playlist.song_ids.len());
    assert_eq!(pl.songs[0].id, "s01");

    let al = p.album(&"al1".into()).unwrap();
    assert_eq!(al.album.name, "夜航船");
    assert_eq!(al.songs.len(), 2);

    let ar = p.artist(&"ar1".into()).unwrap();
    assert_eq!(ar.artist.name, "林深");
    assert_eq!(ar.songs.len(), 2);
    assert_eq!(ar.albums.len(), 1);
    assert!(ar.albums[0].cover.is_some());

    assert!(p.playlist(&"missing".into()).is_err());
    assert!(p.album(&"missing".into()).is_err());
    assert!(p.artist(&"missing".into()).is_err());

    // editorial playlists are read-only, user-created ones editable
    assert!(!pl.playlist.is_editable());
    let local = Playlist { origin: "local".into(), ..Default::default() };
    assert!(local.is_editable());
}

#[test]
fn covers_decode_as_png() {
    let (p, _d) = provider();
    let s01 = p.song(&"s01".into()).unwrap();
    let img = p.cover(s01.cover.as_deref().unwrap()).unwrap();
    assert_eq!(img.mime, "image/png");
    assert!(img.bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    let decoded = kugou_tui::cover::decode_cover("s01", img.bytes).unwrap();
    assert_eq!(decoded.width, 512);
    assert_eq!(decoded.height, 512);
    assert_eq!(decoded.rgba.len(), 512 * 512 * 4);
    assert!(p.cover("covers/nope.png").is_err());
}
