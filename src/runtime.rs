//! Terminal setup, event loop and wiring of audio/provider/storage.

use std::io::{self, Write};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

use crate::app::{App, Msg, Overlay, ResolvedAudio};
use crate::audio::mock::MockAudioBackend;
use crate::audio::mpv::MpvBackend;
use crate::audio::{spawn_audio_backend, AudioBackend, AudioEvent, AudioHandle};
use crate::config::{AudioBackendKind, Config, Paths, ProviderKind};
use crate::mpris::MprisService;
use crate::tray::TrayService;
use crate::window::WindowController;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunExit {
    Quit,
    Restart,
}
use crate::cover::KittyCompositor;
use crate::providers::kugou::{KugouProvider, KugouSession};
use crate::providers::mock::MockProvider;
use crate::providers::MusicProvider;
use crate::storage::SqliteStorage;

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen);
    }
}

/// Signature of the currently open overlay type/stage. When it changes we
/// force a full-screen repaint so wide CJK characters from the previous frame
/// cannot leave stale/partial cells (e.g. a missing popup frame edge) in the
/// terminal's incremental diff.
fn overlay_signature(app: &App) -> u16 {
    match &app.overlay {
        None => 0,
        Some(Overlay::Help { .. }) => 1,
        Some(Overlay::Confirm { .. }) => 2,
        Some(Overlay::AddToPlaylist(_)) => 3,
        Some(Overlay::PlaylistEditor(_)) => 4,
        Some(Overlay::Queue(_)) => 5,
        Some(Overlay::Login(st)) => match st.stage {
            crate::app::LoginStage::Menu => 6,
            crate::app::LoginStage::Qr => 7,
            crate::app::LoginStage::Sms => 8,
            crate::app::LoginStage::Email => 9,
            crate::app::LoginStage::Profile => 10,
        },
        Some(Overlay::SettingInput(_)) => 16,
        Some(Overlay::SettingChoice(_)) => 17,
    }
}

/// Force a safe full repaint without issuing cursor-position (DSR) queries:
/// `Terminal::resize` with the current size sends Clear(All) and resets the
/// previous buffer, so the next draw emits every cell from scratch.
fn force_full_repaint<B: ratatui::backend::Backend>(terminal: &mut Terminal<B>) -> Result<(), B::Error> {
    let size = terminal.size()?;
    terminal.resize(Rect::new(0, 0, size.width, size.height))
}

/// Owns the optional runtime desktop integrations (MPRIS + tray icon). They
/// follow the corresponding Settings toggles live without restarting the app.
struct Integrations {
    mpris: Option<MprisService>,
    tray: Option<TrayService>,
    tray_attempted: bool,
}

impl Integrations {
    fn new() -> Self {
        Self { mpris: None, tray: None, tray_attempted: false }
    }

    fn sync(&mut self, app: &mut App, tx: &Sender<Msg>) {
        let snapshot = app.mpris_snapshot();

        if app.cfg.mpris_enabled {
            if self.mpris.is_none() {
                self.mpris = Some(MprisService::start(tx.clone(), snapshot.clone()));
            }
        } else if let Some(service) = self.mpris.take() {
            service.shutdown();
        }
        if let Some(service) = self.mpris.as_ref() {
            service.update(&snapshot);
        }

        if app.cfg.tray_enabled {
            if self.tray.is_none() && !self.tray_attempted {
                self.tray_attempted = true;
                match TrayService::start(tx.clone(), &snapshot) {
                    Ok(service) => {
                        tracing::info!("tray icon started");
                        self.tray = Some(service);
                    }
                    Err(e) => {
                        tracing::warn!("tray icon unavailable: {e}");
                        app.toast(format!("托盘图标不可用：{e}"), true);
                    }
                }
            }
        } else {
            self.tray_attempted = false;
            if let Some(service) = self.tray.take() {
                service.shutdown();
                tracing::info!("tray icon stopped");
            }
        }
        if let Some(service) = self.tray.as_mut() {
            service.update(&snapshot);
        }
    }

    fn tray_available(&self) -> bool {
        self.tray.as_ref().map(|t| !t.is_closed()).unwrap_or(false)
    }
}

