//! Application state, navigation, key/mouse routing, overlays and async task
//! orchestration. Rendering lives in `ui.rs` and never performs I/O.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{KeyEvent, KeyModifiers, MouseButton, MouseEvent};
use ratatui::layout::Rect;

use crate::audio::{AudioCmd, AudioEvent, AudioHandle};
use crate::auth::{AuthBackend, AuthSession, AuthState, MockAuth, QrKind, QrPoll};
use crate::config::{AudioBackendKind, Config, CoverProtocol, NavMode, NowPlayingSplit, Paths, ProviderKind, ThemeMode};
use crate::cover::{decode_cover, effective_protocol, env_claims_kitty, env_claims_truecolor, DecodedCover, EffectiveCover, KittyPlacement};
use crate::domain::*;
use crate::download::{part_path, run_download_with_finalize, DownloadEvent};
use crate::library::Library;
use crate::mpris::{MprisSnapshot, MPRIS_NO_TRACK};
use crate::lyrics::{parse_lyrics, LyricDoc};
use crate::player::{Player, PlayerEffect};
use crate::providers::kugou::cloud::{self, CloudListRef, CloudOpOutcome, CloudSyncOutcome, CloudSyncState};
use crate::providers::kugou::{KugouAuthBackend, KugouSession, KugouVipApi};
use crate::providers::MusicProvider;
use crate::storage::{now_ts, LibraryStore, SqliteStorage};
use crate::theme::{Rgb, Theme, ThemeCache};
use crate::sync::{merge_snapshot, snapshot_from, SyncSnapshot};
use crate::vip::{apply_result, identity_from_parts, perform_claim, should_auto_run, status_text, today_local, MockVipApi};

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 24;
/// Maximum concurrently active download workers. Keeping this small prevents
/// mass "download all" selections from flooding the UI event channel/SQLite.
pub const MAX_ACTIVE_DOWNLOADS: usize = 3;

// ---------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub enum Msg {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Resize,
    FocusLost,
    Tick,
    Audio(AudioEvent),
    SearchDone { req_id: u64, query: String, result: Result<SearchResults, String> },
    LyricsDone { song_id: String, result: Result<LyricDoc, String> },
    CoverDone { key: String, result: Result<DecodedCover, String> },
    StreamResolved { token: u64, song_id: String, start_ms: u64, result: Result<StreamInfo, String> },
    Download(DownloadEvent),
    QrPolled(Result<QrPoll, String>),
    VipDone { identity: String, today: String, result: VipClaimResult, mock_records: Option<Vec<VipRecord>> },
    CloudSyncDone(Result<CloudSyncOutcome, String>),
    CloudOpDone(CloudOpOutcome),
    DailyRecsDone { date: String, request_id: u64, result: Result<Vec<Song>, String> },
    Tray(TrayAction),
    Mpris(MprisCommand),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    TogglePlay,
    Next,
    Prev,
    Settings,
    Quit,
    OpenMain,
}

#[derive(Debug, Clone)]
pub enum MprisCommand {
    Next,
    Previous,
    Pause,
    PlayPause,
    Play,
    Stop,
    Seek(i64),
    SetPosition(String, i64),
    SetVolume(f64),
    SetRate(f64),
    SetLoopStatus(String),
    SetShuffle(bool),
    Raise,
    Quit,
}

// ---------------------------------------------------------------------------
// Navigation & focus
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Home,
    Search,
    Rank,
    Recent,
    Favorites,
    Downloads,
    Queue,
    Settings,
    Account,
    Browse,
    Playlist(String),
    Album(String),
    Artist(String),
    NowPlaying,
}

impl Route {
    pub fn title(&self) -> String {
        match self {
            Route::Home => "发现 · 首页".into(),
            Route::Search => "搜索".into(),
            Route::Rank => "排行榜".into(),
            Route::Recent => "最近播放".into(),
            Route::Favorites => "我的收藏".into(),
            Route::Downloads => "下载管理".into(),
            Route::Queue => "播放队列".into(),
            Route::Settings => "设置".into(),
            Route::Account => "账号与每日 VIP".into(),
            Route::Browse => "分类浏览".into(),
            Route::Playlist(id) => format!("歌单 · {id}"),
            Route::Album(id) => format!("专辑 · {id}"),
            Route::Artist(id) => format!("歌手 · {id}"),
            Route::NowPlaying => "正在播放".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPane {
    Content,
    Sidebar,
    PlayerBar,
}

/// Which visual layer receives mouse hover highlighting for the current frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverLayer {
    Base,
    Overlay,
}

/// Top-level page tabs, in the same order as the `1..8` quick-nav shortcuts.
/// Rank and Browse are intentionally not exposed as top-level tabs.
pub const PAGE_TABS: [Route; 8] = [
    Route::Home,
    Route::Search,
    Route::Recent,
    Route::Favorites,
    Route::Downloads,
    Route::Queue,
    Route::Settings,
    Route::Account,
];

pub fn page_tab_label(route: &Route) -> &'static str {
    match route {
        Route::Home => "首页",
        Route::Search => "搜索",
        Route::Rank => "榜单",
        Route::Recent => "最近",
        Route::Favorites => "收藏",
        Route::Downloads => "下载",
        Route::Queue => "队列",
        Route::Settings => "设置",
        Route::Account => "账号",
        _ => "页面",
    }
}

pub fn primary_tab_index(route: &Route) -> Option<usize> {
    match route {
        Route::Home => Some(0),
        Route::Search => Some(1),
        Route::Recent => Some(2),
        Route::Favorites => Some(3),
        Route::Downloads => Some(4),
        Route::Queue => Some(5),
        Route::Settings => Some(6),
        Route::Account => Some(7),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarKind {
    Nav(Route),
    Playlist(String),
    NewPlaylist,
    Account,
    Settings,
    Help,
}

#[derive(Debug, Clone)]
pub struct SidebarEntry {
    pub kind: SidebarKind,
    pub icon: &'static str,
    pub label: String,
    pub header: bool,
    pub local_playlist: bool,
}

// ---------------------------------------------------------------------------
// Page list model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    Header,
    Song(String),
    LyricHit { song_id: String, start_ms: u64 },
    Playlist(String),
    Artist(String),
    Album(String),
    Chart(String),
    QueueItem(String),
    SearchQuick(String),
    Setting(String),
    Account(String),
    Download(String),
    Browse(String),
}

#[derive(Debug, Clone)]
pub struct PageRow {
    pub kind: RowKind,
    pub title: String,
    pub subtitle: String,
    pub right: String,
    /// `Some(checked)` when the page is in multi-select edit mode and this row
    /// is a selectable song (renders a `[x]` / `[ ]` checkbox).
    pub check: Option<bool>,
}

impl PageRow {
    pub fn header(title: impl Into<String>) -> Self {
        Self { kind: RowKind::Header, title: title.into(), subtitle: String::new(), right: String::new(), check: None }
    }
    pub fn selectable(kind: RowKind, title: impl Into<String>, subtitle: impl Into<String>, right: impl Into<String>) -> Self {
        Self { kind, title: title.into(), subtitle: subtitle.into(), right: right.into(), check: None }
    }
    pub fn is_selectable(&self) -> bool {
        !matches!(self.kind, RowKind::Header)
    }
}

/// Index in `rows` of the `sel`-th selectable row.
pub fn selected_row_index(rows: &[PageRow], sel: usize) -> Option<usize> {
    rows.iter().enumerate().filter(|(_, r)| r.is_selectable()).nth(sel).map(|(i, _)| i)
}

pub fn selectable_count(rows: &[PageRow]) -> usize {
    rows.iter().filter(|r| r.is_selectable()).count()
}

// ---------------------------------------------------------------------------
// Overlays
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    DeletePlaylist(String),
    ClearQueue,
    RemoveSelectedSongs { route: Route, song_ids: Vec<String> },
}

#[derive(Debug, Clone)]
pub enum Overlay {
    Help { scroll: usize },
    Confirm { title: String, message: String, action: ConfirmAction, focus_yes: bool },
    AddToPlaylist(AddToPlaylistState),
    PlaylistEditor(PlaylistEditorState),
    Queue(QueueDrawerState),
    Login(LoginState),
    SettingInput(SettingInputState),
    SettingChoice(SettingChoiceState),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddFocus {
    Search,
    List,
    New,
    Confirm,
}

#[derive(Debug, Clone)]
pub struct AddToPlaylistState {
    pub song_ids: Vec<String>,
    pub query: String,
    pub cursor: usize,
    pub selected: HashSet<String>,
    pub focus: AddFocus,
    pub sel: usize,
    pub scroll: usize,
    /// True after a mouse-wheel scroll: keep the viewport independent from the
    /// selected row until keyboard navigation moves the selection again.
    pub manual_scroll: bool,
}

#[derive(Debug, Clone)]
pub struct PlaylistEditorState {
    /// `None` = create, `Some(id)` = edit existing local playlist.
    pub playlist_id: Option<String>,
    pub then_add_songs: Vec<String>,
    pub name: String,
    pub description: String,
    pub tags: String,
    /// Optional cover emoji; empty means keep the current / auto-generated one.
    pub emoji: String,
    pub focus: usize,
    pub cursor: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginStage {
    Menu,
    Qr,
    Sms,
    Email,
    Profile,
}

#[derive(Debug, Clone)]
pub struct LoginState {
    pub stage: LoginStage,
    pub focus: usize,
    pub phone: String,
    pub code: String,
    pub email: String,
    pub password: String,
    pub cursor: usize,
    pub error: Option<String>,
    pub info: Option<String>,
    pub qr_rows: Vec<String>,
    pub qr_url: String,
    pub qr_ticket: String,
    pub qr_matrix: Option<Vec<Vec<bool>>>,
    pub qr_kind: QrKind,
}

impl LoginState {
    pub fn menu(stage: LoginStage) -> Self {
        Self {
            stage,
            focus: 0,
            phone: String::new(),
            code: String::new(),
            email: String::new(),
            password: String::new(),
            cursor: 0,
            error: None,
            info: None,
            qr_rows: Vec::new(),
            qr_url: String::new(),
            qr_ticket: String::new(),
            qr_matrix: None,
            qr_kind: QrKind::Kugou,
        }
    }
}

/// Popup list overlay for choosing one value of an enumerated setting.
#[derive(Debug, Clone)]
pub struct SettingChoiceState {
    pub key: String,
    pub title: String,
    pub hint: String,
    pub labels: Vec<String>,
    pub selected: usize,
    pub current: usize,
}

/// Text input overlay for editing a configuration value from the TUI.
#[derive(Debug, Clone)]
pub struct SettingInputState {
    pub key: String,
    pub title: String,
    pub hint: String,
    pub value: String,
    pub cursor: usize,
    pub secret: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseSort {
    Default,
    Title,
    Duration,
    Artist,
}

impl BrowseSort {
    pub fn label(self) -> &'static str {
        match self {
            BrowseSort::Default => "默认",
            BrowseSort::Title => "标题",
            BrowseSort::Duration => "时长",
            BrowseSort::Artist => "歌手",
        }
    }
    pub fn next(self) -> Self {
        match self {
            BrowseSort::Default => BrowseSort::Title,
            BrowseSort::Title => BrowseSort::Duration,
            BrowseSort::Duration => BrowseSort::Artist,
            BrowseSort::Artist => BrowseSort::Default,
        }
    }
}

#[derive(Debug, Clone)]
pub struct QueueDrawerState {
    pub sel: usize,
    pub scroll: usize,
    pub button_focus: bool,
    pub button: usize,
    /// True after a mouse-wheel scroll (see AddToPlaylistState::manual_scroll).
    pub manual_scroll: bool,
}

// ---------------------------------------------------------------------------
// Page state structs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchStatus {
    Idle,
    Loading,
    Done,
    Error,
}

#[derive(Debug, Clone)]
pub struct SearchState {
    pub input: String,
    pub cursor: usize,
    pub editing: bool,
    pub kind: SearchKind,
    pub results: SearchResults,
    pub status: SearchStatus,
    pub error: Option<String>,
    pub req_id: u64,
    pub sel: usize,
    pub scroll: usize,
    pub manual_scroll: bool,
    pub pending_since: Option<Instant>,
    pub last_requested: String,
    pub explicit_submit: bool,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            input: String::new(),
            cursor: 0,
            editing: false,
            kind: SearchKind::All,
            results: SearchResults::default(),
            status: SearchStatus::Idle,
            error: None,
            req_id: 0,
            sel: 0,
            scroll: 0,
            manual_scroll: false,
            pending_since: None,
            last_requested: String::new(),
            explicit_submit: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ListState {
    pub sel: usize,
    pub scroll: usize,
    /// True after a mouse-wheel scroll: keep the viewport independent from the
    /// selected row until keyboard navigation moves the selection again.
    pub manual_scroll: bool,
}

/// Most recent input source that picked a song for the sidebar cover preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewInput {
    Mouse,
    #[default]
    Keyboard,
}

/// Multi-select edit mode on playlist detail pages (including Favorites).
#[derive(Debug, Clone, Default)]
pub struct SelectionState {
    pub active: bool,
    pub selected: BTreeSet<String>,
}

impl SelectionState {
    pub fn is_selected(&self, song_id: &str) -> bool {
        self.selected.contains(song_id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LyricStatus {
    Idle,
    Loading,
    Ready,
    Empty,
    Instrumental,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct LyricView {
    pub song_id: Option<String>,
    pub status: LyricStatus,
    pub doc: LyricDoc,
    pub follow: bool,
}

impl Default for LyricView {
    fn default() -> Self {
        Self { song_id: None, status: LyricStatus::Idle, doc: LyricDoc::default(), follow: true }
    }
}

// ---------------------------------------------------------------------------
// Hit regions (filled during render, consumed by mouse handler)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitAction {
    SidebarToggle,
    SidebarEntry(usize),
    TopBack,
    TopForward,
    TopSearch,
    PageTabPrev,
    PageTabNext,
    PlayPrev,
    PlayToggle,
    PlayNext,
    PlayMode,
    PlayMute,
    PlayHeart,
    PlayAdd,
    PlayQueue,
    PlayNowPlaying,
    PlayViz,
    PlayVolumeUp,
    PlayVolumeDown,
    ProgressBar,
    LyricRow(usize),
    ResumeFollow,
    ToggleTranslation,
    PageRow(usize),
    SearchTab(SearchKind),
    OverlayRow(usize),
    OverlayButton(String),
    NavModeToggle,
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub rect: Rect,
    pub action: HitAction,
}

// ---------------------------------------------------------------------------
// Toast
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub error: bool,
    pub until: Instant,
}

// ---------------------------------------------------------------------------
// Audio info
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedAudio {
    Mpv,
    Mock,
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

/// Fetch a cover through the persistent disk cache first, then the provider.
/// Successful provider images are normalized by `decode_cover` and cached as PNG.
fn fetch_cover_cached(provider: &Arc<dyn MusicProvider>, cache_dir: &Path, reference: &str) -> Result<DecodedCover, String> {
    if let Some(bytes) = crate::cover::load_cached_cover(cache_dir, reference) {
        if let Ok(cover) = decode_cover(reference, bytes) {
            return Ok(cover);
        }
    }
    let img = provider.cover(reference).map_err(|e| e.to_string())?;
    let cover = decode_cover(reference, img.bytes)?;
    if let Err(e) = crate::cover::store_cached_cover(cache_dir, reference, &cover.png) {
        tracing::warn!("store cover cache failed: {e}");
    }
    Ok(cover)
}

pub struct App {
    pub cfg: Config,
    pub paths: Paths,
    pub provider: Arc<dyn MusicProvider>,
    pub provider_id: String,
    pub store: Arc<SqliteStorage>,
    pub audio: AudioHandle,
    pub audio_kind: ResolvedAudio,
    pub audio_label: String,
    pub msg_tx: Sender<Msg>,

    // catalogue caches
    pub songs: HashMap<String, Song>,
    pub artists: HashMap<String, Artist>,
    pub albums: HashMap<String, Album>,
    pub mock_playlists: Vec<Playlist>,
    pub local_playlists_from_lib: (), // marker to keep local playlists in library
    pub charts: Vec<Chart>,
    pub hot_searches: Vec<String>,

    // services
    pub library: Library,
    pub player: Player,

    // offline downloads (P1)
    pub downloads: Vec<DownloadTask>,
    pub download_stop: HashMap<String, Arc<AtomicBool>>,
    pub download_dir: PathBuf,
    pub preload_inflight: HashSet<String>,

    // P1/P2: auth, sync, discovery
    pub auth: AuthState,
    pub auth_backend: Arc<dyn AuthBackend>,
    pub last_sync_at: Option<i64>,
    pub last_sync_msg: Option<String>,
    /// Daily recommendations (ids in display order), fetched from the
    /// provider (Kugou Concept online endpoint / Mock offline fallback).
    pub daily_recs: Vec<String>,
    pub daily_recs_date: String,
    pub daily_recs_loading: bool,
    pub daily_recs_req: u64,
    pub daily_recs_error: Option<String>,
    pub browse_tag: Option<String>,
    pub browse_sort: BrowseSort,
    pub qr_polling: bool,
    pub last_qr_poll: Instant,
    pub cloud_state: CloudSyncState,
    pub cloud_syncing: bool,
    pub cloud_auto_sync_done: bool,

    // navigation / focus
    pub route: Route,
    pub back: Vec<Route>,
    pub forward: Vec<Route>,
    pub focus: FocusPane,
    pub sidebar_selected: usize,
    pub sidebar_collapsed: bool,

    // page states
    pub home: ListState,
    pub rank: ListState,
    pub recent: ListState,
    pub favorites: ListState,
    pub queue_page: ListState,
    pub settings: ListState,
    pub account: ListState,
    pub detail: ListState,
    pub detail_key: String,
    pub selection: SelectionState,
    pub browse: ListState,
    pub downloads_page: ListState,
    pub search: SearchState,

    // now playing
    pub lyric: LyricView,
    pub lyric_scroll: i64,
    pub lyric_scroll_anim_initialized: bool,
    pub lyric_scroll_anim_from: f32,
    pub lyric_scroll_anim_to: f32,
    pub lyric_scroll_anim_start: Instant,
    pub lyric_scroll_anim_ms: u64,
    pub lyric_scroll_animating: bool,
    pub cover_loaded: Option<Arc<DecodedCover>>,
    pub cover_pending: Option<String>,
    pub cover_error: Option<String>,
    pub cover_cache: HashMap<String, Arc<DecodedCover>>,
    /// Preview state for the sidebar cover (hovered or keyboard-highlighted
    /// song): loaded independently so previewing never changes the theme.
    pub preview_song_id: Option<String>,
    pub preview_cover_ref: Option<String>,
    pub preview_cover_loaded: Option<Arc<DecodedCover>>,
    pub preview_cover_pending: Option<String>,
    pub preview_cover_failed: Option<String>,
    pub preview_source: PreviewInput,
    pub preview_last_mouse_song: Option<String>,
    pub preview_last_key_song: Option<String>,
    pub cover_protocol: EffectiveCover,
    pub kitty_env: bool,
    pub truecolor: bool,
    pub cover_plans: Vec<KittyPlacement>,
    pub viz_bands: Vec<f32>,
    pub viz_supported: bool,
    pub dragging_progress: bool,
    pub theme: Theme,
    pub theme_cache: HashMap<String, ThemeCache>,
    pub theme_last: Option<ThemeCache>,
    pub pointer: Option<(u16, u16)>,
    pub hover_action: Option<HitAction>,
    pub hover_layer: HoverLayer,
    pub last_tab: usize,

    // overlays / toast
    pub overlay: Option<Overlay>,
    pub toast: Option<Toast>,
    pub hit_regions: Vec<HitRegion>,
    pub last_area: Rect,
    /// Last rendered content list viewport height (used to clamp wheel scrolling).
    pub content_viewport_height: usize,

    // vip
    pub vip_persisted: VipPersisted,
    pub vip_claiming: bool,
    pub mock_logged_in: bool,
    pub mock_vip_records: Vec<VipRecord>,
    pub kugou_session: Option<KugouSession>,
    pub kugou_session_error: Option<String>,
    pub last_vip_check: Instant,

    // lifecycle
    pub quit: bool,
    pub restart_requested: bool,
    /// Set by close actions while the tray icon is enabled; the runtime hides
    /// the main window and keeps playback alive.
    pub hide_requested: bool,
    /// Set by tray/MPRIS Raise/OpenMain; the runtime opens/focuses the main UI.
    pub show_ui_requested: bool,
    pub dirty: bool,
    pub tick_count: u64,
    pub last_persist: Instant,
    pub last_viz_frame: Instant,
    pub startup_notice: Option<String>,
}

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cfg: Config,
        paths: Paths,
        provider: Arc<dyn MusicProvider>,
        store: Arc<SqliteStorage>,
        audio: AudioHandle,
        audio_kind: ResolvedAudio,
        audio_label: String,
        viz_supported: bool,
        msg_tx: Sender<Msg>,
        mut startup_notice: Option<String>,
    ) -> Self {
        let loaded = store.load_state().unwrap_or_default();
        let library = Library::from_loaded(loaded.clone());
        let songs_all = provider.all_songs();
        let mut songs = HashMap::new();
        for s in &songs_all {
            songs.insert(s.id.clone(), s.clone());
        }
        // Persisted online song metadata (search results / cloud sync) survives restarts.
        let persisted_songs = store.load_songs();
        for s in persisted_songs {
            songs.entry(s.id.clone()).or_insert(s);
        }
        let artists = provider.all_artists().into_iter().map(|a| (a.id.clone(), a)).collect();
        let albums = provider.all_albums().into_iter().map(|a| (a.id.clone(), a)).collect();
        let mock_playlists = provider.all_playlists();
        let charts = provider.all_charts();
        let hot_searches = provider.hot_searches().unwrap_or_default();

        let mut player = Player::new(
            loaded.playback.as_ref().map(|p| p.volume).unwrap_or(cfg.playback.volume),
            loaded.playback.as_ref().map(|p| p.muted).unwrap_or(false),
            loaded.playback.as_ref().map(|p| p.mode).unwrap_or(cfg.playback.mode),
            loaded.playback.as_ref().map(|p| p.speed).unwrap_or(cfg.playback.speed),
            loaded.playback.as_ref().map(|p| p.quality).unwrap_or(cfg.playback.quality),
        );
        for s in &songs_all {
            player.register_song(&s.id, s.duration_ms);
        }

        let kitty_env = env_claims_kitty();
        let truecolor = env_claims_truecolor();
        let cover_protocol = effective_protocol(cfg.ui.cover_protocol, kitty_env, truecolor);
        let sidebar_collapsed = cfg.ui.sidebar_collapsed;
        let download_dir = cfg.effective_download_dir();
        let mut downloads = store.load_downloads();
        for t in &mut downloads {
            if matches!(t.status, DownloadStatus::Running | DownloadStatus::Queued) {
                t.status = DownloadStatus::Paused;
                let _ = store.save_download(t);
            }
        }

        // P1/P2 account / sync state (stored as JSON in meta)
        let auth: AuthState = store
            .get_meta("auth_state")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut auth: AuthState = auth;
        if cfg.provider.kind == ProviderKind::Kugou && auth.provider != "kugou" {
            auth = AuthState::default();
        } else if cfg.provider.kind == ProviderKind::Mock && auth.provider == "kugou" {
            auth = AuthState::default();
        }
        let last_sync_at: Option<i64> = store.get_meta("last_sync_at").ok().flatten().and_then(|s| s.parse().ok());
        let last_sync_msg: Option<String> = store.get_meta("last_sync_msg").ok().flatten();

        // VIP state
        let vip_persisted = store.load_vip_persisted();
        let mock_vip_records = store.load_mock_vip_records();
        let mock_logged_in = store.get_meta("mock_logged_in").ok().flatten().as_deref() == Some("1");
        let mut kugou_session_error = None;
        let kugou_session = if cfg.provider.kind == ProviderKind::Kugou {
            let path = paths.kugou_session_file(cfg.provider.kugou_session_file.as_deref());
            match KugouSession::load(&path) {
                Ok(s) => s,
                Err(e) => {
                    kugou_session_error = Some(e);
                    None
                }
            }
        } else {
            None
        };
        let mut cloud_state: CloudSyncState = store
            .get_meta("kugou_cloud_sync")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let current_uid = kugou_session.as_ref().map(|s| s.userid.clone()).unwrap_or_default();
        if !cloud_state.userid.is_empty() && cloud_state.userid != current_uid {
            cloud_state = CloudSyncState::default();
        }
        if cloud_state.userid.is_empty() && !current_uid.is_empty() {
            cloud_state.userid = current_uid;
        }
        let auth_backend: Arc<dyn AuthBackend> = if cfg.provider.kind == ProviderKind::Kugou {
            let sess_arc = Arc::new(std::sync::Mutex::new(kugou_session.clone().unwrap_or_default()));
            let path = paths.kugou_session_file(cfg.provider.kugou_session_file.as_deref());
            Arc::new(KugouAuthBackend::new(sess_arc, path))
        } else {
            Arc::new(MockAuth)
        };

        // Theme persistence: restore the last dynamic cover palette immediately
        // (and reuse cached per-cover palettes) so startup never flashes midnight.
        // Bumping the palette algorithm version invalidates old cached themes
        // (e.g. grayscale covers that previously fell back to a blue seed).
        let palette_version = store
            .get_meta("theme_palette_version")
            .ok()
            .flatten()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let palette_current = palette_version >= crate::theme::THEME_PALETTE_VERSION;
        if !palette_current {
            let _ = store.set_meta("theme_cache", "{}");
            let _ = store.set_meta("theme_last", "{}");
            let _ = store.set_meta("theme_palette_version", &crate::theme::THEME_PALETTE_VERSION.to_string());
        }
        let theme_cache: HashMap<String, ThemeCache> = if palette_current {
            store
                .get_meta("theme_cache")
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        } else {
            HashMap::new()
        };
        let theme_last: Option<ThemeCache> = if palette_current {
            store
                .get_meta("theme_last")
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str(&s).ok())
        } else {
            None
        };
        let initial_theme = match cfg.ui.theme_mode() {
            ThemeMode::Midnight => Theme::midnight(),
            ThemeMode::Cover => theme_last.as_ref().map(Theme::from_cache).unwrap_or_else(Theme::midnight),
            ThemeMode::Terminal16 => Theme::terminal16(),
            ThemeMode::Terminal256 => Theme::terminal256(),
        };

        let mut app = Self {
            cfg,
            paths,
            provider,
            provider_id: String::new(),
            store,
            audio,
            audio_kind,
            audio_label,
            msg_tx,
            songs,
            artists,
            albums,
            mock_playlists,
            local_playlists_from_lib: (),
            charts,
            hot_searches,
            library,
            player,
            downloads,
            download_stop: HashMap::new(),
            download_dir,
            preload_inflight: HashSet::new(),
            auth,
            auth_backend,
            last_sync_at,
            last_sync_msg,
            daily_recs: Vec::new(),
            daily_recs_date: String::new(),
            daily_recs_loading: false,
            daily_recs_req: 0,
            daily_recs_error: None,
            browse_tag: None,
            browse_sort: BrowseSort::Default,
            qr_polling: false,
            last_qr_poll: Instant::now() - Duration::from_secs(5),
            cloud_state,
            cloud_syncing: false,
            cloud_auto_sync_done: false,
            route: Route::Home,
            back: Vec::new(),
            forward: Vec::new(),
            focus: FocusPane::Content,
            sidebar_selected: 0,
            sidebar_collapsed,
            home: ListState::default(),
            rank: ListState::default(),
            recent: ListState::default(),
            favorites: ListState::default(),
            queue_page: ListState::default(),
            settings: ListState::default(),
            account: ListState::default(),
            detail: ListState::default(),
            detail_key: String::new(),
            selection: SelectionState::default(),
            browse: ListState::default(),
            downloads_page: ListState::default(),
            search: SearchState::default(),
            lyric: LyricView::default(),
            lyric_scroll: 0,
            lyric_scroll_anim_initialized: false,
            lyric_scroll_anim_from: 0.0,
            lyric_scroll_anim_to: 0.0,
            lyric_scroll_anim_start: Instant::now(),
            lyric_scroll_anim_ms: 400,
            lyric_scroll_animating: false,
            cover_loaded: None,
            cover_pending: None,
            cover_error: None,
            cover_cache: HashMap::new(),
            preview_song_id: None,
            preview_cover_ref: None,
            preview_cover_loaded: None,
            preview_cover_pending: None,
            preview_cover_failed: None,
            preview_source: PreviewInput::Keyboard,
            preview_last_mouse_song: None,
            preview_last_key_song: None,
            cover_protocol,
            kitty_env,
            truecolor,
            cover_plans: Vec::new(),
            viz_bands: vec![0.0; 24],
            viz_supported,
            dragging_progress: false,
            theme: initial_theme,
            theme_cache,
            theme_last,
            pointer: None,
            hover_action: None,
            hover_layer: HoverLayer::Base,
            last_tab: 0,
            overlay: None,
            toast: None,
            hit_regions: Vec::new(),
            last_area: Rect::new(0, 0, 0, 0),
            content_viewport_height: 0,
            vip_persisted,
            vip_claiming: false,
            mock_logged_in,
            mock_vip_records,
            kugou_session,
            kugou_session_error,
            last_vip_check: Instant::now(),
            quit: false,
            restart_requested: false,
            hide_requested: false,
            show_ui_requested: false,
            dirty: true,
            tick_count: 0,
            last_persist: Instant::now(),
            last_viz_frame: Instant::now(),
            startup_notice: None,
        };
        app.provider_id = app.provider.id().to_string();

        // Visualizer needs a backend with spectrum support (Mock, or mpv + ffmpeg).
        if app.cfg.visualizer.enabled && !app.viz_supported {
            app.cfg.visualizer.enabled = false;
            let _ = app.cfg.save(&app.paths.config_file);
            let note = "当前音频后端不支持频谱分析（需要 Mock 或 mpv + ffmpeg），可视化已关闭";
            startup_notice = Some(match startup_notice {
                Some(prev) => format!("{prev}；{note}"),
                None => note.to_string(),
            });
        }
        app.sync_audio_viz();

        // Restore queue + playback snapshot.
        let snapshot = loaded.playback.clone().unwrap_or_default();
        if !loaded.queue.is_empty() {
            if app.cfg.playback.resume_on_start {
                let effects = app.player.restore(loaded.queue.clone(), &snapshot);
                app.apply_effects(effects);
                if app.player.current.is_some() && snapshot.position_ms > 0 {
                    app.toast(format!("已恢复播放进度：{}", fmt_ms(snapshot.position_ms)), false);
                }
            } else {
                // keep queue only, idle
                let snap = PlaybackSnapshot { current_uid: None, position_ms: 0, ..snapshot.clone() };
                let effects = app.player.restore(loaded.queue.clone(), &snap);
                app.apply_effects(effects);
            }
        }
        if let Some(notice) = startup_notice {
            app.toast(notice, false);
        }
        app.maybe_auto_vip();
        app.load_daily_recs_cache();
        app.refresh_daily_recs();
        app.refresh_sidebar_preview();
        app.dirty = true;
        app
    }

