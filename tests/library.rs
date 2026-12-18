use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use kugou_tui::domain::*;
use kugou_tui::library::Library;
use kugou_tui::storage::{LoadedState, LibraryStore};

#[derive(Default)]
struct MemStore {
    fail: AtomicBool,
    favorites: Mutex<Vec<String>>,
    playlists: Mutex<Vec<Playlist>>,
    recent: Mutex<Vec<RecentEntry>>,
    history: Mutex<Vec<SearchHistory>>,
    queue: Mutex<Vec<QueueItem>>,
    playback: Mutex<Option<PlaybackSnapshot>>,
}

impl MemStore {
    fn set_fail(&self, v: bool) {
        self.fail.store(v, Ordering::SeqCst);
    }
    fn check(&self) -> Result<(), String> {
        if self.fail.load(Ordering::SeqCst) {
            Err("disk full (simulated)".into())
        } else {
            Ok(())
        }
    }
}

impl LibraryStore for MemStore {
    fn save_favorites(&self, favorites: &[String]) -> Result<(), String> {
        self.check()?;
        *self.favorites.lock().unwrap() = favorites.to_vec();
        Ok(())
    }
    fn save_playlists(&self, playlists: &[Playlist]) -> Result<(), String> {
        self.check()?;
        *self.playlists.lock().unwrap() = playlists.to_vec();
        Ok(())
    }
    fn save_recent(&self, recent: &[RecentEntry]) -> Result<(), String> {
        self.check()?;
        *self.recent.lock().unwrap() = recent.to_vec();
        Ok(())
    }
    fn save_search_history(&self, history: &[SearchHistory]) -> Result<(), String> {
        self.check()?;
        *self.history.lock().unwrap() = history.to_vec();
        Ok(())
    }
    fn save_queue(&self, queue: &[QueueItem]) -> Result<(), String> {
        self.check()?;
        *self.queue.lock().unwrap() = queue.to_vec();
        Ok(())
    }
    fn save_playback(&self, snapshot: &PlaybackSnapshot) -> Result<(), String> {
        self.check()?;
        *self.playback.lock().unwrap() = Some(snapshot.clone());
        Ok(())
    }
}

#[test]
fn favorite_toggle_is_optimistic_and_rolls_back_on_failure() {
    let store = MemStore::default();
    let mut lib = Library::default();

    assert_eq!(lib.toggle_favorite("s01", &store).unwrap(), true);
    assert!(lib.is_favorite("s01"));
    assert_eq!(*store.favorites.lock().unwrap(), vec!["s01".to_string()]);

    // failure: state must roll back and the error must be surfaced for a toast
    store.set_fail(true);
    let err = lib.toggle_favorite("s01", &store).unwrap_err();
    assert!(err.contains("回滚"));
    assert!(lib.is_favorite("s01"), "favorite must remain after failed removal");
    assert_eq!(*store.favorites.lock().unwrap(), vec!["s01".to_string()]);

    let err = lib.toggle_favorite("s02", &store).unwrap_err();
    assert!(err.contains("回滚"));
    assert!(!lib.is_favorite("s02"), "failed addition must not stick");

    store.set_fail(false);
    assert_eq!(lib.toggle_favorite("s01", &store).unwrap(), false);
    assert!(!lib.is_favorite("s01"));
    assert!(store.favorites.lock().unwrap().is_empty());
}

