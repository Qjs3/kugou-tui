//! Deterministic in-process provider backed by embedded mock assets.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::Deserialize;

use super::assets::{asset, LIBRARY_JSON};
use super::{MusicProvider, ProviderError, ProviderResult};
use crate::domain::*;
use crate::lyrics;

#[derive(Debug, Clone, Deserialize)]
struct LibraryFile {
    #[serde(default)]
    hot_searches: Vec<String>,
    #[serde(default)]
    artists: Vec<Artist>,
    #[serde(default)]
    albums: Vec<Album>,
    #[serde(default)]
    songs: Vec<Song>,
    #[serde(default)]
    playlists: Vec<Playlist>,
    #[serde(default)]
    charts: Vec<Chart>,
}

pub struct MockProvider {
    lib: LibraryFile,
    song_idx: HashMap<String, usize>,
    artist_idx: HashMap<String, usize>,
    album_idx: HashMap<String, usize>,
    playlist_idx: HashMap<String, usize>,
    audio_dir: PathBuf,
    materialized: Mutex<HashSet<String>>,
    /// Test/demo hook: force resolving this song id to fail (to exercise retry).
    pub fail_stream_for: Mutex<Option<String>>,
}

impl MockProvider {
    pub fn new(audio_dir: PathBuf) -> Self {
        let mut lib: LibraryFile =
            serde_json::from_slice(LIBRARY_JSON).expect("embedded mock library.json must be valid");
        // Editorial playlists from the mock catalogue are read-only; only user
        // playlists persisted in SQLite are editable.
        for p in &mut lib.playlists {
            p.origin = "mock".into();
        }
        let index = |it: Vec<(String, usize)>| it.into_iter().collect::<HashMap<_, _>>();
        let song_idx = index(lib.songs.iter().enumerate().map(|(i, s)| (s.id.clone(), i)).collect());
        let artist_idx = index(lib.artists.iter().enumerate().map(|(i, s)| (s.id.clone(), i)).collect());
        let album_idx = index(lib.albums.iter().enumerate().map(|(i, s)| (s.id.clone(), i)).collect());
        let playlist_idx = index(lib.playlists.iter().enumerate().map(|(i, s)| (s.id.clone(), i)).collect());
        Self {
            lib,
            song_idx,
            artist_idx,
            album_idx,
            playlist_idx,
            audio_dir,
            materialized: Mutex::new(HashSet::new()),
            fail_stream_for: Mutex::new(None),
        }
    }

    pub fn songs(&self) -> &[Song] {
        &self.lib.songs
    }

    fn artist_names_for(&self, ids: &[String]) -> String {
        ids.iter()
            .filter_map(|id| self.artist_idx.get(id).map(|i| self.lib.artists[*i].name.clone()))
            .collect::<Vec<_>>()
            .join(" / ")
    }

    fn album_name_of(&self, song: &Song) -> String {
        song.album_id
            .as_ref()
            .and_then(|id| self.album_idx.get(id))
            .map(|i| self.lib.albums[*i].name.clone())
            .unwrap_or_default()
    }

    fn raw_lyrics(&self, song: &Song) -> RawLyrics {
        if song.instrumental {
            return RawLyrics { text: None, translation: None, instrumental: true };
        }
        let text = song
            .lyric
            .as_ref()
            .and_then(|rel| asset(rel))
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(str::to_owned);
        let translation = song
            .translation
            .as_ref()
            .and_then(|rel| asset(rel))
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(str::to_owned);
        RawLyrics { text, translation, instrumental: false }
    }
}

