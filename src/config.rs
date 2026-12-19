//! User configuration (TOML, versioned) and XDG paths.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::domain::{PlayMode, Quality};

pub const CONFIG_VERSION: u32 = 3;

/// Navigation key scheme. `Hjkl` is the default media-style layout: hjkl moves
/// and arrows seek / change volume. `Arrows` swaps the two families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NavMode {
    #[default]
    Hjkl,
    Arrows,
}

impl NavMode {
    pub fn label(self) -> &'static str {
        match self {
            NavMode::Hjkl => "hjkl 导航（默认）",
            NavMode::Arrows => "方向键导航",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            NavMode::Hjkl => "j/k 选择 · h/l 切 tab · 方向键调音量/进度",
            NavMode::Arrows => "↑/↓ 选择 · ←/→ 切 tab · j/k 音量 · h/l 进度",
        }
    }
    pub fn next(self) -> Self {
        match self {
            NavMode::Hjkl => NavMode::Arrows,
            NavMode::Arrows => NavMode::Hjkl,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CoverProtocol {
    #[default]
    Auto,
    Kitty,
    Halfblock,
    Tile,
    Ascii,
    Off,
}

impl CoverProtocol {
    pub fn label(self) -> &'static str {
        match self {
            CoverProtocol::Auto => "自动（Kitty 优先，否则半块）",
            CoverProtocol::Kitty => "Kitty graphics",
            CoverProtocol::Halfblock => "Unicode 半块",
            CoverProtocol::Tile => "首字母色块",
            CoverProtocol::Ascii => "ASCII",
            CoverProtocol::Off => "关闭",
        }
    }
    pub fn next(self) -> Self {
        match self {
            CoverProtocol::Auto => CoverProtocol::Kitty,
            CoverProtocol::Kitty => CoverProtocol::Halfblock,
            CoverProtocol::Halfblock => CoverProtocol::Tile,
            CoverProtocol::Tile => CoverProtocol::Ascii,
            CoverProtocol::Ascii => CoverProtocol::Off,
            CoverProtocol::Off => CoverProtocol::Auto,
        }
    }
}

/// Theme selection exposed in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    /// Fixed midnight dark palette.
    #[default]
    Midnight,
    /// Dynamic Material Design 3 palette derived from the cover's dominant colour.
    Cover,
    /// Follow the terminal's 16-colour ANSI palette.
    Terminal16,
    /// Follow the terminal's 256-colour xterm palette.
    Terminal256,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 4] = [
        ThemeMode::Midnight,
        ThemeMode::Cover,
        ThemeMode::Terminal16,
        ThemeMode::Terminal256,
    ];
    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::Midnight => "midnight（固定深色）",
            ThemeMode::Cover => "跟随封面（整体 MD3 动态取色）",
            ThemeMode::Terminal16 => "16 色终端调色盘",
            ThemeMode::Terminal256 => "256 色终端调色盘",
        }
    }
    pub fn config_value(self) -> &'static str {
        match self {
            ThemeMode::Midnight => "midnight",
            ThemeMode::Cover => "cover",
            ThemeMode::Terminal16 => "terminal16",
            ThemeMode::Terminal256 => "terminal256",
        }
    }
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or(Self::Midnight)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AudioBackendKind {
    #[default]
    Auto,
    Mpv,
    Mock,
}

impl AudioBackendKind {
    pub fn label(self) -> &'static str {
        match self {
            AudioBackendKind::Auto => "自动（mpv 优先）",
            AudioBackendKind::Mpv => "mpv",
            AudioBackendKind::Mock => "Mock（模拟）",
        }
    }
    pub fn next(self) -> Self {
        match self {
            AudioBackendKind::Auto => AudioBackendKind::Mpv,
            AudioBackendKind::Mpv => AudioBackendKind::Mock,
            AudioBackendKind::Mock => AudioBackendKind::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Mock,
    #[default]
    Kugou,
}

impl ProviderKind {
    pub fn label(self) -> &'static str {
        match self {
            ProviderKind::Mock => "Mock（离线演示）",
            ProviderKind::Kugou => "酷狗在线（真实登录/搜索/云端）",
        }
    }
    pub fn next(self) -> Self {
        match self {
            ProviderKind::Mock => ProviderKind::Kugou,
            ProviderKind::Kugou => ProviderKind::Mock,
        }
    }
}

