use kugou_tui::config::*;
use kugou_tui::domain::*;
use kugou_tui::storage::*;

fn sample_playlist() -> Playlist {
    Playlist {
        id: "local_1".into(),
        name: "我的深夜".into(),
        description: "desc".into(),
        tags: vec!["夜晚".into(), "治愈".into()],
        cover_color: "#123456".into(),
        emoji: "🌙".into(),
        song_ids: vec!["s02".into(), "s01".into(), "s02".into()], // order + duplicates preserved
        pinned: true,
        created_at: 111,
        updated_at: 222,
        origin: "local".into(),
    }
}

#[test]
fn sqlite_roundtrip_persists_everything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.db");
    {
        let store = SqliteStorage::open(&path).unwrap();
        store.save_favorites(&["s01".into(), "s03".into()]).unwrap();
        store.save_playlists(&[sample_playlist()]).unwrap();
        store
            .save_recent(&[
                RecentEntry { song_id: "s02".into(), played_at: 20, play_count: 3 },
                RecentEntry { song_id: "s01".into(), played_at: 10, play_count: 1 },
            ])
            .unwrap();
        store
            .save_search_history(&[
                SearchHistory { query: "夜航".into(), kind: SearchKind::Song, at: 30 },
                SearchHistory { query: "潮汐".into(), kind: SearchKind::All, at: 20 },
            ])
            .unwrap();
        store
            .save_queue(&[
                QueueItem { uid: "u2".into(), song_id: "s02".into() },
                QueueItem { uid: "u1".into(), song_id: "s01".into() },
            ])
            .unwrap();
        let snap = PlaybackSnapshot {
            current_uid: Some("u1".into()),
            position_ms: 12_345,
            volume: 42,
            muted: true,
            mode: PlayMode::Shuffle,
            speed: 1.25,
            quality: Quality::Lossless,
        };
        store.save_playback(&snap).unwrap();
        store.save_vip_persisted(&VipPersisted {
            auto_enabled: false,
            last_status: VipStatus::AlreadyClaimed,
            last_message: "今日已领取".into(),
            last_time: Some(123),
            last_run_key: Some("42@2026-12-18".into()),
        })
        .unwrap();
        store
            .save_mock_vip_records(&[VipRecord { day: "2026-12-18".into(), receive_vip: Some(1), vip_type: Some("tvip".into()) }])
            .unwrap();
    }
    // reopen: migrations must be idempotent
    let store = SqliteStorage::open(&path).unwrap();
    let loaded = store.load_state().unwrap();
    assert_eq!(loaded.favorites, vec!["s01".to_string(), "s03".to_string()]);
    assert_eq!(loaded.playlists.len(), 1);
    let p = &loaded.playlists[0];
    assert_eq!(p.name, "我的深夜");
    assert_eq!(p.tags, vec!["夜晚".to_string(), "治愈".to_string()]);
    assert_eq!(p.song_ids, vec!["s02".to_string(), "s01".to_string(), "s02".to_string()]);
    assert!(p.pinned);
    assert_eq!(loaded.recent.len(), 2);
    assert_eq!(loaded.recent[0].song_id, "s02");
    assert_eq!(loaded.recent[0].play_count, 3);
    assert_eq!(loaded.search_history[0].query, "夜航");
    assert_eq!(loaded.search_history[0].kind, SearchKind::Song);
    assert_eq!(loaded.queue, vec![
        QueueItem { uid: "u2".into(), song_id: "s02".into() },
        QueueItem { uid: "u1".into(), song_id: "s01".into() },
    ]);
    let snap = loaded.playback.unwrap();
    assert_eq!(snap.current_uid.as_deref(), Some("u1"));
    assert_eq!(snap.position_ms, 12_345);
    assert_eq!(snap.volume, 42);
    assert!(snap.muted);
    assert_eq!(snap.mode, PlayMode::Shuffle);
    assert!((snap.speed - 1.25).abs() < 1e-6);
    assert_eq!(snap.quality, Quality::Lossless);

    let vip = store.load_vip_persisted();
    assert!(!vip.auto_enabled);
    assert_eq!(vip.last_status, VipStatus::AlreadyClaimed);
    assert_eq!(vip.last_run_key.as_deref(), Some("42@2026-12-18"));
    let recs = store.load_mock_vip_records();
    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0].vip_type.as_deref(), Some("tvip"));
}