impl MusicProvider for MockProvider {
    fn id(&self) -> &'static str {
        "mock"
    }

    fn home(&self) -> ProviderResult<HomeFeed> {
        let mut playlists = self.lib.playlists.clone();
        playlists.sort_by(|a, b| b.pinned.cmp(&a.pinned));
        let new_songs: Vec<Song> = self.lib.songs.iter().rev().take(6).cloned().collect();
        Ok(HomeFeed {
            playlists,
            new_songs,
            charts: self.lib.charts.clone(),
        })
    }

    fn hot_searches(&self) -> ProviderResult<Vec<String>> {
        Ok(self.lib.hot_searches.clone())
    }

    fn search(&self, req: &SearchRequest) -> ProviderResult<SearchResults> {
        let q = req.query.trim().to_lowercase();
        if q.is_empty() {
            return Ok(SearchResults::default());
        }
        let has = |s: &str| s.to_lowercase().contains(&q);
        let want = |k: SearchKind| req.kind == SearchKind::All || req.kind == k;

        let mut res = SearchResults::default();

        if want(SearchKind::Song) {
            let mut scored: Vec<(i32, Song)> = Vec::new();
            for s in &self.lib.songs {
                let mut score = 0;
                if has(&s.title) {
                    score += 100;
                }
                let artists = self.artist_names_for(&s.artist_ids);
                if has(&artists) {
                    score += 60;
                }
                if has(&self.album_name_of(s)) {
                    score += 40;
                }
                if s.tags.iter().any(|t| has(t)) {
                    score += 20;
                }
                if score > 0 {
                    scored.push((score, s.clone()));
                }
            }
            scored.sort_by(|a, b| b.0.cmp(&a.0));
            res.songs = scored.into_iter().map(|(_, s)| s).collect();
        }

        if want(SearchKind::Artist) {
            res.artists = self
                .lib
                .artists
                .iter()
                .filter(|a| has(&a.name) || has(&a.bio))
                .cloned()
                .collect();
        }

        if want(SearchKind::Album) {
            res.albums = self
                .lib
                .albums
                .iter()
                .filter(|a| has(&a.name) || has(&a.description) || has(&self.artist_names_for(&a.artist_ids)))
                .cloned()
                .collect();
        }

        if want(SearchKind::Playlist) {
            res.playlists = self
                .lib
                .playlists
                .iter()
                .filter(|p| {
                    has(&p.name) || has(&p.description) || p.tags.iter().any(|t| has(t))
                })
                .cloned()
                .collect();
        }

        if want(SearchKind::Lyric) {
            for s in &self.lib.songs {
                if s.instrumental {
                    continue;
                }
                let raw = self.raw_lyrics(s);
                if let Ok(doc) = lyrics::parse_lyrics(&raw) {
                    for line in &doc.lines {
                        if line.text.to_lowercase().contains(&q) {
                            res.lyrics.push(LyricHit {
                                song: s.clone(),
                                line: line.text.clone(),
                                start_ms: line.start_ms,
                                matched_translation: false,
                            });
                            break;
                        }
                        if line
                            .translation
                            .as_ref()
                            .map(|t| t.to_lowercase().contains(&q))
                            .unwrap_or(false)
                        {
                            res.lyrics.push(LyricHit {
                                song: s.clone(),
                                line: line.text.clone(),
                                start_ms: line.start_ms,
                                matched_translation: true,
                            });
                            break;
                        }
                    }
                }
            }
        }
        Ok(res)
    }

    fn song(&self, id: &SongId) -> ProviderResult<Song> {
        self.song_idx
            .get(id)
            .map(|i| self.lib.songs[*i].clone())
            .ok_or_else(|| ProviderError::NotFound(format!("歌曲不存在: {id}")))
    }

    fn resolve_stream(&self, id: &SongId, quality: Quality) -> ProviderResult<StreamInfo> {
        if let Ok(mut guard) = self.fail_stream_for.lock() {
            if guard.as_deref() == Some(id.as_str()) {
                *guard = None;
                return Err(ProviderError::Network("模拟网络抖动（仅失败一次）".into()));
            }
        }
        let song = self.song(id)?;
        if !song.playable {
            return Err(ProviderError::Restricted(
                song.restricted_reason.unwrap_or_else(|| "暂无版权，无法播放".into()),
            ));
        }
        let rel = song
            .audio
            .ok_or_else(|| ProviderError::NotFound("Mock 歌曲缺少音频".into()))?;
        let bytes = asset(&rel).ok_or_else(|| ProviderError::NotFound(format!("缺少内嵌音频 {rel}")))?;
        let name = rel.rsplit('/').next().unwrap_or("track.ogg");
        fs::create_dir_all(&self.audio_dir).map_err(|e| ProviderError::Other(format!("创建缓存目录失败: {e}")))?;
        let path = self.audio_dir.join(name);
        let need_write = !path.exists() || fs::metadata(&path).map(|m| m.len() as usize != bytes.len()).unwrap_or(true);
        if need_write {
            fs::write(&path, bytes).map_err(|e| ProviderError::Other(format!("写入缓存音频失败: {e}")))?;
        }
        if let Ok(mut guard) = self.materialized.lock() {
            guard.insert(name.to_string());
        }
        Ok(StreamInfo { source: path.to_string_lossy().into_owned(), quality })
    }

    fn lyrics(&self, id: &SongId) -> ProviderResult<RawLyrics> {
        let song = self.song(id)?;
        Ok(self.raw_lyrics(&song))
    }

    fn cover(&self, reference: &str) -> ProviderResult<CoverImage> {
        let bytes = asset(reference)
            .ok_or_else(|| ProviderError::NotFound(format!("封面不存在: {reference}")))?;
        Ok(CoverImage { bytes: bytes.to_vec(), mime: "image/png" })
    }

    fn everyday_recommend(&self) -> ProviderResult<Vec<Song>> {
        // Offline Mock demo only: deterministic daily rotation over playable songs.
        let day = crate::vip::today_local();
        let hash = |text: &str| -> u64 {
            let mut h: u64 = 0xcbf29ce484222325;
            for b in text.bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            h
        };
        let mut songs: Vec<Song> = self.lib.songs.iter().filter(|s| s.playable).cloned().collect();
        if songs.is_empty() {
            songs = self.lib.songs.clone();
        }
        songs.sort_by(|a, b| {
            let ka = format!("{day}:{}", a.id);
            let kb = format!("{day}:{}", b.id);
            hash(&ka).cmp(&hash(&kb)).then_with(|| a.id.cmp(&b.id))
        });
        songs.truncate(6);
        Ok(songs)
    }

    fn playlist(&self, id: &PlaylistId) -> ProviderResult<PlaylistDetail> {
        let playlist = self
            .playlist_idx
            .get(id)
            .map(|i| self.lib.playlists[*i].clone())
            .ok_or_else(|| ProviderError::NotFound(format!("歌单不存在: {id}")))?;
        let songs = playlist.song_ids.iter().filter_map(|id| self.song(id).ok()).collect();
        Ok(PlaylistDetail { playlist, songs })
    }

    fn album(&self, id: &AlbumId) -> ProviderResult<AlbumDetail> {
        let album = self
            .album_idx
            .get(id)
            .map(|i| self.lib.albums[*i].clone())
            .ok_or_else(|| ProviderError::NotFound(format!("专辑不存在: {id}")))?;
        let songs = album.song_ids.iter().filter_map(|id| self.song(id).ok()).collect();
        Ok(AlbumDetail { album, songs })
    }

    fn artist(&self, id: &ArtistId) -> ProviderResult<ArtistDetail> {
        let artist = self
            .artist_idx
            .get(id)
            .map(|i| self.lib.artists[*i].clone())
            .ok_or_else(|| ProviderError::NotFound(format!("歌手不存在: {id}")))?;
        let albums: Vec<Album> = self
            .lib
            .albums
            .iter()
            .filter(|a| a.artist_ids.contains(id))
            .cloned()
            .collect();
        let songs = self
            .lib
            .songs
            .iter()
            .filter(|s| s.artist_ids.contains(id))
            .cloned()
            .collect();
        Ok(ArtistDetail { artist, songs, albums })
    }

    fn charts(&self) -> ProviderResult<Vec<Chart>> {
        Ok(self.lib.charts.clone())
    }

    fn all_songs(&self) -> Vec<Song> {
        self.lib.songs.clone()
    }
    fn all_playlists(&self) -> Vec<Playlist> {
        self.lib.playlists.clone()
    }
    fn all_charts(&self) -> Vec<Chart> {
        self.lib.charts.clone()
    }
    fn all_albums(&self) -> Vec<Album> {
        self.lib.albums.clone()
    }
    fn all_artists(&self) -> Vec<Artist> {
        self.lib.artists.clone()
    }
}