/// How the Now Playing page splits its left (cover/controls) and right
/// (lyrics) columns as the terminal width changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NowPlayingSplit {
    /// Dynamic ~35% left column (no fixed 46-column cap).
    #[default]
    Auto,
    /// Cover-focused dynamic split (~44% left).
    Cover,
    /// Lyrics-focused dynamic split (~28% left).
    Lyrics,
    /// Legacy fixed-width band (28–46 columns regardless of window width).
    Fixed,
}

impl NowPlayingSplit {
    pub const ALL: [NowPlayingSplit; 4] = [
        NowPlayingSplit::Auto,
        NowPlayingSplit::Cover,
        NowPlayingSplit::Lyrics,
        NowPlayingSplit::Fixed,
    ];
    pub fn label(self) -> &'static str {
        match self {
            NowPlayingSplit::Auto => "自适应（左栏约 35%，随窗口缩放）",
            NowPlayingSplit::Cover => "封面优先（左栏约 44%）",
            NowPlayingSplit::Lyrics => "歌词优先（左栏约 28%）",
            NowPlayingSplit::Fixed => "固定宽度（左栏 28–46 列）",
        }
    }
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or(Self::Auto)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub sidebar_collapsed: bool,
    pub cover_protocol: CoverProtocol,
    pub theme: String,
    pub follow_cover_theme: bool,
    pub nav_mode: NavMode,
    pub mouse_hover: bool,
    pub nowplaying_split: NowPlayingSplit,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            sidebar_collapsed: false,
            cover_protocol: CoverProtocol::Auto,
            theme: "midnight".into(),
            follow_cover_theme: false,
            nav_mode: NavMode::Hjkl,
            mouse_hover: true,
            nowplaying_split: NowPlayingSplit::Auto,
        }
    }
}