#[test]
fn playlist_crud_and_song_membership_with_rollback() {
    let store = MemStore::default();
    let mut lib = Library::default();

    // empty name rejected
    assert!(lib.create_playlist("  ", "", &[], None, &store).is_err());

    let id = lib.create_playlist("深夜电台", "陪我入睡", &["夜晚".into(), " 治愈 ".into(), "".into()], Some("s01"), &store).unwrap();
    let p = lib.find_playlist(&id).unwrap();
    assert_eq!(p.name, "深夜电台");
    assert_eq!(p.tags, vec!["夜晚".to_string(), "治愈".to_string()]);
    assert_eq!(p.song_ids, vec!["s01".to_string()]);
    assert!(p.is_editable());
    assert_eq!(store.playlists.lock().unwrap().len(), 1);

    // duplicate add returns Ok(false) and does not duplicate
    assert_eq!(lib.add_to_playlist(&id, "s01", &store).unwrap(), false);
    assert_eq!(lib.add_to_playlist(&id, "s02", &store).unwrap(), true);
    assert_eq!(lib.find_playlist(&id).unwrap().song_ids, vec!["s01".to_string(), "s02".to_string()]);

    // update
    lib.update_playlist(&id, "深夜电台 2", "新简介", &["夜晚".into()], &store).unwrap();
    assert_eq!(lib.find_playlist(&id).unwrap().name, "深夜电台 2");
    assert!(lib.update_playlist(&id, "", "", &[], &store).is_err());

    // optimistic failure on add rolls back
    store.set_fail(true);
    let err = lib.add_to_playlist(&id, "s03", &store).unwrap_err();
    assert!(err.contains("回滚"));
    assert_eq!(lib.find_playlist(&id).unwrap().song_ids.len(), 2);
    // optimistic failure on update rolls back name
    assert!(lib.update_playlist(&id, "坏名字", "", &[], &store).is_err());
    assert_eq!(lib.find_playlist(&id).unwrap().name, "深夜电台 2");
    // optimistic failure on pin rolls back
    assert!(lib.toggle_pin(&id, &store).is_err());
    assert!(!lib.find_playlist(&id).unwrap().pinned);
    // optimistic failure on remove rolls back
    assert!(lib.remove_from_playlist(&id, "s01", &store).is_err());
    assert!(lib.find_playlist(&id).unwrap().song_ids.contains(&"s01".to_string()));
    // optimistic failure on delete rolls back
    assert!(lib.delete_playlist(&id, &store).is_err());
    assert!(lib.find_playlist(&id).is_some());
    store.set_fail(false);

    // pin, remove, delete succeed
    lib.add_to_playlist(&id, "s03", &store).unwrap();
    assert_eq!(lib.toggle_pin(&id, &store).unwrap(), true);
    assert!(lib.find_playlist(&id).unwrap().pinned);
    lib.remove_from_playlist(&id, "s02", &store).unwrap();
    assert_eq!(lib.find_playlist(&id).unwrap().song_ids, vec!["s01".to_string(), "s03".to_string()]);
    lib.delete_playlist(&id, &store).unwrap();
    assert!(lib.find_playlist(&id).is_none());
    assert!(store.playlists.lock().unwrap().is_empty());
    assert!(lib.delete_playlist(&id, &store).is_err());
}

#[test]
fn search_history_dedupes_trims_and_rolls_back() {
    let store = MemStore::default();
    let mut lib = Library::default();
    for q in ["夜航", "林深", "夜航", "  潮汐  ", ""] {
        lib.add_search_history(q, SearchKind::All, &store).unwrap();
    }
    let queries: Vec<&str> = lib.search_history.iter().map(|h| h.query.as_str()).collect();
    assert_eq!(queries, vec!["潮汐", "夜航", "林深"]);
    assert_eq!(lib.search_history[0].at >= lib.search_history[1].at, true);

    // same query in a different kind is a separate history entry
    lib.add_search_history("夜航", SearchKind::Lyric, &store).unwrap();
    assert_eq!(lib.search_history.len(), 4);

    store.set_fail(true);
    assert!(lib.add_search_history("新关键词", SearchKind::All, &store).is_err());
    assert_eq!(lib.search_history.len(), 4);
    assert!(lib.clear_search_history(&store).is_err());
    assert_eq!(lib.search_history.len(), 4);
    store.set_fail(false);
    lib.clear_search_history(&store).unwrap();
    assert!(lib.search_history.is_empty());
}

#[test]
fn recent_plays_move_to_front_and_count() {
    let store = MemStore::default();
    let mut lib = Library::default();
    lib.record_play("s01", &store).unwrap();
    lib.record_play("s02", &store).unwrap();
    lib.record_play("s01", &store).unwrap();
    let ids: Vec<&str> = lib.recent.iter().map(|r| r.song_id.as_str()).collect();
    assert_eq!(ids, vec!["s01", "s02"]);
    assert_eq!(lib.recent[0].play_count, 2);
    assert_eq!(lib.recent[1].play_count, 1);

    store.set_fail(true);
    assert!(lib.record_play("s03", &store).is_err());
    assert_eq!(lib.recent.len(), 2);
}

#[test]
fn loaded_state_is_adopted() {
    let loaded = LoadedState {
        favorites: vec!["s01".into()],
        playlists: vec![Playlist { id: "p".into(), name: "P".into(), origin: "local".into(), ..Default::default() }],
        ..Default::default()
    };
    let lib = Library::from_loaded(loaded);
    assert!(lib.is_favorite("s01"));
    assert_eq!(lib.playlists.len(), 1);
}
