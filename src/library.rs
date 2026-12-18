//! In-memory library state (favourites, local playlists, recent plays, search
//! history) with optimistic persistence + rollback.

use crate::domain::*;
use crate::storage::{now_ts, LibraryStore};

const COVER_COLORS: [&str; 8] = ["#2563eb", "#7c3aed", "#db2777", "#059669", "#d97706", "#0891b2", "#dc2626", "#4f46e5"];
const EMOJIS: [&str; 8] = ["🎵", "🎧", "🌊", "🌙", "✨", "🔥", "🍃", "💿"];

#[derive(Debug, Clone, Default)]
pub struct Library {
    pub favorites: Vec<String>,
    pub playlists: Vec<Playlist>,
    pub recent: Vec<RecentEntry>,
    pub search_history: Vec<SearchHistory>,
}

impl Library {
    pub fn from_loaded(loaded: crate::storage::LoadedState) -> Self {
        Self {
            favorites: loaded.favorites,
            playlists: loaded.playlists,
            recent: loaded.recent,
            search_history: loaded.search_history,
        }
    }

    pub fn is_favorite(&self, song_id: &str) -> bool {
        self.favorites.iter().any(|f| f == song_id)
    }

    /// Optimistically toggle a favourite. On storage failure the entire previous
    /// snapshot is restored and the error is returned for a toast.
    pub fn toggle_favorite(&mut self, song_id: &str, store: &dyn LibraryStore) -> Result<bool, String> {
        let snapshot = self.clone();
        let now_fav = if self.is_favorite(song_id) {
            self.favorites.retain(|f| f != song_id);
            false
        } else {
            self.favorites.push(song_id.to_string());
            true
        };
        if let Err(e) = store.save_favorites(&self.favorites) {
            *self = snapshot;
            return Err(format!("收藏失败，已回滚：{e}"));
        }
        Ok(now_fav)
    }

    /// Remove several songs from favorites in one atomic save (used by the
    /// playlist/favorites multi-select edit mode). Returns the ids that were
    /// actually present and removed.
    pub fn remove_favorites(&mut self, song_ids: &[String], store: &dyn LibraryStore) -> Result<Vec<String>, String> {
        let snapshot = self.clone();
        let before = self.favorites.clone();
        let wanted: std::collections::HashSet<&str> = song_ids.iter().map(|s| s.as_str()).collect();
        self.favorites.retain(|id| !wanted.contains(id.as_str()));
        let mut seen = std::collections::HashSet::new();
        let removed: Vec<String> = before
            .into_iter()
            .filter(|id| wanted.contains(id.as_str()) && seen.insert(id.clone()))
            .collect();
        if removed.is_empty() {
            return Ok(removed);
        }
        if let Err(e) = store.save_favorites(&self.favorites) {
            *self = snapshot;
            return Err(format!("取消收藏失败，已回滚：{e}"));
        }
        Ok(removed)
    }

    /// Record a track start. Most recent first, bounded to 100 entries.
    pub fn record_play(&mut self, song_id: &str, store: &dyn LibraryStore) -> Result<(), String> {
        let snapshot = self.clone();
        let now = now_ts();
        if let Some(pos) = self.recent.iter().position(|r| r.song_id == song_id) {
            let mut entry = self.recent.remove(pos);
            entry.played_at = now;
            entry.play_count = entry.play_count.saturating_add(1);
            self.recent.insert(0, entry);
        } else {
            self.recent.insert(0, RecentEntry { song_id: song_id.to_string(), played_at: now, play_count: 1 });
        }
        self.recent.truncate(100);
        if let Err(e) = store.save_recent(&self.recent) {
            *self = snapshot;
            return Err(format!("保存最近播放失败：{e}"));
        }
        Ok(())
    }

