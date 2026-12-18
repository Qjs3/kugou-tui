//! Application state, navigation, key/mouse routing, overlays and async task
//! orchestration. Rendering lives in `ui.rs` and never performs I/O.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{KeyEvent, KeyModifiers, MouseButton, MouseEvent};
use ratatui::layout::Rect;

use crate::audio::{AudioCmd, AudioEvent, AudioHandle};
use crate::config::{Config, NavMode, Paths, ProviderKind};
use crate::cover::{decode_cover, effective_protocol, env_claims_kitty, env_claims_truecolor, DecodedCover, EffectiveCover, KittyPlacement};
use crate::domain::*;
use crate::library::Library;
use crate::lyrics::{parse_lyrics, LyricDoc};
use crate::player::{Player, PlayerEffect};
use crate::providers::kugou::{KugouSession, KugouVipApi};
use crate::providers::MusicProvider;
use crate::storage::{now_ts, LibraryStore, SqliteStorage};
use crate::theme::Theme;
use crate::vip::{apply_result, identity_from_parts, perform_claim, should_auto_run, status_text, today_local, MockVipApi};

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 24;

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
    VipDone { identity: String, today: String, result: VipClaimResult, mock_records: Option<Vec<VipRecord>> },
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

/// Top-level page tabs, in the same order as the `1..9` quick-nav shortcuts.
pub const PAGE_TABS: [Route; 9] = [
    Route::Home,
    Route::Search,
    Route::Rank,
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
        Route::Rank => Some(2),
        Route::Recent => Some(3),
        Route::Favorites => Some(4),
        Route::Downloads => Some(5),
        Route::Queue => Some(6),
        Route::Settings => Some(7),
        Route::Account => Some(8),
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
}

#[derive(Debug, Clone)]
pub struct PageRow {
    pub kind: RowKind,
    pub title: String,
    pub subtitle: String,
    pub right: String,
}