impl UiConfig {
    /// Effective theme mode derived from the persisted `theme` string and the
    /// legacy `follow_cover_theme` flag.
    pub fn theme_mode(&self) -> ThemeMode {
        match self.theme.as_str() {
            "terminal16" => ThemeMode::Terminal16,
            "terminal256" => ThemeMode::Terminal256,
            _ if self.follow_cover_theme || self.theme == "cover" => ThemeMode::Cover,
            _ => ThemeMode::Midnight,
        }
    }
    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.theme = mode.config_value().to_string();
        self.follow_cover_theme = mode == ThemeMode::Cover;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackConfig {
    pub volume: u8,
    pub mode: PlayMode,
    pub speed: f32,
    pub quality: Quality,
    pub resume_on_start: bool,
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        Self {
            volume: 70,
            mode: PlayMode::RepeatAll,
            speed: 1.0,
            quality: Quality::High,
            resume_on_start: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricsConfig {
    pub show_translation: bool,
    pub offset_ms: i64,
}

impl Default for LyricsConfig {
    fn default() -> Self {
        Self { show_translation: true, offset_ms: 0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisualizerConfig {
    pub enabled: bool,
    pub fps: u8,
    pub style: String,
}

impl Default for VisualizerConfig {
    fn default() -> Self {
        Self { enabled: false, fps: 15, style: "bars".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub backend: AudioBackendKind,
    /// Optional tool overrides (empty = environment variable / default PATH).
    pub mpv_bin: String,
    pub mpv_ao: String,
    pub mpv_extra_args: String,
    pub ffmpeg_bin: String,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            backend: AudioBackendKind::Auto,
            mpv_bin: String::new(),
            mpv_ao: String::new(),
            mpv_extra_args: String::new(),
            ffmpeg_bin: String::new(),
        }
    }
}

impl AudioConfig {
    fn resolved(value: &str, env_key: &str, fallback: &str) -> String {
        let v = value.trim();
        if !v.is_empty() {
            return v.to_string();
        }
        if let Ok(env_v) = std::env::var(env_key) {
            let e = env_v.trim();
            if !e.is_empty() {
                return e.to_string();
            }
        }
        fallback.to_string()
    }
    pub fn mpv_bin_path(&self) -> String {
        Self::resolved(&self.mpv_bin, "KGM_MPV_BIN", "mpv")
    }
    pub fn mpv_ao_value(&self) -> String {
        Self::resolved(&self.mpv_ao, "KGM_MPV_AO", "")
    }
    pub fn mpv_extra_args_value(&self) -> String {
        Self::resolved(&self.mpv_extra_args, "KGM_MPV_EXTRA_ARGS", "")
    }
    pub fn ffmpeg_bin_path(&self) -> String {
        Self::resolved(&self.ffmpeg_bin, "KGM_FFMPEG_BIN", "ffmpeg")
    }
}

/// Optional custom HTTP sync endpoint (Mock mode / explicit override). In
/// online mode the Kugou account cloud is used unless `url` is non-empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SyncConfig {
    pub url: String,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    /// Optional JSON file holding a Kugou session (`userid`, `token`, `dfid`, ...).
    pub kugou_session_file: Option<String>,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self { kind: ProviderKind::Kugou, kugou_session_file: None }
    }
}

/// Default offline-download directory: the user's music folder plus
/// `kugou-tui` (e.g. `~/音乐/kugou-tui`), falling back to `~/Music/kugou-tui`.
pub fn default_download_dir() -> PathBuf {
    let base = dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Music")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("kugou-tui")
}

/// Expand a leading `~` / `~/` in user-entered paths.
pub fn expand_tilde(input: &str) -> PathBuf {
    let raw = input.trim();
    if raw == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    } else if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(raw)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    /// Custom offline-download directory; empty = `default_download_dir()`.
    pub download_dir: String,
    /// Embed LRC lyrics into downloaded audio tags.
    pub download_embed_lyrics: bool,
    /// Embed album cover art into downloaded audio tags.
    pub download_embed_cover: bool,
    /// Enable the desktop tray icon; closing the main window keeps playback alive.
    pub tray_enabled: bool,
    /// Expose MPRIS D-Bus media controls.
    pub mpris_enabled: bool,
    pub ui: UiConfig,
    pub playback: PlaybackConfig,
    pub lyrics: LyricsConfig,
    pub visualizer: VisualizerConfig,
    pub audio: AudioConfig,
    pub provider: ProviderConfig,
    pub sync: SyncConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            download_dir: String::new(),
            download_embed_lyrics: true,
            download_embed_cover: true,
            tray_enabled: false,
            mpris_enabled: true,
            ui: UiConfig::default(),
            playback: PlaybackConfig::default(),
            lyrics: LyricsConfig::default(),
            visualizer: VisualizerConfig::default(),
            audio: AudioConfig::default(),
            provider: ProviderConfig::default(),
            sync: SyncConfig::default(),
        }
    }
}

impl Config {
    /// Effective offline download directory (defaults to `~/音乐/kugou-tui` /
    /// the XDG music dir when `download_dir` is empty).
    pub fn effective_download_dir(&self) -> PathBuf {
        let raw = self.download_dir.trim();
        if raw.is_empty() {
            default_download_dir()
        } else {
            expand_tilde(raw)
        }
    }

    /// Load a config file, migrating older versions. Missing file -> defaults.
    pub fn load_or_default(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path).map_err(|e| format!("读取配置失败: {e}"))?;
        Self::from_toml_str(&text)
    }

    pub fn from_toml_str(text: &str) -> Result<Self, String> {
        let mut value: toml::Value = toml::from_str(text).map_err(|e| format!("解析配置失败: {e}"))?;
        migrate_value(&mut value)?;
        let cfg: Config = value.try_into().map_err(|e| format!("配置字段无效: {e}"))?;
        Ok(cfg)
    }