    // -----------------------------------------------------------------------
    // Small helpers
    // -----------------------------------------------------------------------

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toast = Some(Toast {
            text: text.into(),
            error,
            until: Instant::now() + Duration::from_secs(if error { 5 } else { 3 }),
        });
        self.dirty = true;
    }

    pub fn song(&self, id: &str) -> Option<&Song> {
        self.songs.get(id)
    }

    pub fn artist_names(&self, song: &Song) -> String {
        let names: Vec<&str> = song
            .artist_ids
            .iter()
            .filter_map(|id| self.artists.get(id).map(|a| a.name.as_str()))
            .collect();
        if names.is_empty() && !song.display_artists.is_empty() {
            return song.display_artists.join(" / ");
        }
        if names.is_empty() {
            "未知歌手".into()
        } else {
            names.join(" / ")
        }
    }

    pub fn album_name(&self, song: &Song) -> String {
        song.album_id
            .as_deref()
            .and_then(|id| self.albums.get(id))
            .map(|a| a.name.clone())
            .or_else(|| song.display_album.clone())
            .unwrap_or_else(|| "未知专辑".into())
    }

    pub fn all_playlists(&self) -> Vec<Playlist> {
        let mut out: Vec<Playlist> = self.mock_playlists.clone();
        out.extend(self.library.playlists.clone());
        out
    }

    pub fn find_playlist(&self, id: &str) -> Option<&Playlist> {
        self.library
            .find_playlist(id)
            .or_else(|| self.mock_playlists.iter().find(|p| p.id == id))
    }

    pub fn save_config(&mut self) {
        self.cfg.ui.sidebar_collapsed = self.sidebar_collapsed;
        if let Err(e) = self.cfg.save(&self.paths.config_file) {
            tracing::warn!("save config failed: {e}");
        }
    }

    pub fn persist_player(&mut self) {
        if let Err(e) = self.store.save_queue(&self.player.queue) {
            tracing::warn!("persist queue failed: {e}");
        }
        if let Err(e) = self.store.save_playback(&self.player.snapshot()) {
            tracing::warn!("persist playback failed: {e}");
        }
        self.last_persist = Instant::now();
    }

    // -----------------------------------------------------------------------
    // Navigation
    // -----------------------------------------------------------------------

    pub fn navigate(&mut self, route: Route) {
        if self.route == route {
            return;
        }
        let old = std::mem::replace(&mut self.route, route);
        self.back.push(old);
        self.forward.clear();
        self.on_route_changed();
        self.dirty = true;
    }

    pub fn go_back(&mut self) {
        if let Some(prev) = self.back.pop() {
            let old = std::mem::replace(&mut self.route, prev);
            self.forward.push(old);
            self.on_route_changed();
            self.dirty = true;
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(next) = self.forward.pop() {
            let old = std::mem::replace(&mut self.route, next);
            self.back.push(old);
            self.on_route_changed();
            self.dirty = true;
        }
    }

    pub fn toggle_now_playing(&mut self) {
        if self.route == Route::NowPlaying {
            if self.back.is_empty() {
                self.route = Route::Home;
            } else {
                self.go_back();
            }
        } else {
            self.navigate(Route::NowPlaying);
        }
        self.dirty = true;
    }

    fn on_route_changed(&mut self) {
        // Multi-select edit mode belongs to the playlist/favorites page it was
        // entered on; leaving the page clears it.
        self.selection = SelectionState::default();
        if let Some(idx) = primary_tab_index(&self.route) {
            self.last_tab = idx;
        }
        match &self.route {
            Route::Search => {
                // Navigating to the Search page never focuses the input box by
                // default (prevents accidental typing); press / or click the
                // search field to start editing.
                self.search.editing = false;
            }
            Route::Playlist(id) | Route::Album(id) | Route::Artist(id) => {
                let key = format!("{:?}", self.route);
                if self.detail_key != key {
                    self.detail_key = key;
                    self.detail = ListState::default();
                }
                let _ = id;
            }
            Route::Settings => {
                self.settings = ListState::default();
            }
            Route::Account => {
                self.account = ListState::default();
            }
            Route::Home => {
                let rows = self.home_rows();
                clamp_list(&mut self.home, &rows);
            }
            Route::Rank => {
                let rows = self.rank_rows();
                clamp_list(&mut self.rank, &rows);
            }
            Route::Recent => {
                let rows = self.recent_rows();
                clamp_list(&mut self.recent, &rows);
            }
            Route::Favorites => {
                let rows = self.favorites_rows();
                clamp_list(&mut self.favorites, &rows);
            }
            Route::Queue => {
                let rows = self.queue_rows();
                clamp_list(&mut self.queue_page, &rows);
            }
            Route::Downloads => self.downloads_page = ListState::default(),
            Route::Browse => self.browse = ListState::default(),
            Route::NowPlaying => {}
        }
        self.search_editing_guard();
        self.sync_sidebar_to_route();
    }

    // -----------------------------------------------------------------------
    // Tab navigation, navigation-mode toggle, hover helpers
    // -----------------------------------------------------------------------

    /// Highlight the sidebar entry matching the current page (if it is a
    /// primary tab or a sidebar playlist). Called after navigation.
    pub fn sync_sidebar_to_route(&mut self) {
        let entries = self.sidebar_entries();
        let mut ordinal = 0usize;
        for e in &entries {
            if e.header {
                continue;
            }
            let matches = match &e.kind {
                SidebarKind::Nav(r) => *r == self.route,
                SidebarKind::Playlist(id) => self.route == Route::Playlist(id.clone()),
                SidebarKind::Account => self.route == Route::Account,
                SidebarKind::Settings => self.route == Route::Settings,
                _ => false,
            };
            if matches {
                self.sidebar_selected = ordinal;
                return;
            }
            ordinal += 1;
        }
    }

    /// Move to the previous/next top-level page tab (wraps around). Used by the
    /// top-bar `‹ ›` buttons and by horizontal navigation keys outside Search.
    pub fn switch_page_tab(&mut self, delta: i32) {
        if self.overlay.is_some() {
            return;
        }
        let len = PAGE_TABS.len() as i32;
        let base = primary_tab_index(&self.route).unwrap_or(self.last_tab.min(PAGE_TABS.len() - 1)) as i32;
        let next = (base + delta).rem_euclid(len) as usize;
        let route = PAGE_TABS[next].clone();
        let keep_sidebar = self.focus == FocusPane::Sidebar;
        if self.route != route {
            self.navigate(route);
        }
        if keep_sidebar {
            self.focus = FocusPane::Sidebar;
            self.search.editing = false;
            self.sync_sidebar_to_route();
        } else if self.route == Route::Search {
            // Switching page tabs onto Search should not hijack the next arrow /
            // h/l press as text editing; press / or click the field to type.
            self.focus = FocusPane::Content;
            self.search.editing = false;
        }
        self.last_tab = next;
    }

    /// Cycle the search category tabs (综合 → 歌曲 → … → 歌词 → 综合).
    pub fn switch_search_kind(&mut self, delta: i32) {
        let len = SearchKind::ALL.len() as i32;
        let cur = SearchKind::ALL.iter().position(|k| *k == self.search.kind).unwrap_or(0) as i32;
        let next = (cur + delta).rem_euclid(len) as usize;
        let kind = SearchKind::ALL[next];
        if kind == self.search.kind {
            return;
        }
        self.search.kind = kind;
        self.search.sel = 0;
        self.search.scroll = 0;
        self.search.manual_scroll = false;
        if !self.search.input.trim().is_empty() {
            self.execute_search(false);
        }
    }

    /// Unified "switch tab" horizontal action. On the Search page (not typing)
    /// it cycles the category tabs; on other pages it cycles top-level page tabs.
    pub fn switch_tab(&mut self, delta: i32) {
        if self.route == Route::Search && !self.search.editing {
            self.switch_search_kind(delta);
        } else if self.route != Route::NowPlaying {
            self.switch_page_tab(delta);
        }
    }

    pub fn nav_mode(&self) -> NavMode {
        self.cfg.ui.nav_mode
    }

    pub fn set_nav_mode(&mut self, mode: NavMode) {
        if self.cfg.ui.nav_mode == mode {
            return;
        }
        self.cfg.ui.nav_mode = mode;
        self.save_config();
        self.toast(format!("导航模式：{} · {}", mode.label(), mode.hint()), false);
    }

    pub fn cycle_nav_mode(&mut self) {
        let next = self.cfg.ui.nav_mode.next();
        self.set_nav_mode(next);
    }

    /// True when the mouse pointer is inside `rect` on the layer currently being
    /// rendered. Base-layer widgets ignore hover while an overlay is open.
    pub fn pointer_in(&self, rect: Rect) -> bool {
        if !self.cfg.ui.mouse_hover {
            return false;
        }
        let Some((x, y)) = self.pointer else { return false };
        if !mouse_inside(rect, x, y) {
            return false;
        }
        match self.hover_layer {
            HoverLayer::Base => self.overlay.is_none(),
            HoverLayer::Overlay => self.overlay.is_some(),
        }
    }

    pub fn sync_audio_viz(&self) {
        self.audio.send(AudioCmd::ConfigureViz {
            enabled: self.cfg.visualizer.enabled && self.viz_supported,
            fps: self.cfg.visualizer.fps,
        });
    }

    pub fn viz_style_label(&self) -> &'static str {
        match self.cfg.visualizer.style.as_str() {
            "braille" => "Braille 点阵",
            "blocks" => "色块",
            _ => "字符柱状",
        }
    }