impl PageRow {
    pub fn header(title: impl Into<String>) -> Self {
        Self { kind: RowKind::Header, title: title.into(), subtitle: String::new(), right: String::new() }
    }
    pub fn selectable(kind: RowKind, title: impl Into<String>, subtitle: impl Into<String>, right: impl Into<String>) -> Self {
        Self { kind, title: title.into(), subtitle: subtitle.into(), right: right.into() }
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
}

#[derive(Debug, Clone)]
pub enum Overlay {
    Help { scroll: usize },
    Confirm { title: String, message: String, action: ConfirmAction, focus_yes: bool },
    AddToPlaylist(AddToPlaylistState),
    PlaylistEditor(PlaylistEditorState),
    Queue(QueueDrawerState),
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
    pub song_id: String,
    pub query: String,
    pub cursor: usize,
    pub selected: HashSet<String>,
    pub focus: AddFocus,
    pub sel: usize,
    pub scroll: usize,
}

#[derive(Debug, Clone)]
pub struct PlaylistEditorState {
    /// `None` = create, `Some(id)` = edit existing local playlist.
    pub playlist_id: Option<String>,
    pub then_add_song: Option<String>,
    pub name: String,
    pub description: String,
    pub tags: String,
    /// Optional cover emoji; empty means keep the current / auto-generated one.
    pub emoji: String,
    pub focus: usize,
    pub cursor: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct QueueDrawerState {
    pub sel: usize,
    pub scroll: usize,
    pub button_focus: bool,
    pub button: usize,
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
    pub downloads: ListState,
    pub search: SearchState,

    // now playing
    pub lyric: LyricView,
    pub lyric_scroll: i64,
    pub cover_loaded: Option<Arc<DecodedCover>>,
    pub cover_pending: Option<String>,
    pub cover_error: Option<String>,
    pub cover_cache: HashMap<String, Arc<DecodedCover>>,
    pub cover_protocol: EffectiveCover,
    pub kitty_env: bool,
    pub truecolor: bool,
    pub cover_plan: Option<KittyPlacement>,
    pub viz_bands: Vec<f32>,
    pub viz_supported: bool,
    pub dragging_progress: bool,
    pub theme: Theme,
    pub pointer: Option<(u16, u16)>,
    pub hover_action: Option<HitAction>,
    pub hover_layer: HoverLayer,
    pub last_tab: usize,

    // overlays / toast
    pub overlay: Option<Overlay>,
    pub toast: Option<Toast>,
    pub hit_regions: Vec<HitRegion>,
    pub last_area: Rect,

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
            downloads: ListState::default(),
            search: SearchState::default(),
            lyric: LyricView::default(),
            lyric_scroll: 0,
            cover_loaded: None,
            cover_pending: None,
            cover_error: None,
            cover_cache: HashMap::new(),
            cover_protocol,
            kitty_env,
            truecolor,
            cover_plan: None,
            viz_bands: vec![0.0; 24],
            viz_supported,
            dragging_progress: false,
            theme: Theme::midnight(),
            pointer: None,
            hover_action: None,
            hover_layer: HoverLayer::Base,
            last_tab: 0,
            overlay: None,
            toast: None,
            hit_regions: Vec::new(),
            last_area: Rect::new(0, 0, 0, 0),
            vip_persisted,
            vip_claiming: false,
            mock_logged_in,
            mock_vip_records,
            kugou_session,
            kugou_session_error,
            last_vip_check: Instant::now(),
            quit: false,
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
        if let Some(idx) = primary_tab_index(&self.route) {
            self.last_tab = idx;
        }
        match &self.route {
            Route::Search => {
                // Only capture typing when the content pane already owns focus.
                // Switching page tabs from the sidebar keeps the sidebar focused.
                if self.focus == FocusPane::Content {
                    self.search.editing = true;
                    self.search.cursor = self.search.input.chars().count();
                } else {
                    self.search.editing = false;
                }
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
            Route::Downloads => self.downloads = ListState::default(),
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

    /// Toggle "follow cover theme": derive accent colours from the current cover.
    pub fn set_follow_cover_theme(&mut self, on: bool) {
        self.cfg.ui.follow_cover_theme = on;
        self.cfg.ui.theme = if on { "cover".into() } else { "midnight".into() };
        if on {
            if let Some(cover) = &self.cover_loaded {
                self.theme = Theme::from_cover(cover.accent);
            } else {
                self.theme = Theme::midnight();
            }
        } else {
            self.theme = Theme::midnight();
        }
        self.save_config();
        let msg = if on {
            if self.cover_loaded.is_some() {
                format!("主题：跟随封面（主色 #{:02X}{:02X}{:02X}，已校正对比度）", self.theme.accent_rgb.0, self.theme.accent_rgb.1, self.theme.accent_rgb.2)
            } else {
                "主题：跟随封面（将在封面加载后生效）".into()
            }
        } else {
            "主题：midnight".into()
        };
        self.toast(msg, false);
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
            Msg::VipDone { identity, today, result, mock_records } => self.on_vip_done(identity, today, result, mock_records),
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
        vec![]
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
            if self.cfg.ui.follow_cover_theme {
                self.theme = Theme::midnight();
            }
            return;
        };
        if self.cover_pending.as_deref() == Some(reference.as_str()) {
            return;
        }
        if let Some(hit) = self.cover_cache.get(&reference) {
            self.cover_loaded = Some(hit.clone());
            self.cover_pending = None;
            self.cover_error = None;
            if self.cfg.ui.follow_cover_theme {
                self.theme = Theme::from_cover(hit.accent);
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
        thread::spawn(move || {
            let key = reference.clone();
            let result = match provider.cover(&reference) {
                Ok(img) => decode_cover(&key, img.bytes),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(Msg::CoverDone { key, result });
        });
    }

    fn on_cover_done(&mut self, key: String, result: Result<DecodedCover, String>) {
        if self.cover_pending.as_deref() != Some(key.as_str()) {
            return;
        }
        self.cover_pending = None;
        match result {
            Ok(cover) => {
                let accent = cover.accent;
                let arc = Arc::new(cover);
                self.cover_cache.insert(key, arc.clone());
                self.cover_loaded = Some(arc);
                self.cover_error = None;
                if self.cfg.ui.follow_cover_theme {
                    self.theme = Theme::from_cover(accent);
                }
            }
            Err(e) => {
                tracing::warn!("cover failed: {e}");
                self.cover_error = Some(e);
                self.cover_loaded = None;
                if self.cfg.ui.follow_cover_theme {
                    self.theme = Theme::midnight();
                }
            }
        }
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
                for s in res.songs.iter().chain(res.lyrics.iter().map(|h| &h.song)) {
                    self.songs.entry(s.id.clone()).or_insert_with(|| s.clone());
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
                if self.mock_logged_in {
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
                if self.mock_logged_in {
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
        if self.cfg.provider.kind != ProviderKind::Mock {
            self.toast("当前为酷狗真实模式：请配置 kugou_session.json 或环境变量 KUGOU_USERID/KUGOU_TOKEN", false);
            return;
        }
        self.mock_logged_in = !self.mock_logged_in;
        if let Err(e) = self.store.set_meta("mock_logged_in", if self.mock_logged_in { "1" } else { "0" }) {
            tracing::warn!("save mock login failed: {e}");
        }
        if self.mock_logged_in {
            self.toast("已登录演示账号：启动/登录时自动领取每日 VIP", false);
            self.maybe_auto_vip();
        } else {
            self.toast("已退出演示账号", false);
        }
    }

    // -----------------------------------------------------------------------
    // Tick
    // -----------------------------------------------------------------------

    fn on_tick(&mut self) {
        self.tick_count += 1;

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
        let title = self.songs.get(&song_id).map(|s| s.title.clone()).unwrap_or_else(|| song_id.clone());
        match self.library.toggle_favorite(&song_id, self.store.as_ref()) {
            Ok(true) => self.toast(format!("已收藏：{title}"), false),
            Ok(false) => self.toast(format!("已取消收藏：{title}"), false),
            Err(e) => self.toast(e, true),
        }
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
        self.overlay = Some(Overlay::Queue(QueueDrawerState { sel, scroll: sel.saturating_sub(3), button_focus: false, button: 0 }));
    }

    pub fn open_add_to_playlist(&mut self) {
        let Some(song_id) = self.favorite_target() else {
            self.toast("没有可加入歌单的歌曲", false);
            return;
        };
        if self.library.playlists.is_empty() {
            // still open the modal; it offers "新建歌单"
        }
        self.overlay = Some(Overlay::AddToPlaylist(AddToPlaylistState {
            song_id,
            query: String::new(),
            cursor: 0,
            selected: HashSet::new(),
            focus: AddFocus::List,
            sel: 0,
            scroll: 0,
        }));
    }

    pub fn open_playlist_editor(&mut self, playlist_id: Option<String>, then_add_song: Option<String>) {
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
            then_add_song,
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