    pub fn add_search_history(&mut self, query: &str, kind: SearchKind, store: &dyn LibraryStore) -> Result<(), String> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(());
        }
        let snapshot = self.clone();
        self.search_history.retain(|h| !(h.query == query && h.kind == kind));
        self.search_history.insert(0, SearchHistory { query: query.to_string(), kind, at: now_ts() });
        self.search_history.truncate(30);
        if let Err(e) = store.save_search_history(&self.search_history) {
            *self = snapshot;
            return Err(format!("保存搜索历史失败：{e}"));
        }
        Ok(())
    }

    pub fn clear_search_history(&mut self, store: &dyn LibraryStore) -> Result<(), String> {
        let snapshot = self.clone();
        self.search_history.clear();
        if let Err(e) = store.save_search_history(&self.search_history) {
            *self = snapshot;
            return Err(format!("清空搜索历史失败：{e}"));
        }
        Ok(())
    }

    pub fn create_playlist(
        &mut self,
        name: &str,
        description: &str,
        tags: &[String],
        first_song: Option<&str>,
        store: &dyn LibraryStore,
    ) -> Result<String, String> {
        self.create_playlist_full(name, description, tags, first_song, None, store)
    }

    /// Like [`Self::create_playlist`] but also sets the cover emoji when a
    /// non-empty value is supplied (otherwise one is picked automatically).
    pub fn create_playlist_full(
        &mut self,
        name: &str,
        description: &str,
        tags: &[String],
        first_song: Option<&str>,
        emoji: Option<&str>,
        store: &dyn LibraryStore,
    ) -> Result<String, String> {
        let songs: Vec<String> = first_song.into_iter().map(str::to_string).collect();
        self.create_playlist_with_songs(name, description, tags, &songs, emoji, store)
    }

    /// Create a local playlist seeded with several songs (multi-select "add to
    /// new playlist" path), preserving order and dropping duplicates.
    pub fn create_playlist_with_songs(
        &mut self,
        name: &str,
        description: &str,
        tags: &[String],
        song_ids: &[String],
        emoji: Option<&str>,
        store: &dyn LibraryStore,
    ) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("歌单名称不能为空".into());
        }
        let snapshot = self.clone();
        let now = now_ts();
        let seq = self.playlists.len() as u64 + 1;
        let id = format!("local_{now}_{seq}");
        let seed = (name.chars().map(|c| c as usize).sum::<usize>() + seq as usize) % COVER_COLORS.len();
        let mut songs = Vec::new();
        for s in song_ids {
            if !songs.contains(s) {
                songs.push(s.clone());
            }
        }
        let playlist = Playlist {
            id: id.clone(),
            name: name.to_string(),
            description: description.trim().to_string(),
            tags: tags.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
            cover_color: COVER_COLORS[seed].into(),
            emoji: emoji
                .map(str::trim)
                .filter(|e| !e.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| EMOJIS[seed].to_string()),
            song_ids: songs,
            pinned: false,
            created_at: now,
            updated_at: now,
            origin: "local".into(),
        };
        self.playlists.push(playlist);
        if let Err(e) = store.save_playlists(&self.playlists) {
            *self = snapshot;
            return Err(format!("创建歌单失败，已回滚：{e}"));
        }
        Ok(id)
    }

    pub fn update_playlist(
        &mut self,
        id: &str,
        name: &str,
        description: &str,
        tags: &[String],
        store: &dyn LibraryStore,
    ) -> Result<(), String> {
        self.update_playlist_full(id, name, description, tags, None, store)
    }

    /// Like [`Self::update_playlist`]; an empty/None emoji keeps the current cover.
    pub fn update_playlist_full(
        &mut self,
        id: &str,
        name: &str,
        description: &str,
        tags: &[String],
        emoji: Option<&str>,
        store: &dyn LibraryStore,
    ) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("歌单名称不能为空".into());
        }
        let snapshot = self.clone();
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else {
            return Err("歌单不存在".into());
        };
        if !p.is_editable() {
            return Err("精选歌单不可编辑".into());
        }
        p.name = name.to_string();
        p.description = description.trim().to_string();
        p.tags = tags.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
        if let Some(e) = emoji.map(str::trim).filter(|e| !e.is_empty()) {
            p.emoji = e.to_string();
        }
        p.updated_at = now_ts();
        if let Err(e) = store.save_playlists(&self.playlists) {
            *self = snapshot;
            return Err(format!("保存歌单失败，已回滚：{e}"));
        }
        Ok(())
    }

    pub fn delete_playlist(&mut self, id: &str, store: &dyn LibraryStore) -> Result<(), String> {
        let snapshot = self.clone();
        let before = self.playlists.len();
        self.playlists.retain(|p| p.id != id);
        if self.playlists.len() == before {
            return Err("歌单不存在或不可删除".into());
        }
        if let Err(e) = store.save_playlists(&self.playlists) {
            *self = snapshot;
            return Err(format!("删除歌单失败，已回滚：{e}"));
        }
        Ok(())
    }

    pub fn toggle_pin(&mut self, id: &str, store: &dyn LibraryStore) -> Result<bool, String> {
        let snapshot = self.clone();
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else {
            return Err("歌单不存在".into());
        };
        p.pinned = !p.pinned;
        p.updated_at = now_ts();
        let pinned = p.pinned;
        if let Err(e) = store.save_playlists(&self.playlists) {
            *self = snapshot;
            return Err(format!("置顶操作失败，已回滚：{e}"));
        }
        Ok(pinned)
    }

    /// Returns `Ok(true)` if the song was added, `Ok(false)` if already present.
    pub fn add_to_playlist(&mut self, id: &str, song_id: &str, store: &dyn LibraryStore) -> Result<bool, String> {
        let snapshot = self.clone();
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else {
            return Err("只能向自己创建的歌单添加歌曲".into());
        };
        if p.song_ids.iter().any(|s| s == song_id) {
            return Ok(false);
        }
        p.song_ids.push(song_id.to_string());
        p.updated_at = now_ts();
        if let Err(e) = store.save_playlists(&self.playlists) {
            *self = snapshot;
            return Err(format!("加入歌单失败，已回滚：{e}"));
        }
        Ok(true)
    }

    pub fn remove_from_playlist(&mut self, id: &str, song_id: &str, store: &dyn LibraryStore) -> Result<(), String> {
        let snapshot = self.clone();
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else {
            return Err("歌单不存在".into());
        };
        let before = p.song_ids.len();
        p.song_ids.retain(|s| s != song_id);
        if p.song_ids.len() == before {
            return Ok(());
        }
        p.updated_at = now_ts();
        if let Err(e) = store.save_playlists(&self.playlists) {
            *self = snapshot;
            return Err(format!("移出歌单失败，已回滚：{e}"));
        }
        Ok(())
    }

    /// Remove several songs from a local playlist in one atomic save. Returns
    /// the ids that were actually present and removed.
    pub fn remove_many_from_playlist(
        &mut self,
        id: &str,
        song_ids: &[String],
        store: &dyn LibraryStore,
    ) -> Result<Vec<String>, String> {
        let snapshot = self.clone();
        let wanted: std::collections::HashSet<&str> = song_ids.iter().map(|s| s.as_str()).collect();
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else {
            return Err("歌单不存在".into());
        };
        if !p.is_editable() {
            return Err("精选歌单不可编辑".into());
        }
        let before = p.song_ids.clone();
        p.song_ids.retain(|s| !wanted.contains(s.as_str()));
        let mut seen = std::collections::HashSet::new();
        let removed: Vec<String> = before
            .into_iter()
            .filter(|s| wanted.contains(s.as_str()) && seen.insert(s.clone()))
            .collect();
        if removed.is_empty() {
            return Ok(removed);
        }
        p.updated_at = now_ts();
        if let Err(e) = store.save_playlists(&self.playlists) {
            *self = snapshot;
            return Err(format!("移出歌单失败，已回滚：{e}"));
        }
        Ok(removed)
    }

    pub fn find_playlist(&self, id: &str) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.id == id)
    }
}