    pub fn to_toml_string(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, self.to_toml_string()).map_err(|e| format!("写配置失败: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("保存配置失败: {e}"))?;
        Ok(())
    }
}

/// Config migration chain. v0 (no `version`) -> v1 simply stamps the version
/// and upgrades the old `provider.type = "mock"` spelling.
fn migrate_value(value: &mut toml::Value) -> Result<(), String> {
    let table = value.as_table_mut().ok_or_else(|| "配置根节点必须是表".to_string())?;
    let version = table.get("version").and_then(|v| v.as_integer()).unwrap_or(0) as u32;
    if version > CONFIG_VERSION {
        return Err(format!(
            "配置版本 {version} 高于当前支持的版本 {CONFIG_VERSION}，请升级程序"
        ));
    }
    if version < 1 {
        if let Some(provider) = table.get_mut("provider").and_then(|v| v.as_table_mut()) {
            if let Some(old) = provider.remove("type") {
                provider.entry("kind".to_string()).or_insert(old);
            }
        }
        table.insert("version".to_string(), toml::Value::Integer(1));
    }
    if version < 2 {
        // v1 -> v2: interaction options. Missing keys would also be filled by
        // serde defaults, but writing them explicitly documents the migration.
        if !table.contains_key("ui") {
            table.insert("ui".to_string(), toml::Value::Table(toml::map::Map::new()));
        }
        if let Some(ui) = table.get_mut("ui").and_then(|v| v.as_table_mut()) {
            ui.entry("nav_mode".to_string())
                .or_insert_with(|| toml::Value::String("hjkl".to_string()));
            ui.entry("mouse_hover".to_string()).or_insert(toml::Value::Boolean(true));
        }
        table.insert("version".to_string(), toml::Value::Integer(2));
    }
    if version < 3 {
        // v2 -> v3: the default provider switches from offline Mock to online
        // Kugou. Existing v2 configs that still carry the old default `mock`
        // are migrated to `kugou`; users can still explicitly pick Mock again
        // in Settings (which writes a v3 config).
        if !table.contains_key("provider") {
            table.insert("provider".to_string(), toml::Value::Table(toml::map::Map::new()));
        }
        if let Some(provider) = table.get_mut("provider").and_then(|v| v.as_table_mut()) {
            let is_old_mock = match provider.get("kind") {
                None => true,
                Some(toml::Value::String(s)) => s.eq_ignore_ascii_case("mock"),
                _ => false,
            };
            if is_old_mock {
                provider.insert("kind".to_string(), toml::Value::String("kugou".to_string()));
            }
        }
        table.insert("version".to_string(), toml::Value::Integer(3));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub config_file: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl Paths {
    pub fn resolve(config_override: Option<&Path>, data_override: Option<&Path>) -> Self {
        let config_base = dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("kugou-tui");
        let data_base = dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("kugou-tui");
        let cache_base = dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("kugou-tui");
        let data_dir = data_override.map(Path::to_path_buf).unwrap_or(data_base);
        Self {
            config_file: config_override
                .map(Path::to_path_buf)
                .unwrap_or_else(|| config_base.join("config.toml")),
            cache_dir: cache_base,
            data_dir,
        }
    }

    pub fn db_file(&self) -> PathBuf {
        self.data_dir.join("data.db")
    }
    pub fn log_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }
    pub fn mock_audio_dir(&self) -> PathBuf {
        self.cache_dir.join("mock_audio")
    }
    pub fn covers_dir(&self) -> PathBuf {
        self.cache_dir.join("covers")
    }
    pub fn kugou_session_file(&self, configured: Option<&str>) -> PathBuf {
        if let Some(p) = configured {
            return PathBuf::from(p);
        }
        if let Ok(p) = std::env::var("KUGOU_SESSION_FILE") {
            if !p.is_empty() {
                return PathBuf::from(p);
            }
        }
        self.data_dir.join("kugou_session.json")
    }
}
