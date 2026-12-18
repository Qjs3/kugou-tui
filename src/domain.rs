//! Core data model shared by providers, player, storage and UI.

use serde::{Deserialize, Serialize};

pub type SongId = String;
pub type ArtistId = String;
pub type AlbumId = String;
pub type PlaylistId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Standard,
    #[default]
    High,
    Lossless,
}

impl Quality {
    pub fn label(self) -> &'static str {
        match self {
            Quality::Standard => "标准",
            Quality::High => "高品",
            Quality::Lossless => "无损",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Quality::Standard => Quality::High,
            Quality::High => Quality::Lossless,
            Quality::Lossless => Quality::Standard,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlayMode {
    Sequential,
    RepeatOne,
    #[default]
    RepeatAll,
    Shuffle,
}

impl PlayMode {
    pub fn label(self) -> &'static str {
        match self {
            PlayMode::Sequential => "顺序播放",
            PlayMode::RepeatOne => "单曲循环",
            PlayMode::RepeatAll => "列表循环",
            PlayMode::Shuffle => "随机播放",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            PlayMode::Sequential => "→",
            PlayMode::RepeatOne => "↻¹",
            PlayMode::RepeatAll => "↻",
            PlayMode::Shuffle => "⤨",
        }
    }
    pub fn next(self) -> Self {
        match self {
            PlayMode::Sequential => PlayMode::RepeatOne,
            PlayMode::RepeatOne => PlayMode::RepeatAll,
            PlayMode::RepeatAll => PlayMode::Shuffle,
            PlayMode::Shuffle => PlayMode::Sequential,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerState {
    Idle,
    Loading { song_id: SongId },
    Playing,
    Paused,
    Buffering,
    Error { song_id: SongId, message: String, attempt: u8 },
}

impl PlayerState {
    pub fn is_active(&self) -> bool {
        !matches!(self, PlayerState::Idle)
    }
    pub fn label(&self) -> &'static str {
        match self {
            PlayerState::Idle => "未在播放",
            PlayerState::Loading { .. } => "加载中…",
            PlayerState::Playing => "正在播放",
            PlayerState::Paused => "已暂停",
            PlayerState::Buffering => "缓冲中…",
            PlayerState::Error { .. } => "播放失败",
        }
    }
}

/// P1 account model (login entries are placeholders in P0; the daily-VIP flow
/// uses the lightweight session data stored separately).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct User {
    pub id: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub login_kind: String,
    #[serde(default)]
    pub is_guest: bool,
    #[serde(default)]
    pub vip: VipInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VipInfo {
    #[serde(default)]
    pub is_vip: bool,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub daily_claimed_today: bool,
}

/// P1 offline download task (table is already created by migration v1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTask {
    pub id: String,
    pub song_id: SongId,
    #[serde(default)]
    pub quality: Quality,
    #[serde(default)]
    pub status: DownloadStatus,
    #[serde(default)]
    pub bytes_done: u64,
    #[serde(default)]
    pub bytes_total: Option<u64>,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub retries: u8,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    #[default]
    Queued,
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Song {
    pub id: SongId,
    pub title: String,
    #[serde(default)]
    pub artist_ids: Vec<ArtistId>,
    #[serde(default)]
    pub album_id: Option<AlbumId>,
    pub duration_ms: u64,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub qualities: Vec<Quality>,
    #[serde(default = "default_true")]
    pub playable: bool,
    #[serde(default)]
    pub restricted_reason: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub track_no: Option<u16>,
    /// Mock provider: relative path inside the embedded asset bundle.
    #[serde(default)]
    pub audio: Option<String>,
    /// Mock provider: relative LRC path inside the embedded asset bundle.
    #[serde(default)]
    pub lyric: Option<String>,
    #[serde(default)]
    pub translation: Option<String>,
    #[serde(default)]
    pub instrumental: bool,
    /// Online-provider display fallbacks (not needed by bundled mock songs).
    #[serde(default)]
    pub display_artists: Vec<String>,
    #[serde(default)]
    pub display_album: Option<String>,
    /// Kugou `MixSongID` (album_audio_id) used when requesting play URLs.
    #[serde(default)]
    pub album_audio_id: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Artist {
    pub id: ArtistId,
    pub name: String,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub bio: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Album {
    pub id: AlbumId,
    pub name: String,
    #[serde(default)]
    pub artist_ids: Vec<ArtistId>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub song_ids: Vec<SongId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Playlist {
    pub id: PlaylistId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Hex colour used by the generated tile cover.
    #[serde(default = "default_cover")]
    pub cover_color: String,
    #[serde(default = "default_emoji")]
    pub emoji: String,
    #[serde(default)]
    pub song_ids: Vec<SongId>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// `mock` for bundled editorial playlists, `local` for user-created ones.
    #[serde(default = "default_origin")]
    pub origin: String,
}

fn default_cover() -> String {
    "#2563eb".into()
}
fn default_emoji() -> String {
    "🎵".into()
}
fn default_origin() -> String {
    "local".into()
}

impl Playlist {
    pub fn is_editable(&self) -> bool {
        self.origin != "mock"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Chart {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub song_ids: Vec<SongId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueueItem {
    pub uid: String,
    pub song_id: SongId,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RecentEntry {
    pub song_id: SongId,
    pub played_at: i64,
    pub play_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    #[default]
    All,
    Song,
    Artist,
    Album,
    Playlist,
    Lyric,
}

impl SearchKind {
    pub const ALL: [SearchKind; 6] = [
        SearchKind::All,
        SearchKind::Song,
        SearchKind::Artist,
        SearchKind::Album,
        SearchKind::Playlist,
        SearchKind::Lyric,
    ];
    pub fn label(self) -> &'static str {
        match self {
            SearchKind::All => "综合",
            SearchKind::Song => "歌曲",
            SearchKind::Artist => "歌手",
            SearchKind::Album => "专辑",
            SearchKind::Playlist => "歌单",
            SearchKind::Lyric => "歌词",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHistory {
    pub query: String,
    #[serde(default)]
    pub kind: SearchKind,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchRequest {
    pub query: String,
    #[serde(default)]
    pub kind: SearchKind,
}

#[derive(Debug, Clone, Default)]
pub struct SearchResults {
    pub songs: Vec<Song>,
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub playlists: Vec<Playlist>,
    pub lyrics: Vec<LyricHit>,
}

impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
            && self.artists.is_empty()
            && self.albums.is_empty()
            && self.playlists.is_empty()
            && self.lyrics.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct LyricHit {
    pub song: Song,
    pub line: String,
    pub start_ms: u64,
    pub matched_translation: bool,
}

#[derive(Debug, Clone)]
pub struct HomeFeed {
    pub playlists: Vec<Playlist>,
    pub new_songs: Vec<Song>,
    pub charts: Vec<Chart>,
}

#[derive(Debug, Clone)]
pub struct PlaylistDetail {
    pub playlist: Playlist,
    pub songs: Vec<Song>,
}

#[derive(Debug, Clone)]
pub struct AlbumDetail {
    pub album: Album,
    pub songs: Vec<Song>,
}

#[derive(Debug, Clone)]
pub struct ArtistDetail {
    pub artist: Artist,
    pub songs: Vec<Song>,
    pub albums: Vec<Album>,
}

#[derive(Debug, Clone)]
pub struct StreamInfo {
    /// Local file path, or URL for remote providers.
    pub source: String,
    pub quality: Quality,
}

#[derive(Debug, Clone, Default)]
pub struct RawLyrics {
    pub text: Option<String>,
    pub translation: Option<String>,
    pub instrumental: bool,
}

#[derive(Debug, Clone)]
pub struct CoverImage {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackSnapshot {
    #[serde(default)]
    pub current_uid: Option<String>,
    #[serde(default)]
    pub position_ms: u64,
    #[serde(default = "default_volume")]
    pub volume: u8,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub mode: PlayMode,
    #[serde(default = "default_speed")]
    pub speed: f32,
    #[serde(default)]
    pub quality: Quality,
}

fn default_volume() -> u8 {
    70
}
fn default_speed() -> f32 {
    1.0
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            current_uid: None,
            position_ms: 0,
            volume: default_volume(),
            muted: false,
            mode: PlayMode::default(),
            speed: default_speed(),
            quality: Quality::default(),
        }
    }
}

/// Persisted playback state (the runtime state machine is [`PlayerState`]).
pub type PlaybackState = PlaybackSnapshot;

/// Outcome of a completed one-day VIP claim (mirrors e-cells `VipClaimStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VipStatus {
    #[default]
    None,
    Success,
    AlreadyClaimed,
    Failed,
}

impl VipStatus {
    pub fn label(self) -> &'static str {
        match self {
            VipStatus::None => "尚未领取",
            VipStatus::Success => "领取成功",
            VipStatus::AlreadyClaimed => "今日已领取",
            VipStatus::Failed => "领取失败",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VipRecord {
    #[serde(default)]
    pub day: String,
    #[serde(default)]
    pub receive_vip: Option<i64>,
    #[serde(default)]
    pub vip_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VipOpResult {
    #[serde(default)]
    pub status: i64,
    #[serde(default)]
    pub error_code: Option<i64>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VipClaimResult {
    pub status: VipStatus,
    pub message: String,
}

impl VipClaimResult {
    pub fn new(status: VipStatus, message: impl Into<String>) -> Self {
        Self { status, message: message.into() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VipPersisted {
    #[serde(default = "default_true")]
    pub auto_enabled: bool,
    #[serde(default)]
    pub last_status: VipStatus,
    #[serde(default)]
    pub last_message: String,
    #[serde(default)]
    pub last_time: Option<i64>,
    #[serde(default)]
    pub last_run_key: Option<String>,
}

impl Default for VipPersisted {
    fn default() -> Self {
        Self {
            auto_enabled: true,
            last_status: VipStatus::None,
            last_message: String::new(),
            last_time: None,
            last_run_key: None,
        }
    }
}