pub fn run(cfg: Config, paths: Paths) -> Result<RunExit, String> {
    std::fs::create_dir_all(&paths.data_dir).map_err(|e| format!("创建数据目录失败: {e}"))?;

    let store = Arc::new(SqliteStorage::open(&paths.db_file())?);
    let provider: Arc<dyn MusicProvider> = match cfg.provider.kind {
        ProviderKind::Kugou => {
            let session_path = paths.kugou_session_file(cfg.provider.kugou_session_file.as_deref());
            let session = match KugouSession::load(&session_path) {
                Ok(s) => s.unwrap_or_default(),
                Err(e) => {
                    tracing::warn!("load kugou session failed: {e}");
                    KugouSession::default()
                }
            };
            Arc::new(KugouProvider::new(session))
        }
        ProviderKind::Mock => Arc::new(MockProvider::new(paths.mock_audio_dir())),
    };

    let (tx, rx) = mpsc::channel::<Msg>();

    // Audio backend selection.
    let (backend, kind, label, startup_notice): (Box<dyn AudioBackend>, ResolvedAudio, String, Option<String>) =
        match cfg.audio.backend {
            AudioBackendKind::Mock => (
                Box::new(MockAudioBackend::new()),
                ResolvedAudio::Mock,
                "Mock 模拟".into(),
                None,
            ),
            AudioBackendKind::Mpv => {
                let mpv = MpvBackend::new_with_options(
                    &cfg.audio.mpv_bin_path(),
                    &cfg.audio.mpv_ao_value(),
                    &cfg.audio.mpv_extra_args_value(),
                    &cfg.audio.ffmpeg_bin_path(),
                );
                match mpv {
                    Ok(b) => (Box::new(b), ResolvedAudio::Mpv, "mpv".into(), None),
                    Err(e) => (
                        Box::new(MockAudioBackend::new()),
                        ResolvedAudio::Mock,
                        "Mock 模拟".into(),
                        Some(format!("mpv 初始化失败（{e}），已切换为 Mock 模拟播放（无声）")),
                    ),
                }
            }
            AudioBackendKind::Auto => {
                let mpv = MpvBackend::new_with_options(
                    &cfg.audio.mpv_bin_path(),
                    &cfg.audio.mpv_ao_value(),
                    &cfg.audio.mpv_extra_args_value(),
                    &cfg.audio.ffmpeg_bin_path(),
                );
                match mpv {
                    Ok(b) => (Box::new(b), ResolvedAudio::Mpv, "mpv".into(), None),
                    Err(_) => (
                        Box::new(MockAudioBackend::new()),
                        ResolvedAudio::Mock,
                        "Mock 模拟".into(),
                        Some("未找到可用的 mpv，已切换为 Mock 模拟播放（无声演示）".into()),
                    ),
                }
            }
        };
    let tx_for_audio: Sender<Msg> = tx.clone();
    let audio: AudioHandle = spawn_audio_backend(backend, move |ev: AudioEvent| {
        let _ = tx_for_audio.send(Msg::Audio(ev));
    });

    // Terminal setup + RAII restore guard.
    enable_raw_mode().map_err(|e| format!("启用 raw 模式失败: {e}"))?;
    let _guard = TerminalGuard;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)
        .map_err(|e| format!("初始化终端失败: {e}"))?;
    let backend_term = CrosstermBackend::new(stdout);
    // Note: deliberately avoid `terminal.clear()` — it issues a cursor-position
    // query (DSR) and blocks/fails on ptys and terminals that do not answer it.
    // The first frame paints the entire viewport, so an explicit clear is not needed.
    let mut terminal = Terminal::new(backend_term).map_err(|e| format!("创建终端失败: {e}"))?;

    // Spectrum capability: Mock synthesises bands; mpv uses an ffmpeg PCM tap.
    let ffmpeg_available = std::process::Command::new(cfg.audio.ffmpeg_bin_path())
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let viz_supported = kind == ResolvedAudio::Mock || (kind == ResolvedAudio::Mpv && ffmpeg_available);

    let mut app = App::new(
        cfg,
        paths,
        provider,
        store,
        audio,
        kind,
        label,
        viz_supported,
        tx.clone(),
        startup_notice,
    );
    let mut compositor = KittyCompositor::new();
    let mut last_tick = Instant::now();
    let mut force_cover_reemit = false;
    let mut last_overlay_sig = overlay_signature(&app);
    let mut integrations = Integrations::new();
    let window = WindowController::detect();
    let mut window_hidden = false;
    let mut background_mode = false;

    let result = (|| -> Result<(), String> {
        loop {
            let mut got = false;
            // Drain worker messages in bounded batches. Under heavy event
            // bursts (e.g. many download progress updates) draining forever
            // would starve keyboard/mouse handling and freeze the UI.
            let mut drained = 0usize;
            while drained < 256 {
                match rx.try_recv() {
                    Ok(msg) => {
                        app.update(msg);
                        got = true;
                        drained += 1;
                    }
                    Err(_) => break,
                }
            }
            if !background_mode
                && event::poll(Duration::from_millis(if got { 0 } else { 16 }))
                    .map_err(|e| format!("事件轮询失败: {e}"))?
            {
                let ev = event::read().map_err(|e| format!("读取事件失败: {e}"))?;
                match ev {
                    Event::Key(key) => app.update(Msg::Key(key)),
                    Event::Mouse(mouse) => app.update(Msg::Mouse(mouse)),
                    Event::Resize(_, _) => {
                        app.update(Msg::Resize);
                        // Kitty drops/reflows graphics on terminal resize; force
                        // the compositor to re-send the cover at the new geometry.
                        force_cover_reemit = true;
                    }
                    Event::FocusLost => app.update(Msg::FocusLost),
                    _ => {}
                }
                got = true;
            } else if background_mode && !got {
                // Keep CPU use low while running headless in a plain terminal
                // that cannot hide its window; tray/MPRIS messages wake us via rx.
                std::thread::sleep(Duration::from_millis(16));
            }
            // Run faster ticks while the lyrics are smoothly animating so the
            // scroll glides line-by-line (~60 fps) instead of jumping at 90 ms.
            let tick_ms = if app.lyric_scroll_animating { 16 } else { 90 };
            if last_tick.elapsed() >= Duration::from_millis(tick_ms) {
                app.update(Msg::Tick);
                last_tick = Instant::now();
            }
            integrations.sync(&mut app, &tx);

            if app.hide_requested {
                app.hide_requested = false;
                if integrations.tray_available() {
                    app.persist_player();
                    app.save_config();
                    if window.hide() {
                        // The kitty OS window is hidden; keep the process (and
                        // audio/tray/MPRIS) running without repainting.
                        window_hidden = true;
                        background_mode = false;
                        app.dirty = true;
                        tracing::info!("main window hidden to tray");
                    } else {
                        // Fallback for terminals without kitty remote control:
                        // leave the alternate screen and keep running headless.
                        if let Some(bytes) = compositor.clear_escape() {
                            let backend = terminal.backend_mut();
                            let _ = backend.write_all(&bytes);
                            let _ = backend.flush();
                        }
                        let _ = disable_raw_mode();
                        let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen);
                        window_hidden = true;
                        background_mode = true;
                        app.dirty = true;
                        tracing::info!("main window hidden in background mode (no kitty remote control)");
                    }
                } else {
                    app.toast("托盘图标不可用，无法隐藏主窗口", true);
                    app.dirty = true;
                }
            }

            if app.show_ui_requested {
                app.show_ui_requested = false;
                if window_hidden || background_mode {
                    if background_mode {
                        let _ = enable_raw_mode();
                        let _ = execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture);
                        background_mode = false;
                    } else {
                        let _ = window.show();
                    }
                    window_hidden = false;
                    tracing::info!("main window shown from tray/MPRIS");
                    // The terminal contents may be stale while hidden; repaint
                    // every cell and re-send kitty covers.
                    let _ = force_full_repaint(&mut terminal);
                    force_cover_reemit = true;
                    app.dirty = true;
                } else {
                    // Already visible: bring the window to the foreground.
                    let _ = window.show();
                }
            }

            if app.quit || app.restart_requested {
                break;
            }
            if !window_hidden && !background_mode && (app.dirty || got) {
                let overlay_sig = overlay_signature(&app);
                if overlay_sig != last_overlay_sig {
                    last_overlay_sig = overlay_sig;
                    // Opening/closing/switching an overlay redraws every cell
                    // from scratch, avoiding stale box edges when CJK wide
                    // characters from the underlying page are replaced. A full
                    // clear also wipes Kitty images, so force the compositor to
                    // re-send every placement even when a cover's key/geometry is
                    // unchanged (e.g. previewing a song then playing that same song).
                    // Dynamic MD3 theme changes (e.g. when switching songs) only
                    // recolour cells via ratatui's incremental diff: do NOT issue
                    // Clear(All)/force a full repaint there, otherwise the screen
                    // visibly flashes on every track change.
                    let _ = force_full_repaint(&mut terminal);
                    force_cover_reemit = true;
                }
                terminal.draw(|frame| crate::ui::render(frame, &mut app)).map_err(|e| format!("绘制失败: {e}"))?;
                if force_cover_reemit {
                    force_cover_reemit = false;
                    if let Some(bytes) = compositor.invalidate() {
                        let backend = terminal.backend_mut();
                        let _ = backend.write_all(&bytes);
                        let _ = backend.flush();
                    }
                }
                let desired = app.cover_plans.clone();
                if let Some(bytes) = compositor.sync(&desired) {
                    let backend = terminal.backend_mut();
                    let _ = backend.write_all(&bytes);
                    let _ = backend.flush();
                }
                app.dirty = false;
            }
        }
        Ok(())
    })();

    // Clear any Kitty image before restoring the terminal (unless the
    // alternate screen was already left in headless fallback mode).
    if !background_mode {
        if let Some(bytes) = compositor.clear_escape() {
            let backend = terminal.backend_mut();
            let _ = backend.write_all(&bytes);
            let _ = backend.flush();
        }
    }
    app.persist_player();
    app.save_config();

    // Give the audio thread a chance to stop mpv cleanly.
    app.audio.send(crate::audio::AudioCmd::Shutdown);
    std::thread::sleep(Duration::from_millis(40));

    drop(terminal);
    result?;
    Ok(if app.restart_requested { RunExit::Restart } else { RunExit::Quit })
}