    pub fn next_viz_style(&self) -> &'static str {
        match self.cfg.visualizer.style.as_str() {
            "braille" => "blocks",
            "blocks" => "bars",
            _ => "braille",
        }
    }

    pub fn viz_unavailable_reason(&self) -> &'static str {
        match self.audio_kind {
            ResolvedAudio::Mock => "Mock 后端可用",
            ResolvedAudio::Mpv => "mpv 后端需要 ffmpeg 才能分析频谱（未找到或不可用）",
        }
    }

    fn persist_theme_cache(&self) {
        if let Ok(json) = serde_json::to_string(&self.theme_cache) {
            let _ = self.store.set_meta("theme_cache", &json);
        }
    }

    fn persist_theme_last(&mut self) {
        self.theme_last = Some(self.theme.to_cache());
        if let Ok(json) = serde_json::to_string(self.theme_last.as_ref().unwrap()) {
            let _ = self.store.set_meta("theme_last", &json);
        }
    }

    /// Look up (or derive and cache) the dynamic MD3 theme for a cover key.
    fn theme_for_cover(&mut self, key: &str, accent: Rgb) -> Theme {
        if let Some(cached) = self.theme_cache.get(key) {
            return Theme::from_cache(cached);
        }
        let theme = Theme::from_cover(accent);
        self.theme_cache.insert(key.to_string(), theme.to_cache());
        if self.theme_cache.len() > 64 {
            if let Some(oldest) = self.theme_cache.keys().next().cloned() {
                self.theme_cache.remove(&oldest);
            }
        }
        self.persist_theme_cache();
        theme
    }

    fn apply_cover_theme(&mut self, key: &str, accent: Rgb) {
        if self.cfg.ui.theme_mode() != ThemeMode::Cover {
            return;
        }
        let theme = self.theme_for_cover(key, accent);
        self.theme = theme;
        self.persist_theme_last();
    }

    fn restore_last_cover_theme(&mut self) {
        if self.cfg.ui.theme_mode() != ThemeMode::Cover {
            return;
        }
        self.theme = self
            .theme_last
            .as_ref()
            .map(Theme::from_cache)
            .unwrap_or_else(Theme::midnight);
    }

    /// Switch the theme mode (fixed midnight / dynamic MD3 cover / 16-colour
    /// terminal palette / 256-colour terminal palette).
    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.cfg.ui.set_theme_mode(mode);
        match mode {
            ThemeMode::Midnight => self.theme = Theme::midnight(),
            ThemeMode::Terminal16 => self.theme = Theme::terminal16(),
            ThemeMode::Terminal256 => self.theme = Theme::terminal256(),
            ThemeMode::Cover => {
                if let Some(cover) = self.cover_loaded.clone() {
                    let theme = self.theme_for_cover(&cover.key, cover.accent);
                    self.theme = theme;
                    self.persist_theme_last();
                } else {
                    self.restore_last_cover_theme();
                }
            }
        }
        self.save_config();
        self.toast(format!("主题：{}", mode.label()), false);
    }

    /// Legacy helper kept for callers/tests: toggles cover-follow vs midnight.
    pub fn set_follow_cover_theme(&mut self, on: bool) {
        self.set_theme_mode(if on { ThemeMode::Cover } else { ThemeMode::Midnight });
    }

    fn search_editing_guard(&mut self) {
        if self.route != Route::Search {
            self.search.editing = false;
        }
    }

    /// Update app state from a message. Most messages request a redraw; mouse
    /// events decide themselves (Moved only redraws when the hover target changes).
    pub fn update(&mut self, msg: Msg) {
        if !matches!(msg, Msg::Mouse(_)) {
            self.dirty = true;
        }
        let is_spectrum = matches!(&msg, Msg::Audio(AudioEvent::Spectrum(_)));
        match msg {
            Msg::Key(key) => self.on_key(key),
            Msg::Mouse(mouse) => self.on_mouse(mouse),
            Msg::Resize => {}
            Msg::FocusLost => {
                self.pointer = None;
                self.hover_action = None;
            }
            Msg::Tick => self.on_tick(),
            Msg::Audio(ev) => self.on_audio_event(ev),
            Msg::SearchDone { req_id, query, result } => self.on_search_done(req_id, query, result),
            Msg::LyricsDone { song_id, result } => self.on_lyrics_done(song_id, result),
            Msg::CoverDone { key, result } => self.on_cover_done(key, result),
            Msg::StreamResolved { token, song_id, start_ms, result } => self.on_stream_resolved(token, song_id, start_ms, result),
            Msg::Download(ev) => self.on_download_event(ev),
            Msg::QrPolled(res) => self.on_qr_polled(res),
            Msg::VipDone { identity, today, result, mock_records } => self.on_vip_done(identity, today, result, mock_records),
            Msg::CloudSyncDone(res) => self.on_cloud_sync_done(res),
            Msg::CloudOpDone(out) => self.on_cloud_op_done(out),
            Msg::DailyRecsDone { date, request_id, result } => self.on_daily_recs_done(date, request_id, result),
            Msg::Tray(action) => self.on_tray_action(action),
            Msg::Mpris(cmd) => self.on_mpris_command(cmd),
        }
        if !is_spectrum {
            self.refresh_sidebar_preview();
        }
    }

    // -----------------------------------------------------------------------
    // Effects & async tasks
    // -----------------------------------------------------------------------

    pub fn apply_effects(&mut self, effects: Vec<PlayerEffect>) {
        let mut queue: VecDeque<PlayerEffect> = effects.into();
        let mut guard = 0;
        while let Some(effect) = queue.pop_front() {
            guard += 1;
            if guard > 64 {
                tracing::warn!("effect loop guard tripped");
                break;
            }
            match effect {
                PlayerEffect::Load { token, song_id, start_ms } => {
                    if token != self.player.load_token {
                        continue;
                    }
                    let unplayable = self.songs.get(&song_id).and_then(|s| {
                        if s.playable {
                            None
                        } else {
                            Some(s.restricted_reason.clone().unwrap_or_else(|| "暂无版权，无法播放".into()))
                        }
                    });
                    if let Some(reason) = unplayable {
                        let eff = self.player.on_stream_restricted(token, reason);
                        for e in eff {
                            queue.push_back(e);
                        }
                        continue;
                    }
                    // Offline-first: a completed download is played directly from disk.
                    if let Some(path) = self.local_download_for(&song_id) {
                        let duration_hint = self.songs.get(&song_id).map(|s| s.duration_ms);
                        self.audio.send(AudioCmd::Load {
                            source: path,
                            start_ms,
                            duration_hint,
                            volume: self.player.volume,
                            muted: self.player.muted,
                            speed: self.player.speed,
                        });
                        continue;
                    }
                    let provider = self.provider.clone();
                    let tx = self.msg_tx.clone();
                    let quality = self.player.quality;
                    thread::spawn(move || {
                        let result = provider
                            .resolve_stream(&song_id, quality)
                            .map_err(|e| e.to_string());
                        let _ = tx.send(Msg::StreamResolved { token, song_id, start_ms, result });
                    });
                }
                PlayerEffect::Audio(cmd) => {
                    if matches!(cmd, AudioCmd::Stop) {
                        self.viz_bands = vec![0.0; 24];
                    }
                    self.audio.send(cmd);
                }
                PlayerEffect::TrackChanged { song_id } => {
                    let effs = self.on_track_changed(&song_id);
                    for e in effs {
                        queue.push_back(e);
                    }
                }
                PlayerEffect::Persist => self.persist_player(),
                PlayerEffect::Toast(text) => self.toast(text, false),
            }
        }
    }

    fn on_track_changed(&mut self, song_id: &str) -> Vec<PlayerEffect> {
        // recent plays (optimistic + rollback handled by Library, errors only logged)
        if let Err(e) = self.library.record_play(song_id, self.store.as_ref()) {
            tracing::warn!("{e}");
        }
        self.viz_bands = vec![0.0; 24];
        self.begin_lyrics(song_id);
        self.ensure_cover_for(song_id);
        self.preload_next();
        vec![]
    }

    /// Warm the cache for the next queue entry in the background (audio file
    /// materialisation / stream URL resolution). Failures are ignored.
    fn preload_next(&mut self) {
        let len = self.player.queue.len();
        if len < 2 {
            return;
        }
        let Some(cur) = self.player.current else { return };
        let next_idx = (cur + 1) % len;
        let Some(item) = self.player.queue.get(next_idx) else { return };
        let sid = item.song_id.clone();
        if self.preload_inflight.contains(&sid) || !self.player.queue.iter().any(|q| q.song_id == sid) {
            return;
        }
        if self.songs.get(&sid).map(|s| !s.playable).unwrap_or(true) {
            return;
        }
        self.preload_inflight.insert(sid.clone());
        let provider = self.provider.clone();
        let quality = self.player.quality;
        thread::spawn(move || {
            let _ = provider.resolve_stream(&sid, quality);
        });
    }

    fn local_download_for(&self, song_id: &str) -> Option<String> {
        self.downloads
            .iter()
            .find(|d| d.song_id == song_id && d.status == DownloadStatus::Done)
            .and_then(|d| d.file_path.clone())
            .filter(|p| Path::new(p).exists())
    }

    // -----------------------------------------------------------------------
    // Offline downloads (P1)
    // -----------------------------------------------------------------------

    fn quality_key(q: Quality) -> &'static str {
        match q {
            Quality::Standard => "standard",
            Quality::High => "high",
            Quality::Lossless => "lossless",
        }
    }

    pub fn download_target(&mut self) {
        let Some(song_id) = self.favorite_target() else {
            self.toast("没有可下载的歌曲", false);
            return;
        };
        self.start_download(&song_id, self.player.quality);
    }

    pub fn start_download(&mut self, song_id: &str, quality: Quality) {
        let title = self.songs.get(song_id).map(|s| s.title.clone()).unwrap_or_else(|| song_id.to_string());
        if self.downloads.iter().any(|d| d.song_id == song_id && d.quality == quality && matches!(d.status, DownloadStatus::Queued | DownloadStatus::Running)) {
            self.toast(format!("《{title}》已在下载中"), false);
            return;
        }
        if let Some(done) = self.downloads.iter().find(|d| d.song_id == song_id && d.quality == quality && d.status == DownloadStatus::Done) {
            if done.file_path.as_deref().map(|p| Path::new(p).exists()).unwrap_or(false) {
                self.toast(format!("《{title}》已下载到本地，可直接离线播放"), false);
                return;
            }
        }
        let now = now_ts();
        let id = format!("dl_{}_{}", song_id, Self::quality_key(quality));
        let dest = self.download_dir.join(format!("{}_{}.audio", song_id, Self::quality_key(quality)));
        let task = DownloadTask {
            id: id.clone(),
            song_id: song_id.to_string(),
            quality,
            status: DownloadStatus::Queued,
            bytes_done: 0,
            bytes_total: self.songs.get(song_id).map(|s| s.duration_ms).map(|_| 0),
            file_path: Some(dest.to_string_lossy().into_owned()),
            error: None,
            retries: 0,
            created_at: self.downloads.iter().find(|d| d.id == id).map(|d| d.created_at).unwrap_or(now),
            updated_at: now,
        };
        if let Some(existing) = self.downloads.iter_mut().find(|d| d.id == id) {
            existing.status = DownloadStatus::Queued;
            existing.bytes_done = 0;
            existing.bytes_total = None;
            existing.error = None;
            existing.file_path = Some(dest.to_string_lossy().into_owned());
            existing.updated_at = now;
        } else {
            self.downloads.push(task);
        }
        if let Some(t) = self.downloads.iter().find(|d| d.id == id) {
            if let Err(e) = self.store.save_download(t) {
                self.toast(format!("保存下载任务失败：{e}"), true);
                return;
            }
        }
        self.pump_download_queue();
        self.toast(format!("开始下载：{title}（{}）", quality.label()), false);
    }

    /// Start queued download tasks up to `MAX_ACTIVE_DOWNLOADS`. Called after
    /// adding, resuming, cancelling, finishing or deleting tasks so the queue
    /// drains without ever spawning dozens/hundreds of workers at once.
    fn pump_download_queue(&mut self) {
        while self.download_stop.len() < MAX_ACTIVE_DOWNLOADS {
            let next = self
                .downloads
                .iter()
                .find(|d| d.status == DownloadStatus::Queued && !self.download_stop.contains_key(&d.id))
                .map(|d| (d.id.clone(), d.song_id.clone(), d.quality, d.file_path.clone()));
            let Some((id, song_id, quality, file_path)) = next else { break };
            let Some(dest) = file_path.map(PathBuf::from) else {
                if let Some(t) = self.downloads.iter_mut().find(|d| d.id == id) {
                    t.status = DownloadStatus::Failed;
                    t.error = Some("下载任务缺少目标路径".into());
                    t.updated_at = now_ts();
                    let _ = self.store.save_download(t);
                }
                continue;
            };
            self.spawn_download_worker(id, song_id, quality, dest);
        }
    }

    fn spawn_download_worker(&mut self, task_id: String, song_id: String, quality: Quality, dest: PathBuf) {
        let stop = Arc::new(AtomicBool::new(false));
        self.download_stop.insert(task_id.clone(), stop.clone());
        let provider = self.provider.clone();
        let tx = self.msg_tx.clone();
        let cache_dir = self.paths.cache_dir.clone();
        let song = self.songs.get(&song_id).cloned();
        let title = song.as_ref().map(|s| s.title.clone()).unwrap_or_default();
        let artist = song.as_ref().map(|s| self.artist_names(s)).unwrap_or_default();
        let album = song.as_ref().map(|s| self.album_name(s)).unwrap_or_default();
        let cover_ref = song.as_ref().and_then(|s| s.cover.clone());
        let embed_lyrics = self.cfg.download_embed_lyrics;
        let embed_cover = self.cfg.download_embed_cover;
        thread::spawn(move || {
            let source = match provider.resolve_stream(&song_id, quality) {
                Ok(info) => info.source,
                Err(e) => {
                    let _ = tx.send(Msg::Download(DownloadEvent::Failed { task_id, error: e.to_string() }));
                    return;
                }
            };
            let embed_provider = provider.clone();
            let embed_song_id = song_id.clone();
            let tx2 = tx.clone();
            run_download_with_finalize(
                &task_id,
                &source,
                &dest,
                stop,
                move |path| {
                    if !embed_lyrics && !embed_cover {
                        return Ok(());
                    }
                    let lyrics = if embed_lyrics {
                        embed_provider
                            .lyrics(&embed_song_id)
                            .ok()
                            .and_then(|raw| crate::embed::lyrics_lrc_text(&raw))
                    } else {
                        None
                    };
                    let cover = if embed_cover {
                        cover_ref
                            .as_deref()
                            .and_then(|reference| fetch_cover_cached(&embed_provider, &cache_dir, reference).ok())
                            .map(|c| c.png)
                    } else {
                        None
                    };
                    let info = crate::embed::EmbedTags {
                        title: &title,
                        artist: &artist,
                        album: &album,
                        lyrics: lyrics.as_deref(),
                        cover: cover.as_deref(),
                    };
                    crate::embed::embed_tags(path, &info)
                },
                |ev| {
                    let _ = tx2.send(Msg::Download(ev));
                },
            );
        });
    }

    pub fn retry_download(&mut self, task_id: &str) {
        let Some(task) = self.downloads.iter().find(|d| d.id == task_id).cloned() else {
            self.toast("下载任务不存在", true);
            return;
        };
        if matches!(task.status, DownloadStatus::Queued | DownloadStatus::Running) {
            self.toast("正在下载中，请稍候…", false);
            return;
        }
        let Some(dest) = task.file_path.clone().map(PathBuf::from) else {
            self.toast("下载任务缺少目标路径", true);
            return;
        };
        if let Some(t) = self.downloads.iter_mut().find(|d| d.id == task_id) {
            t.status = DownloadStatus::Queued;
            t.error = None;
            t.retries = t.retries.saturating_add(1);
            t.updated_at = now_ts();
        }
        if let Some(t) = self.downloads.iter().find(|d| d.id == task_id) {
            let _ = self.store.save_download(t);
        }
        let _ = dest;
        self.pump_download_queue();
        let title = self.songs.get(&task.song_id).map(|s| s.title.clone()).unwrap_or_else(|| task.song_id.clone());
        self.toast(format!("继续下载：{title}"), false);
    }

    pub fn pause_or_resume_download(&mut self, task_id: &str) {
        let Some(task) = self.downloads.iter().find(|d| d.id == task_id).cloned() else { return };
        match task.status {
            DownloadStatus::Running | DownloadStatus::Queued => self.cancel_download(task_id, "已暂停下载（已保留进度，可恢复）"),
            DownloadStatus::Paused | DownloadStatus::Cancelled | DownloadStatus::Failed => self.retry_download(task_id),
            DownloadStatus::Done => {
                if let Some(dest) = task.file_path.as_deref().map(Path::new) {
                    if let Some(part) = dest.parent().map(|_| part_path(dest)) {
                        let _ = std::fs::remove_file(part);
                    }
                }
                self.toast("已下载完成，按 Enter 播放", false);
            }
        }
    }

    pub fn cancel_download(&mut self, task_id: &str, msg: &str) {
        if let Some(stop) = self.download_stop.remove(task_id) {
            stop.store(true, Ordering::SeqCst);
        }
        if let Some(t) = self.downloads.iter_mut().find(|d| d.id == task_id) {
            if matches!(t.status, DownloadStatus::Queued | DownloadStatus::Running) {
                t.status = DownloadStatus::Cancelled;
                t.error = None;
                t.updated_at = now_ts();
                let _ = self.store.save_download(t);
            }
        }
        self.pump_download_queue();
        self.toast(msg, false);
    }

    /// Resume every paused/cancelled/failed download task (button + `R`).
    pub fn resume_all_downloads(&mut self) {
        let ids: Vec<String> = self
            .downloads
            .iter()
            .filter(|d| matches!(d.status, DownloadStatus::Paused | DownloadStatus::Cancelled | DownloadStatus::Failed))
            .map(|d| d.id.clone())
            .collect();
        if ids.is_empty() {
            self.pump_download_queue();
            self.toast("没有已暂停或失败的下载任务", false);
            return;
        }
        let count = ids.len();
        for id in &ids {
            if let Some(t) = self.downloads.iter_mut().find(|d| &d.id == id) {
                t.status = DownloadStatus::Queued;
                t.error = None;
                t.updated_at = now_ts();
                let _ = self.store.save_download(t);
            }
        }
        self.pump_download_queue();
        self.toast(format!("已继续 {count} 个下载任务"), false);
    }

    /// Pause every queued/running download task while keeping partial files for
    /// later resume (button + `P`). The scheduler is not pumped here so paused
    /// slots are not immediately refilled.
    pub fn pause_all_downloads(&mut self) {
        let ids: Vec<String> = self
            .downloads
            .iter()
            .filter(|d| matches!(d.status, DownloadStatus::Queued | DownloadStatus::Running))
            .map(|d| d.id.clone())
            .collect();
        if ids.is_empty() {
            self.toast("没有正在进行的下载任务", false);
            return;
        }
        let count = ids.len();
        for id in &ids {
            if let Some(stop) = self.download_stop.remove(id) {
                stop.store(true, Ordering::SeqCst);
            }
            if let Some(t) = self.downloads.iter_mut().find(|d| &d.id == id) {
                if matches!(t.status, DownloadStatus::Queued | DownloadStatus::Running) {
                    t.status = DownloadStatus::Cancelled;
                    t.error = None;
                    t.updated_at = now_ts();
                    let _ = self.store.save_download(t);
                }
            }
        }
        self.toast(format!("已暂停 {count} 个下载任务（已保留进度，可按 R 继续）"), false);
    }

    pub fn delete_download(&mut self, task_id: &str) {
        let Some(task) = self.downloads.iter().find(|d| d.id == task_id).cloned() else { return };
        if let Some(stop) = self.download_stop.remove(task_id) {
            stop.store(true, Ordering::SeqCst);
        }
        if let Some(dest) = task.file_path.as_deref() {
            let _ = std::fs::remove_file(dest);
            let _ = std::fs::remove_file(part_path(Path::new(dest)));
        }
        self.downloads.retain(|d| d.id != task_id);
        let _ = self.store.delete_download(task_id);
        self.pump_download_queue();
        self.clamp_current_selection();
        self.toast("已删除下载任务及本地文件", false);
    }

    pub fn play_downloaded(&mut self, task_id: &str) {
        let Some(task) = self.downloads.iter().find(|d| d.id == task_id).cloned() else { return };
        if task.status == DownloadStatus::Done {
            self.play_songs(vec![task.song_id], 0, 0);
        } else {
            self.retry_download(task_id);
        }
    }

    fn on_download_event(&mut self, ev: DownloadEvent) {
        match ev {
            DownloadEvent::Progress { task_id, bytes_done, bytes_total } => {
                if let Some(t) = self.downloads.iter_mut().find(|d| d.id == task_id) {
                    if t.status == DownloadStatus::Cancelled {
                        return;
                    }
                    let old_status = t.status;
                    let old_updated = t.updated_at;
                    t.status = DownloadStatus::Running;
                    t.bytes_done = bytes_done;
                    if bytes_total.is_some() {
                        t.bytes_total = bytes_total;
                    }
                    t.error = None;
                    let now = now_ts();
                    t.updated_at = now;
                    // Persist progress at most ~once per second per task instead
                    // of on every 45ms progress event (mass downloads otherwise
                    // hammer SQLite from the UI thread).
                    if old_status != DownloadStatus::Running || old_updated != now {
                        let _ = self.store.save_download(t);
                    }
                }
            }
            DownloadEvent::Finished { task_id, path, bytes } => {
                self.download_stop.remove(&task_id);
                let mut finished_song: Option<String> = None;
                let mut cancelled = false;
                if let Some(t) = self.downloads.iter_mut().find(|d| d.id == task_id) {
                    if t.status == DownloadStatus::Cancelled {
                        cancelled = true;
                    } else {
                        t.status = DownloadStatus::Done;
                        t.bytes_done = bytes;
                        t.bytes_total = Some(bytes);
                        t.file_path = Some(path);
                        t.error = None;
                        t.updated_at = now_ts();
                        let _ = self.store.save_download(t);
                        finished_song = Some(t.song_id.clone());
                    }
                }
                if let Some(sid) = finished_song {
                    let title = self.songs.get(&sid).map(|s| s.title.clone()).unwrap_or(sid);
                    self.toast(format!("下载完成：{title}（Enter 可离线播放）"), false);
                }
                let _ = cancelled;
                self.pump_download_queue();
            }
            DownloadEvent::Failed { task_id, error } => {
                self.download_stop.remove(&task_id);
                let cancelled = self
                    .downloads
                    .iter()
                    .find(|d| d.id == task_id)
                    .map(|d| d.status == DownloadStatus::Cancelled)
                    .unwrap_or(false);
                if !cancelled {
                    if let Some(t) = self.downloads.iter_mut().find(|d| d.id == task_id) {
                        t.status = DownloadStatus::Failed;
                        t.error = Some(error.clone());
                        t.updated_at = now_ts();
                        let _ = self.store.save_download(t);
                    }
                    self.toast(format!("下载失败：{error}（Enter 重试）"), true);
                }
                self.pump_download_queue();
            }
        }
    }

    fn on_audio_event(&mut self, ev: AudioEvent) {
        if let AudioEvent::Spectrum(bands) = ev {
            if self.cfg.visualizer.enabled {
                self.viz_bands = bands;
            }
            return;
        }
        let effects = self.player.on_audio_event(ev);
        self.apply_effects(effects);
        if matches!(self.player.state, PlayerState::Idle | PlayerState::Error { .. }) {
            self.viz_bands = vec![0.0; 24];
        }
    }

    fn on_stream_resolved(&mut self, token: u64, song_id: String, start_ms: u64, result: Result<StreamInfo, String>) {
        if token != self.player.load_token {
            return;
        }
        match result {
            Ok(info) => {
                let duration_hint = self.songs.get(&song_id).map(|s| s.duration_ms);
                self.audio.send(AudioCmd::Load {
                    source: info.source,
                    start_ms,
                    duration_hint,
                    volume: self.player.volume,
                    muted: self.player.muted,
                    speed: self.player.speed,
                });
            }
            Err(e) => {
                let effects = self.player.on_stream_failed(token, e);
                self.apply_effects(effects);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Lyrics
    // -----------------------------------------------------------------------

    pub fn begin_lyrics(&mut self, song_id: &str) {
        self.lyric = LyricView {
            song_id: Some(song_id.to_string()),
            status: LyricStatus::Loading,
            doc: LyricDoc::default(),
            follow: true,
        };
        self.lyric_scroll = 0;
        self.lyric_scroll_anim_initialized = false;
        self.lyric_scroll_animating = false;
        self.lyric_scroll_anim_from = 0.0;
        self.lyric_scroll_anim_to = 0.0;
        let provider = self.provider.clone();
        let tx = self.msg_tx.clone();
        let sid = song_id.to_string();
        thread::spawn(move || {
            let result = match provider.lyrics(&sid) {
                Ok(raw) => parse_lyrics(&raw).map_err(|e| e.to_string()),
                Err(e) => Err(format!("歌词获取失败：{e}")),
            };
            let _ = tx.send(Msg::LyricsDone { song_id: sid, result });
        });
    }

    fn on_lyrics_done(&mut self, song_id: String, result: Result<LyricDoc, String>) {
        if self.lyric.song_id.as_deref() != Some(song_id.as_str()) {
            return;
        }
        match result {
            Ok(doc) => {
                if doc.instrumental {
                    self.lyric.status = LyricStatus::Instrumental;
                } else if doc.lines.is_empty() {
                    self.lyric.status = LyricStatus::Empty;
                } else {
                    self.lyric.status = LyricStatus::Ready;
                }
                self.lyric.doc = doc;
                self.lyric_scroll = 0;
                self.lyric_scroll_anim_initialized = false;
                self.lyric_scroll_animating = false;
            }
            Err(e) => {
                tracing::warn!("lyrics failed for {song_id}: {e}");
                self.lyric.status = LyricStatus::Error(e);
                self.lyric.doc = LyricDoc::default();
            }
        }
    }

    // -----------------------------------------------------------------------
    // Covers
    // -----------------------------------------------------------------------

    pub fn ensure_cover_for(&mut self, song_id: &str) {
        let Some(reference) = self.songs.get(song_id).and_then(|s| s.cover.clone()) else {
            self.cover_loaded = None;
            self.cover_pending = None;
            self.cover_error = None;
            if self.cfg.ui.theme_mode() == ThemeMode::Cover {
                self.restore_last_cover_theme();
            }
            return;
        };
        if self.cover_pending.as_deref() == Some(reference.as_str()) {
            return;
        }
        if let Some(hit) = self.cover_cache.get(&reference).cloned() {
            let accent = hit.accent;
            self.cover_loaded = Some(hit);
            self.cover_pending = None;
            self.cover_error = None;
            if self.cfg.ui.theme_mode() == ThemeMode::Cover {
                self.apply_cover_theme(&reference, accent);
            }
            return;
        }
        if self.cover_loaded.as_ref().map(|c| c.key == reference).unwrap_or(false) {
            return;
        }
        self.cover_pending = Some(reference.clone());
        self.cover_error = None;
        let provider = self.provider.clone();
        let tx = self.msg_tx.clone();
        let cache_dir = self.paths.cache_dir.clone();
        thread::spawn(move || {
            let key = reference.clone();
            let result = fetch_cover_cached(&provider, &cache_dir, &reference);
            let _ = tx.send(Msg::CoverDone { key, result });
        });
    }

    fn on_cover_done(&mut self, key: String, result: Result<DecodedCover, String>) {
        let current_cover_ref = self
            .player
            .current_song_id()
            .and_then(|id| self.songs.get(id))
            .and_then(|s| s.cover.clone());
        let is_current_wait = self.cover_pending.as_deref() == Some(key.as_str());
        let is_preview = self.preview_cover_pending.as_deref() == Some(key.as_str());
        let is_preview_target = self.preview_cover_ref.as_deref() == Some(key.as_str());
        let matches_current = is_current_wait || current_cover_ref.as_deref() == Some(key.as_str());
        if !is_current_wait && !is_preview && !is_preview_target && !matches_current {
            return;
        }
        if is_current_wait {
            self.cover_pending = None;
        } else if matches_current && self.cover_pending.as_deref() == Some(key.as_str()) {
            self.cover_pending = None;
        }
        if is_preview {
            self.preview_cover_pending = None;
        }
        match result {
            Ok(cover) => {
                let accent = cover.accent;
                let arc = Arc::new(cover);
                self.cover_cache.insert(key.clone(), arc.clone());
                if matches_current {
                    // A request that started as a preview can finish after the
                    // song becomes the playing song; apply it as the current
                    // cover/theme instead of discarding it.
                    self.cover_loaded = Some(arc.clone());
                    self.cover_error = None;
                    if self.cfg.ui.theme_mode() == ThemeMode::Cover {
                        self.apply_cover_theme(&key, accent);
                    }
                }
                // Preview covers only update the sidebar image; they never touch
                // `cover_loaded` or the theme, so hovering/selecting a row does
                // not change colours until the song is actually played.
                if is_preview_target && self.preview_song_id.as_deref() != self.player.current_song_id() {
                    self.preview_cover_loaded = Some(arc);
                }
            }
            Err(e) => {
                if matches_current {
                    tracing::warn!("cover failed: {e}");
                    self.cover_error = Some(e);
                    self.cover_loaded = None;
                    if self.cfg.ui.theme_mode() == ThemeMode::Cover {
                        self.restore_last_cover_theme();
                    }
                } else {
                    tracing::debug!("preview cover failed: {e}");
                    if is_preview_target {
                        self.preview_cover_loaded = None;
                        self.preview_cover_failed = Some(key.clone());
                    }
                }
            }
        }
    }

    fn row_song_id(&self, row: &PageRow) -> Option<String> {
        match &row.kind {
            RowKind::Song(id) => Some(id.clone()),
            RowKind::LyricHit { song_id, .. } => Some(song_id.clone()),
            RowKind::QueueItem(uid) => self
                .player
                .queue
                .iter()
                .find(|q| &q.uid == uid)
                .map(|q| q.song_id.clone()),
            _ => None,
        }
    }

    fn hovered_song_id(&self) -> Option<String> {
        if self.overlay.is_some() {
            return None;
        }
        let (col, row) = self.pointer?;
        let region = self
            .hit_regions
            .iter()
            .rev()
            .find(|r| mouse_inside(r.rect, col, row))?;
        let HitAction::PageRow(sel) = &region.action else {
            return None;
        };
        let rows = self.current_rows();
        let idx = selected_row_index(&rows, *sel)?;
        self.row_song_id(&rows[idx])
    }

    fn keyboard_selected_song_id(&self) -> Option<String> {
        if self.focus != FocusPane::Content || self.route == Route::NowPlaying {
            return None;
        }
        self.song_id_at_selection_cursor()
    }

    /// Which song's cover the sidebar should show right now. The most recent
    /// input source wins: moving the keyboard cursor to B selects B preview even
    /// if the mouse still rests on song A; hovering the mouse onto another song
    /// switches back to that hovered song.
    pub fn sidebar_preview_target_song(&self) -> Option<String> {
        if self.overlay.is_some() {
            return self.player.current_song_id().map(str::to_owned);
        }
        let mouse_song = self.hovered_song_id();
        let key_song = self.keyboard_selected_song_id();
        let current = self.player.current_song_id().map(str::to_owned);
        match self.preview_source {
            PreviewInput::Mouse => mouse_song.or(key_song).or(current),
            PreviewInput::Keyboard => key_song.or(mouse_song).or(current),
        }
    }

    /// Refresh the sidebar cover preview target and fetch its cover
    /// asynchronously (into the cover cache) without touching the active theme.
    pub fn refresh_sidebar_preview(&mut self) {
        // Track which input source picked the current preview target.
        let mouse_song = self.hovered_song_id();
        if mouse_song != self.preview_last_mouse_song {
            let inside_song = mouse_song.is_some();
            self.preview_last_mouse_song = mouse_song.clone();
            if inside_song {
                self.preview_source = PreviewInput::Mouse;
            } else if self.preview_source == PreviewInput::Mouse {
                self.preview_source = PreviewInput::Keyboard;
            }
        }
        let key_song = self.keyboard_selected_song_id();
        if key_song != self.preview_last_key_song {
            let inside_song = key_song.is_some();
            self.preview_last_key_song = key_song.clone();
            if inside_song {
                self.preview_source = PreviewInput::Keyboard;
            } else if self.preview_source == PreviewInput::Keyboard {
                self.preview_source = PreviewInput::Mouse;
            }
        }

        let target = self.sidebar_preview_target_song();
        let current = self.player.current_song_id().map(str::to_owned);
        let target_ref_for = |app: &App, target: &Option<String>| -> Option<String> {
            target
                .as_ref()
                .and_then(|id| app.songs.get(id))
                .and_then(|s| s.cover.clone())
        };
        if target.is_none() || target == current {
            let target_ref = target_ref_for(self, &target);
            self.preview_song_id = target;
            if self.preview_cover_ref != target_ref {
                self.preview_cover_loaded = None;
            }
            self.preview_cover_ref = target_ref;
            self.preview_cover_pending = None;
            self.preview_cover_failed = None;
            return;
        }
        let target_ref = target_ref_for(self, &target);
        let changed = self.preview_song_id != target || self.preview_cover_ref != target_ref;
        self.preview_song_id = target;
        if changed {
            self.preview_cover_ref = target_ref.clone();
            self.preview_cover_loaded = None;
            self.preview_cover_pending = None;
            self.preview_cover_failed = None;
        }
        let Some(reference) = target_ref else {
            self.preview_cover_loaded = None;
            self.preview_cover_pending = None;
            return;
        };
        if let Some(hit) = self.cover_cache.get(&reference).cloned() {
            self.preview_cover_loaded = Some(hit);
            self.preview_cover_pending = None;
            self.preview_cover_failed = None;
            return;
        }
        if let Some(cur) = &self.cover_loaded {
            if cur.key == reference {
                self.preview_cover_loaded = Some(cur.clone());
                self.preview_cover_pending = None;
                return;
            }
        }
        if self.preview_cover_failed.as_deref() == Some(reference.as_str()) {
            return;
        }
        if self.preview_cover_pending.as_deref() == Some(reference.as_str()) {
            return;
        }
        self.preview_cover_pending = Some(reference.clone());
        self.preview_cover_loaded = None;
        let provider = self.provider.clone();
        let tx = self.msg_tx.clone();
        let cache_dir = self.paths.cache_dir.clone();
        thread::spawn(move || {
            let key = reference.clone();
            let result = fetch_cover_cached(&provider, &cache_dir, &reference);
            let _ = tx.send(Msg::CoverDone { key, result });
        });
    }

    // -----------------------------------------------------------------------
    // Daily recommendations (Kugou Concept online endpoint / Mock fallback)
    // -----------------------------------------------------------------------

    fn load_daily_recs_cache(&mut self) {
        let today = crate::vip::today_local();
        self.daily_recs_date = today.clone();
        let raw = match self.store.get_meta("daily_recs") {
            Ok(Some(v)) => v,
            _ => return,
        };
        #[derive(serde::Deserialize)]
        struct Cache {
            #[serde(default)]
            date: String,
            #[serde(default)]
            provider: String,
            #[serde(default)]
            ids: Vec<String>,
        }
        let Ok(cache) = serde_json::from_str::<Cache>(&raw) else { return };
        if cache.date == today && cache.provider == self.provider_id {
            let existing: Vec<String> = cache.ids.into_iter().filter(|id| self.songs.contains_key(id)).collect();
            if !existing.is_empty() {
                self.daily_recs = existing;
                self.daily_recs_date = cache.date;
            }
        }
    }

    fn persist_daily_recs(&self) {
        #[derive(serde::Serialize)]
        struct Cache<'a> {
            date: &'a str,
            provider: &'a str,
            ids: &'a [String],
        }
        let cache = Cache { date: &self.daily_recs_date, provider: &self.provider_id, ids: &self.daily_recs };
        if let Ok(json) = serde_json::to_string(&cache) {
            if let Err(e) = self.store.set_meta("daily_recs", &json) {
                tracing::warn!("persist daily recs failed: {e}");
            }
        }
    }

    /// Fetch the daily recommendation list asynchronously. For the online
    /// provider this calls the Kugou Concept `/everyday_song_recommend` API.
    pub fn refresh_daily_recs(&mut self) {
        self.daily_recs_req = self.daily_recs_req.wrapping_add(1);
        let request_id = self.daily_recs_req;
        self.daily_recs_loading = true;
        self.daily_recs_error = None;
        self.dirty = true;
        let provider = self.provider.clone();
        let tx = self.msg_tx.clone();
        let date = crate::vip::today_local();
        thread::spawn(move || {
            let result = provider.everyday_recommend().map_err(|e| e.to_string());
            let _ = tx.send(Msg::DailyRecsDone { date, request_id, result });
        });
    }

    fn on_daily_recs_done(&mut self, date: String, request_id: u64, result: Result<Vec<Song>, String>) {
        if request_id != self.daily_recs_req {
            return; // stale response (e.g. anonymous fetch finished after login refresh)
        }
        self.daily_recs_loading = false;
        let today = crate::vip::today_local();
        if date != today {
            return;
        }
        match result {
            Ok(songs) => {
                let mut ids: Vec<String> = Vec::new();
                let mut online_batch: Vec<Song> = Vec::new();
                for song in songs {
                    if ids.contains(&song.id) {
                        continue;
                    }
                    ids.push(song.id.clone());
                    self.player.register_song(&song.id, song.duration_ms);
                    if self.cfg.provider.kind == ProviderKind::Kugou {
                        online_batch.push(song.clone());
                    }
                    self.songs.insert(song.id.clone(), song);
                }
                if !ids.is_empty() {
                    self.daily_recs = ids;
                    self.daily_recs_date = date;
                    self.daily_recs_error = None;
                    if !online_batch.is_empty() {
                        if let Err(e) = self.store.save_songs(&online_batch) {
                            tracing::warn!("save daily recommendation songs failed: {e}");
                        }
                    }
                    self.persist_daily_recs();
                } else {
                    if self.daily_recs_date != date {
                        self.daily_recs.clear();
                        self.daily_recs_date = date;
                    }
                    self.daily_recs_error = Some(if self.cfg.provider.kind == ProviderKind::Kugou {
                        "酷狗概念版每日推荐返回空列表".into()
                    } else {
                        "暂无每日推荐".into()
                    });
                }
            }
            Err(e) => {
                if self.daily_recs_date != today {
                    self.daily_recs.clear();
                    self.daily_recs_date = today;
                }
                self.daily_recs_error = Some(e);
            }
        }
        self.dirty = true;
    }

    // -----------------------------------------------------------------------
    // Search
    // -----------------------------------------------------------------------

    pub fn execute_search(&mut self, explicit: bool) {
        let query = self.search.input.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.search.req_id += 1;
        self.search.status = SearchStatus::Loading;
        self.search.error = None;
        self.search.last_requested = query.clone();
        self.search.pending_since = None;
        self.search.explicit_submit = explicit;
        self.search.sel = 0;
        self.search.scroll = 0;
        self.search.manual_scroll = false;
        let req_id = self.search.req_id;
        let kind = self.search.kind;
        let provider = self.provider.clone();
        let tx = self.msg_tx.clone();
        thread::spawn(move || {
            let result = provider
                .search(&SearchRequest { query: query.clone(), kind })
                .map_err(|e| e.to_string());
            let _ = tx.send(Msg::SearchDone { req_id, query, result });
        });
    }

    fn on_search_done(&mut self, req_id: u64, query: String, result: Result<SearchResults, String>) {
        if req_id != self.search.req_id {
            return; // stale response
        }
        match result {
            Ok(res) => {
                let mut online_batch: Vec<Song> = Vec::new();
                for s in res.songs.iter().chain(res.lyrics.iter().map(|h| &h.song)) {
                    self.songs.entry(s.id.clone()).or_insert_with(|| s.clone());
                    if self.cfg.provider.kind == ProviderKind::Kugou {
                        online_batch.push(s.clone());
                    }
                }
                if !online_batch.is_empty() {
                    if let Err(e) = self.store.save_songs(&online_batch) {
                        tracing::warn!("save online songs failed: {e}");
                    }
                }
                for a in &res.artists {
                    self.artists.entry(a.id.clone()).or_insert_with(|| a.clone());
                }
                for a in &res.albums {
                    self.albums.entry(a.id.clone()).or_insert_with(|| a.clone());
                }
                self.search.results = res;
                self.search.status = SearchStatus::Done;
                self.search.error = None;
                self.search.sel = 0;
                self.search.scroll = 0;
                // Only explicit submissions (Enter / clicking a history item) are
                // recorded; debounced typing and category-tab refreshes are not.
                if self.search.explicit_submit {
                    let kind = self.search.kind;
                    if let Err(e) = self.library.add_search_history(&query, kind, self.store.as_ref()) {
                        self.toast(e, true);
                    }
                }
            }
            Err(e) => {
                self.search.status = SearchStatus::Error;
                self.search.error = Some(e);
                // keep old results? clear to give clear error state
                self.search.results = SearchResults::default();
            }
        }
        self.search.explicit_submit = false;
    }

    // -----------------------------------------------------------------------
    // Daily VIP (auto claim, replicated from e-cells)
    // -----------------------------------------------------------------------

    pub fn vip_mode_label(&self) -> &'static str {
        match self.cfg.provider.kind {
            ProviderKind::Mock => "Mock（离线演示）",
            ProviderKind::Kugou => "酷狗真实接口",
        }
    }

    pub fn vip_identity(&self) -> Option<String> {
        match self.cfg.provider.kind {
            ProviderKind::Mock => {
                if self.mock_logged_in || self.auth.user.is_some() {
                    Some("mock-daily-user".into())
                } else {
                    None
                }
            }
            ProviderKind::Kugou => self.kugou_session.as_ref().and_then(|s| {
                if s.is_logged_in() {
                    s.identity().or_else(|| identity_from_parts(&s.userid, &s.session_id, &s.token))
                } else {
                    None
                }
            }),
        }
    }

    pub fn vip_identity_label(&self) -> String {
        match self.cfg.provider.kind {
            ProviderKind::Mock => {
                if let Some(u) = &self.auth.user {
                    format!("{}（{} · 演示登录）", u.nickname, u.login_kind)
                } else if self.mock_logged_in {
                    "演示账号 · 云村旅人".into()
                } else {
                    "未登录（Mock 演示账号）".into()
                }
            }
            ProviderKind::Kugou => {
                if let Some(s) = &self.kugou_session {
                    if s.is_logged_in() {
                        format!("酷狗账号 · userid {}", s.userid)
                    } else {
                        "未登录酷狗账号（会话缺少 token）".into()
                    }
                } else if let Some(e) = &self.kugou_session_error {
                    format!("酷狗会话读取失败：{e}")
                } else {
                    "未登录酷狗账号（缺少会话文件）".into()
                }
            }
        }
    }

    pub fn vip_status_line(&self) -> String {
        if self.vip_claiming {
            "正在查询记录并领取每日 VIP…".into()
        } else {
            status_text(&self.vip_persisted)
        }
    }

    pub fn maybe_auto_vip(&mut self) {
        let today = today_local();
        let identity = self.vip_identity();
        if should_auto_run(&self.vip_persisted, identity.as_deref(), &today) && !self.vip_claiming {
            self.start_vip_claim(false);
        }
    }

    pub fn start_vip_claim(&mut self, manual: bool) {
        if self.vip_claiming {
            if manual {
                self.toast("正在领取中，请稍候…", false);
            }
            return;
        }
        let today = today_local();
        let Some(identity) = self.vip_identity() else {
            if manual {
                let hint = match self.cfg.provider.kind {
                    ProviderKind::Mock => "未登录，无法领取：请先在账号页登录演示账号",
                    ProviderKind::Kugou => "未登录酷狗：请配置 kugou_session.json（userid/token）",
                };
                self.toast(hint, true);
            }
            return;
        };
        self.vip_claiming = true;
        self.dirty = true;
        let tx = self.msg_tx.clone();
        match self.cfg.provider.kind {
            ProviderKind::Mock => {
                let records = self.mock_vip_records.clone();
                self.toast("正在领取每日 VIP（Mock 演示）…", false);
                thread::spawn(move || {
                    let api = MockVipApi::new(records);
                    let result = perform_claim(&api, &identity, &today, Duration::from_secs(1));
                    let records = api.snapshot();
                    let _ = tx.send(Msg::VipDone {
                        identity,
                        today,
                        result,
                        mock_records: Some(records),
                    });
                });
            }
            ProviderKind::Kugou => {
                let Some(session) = self.kugou_session.clone() else {
                    self.vip_claiming = false;
                    self.toast("未登录酷狗：缺少会话", true);
                    return;
                };
                if !session.is_logged_in() {
                    self.vip_claiming = false;
                    self.toast("未登录酷狗：会话缺少 userid/token", true);
                    return;
                }
                self.toast("正在通过酷狗接口领取每日 VIP…", false);
                thread::spawn(move || {
                    let api = KugouVipApi::new(session.clone());
                    let result = perform_claim(&api, &session.userid, &today, Duration::from_secs(1));
                    let _ = tx.send(Msg::VipDone { identity, today, result, mock_records: None });
                });
            }
        }
    }

    fn on_vip_done(&mut self, identity: String, today: String, result: VipClaimResult, mock_records: Option<Vec<VipRecord>>) {
        self.vip_claiming = false;
        if let Some(records) = mock_records {
            self.mock_vip_records = records;
            if let Err(e) = self.store.save_mock_vip_records(&self.mock_vip_records) {
                tracing::warn!("save mock vip records failed: {e}");
            }
        }
        apply_result(&mut self.vip_persisted, &identity, &today, &result, now_ts());
        if let Err(e) = self.store.save_vip_persisted(&self.vip_persisted) {
            tracing::warn!("save vip state failed: {e}");
        }
        let error = matches!(result.status, VipStatus::Failed);
        let prefix = match result.status {
            VipStatus::Success => "每日 VIP：",
            VipStatus::AlreadyClaimed => "每日 VIP：",
            VipStatus::Failed => "每日 VIP 领取失败：",
            VipStatus::None => "",
        };
        let text = if error {
            result.message.clone()
        } else {
            format!("{prefix}{}", result.message)
        };
        self.toast(text, error);
    }

    pub fn toggle_vip_auto(&mut self) {
        self.vip_persisted.auto_enabled = !self.vip_persisted.auto_enabled;
        if let Err(e) = self.store.save_vip_persisted(&self.vip_persisted) {
            self.vip_persisted.auto_enabled = !self.vip_persisted.auto_enabled;
            self.toast(format!("保存自动领取开关失败：{e}"), true);
            return;
        }
        let on = self.vip_persisted.auto_enabled;
        self.toast(format!("每日 VIP 自动领取：{}", if on { "开" } else { "关" }), false);
        if on {
            self.maybe_auto_vip();
        }
    }

    pub fn toggle_mock_login(&mut self) {
        if self.mock_logged_in || self.auth.user.is_some() {
            self.logout_auth();
            return;
        }
        if self.cfg.provider.kind != ProviderKind::Mock {
            self.toast("当前为酷狗真实模式：请配置 kugou_session.json 或环境变量 KUGOU_USERID/KUGOU_TOKEN", false);
            return;
        }
        let session = AuthSession {
            user: User {
                id: "mock_daily_user".into(),
                nickname: "云村旅人".into(),
                avatar: None,
                login_kind: "mock_demo".into(),
                is_guest: false,
                vip: VipInfo { is_vip: true, label: "概念版 VIP（演示）".into(), expires_at: None, daily_claimed_today: false },
            },
            token: "mock-token-demo".into(),
            kugou: None,
        };
        self.apply_auth_session(session, "已登录演示账号：启动/登录时自动领取每日 VIP");
    }

    // -----------------------------------------------------------------------
    // Account / login / social / sync (P1/P2)
    // -----------------------------------------------------------------------

    fn persist_auth(&mut self) {
        match serde_json::to_string(&self.auth) {
            Ok(json) => {
                if let Err(e) = self.store.set_meta("auth_state", &json) {
                    tracing::warn!("save auth_state failed: {e}");
                }
            }
            Err(e) => tracing::warn!("encode auth_state failed: {e}"),
        }
        let _ = self.store.set_meta("mock_logged_in", if self.mock_logged_in { "1" } else { "0" });
    }

    pub fn apply_auth_session(&mut self, session: AuthSession, toast_msg: &str) {
        let real_kugou = session.kugou.is_some();
        if let Some(k) = &session.kugou {
            self.kugou_session = Some(k.clone());
            self.kugou_session_error = None;
            self.provider.set_kugou_session(k);
        }
        self.auth = AuthState {
            user: Some(session.user),
            token: session.token,
            provider: if real_kugou { "kugou".into() } else { "mock".into() },
        };
        if real_kugou {
            self.mock_logged_in = false;
            let uid = self.kugou_session.as_ref().map(|s| s.userid.clone()).unwrap_or_default();
            if !self.cloud_state.userid.is_empty() && self.cloud_state.userid != uid {
                self.cloud_state = CloudSyncState::default();
                self.cloud_state.userid = uid;
                let _ = self.store.set_meta("kugou_cloud_sync", &serde_json::to_string(&self.cloud_state).unwrap_or_default());
            } else {
                self.cloud_state.userid = uid;
            }
            self.cloud_auto_sync_done = false;
        } else if self.cfg.provider.kind == ProviderKind::Mock {
            self.mock_logged_in = true;
        }
        self.persist_auth();
        self.overlay = None;
        self.qr_polling = false;
        self.toast(toast_msg.to_string(), false);
        self.maybe_auto_vip();
        self.refresh_daily_recs();
    }

    pub fn logout_auth(&mut self) {
        let real = self.auth.user.as_ref().map(|u| u.login_kind.starts_with("kugou_qr")).unwrap_or(false)
            || self.auth.provider == "kugou";
        if real {
            self.kugou_session = None;
            self.provider.set_kugou_session(&KugouSession::default());
            let path = self.paths.kugou_session_file(self.cfg.provider.kugou_session_file.as_deref());
            let _ = std::fs::remove_file(&path);
            self.cloud_state = CloudSyncState::default();
            self.cloud_auto_sync_done = true;
            let _ = self.store.set_meta("kugou_cloud_sync", "");
        }
        self.auth = AuthState::default();
        self.mock_logged_in = false;
        self.qr_polling = false;
        self.persist_auth();
        self.overlay = None;
        self.toast(if real { "已退出酷狗登录并清除本地会话文件（收藏/歌单/下载不受影响）" } else { "已退出登录（本地收藏、歌单与下载不受影响）" }, false);
        self.refresh_daily_recs();
    }

    pub fn open_login_overlay(&mut self) {
        let stage = if self.auth.user.is_some() { LoginStage::Profile } else { LoginStage::Menu };
        self.overlay = Some(Overlay::Login(LoginState::menu(stage)));
    }

    /// Called from the login overlay menu (0 QR, 1 SMS, 2 e-mail, 3 profile).
    pub fn login_menu_select(&mut self, index: usize) {
        let kind_label = "演示登录";
        match index {
            0 => match self.auth_backend.begin_qr(QrKind::Kugou) {
                Ok(ticket) => {
                    let real = self.auth_backend.id() == "kugou";
                    let rows = if ticket.matrix.is_none() { crate::auth::pseudo_qr_rows(&ticket.url, 13) } else { vec![] };
                    if let Some(Overlay::Login(st)) = &mut self.overlay {
                        st.stage = LoginStage::Qr;
                        st.qr_rows = rows;
                        st.qr_url = ticket.url.clone();
                        st.qr_ticket = ticket.ticket;
                        st.qr_matrix = ticket.matrix.clone();
                        st.qr_kind = QrKind::Kugou;
                        st.error = None;
                        st.info = Some(if real {
                            "打开酷狗 App 扫描上方二维码并确认；每 2 秒自动检查，Enter 立即检查，R 刷新".to_string()
                        } else {
                            format!("使用酷狗/微信扫码（{kind_label}）：Enter 模拟已完成扫码并确认")
                        });
                    }
                    self.last_qr_poll = Instant::now();
                }
                Err(e) => {
                    if let Some(Overlay::Login(st)) = &mut self.overlay {
                        st.error = Some(e);
                    }
                }
            },
            1 => {
                if self.auth_backend.id() == "kugou" {
                    if let Some(Overlay::Login(st)) = &mut self.overlay {
                        st.error = Some("真实酷狗短信登录暂未启用（协议需要 AES/RSA 设备加密），请选择第一项扫码登录".into());
                    }
                } else if let Some(Overlay::Login(st)) = &mut self.overlay {
                    *st = LoginState::menu(LoginStage::Sms);
                    st.info = Some("输入手机号 → Tab 到「发送验证码」→ 输入演示验证码 123456 → 登录".into());
                }
            }
            2 => {
                if self.auth_backend.id() == "kugou" {
                    if let Some(Overlay::Login(st)) = &mut self.overlay {
                        st.error = Some("真实酷狗邮箱登录暂未启用，请选择第一项酷狗 App 扫码登录".into());
                    }
                } else if let Some(Overlay::Login(st)) = &mut self.overlay {
                    *st = LoginState::menu(LoginStage::Email);
                    st.info = Some("输入邮箱与密码（至少 4 位）→ Tab 到「登录」".into());
                }
            }
            _ => {
                if self.auth.user.is_some() {
                    if let Some(Overlay::Login(st)) = &mut self.overlay {
                        *st = LoginState::menu(LoginStage::Profile);
                    }
                } else if let Some(Overlay::Login(st)) = &mut self.overlay {
                    st.error = Some("尚未登录，请先选择扫码 / 手机号 / 邮箱登录".into());
                }
            }
        }
    }

    fn spawn_qr_poll(&mut self, announce: bool) {
        let Some(Overlay::Login(st)) = self.overlay.clone() else { return };
        if st.stage != LoginStage::Qr || st.qr_ticket.is_empty() {
            return;
        }
        if self.qr_polling {
            return;
        }
        self.qr_polling = true;
        self.last_qr_poll = Instant::now();
        if announce {
            if let Some(Overlay::Login(s)) = &mut self.overlay {
                s.info = Some("正在检查扫码状态…".into());
            }
        }
        let backend = self.auth_backend.clone();
        let tx = self.msg_tx.clone();
        let ticket = crate::auth::QrTicket { ticket: st.qr_ticket.clone(), url: st.qr_url.clone(), matrix: None };
        thread::spawn(move || {
            let res = backend.poll_qr(&ticket);
            let _ = tx.send(Msg::QrPolled(res));
        });
    }

    fn on_qr_polled(&mut self, res: Result<QrPoll, String>) {
        self.qr_polling = false;
        // Ignore late results if the user closed the QR modal meanwhile.
        let qr_open = matches!(&self.overlay, Some(Overlay::Login(s)) if s.stage == LoginStage::Qr);
        if !qr_open {
            return;
        }
        match res {
            Ok(QrPoll::Confirmed(session)) => {
                let real = session.kugou.is_some();
                let name = session.user.nickname.clone();
                let msg = if real { format!("酷狗扫码登录成功：{name}") } else { format!("扫码登录成功：{name}（演示）") };
                self.apply_auth_session(session, &msg);
            }
            Ok(QrPoll::Scanned) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    if s.stage == LoginStage::Qr {
                        s.info = Some("已扫码，请在手机上确认登录…".into());
                        s.error = None;
                    }
                }
            }
            Ok(QrPoll::Waiting) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    if s.stage == LoginStage::Qr {
                        s.info = Some("等待扫码… 打开酷狗 App 扫一扫（Enter 立即检查，R 刷新二维码）".into());
                    }
                }
            }
            Ok(QrPoll::Expired) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    if s.stage == LoginStage::Qr {
                        s.qr_ticket.clear();
                        s.info = Some("二维码已过期，按 R 重新生成".into());
                        s.error = Some("二维码已过期，按 R 重新生成".into());
                    }
                }
            }
            Err(e) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    if s.stage == LoginStage::Qr {
                        s.error = Some(format!("查询扫码状态失败：{e}（将自动重试）"));
                    }
                }
            }
        }
    }

    pub fn login_qr_confirm(&mut self) {
        if self.auth_backend.id() == "kugou" {
            self.spawn_qr_poll(true);
            return;
        }
        let Some(Overlay::Login(st)) = self.overlay.clone() else { return };
        let ticket = crate::auth::QrTicket { ticket: st.qr_ticket.clone(), url: st.qr_url.clone(), matrix: st.qr_matrix.clone() };
        match self.auth_backend.poll_qr(&ticket) {
            Ok(QrPoll::Confirmed(session)) => {
                let name = session.user.nickname.clone();
                self.apply_auth_session(session, &format!("扫码登录成功：{name}（演示）"));
            }
            Ok(QrPoll::Waiting) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    s.info = Some("等待扫码…".into());
                }
            }
            Ok(QrPoll::Scanned) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    s.info = Some("已扫码，请在手机上确认".into());
                }
            }
            Ok(QrPoll::Expired) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    s.error = Some("二维码已过期，按 R 重新生成".into());
                }
            }
            Err(e) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    s.error = Some(e);
                }
            }
        }
    }

    pub fn login_send_sms(&mut self) {
        let Some(Overlay::Login(st)) = self.overlay.clone() else { return };
        match self.auth_backend.send_sms(&st.phone) {
            Ok(msg) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    s.info = Some(msg);
                    s.error = None;
                }
            }
            Err(e) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    s.error = Some(e);
                    s.info = None;
                }
            }
        }
    }

    pub fn login_submit_sms(&mut self) {
        let Some(Overlay::Login(st)) = self.overlay.clone() else { return };
        match self.auth_backend.login_sms(&st.phone, &st.code) {
            Ok(session) => {
                let name = session.user.nickname.clone();
                self.apply_auth_session(session, &format!("登录成功：{name}（演示）"));
            }
            Err(e) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    s.error = Some(e);
                }
            }
        }
    }

    pub fn login_submit_email(&mut self) {
        let Some(Overlay::Login(st)) = self.overlay.clone() else { return };
        match self.auth_backend.login_email(&st.email, &st.password) {
            Ok(session) => {
                let name = session.user.nickname.clone();
                self.apply_auth_session(session, &format!("登录成功：{name}（演示）"));
            }
            Err(e) => {
                if let Some(Overlay::Login(s)) = &mut self.overlay {
                    s.error = Some(e);
                }
            }
        }
    }

    /// Close the main window. With the tray icon enabled this hides the window
    /// and keeps playback running; otherwise it quits normally. Explicit Quit
    /// actions (tray menu / MPRIS Quit) still set `quit` directly.
    pub fn request_close(&mut self) {
        self.persist_player();
        self.save_config();
        if self.cfg.tray_enabled {
            self.hide_requested = true;
        } else {
            self.quit = true;
        }
    }

    /// Build the MPRIS/tray snapshot from the current player + catalogue.
    pub fn mpris_snapshot(&self) -> MprisSnapshot {
        let current_id = self.player.current_song_id();
        let song = current_id.and_then(|id| self.songs.get(id));
        let has_track = current_id.is_some();
        let playback_status = match &self.player.state {
            PlayerState::Playing => "Playing",
            PlayerState::Paused => "Paused",
            PlayerState::Loading { .. } | PlayerState::Buffering => {
                if self.player.is_playing_intent() {
                    "Playing"
                } else {
                    "Paused"
                }
            }
            PlayerState::Idle | PlayerState::Error { .. } => "Stopped",
        };
        let loop_status = match self.player.mode {
            PlayMode::RepeatOne => "Track",
            PlayMode::RepeatAll | PlayMode::Shuffle => "Playlist",
            PlayMode::Sequential => "None",
        };
        let title = song.map(|s| s.title.clone()).unwrap_or_default();
        let artists = song
            .map(|s| {
                let mut names: Vec<String> = s
                    .artist_ids
                    .iter()
                    .filter_map(|id| self.artists.get(id).map(|a| a.name.clone()))
                    .collect();
                if names.is_empty() && !s.display_artists.is_empty() {
                    names = s.display_artists.clone();
                }
                names
            })
            .unwrap_or_default();
        let album = song.map(|s| self.album_name(s)).unwrap_or_default();
        let art_url = song
            .and_then(|s| s.cover.as_deref())
            .filter(|reference| !reference.is_empty())
            .and_then(|reference| {
                // cover_cache_path() appends the "covers" subdirectory itself,
                // so pass the cache root (same base used by fetch_cover_cached).
                let path = crate::cover::cover_cache_path(&self.paths.cache_dir, reference);
                if path.is_file() {
                    Some(path_to_file_uri(&path))
                } else {
                    None
                }
            });
        let duration_ms = if self.player.duration_ms > 0 {
            self.player.duration_ms
        } else {
            song.map(|s| s.duration_ms).unwrap_or(0)
        };
        let position_ms = if duration_ms > 0 {
            self.player.position_ms.min(duration_ms)
        } else {
            self.player.position_ms
        };
        let has_queue = !self.player.queue.is_empty();
        MprisSnapshot {
            track_id: self.mpris_track_id(),
            has_track,
            title,
            artists,
            album,
            art_url,
            duration_ms,
            position_ms,
            volume: self.player.volume as f64 / 100.0,
            playback_status: playback_status.into(),
            loop_status: loop_status.into(),
            shuffle: self.player.mode == PlayMode::Shuffle,
            rate: self.player.speed as f64,
            can_go_next: has_queue,
            can_go_previous: has_queue,
            can_seek: has_track,
            playing: self.player.is_playing_intent(),
        }
    }

    fn on_tray_action(&mut self, action: TrayAction) {
        match action {
            TrayAction::TogglePlay => {
                let effects = self.player.toggle();
                self.apply_effects(effects);
            }
            TrayAction::Next => {
                let effects = self.player.next(true);
                self.apply_effects(effects);
            }
            TrayAction::Prev => {
                let effects = self.player.prev();
                self.apply_effects(effects);
            }
            TrayAction::Settings => {
                self.overlay = None;
                self.search.editing = false;
                self.navigate(Route::Settings);
                self.focus = FocusPane::Content;
                self.show_ui_requested = true;
            }
            TrayAction::OpenMain => {
                self.overlay = None;
                self.search.editing = false;
                self.navigate(Route::Home);
                self.focus = FocusPane::Content;
                self.show_ui_requested = true;
            }
            TrayAction::Quit => {
                self.persist_player();
                self.save_config();
                self.quit = true;
            }
        }
    }

    fn on_mpris_command(&mut self, cmd: MprisCommand) {
        match cmd {
            MprisCommand::Next => {
                let effects = self.player.next(true);
                self.apply_effects(effects);
            }
            MprisCommand::Previous => {
                let effects = self.player.prev();
                self.apply_effects(effects);
            }
            MprisCommand::Pause => {
                let effects = self.player.pause();
                self.apply_effects(effects);
            }
            MprisCommand::PlayPause => {
                let effects = self.player.toggle();
                self.apply_effects(effects);
            }
            MprisCommand::Play => {
                let effects = self.player.play();
                self.apply_effects(effects);
            }
            MprisCommand::Stop => {
                let effects = self.player.stop();
                self.apply_effects(effects);
            }
            MprisCommand::Seek(offset_us) => {
                let effects = self.player.seek_relative(offset_us / 1000);
                self.apply_effects(effects);
            }
            MprisCommand::SetPosition(track_id, pos_us) => {
                let current_track = self.mpris_track_id();
                if track_id == current_track {
                    let effects = self.player.seek((pos_us.max(0) as u64) / 1000);
                    self.apply_effects(effects);
                }
            }
            MprisCommand::SetVolume(volume) => {
                let target = (volume.clamp(0.0, 1.0) * 100.0).round() as i32;
                let effects = self.player.set_volume(target);
                self.apply_effects(effects);
                if target > 0 && self.player.muted {
                    let unmute = self.player.toggle_mute();
                    self.apply_effects(unmute);
                }
                self.cfg.playback.volume = self.player.volume;
                self.save_config();
            }
            MprisCommand::SetRate(rate) => {
                let effects = self.player.set_speed(rate as f32);
                self.apply_effects(effects);
                self.cfg.playback.speed = self.player.speed;
                self.save_config();
            }
            MprisCommand::SetLoopStatus(status) => {
                let mode = match status.as_str() {
                    "Track" => PlayMode::RepeatOne,
                    "Playlist" => PlayMode::RepeatAll,
                    _ => PlayMode::Sequential,
                };
                let effects = self.player.set_mode(mode);
                self.apply_effects(effects);
                self.cfg.playback.mode = self.player.mode;
                self.save_config();
            }
            MprisCommand::SetShuffle(on) => {
                let mode = if on {
                    PlayMode::Shuffle
                } else if self.player.mode == PlayMode::Shuffle {
                    PlayMode::RepeatAll
                } else {
                    self.player.mode
                };
                if mode != self.player.mode {
                    let effects = self.player.set_mode(mode);
                    self.apply_effects(effects);
                    self.cfg.playback.mode = self.player.mode;
                    self.save_config();
                }
            }
            MprisCommand::Raise => self.show_ui_requested = true,
            MprisCommand::Quit => {
                self.persist_player();
                self.save_config();
                self.quit = true;
            }
        }
    }

    /// Stable MPRIS track id path for `mpris:trackid`.
    pub fn mpris_track_id(&self) -> String {
        let Some(id) = self.player.current_song_id() else {
            return MPRIS_NO_TRACK.into();
        };
        let mut safe: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
        if safe.is_empty() {
            safe = "unknown".into();
        }
        format!("/org/kgm/track/{safe}")
    }

    /// Resolve custom HTTP sync endpoint/token from TUI config first, falling
    /// back to the historical KGM_SYNC_URL / KGM_SYNC_TOKEN environment vars.
    pub fn configured_sync_url(&self) -> String {
        let c = self.cfg.sync.url.trim();
        if !c.is_empty() {
            return c.to_string();
        }
        std::env::var("KGM_SYNC_URL").unwrap_or_default().trim().to_string()
    }

    pub fn configured_sync_token(&self) -> String {
        let c = self.cfg.sync.token.trim();
        if !c.is_empty() {
            return c.to_string();
        }
        std::env::var("KGM_SYNC_TOKEN").unwrap_or_default().trim().to_string()
    }

    /// Open the generic text input overlay for a configuration key.
    pub fn open_setting_input(&mut self, key: &str, title: &str, hint: &str, value: &str, secret: bool) {
        self.overlay = Some(Overlay::SettingInput(SettingInputState {
            key: key.to_string(),
            title: title.to_string(),
            hint: hint.to_string(),
            value: value.to_string(),
            cursor: value.chars().count(),
            secret,
        }));
    }

    /// Build the choice popup spec for enumerated settings (labels + current).
    fn setting_choice_spec(&self, key: &str) -> Option<SettingChoiceState> {
        let (title, hint, labels, current): (&str, &str, Vec<String>, usize) = match key {
            "theme" => {
                let choices = ThemeMode::ALL;
                let cur = choices.iter().position(|m| *m == self.cfg.ui.theme_mode()).unwrap_or(0);
                (
                    "主题模式",
                    "midnight 固定 / 跟随封面（整体 MD3 动态取色，结果会缓存）/ 16 色终端调色盘 / 256 色终端调色盘",
                    choices.iter().map(|m| m.label().to_string()).collect(),
                    cur,
                )
            }
            "cover_protocol" => {
                let choices = [
                    CoverProtocol::Auto,
                    CoverProtocol::Kitty,
                    CoverProtocol::Halfblock,
                    CoverProtocol::Tile,
                    CoverProtocol::Ascii,
                    CoverProtocol::Off,
                ];
                let cur = choices.iter().position(|c| *c == self.cfg.ui.cover_protocol).unwrap_or(0);
                (
                    "封面协议",
                    "自动：检测到 Kitty 时用 Kitty 像素图，否则 Unicode 半块真实图像",
                    choices.iter().map(|c| c.label().to_string()).collect(),
                    cur,
                )
            }
            "nav_mode" => {
                let choices = [NavMode::Hjkl, NavMode::Arrows];
                let cur = choices.iter().position(|c| *c == self.cfg.ui.nav_mode).unwrap_or(0);
                ("导航键模式", "选择列表/滚动的导航键方案（F2 仍可快速切换）", choices.iter().map(|c| c.label().to_string()).collect(), cur)
            }
            "play_mode" => {
                let choices = [PlayMode::Sequential, PlayMode::RepeatOne, PlayMode::RepeatAll, PlayMode::Shuffle];
                let cur = choices.iter().position(|c| *c == self.player.mode).unwrap_or(2);
                ("播放模式", "顺序 / 单曲循环 / 列表循环 / 随机播放", choices.iter().map(|c| c.label().to_string()).collect(), cur)
            }
            "quality" => {
                let choices = [Quality::Standard, Quality::High, Quality::Lossless];
                let cur = choices.iter().position(|c| *c == self.player.quality).unwrap_or(1);
                ("音质", "切换后立即从当前进度重新解析并加载当前歌曲", choices.iter().map(|c| c.label().to_string()).collect(), cur)
            }
            "speed" => {
                let choices = [0.75f32, 1.0, 1.25, 1.5, 2.0];
                let cur = choices.iter().position(|s| (self.player.speed - s).abs() < 0.02).unwrap_or(1);
                ("倍速播放", "Mock 与 mpv 后端均支持", choices.iter().map(|s| format!("{s:.2}x")).collect(), cur)
            }
            "viz_style" => {
                let choices = ["bars", "braille", "blocks"];
                let cur = choices.iter().position(|s| *s == self.cfg.visualizer.style.as_str()).unwrap_or(0);
                ("可视化样式", "字符柱状 / Braille 点阵 / 彩色色块", choices.iter().map(|s| (*s).to_string()).collect(), cur)
            }
            "viz_fps" => {
                let choices = [10u8, 15, 20, 30];
                let cur = choices.iter().position(|f| *f == self.cfg.visualizer.fps).unwrap_or(1);
                ("可视化帧率上限", "实际取帧由音频线程节流", choices.iter().map(|f| format!("{f} fps")).collect(), cur)
            }
            "provider_kind" => {
                let choices = [ProviderKind::Mock, ProviderKind::Kugou];
                let cur = choices.iter().position(|c| *c == self.cfg.provider.kind).unwrap_or(1);
                ("曲库 / 账号模式", "切换后应用会自动重启并重新加载曲库/账号", choices.iter().map(|c| c.label().to_string()).collect(), cur)
            }
            "audio_backend" => {
                let choices = [AudioBackendKind::Auto, AudioBackendKind::Mpv, AudioBackendKind::Mock];
                let cur = choices.iter().position(|c| *c == self.cfg.audio.backend).unwrap_or(0);
                ("音频后端", "切换后应用会自动重启并重新初始化音频后端", choices.iter().map(|c| c.label().to_string()).collect(), cur)
            }
            "nowplaying_split" => {
                let choices = NowPlayingSplit::ALL;
                let cur = choices.iter().position(|c| *c == self.cfg.ui.nowplaying_split).unwrap_or(0);
                (
                    "播放页分栏比例",
                    "封面与歌词两栏随窗口宽度动态缩放；固定宽度为旧版 28–46 列",
                    choices.iter().map(|c| c.label().to_string()).collect(),
                    cur,
                )
            }
            _ => return None,
        };
        Some(SettingChoiceState {
            key: key.to_string(),
            title: title.to_string(),
            hint: hint.to_string(),
            labels,
            selected: current,
            current,
        })
    }

    pub fn open_setting_choice(&mut self, key: &str) {
        if let Some(spec) = self.setting_choice_spec(key) {
            self.overlay = Some(Overlay::SettingChoice(spec));
        } else {
            self.activate_setting(key);
        }
    }

    /// Apply a selected option of a setting choice popup.
    pub fn apply_setting_choice(&mut self, key: &str, index: usize) {
        self.overlay = None;
        match key {
            "theme" => {
                let mode = ThemeMode::from_index(index);
                self.set_theme_mode(mode);
            }
            "cover_protocol" => {
                let choices = [
                    CoverProtocol::Auto,
                    CoverProtocol::Kitty,
                    CoverProtocol::Halfblock,
                    CoverProtocol::Tile,
                    CoverProtocol::Ascii,
                    CoverProtocol::Off,
                ];
                let choice = choices.get(index).copied().unwrap_or(CoverProtocol::Auto);
                self.cfg.ui.cover_protocol = choice;
                self.cover_protocol = effective_protocol(choice, self.kitty_env, self.truecolor);
                self.save_config();
                self.toast(format!("封面协议：{}（生效：{}）", choice.label(), self.cover_protocol.label()), false);
            }
            "nav_mode" => {
                let mode = if index == 1 { NavMode::Arrows } else { NavMode::Hjkl };
                self.set_nav_mode(mode);
            }
            "play_mode" => {
                let choices = [PlayMode::Sequential, PlayMode::RepeatOne, PlayMode::RepeatAll, PlayMode::Shuffle];
                let mode = choices.get(index).copied().unwrap_or(PlayMode::RepeatAll);
                let effects = self.player.set_mode(mode);
                self.apply_effects(effects);
                self.cfg.playback.mode = self.player.mode;
                self.save_config();
            }
            "quality" => {
                let choices = [Quality::Standard, Quality::High, Quality::Lossless];
                let q = choices.get(index).copied().unwrap_or(Quality::High);
                let was_playing = matches!(self.player.state, PlayerState::Playing | PlayerState::Buffering);
                let had_track = self.player.current.is_some()
                    && matches!(self.player.state, PlayerState::Playing | PlayerState::Paused | PlayerState::Buffering);
                let pos = self.player.position_ms;
                let effects = self.player.set_quality(q);
                self.apply_effects(effects);
                self.cfg.playback.quality = self.player.quality;
                self.save_config();
                if had_track {
                    let eff = self.player.reload_current(pos, was_playing);
                    self.apply_effects(eff);
                    let label = self.player.quality.label();
                    self.toast(format!("音质切换为 {label}：正在从 {} 重新加载当前歌曲", fmt_ms(pos)), false);
                }
            }
            "speed" => {
                let choices = [0.75f32, 1.0, 1.25, 1.5, 2.0];
                let speed = choices.get(index).copied().unwrap_or(1.0);
                let effects = self.player.set_speed(speed);
                self.apply_effects(effects);
                self.cfg.playback.speed = self.player.speed;
                self.save_config();
                self.toast(format!("倍速：{:.2}x", self.player.speed), false);
            }
            "viz_style" => {
                let choices = ["bars", "braille", "blocks"];
                let style = choices.get(index).copied().unwrap_or("bars");
                self.cfg.visualizer.style = style.to_string();
                self.save_config();
                self.toast(format!("可视化样式：{}", self.viz_style_label()), false);
            }
            "viz_fps" => {
                let choices = [10u8, 15, 20, 30];
                self.cfg.visualizer.fps = choices.get(index).copied().unwrap_or(15);
                self.save_config();
                self.sync_audio_viz();
                self.toast(format!("可视化帧率上限：{} fps（已应用到音频线程）", self.cfg.visualizer.fps), false);
            }
            "provider_kind" => {
                let choices = [ProviderKind::Mock, ProviderKind::Kugou];
                self.cfg.provider.kind = choices.get(index).copied().unwrap_or(ProviderKind::Kugou);
                self.save_config();
                self.toast(format!("曲库模式：{} · 正在重启应用…", self.cfg.provider.kind.label()), false);
                self.restart_requested = true;
            }
            "audio_backend" => {
                let choices = [AudioBackendKind::Auto, AudioBackendKind::Mpv, AudioBackendKind::Mock];
                self.cfg.audio.backend = choices.get(index).copied().unwrap_or(AudioBackendKind::Auto);
                self.save_config();
                self.toast(format!("音频后端：{} · 正在重启应用…", self.cfg.audio.backend.label()), false);
                self.restart_requested = true;
            }
            "nowplaying_split" => {
                let split = NowPlayingSplit::from_index(index);
                self.cfg.ui.nowplaying_split = split;
                self.save_config();
                self.toast(format!("播放页分栏：{}", split.label()), false);
            }
            _ => {}
        }
    }

    /// Save the value entered in the setting input overlay. Fields that need a
    /// fresh provider/audio backend automatically trigger an in-process restart.
    pub fn submit_setting_input(&mut self) {
        let Some(Overlay::SettingInput(st)) = self.overlay.clone() else { return };
        let val = st.value.trim().to_string();
        self.overlay = None;
        let mut restart = false;
        let mut msg = String::new();
        match st.key.as_str() {
            "provider_session_file" => {
                self.cfg.provider.kugou_session_file = if val.is_empty() { None } else { Some(val.clone()) };
                msg = if val.is_empty() { "酷狗会话文件：使用默认路径".into() } else { format!("酷狗会话文件：{val}") };
                restart = true;
            }
            "audio_mpv_bin" => {
                self.cfg.audio.mpv_bin = val.clone();
                msg = format!("mpv 路径：{}", if val.is_empty() { "自动（环境变量 / PATH）" } else { &val });
                restart = true;
            }
            "audio_mpv_ao" => {
                self.cfg.audio.mpv_ao = val.clone();
                msg = format!("mpv 音频输出（--ao）：{}", if val.is_empty() { "默认" } else { &val });
                restart = true;
            }
            "audio_mpv_extra_args" => {
                self.cfg.audio.mpv_extra_args = val.clone();
                msg = format!("mpv 额外参数：{}", if val.is_empty() { "无" } else { &val });
                restart = true;
            }
            "audio_ffmpeg_bin" => {
                self.cfg.audio.ffmpeg_bin = val.clone();
                msg = format!("ffmpeg 路径：{}", if val.is_empty() { "自动（环境变量 / PATH）" } else { &val });
                restart = true;
            }
            "download_dir" => {
                // Empty value resets to the default music folder/kugou-tui.
                self.cfg.download_dir = val.clone();
                let effective = self.cfg.effective_download_dir();
                self.download_dir = effective.clone();
                msg = format!("下载目录：{}", effective.display());
            }
            "sync_url" => {
                self.cfg.sync.url = val.clone();
                msg = format!("自定义同步地址：{}", if val.is_empty() { "未设置（在线模式用酷狗云端；Mock 用本地目录）" } else { &val });
            }
            "sync_token" => {
                self.cfg.sync.token = val.clone();
                msg = if val.is_empty() { "同步令牌：已清空".into() } else { "同步令牌：已保存".into() };
            }
            _ => {}
        }
        self.save_config();
        if restart {
            self.persist_player();
            self.toast(format!("{msg} · 正在应用配置…"), false);
            self.restart_requested = true;
        } else if !msg.is_empty() {
            self.toast(msg, false);
        }
    }

    /// Bidirectional sync. Uses the HTTP endpoint in `KGM_SYNC_URL` (optional
    /// `KGM_SYNC_TOKEN` bearer token) when configured, otherwise the shared
    /// folder `<data_dir>/sync/kgm_sync.json`.
    pub fn sync_now(&mut self) {
        let remote_url = Some(self.configured_sync_url()).filter(|s| !s.is_empty());
        // Online mode: use the real Kugou account cloud for playlists + liked
        // songs (instead of the local shared folder). An explicit KGM_SYNC_URL
        // still takes precedence for users who configured a custom endpoint.
        if self.cfg.provider.kind == ProviderKind::Kugou && remote_url.is_none() {
            self.start_cloud_sync(true);
            return;
        }
        let token = self.configured_sync_token();
        let sync_dir = self.paths.data_dir.join("sync");
        let file = sync_dir.join("kgm_sync.json");
        if remote_url.is_none() {
            if let Err(e) = std::fs::create_dir_all(&sync_dir) {
                self.toast(format!("创建同步目录失败：{e}"), true);
                return;
            }
        }
        let remote: Option<SyncSnapshot> = if let Some(url) = &remote_url {
            match crate::sync::http_get_snapshot(url, &token) {
                Ok(r) => r,
                Err(e) => {
                    self.toast(format!("拉取远端同步快照失败（未改动本机）：{e}"), true);
                    return;
                }
            }
        } else if file.exists() {
            match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|s| serde_json::from_str::<SyncSnapshot>(&s).map_err(|e| e.to_string())) {
                Ok(snap) => Some(snap),
                Err(e) => {
                    self.toast(format!("读取云端快照失败（未覆盖远端文件）：{e}"), true);
                    return;
                }
            }
        } else {
            None
        };
        let mut merged_lib = self.library.clone();
        let now = now_ts();
        let stats_text = match &remote {
            Some(r) => {
                let stats = merge_snapshot(&mut merged_lib, r);
                stats.summary()
            }
            None => "首次同步：已创建云端快照".to_string(),
        };
        // Persist merged state atomically enough: save each collection, rollback memory on error.
        let save_result = (|| -> Result<(), String> {
            self.store.save_favorites(&merged_lib.favorites)?;
            self.store.save_playlists(&merged_lib.playlists)?;
            self.store.save_recent(&merged_lib.recent)?;
            self.store.save_search_history(&merged_lib.search_history)?;
            Ok(())
        })();
        if let Err(e) = save_result {
            self.toast(format!("同步写入本机失败：{e}"), true);
            return;
        }
        self.library = merged_lib;
        let snap = snapshot_from(&self.library, now);
        let target_label = if let Some(url) = &remote_url {
            if let Err(e) = crate::sync::http_put_snapshot(url, &token, &snap) {
                self.toast(format!("上传远端同步快照失败（本机已合并）：{e}"), true);
                return;
            }
            url.clone()
        } else {
            let json = serde_json::to_string_pretty(&snap).unwrap_or_default();
            let tmp = file.with_extension("json.tmp");
            if let Err(e) = std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, &file)) {
                self.toast(format!("写入云端快照失败：{e}"), true);
                return;
            }
            file.display().to_string()
        };
        self.last_sync_at = Some(now);
        self.last_sync_msg = Some(stats_text.clone());
        let _ = self.store.set_meta("last_sync_at", &now.to_string());
        let _ = self.store.set_meta("last_sync_msg", &stats_text);
        self.clamp_current_selection();
        self.toast(format!("同步完成：{stats_text}（{target_label}）"), false);
    }

    // -----------------------------------------------------------------------
    // Kugou cloud sync (playlists + liked songs)
    // -----------------------------------------------------------------------

    fn current_cloud_session(&self) -> Option<KugouSession> {
        if self.cfg.provider.kind != ProviderKind::Kugou {
            return None;
        }
        self.kugou_session.as_ref().filter(|s| s.is_logged_in()).cloned()
    }

    fn cloud_ops_enabled(&self) -> bool {
        self.current_cloud_session().is_some()
    }

    fn save_cloud_state(&self) {
        let json = serde_json::to_string(&self.cloud_state).unwrap_or_default();
        let _ = self.store.set_meta("kugou_cloud_sync", &json);
    }

    pub fn start_cloud_sync(&mut self, announce: bool) {
        if self.cloud_syncing {
            if announce {
                self.toast("正在与酷狗云端同步，请稍候…", false);
            }
            return;
        }
        let Some(session) = self.current_cloud_session() else {
            if announce {
                self.toast("请先按 0 扫码登录酷狗账号，再同步云端歌单和喜欢的音乐", true);
            }
            return;
        };
        self.cloud_syncing = true;
        if announce {
            self.toast("正在与酷狗云端同步歌单和喜欢的音乐…", false);
        }
        let library = self.library.clone();
        let songs = self.songs.clone();
        let state = self.cloud_state.clone();
        let now = now_ts();
        let tx = self.msg_tx.clone();
        thread::spawn(move || {
            let res = cloud::sync_cloud(&session, &library, &songs, &state, now);
            let _ = tx.send(Msg::CloudSyncDone(res));
        });
    }

    fn on_cloud_sync_done(&mut self, res: Result<CloudSyncOutcome, String>) {
        self.cloud_syncing = false;
        match res {
            Err(e) => self.toast(format!("酷狗云端同步失败：{e}"), true),
            Ok(out) => {
                let save_result = (|| -> Result<(), String> {
                    self.store.save_favorites(&out.favorites)?;
                    self.store.save_playlists(&out.playlists)?;
                    self.store.save_songs(&out.songs)?;
                    Ok(())
                })();
                if let Err(e) = save_result {
                    self.toast(format!("云端同步写入本机失败：{e}"), true);
                    return;
                }
                self.library.favorites = out.favorites;
                self.library.playlists = out.playlists;
                for s in &out.songs {
                    self.player.register_song(&s.id, s.duration_ms);
                }
                for s in out.songs {
                    self.songs.insert(s.id.clone(), s);
                }
                self.cloud_state = out.state;
                self.save_cloud_state();
                self.last_sync_at = Some(out.now);
                self.last_sync_msg = Some(out.summary.clone());
                let _ = self.store.set_meta("last_sync_at", &out.now.to_string());
                let _ = self.store.set_meta("last_sync_msg", &out.summary);
                self.clamp_current_selection();
                self.sidebar_clamp();
                self.toast(out.summary, false);
            }
        }
    }

    fn spawn_cloud_op<F>(&mut self, f: F)
    where
        F: FnOnce() -> CloudOpOutcome + Send + 'static,
    {
        let tx = self.msg_tx.clone();
        thread::spawn(move || {
            let outcome = f();
            let _ = tx.send(Msg::CloudOpDone(outcome));
        });
    }

    fn on_cloud_op_done(&mut self, out: CloudOpOutcome) {
        let mut changed = false;
        if let Some((lid, ref_)) = out.map_playlist {
            self.cloud_state.playlists.insert(lid, ref_);
            changed = true;
        }
        if let Some(lid) = out.unmap_playlist {
            self.cloud_state.playlists.remove(&lid);
            self.cloud_state.playlist_fileids.remove(&lid);
            changed = true;
        }
        for (hash, fileid) in out.liked_fileids {
            self.cloud_state.liked_fileids.insert(hash, fileid);
            changed = true;
        }
        if let Some((lid, fids)) = out.playlist_fileids {
            let entry = self.cloud_state.playlist_fileids.entry(lid).or_default();
            for (hash, fileid) in fids {
                entry.insert(hash, fileid);
            }
            changed = true;
        }
        if let Some(hash) = out.removed_liked {
            self.cloud_state.liked_fileids.remove(&hash);
            changed = true;
        }
        if let Some((lid, hash)) = out.removed_from_playlist {
            if let Some(m) = self.cloud_state.playlist_fileids.get_mut(&lid) {
                m.remove(&hash);
            }
            changed = true;
        }
        if changed {
            self.save_cloud_state();
        }
        if !out.message.is_empty() {
            self.toast(out.message, out.is_error);
        }
    }

    pub fn cloud_favorite_changed(&mut self, song_id: &str, now_fav: bool) {
        if !self.cloud_ops_enabled() {
            return;
        }
        let Some(session) = self.current_cloud_session() else { return };
        let Some(song) = self.songs.get(song_id).cloned() else { return };
        if !cloud::is_kugou_hash(&song.id) {
            return;
        }
        let state = self.cloud_state.clone();
        let add = cloud::CloudAddSong::from_song(&song);
        self.spawn_cloud_op(move || {
            if now_fav {
                match add {
                    Some(add) => cloud::op_add_liked(&session, add),
                    None => CloudOpOutcome::default(),
                }
            } else {
                cloud::op_remove_liked(&session, &state, &song.id)
            }
        });
    }

    pub fn cloud_playlist_created(&mut self, local_id: &str) {
        if !self.cloud_ops_enabled() {
            return;
        }
        let Some(session) = self.current_cloud_session() else { return };
        let Some(playlist) = self.library.find_playlist(local_id).cloned() else { return };
        let songs = self.songs.clone();
        let state = self.cloud_state.clone();
        let lid = local_id.to_string();
        self.spawn_cloud_op(move || {
            cloud::op_push_playlist(&session, &state, &lid, &playlist, &songs, None)
        });
    }

    pub fn cloud_song_added_to_playlist(&mut self, local_id: &str, song_id: &str) {
        if !self.cloud_ops_enabled() {
            return;
        }
        let Some(session) = self.current_cloud_session() else { return };
        let Some(playlist) = self.library.find_playlist(local_id).cloned() else { return };
        let Some(song) = self.songs.get(song_id) else { return };
        let Some(add) = cloud::CloudAddSong::from_song(song) else { return };
        let songs = self.songs.clone();
        let state = self.cloud_state.clone();
        let lid = local_id.to_string();
        self.spawn_cloud_op(move || {
            cloud::op_push_playlist(&session, &state, &lid, &playlist, &songs, Some(add))
        });
    }

    pub fn cloud_song_removed_from_playlist(&mut self, local_id: &str, song_id: &str, title: &str) {
        if !self.cloud_ops_enabled() {
            return;
        }
        let Some(session) = self.current_cloud_session() else { return };
        let state = self.cloud_state.clone();
        let lid = local_id.to_string();
        let hash = song_id.to_string();
        let title = title.to_string();
        self.spawn_cloud_op(move || {
            cloud::op_remove_from_playlist(&session, &state, &lid, &hash, &title)
        });
    }

    pub fn cloud_playlist_deleted(&mut self, local_id: &str, ref_: CloudListRef, name: &str) {
        if !self.cloud_ops_enabled() {
            return;
        }
        let Some(session) = self.current_cloud_session() else { return };
        let lid = local_id.to_string();
        let name = name.to_string();
        self.spawn_cloud_op(move || cloud::op_delete_playlist(&session, &lid, &ref_, &name));
    }

    // -----------------------------------------------------------------------
    // Tick
    // -----------------------------------------------------------------------

    fn on_tick(&mut self) {
        self.tick_count += 1;

        // Auto-pull Kugou cloud playlists + liked songs once after startup/login.
        if self.cfg.provider.kind == ProviderKind::Kugou && !self.cloud_auto_sync_done {
            self.cloud_auto_sync_done = true;
            let custom_remote = !self.configured_sync_url().is_empty();
            if !custom_remote && self.current_cloud_session().is_some() {
                self.start_cloud_sync(false);
            }
        }

        // toast expiry
        if let Some(t) = &self.toast {
            if Instant::now() >= t.until {
                self.toast = None;
            } else {
                self.dirty = true; // keep rendering while a toast is visible
            }
        }

        // player loading timeout
        let effects = self.player.on_tick();
        if !effects.is_empty() {
            self.apply_effects(effects);
        }

        // search debounce (200ms)
        if let Some(since) = self.search.pending_since {
            if since.elapsed() >= Duration::from_millis(200) {
                let q = self.search.input.trim().to_string();
                if !q.is_empty() && q != self.search.last_requested {
                    self.execute_search(false);
                } else {
                    self.search.pending_since = None;
                }
            }
        }

        // Real Kugou QR login: poll every 2 seconds while the QR modal is open.
        if self.auth_backend.id() == "kugou" && !self.qr_polling && self.last_qr_poll.elapsed() >= Duration::from_secs(2) {
            if matches!(&self.overlay, Some(Overlay::Login(st)) if st.stage == LoginStage::Qr && !st.qr_ticket.is_empty()) {
                self.spawn_qr_poll(false);
            }
        }

        // periodic persistence while playing (~5s)
        let active = matches!(
            self.player.state,
            PlayerState::Playing | PlayerState::Paused | PlayerState::Buffering | PlayerState::Loading { .. }
        );
        if active && self.last_persist.elapsed() >= Duration::from_secs(5) {
            self.persist_player();
        }

        // periodic VIP check (settings page trigger / day rollover while running)
        if self.last_vip_check.elapsed() >= Duration::from_secs(60) {
            self.last_vip_check = Instant::now();
            self.maybe_auto_vip();
        }

        // keep playbar clock/spectrum fresh
        if matches!(self.player.state, PlayerState::Playing | PlayerState::Buffering | PlayerState::Loading { .. }) {
            self.dirty = true;
        }
    }

    // -----------------------------------------------------------------------
    // Playback helpers
    // -----------------------------------------------------------------------

    pub fn play_songs(&mut self, song_ids: Vec<String>, start_index: usize, start_ms: u64) {
        if song_ids.is_empty() {
            self.toast("没有可播放的歌曲", true);
            return;
        }
        let effects = if start_ms > 0 {
            self.player.play_songs_at(&song_ids, start_index, start_ms)
        } else {
            self.player.play_songs(&song_ids, start_index)
        };
        self.apply_effects(effects);
    }

    pub fn queue_songs(&mut self, song_ids: Vec<String>) {
        if song_ids.is_empty() {
            return;
        }
        let count = song_ids.len();
        let effects = self.player.append(&song_ids);
        self.apply_effects(effects);
        self.toast(format!("已加入播放队列（{count} 首）"), false);
    }

    /// `z`: append the selected/current song to the queue; `Shift+Z` (next=true):
    /// insert it right after the current item.
    pub fn queue_target(&mut self, next: bool) {
        let Some(song_id) = self.favorite_target() else {
            self.toast("没有可加入队列的歌曲", false);
            return;
        };
        let title = self.songs.get(&song_id).map(|s| s.title.clone()).unwrap_or_else(|| song_id.clone());
        if next {
            if self.player.queue.is_empty() {
                self.play_songs(vec![song_id], 0, 0);
                return;
            }
            let effects = self.player.play_next(&[song_id]);
            self.apply_effects(effects);
            self.toast(format!("下一首播放：{title}"), false);
        } else {
            self.queue_songs(vec![song_id]);
        }
    }

    pub fn selected_song_for_action(&self) -> Option<String> {
        // content row under selection, if it is a song-like row
        let rows = self.current_rows();
        let idx = selected_row_index(&rows, self.current_list_state().sel)?;
        match &rows[idx].kind {
            RowKind::Song(id) | RowKind::LyricHit { song_id: id, .. } | RowKind::QueueItem(id) => {
                if matches!(rows[idx].kind, RowKind::QueueItem(_)) {
                    self.player.queue.iter().find(|q| &q.uid == id).map(|q| q.song_id.clone())
                } else {
                    Some(id.clone())
                }
            }
            _ => None,
        }
    }

    pub fn favorite_target(&self) -> Option<String> {
        if self.focus == FocusPane::Content {
            if let Some(id) = self.selected_song_for_action() {
                return Some(id);
            }
        }
        self.player.current_song_id().map(str::to_owned)
    }

    pub fn toggle_favorite_target(&mut self) {
        let Some(song_id) = self.favorite_target() else {
            self.toast("没有可收藏的歌曲", false);
            return;
        };
        self.toggle_favorite_of(&song_id);
    }

    /// Toggle favourite locally and mirror the change to the Kugou cloud
    /// "我喜欢" playlist when an online account is logged in.
    pub fn toggle_favorite_of(&mut self, song_id: &str) {
        let title = self.songs.get(song_id).map(|s| s.title.clone()).unwrap_or_else(|| song_id.to_string());
        match self.library.toggle_favorite(song_id, self.store.as_ref()) {
            Ok(now_fav) => {
                self.toast(
                    if now_fav { format!("已收藏：{title}") } else { format!("已取消收藏：{title}") },
                    false,
                );
                self.cloud_favorite_changed(song_id, now_fav);
            }
            Err(e) => self.toast(e, true),
        }
    }

    // -----------------------------------------------------------------------
    // Playlist / Favorites multi-select edit mode
    // -----------------------------------------------------------------------

    pub fn route_supports_selection(&self) -> bool {
        matches!(self.route, Route::Favorites | Route::Playlist(_))
    }

    /// Song ids displayed on the current playlist/favorites page, in order.
    pub fn current_route_song_ids(&self) -> Vec<String> {
        let ids: Vec<String> = match &self.route {
            Route::Favorites => self.library.favorites.clone(),
            Route::Playlist(pid) => self
                .find_playlist(pid)
                .map(|p| p.song_ids.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        ids.into_iter().filter(|id| self.songs.contains_key(id)).collect()
    }

    /// Selected songs filtered to the current page and returned in page order.
    pub fn selected_song_ids_in_order(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.current_route_song_ids()
            .into_iter()
            .filter(|id| self.selection.selected.contains(id))
            .filter(|id| seen.insert(id.clone()))
            .collect()
    }

    pub fn selection_count(&self) -> usize {
        self.selected_song_ids_in_order().len()
    }

    pub fn enter_selection_mode(&mut self) {
        if !self.selection.active {
            self.selection.active = true;
            self.toast(
                "已进入选择模式：点击行/勾选框或 Enter 勾选/取消 · ↑↓ 移动 · Ctrl+A 全选 · X 移除 · D 下载 · M 加入歌单 · Esc 退出",
                false,
            );
        }
    }

    /// Song id under the list cursor on the current playlist/favorites page.
    pub fn song_id_at_selection_cursor(&self) -> Option<String> {
        let rows = self.current_rows();
        let row_idx = selected_row_index(&rows, self.current_list_state().sel)?;
        match &rows[row_idx].kind {
            RowKind::Song(id) => Some(id.clone()),
            _ => None,
        }
    }

    pub fn exit_selection_mode(&mut self) {
        self.selection = SelectionState::default();
        self.toast("已退出选择模式", false);
    }

    pub fn toggle_selection_song(&mut self, song_id: &str) {
        self.enter_selection_mode();
        if !self.selection.selected.remove(song_id) {
            self.selection.selected.insert(song_id.to_string());
        }
    }

    pub fn select_all_current_songs(&mut self) {
        let ids = self.current_route_song_ids();
        if ids.is_empty() {
            self.toast("当前列表没有可选择的歌曲", false);
            return;
        }
        self.selection.active = true;
        self.selection.selected = ids.into_iter().collect();
        let n = self.selection_count();
        self.toast(format!("已全选 {n} 首歌曲 · X 移除 · D 下载 · M 加入歌单 · Esc 退出"), false);
    }

    pub fn open_add_selected_to_playlist(&mut self) {
        let ids = self.selected_song_ids_in_order();
        if ids.is_empty() {
            self.toast("请先选择歌曲（Ctrl+点击 / Ctrl+↑↓ 或 Ctrl+A）", false);
            return;
        }
        self.open_add_to_playlist_for(ids);
    }

    pub fn download_selected_songs(&mut self) {
        let ids = self.selected_song_ids_in_order();
        if ids.is_empty() {
            self.toast("请先选择要下载的歌曲（Ctrl+点击 / Ctrl+↑↓ 或 Ctrl+A）", false);
            return;
        }
        let quality = self.player.quality;
        let mut started = 0usize;
        let mut skipped = 0usize;
        for id in &ids {
            let in_progress = self.downloads.iter().any(|d| {
                &d.song_id == id
                    && d.quality == quality
                    && matches!(d.status, DownloadStatus::Queued | DownloadStatus::Running)
            });
            let already_done = self.downloads.iter().any(|d| {
                &d.song_id == id
                    && d.quality == quality
                    && d.status == DownloadStatus::Done
                    && d.file_path.as_deref().map(|p| Path::new(p).exists()).unwrap_or(false)
            });
            if in_progress || already_done {
                skipped += 1;
                continue;
            }
            self.start_download(id, quality);
            started += 1;
        }
        let msg = if started > 0 {
            if skipped > 0 {
                format!("已提交下载 {started} 首歌曲（{}），{skipped} 首已下载/下载中", quality.label())
            } else {
                format!("已提交下载 {started} 首歌曲（{}）", quality.label())
            }
        } else {
            "所选歌曲已下载或正在下载中".to_string()
        };
        self.toast(msg, false);
    }

    pub fn open_remove_selected_confirm(&mut self) {
        let ids = self.selected_song_ids_in_order();
        if ids.is_empty() {
            self.toast("请先选择歌曲（Ctrl+点击 / Ctrl+↑↓ 或 Ctrl+A）", false);
            return;
        }
        let n = ids.len();
        match self.route.clone() {
            Route::Favorites => {
                self.open_confirm(
                    "移除歌曲",
                    &format!("确定将选中的 {n} 首歌曲移出「我喜欢的音乐」吗？此操作会同步取消收藏。"),
                    ConfirmAction::RemoveSelectedSongs { route: Route::Favorites, song_ids: ids },
                );
            }
            Route::Playlist(pid) => {
                let Some(p) = self.library.find_playlist(&pid).cloned() else {
                    self.toast("精选歌单为只读，不能移除歌曲", false);
                    return;
                };
                self.open_confirm(
                    "移除歌曲",
                    &format!("确定从歌单「{}」移除选中的 {n} 首歌曲吗？此操作不可撤销。", p.name),
                    ConfirmAction::RemoveSelectedSongs { route: Route::Playlist(pid), song_ids: ids },
                );
            }
            _ => self.toast("当前页面不支持多选移除", false),
        }
    }

    /// Interpolated lyric scroll position (in display rows) for smooth
    /// scrolling. `now` is wall-clock time so rendering stays deterministic
    /// enough for tests while still animating in the live event loop.
    pub fn lyric_scroll_anim_animating_stop(&mut self) {
        self.lyric_scroll_animating = false;
        self.lyric_scroll_anim_initialized = false;
    }

    pub fn lyric_scroll_visual(&self, now: Instant) -> f32 {
        if !self.lyric_scroll_animating {
            return self.lyric_scroll_anim_to;
        }
        let dur = self.lyric_scroll_anim_ms.max(1) as f32;
        let elapsed = now.saturating_duration_since(self.lyric_scroll_anim_start).as_secs_f32() * 1000.0;
        let t = (elapsed / dur).clamp(0.0, 1.0);
        // ease-out cubic: fast start, gentle settle
        let eased = 1.0 - (1.0 - t).powi(3);
        self.lyric_scroll_anim_from + (self.lyric_scroll_anim_to - self.lyric_scroll_anim_from) * eased
    }

    pub fn toggle_translation(&mut self) {
        self.cfg.lyrics.show_translation = !self.cfg.lyrics.show_translation;
        self.save_config();
        self.toast(format!("歌词翻译：{}", if self.cfg.lyrics.show_translation { "开" } else { "关" }), false);
    }

    pub fn toggle_visualizer(&mut self) {
        if !self.cfg.visualizer.enabled && !self.viz_supported {
            self.toast(format!("音频可视化不可用：{}", self.viz_unavailable_reason()), true);
            return;
        }
        self.cfg.visualizer.enabled = !self.cfg.visualizer.enabled;
        if !self.cfg.visualizer.enabled {
            self.viz_bands = vec![0.0; 24];
        }
        self.save_config();
        self.sync_audio_viz();
        self.toast(
            format!(
                "音频可视化：{} · {}（{} fps）",
                if self.cfg.visualizer.enabled { "开" } else { "关" },
                self.viz_style_label(),
                self.cfg.visualizer.fps
            ),
            false,
        );
    }

    pub fn toggle_queue_drawer(&mut self) {
        if matches!(self.overlay, Some(Overlay::Queue(_))) {
            self.overlay = None;
            return;
        }
        let sel = self.player.current.unwrap_or(0);
        self.overlay = Some(Overlay::Queue(QueueDrawerState { sel, scroll: sel.saturating_sub(3), button_focus: false, button: 0, manual_scroll: false }));
    }

    pub fn open_add_to_playlist(&mut self) {
        let Some(song_id) = self.favorite_target() else {
            self.toast("没有可加入歌单的歌曲", false);
            return;
        };
        self.open_add_to_playlist_for(vec![song_id]);
    }

    pub fn open_add_to_playlist_for(&mut self, mut song_ids: Vec<String>) {
        let mut seen = HashSet::new();
        song_ids.retain(|id| seen.insert(id.clone()));
        if song_ids.is_empty() {
            self.toast("没有可加入歌单的歌曲", false);
            return;
        }
        self.overlay = Some(Overlay::AddToPlaylist(AddToPlaylistState {
            song_ids,
            query: String::new(),
            cursor: 0,
            selected: HashSet::new(),
            focus: AddFocus::List,
            sel: 0,
            scroll: 0,
            manual_scroll: false,
        }));
    }

    pub fn open_playlist_editor(&mut self, playlist_id: Option<String>, then_add_song: Option<String>) {
        let then_add_songs = then_add_song.into_iter().collect::<Vec<_>>();
        self.open_playlist_editor_for(playlist_id, then_add_songs);
    }

    pub fn open_playlist_editor_for(&mut self, playlist_id: Option<String>, then_add_songs: Vec<String>) {
        let (name, description, tags, emoji) = if let Some(id) = &playlist_id {
            match self.library.find_playlist(id) {
                Some(p) => (p.name.clone(), p.description.clone(), p.tags.join(", "), p.emoji.clone()),
                None => (String::new(), String::new(), String::new(), String::new()),
            }
        } else {
            (String::new(), String::new(), String::new(), String::new())
        };
        self.overlay = Some(Overlay::PlaylistEditor(PlaylistEditorState {
            playlist_id,
            then_add_songs,
            name,
            description,
            tags,
            emoji,
            focus: 0,
            cursor: 0,
            error: None,
        }));
    }

    pub fn open_help(&mut self) {
        self.overlay = Some(Overlay::Help { scroll: 0 });
    }

    pub fn open_confirm(&mut self, title: &str, message: &str, action: ConfirmAction) {
        self.overlay = Some(Overlay::Confirm {
            title: title.into(),
            message: message.into(),
            action,
            focus_yes: true,
        });
    }
}

// ---------------------------------------------------------------------------
// Free helpers
// ---------------------------------------------------------------------------

fn path_to_file_uri(path: &Path) -> String {
    use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
    const SET: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'#')
        .add(b'%')
        .add(b'?')
        .add(b'[')
        .add(b']')
        .add(b'\\')
        .add(b'^')
        .add(b'`')
        .add(b'{')
        .add(b'|')
        .add(b'}')
        .add(b'<')
        .add(b'>');
    let raw = path.to_string_lossy();
    format!("file://{}", utf8_percent_encode(&raw, SET))
}

