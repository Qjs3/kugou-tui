//! Provider abstraction: all catalogue, stream, lyric and cover data comes from
//! here. UI code never knows whether it is talking to the mock library, a local
//! library or a remote service.

use std::fmt;

use crate::domain::*;
use crate::providers::kugou::session::KugouSession;

pub mod assets;
pub mod kugou;
pub mod mock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    NotFound(String),
    Unsupported(String),
    Unauthorized(String),
    Network(String),
    Restricted(String),
    Other(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::NotFound(m) => write!(f, "{m}"),
            ProviderError::Unsupported(m) => write!(f, "暂不支持：{m}"),
            ProviderError::Unauthorized(m) => write!(f, "未登录：{m}"),
            ProviderError::Network(m) => write!(f, "网络异常：{m}"),
            ProviderError::Restricted(m) => write!(f, "{m}"),
            ProviderError::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for ProviderError {}

pub type ProviderResult<T> = Result<T, ProviderError>;

pub trait MusicProvider: Send + Sync {
    fn id(&self) -> &'static str;

    fn home(&self) -> ProviderResult<HomeFeed>;
    fn search(&self, req: &SearchRequest) -> ProviderResult<SearchResults>;
    fn hot_searches(&self) -> ProviderResult<Vec<String>> {
        Ok(vec![])
    }
    fn song(&self, id: &SongId) -> ProviderResult<Song>;
    fn resolve_stream(&self, id: &SongId, quality: Quality) -> ProviderResult<StreamInfo>;
    fn lyrics(&self, id: &SongId) -> ProviderResult<RawLyrics>;
    fn cover(&self, reference: &str) -> ProviderResult<CoverImage>;
    /// Daily song recommendations. The online provider uses Kugou Concept's
    /// `/everyday_song_recommend` endpoint; Mock uses a deterministic offline list.
    fn everyday_recommend(&self) -> ProviderResult<Vec<Song>> {
        Ok(vec![])
    }
    fn playlist(&self, id: &PlaylistId) -> ProviderResult<PlaylistDetail>;
    fn album(&self, id: &AlbumId) -> ProviderResult<AlbumDetail>;
    fn artist(&self, id: &ArtistId) -> ProviderResult<ArtistDetail>;
    fn charts(&self) -> ProviderResult<Vec<Chart>>;
    fn all_songs(&self) -> Vec<Song> {
        vec![]
    }
    fn all_playlists(&self) -> Vec<Playlist> {
        vec![]
    }
    fn all_charts(&self) -> Vec<Chart> {
        vec![]
    }
    fn all_albums(&self) -> Vec<Album> {
        vec![]
    }
    fn all_artists(&self) -> Vec<Artist> {
        vec![]
    }
    /// Update the authenticated Kugou session after QR login (no-op for Mock).
    fn set_kugou_session(&self, _session: &KugouSession) {}
}

/// Small helper used by UI for resolving display names.
pub fn artist_names(provider: &dyn MusicProvider, song: &Song) -> Vec<String> {
    song.artist_ids
        .iter()
        .filter_map(|id| provider.artist(id).ok().map(|a| a.artist.name))
        .collect()
}