#[test]
fn sqlite_meta_and_in_memory_open() {
    let store = SqliteStorage::open_in_memory().unwrap();
    assert_eq!(store.get_meta("missing").unwrap(), None);
    store.set_meta("k", "v").unwrap();
    store.set_meta("k", "v2").unwrap();
    assert_eq!(store.get_meta("k").unwrap().as_deref(), Some("v2"));
    let loaded = store.load_state().unwrap();
    assert!(loaded.favorites.is_empty());
    assert!(loaded.playback.is_none());
}

#[test]
fn config_defaults_roundtrip() {
    let cfg = Config::default();
    let text = cfg.to_toml_string();
    assert!(text.contains("version = 3"));
    assert!(text.contains("[playback]"));
    assert!(text.contains("nav_mode = \"hjkl\""));
    assert!(text.contains("mouse_hover = true"));
    let parsed = Config::from_toml_str(&text).unwrap();
    assert_eq!(parsed.version, 3);
    assert_eq!(parsed.ui.nav_mode, NavMode::Hjkl);
    assert!(parsed.ui.mouse_hover);
    assert_eq!(parsed.ui.cover_protocol, CoverProtocol::Auto);
    assert_eq!(parsed.playback.mode, PlayMode::RepeatAll);
    assert_eq!(parsed.lyrics.show_translation, true);
    assert_eq!(parsed.provider.kind, ProviderKind::Kugou);
    assert_eq!(parsed.ui.nowplaying_split, NowPlayingSplit::Auto);
    // Download directory defaults to <music dir>/kugou-tui and can be customized.
    assert_eq!(parsed.download_dir, "");
    assert_eq!(parsed.effective_download_dir(), kugou_tui::config::default_download_dir());
    assert!(parsed.download_embed_lyrics);
    assert!(parsed.download_embed_cover);
    // Desktop integrations: tray off by default, MPRIS on by default.
    assert!(!parsed.tray_enabled);
    assert!(parsed.mpris_enabled);
    let mut custom = Config::default();
    custom.tray_enabled = true;
    custom.mpris_enabled = false;
    let parsed_integrations = Config::from_toml_str(&custom.to_toml_string()).unwrap();
    assert!(parsed_integrations.tray_enabled);
    assert!(!parsed_integrations.mpris_enabled);
    custom.download_dir = "/tmp/kgm-custom-downloads".into();
    assert_eq!(custom.effective_download_dir(), std::path::PathBuf::from("/tmp/kgm-custom-downloads"));
    let parsed_custom = Config::from_toml_str(&custom.to_toml_string()).unwrap();
    assert_eq!(parsed_custom.download_dir, "/tmp/kgm-custom-downloads");
    if let Some(home) = dirs::home_dir() {
        let mut tilde = Config::default();
        tilde.download_dir = "~/kgm-dl".into();
        assert_eq!(tilde.effective_download_dir(), home.join("kgm-dl"));
    }
}

#[test]
fn config_migrates_v0_and_rejects_future_versions() {
    let old = r#"
[ui]
sidebar_collapsed = true
cover_protocol = "halfblock"
[playback]
volume = 33
mode = "shuffle"
[provider]
type = "mock"
"#;
    let cfg = Config::from_toml_str(old).unwrap();
    assert_eq!(cfg.version, 3);
    assert_eq!(cfg.ui.nav_mode, NavMode::Hjkl);
    assert!(cfg.ui.mouse_hover);
    assert!(cfg.ui.sidebar_collapsed);
    assert_eq!(cfg.ui.cover_protocol, CoverProtocol::Halfblock);
    assert_eq!(cfg.playback.volume, 33);
    assert_eq!(cfg.playback.mode, PlayMode::Shuffle);
    // v0->v3 migration: old default `mock` provider becomes online `kugou`.
    assert_eq!(cfg.provider.kind, ProviderKind::Kugou);
    assert!(!cfg.tray_enabled);
    assert!(cfg.mpris_enabled);
    // defaults filled for missing sections
    assert_eq!(cfg.playback.quality, Quality::High);
    assert_eq!(cfg.audio.backend, AudioBackendKind::Auto);

    let future = "version = 99\n";
    let err = Config::from_toml_str(future).unwrap_err();
    assert!(err.contains("高于当前支持的版本"));

    assert!(Config::from_toml_str("not toml = [").is_err());

    let kugou = Config::from_toml_str("version = 1\n[provider]\nkind = \"kugou\"\n").unwrap();
    assert_eq!(kugou.provider.kind, ProviderKind::Kugou);
}

