//! Debug helper: render a few screens into ratatui's TestBackend and print them.
//! Usage: cargo run --example dump_screens -- [width] [height]

use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::backend::TestBackend;
use ratatui::Terminal;

use kugou_tui::app::*;
use kugou_tui::audio::mock::MockAudioBackend;
use kugou_tui::audio::spawn_audio_backend;
use kugou_tui::config::{Config, CoverProtocol, NavMode, Paths};
use kugou_tui::providers::mock::MockProvider;
use kugou_tui::storage::SqliteStorage;
use kugou_tui::ui;

fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
    let buf = terminal.backend().buffer();
    let area = *buf.area();
    let cells = buf.content();
    let w = area.width as usize;
    let mut out = String::new();
    for y in 0..area.height as usize {
        let mut x = 0;
        while x < w {
            let sym = cells[y * w + x].symbol();
            out.push_str(sym);
            x += unicode_width::UnicodeWidthStr::width(sym).max(1);
        }
        out.push('\n');
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let width: u16 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(80);
    let height: u16 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(24);
    let tmp = std::env::temp_dir().join(format!("kgm-dump-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let paths = Paths { config_file: tmp.join("config.toml"), data_dir: tmp.join("data"), cache_dir: tmp.join("cache") };
    let store = Arc::new(SqliteStorage::open_in_memory().unwrap());
    let provider = Arc::new(MockProvider::new(tmp.join("audio")));
    let (tx, rx) = mpsc::channel::<Msg>();
    let mut cfg = Config::default();
    cfg.ui.cover_protocol = match std::env::var("DUMP_PROTO").unwrap_or_default().as_str() {
        "halfblock" => CoverProtocol::Halfblock,
        "ascii" => CoverProtocol::Ascii,
        "kitty" => CoverProtocol::Kitty,
        _ => CoverProtocol::Tile,
    };
    if std::env::var("DUMP_NAV").map(|v| v == "arrows").unwrap_or(false) {
        cfg.ui.nav_mode = NavMode::Arrows;
    }
    if std::env::var("DUMP_THEME").is_ok() {
        cfg.ui.follow_cover_theme = true;
        cfg.ui.theme = "cover".into();
    }
    if let Ok(style) = std::env::var("DUMP_VIZ_STYLE") {
        cfg.visualizer.style = style;
    }
    let tx2 = tx.clone();
    let audio = spawn_audio_backend(MockAudioBackend::new(), move |ev| {
        let _ = tx2.send(Msg::Audio(ev));
    });
    let mut app = App::new(cfg, paths, provider, store, audio, ResolvedAudio::Mock, "Mock 模拟".into(), true, tx, None);

    let pump = |app: &mut App, ms: u64| {
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            if let Ok(msg) = rx.recv_timeout((deadline - now).min(Duration::from_millis(10))) {
                app.update(msg);
            }
        }
    };
    let render = |app: &mut App| -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| ui::render(f, app)).unwrap();
        buffer_text(&terminal)
    };

    let which = std::env::var("DUMP_SCREEN").unwrap_or_else(|_| "home".into());
    match which.as_str() {
        "home" => {
            println!("{}", render(&mut app));
        }
        "nowplaying" => {
            let song = std::env::var("DUMP_SONG").unwrap_or_else(|_| "s01".into());
            if song == "s01" {
                app.play_songs(vec!["s01".into(), "s02".into()], 0, 0);
            } else {
                app.play_songs(vec![song.clone()], 0, 0);
            }
            pump(&mut app, 450);
            app.navigate(Route::NowPlaying);
            if std::env::var("DUMP_SEEK").is_ok() {
                app.player.position_ms = 13_500;
            }
            if let Ok(ms) = std::env::var("DUMP_SEEK_MS").and_then(|v| v.parse::<u64>().map_err(|_| std::env::VarError::NotPresent)) {
                let eff = app.player.seek(ms);
                app.apply_effects(eff);
                pump(&mut app, 40);
            }
            if std::env::var("DUMP_VIZ").is_ok() {
                app.toggle_visualizer();
                pump(&mut app, 150);
            }
            pump(&mut app, 80);
            println!("{}", render(&mut app));
        }
        "search" => {
            app.navigate(Route::Search);
            app.search.input = "夜航".into();
            app.search.cursor = 2;
            app.search.editing = false;
            app.execute_search(true);
            pump(&mut app, 300);
            app.search.sel = 0;
            println!("{}", render(&mut app));
        }
        "add" => {
            app.play_songs(vec!["s01".into()], 0, 0);
            pump(&mut app, 350);
            app.library.create_playlist("深夜电台", "陪我入睡", &["夜晚".into()], None, app.store.as_ref()).unwrap();
            app.open_add_to_playlist();
            println!("{}", render(&mut app));
        }
        "help" => {
            app.open_help();
            println!("{}", render(&mut app));
        }
        "queue" => {
            app.play_songs(vec!["s01".into(), "s02".into(), "s03".into()], 0, 0);
            pump(&mut app, 350);
            app.toggle_queue_drawer();
            println!("{}", render(&mut app));
        }
        "editor" => {
            app.open_playlist_editor(None, None);
            println!("{}", render(&mut app));
        }
        other => println!("unknown screen {other}"),
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