pub fn fmt_ms(ms: u64) -> String {
    let secs = ms / 1000;
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

pub fn fmt_ms_precise(ms: u64) -> String {
    let secs = ms / 1000;
    let centi = (ms % 1000) / 10;
    format!("{:02}:{:02}.{:02}", secs / 60, secs % 60, centi)
}

pub fn clamp_list(state: &mut ListState, rows: &[PageRow]) -> ListState {
    let count = selectable_count(rows);
    if count == 0 {
        state.sel = 0;
    } else if state.sel >= count {
        state.sel = count - 1;
    }
    let total = rows.len();
    let max_scroll = total.saturating_sub(1);
    if state.scroll > max_scroll {
        state.scroll = max_scroll;
    }
    *state
}

pub fn input_insert(text: &mut String, cursor: &mut usize, ch: char) {
    let byte_idx = char_to_byte(text, *cursor);
    text.insert(byte_idx, ch);
    *cursor += 1;
}

pub fn input_backspace(text: &mut String, cursor: &mut usize) {
    if *cursor == 0 {
        return;
    }
    let end = char_to_byte(text, *cursor);
    let start = char_to_byte(text, *cursor - 1);
    text.replace_range(start..end, "");
    *cursor -= 1;
}

pub fn input_delete(text: &mut String, cursor: &mut usize) {
    let count = text.chars().count();
    if *cursor >= count {
        return;
    }
    let start = char_to_byte(text, *cursor);
    let end = char_to_byte(text, *cursor + 1);
    text.replace_range(start..end, "");
}

pub fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices().nth(char_idx).map(|(i, _)| i).unwrap_or(text.len())
}

pub fn clamp_cursor(text: &str, cursor: &mut usize) {
    let n = text.chars().count();
    if *cursor > n {
        *cursor = n;
    }
}

pub fn shift_pressed(mods: KeyModifiers) -> bool {
    mods.contains(KeyModifiers::SHIFT)
}

pub fn ctrl_pressed(mods: KeyModifiers) -> bool {
    mods.contains(KeyModifiers::CONTROL)
}

pub fn alt_pressed(mods: KeyModifiers) -> bool {
    mods.contains(KeyModifiers::ALT)
}

pub fn mouse_inside(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x && col < rect.x + rect.width && row >= rect.y && row < rect.y + rect.height
}

pub fn _unused_mouse_button(_b: MouseButton) {}