#[test]
fn config_load_or_default_and_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/config.toml");
    let mut cfg = Config::load_or_default(&path).unwrap();
    assert_eq!(cfg, Config::default());
    cfg.playback.volume = 15;
    cfg.save(&path).unwrap();
    let loaded = Config::load_or_default(&path).unwrap();
    assert_eq!(loaded.playback.volume, 15);
    assert!(!dir.path().join("nested/config.toml.tmp").exists());
}

#[test]
fn config_v2_interaction_options_roundtrip_and_v1_migration() {
    // Explicit v2 values survive a roundtrip.
    let cfg = Config::from_toml_str(
        "version = 2\n[ui]\nnav_mode = \"arrows\"\nmouse_hover = false\nfollow_cover_theme = true\n",
    )
    .unwrap();
    assert_eq!(cfg.ui.nav_mode, NavMode::Arrows);
    assert!(!cfg.ui.mouse_hover);
    assert!(cfg.ui.follow_cover_theme);
    let text = cfg.to_toml_string();
    let again = Config::from_toml_str(&text).unwrap();
    assert_eq!(again.ui.nav_mode, NavMode::Arrows);
    assert!(!again.ui.mouse_hover);
    assert!(again.ui.follow_cover_theme);

    // A v1 file (no interaction fields) migrates to v2 with defaults filled in.
    let v1 = r#"
version = 1
[ui]
sidebar_collapsed = false
cover_protocol = "auto"
theme = "midnight"
follow_cover_theme = false
[playback]
volume = 55
"#;
    let migrated = Config::from_toml_str(v1).unwrap();
    assert_eq!(migrated.version, 3);
    assert_eq!(migrated.ui.nav_mode, NavMode::Hjkl);
    assert!(migrated.ui.mouse_hover);
    assert_eq!(migrated.playback.volume, 55);
    assert_eq!(migrated.provider.kind, ProviderKind::Kugou);

    // An explicit v3 `mock` choice is respected (no re-migration).
    let mock_v3 = Config::from_toml_str("version = 3\n[provider]\nkind = \"mock\"\n").unwrap();
    assert_eq!(mock_v3.provider.kind, ProviderKind::Mock);

    // v4 is still rejected as newer than supported.
    assert!(Config::from_toml_str("version = 4\n").is_err());
}

#[test]
fn sqlite_song_metadata_roundtrip_and_upsert() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStorage::open(&dir.path().join("db.sqlite")).unwrap();
    let mut song = Song {
        id: "37a44e655af023bb08e01384025e62b4".into(),
        title: "小苹果".into(),
        duration_ms: 180_000,
        cover: Some("http://example.com/cover.jpg".into()),
        source: "kugou".into(),
        display_artists: vec!["筷子兄弟".into()],
        display_album: Some("老男孩之猛龙过江".into()),
        album_id: Some("564227".into()),
        album_audio_id: Some("44032870".into()),
        ..Default::default()
    };
    store.save_songs(std::slice::from_ref(&song)).unwrap();
    let loaded = store.load_songs();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].title, "小苹果");
    assert_eq!(loaded[0].album_audio_id.as_deref(), Some("44032870"));
    assert_eq!(loaded[0].display_artists, vec!["筷子兄弟".to_string()]);
    // Upsert updates the existing row instead of duplicating.
    song.title = "小苹果 (Live)".into();
    store.save_songs(&[song]).unwrap();
    let loaded2 = store.load_songs();
    assert_eq!(loaded2.len(), 1);
    assert_eq!(loaded2[0].title, "小苹果 (Live)");
}
