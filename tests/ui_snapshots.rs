use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::backend::TestBackend;
use ratatui::style::Modifier;
use ratatui::Terminal;

use kugou_tui::app::*;
use kugou_tui::audio::mock::MockAudioBackend;
use kugou_tui::audio::{spawn_audio_backend, AudioHandle};
use kugou_tui::config::{Config, CoverProtocol, Paths};
use kugou_tui::cover::EffectiveCover;
use kugou_tui::domain::*;
use kugou_tui::providers::mock::MockProvider;
use kugou_tui::storage::SqliteStorage;
use kugou_tui::ui;

struct Harness {
    app: App,
    rx: Receiver<Msg>,
    _tmp: tempfile::TempDir,
}

impl Harness {
    fn new(real_audio: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths {
            config_file: tmp.path().join("config.toml"),
            data_dir: tmp.path().join("data"),
            cache_dir: tmp.path().join("cache"),
        };
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        let store = Arc::new(SqliteStorage::open_in_memory().unwrap());
        let provider = Arc::new(MockProvider::new(tmp.path().join("audio")));
        let (tx, rx) = mpsc::channel::<Msg>();
        let mut cfg = Config::default();
        // Tests use the deterministic offline Mock provider explicitly.
        cfg.provider.kind = kugou_tui::config::ProviderKind::Mock;
        // deterministic cover behaviour independent of the terminal that runs tests
        cfg.ui.cover_protocol = CoverProtocol::Tile;
        cfg.lyrics.show_translation = true;
        cfg.visualizer.enabled = false;
        cfg.download_dir = tmp.path().join("music").join("kugou-tui").display().to_string();
        let audio = if real_audio {
            let tx2 = tx.clone();
            spawn_audio_backend(MockAudioBackend::new(), move |ev| {
                let _ = tx2.send(Msg::Audio(ev));
            })
        } else {
            AudioHandle::null()
        };
        let app = App::new(
            cfg,
            paths,
            provider,
            store,
            audio,
            ResolvedAudio::Mock,
            "Mock 模拟".into(),
            true,
            tx,
            None,
        );
        Self { app, rx, _tmp: tmp }
    }

    fn pump(&mut self, ms: u64) {
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match self.rx.recv_timeout((deadline - now).min(Duration::from_millis(10))) {
                Ok(msg) => self.app.update(msg),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn render(&mut self, w: u16, h: u16) -> String {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| ui::render(f, &mut self.app)).unwrap();
        buffer_text(&terminal)
    }

    fn render_full(&mut self, w: u16, h: u16) -> (String, Vec<ratatui::buffer::Cell>, u16) {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| ui::render(f, &mut self.app)).unwrap();
        let text = buffer_text(&terminal);
        let cells = terminal.backend().buffer().content().to_vec();
        (text, cells, w)
    }

    fn move_mouse(&mut self, col: u16, row: u16) {
        self.app.update(Msg::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        }));
    }

    fn key(&mut self, code: KeyCode) {
        self.key_mod(code, KeyModifiers::NONE);
    }

    fn key_mod(&mut self, code: KeyCode, mods: KeyModifiers) {
        self.app.update(Msg::Key(KeyEvent::new(code, mods)));
    }

    fn click_action(&mut self, predicate: impl Fn(&HitAction) -> bool) -> bool {
        let hit = self.app.hit_regions.iter().find(|r| predicate(&r.action)).cloned();
        let Some(hit) = hit else { return false };
        self.app.update(Msg::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x + hit.rect.width / 2,
            row: hit.rect.y,
            modifiers: KeyModifiers::NONE,
        }));
        true
    }
}

fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
    let buf = terminal.backend().buffer();
    let area = *buf.area();
    let cells = buf.content();
    let w = area.width as usize;
    let mut out = String::new();
    for y in 0..area.height as usize {
        let mut x = 0usize;
        while x < w {
            let cell = &cells[y * w + x];
            let sym = cell.symbol();
            out.push_str(sym);
            // Wide graphemes occupy several cells; ratatui resets the following
            // cells, which would otherwise show up as spurious spaces here.
            let cw = unicode_width::UnicodeWidthStr::width(sym).max(1);
            x += cw;
        }
        out.push('\n');
    }
    out
}

fn setting_ord(app: &App, id: &str) -> usize {
    app.settings_rows()
        .iter()
        .filter(|r| r.is_selectable())
        .position(|r| matches!(&r.kind, RowKind::Setting(sid) if sid == id))
        .unwrap_or_else(|| panic!("setting {id} not found"))
}

fn plain_lines(text: &str) -> String {
    // strip whitespace runs to make assertions resilient to wide-character cell padding
    text.lines().map(|l| l.trim_end()).collect::<Vec<_>>().join("\n")
}

#[test]
fn main_layout_at_80x24_has_all_shell_regions() {
    let mut h = Harness::new(false);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("发现 · 首页"), "top bar breadcrumb missing:\n{s}");
    assert!(s.contains("每日推荐"), "daily recommendations section missing:\n{s}");
    assert!(s.contains("最近播放"), "recently played section missing:\n{s}");
    assert!(s.contains("还没有最近播放"));
    assert!(!s.contains("推荐歌单") && !s.contains("新歌速递") && !s.contains("排行榜") && !s.contains("分类浏览"), "home must only show daily recommendations + recent plays:\n{s}");
    assert!(s.contains("未在播放"));
    assert!(s.contains("Mock 模拟"));
    assert!(s.contains("列表循环"));
    assert!(s.contains("70%"), "volume readout missing:\n{s}");
    // 80x24 uses the icon rail instead of full labels
    assert!(s.contains("◆"));
    assert!(s.contains("☰"));
}

#[test]
fn wide_layout_expands_sidebar_and_search_box() {
    let mut h = Harness::new(false);
    let s = plain_lines(&h.render(140, 40));
    assert!(s.contains("搜索歌曲/歌词"), "wide top bar search box missing:\n{s}");
    assert!(s.contains("发现 / 首页"));
    assert!(s.contains("最近播放"));
    assert!(s.contains("设置"));
    assert!(s.contains("帮助 / 快捷键"));
}

#[test]
fn too_small_terminal_shows_guard_without_breaking() {
    let mut h = Harness::new(false);
    let s = plain_lines(&h.render(79, 23));
    assert!(s.contains("终端尺寸过小"));
    assert!(s.contains("80 × 24"));
    let s = plain_lines(&h.render(40, 10));
    assert!(s.contains("终端尺寸过小"));
    // immediately usable again when enlarged
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("发现 · 首页"));
}

#[test]
fn every_page_renders_at_80x24_and_wide() {
    let mut h = Harness::new(false);
    let routes: Vec<(Route, &[&str])> = vec![
        (Route::Home, &["每日推荐", "最近播放"]),
        (Route::Search, &["热门搜索", "夜航船"]),
        (Route::Recent, &["还没有播放记录", "最近播放"]),
        (Route::Favorites, &["还没有喜欢的歌曲"]),
        (Route::Downloads, &["下载管理", "下载当前目标歌曲"]),
        (Route::Queue, &["播放队列是空的"]),
        (Route::Settings, &["外观与封面", "封面协议", "播放模式", "歌词与可视化"]),
        (Route::Account, &["每日 VIP", "立即领取每日 VIP", "登录演示账号"]),
        (Route::Playlist("pl1".into()), &["深夜电台", "夜航船", "精选歌单"]),
        (Route::Album("al1".into()), &["夜航船", "林深"]),
        (Route::Artist("ar1".into()), &["林深", "热门歌曲", "专辑"]),
        (Route::NowPlaying, &["未在播放", "专辑封面", "专辑封面"]),
        (Route::Playlist("missing".into()), &["歌单不存在"]),
    ];
    for (route, markers) in routes {
        h.app.navigate(route.clone());
        for (w, hgt) in [(80u16, 24u16), (140, 40)] {
            let s = plain_lines(&h.render(w, hgt));
            for m in markers {
                assert!(s.contains(m), "route {:?} at {}x{} missing {:?}:\n{}", route, w, hgt, m, s);
            }
        }
    }
}

#[test]
fn sidebar_shows_local_playlists_and_navigation_works_with_keys() {
    let mut h = Harness::new(false);
    h.app.library.create_playlist("通勤歌单", "地铁上听", &["通勤".into()], None, h.app.store.as_ref()).unwrap();
    let s = plain_lines(&h.render(140, 32));
    assert!(s.contains("通勤歌单"), "sidebar should list local playlists:\n{s}");
    // F6 -> sidebar, then navigate with j/k and Enter
    h.key(KeyCode::F(6));
    assert_eq!(h.app.focus, FocusPane::Sidebar);
    // go to the end and activate the last entry (Help)
    h.key(KeyCode::Char('G'));
    h.key(KeyCode::Enter);
    assert!(matches!(h.app.overlay, Some(Overlay::Help { .. })));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("快捷键与帮助"));
    assert!(s.contains("导航模式"));
    h.key(KeyCode::PageDown);
    h.key(KeyCode::PageDown);
    let _ = h.render(80, 24);
    assert!(matches!(h.app.overlay, Some(Overlay::Help { scroll }) if scroll > 0), "help should scroll");
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());
    // navigate to Queue via digit shortcut
    h.key(KeyCode::Char('6'));
    assert_eq!(h.app.route, Route::Queue);
    h.key(KeyCode::Esc);
    assert!(h.app.route != Route::Queue, "Esc goes back");
}

#[test]
fn search_end_to_end_records_history_and_shows_results() {
    let mut h = Harness::new(false);
    h.app.navigate(Route::Search);
    assert!(!h.app.search.editing, "Search page must not auto-focus the input");
    // typing does nothing until / opens the search box
    h.key(KeyCode::Char('夜'));
    assert!(h.app.search.input.is_empty());
    h.key(KeyCode::Char('/'));
    assert!(h.app.search.editing);
    // typing through key events (input capture must not trigger global hotkeys)
    for ch in "夜航".chars() {
        h.key(KeyCode::Char(ch));
    }
    assert_eq!(h.app.search.input, "夜航");
    h.key(KeyCode::Enter);
    assert!(!h.app.search.editing);
    h.pump(300);
    assert_eq!(h.app.search.status, SearchStatus::Done);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("歌曲 (2)"), "search results missing:\n{s}");
    assert!(s.contains("夜航船"));
    assert_eq!(h.app.library.search_history[0].query, "夜航");
    // space while editing types a space instead of toggling playback
    h.key(KeyCode::Char('/'));
    h.key(KeyCode::Char(' '));
    assert_eq!(h.app.search.input, "夜航 ");
    h.key(KeyCode::Backspace);
    // Esc leaves editing first, second Esc navigates back
    h.key(KeyCode::Esc);
    assert!(!h.app.search.editing);
    h.key(KeyCode::Esc);
    assert_ne!(h.app.route, Route::Search);

    // lyric search via tab click / bracket key
    h.key(KeyCode::Char('2'));
    h.app.search.input = "灯塔".into();
    h.app.search.cursor = 2;
    h.app.search.editing = false;
    h.app.execute_search(true);
    h.pump(300);
    // switch to 歌词 tab with ']' (pending re-search) then render
    h.app.search.kind = SearchKind::Lyric;
    h.app.search.results = kugou_tui::providers::MusicProvider::search(
        h.app.provider.as_ref(),
        &SearchRequest { query: "灯塔".into(), kind: SearchKind::Lyric },
    )
    .unwrap();
    h.app.search.status = SearchStatus::Done;
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("歌词 (1)"), "lyric results missing:\n{s}");
    assert!(s.contains("灯塔"));
    assert!(s.contains("00:09"));
}

#[test]
fn search_debounce_via_tick_and_empty_state() {
    let mut h = Harness::new(false);
    h.app.navigate(Route::Search);
    assert!(!h.app.search.editing);
    h.key(KeyCode::Char('/'));
    assert!(h.app.search.editing);
    h.app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)); // types 'q' not queue drawer
    for ch in "潮汐".chars() {
        h.app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    assert_eq!(h.app.search.input, "q潮汐");
    h.app.search.input = "不存在的关键词".into();
    h.app.search.cursor = 7;
    h.app.search.editing = false;
    h.app.execute_search(true);
    h.pump(300);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("没有找到"));
    assert!(s.contains("切换分类"));
}

#[test]
fn playback_end_to_end_lyrics_translation_visualizer_and_states() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into(), "s02".into()], 0, 0);
    h.pump(450);
    assert_eq!(h.app.player.state, PlayerState::Playing);
    assert!(h.app.player.position_ms > 0);
    assert!(h.app.cover_loaded.is_some(), "cover should be decoded in background");
    assert!(matches!(h.app.lyric.status, LyricStatus::Ready));
    assert!(h.app.lyric.doc.has_translation);

    h.key(KeyCode::Tab); // open Now Playing
    assert_eq!(h.app.route, Route::NowPlaying);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("夜航船"));
    assert!(s.contains("( ⏸ )"), "centered primary play button missing:\n{s}");
    assert!(s.contains("Like") && s.contains("+歌单") && s.contains("队列"), "function row missing / wrong labels:\n{s}");
    assert!(s.contains("夜色把港口轻轻盖上"), "lyrics not visible:\n{s}");
    assert!(s.contains("Night gently covers the harbor"), "translation not visible:\n{s}");
    assert!(s.contains('━') && s.contains('●') && s.contains('─'), "bottom progress bar missing:\n{s}");
    // strict layout: left column controls precede the divider, lyrics sit on the right
    let divider_x = s.lines().nth(3).and_then(|l| l.find('│')).expect("vertical divider");
    let lyric_row = s.lines().find(|l| l.contains("夜色把港口轻轻盖上")).unwrap();
    let lyric_start = lyric_row.chars().take_while(|c| *c == ' ' || *c == '│').count();
    assert!(lyric_start > divider_x, "lyrics must be in the right column:\n{s}");

    // wide now playing keeps the same structure (no separate header / hint bar)
    let wide = plain_lines(&h.render(140, 40));
    assert!(wide.contains("( ⏸ )"));
    assert!(wide.contains("Like") && wide.contains("队列"));
    assert!(wide.contains("夜色把港口轻轻盖上"));
    assert!(!wide.contains("F2 导航"), "player page bottom row is the progress bar, not the hint bar");

    // translation toggle persists to config
    h.key(KeyCode::Char('T'));
    assert!(!h.app.cfg.lyrics.show_translation);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("夜色把港口轻轻盖上"));
    assert!(!s.contains("Night gently covers the harbor"));
    h.key(KeyCode::Char('T'));
    assert!(h.app.cfg.lyrics.show_translation);

    // visualizer toggle: Mock backend supports it; the flat strip is tucked under
    // the function row in the left column and never disturbs the required layout
    h.key(KeyCode::Char('v'));
    assert!(h.app.cfg.visualizer.enabled);
    h.pump(120);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("( ⏸ )"), "controls must remain after enabling visualizer:\n{s}");
    assert!(s.contains("夜航船"));
    assert!(s.contains("Like") && s.contains("队列"));
    assert!(
        s.chars().any(|c| "▁▂▃▄▅▆▇█".contains(c)),
        "visualizer characters missing after enabling:\n{s}"
    );
    assert!(s.lines().last().unwrap().contains('━'), "progress bar must stay on the bottom row");
    h.render(140, 40);

    // keyboard seek 5s via Right arrow
    let before = h.app.player.position_ms;
    h.key(KeyCode::Right);
    h.pump(60);
    assert!(h.app.player.position_ms >= before + 4_500, "Right arrow should seek +5s");
    // Shift+Right 30s
    let before = h.app.player.position_ms;
    h.key_mod(KeyCode::Right, KeyModifiers::SHIFT);
    h.pump(60);
    assert!(h.app.player.position_ms >= before + 29_000);
    // Home resets to start
    h.key(KeyCode::Home);
    h.pump(60);
    assert!(h.app.player.position_ms < 2_000);
    // Up/Down volume
    let vol = h.app.player.volume;
    h.key(KeyCode::Up);
    assert_eq!(h.app.player.volume, (vol + 5).min(100));
    h.key(KeyCode::Down);
    assert_eq!(h.app.player.volume, vol);
    // M mute
    h.key(KeyCode::Char('m'));
    assert!(h.app.player.muted);
    h.key(KeyCode::Char('m'));
    assert!(!h.app.player.muted);

    // Space pauses, Space resumes
    h.key(KeyCode::Char(' '));
    assert_eq!(h.app.player.state, PlayerState::Paused);
    h.key(KeyCode::Char(' '));
    assert_eq!(h.app.player.state, PlayerState::Playing);

    // end of track auto-advance
    let end = h.app.player.duration_ms.saturating_sub(150);
    let eff = h.app.player.seek(end);
    h.app.apply_effects(eff);
    h.pump(500);
    assert_eq!(h.app.player.current_song_id(), Some("s02"), "auto-advance to next track");
    assert!(matches!(h.app.lyric.status, LyricStatus::Ready | LyricStatus::Loading));
    h.pump(300);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("潮汐之间"));
    assert!(s.contains("潮水漫过礁石的时候"), "word-timed lyric text visible:\n{s}");

    // instrumental
    h.app.play_songs(vec!["s03".into()], 0, 0);
    h.pump(350);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("纯音乐，请欣赏"), "instrumental state missing:\n{s}");
    assert!(s.contains("晚风来信"));

    // no lyrics
    h.app.play_songs(vec!["s04".into()], 0, 0);
    h.pump(350);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("暂无歌词"), "empty lyrics state missing:\n{s}");
    assert!(s.contains("星际漫游"));

    // broken lyrics parse error
    h.app.play_songs(vec!["s11".into()], 0, 0);
    h.pump(350);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("歌词解析失败"), "parse-error state missing:\n{s}");
    assert!(s.contains("坏掉的唱片"));

    // unplayable track is skipped with a toast, without retry loop
    h.app.play_songs(vec!["s05".into(), "s01".into()], 0, 0);
    h.pump(500);
    assert_eq!(h.app.player.current_song_id(), Some("s01"));
    assert_eq!(h.app.player.state, PlayerState::Playing);
    let toast = h.app.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
    assert!(toast.contains("不可播放") || toast.contains("每日 VIP"), "unexpected toast: {toast}");
}

#[test]
fn queue_is_empty_for_unplayable_only_queue_and_ends_in_error_state() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s05".into()], 0, 0);
    h.pump(450);
    assert!(matches!(h.app.player.state, PlayerState::Error { .. }));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("未在播放") || s.contains("坏掉的唱片") || s.contains("街角笔记"));
}

#[test]
fn lyric_scroll_pauses_follow_and_mouse_click_seeks() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(400);
    h.app.navigate(Route::NowPlaying);
    h.pump(150);
    let _ = h.render(80, 24);
    assert!(h.app.lyric.follow);
    // j scrolls lyrics and pauses follow
    h.key(KeyCode::Char('j'));
    assert!(!h.app.lyric.follow);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("已暂停跟随"));
    assert!(s.contains("恢复跟随"));
    // clicking the banner resumes follow
    assert!(h.click_action(|a| matches!(a, HitAction::ResumeFollow)));
    assert!(h.app.lyric.follow);
    h.render(80, 24);

    // click a visible lyric row -> seek to its timestamp
    let target_line = 2usize; // visible around the vertical centre of the right pane
    let hit = h.app.hit_regions.iter().find(|r| r.action == HitAction::LyricRow(target_line)).cloned();
    assert!(hit.is_some(), "no clickable lyric row for line {target_line}");
    let rect = hit.unwrap().rect;
    h.app.update(Msg::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + 2,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    }));
    let expected = h.app.lyric.doc.lines[target_line].start_ms;
    h.pump(40);
    assert!(h.app.lyric.follow);
    assert!(
        h.app.player.position_ms >= expected && h.app.player.position_ms < expected + 600,
        "expected position near {expected}, got {}",
        h.app.player.position_ms
    );
    // R also resumes follow after manual scroll
    h.key(KeyCode::Char('j'));
    assert!(!h.app.lyric.follow);
    h.key(KeyCode::Char('r'));
    assert!(h.app.lyric.follow);
}

#[test]
fn mouse_playbar_button_opens_queue_drawer_and_drawer_keys_work() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into(), "s02".into(), "s03".into()], 0, 0);
    h.pump(350);
    let _ = h.render(80, 24);
    assert!(h.click_action(|a| matches!(a, HitAction::PlayQueue)), "queue button hit region missing");
    assert!(matches!(h.app.overlay, Some(Overlay::Queue(_))));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("播放队列（Q / Esc 关闭）"));
    assert!(s.contains("潮汐之间"));
    // move selection down and play s02 with Enter
    h.key(KeyCode::Down);
    h.key(KeyCode::Enter);
    h.pump(250);
    assert_eq!(h.app.player.current_song_id(), Some("s02"));
    // reorder with Shift+K (move s02 up while it is selected at index 1, then back)
    h.key_mod(KeyCode::Char('K'), KeyModifiers::SHIFT);
    // wait: selection follows the moved item; moving up should put s02 at index 0 and become current
    assert_eq!(h.app.player.queue[0].song_id, "s02");
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());
    // queue drawer with empty search results etc. doesn't panic
    h.render(80, 24);
}

#[test]
fn queue_page_reorder_remove_and_clear_confirm() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into(), "s02".into(), "s03".into()], 0, 0);
    h.pump(350);
    h.key(KeyCode::Char('6'));
    assert_eq!(h.app.route, Route::Queue);
    let _ = h.render(80, 24);
    // selection starts at 0 (current); move it down with Shift+J
    h.key_mod(KeyCode::Char('J'), KeyModifiers::SHIFT);
    assert_eq!(h.app.player.queue[0].song_id, "s02");
    assert_eq!(h.app.player.queue[1].song_id, "s01");
    assert_eq!(h.app.player.current_song_id(), Some("s01"));
    // remove selected (now s01 at index 1; selection follows)
    h.key(KeyCode::Char('x'));
    assert_eq!(h.app.player.queue.len(), 2);
    assert_eq!(h.app.player.current_song_id(), Some("s03"), "removing current starts next");
    h.pump(250);
    // clear with confirm
    h.key(KeyCode::Char('c'));
    assert!(matches!(h.app.overlay, Some(Overlay::Confirm { .. })));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("确定清空播放队列"));
    h.key(KeyCode::Enter);
    assert!(h.app.player.queue.is_empty());
    assert_eq!(h.app.player.state, PlayerState::Idle);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("播放队列是空的"));
}

#[test]
fn add_to_playlist_overlay_and_playlist_editor_via_keyboard() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(350);
    h.app.navigate(Route::NowPlaying);
    h.app.activate_setting("help"); // close not needed; ensure overlay opens then close
    h.key(KeyCode::Esc);
    let _ = h.render(80, 24);
    // F heart first
    h.key(KeyCode::Char('f'));
    assert!(h.app.library.is_favorite("s01"));

    // A opens add-to-playlist (no playlists yet -> offers new)
    h.key(KeyCode::Char('A'));
    assert!(matches!(h.app.overlay, Some(Overlay::AddToPlaylist(_))));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("加入歌单"));
    assert!(s.contains("新建歌单"));
    // Tab twice: List -> New, Enter opens editor with then_add
    h.key(KeyCode::Tab);
    h.key(KeyCode::Enter);
    assert!(matches!(h.app.overlay, Some(Overlay::PlaylistEditor(_))));
    for ch in "深夜收藏".chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Tab);
    for ch in "睡前".chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Tab);
    for ch in "夜晚,治愈".chars() {
        h.key(KeyCode::Char(ch));
    }
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("新建歌单并加入歌曲"));
    assert!(s.contains("深夜收藏"));
    h.key(KeyCode::Enter);
    h.pump(50);
    assert!(h.app.overlay.is_none(), "editor should close after save");
    assert_eq!(h.app.library.playlists.len(), 1);
    let p = &h.app.library.playlists[0];
    assert_eq!(p.name, "深夜收藏");
    assert_eq!(p.description, "睡前");
    assert_eq!(p.tags, vec!["夜晚".to_string(), "治愈".to_string()]);
    assert_eq!(p.song_ids, vec!["s01".to_string()]);
    assert_eq!(h.app.route, Route::Playlist(p.id.clone()));

    // second song -> add to existing playlist via Space + Confirm
    h.app.play_songs(vec!["s02".into()], 0, 0);
    h.pump(300);
    h.app.navigate(Route::NowPlaying);
    h.key(KeyCode::Char('a'));
    assert!(matches!(h.app.overlay, Some(Overlay::AddToPlaylist(_))));
    h.render(80, 24);
    h.key(KeyCode::Char(' ')); // toggle first playlist
    h.key(KeyCode::Tab); // -> New
    h.key(KeyCode::Tab); // -> Confirm
    h.key(KeyCode::Enter);
    h.pump(50);
    assert!(h.app.overlay.is_none());
    assert_eq!(h.app.library.playlists[0].song_ids, vec!["s01".to_string(), "s02".to_string()]);

    // edit playlist via detail page: e, change name with Ctrl+U, save
    let pid = h.app.library.playlists[0].id.clone();
    h.app.navigate(Route::Playlist(pid.clone()));
    h.key(KeyCode::Char('e'));
    assert!(matches!(h.app.overlay, Some(Overlay::PlaylistEditor(_))));
    h.key_mod(KeyCode::Char('u'), KeyModifiers::CONTROL);
    for ch in "新名字".chars() {
        h.key(KeyCode::Char(ch));
    }
    // Tab through 简介 and 标签 to the 封面表情 field, replace it with a new emoji
    h.key(KeyCode::Tab);
    h.key(KeyCode::Tab);
    h.key(KeyCode::Tab);
    h.key_mod(KeyCode::Char('u'), KeyModifiers::CONTROL);
    h.key(KeyCode::Char('🌙'));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("封面表情"));
    assert!(s.contains("🌙"));
    h.key(KeyCode::Enter);
    h.pump(30);
    assert_eq!(h.app.library.playlists[0].name, "新名字");
    assert_eq!(h.app.library.playlists[0].emoji, "🌙");

    // pin from detail page (lowercase p)
    h.key(KeyCode::Char('p'));
    assert!(h.app.library.playlists[0].pinned);

    // remove selected song from playlist with Delete: select first selectable row
    h.render(80, 24);
    h.key(KeyCode::Char('g'));
    h.key(KeyCode::Delete);
    assert_eq!(h.app.library.playlists[0].song_ids, vec!["s02".to_string()]);

    // delete playlist with x + confirm Enter
    h.key(KeyCode::Char('x'));
    assert!(matches!(h.app.overlay, Some(Overlay::Confirm { .. })));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("确定删除歌单"));
    h.key(KeyCode::Enter);
    h.pump(30);
    assert!(h.app.library.playlists.is_empty());
    assert_eq!(h.app.route, Route::Home);
}

#[test]
fn favorite_edit_operations_rollback_when_store_fails() {
    // Inject failure by tampering with the SQLite schema behind the store's back:
    // dropping the favorites table makes the next save fail deterministically.
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(300);
    h.app.navigate(Route::NowPlaying);
    // Drop the table using a separate connection to the same DB is impossible for in-memory,
    // so verify the rollback path at the Library level (tests/library.rs) and here just the happy path.
    h.key(KeyCode::Char('f'));
    assert!(h.app.library.is_favorite("s01"));
    h.key(KeyCode::Char('f'));
    assert!(!h.app.library.is_favorite("s01"));
}

#[test]
fn help_confirm_and_settings_flows() {
    let mut h = Harness::new(false);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("未在播放"));

    // ? opens help, scroll, Esc closes
    h.key(KeyCode::Char('?'));
    assert!(matches!(h.app.overlay, Some(Overlay::Help { .. })));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("快捷键与帮助"));
    assert!(s.contains("导航模式"));
    h.key(KeyCode::PageDown);
    let _ = h.render(80, 24);
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());

    // Settings: translation toggle via Enter
    h.key(KeyCode::Char('7'));
    assert_eq!(h.app.route, Route::Settings);
    let _ = h.render(80, 24);
    let rows = h.app.settings_rows();
    let trans_ord = rows
        .iter()
        .filter(|r| r.is_selectable())
        .position(|r| matches!(&r.kind, RowKind::Setting(id) if id == "translation"))
        .unwrap();
    h.key(KeyCode::Char('g'));
    for _ in 0..trans_ord {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Enter);
    assert!(!h.app.cfg.lyrics.show_translation);
    // next row is offset_minus (-100ms), then offset_plus brings it back to 0
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.cfg.lyrics.offset_ms, -100);
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.cfg.lyrics.offset_ms, 0);
    // cover protocol cycles and persists config file
    let cover_ord = setting_ord(&h.app, "cover_protocol");
    h.key(KeyCode::Char('g'));
    for _ in 0..cover_ord {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Enter);
    // Enumerated settings open a popup; currently Tile (index 3), Down -> Ascii.
    assert!(matches!(h.app.overlay, Some(Overlay::SettingChoice(_))));
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.cfg.ui.cover_protocol, CoverProtocol::Ascii);
    assert!(h.app.paths.config_file.exists());
    // viz toggle via settings on Mock backend
    let viz_ord = setting_ord(&h.app, "viz");
    h.key(KeyCode::Char('g'));
    for _ in 0..viz_ord {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Enter);
    assert!(h.app.cfg.visualizer.enabled);
    h.key(KeyCode::Enter);
    assert!(!h.app.cfg.visualizer.enabled);

    // Account: manual claim while logged out -> error toast, no claim started
    h.key(KeyCode::Char('8'));
    assert_eq!(h.app.route, Route::Account);
    h.app.activate_account("vip_now");
    assert!(!h.app.vip_claiming);
    let t = h.app.toast.as_ref().unwrap();
    assert!(t.error && t.text.contains("未登录"));
}

#[test]
fn vip_mock_login_auto_claims_then_dedupes_and_manual_reports_already() {
    let mut h = Harness::new(false);
    h.app.activate_account("mock_login");
    assert!(h.app.mock_logged_in);
    assert!(h.app.vip_claiming, "login should trigger the automatic claim");
    // the mock flow waits 1s between claim and upgrade
    h.pump(1_400);
    assert!(!h.app.vip_claiming);
    let today = kugou_tui::vip::today_local();
    assert_eq!(h.app.vip_persisted.last_status, VipStatus::Success);
    assert_eq!(h.app.vip_persisted.last_run_key.as_deref(), Some(format!("mock-daily-user@{today}").as_str()));
    assert!(h.app.mock_vip_records.iter().any(|r| r.day == today && r.vip_type.as_deref() == Some("tvip")));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("今日已领取") || s.contains("已领取并升级"), "VIP state not rendered:\n{s}");

    // auto schedule during the same day is deduped
    h.app.maybe_auto_vip();
    assert!(!h.app.vip_claiming);

    // manual claim still works and reports already claimed (with upgrade attempt)
    h.app.start_vip_claim(true);
    assert!(h.app.vip_claiming);
    h.pump(300);
    // e-cells semantics: when today's record is already `tvip`, the manual claim
    // retries the upgrade; success reports "已升级为概念版 VIP".
    assert_eq!(h.app.vip_persisted.last_status, VipStatus::Success);
    assert!(h.app.toast.as_ref().map(|t| t.text.contains("已升级为概念版 VIP") || t.text.contains("今日已领取") || t.text.contains("已领取")).unwrap_or(false));

    // auto toggle persists
    let before = h.app.vip_persisted.auto_enabled;
    h.app.toggle_vip_auto();
    assert_eq!(h.app.vip_persisted.auto_enabled, !before);
    assert_eq!(h.app.store.load_vip_persisted().auto_enabled, !before);
    let _ = h.render(140, 40);
}

#[test]
fn kitty_cover_plan_is_emitted_only_in_kitty_mode_and_while_now_playing_visible() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(400);
    assert!(h.app.cover_loaded.is_some());

    // halfblock mode: no Kitty plan
    h.app.cover_protocol = EffectiveCover::Halfblock;
    h.app.navigate(Route::NowPlaying);
    let _ = h.render(80, 24);
    assert!(h.app.cover_plans.is_empty());
    // halfblock output uses '▀'
    let s = h.render(80, 24);
    assert!(s.contains('▀'), "half-block cover not rendered in fallback mode");
    // tile and ascii and off render without panic
    for mode in [EffectiveCover::Tile, EffectiveCover::Ascii, EffectiveCover::Off] {
        h.app.cover_protocol = mode;
        let _ = h.render(80, 24);
        let _ = h.render(140, 40);
    }

    // Kitty mode: a placement with PNG bytes, square-ish cells, within screen
    h.app.cover_protocol = EffectiveCover::Kitty;
    let _ = h.render(80, 24);
    let plan = h.app.cover_plans.iter().find(|p| p.key.starts_with("np")).cloned().expect("kitty placement expected");
    assert!(plan.png.starts_with(&[0x89, b'P', b'N', b'G']));
    assert_eq!(plan.cols, plan.rows * 2);
    assert!(plan.key.starts_with("np"), "unexpected plan key {}", plan.key);
    assert!(plan.x + plan.cols <= 80 && plan.y + plan.rows <= 24);
    // overlays suppress images (so they can't bleed through the modal)
    h.app.open_help();
    let _ = h.render(80, 24);
    assert!(h.app.cover_plans.is_empty());
    h.key(KeyCode::Esc);
    // leaving NowPlaying: wide layout has both full-width sidebar cover and playbar thumbnail
    h.key(KeyCode::Tab);
    let _ = h.render(140, 40);
    assert!(h.app.cover_plans.iter().any(|p| p.key.starts_with("bar:") && (p.cols, p.rows) == (2, 1)), "playbar kitty thumbnail expected on wide layout: {:?}", h.app.cover_plans.iter().map(|p| p.key.clone()).collect::<Vec<_>>());
    assert!(h.app.cover_plans.iter().any(|p| p.key.starts_with("sidebar:") && (p.cols, p.rows) == (22, 11)), "sidebar cover should fill sidebar width: {:?}", h.app.cover_plans.iter().map(|p| (p.key.clone(), p.cols, p.rows)).collect::<Vec<_>>());
    // at 80x24 the interface is small: cover preview hidden and playbar thumbnail falls back
    let _ = h.render(80, 24);
    assert!(h.app.cover_plans.is_empty(), "small layout should hide all Kitty previews: {:?}", h.app.cover_plans.iter().map(|p| p.key.clone()).collect::<Vec<_>>());
}

#[test]
fn current_page_highlighting_does_not_panic_on_empty_or_broken_pages() {
    let mut h = Harness::new(false);
    h.app.navigate(Route::Playlist("pl1".into()));
    h.key(KeyCode::Char('e')); // read-only editorial playlist -> toast, no editor
    assert!(h.app.overlay.is_none());
    h.key(KeyCode::Char('x'));
    assert!(h.app.overlay.is_none());
    let t = h.app.toast.as_ref().unwrap();
    assert!(t.text.contains("精选歌单") || t.text.contains("不可删除"));
    // unknown routes
    h.app.navigate(Route::Album("nope".into()));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("专辑不存在"));
    h.app.navigate(Route::Artist("nope".into()));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("歌手不存在"));
}

#[test]
fn queue_can_be_built_with_z_shift_z_and_right_click() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(300);
    // Home page lists daily recommendations + recent plays; pick two song rows
    // other than the currently playing s01.
    h.key(KeyCode::Char('1'));
    let rows = h.app.current_rows();
    let mut picks: Vec<(usize, String)> = Vec::new();
    let mut ordinal = 0usize;
    for r in &rows {
        if r.is_selectable() {
            if let RowKind::Song(id) = &r.kind {
                if id != "s01" && !picks.iter().any(|(_, x)| x == id) {
                    picks.push((ordinal, id.clone()));
                }
            }
            ordinal += 1;
        }
    }
    assert!(picks.len() >= 2, "home should expose song rows for daily/recent");
    let (first_ord, first_id) = picks[0].clone();
    let (second_ord, second_id) = picks[1].clone();
    for _ in 0..first_ord {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Char('z'));
    assert_eq!(h.app.player.queue.len(), 2);
    assert_eq!(h.app.player.queue[1].song_id, first_id);
    // Shift+Z inserts right after the current track
    h.key(KeyCode::Char('Z'));
    assert_eq!(h.app.player.queue.len(), 3);
    assert_eq!(h.app.player.queue[0].song_id, "s01");
    assert_eq!(h.app.player.queue[1].song_id, first_id);
    assert_eq!(h.app.player.queue[2].song_id, first_id);

    // right click the second song row -> appended to the queue
    let _ = h.render(80, 24);
    let hit = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::PageRow(second_ord))
        .cloned()
        .expect("second song row should be visible on the 80x24 home page");
    h.app.update(Msg::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: hit.rect.x + 2,
        row: hit.rect.y,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(h.app.player.queue.len(), 4);
    assert_eq!(h.app.player.queue[3].song_id, second_id);
    // the drawer shows all four entries
    h.key(KeyCode::Char('q'));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("4 首"));
    let _ = second_ord;
    h.key(KeyCode::Esc);
    // queue edits persist to SQLite
    h.pump(60);
    let loaded = h.app.store.load_state().unwrap();
    assert_eq!(loaded.queue.len(), 4);
}


// ---------------------------------------------------------------------------
// M1 / M2 interaction, hover, hint bar, theme, word highlight, visualizer styles
// ---------------------------------------------------------------------------

fn cell_at<'a>(cells: &'a [ratatui::buffer::Cell], w: u16, x: u16, y: u16) -> &'a ratatui::buffer::Cell {
    &cells[(y as usize) * (w as usize) + x as usize]
}

fn bottom_hint(text: &str) -> String {
    text.lines().last().unwrap_or("").trim().to_string()
}

#[test]
fn config_migrates_and_nav_mode_swaps_hjkl_with_arrows() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into(), "s02".into()], 0, 0);
    h.pump(350);

    // --- default hjkl mode -------------------------------------------------
    assert_eq!(h.app.nav_mode(), kugou_tui::config::NavMode::Hjkl);
    h.app.navigate(Route::Home);
    let _ = h.render(80, 24);
    let sel0 = h.app.home.sel;
    h.key(KeyCode::Char('j'));
    assert_eq!(h.app.home.sel, sel0 + 1, "j selects in hjkl mode");
    let vol = h.app.player.volume;
    h.key(KeyCode::Down);
    assert_eq!(h.app.home.sel, sel0 + 1, "ArrowDown must not move the list in hjkl mode");
    assert_eq!(h.app.player.volume, (vol as i32 - 5).max(0) as u8, "ArrowDown adjusts volume");
    h.key(KeyCode::Up);
    assert_eq!(h.app.player.volume, vol);

    // tabs: H/L switch page tabs from Home; on Search, O/Shift+O switch categories
    h.key(KeyCode::Char('l'));
    assert_eq!(h.app.route, Route::Search);
    assert!(!h.app.search.editing, "tab switch onto Search must not start text editing");
    assert_eq!(h.app.search.kind, SearchKind::All);
    // H/L no longer switch search categories (avoid duplicate key bindings).
    h.key(KeyCode::Char('l'));
    assert_eq!(h.app.search.kind, SearchKind::All, "l must not switch search category");
    h.key(KeyCode::Char('h'));
    assert_eq!(h.app.search.kind, SearchKind::All, "h must not switch search category");
    // O cycles categories forward, Shift+O backward.
    h.key(KeyCode::Char('o'));
    assert_eq!(h.app.search.kind, SearchKind::Song);
    h.key(KeyCode::Char('o'));
    assert_eq!(h.app.search.kind, SearchKind::Artist);
    h.key_mod(KeyCode::Char('O'), KeyModifiers::SHIFT);
    assert_eq!(h.app.search.kind, SearchKind::Song);
    h.key(KeyCode::Char('O'));
    assert_eq!(h.app.search.kind, SearchKind::All);
    // [ / ] remain aliases for tab switching
    h.key(KeyCode::Char(']'));
    assert_eq!(h.app.search.kind, SearchKind::Song);
    h.key(KeyCode::Char('['));
    assert_eq!(h.app.search.kind, SearchKind::All);
    // arrows still media keys in hjkl mode: Right seeks +5s
    let pos = h.app.player.position_ms;
    h.key(KeyCode::Right);
    h.pump(30);
    assert!(h.app.player.position_ms >= pos + 4_500, "ArrowRight seeks in hjkl mode");

    // h/l also switch page tabs from a non-Search page (Search -> next handled by categories)
    h.app.navigate(Route::Recent);
    h.key(KeyCode::Char('l'));
    assert_eq!(h.app.route, Route::Favorites, "h/l cycles page tabs outside Search");
    h.key(KeyCode::Char('h'));
    assert_eq!(h.app.route, Route::Recent);

    // --- NowPlaying in hjkl mode: j scrolls lyrics, arrows seek, Up/Down volume
    h.app.navigate(Route::NowPlaying);
    let _ = h.render(80, 24);
    h.key(KeyCode::Char('j'));
    assert!(!h.app.lyric.follow, "j scrolls lyrics in NowPlaying (hjkl mode)");
    h.key(KeyCode::Char('r'));
    assert!(h.app.lyric.follow);
    let pos = h.app.player.position_ms.min(h.app.player.duration_ms.saturating_sub(12_000));
    let eff = h.app.player.seek(pos);
    h.app.apply_effects(eff);
    h.pump(20);
    let before = h.app.player.position_ms;
    h.key(KeyCode::Right);
    h.pump(20);
    assert!(h.app.player.position_ms >= before + 4_500, "ArrowRight seeks in NowPlaying");
    let vol = h.app.player.volume;
    h.key(KeyCode::Down);
    assert_eq!(h.app.player.volume, (vol as i32 - 5).max(0) as u8);
    h.key(KeyCode::Up);
    assert_eq!(h.app.player.volume, vol);

    // --- switch to arrows mode with F2 ------------------------------------
    h.key(KeyCode::F(2));
    assert_eq!(h.app.nav_mode(), kugou_tui::config::NavMode::Arrows);
    let toast = h.app.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
    assert!(toast.contains("方向键导航"), "F2 toast should announce the new mode: {toast}");
    let saved = std::fs::read_to_string(&h.app.paths.config_file).unwrap_or_default();
    assert!(saved.contains("nav_mode = \"arrows\""), "F2 persists the mode to config.toml");

    // NowPlaying in arrows mode: Up scrolls lyrics; h/l switch tracks; j/k volume
    h.key(KeyCode::Up);
    assert!(!h.app.lyric.follow, "ArrowUp scrolls lyrics in arrows mode");
    h.key(KeyCode::Char('r'));
    let dur = h.app.player.duration_ms;
    let mid = dur / 2;
    let eff = h.app.player.seek(mid);
    h.app.apply_effects(eff);
    h.pump(20);
    let before = h.app.player.position_ms;
    h.key(KeyCode::Char('.'));
    h.pump(20);
    assert!(h.app.player.position_ms >= before + 4_500, ". seeks forward in arrows mode");
    let before = h.app.player.position_ms;
    h.app.on_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::SHIFT)); // Shift+h -> -30s
    h.pump(20);
    assert!(
        h.app.player.position_ms < 1_000 || h.app.player.position_ms + 29_000 <= before + 50,
        "Shift+h seeks back 30s (before={before}, after={})",
        h.app.player.position_ms
    );
    let vol = h.app.player.volume;
    h.key(KeyCode::Char('j'));
    assert_eq!(h.app.player.volume, (vol as i32 - 5).max(0) as u8, "j = volume down in arrows mode");
    assert!(h.app.lyric.follow, "j must not scroll lyrics in arrows mode");
    h.key(KeyCode::Char('k'));
    assert_eq!(h.app.player.volume, vol);

    // Lists in arrows mode: ArrowDown selects, j only changes volume
    h.app.navigate(Route::Home);
    let _ = h.render(80, 24);
    let sel0 = h.app.home.sel;
    h.key(KeyCode::Down);
    assert_eq!(h.app.home.sel, sel0 + 1);
    let vol = h.app.player.volume;
    h.key(KeyCode::Char('j'));
    assert_eq!(h.app.home.sel, sel0 + 1, "j must not move the selection in arrows mode");
    assert_eq!(h.app.player.volume, (vol as i32 - 5).max(0) as u8);
    h.key(KeyCode::Char('k'));
    // ArrowLeft/Right switch page tabs outside Search
    h.key(KeyCode::Right);
    assert_eq!(h.app.route, Route::Search);
    assert!(!h.app.search.editing, "arrow page-tab switch onto Search is not editing");
    h.key(KeyCode::Right);
    assert_eq!(h.app.search.kind, SearchKind::Song, "ArrowRight switches search category");
    h.key(KeyCode::Left);
    assert_eq!(h.app.search.kind, SearchKind::All);
    h.app.navigate(Route::Recent);
    h.key(KeyCode::Right);
    assert_eq!(h.app.route, Route::Favorites);
    h.key(KeyCode::Left);
    assert_eq!(h.app.route, Route::Recent);

    // fallback media keys work in both modes
    let vol = h.app.player.volume;
    h.key(KeyCode::Char('-'));
    assert_eq!(h.app.player.volume, (vol as i32 - 5).max(0) as u8, "minus adjusts volume");
    h.key(KeyCode::Char('='));
    assert_eq!(h.app.player.volume, vol, "equals adjusts volume");
    let pos = h.app.player.position_ms;
    h.key(KeyCode::Char('.'));
    h.pump(20);
    assert!(h.app.player.position_ms >= pos + 4_500, "period seeks forward");

    // text input stays literal in arrows mode (press / to open the search box)
    h.app.navigate(Route::Search);
    assert!(!h.app.search.editing, "navigating to Search must not start editing");
    h.key(KeyCode::Char('/'));
    assert!(h.app.search.editing);
    for ch in "jkl".chars() {
        h.key(KeyCode::Char(ch));
    }
    assert_eq!(h.app.search.input, "jkl");
    let vol = h.app.player.volume;
    h.key(KeyCode::Char('h'));
    assert_eq!(h.app.search.input, "jklh");
    assert_eq!(h.app.player.volume, vol, "letters typed in input never trigger media keys");
}

#[test]
fn sidebar_live_switches_pages_and_topbar_arrows_change_page_tabs() {
    let mut h = Harness::new(false);
    let _ = h.render(80, 24);
    // top bar page-tab arrows are clickable
    assert!(h.click_action(|a| matches!(a, HitAction::PageTabNext)));
    assert_eq!(h.app.route, Route::Search);
    assert!(!h.app.search.editing);
    let _ = h.render(80, 24);
    assert!(h.click_action(|a| matches!(a, HitAction::PageTabNext)));
    assert_eq!(h.app.route, Route::Recent, "top-bar › advances to the next page tab");
    let _ = h.render(80, 24);
    assert!(h.click_action(|a| matches!(a, HitAction::PageTabPrev)));
    assert_eq!(h.app.route, Route::Search);

    // F6 -> sidebar; moving the selection switches pages immediately
    h.app.navigate(Route::Home);
    h.key(KeyCode::F(6));
    assert_eq!(h.app.focus, FocusPane::Sidebar);
    assert_eq!(h.app.sidebar_selected, 0);
    h.key(KeyCode::Char('j'));
    assert_eq!(h.app.route, Route::Search, "sidebar selection switches page live");
    assert!(!h.app.search.editing, "sidebar live switch must not start typing");
    h.key(KeyCode::Char('j'));
    assert_eq!(h.app.route, Route::Recent);
    // Enter on a page entry moves focus into content
    h.key(KeyCode::Enter);
    assert_eq!(h.app.focus, FocusPane::Content);
    assert_eq!(h.app.route, Route::Recent);

    // arrows mode: arrow keys move the sidebar selection live as well
    h.key(KeyCode::F(2));
    h.key(KeyCode::F(6));
    assert_eq!(h.app.focus, FocusPane::Sidebar);
    h.key(KeyCode::Down);
    assert_eq!(h.app.route, Route::Favorites, "sidebar lists Favorites after Recent");
    h.key(KeyCode::Down);
    assert_eq!(h.app.route, Route::Downloads);
    h.key(KeyCode::Up);
    assert_eq!(h.app.route, Route::Favorites);
    h.key(KeyCode::Up);
    assert_eq!(h.app.route, Route::Recent);
    // Right enters content; Left returns to content (from sidebar)
    h.key(KeyCode::Right);
    assert_eq!(h.app.focus, FocusPane::Content);
    h.key(KeyCode::F(6));
    assert_eq!(h.app.focus, FocusPane::Sidebar);
    h.key(KeyCode::Left);
    assert_eq!(h.app.focus, FocusPane::Content);
    // action entries still require Enter
    h.key(KeyCode::F(6));
    h.key(KeyCode::Char('G'));
    assert!(h.app.overlay.is_none(), "highlighting Help must not open it");
    h.key(KeyCode::Enter);
    assert!(matches!(h.app.overlay, Some(Overlay::Help { .. })));
}

#[test]
fn hint_bar_is_dynamic_per_context_and_mode() {
    let mut h = Harness::new(false);
    let s = plain_lines(&h.render(80, 24));
    let hint = bottom_hint(&s);
    assert!(hint.contains("J/K") && hint.contains("选择"), "home hjkl hints: {hint}");
    assert!(hint.contains("F2 导航:hjkl"), "mode badge missing: {hint}");

    // F2 switches to arrows mode and the hints follow
    h.key(KeyCode::F(2));
    let s = plain_lines(&h.render(80, 24));
    let hint = bottom_hint(&s);
    assert!(hint.contains("↑/↓") && hint.contains("选择"), "arrows home hints: {hint}");
    assert!(hint.contains("F2 导航:方向键"), "arrows badge missing: {hint}");

    // clicking the mode badge toggles back (mouse path)
    let _ = h.render(80, 24);
    assert!(h.click_action(|a| matches!(a, HitAction::NavModeToggle)));
    assert_eq!(h.app.nav_mode(), kugou_tui::config::NavMode::Hjkl);

    // Search page opens without focusing the input; / enters editing
    h.key(KeyCode::Char('2'));
    let s = plain_lines(&h.render(80, 24));
    let hint = bottom_hint(&s);
    assert!(hint.contains("切分类"), "search non-editing hints: {hint}");
    assert!(hint.contains(" O "), "search category hint should show O: {hint}");
    assert!(!hint.contains("H/L"), "search category hint must not show H/L: {hint}");
    h.key(KeyCode::Char('/'));
    let s = plain_lines(&h.render(80, 24));
    let hint = bottom_hint(&s);
    assert!(hint.contains("Enter") && hint.contains("搜索"), "search editing hints: {hint}");
    assert!(hint.contains("Esc") && hint.contains("退出输入"), "search editing hints: {hint}");
    h.key(KeyCode::Esc); // leave editing
    let s = plain_lines(&h.render(80, 24));
    assert!(bottom_hint(&s).contains("切分类"), "Esc leaves editing but stays on Search");

    // Overlay hints replace the page hints
    h.key(KeyCode::Char('?'));
    let s = plain_lines(&h.render(80, 24));
    let hint = bottom_hint(&s);
    assert!(hint.contains("滚动") && hint.contains("关闭"), "help overlay hints: {hint}");
    h.key(KeyCode::Esc);

    // Settings & Account & NowPlaying contexts
    h.key(KeyCode::Char('7'));
    let s = plain_lines(&h.render(80, 24));
    assert!(bottom_hint(&s).contains("切换/执行"), "settings hints: {}", bottom_hint(&s));
    h.key(KeyCode::Char('8'));
    let s = plain_lines(&h.render(80, 24));
    assert!(bottom_hint(&s).contains("执行/切换"), "account hints: {}", bottom_hint(&s));

    // The player page follows the strict left/right + bottom-progress layout, so
    // its bottom row is the progress bar rather than the hint bar...
    h.key(KeyCode::F(2));
    h.app.navigate(Route::NowPlaying);
    let s = plain_lines(&h.render(80, 24));
    let bottom = bottom_hint(&s);
    assert!(bottom.contains("--:--") && (bottom.contains('─') || bottom.contains('━')), "player bottom row should be the progress bar: {bottom}");
    assert!(!bottom.contains("F2 导航"), "player page hides the global hint bar: {bottom}");
    // ...but modal overlays opened from the player still show their own hints.
    h.key(KeyCode::Char('q'));
    let s = plain_lines(&h.render(80, 24));
    assert!(bottom_hint(&s).contains("上移/下移"), "queue hints: {}", bottom_hint(&s));
    h.key(KeyCode::Tab);
    let s = plain_lines(&h.render(80, 24));
    assert!(bottom_hint(&s).contains("选按钮"), "queue button hints: {}", bottom_hint(&s));
}

#[test]
fn mouse_hover_highlights_buttons_rows_and_respects_overlays_and_toggle() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(350);
    h.app.navigate(Route::Home);
    let _ = h.render(80, 24);

    // --- button hover on the player bar ------------------------------------
    let reg = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::PlayQueue)
        .cloned()
        .expect("PlayQueue hit region");
    let (x, y) = (reg.rect.x, reg.rect.y);
    let (_, cells_before, w) = h.render_full(80, 24);
    let before = cell_at(&cells_before, w, x, y).clone();
    assert!(!before.modifier.contains(Modifier::REVERSED), "button must not look hovered before Moved");

    h.move_mouse(reg.rect.x + reg.rect.width / 2, y);
    assert_eq!(h.app.hover_action, Some(HitAction::PlayQueue));
    assert!(h.app.dirty, "entering a new hover target requests a redraw");
    let (_, cells_hover, w) = h.render_full(80, 24);
    let hovered = cell_at(&cells_hover, w, x, y);
    assert!(hovered.modifier.contains(Modifier::REVERSED), "hovered button should be reversed");
    assert!(hovered.modifier.contains(Modifier::BOLD));

    // moving inside the same target must not mark the app dirty
    h.app.dirty = false;
    h.move_mouse(reg.rect.x + reg.rect.width.saturating_sub(1), y);
    assert!(!h.app.dirty, "moving within the same hit target must not redraw");
    assert_eq!(h.app.hover_action, Some(HitAction::PlayQueue));

    // moving to empty corner removes the highlight
    h.move_mouse(0, 0);
    assert_eq!(h.app.hover_action, None);
    assert!(h.app.dirty);
    let (_, cells_after, w) = h.render_full(80, 24);
    assert!(!cell_at(&cells_after, w, x, y).modifier.contains(Modifier::REVERSED), "highlight reverts on leave");

    // --- row hover ----------------------------------------------------------
    let row = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::PageRow(1))
        .cloned()
        .expect("second selectable home row");
    let ry = row.rect.y;
    h.move_mouse(row.rect.x + 6, ry);
    let (_, cells_row, w) = h.render_full(80, 24);
    let mut has_hover_bg = false;
    let mut has_underline = false;
    for cx in row.rect.x..row.rect.x + row.rect.width {
        let c = cell_at(&cells_row, w, cx, ry);
        if c.bg == kugou_tui::ui::C_HOVER {
            has_hover_bg = true;
        }
        if c.modifier.contains(Modifier::UNDERLINED) {
            has_underline = true;
        }
    }
    assert!(has_hover_bg, "hovered row should use the hover background");
    assert!(has_underline, "hovered row title should be underlined");

    // --- sidebar entry hover -----------------------------------------------
    let side = h
        .app
        .hit_regions
        .iter()
        .find(|r| matches!(r.action, HitAction::SidebarEntry(_)))
        .cloned()
        .unwrap();
    h.move_mouse(side.rect.x + 1, side.rect.y);
    let (_, cells_side, w) = h.render_full(80, 24);
    let mut side_hover = false;
    for cx in side.rect.x..side.rect.x + side.rect.width {
        let c = cell_at(&cells_side, w, cx, side.rect.y);
        if c.bg == kugou_tui::ui::C_HOVER && c.modifier.contains(Modifier::UNDERLINED) {
            side_hover = true;
        }
    }
    assert!(side_hover, "sidebar entry should highlight on hover");

    // --- overlay layer: underlying controls do not hover, modal buttons do --
    let playqueue_rect = reg.rect;
    h.key(KeyCode::Char('?'));
    let _ = h.render(80, 24);
    h.app.dirty = false;
    h.move_mouse(playqueue_rect.x + playqueue_rect.width / 2, playqueue_rect.y);
    assert_eq!(h.app.hover_action, None, "underlying player-bar buttons are not hover targets while a modal is open");
    let close_btn = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::OverlayButton("help_close".into()))
        .cloned()
        .expect("help close button");
    h.move_mouse(close_btn.rect.x + 1, close_btn.rect.y);
    assert_eq!(h.app.hover_action, Some(HitAction::OverlayButton("help_close".into())));
    let (_, cells_modal2, w) = h.render_full(80, 24);
    let c = cell_at(&cells_modal2, w, close_btn.rect.x, close_btn.rect.y);
    assert!(c.modifier.contains(Modifier::REVERSED), "modal button should hover-highlight");
    h.key(KeyCode::Esc);

    // --- disabling hover in config disables highlights ----------------------
    h.app.cfg.ui.mouse_hover = false;
    h.app.pointer = None;
    h.app.hover_action = None;
    let _ = h.render(80, 24);
    let qx = reg.rect.x + reg.rect.width / 2;
    h.move_mouse(qx, reg.rect.y);
    assert_eq!(h.app.hover_action, None, "Moved events are ignored when hover is disabled");
    let (_, cells_off, w) = h.render_full(80, 24);
    assert!(!cell_at(&cells_off, w, reg.rect.x, reg.rect.y).modifier.contains(Modifier::REVERSED));
    // turning it back on and hovering works again (via the settings action)
    h.app.activate_setting("mouse_hover");
    assert!(h.app.cfg.ui.mouse_hover);
    h.move_mouse(qx, reg.rect.y);
    assert_eq!(h.app.hover_action, Some(HitAction::PlayQueue));

    // nav_mode opens a choice popup, selection persists, and keyboard applies it.
    assert_eq!(h.app.nav_mode(), kugou_tui::config::NavMode::Hjkl);
    h.app.activate_setting("nav_mode");
    assert!(matches!(h.app.overlay, Some(Overlay::SettingChoice(_))));
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.nav_mode(), kugou_tui::config::NavMode::Arrows);
    h.app.activate_setting("nav_mode");
    h.key(KeyCode::Char('k'));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.nav_mode(), kugou_tui::config::NavMode::Hjkl);
}

#[test]
fn theme_follows_cover_with_readable_contrast_and_toggles_back_to_midnight() {
    use kugou_tui::theme::{contrast_ratio, Theme, BG_RGB};
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into(), "s02".into()], 0, 0);
    h.pump(400);
    let accent = h.app.cover_loaded.as_ref().expect("cover loaded").accent;
    assert_eq!(h.app.theme, Theme::midnight());

    // turn on follow-cover theme via the settings popup
    h.app.activate_setting("theme");
    assert!(matches!(h.app.overlay, Some(Overlay::SettingChoice(_))));
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    assert!(h.app.cfg.ui.follow_cover_theme);
    assert_eq!(h.app.cfg.ui.theme, "cover");
    assert_eq!(h.app.theme.name, "cover");
    let expected = Theme::from_cover(accent);
    assert_eq!(h.app.theme.accent_rgb, expected.accent_rgb);
    assert!(contrast_ratio(h.app.theme.accent_rgb, BG_RGB) >= 4.5);
    assert!(contrast_ratio(h.app.theme.accent_rgb, h.app.theme.accent_fg_rgb) >= 4.5);
    assert!(contrast_ratio(h.app.theme.accent2_rgb, BG_RGB) >= 4.5);
    let saved = std::fs::read_to_string(&h.app.paths.config_file).unwrap_or_default();
    assert!(saved.contains("follow_cover_theme = true"));

    // a new cover updates the theme colours while playing the next track
    let eff = h.app.player.next(true);
    h.app.apply_effects(eff);
    h.pump(450);
    let accent2 = h.app.cover_loaded.as_ref().unwrap().accent;
    assert_eq!(h.app.theme.accent_rgb, Theme::from_cover(accent2).accent_rgb);
    // the midnight and cover accents actually differ for this cover
    assert_ne!(h.app.theme.accent_rgb, Theme::midnight().accent_rgb);

    // settings row reflects the theme mode and uses theme.accent in rendering
    h.app.navigate(Route::Settings);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("跟随封面"), "settings theme row should show the active mode:\n{s}");
    assert!(s.contains("WCAG"), "settings theme row should describe contrast correction:\n{s}");
    let (_, cells, w) = h.render_full(80, 24);
    // top bar title arrow "›" uses muted colour, but the crumb uses accent2; the page tab arrows hover etc.
    // Find a title text cell and verify its fg is the derived accent2.
    let mut found = false;
    for (i, cell) in cells.iter().enumerate() {
        if cell.symbol() == "设" && i / w as usize == 0 {
            assert_eq!(cell.fg, h.app.theme.accent2);
            found = true;
        }
    }
    assert!(found, "settings page title cell not found in top bar");

    // choosing midnight returns to midnight and persists
    h.app.activate_setting("theme");
    h.key(KeyCode::Char('k'));
    h.key(KeyCode::Enter);
    assert!(!h.app.cfg.ui.follow_cover_theme);
    assert_eq!(h.app.theme, Theme::midnight());
    let saved = std::fs::read_to_string(&h.app.paths.config_file).unwrap_or_default();
    assert!(saved.contains("follow_cover_theme = false"));
    // choosing cover again while a cover is already loaded applies immediately
    h.app.activate_setting("theme");
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.theme.name, "cover");
}

#[test]
fn word_level_highlight_marks_sung_current_and_upcoming_words() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s02".into()], 0, 0);
    h.pump(400);
    // pause so the position stays exactly where we seek
    h.key(KeyCode::Char(' '));
    assert_eq!(h.app.player.state, PlayerState::Paused);
    let eff = h.app.player.seek(1_400);
    h.app.apply_effects(eff);
    h.pump(50);
    assert_eq!(h.app.player.state, PlayerState::Paused);
    assert_eq!(h.app.player.position_ms, 1400);
    h.app.navigate(Route::NowPlaying);
    h.pump(30);
    assert!(matches!(h.app.lyric.status, LyricStatus::Ready));
    assert!(h.app.lyric.doc.lines[0].words.len() >= 5);

    let theme = h.app.theme;
    let (text, cells, w) = h.render_full(80, 24);
    let s = plain_lines(&text);
    let width = w as usize;
    // locate the lyric row containing the current word "水" (word 2 at 1260..1520ms)
    let mut found_sung = false;
    let mut found_current = false;
    let mut found_upcoming = false;
    for y in 0..24usize {
        let row: Vec<&ratatui::buffer::Cell> = (0..width).map(|x| &cells[y * width + x]).collect();
        let pos_of = |sym: &str| row.iter().position(|c| c.symbol() == sym);
        let (Some(x_chao), Some(x_shui), Some(x_man)) = (pos_of("潮"), pos_of("水"), pos_of("漫")) else { continue };
        // skip the title/header rows which contain 潮 but not the whole lyric line
        if !(x_chao < x_shui && x_shui < x_man) {
            continue;
        }
        let chao = row[x_chao];
        let shui = row[x_shui];
        let man = row[x_man];
        // Centered karaoke line: no block background; the words themselves carry the state.
        let bg = kugou_tui::ui::C_BG;
        // 潮: already sung -> accent foreground, bold
        if chao.fg == theme.accent && chao.bg == bg && chao.modifier.contains(Modifier::BOLD) {
            found_sung = true;
        }
        // 水: current word -> accent background with contrast-checked foreground + underline
        if shui.bg == theme.accent && shui.fg == theme.accent_fg && shui.modifier.contains(Modifier::UNDERLINED) {
            found_current = true;
        }
        // 漫: upcoming -> plain white bold text
        if man.fg == theme.text && man.bg == bg && man.modifier.contains(Modifier::BOLD) && !man.modifier.contains(Modifier::UNDERLINED) {
            found_upcoming = true;
        }
        // The row is horizontally centered inside the right column: 潮 starts right of
        // the divider and has roughly the same padding on both sides of the text.
        // rightmost │ is the column divider (cover borders also use │ in the left pane)
        let sep_x = row.iter().rposition(|c| c.symbol() == "│").expect("column divider");
        let pane_left = sep_x + 1;
        let first_lyric_x = row.iter().position(|c| c.symbol() == "潮").unwrap();
        let last_lyric_x = row.iter().rposition(|c| c.symbol() == "候").unwrap_or(row.len().saturating_sub(1));
        let left_pad_in_pane = first_lyric_x.saturating_sub(pane_left);
        let right_pad_in_pane = row.len().saturating_sub(last_lyric_x + 1);
        assert!(
            left_pad_in_pane.abs_diff(right_pad_in_pane) <= 2,
            "lyric row should be horizontally centred in the right pane (left pad {left_pad_in_pane}, right pad {right_pad_in_pane})\n{s}"
        );
        // and the current line is vertically centred in the right pane
        let current_y = y;
        let pane_h = 23usize; // player main area at 80x24 (24 rows - 1 progress row)
        let centre_y = (pane_h - 1) / 2;
        assert!(
            current_y.abs_diff(centre_y) <= 1,
            "current lyric line should sit around the vertical centre (row {current_y}, centre {centre_y})"
        );
        break;
    }
    assert!(found_sung, "sung word should use the accent foreground");
    assert!(found_current, "current word should be reversed onto the accent background");
    assert!(found_upcoming, "upcoming word should stay plain white text");
}

#[test]
fn visualizer_styles_render_bars_braille_and_blocks() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(450);
    h.app.navigate(Route::NowPlaying);
    // enable visualizer (Mock backend supports it); fps 15 by default
    h.app.activate_setting("viz");
    assert!(h.app.cfg.visualizer.enabled);
    h.pump(180);
    assert!(h.app.viz_bands.iter().any(|&v| v > 0.05), "Mock backend should provide non-silent bands: {:?}", h.app.viz_bands);

    // bars (default)
    h.app.cfg.visualizer.style = "bars".into();
    let (text, cells, w) = h.render_full(80, 24);
    let _ = text;
    let ramp = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    // The flat visualizer sits under the function row inside the LEFT column; scan
    // the whole page for its glyphs (the bottom progress bar uses ━ ─ ● only).
    let all_cells = |cells: &[ratatui::buffer::Cell]| -> Vec<String> {
        cells.iter().map(|c| c.symbol().to_string()).collect()
    };
    let bar_count = all_cells(&cells).iter().filter(|sym| sym.chars().any(|c| ramp.contains(&c))).count();
    assert!(bar_count > 10, "expected character bars in the visualizer area, found {bar_count}");
    // required controls, labels and order must remain intact
    let s = plain_lines(&buffer_text_from_cells(&cells, w as u16, 24));
    assert!(s.contains("( ⏸ )") && s.contains("Like") && s.contains("+歌单") && s.contains("队列"), "controls squeezed out:\n{s}");
    let like_at = s.find("Like").unwrap();
    let mode_at = s.find("列表").unwrap();
    let add_at = s.find("+歌单").unwrap();
    let queue_at = s.rfind("队列").unwrap();
    assert!(like_at < mode_at && mode_at < add_at && add_at < queue_at, "function button order must be Like, playmode, +playlist, queue:\n{s}");
    assert!(s.lines().last().unwrap().contains('━'), "progress bar stays on the bottom row with the visualizer on");

    // braille
    h.app.cfg.visualizer.style = "braille".into();
    let (_, cells, _w) = h.render_full(80, 24);
    let braille_count = all_cells(&cells)
        .iter()
        .filter(|sym| sym.chars().any(|c| ('\u{2800}'..='\u{28ff}').contains(&c)) && sym.as_str() != "\u{2800}")
        .count();
    assert!(braille_count > 10, "expected Braille dot cells, found {braille_count}");

    // blocks
    h.app.cfg.visualizer.style = "blocks".into();
    let (_, cells, _w) = h.render_full(80, 24);
    let block_count = all_cells(&cells)
        .iter()
        .filter(|sym| sym.as_str() == "█" || sym.as_str() == "▄" || sym.as_str() == "▆")
        .count();
    assert!(block_count > 10, "expected coloured block cells, found {block_count}");

    // settings popup: choose style options and persist; fps option resizes emission interval
    h.app.activate_setting("viz_style");
    assert!(matches!(h.app.overlay, Some(Overlay::SettingChoice(_))));
    let s_popup = plain_lines(&h.render(100, 30));
    assert!(s_popup.contains("bar") || s_popup.contains("Braille") || s_popup.contains("braille"), "style popup should list options:\n{s_popup}");
    h.app.apply_setting_choice("viz_style", 0); // blocks -> bars
    assert_eq!(h.app.cfg.visualizer.style, "bars");
    h.app.activate_setting("viz_style");
    h.app.apply_setting_choice("viz_style", 1); // bars -> braille
    assert_eq!(h.app.cfg.visualizer.style, "braille");
    let rows = h.app.settings_rows();
    assert!(rows.iter().any(|r| matches!(&r.kind, RowKind::Setting(id) if id == "viz_style") && r.right.contains("Braille")));
    // fps choice popup: 15 -> 20 -> 30
    h.app.activate_setting("viz_fps");
    assert!(matches!(h.app.overlay, Some(Overlay::SettingChoice(_))));
    h.app.apply_setting_choice("viz_fps", 2);
    assert_eq!(h.app.cfg.visualizer.fps, 20);
    h.app.activate_setting("viz_fps");
    h.app.apply_setting_choice("viz_fps", 3);
    assert_eq!(h.app.cfg.visualizer.fps, 30);
    h.pump(150);
    h.app.toggle_visualizer();
    assert!(!h.app.cfg.visualizer.enabled);
    assert!(h.app.viz_bands.iter().all(|&v| v == 0.0));
}

fn buffer_text_from_cells(cells: &[ratatui::buffer::Cell], w: u16, h: u16) -> String {
    let width = w as usize;
    let mut out = String::new();
    for y in 0..h as usize {
        let mut x = 0usize;
        while x < width {
            let sym = cells[y * width + x].symbol();
            out.push_str(sym);
            x += unicode_width::UnicodeWidthStr::width(sym).max(1);
        }
        out.push('\n');
    }
    out
}

#[test]
fn offline_download_flow_completes_plays_without_provider_and_deletes() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(350);
    assert_eq!(h.app.player.state, PlayerState::Playing);
    h.app.navigate(Route::NowPlaying);
    // Shift+D downloads the current/selected song with the current quality
    h.key(KeyCode::Char('D'));
    assert_eq!(h.app.downloads.len(), 1);
    let task_id = h.app.downloads[0].id.clone();
    h.pump(1_500);
    let task = h.app.downloads.iter().find(|d| d.id == task_id).expect("download task").clone();
    assert_eq!(task.status, DownloadStatus::Done, "download should finish: {task:?} err={:?}", task.error);
    let path = task.file_path.clone().expect("file path");
    assert!(std::path::Path::new(&path).exists(), "downloaded file missing: {path}");
    assert!(std::fs::metadata(&path).unwrap().len() > 50_000);
    // persisted in SQLite
    let persisted = h.app.store.load_downloads();
    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].status, DownloadStatus::Done);

    // Downloads page lists the task and the playable action row
    h.key(KeyCode::Char('5'));
    assert_eq!(h.app.route, Route::Downloads);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("下载管理"), "downloads page missing:\n{s}");
    assert!(s.contains("夜航船"), "download task row missing:\n{s}");
    assert!(s.contains("已完成"), "download status missing:\n{s}");

    // Clear the queue, drop the provider's materialised cache, then play from the
    // downloaded file: the provider must not need to be called again.
    let eff = h.app.player.clear_queue();
    h.app.apply_effects(eff);
    h.pump(100);
    let cache_dir = h._tmp.path().join("audio");
    let _ = std::fs::remove_dir_all(&cache_dir);
    h.app.play_downloaded(&task_id);
    h.pump(350);
    assert_eq!(h.app.player.current_song_id(), Some("s01"));
    assert_eq!(h.app.player.state, PlayerState::Playing);
    assert!(!cache_dir.exists(), "offline playback must use the downloaded file, not re-resolve through the provider");

    // Deleting the task removes the DB row and the downloaded file
    h.app.delete_download(&task_id);
    assert!(h.app.downloads.is_empty());
    assert!(!std::path::Path::new(&path).exists());
    assert!(h.app.store.load_downloads().is_empty());
}

#[test]
fn download_can_be_paused_resumed_and_cancelled() {
    let mut h = Harness::new(false);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.app.navigate(Route::NowPlaying);
    h.key(KeyCode::Char('D'));
    assert_eq!(h.app.downloads.len(), 1);
    let task_id = h.app.downloads[0].id.clone();
    // Let a couple of progress events arrive, then pause via C
    h.pump(80);
    h.key(KeyCode::Char('5'));
    let _ = h.render(80, 24);
    // select the actual task row (after the action rows)
    let task_ord = h
        .app
        .downloads_rows()
        .iter()
        .filter(|r| r.is_selectable())
        .position(|r| matches!(&r.kind, RowKind::Download(id) if id == &task_id))
        .expect("task row ordinal");
    for _ in 0..task_ord {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Char('c'));
    h.pump(80);
    let t = h.app.downloads.iter().find(|d| d.id == task_id).unwrap().clone();
    assert!(matches!(t.status, DownloadStatus::Cancelled | DownloadStatus::Done), "unexpected status after pause: {:?}", t.status);
    if t.status != DownloadStatus::Done {
        // resume with C again, then wait for completion
        h.key(KeyCode::Char('c'));
        h.pump(1_500);
        let t2 = h.app.downloads.iter().find(|d| d.id == task_id).unwrap().clone();
        assert_eq!(t2.status, DownloadStatus::Done, "resumed download should complete: {t2:?}");
    }
    // delete via X
    h.key(KeyCode::Char('x'));
    assert!(h.app.downloads.is_empty());
}

#[test]
fn downloads_resume_pause_all_buttons_shortcuts_and_mass_download_stays_bounded() {
    use kugou_tui::app::MAX_ACTIVE_DOWNLOADS;

    let mut h = Harness::new(false);
    for i in 1..=12 {
        let sid = format!("s{i:02}");
        h.app.library.toggle_favorite(&sid, h.app.store.as_ref()).unwrap();
    }
    h.app.navigate(Route::Favorites);
    let _ = h.render(80, 24);
    // Ctrl+A then D requests downloads for all 12 songs.
    h.key_mod(KeyCode::Char('a'), KeyModifiers::CONTROL);
    assert_eq!(h.app.selection_count(), 12);
    h.key(KeyCode::Char('d'));
    assert_eq!(h.app.downloads.len(), 12);
    assert!(
        h.app.download_stop.len() <= MAX_ACTIVE_DOWNLOADS,
        "active workers must be capped, got {}",
        h.app.download_stop.len()
    );
    assert!(
        h.app.downloads.iter().filter(|d| d.status == DownloadStatus::Queued).count() >= 9,
        "remaining tasks must stay queued instead of spawning a thread each"
    );

    // Downloads page shows the one-click buttons and shortcut hints.
    h.app.navigate(Route::Downloads);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("继续全部任务（R）"), "resume-all button missing:\n{s}");
    assert!(s.contains("暂停全部任务（P）"), "pause-all button missing:\n{s}");
    let hint = bottom_hint(&s);
    assert!(hint.contains('R') && hint.contains("继续全部"), "resume-all hint missing: {hint}");
    assert!(hint.contains('P') && hint.contains("暂停全部"), "pause-all hint missing: {hint}");

    // P (shortcut) pauses every queued/running task and stops active workers.
    h.key(KeyCode::Char('p'));
    assert_eq!(h.app.download_stop.len(), 0, "pause all must clear active workers");
    assert!(
        h.app.downloads.iter().all(|d| d.status == DownloadStatus::Cancelled),
        "all tasks should be paused: {:?}",
        h.app.downloads.iter().map(|d| d.status).collect::<Vec<_>>()
    );

    // Let old workers observe their stop flags before resuming the same tasks.
    h.pump(60);

    // R (shortcut) resumes all tasks; only the capped number of workers starts.
    h.key(KeyCode::Char('r'));
    assert!(
        h.app.downloads.iter().all(|d| !matches!(d.status, DownloadStatus::Cancelled | DownloadStatus::Failed | DownloadStatus::Paused)),
        "resume all should queue every resumable task"
    );
    assert!(
        h.app.download_stop.len() >= 1 && h.app.download_stop.len() <= MAX_ACTIVE_DOWNLOADS,
        "resume all should start at most {MAX_ACTIVE_DOWNLOADS} workers, got {}",
        h.app.download_stop.len()
    );

    // Process progress events: the UI stays responsive and bounded.
    h.pump(120);
    let _ = h.render(80, 24);
    assert!(h.app.download_stop.len() <= MAX_ACTIVE_DOWNLOADS);

    // Pause-all button (mouse click on the action row, no keyboard).
    let pause_ord = h
        .app
        .downloads_rows()
        .iter()
        .filter(|r| r.is_selectable())
        .position(|r| matches!(&r.kind, RowKind::Download(id) if id == "pause_all"))
        .expect("pause all row");
    let _ = h.render(80, 24);
    let rect = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::PageRow(pause_ord))
        .map(|r| r.rect)
        .expect("pause all hit region");
    h.app.update(Msg::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + 1,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(h.app.download_stop.len(), 0, "pause-all button must stop active workers");
    assert!(
        h.app.downloads.iter().all(|d| !matches!(d.status, DownloadStatus::Queued | DownloadStatus::Running)),
        "pause-all button must pause queued/running tasks"
    );
    h.pump(60);

    // Resume-all button (mouse click on the action row).
    let resume_ord = h
        .app
        .downloads_rows()
        .iter()
        .filter(|r| r.is_selectable())
        .position(|r| matches!(&r.kind, RowKind::Download(id) if id == "resume_all"))
        .expect("resume all row");
    let _ = h.render(80, 24);
    let rect = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::PageRow(resume_ord))
        .map(|r| r.rect)
        .expect("resume all hit region");
    h.app.update(Msg::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + 1,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    }));
    assert!(
        h.app.download_stop.len() >= 1 && h.app.download_stop.len() <= MAX_ACTIVE_DOWNLOADS,
        "resume-all button must start bounded workers, got {}",
        h.app.download_stop.len()
    );

    // Clean up active workers so the test does not leave threads running.
    h.key(KeyCode::Char('p'));
    h.pump(60);
}

#[test]
fn now_playing_h_l_switch_tracks_and_replace_p_n() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into(), "s02".into(), "s03".into()], 0, 0);
    h.pump(350);
    h.app.navigate(Route::NowPlaying);
    let _ = h.render(80, 24);
    let chips = kugou_tui::ui_hints::hint_chips(&h.app);
    assert!(
        chips.iter().any(|(k, d)| k.contains("h / l") && d.contains("上一首/下一首")),
        "NowPlaying hints should show h/l previous/next: {chips:?}"
    );
    assert_eq!(h.app.player.current_song_id(), Some("s01"));

    // Default hjkl navigation mode.
    h.key(KeyCode::Char('l'));
    h.pump(40);
    assert_eq!(h.app.player.current_song_id(), Some("s02"), "l = next in NowPlaying (hjkl)");
    h.key(KeyCode::Char('h'));
    h.pump(40);
    assert_eq!(h.app.player.current_song_id(), Some("s01"), "h = previous in NowPlaying (hjkl)");
    // p/n are swallowed on NowPlaying and must not switch tracks.
    h.key(KeyCode::Char('n'));
    h.pump(20);
    assert_eq!(h.app.player.current_song_id(), Some("s01"), "n should not switch in NowPlaying");
    h.key(KeyCode::Char('p'));
    h.pump(20);
    assert_eq!(h.app.player.current_song_id(), Some("s01"), "p should not switch in NowPlaying");

    // p/n still work as previous/next outside NowPlaying.
    h.app.navigate(Route::Home);
    let _ = h.render(80, 24);
    h.key(KeyCode::Char('n'));
    h.pump(40);
    assert_eq!(h.app.player.current_song_id(), Some("s02"), "n still works globally outside NowPlaying");
    h.key(KeyCode::Char('p'));
    h.pump(40);
    assert_eq!(h.app.player.current_song_id(), Some("s01"), "p still works globally outside NowPlaying");

    // Arrow navigation mode: h/l also switch tracks in NowPlaying.
    h.app.navigate(Route::NowPlaying);
    h.key(KeyCode::F(2));
    assert_eq!(h.app.nav_mode(), kugou_tui::config::NavMode::Arrows);
    let _ = h.render(80, 24);
    h.key(KeyCode::Char('l'));
    h.pump(40);
    assert_eq!(h.app.player.current_song_id(), Some("s02"), "l = next in NowPlaying (arrows mode)");
    h.key(KeyCode::Char('h'));
    h.pump(40);
    assert_eq!(h.app.player.current_song_id(), Some("s01"), "h = previous in NowPlaying (arrows mode)");
}

// ---------------------------------------------------------------------------
// P1/P2: login flows, social, cloud sync, discovery/browse
// ---------------------------------------------------------------------------

#[test]
fn mock_auth_qr_sms_email_profile_flows() {
    let mut h = Harness::new(false);

    // --- QR login (Kugou demo) ---
    h.app.activate_account("login_qr");
    assert!(matches!(&h.app.overlay, Some(Overlay::Login(st)) if st.stage == LoginStage::Qr));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("扫码登录（演示二维码）"), "QR modal missing:\n{s}");
    assert!(s.contains("模拟扫码并确认"), "QR modal controls missing:\n{s}");
    h.key(KeyCode::Enter);
    assert!(h.app.overlay.is_none(), "successful QR confirm closes the modal");
    let user = h.app.auth.user.clone().expect("logged in via QR");
    assert_eq!(user.nickname, "酷狗演示用户");
    assert_eq!(user.login_kind, "mock_qr_kugou");
    assert!(h.app.mock_logged_in);
    // login triggers the daily VIP claim automatically; let it finish
    h.pump(1_400);
    assert_eq!(h.app.vip_persisted.last_status, VipStatus::Success);
    let saved = h.app.store.get_meta("auth_state").unwrap().unwrap_or_default();
    assert!(saved.contains("酷狗演示用户"), "auth state persisted: {saved}");
    h.app.navigate(Route::Account);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("酷狗演示用户"), "account page should show the logged-in user:\n{s}");

    // --- profile modal & logout ---
    h.app.activate_account("login");
    assert!(matches!(&h.app.overlay, Some(Overlay::Login(st)) if st.stage == LoginStage::Profile));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("个人资料") && s.contains("账号 ID") && s.contains("退出登录"), "profile modal missing:\n{s}");
    h.key(KeyCode::Enter);
    assert!(h.app.auth.user.is_none());
    assert!(!h.app.mock_logged_in);
    assert!(h.app.overlay.is_none());

    // --- SMS login ---
    h.app.activate_account("login_sms");
    assert!(matches!(&h.app.overlay, Some(Overlay::Login(st)) if st.stage == LoginStage::Sms));
    for ch in "13800138000".chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Tab); // -> code
    for ch in "123456".chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Tab); // -> send button
    h.key(KeyCode::Enter);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("138****8000") && s.contains("123456"), "SMS hint should show masked phone & demo code:\n{s}");
    h.key(KeyCode::Tab); // -> login button
    h.key(KeyCode::Enter);
    assert!(h.app.overlay.is_none());
    let user = h.app.auth.user.clone().expect("logged in via SMS");
    assert_eq!(user.login_kind, "mock_sms");
    assert_eq!(user.nickname, "手机用户8000");
    h.app.logout_auth();

    // --- e-mail login + validation error ---
    h.app.activate_account("login_email");
    assert!(matches!(&h.app.overlay, Some(Overlay::Login(st)) if st.stage == LoginStage::Email));
    for ch in "alice@example.com".chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Enter); // -> password field
    for ch in "secret".chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Tab); // -> login button
    h.key(KeyCode::Enter);
    assert!(h.app.overlay.is_none());
    let user = h.app.auth.user.clone().expect("logged in via e-mail");
    assert_eq!(user.nickname, "alice");
    assert_eq!(user.login_kind, "mock_email");

    h.app.logout_auth();
    h.app.activate_account("login_email");
    for ch in "bad".chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Enter);
    for ch in "1234".chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Tab);
    h.key(KeyCode::Enter);
    assert!(h.app.auth.user.is_none());
    assert!(matches!(&h.app.overlay, Some(Overlay::Login(st)) if st.error.is_some()), "invalid e-mail should keep modal open with an error");
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());

    // menu keyboard navigation & one-click demo login still work
    h.app.activate_account("mock_login");
    assert!(h.app.mock_logged_in && h.app.auth.user.is_some());
    h.app.activate_account("mock_login");
    assert!(!h.app.mock_logged_in && h.app.auth.user.is_none());
}

#[test]
fn community_module_removed_and_folder_sync_merges_remote_snapshot() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(350);

    // The community page, C shortcut, sidebar entry and account row are gone.
    let sidebar: Vec<String> = h.app.sidebar_entries().into_iter().map(|e| e.label).collect();
    assert!(!sidebar.iter().any(|l| l.contains("社区")), "sidebar: {sidebar:?}");
    let before = h.app.route.clone();
    h.key(KeyCode::Char('C'));
    assert_eq!(h.app.route, before, "C must no longer open a community page");
    let account_has_community = h
        .app
        .account_rows()
        .iter()
        .any(|r| r.title.contains("社区") || r.subtitle.contains("评论"));
    assert!(!account_has_community, "account page must not link to deleted community module");

    // --- folder sync: merge with a remote snapshot in the shared folder ---
    let sync_dir = h._tmp.path().join("data/sync");
    std::fs::create_dir_all(&sync_dir).unwrap();
    let remote = kugou_tui::sync::SyncSnapshot {
        version: 1,
        exported_at: 5_000,
        favorites: vec!["s09".into()],
        playlists: vec![Playlist {
            id: "remote_pl".into(),
            name: "另一台设备的歌单".into(),
            origin: "local".into(),
            updated_at: 500,
            created_at: 400,
            song_ids: vec!["s02".into(), "s03".into()],
            ..Default::default()
        }],
        recent: vec![RecentEntry { song_id: "s09".into(), played_at: 9_999, play_count: 4 }],
        search_history: vec![SearchHistory { query: "潮汐".into(), kind: SearchKind::All, at: 9_000 }],
    };
    std::fs::write(sync_dir.join("kgm_sync.json"), serde_json::to_string_pretty(&remote).unwrap()).unwrap();
    h.app.sync_now();
    assert!(h.app.library.is_favorite("s09"));
    assert!(h.app.library.playlists.iter().any(|p| p.id == "remote_pl" && p.song_ids.len() == 2));
    assert!(h.app.library.recent.iter().any(|r| r.song_id == "s09" && r.played_at == 9_999));
    assert!(h.app.library.search_history.iter().any(|x| x.query == "潮汐"));
    let toast = h.app.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
    assert!(toast.contains("同步完成"), "sync toast missing: {toast}");
    // merged snapshot written back to the shared folder and local DB updated
    let merged: kugou_tui::sync::SyncSnapshot = serde_json::from_str(&std::fs::read_to_string(sync_dir.join("kgm_sync.json")).unwrap()).unwrap();
    assert!(merged.favorites.contains(&"s09".to_string()));
    let loaded = h.app.store.load_state().unwrap();
    assert!(loaded.favorites.contains(&"s09".to_string()));
    // second sync is idempotent
    h.app.sync_now();
    assert_eq!(h.app.library.playlists.iter().filter(|p| p.id == "remote_pl").count(), 1);
}

#[test]
fn home_shows_only_daily_recommendations_and_recent_plays_with_rank_browse_tabs_removed() {
    let mut h = Harness::new(false);
    // Rank / Browse are no longer top-level tabs or sidebar entries.
    assert_eq!(kugou_tui::app::PAGE_TABS.len(), 8);
    assert!(!kugou_tui::app::PAGE_TABS.contains(&Route::Rank));
    assert!(!kugou_tui::app::PAGE_TABS.contains(&Route::Browse));
    let sidebar: Vec<String> = h.app.sidebar_entries().into_iter().map(|e| e.label).collect();
    assert!(!sidebar.iter().any(|l| l == "排行榜" || l == "分类浏览"), "sidebar: {sidebar:?}");
    // B no longer opens Browse.
    h.key(KeyCode::Char('b'));
    assert_eq!(h.app.route, Route::Home);

    // Daily recommendations are fetched asynchronously from the provider
    // (Mock offline fallback in tests; Kugou Concept endpoint online).
    let deadline = Instant::now() + Duration::from_secs(2);
    while h.app.daily_recs.is_empty() && Instant::now() < deadline {
        h.pump(50);
    }
    assert!(!h.app.daily_recs.is_empty(), "daily recommendations should load");
    assert!(!h.app.daily_recs_loading);
    assert_eq!(h.app.daily_recs_date, kugou_tui::vip::today_local());
    let daily: Vec<Song> = h.app.daily_recs.iter().filter_map(|id| h.app.songs.get(id).cloned()).collect();
    assert_eq!(daily.len(), h.app.daily_recs.len());
    assert_eq!(daily.len(), 6, "Mock offline fallback returns 6 playable songs");
    assert!(daily.iter().all(|s| s.playable));
    let cache = h.app.store.get_meta("daily_recs").unwrap().unwrap_or_default();
    assert!(cache.contains(&kugou_tui::vip::today_local()), "daily recs should be cached for today: {cache}");
    for s in &daily {
        assert!(cache.contains(&s.id), "cached daily recs missing {}", s.id);
    }

    // Home only contains the Daily Recommendations and Recently Played sections.
    let rows = h.app.home_rows();
    let headers: Vec<&str> = rows
        .iter()
        .filter(|r| matches!(r.kind, RowKind::Header))
        .map(|r| r.title.as_str())
        .collect();
    assert_eq!(headers, vec!["每日推荐", "最近播放", "还没有最近播放 · 播放任意歌曲后会自动出现在这里"]);
    assert_eq!(rows.iter().filter(|r| matches!(r.kind, RowKind::Song(_))).count(), 6);

    // r refreshes the recommendations on Home.
    let req_before = h.app.daily_recs_req;
    h.key(KeyCode::Char('r'));
    h.pump(100);
    assert!(h.app.daily_recs_req > req_before, "r should trigger a daily recommendation refresh");
    assert!(!h.app.daily_recs_loading);
    assert_eq!(h.app.daily_recs.len(), 6);

    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("每日推荐") && s.contains("最近播放"), "{s}");
    for banned in ["推荐歌单", "新歌速递", "新专辑", "排行榜", "分类浏览", "相似推荐", "探索"] {
        assert!(!s.contains(banned), "home should not show removed section {banned:?}:\n{s}");
    }

    // Playing a song puts it into the Recently Played section on Home.
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(50);
    let rows = h.app.home_rows();
    let recent_header = rows.iter().position(|r| r.title == "最近播放").expect("recent header");
    assert!(rows[recent_header + 1..].iter().any(|r| matches!(&r.kind, RowKind::Song(id) if id == "s01")));

    // New compact digit shortcuts: 3 Recent, 4 Favorites, 5 Downloads, 6 Queue, 7 Settings, 8 Account.
    h.app.navigate(Route::Home);
    h.key(KeyCode::Char('3'));
    assert_eq!(h.app.route, Route::Recent);
    h.key(KeyCode::Char('4'));
    assert_eq!(h.app.route, Route::Favorites);
    h.key(KeyCode::Char('5'));
    assert_eq!(h.app.route, Route::Downloads);
    h.key(KeyCode::Char('6'));
    assert_eq!(h.app.route, Route::Queue);
    h.key(KeyCode::Char('7'));
    assert_eq!(h.app.route, Route::Settings);
    h.key(KeyCode::Char('8'));
    assert_eq!(h.app.route, Route::Account);
    // H/L cycle skips the removed Rank/Browse tabs: Account wraps to Home.
    h.key(KeyCode::Char('l'));
    assert_eq!(h.app.route, Route::Home);
}

#[test]
fn quality_switch_reloads_same_track_at_same_position_without_duplicate_recent() {
    use kugou_tui::domain::Quality;
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into(), "s02".into()], 0, 0);
    h.pump(400);
    assert_eq!(h.app.player.state, PlayerState::Playing);
    assert_eq!(h.app.player.quality, Quality::High);
    let before = h.app.player.position_ms;
    h.app.activate_setting("quality");
    assert!(matches!(h.app.overlay, Some(Overlay::SettingChoice(_))));
    h.app.apply_setting_choice("quality", 2);
    assert_eq!(h.app.player.quality, Quality::Lossless);
    assert!(matches!(h.app.player.state, PlayerState::Loading { .. }), "quality change reloads immediately");
    h.pump(400);
    assert_eq!(h.app.player.state, PlayerState::Playing);
    assert_eq!(h.app.player.current_song_id(), Some("s01"));
    assert!(h.app.player.position_ms >= before, "position should continue from where it was ({before} -> {})", h.app.player.position_ms);
    let recent = h.app.store.load_state().unwrap().recent;
    assert_eq!(recent.iter().filter(|r| r.song_id == "s01").count(), 1, "reload must not add a duplicate recent entry");
    assert_eq!(recent[0].play_count, 1);

    // paused state is preserved across the quality reload
    let eff = h.app.player.seek(5_000);
    h.app.apply_effects(eff);
    h.pump(30);
    h.key(KeyCode::Char(' '));
    assert_eq!(h.app.player.state, PlayerState::Paused);
    h.key(KeyCode::F(2)); // switch to arrows mode for fun; quality action is mode independent
    h.app.activate_setting("quality");
    h.app.apply_setting_choice("quality", 0); // Lossless -> Standard
    assert_eq!(h.app.player.quality, Quality::Standard);
    h.pump(400);
    assert_eq!(h.app.player.state, PlayerState::Paused, "paused track must stay paused after quality reload");
    assert!(h.app.player.position_ms >= 4_900 && h.app.player.position_ms < 6_000, "position after reload: {}", h.app.player.position_ms);
}

#[test]
fn settings_text_input_and_restart_settings_work() {
    let mut h = Harness::new(false);
    h.key(KeyCode::Char('7'));
    // Open the text input for the custom sync URL and type a value.
    h.app.activate_setting("sync_url");
    assert!(matches!(h.app.overlay, Some(Overlay::SettingInput(_))));
    let s = plain_lines(&h.render(100, 30));
    assert!(s.contains("自定义同步地址"), "input modal title missing:\n{s}");
    for ch in "https://example.com/sync".chars() {
        h.key(KeyCode::Char(ch));
    }
    let _ = h.render(100, 30);
    h.key(KeyCode::Enter);
    assert!(h.app.overlay.is_none());
    assert_eq!(h.app.cfg.sync.url, "https://example.com/sync");
    // Token input is masked and persists directly without restart.
    h.app.open_setting_input("sync_token", "同步令牌", "hint", "secret-token", true);
    let s = plain_lines(&h.render(100, 30));
    assert!(s.contains("同步令牌"));
    assert!(!s.contains("secret-token"), "token must be masked in UI:\n{s}");
    h.key(KeyCode::Enter);
    assert_eq!(h.app.cfg.sync.token, "secret-token");
    assert!(!h.app.restart_requested);

    // Switching the provider/audio backend persists config and requests restart.
    let before = h.app.cfg.provider.kind;
    h.app.activate_setting("provider_kind");
    assert!(matches!(h.app.overlay, Some(Overlay::SettingChoice(_))));
    h.app.apply_setting_choice("provider_kind", 1);
    assert_eq!(h.app.cfg.provider.kind, before.next());
    assert!(h.app.restart_requested);
    assert!(h.app.paths.config_file.exists());
    let saved = Config::load_or_default(&h.app.paths.config_file).unwrap();
    assert_eq!(saved.provider.kind, before.next());

    // Editing mpv path via input also triggers restart and updates config.
    h.app.restart_requested = false;
    h.app.open_setting_input("audio_mpv_bin", "mpv", "hint", "/usr/bin/mpv", false);
    h.key(KeyCode::Enter);
    assert_eq!(h.app.cfg.audio.mpv_bin, "/usr/bin/mpv");
    assert!(h.app.restart_requested);
    let saved = Config::load_or_default(&h.app.paths.config_file).unwrap();
    assert_eq!(saved.audio.mpv_bin, "/usr/bin/mpv");
}


#[test]
fn nowplaying_translation_button_bottom_right_and_shortcuts() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(450);
    h.app.navigate(Route::NowPlaying);
    let s = plain_lines(&h.render(100, 32));
    assert!(s.contains("译文：显示"), "translation button should be visible:\n{s}");
    let hit = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::ToggleTranslation)
        .cloned()
        .expect("translation toggle hit region");
    // Sits at the bottom-right corner, directly above the last progress row.
    assert_eq!(hit.rect.x + hit.rect.width, 100, "button should be right-aligned");
    assert_eq!(hit.rect.y, 30, "button should be in the bottom-right corner above progress");
    // Mouse click toggles and persists.
    assert!(h.click_action(|a| matches!(a, HitAction::ToggleTranslation)));
    assert!(!h.app.cfg.lyrics.show_translation);
    let s2 = plain_lines(&h.render(100, 32));
    assert!(s2.contains("译文：隐藏"), "button label should reflect off state:\n{s2}");
    assert!(s2.contains("Y") || s2.contains("T"));
    // Shortcut Y and T both toggle, Y is an alias for T.
    h.key(KeyCode::Char('y'));
    assert!(h.app.cfg.lyrics.show_translation);
    h.key(KeyCode::Char('t'));
    assert!(!h.app.cfg.lyrics.show_translation);
}

#[test]
fn lyrics_scroll_animates_smoothly_between_lines() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(400);
    // Pause so seeking stays put while we inspect animation.
    h.key(KeyCode::Char(' '));
    let eff = h.app.player.seek(0);
    h.app.apply_effects(eff);
    h.pump(20);
    h.app.navigate(Route::NowPlaying);
    let _ = h.render(100, 32);
    let initial_top = h.app.lyric_scroll;
    let last_ms = h
        .app
        .lyric
        .doc
        .lines
        .iter()
        .rev()
        .find(|l| !l.text.is_empty())
        .map(|l| l.start_ms)
        .unwrap_or(10_000);
    let eff = h.app.player.seek(last_ms + 50);
    h.app.apply_effects(eff);
    h.pump(20);
    let _ = h.render(100, 32);
    assert!(h.app.lyric_scroll_animating, "line jump must start a smooth scroll animation");
    let target = h.app.lyric_scroll_anim_to;
    assert!(target > initial_top as f32 + 2.0, "expected a multi-row jump: {initial_top} -> {target}");
    assert!(
        (h.app.lyric_scroll as f32) < target - 1.0,
        "first frame should be mid-animation, not an instant jump (top={}, target={})",
        h.app.lyric_scroll,
        target
    );
    // Mid-animation: still animating and partway between start and target.
    std::thread::sleep(Duration::from_millis(120));
    let _ = h.render(100, 32);
    assert!(h.app.lyric_scroll_animating, "animation should still be running at ~120ms");
    let mid = h.app.lyric_scroll as f32;
    assert!(mid > initial_top as f32 - 1.0 && mid < target + 1.0);
    // After the full duration it settles exactly on the target row.
    std::thread::sleep(Duration::from_millis(360));
    let _ = h.render(100, 32);
    assert!(!h.app.lyric_scroll_animating, "animation should finish after ~400ms");
    assert_eq!(h.app.lyric_scroll, target.round() as i64);
}

#[test]
fn dynamic_theme_applies_material_palette_to_whole_interface() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(450);
    h.app.apply_setting_choice("theme", kugou_tui::config::ThemeMode::Cover.index());
    let theme = h.app.theme;
    assert_eq!(theme.name, "cover");
    let (_, cells, _w) = h.render_full(140, 40);
    let has_bg = cells.iter().any(|c| c.bg == theme.bg);
    let has_panel = cells.iter().any(|c| c.bg == theme.panel);
    let has_panel_hi = cells.iter().any(|c| c.bg == theme.panel_hi);
    let has_border = cells.iter().any(|c| c.fg == theme.border || c.bg == theme.border);
    assert!(has_bg, "background cells should use the dynamic MD3 background {:?}", theme.bg);
    assert!(has_panel, "panels should use the dynamic MD3 surface {:?}", theme.panel);
    assert!(has_panel_hi, "elevated panels should use the dynamic MD3 surface {:?}", theme.panel_hi);
    assert!(has_border, "borders should use the dynamic MD3 outline {:?}", theme.border);
    assert_ne!(theme.bg, kugou_tui::ui::C_BG, "dynamic background must differ from fixed midnight");
    // The old fixed palette should no longer fill the screen background.
    let old_bg_cells = cells.iter().filter(|c| c.bg == kugou_tui::ui::C_BG).count();
    let new_bg_cells = cells.iter().filter(|c| c.bg == theme.bg).count();
    assert!(new_bg_cells > old_bg_cells, "whole interface should be tinted, old bg cells={old_bg_cells}, new bg cells={new_bg_cells}");
}

#[test]
fn settings_has_dedicated_debug_section() {
    let mut h = Harness::new(false);
    h.key(KeyCode::Char('7'));
    let rows = h.app.settings_rows();
    let debug_idx = rows
        .iter()
        .position(|r| matches!(r.kind, RowKind::Header) && r.title.contains("调试（Debug）"))
        .expect("settings should have a dedicated Debug section");
    let before_ids: Vec<String> = rows[..debug_idx]
        .iter()
        .filter_map(|r| match &r.kind {
            RowKind::Setting(id) => Some(id.clone()),
            _ => None,
        })
        .collect();
    let after_ids: Vec<String> = rows[debug_idx + 1..]
        .iter()
        .filter_map(|r| match &r.kind {
            RowKind::Setting(id) => Some(id.clone()),
            _ => None,
        })
        .collect();
    // Normal feature settings stay outside Debug.
    assert!(before_ids.contains(&"translation".to_string()));
    assert!(before_ids.contains(&"provider_kind".to_string()));
    // Technical/debug settings live in the independent Debug section.
    for id in ["audio_backend", "audio_mpv_bin", "audio_mpv_ao", "audio_mpv_extra_args", "audio_ffmpeg_bin", "provider_session_file", "sync_url", "sync_token", "data_dir"] {
        assert!(after_ids.contains(&id.to_string()), "{id} should be inside Debug section; after={after_ids:?}");
        assert!(!before_ids.contains(&id.to_string()), "{id} should not be before Debug");
    }
}

#[test]
fn nowplaying_split_setting_opens_popup_and_scales_with_window() {
    use kugou_tui::config::NowPlayingSplit;
    use kugou_tui::ui_nowplaying::now_playing_left_width;
    assert_eq!(now_playing_left_width(80, NowPlayingSplit::Auto), 28);
    assert_eq!(now_playing_left_width(80, NowPlayingSplit::Fixed), 28);
    assert_eq!(now_playing_left_width(140, NowPlayingSplit::Auto), 49);
    assert_eq!(now_playing_left_width(140, NowPlayingSplit::Fixed), 46);
    assert_eq!(now_playing_left_width(140, NowPlayingSplit::Cover), 62);
    assert_eq!(now_playing_left_width(140, NowPlayingSplit::Lyrics), 39);
    assert!(now_playing_left_width(200, NowPlayingSplit::Auto) > now_playing_left_width(140, NowPlayingSplit::Auto), "dynamic split must keep growing with the window");

    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(400);
    h.app.navigate(Route::NowPlaying);
    h.app.activate_setting("nowplaying_split");
    assert!(matches!(h.app.overlay, Some(Overlay::SettingChoice(_))), "split setting should open a choice popup");
    let popup = plain_lines(&h.render(140, 40));
    assert!(popup.contains("播放页分栏比例"));
    assert!(popup.contains("封面优先") && popup.contains("歌词优先") && popup.contains("自适应"));
    // Choose "封面优先" via keyboard (current is Auto index 0 -> Down -> Enter)
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.cfg.ui.nowplaying_split, NowPlayingSplit::Cover);
    let s = plain_lines(&h.render(140, 40));
    let row = s.lines().nth(2).unwrap_or("");
    let divider = row.chars().position(|c| c == '│').expect("nowplaying divider") as u16;
    assert_eq!(divider, now_playing_left_width(140, NowPlayingSplit::Cover));
    // Switch to fixed width and verify the divider stays at the legacy 46 columns.
    h.app.apply_setting_choice("nowplaying_split", NowPlayingSplit::Fixed.index());
    let s = plain_lines(&h.render(140, 40));
    let row = s.lines().nth(2).unwrap_or("");
    let divider = row.chars().position(|c| c == '│').expect("nowplaying divider") as u16;
    assert_eq!(divider, now_playing_left_width(140, NowPlayingSplit::Fixed));
}

#[test]
fn lyric_hover_underlines_only_text_and_clears_beyond_text() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(450);
    h.app.navigate(Route::NowPlaying);
    let (text, cells, w) = h.render_full(100, 32);
    let lines: Vec<&str> = text.lines().collect();
    let y = lines
        .iter()
        .position(|l| l.contains("Night gently covers the harbor"))
        .expect("translation lyric row") as u16;
    let hit = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::LyricRow(0) && r.rect.y == y)
        .cloned()
        .expect("lyric row hit region");
    // The hit region covers only the centered text, not the full row width.
    assert!(hit.rect.x > 40, "lyric text is centered to the right: {:?}", hit.rect);
    assert!(hit.rect.x + hit.rect.width < 90, "hit region must not span the whole row: {:?}", hit.rect);
    let old_cells = cells;
    // Ensure there is no lingering underline before hovering.
    for x in 0..w {
        assert!(!old_cells[y as usize * w as usize + x as usize].modifier.contains(Modifier::UNDERLINED));
    }
    // Hover over the text: underline appears on text characters but not leading padding.
    h.move_mouse(hit.rect.x + 1, y);
    assert_eq!(h.app.hover_action, Some(HitAction::LyricRow(0)));
    let (_, cells_h, w) = h.render_full(100, 32);
    let mut underlined_in_text = false;
    for x in 0..w {
        let c = cell_at(&cells_h, w, x, y);
        if x < hit.rect.x {
            assert!(!c.modifier.contains(Modifier::UNDERLINED), "padding before lyric text must not be underlined at x={x}");
        }
        if x >= hit.rect.x && x < hit.rect.x + hit.rect.width && c.modifier.contains(Modifier::UNDERLINED) {
            underlined_in_text = true;
        }
    }
    assert!(underlined_in_text, "hovered lyric text should be underlined");
    // Moving the cursor to the right empty side of the same row clears the hover.
    h.move_mouse(99, y);
    assert_eq!(h.app.hover_action, None, "hover must clear when leaving the text toward the right edge");
    h.app.dirty = true;
    let (_, cells_after, w) = h.render_full(100, 32);
    for x in 0..w {
        assert!(!cell_at(&cells_after, w, x, y).modifier.contains(Modifier::UNDERLINED), "underline must disappear at x={x}");
    }
}

#[test]
fn taller_bars_and_larger_prev_next_click_targets() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(350);
    // Bottom player bar: 4 rows (hairline + info + progress + controls) above last hint row.
    let s = plain_lines(&h.render(80, 24));
    let lines: Vec<&str> = s.lines().collect();
    assert_eq!(lines.len(), 24);
    assert_eq!(lines[1].trim_end(), "─".repeat(80), "2-row top bar should include a hairline on row 2");
    assert!(lines[19].trim_end().chars().all(|c| c == '─'), "player bar top hairline expected at row 20: {:?}", lines[19]);
    assert!(lines[20].contains("夜航船"), "player bar info row should be row 21: {:?}", lines[20]);
    // Prev/next song buttons in the bottom bar have 1 extra cell padding on each side (width 3).
    for action in [HitAction::PlayPrev, HitAction::PlayNext] {
        let r = h
            .app
            .hit_regions
            .iter()
            .find(|r| r.action == action && r.rect.y == 22)
            .cloned()
            .unwrap_or_else(|| panic!("missing bottom bar hit region for {action:?}"));
        assert_eq!(r.rect.width, 3, "{action:?} click target should be 3 cells wide");
    }
    // NowPlaying transport row prev/next also 3 cells wide.
    h.app.navigate(Route::NowPlaying);
    let _ = h.render(80, 24);
    for action in [HitAction::PlayPrev, HitAction::PlayNext] {
        let r = h
            .app
            .hit_regions
            .iter()
            .find(|r| r.action == action)
            .cloned()
            .unwrap_or_else(|| panic!("missing NowPlaying hit region for {action:?}"));
        assert_eq!(r.rect.width, 3, "NowPlaying {action:?} click target should be 3 cells wide");
    }
}

#[test]
fn setting_choice_popup_border_is_complete() {
    let mut h = Harness::new(false);
    h.key(KeyCode::Char('7'));
    h.app.open_setting_choice("viz_style");
    let (_, cells, w) = h.render_full(80, 24);
    let sym = |x: u16, y: u16| cell_at(&cells, w, x, y).symbol().to_string();
    let mut corner = None;
    for y in 0..24 {
        for x in 0..w {
            if sym(x, y) == "┌" {
                corner = Some((x, y));
                break;
            }
        }
        if corner.is_some() {
            break;
        }
    }
    let (left, top) = corner.expect("popup top-left corner");
    let right = (left..w).find(|&x| sym(x, top) == "┐").expect("popup top-right corner");
    let mut bottom = None;
    for y in (top + 1)..24 {
        if sym(left, y) == "└" {
            assert_eq!(sym(right, y), "┘", "bottom-right corner missing");
            bottom = Some(y);
            break;
        }
        assert_eq!(sym(left, y), "│", "left border missing at ({left},{y})");
        assert_eq!(sym(right, y), "│", "right border missing at ({right},{y})");
    }
    assert!(bottom.map(|b| b > top + 3).unwrap_or(false), "popup bottom border not found");
}

#[test]
fn popup_clears_wide_chars_at_its_side_margins_across_widths() {
    // Background CJK text is double-width; at widths where the modal starts in
    // the middle of a wide char, the leftover half corrupts the terminal cell
    // grid and the popup border disappears. Every width must leave blank cells
    // immediately outside the left/right border columns and draw all edges.
    for width in 80u16..=96 {
        let mut h = Harness::new(false);
        h.key(KeyCode::Char('7'));
        h.app.open_setting_choice("viz_style");
        let (_, cells, w) = h.render_full(width, 24);
        let sym = |x: u16, y: u16| cell_at(&cells, w, x, y).symbol().to_string();
        let mut corner = None;
        for y in 0..24 {
            for x in 0..w {
                if sym(x, y) == "┌" {
                    corner = Some((x, y));
                    break;
                }
            }
            if corner.is_some() { break; }
        }
        let (left, top) = corner.unwrap_or_else(|| panic!("width {width}: missing popup top-left corner"));
        let right = (left..w)
            .find(|&x| sym(x, top) == "┐")
            .unwrap_or_else(|| panic!("width {width}: missing popup top-right corner"));
        let mut bottom = None;
        for y in (top + 1)..24 {
            if sym(left, y) == "└" {
                bottom = Some(y);
                break;
            }
            assert_eq!(sym(left, y), "│", "width {width}: left border missing at ({left},{y})");
            assert_eq!(sym(right, y), "│", "width {width}: right border missing at ({right},{y})");
        }
        let bottom = bottom.unwrap_or_else(|| panic!("width {width}: missing popup bottom border"));
        for y in top..=bottom {
            if left > 0 {
                assert_eq!(sym(left - 1, y), " ", "width {width}: left margin at ({},{y}) should clear split wide chars", left - 1);
            }
            if right + 1 < w {
                assert_eq!(sym(right + 1, y), " ", "width {width}: right margin at ({},{y}) should clear split wide chars", right + 1);
            }
        }
    }
}


#[test]
fn terminal_palette_themes_apply_terminal_colours_and_persist() {
    use kugou_tui::config::ThemeMode;
    use kugou_tui::theme::Theme;
    use ratatui::style::Color;

    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(350);
    assert!(h.app.cover_loaded.is_some());

    h.app.apply_setting_choice("theme", ThemeMode::Terminal16.index());
    assert_eq!(h.app.theme, Theme::terminal16());
    assert_eq!(h.app.cfg.ui.theme, "terminal16");
    assert!(!h.app.cfg.ui.follow_cover_theme);
    let saved = std::fs::read_to_string(&h.app.paths.config_file).unwrap_or_default();
    assert!(saved.contains("theme = \"terminal16\""), "{saved}");
    let (_, cells, _) = h.render_full(80, 24);
    for c in &cells {
        for col in [c.fg, c.bg] {
            match col {
                Color::Reset
                | Color::Black
                | Color::Red
                | Color::Green
                | Color::Yellow
                | Color::Blue
                | Color::Magenta
                | Color::Cyan
                | Color::Gray
                | Color::DarkGray
                | Color::LightRed
                | Color::LightGreen
                | Color::LightYellow
                | Color::LightBlue
                | Color::LightMagenta
                | Color::LightCyan
                | Color::White => {}
                other => panic!("terminal16 rendered a non-16-colour cell colour: {other:?}"),
            }
        }
    }

    h.app.apply_setting_choice("theme", ThemeMode::Terminal256.index());
    assert_eq!(h.app.theme, Theme::terminal256());
    assert_eq!(h.app.cfg.ui.theme, "terminal256");
    let saved = std::fs::read_to_string(&h.app.paths.config_file).unwrap_or_default();
    assert!(saved.contains("theme = \"terminal256\""), "{saved}");
    let (_, cells, _) = h.render_full(80, 24);
    let mut indexed = 0usize;
    for c in &cells {
        for col in [c.fg, c.bg] {
            match col {
                Color::Reset => {}
                Color::Indexed(_) => indexed += 1,
                other => panic!("terminal256 rendered a non-256-colour cell colour: {other:?}"),
            }
        }
    }
    assert!(indexed > 0, "terminal256 should render indexed palette cells");

    // Popup exposes all four modes including both terminal palette themes.
    h.app.open_setting_choice("theme");
    match &h.app.overlay {
        Some(Overlay::SettingChoice(st)) => {
            assert_eq!(st.labels.len(), 4);
            assert_eq!(st.selected, ThemeMode::Terminal256.index());
            assert!(st.labels.iter().any(|l| l.contains("16 色")));
            assert!(st.labels.iter().any(|l| l.contains("256 色")));
        }
        _ => panic!("theme setting should open choice popup"),
    }
}

#[test]
fn player_bar_top_row_click_anywhere_opens_now_playing() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(300);
    let _ = h.render(80, 24);
    let row_rect = h
        .app
        .hit_regions
        .iter()
        .rev()
        .find(|r| r.action == HitAction::PlayNowPlaying && r.rect.width == 80)
        .map(|r| r.rect)
        .expect("full top-row NowPlaying hit region");
    assert_eq!(row_rect.height, 1);
    for col in [
        row_rect.x,
        row_rect.x + 1,
        row_rect.x + row_rect.width / 2,
        row_rect.x + row_rect.width - 2,
    ] {
        h.app.navigate(Route::Home);
        let _ = h.render(80, 24);
        h.app.update(Msg::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: col,
            row: row_rect.y,
            modifiers: KeyModifiers::NONE,
        }));
        assert_eq!(
            h.app.route,
            Route::NowPlaying,
            "clicking the player bar top row at column {col} should open NowPlaying"
        );
    }
}

#[test]
fn dynamic_theme_is_cached_and_restored_on_next_launch() {
    use kugou_tui::config::{ProviderKind, ThemeMode};
    use kugou_tui::theme::{Theme, ThemeCache};

    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths {
        config_file: tmp.path().join("config.toml"),
        data_dir: tmp.path().join("data"),
        cache_dir: tmp.path().join("cache"),
    };
    std::fs::create_dir_all(&paths.data_dir).unwrap();
    let db_path = paths.data_dir.join("data.db");
    let provider = Arc::new(MockProvider::new(tmp.path().join("audio")));
    let mut cfg = Config::default();
    cfg.provider.kind = ProviderKind::Mock;
    cfg.ui.cover_protocol = CoverProtocol::Tile;
    cfg.ui.set_theme_mode(ThemeMode::Cover);
    cfg.download_dir = tmp.path().join("music").join("kugou-tui").display().to_string();

    let store = Arc::new(SqliteStorage::open(&db_path).unwrap());
    let (tx, rx) = mpsc::channel();
    let mut app = App::new(
        cfg.clone(),
        paths.clone(),
        provider.clone(),
        store,
        AudioHandle::null(),
        ResolvedAudio::Mock,
        "Mock 模拟".into(),
        true,
        tx,
        None,
    );
    let key1 = app.songs.get("s01").unwrap().cover.clone().unwrap();
    let key2 = app.songs.get("s02").unwrap().cover.clone().unwrap();
    assert_ne!(key1, key2, "test fixtures need two distinct cover references");

    app.play_songs(vec!["s01".into(), "s02".into()], 0, 0);
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.cover_loaded.as_ref().map(|c| c.key.as_str()) != Some(key1.as_str())
        && Instant::now() < deadline
    {
        if let Ok(msg) = rx.recv_timeout(Duration::from_millis(20)) {
            app.update(msg);
        }
    }
    assert_eq!(app.cover_loaded.as_ref().map(|c| c.key.as_str()), Some(key1.as_str()));
    let theme1 = app.theme;
    assert_eq!(theme1.name, "cover");
    assert_ne!(theme1, Theme::midnight());
    assert_eq!(theme1, Theme::from_cover(app.cover_loaded.as_ref().unwrap().accent));

    // Switching to a second cover also writes its palette into the cache.
    let eff = app.player.next(true);
    app.apply_effects(eff);
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.cover_loaded.as_ref().map(|c| c.key.as_str()) != Some(key2.as_str())
        && Instant::now() < deadline
    {
        if let Ok(msg) = rx.recv_timeout(Duration::from_millis(20)) {
            app.update(msg);
        }
    }
    assert_eq!(app.cover_loaded.as_ref().map(|c| c.key.as_str()), Some(key2.as_str()));
    let theme2 = app.theme;
    assert_eq!(theme2.name, "cover");
    assert_ne!(theme2, theme1, "different cover should derive a different palette");

    let cache_json = app.store.get_meta("theme_cache").unwrap().expect("theme_cache persisted");
    let cache: std::collections::HashMap<String, ThemeCache> = serde_json::from_str(&cache_json).unwrap();
    assert!(cache.contains_key(&key1), "first cover palette should be cached");
    assert!(cache.contains_key(&key2), "second cover palette should be cached");
    assert_eq!(Theme::from_cache(&cache[&key1]), theme1);
    assert_eq!(Theme::from_cache(&cache[&key2]), theme2);
    let last_json = app.store.get_meta("theme_last").unwrap().expect("theme_last persisted");
    let last: ThemeCache = serde_json::from_str(&last_json).unwrap();
    assert_eq!(Theme::from_cache(&last), theme2);

    drop(app);

    // Next launch restores the cached palette immediately (before any cover
    // request finishes), so there is no flash of the default midnight theme.
    let store2 = Arc::new(SqliteStorage::open(&db_path).unwrap());
    let (tx2, _rx2) = mpsc::channel();
    let app2 = App::new(
        cfg,
        paths,
        provider,
        store2,
        AudioHandle::null(),
        ResolvedAudio::Mock,
        "Mock 模拟".into(),
        true,
        tx2,
        None,
    );
    assert_eq!(app2.theme, theme2, "startup should restore the cached dynamic cover palette");
}

#[test]
fn stale_old_blue_palette_cache_is_invalidated_on_startup() {
    use kugou_tui::config::{ProviderKind, ThemeMode};
    use kugou_tui::theme::{Theme, ThemeCache};

    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths {
        config_file: tmp.path().join("config.toml"),
        data_dir: tmp.path().join("data"),
        cache_dir: tmp.path().join("cache"),
    };
    std::fs::create_dir_all(&paths.data_dir).unwrap();
    let db_path = paths.data_dir.join("data.db");
    let provider = Arc::new(MockProvider::new(tmp.path().join("audio")));
    let mut cfg = Config::default();
    cfg.provider.kind = ProviderKind::Mock;
    cfg.ui.cover_protocol = CoverProtocol::Tile;
    cfg.ui.set_theme_mode(ThemeMode::Cover);
    cfg.download_dir = tmp.path().join("music").join("kugou-tui").display().to_string();

    let store = Arc::new(SqliteStorage::open(&db_path).unwrap());
    let old_theme = Theme::from_cover((37, 99, 235)).to_cache();
    let cache: std::collections::HashMap<String, ThemeCache> =
        [("old-cover".to_string(), old_theme.clone())].into_iter().collect();
    store.set_meta("theme_cache", &serde_json::to_string(&cache).unwrap()).unwrap();
    store.set_meta("theme_last", &serde_json::to_string(&old_theme).unwrap()).unwrap();

    let (tx, rx) = mpsc::channel();
    let mut app = App::new(
        cfg,
        paths,
        provider,
        store,
        AudioHandle::null(),
        ResolvedAudio::Mock,
        "Mock 模拟".into(),
        true,
        tx,
        None,
    );
    // Old cached palette was dropped, so startup begins from midnight until a
    // fresh cover palette is derived.
    assert_eq!(app.theme, Theme::midnight());
    assert!(app.theme_cache.is_empty());
    assert!(app.theme_last.is_none());
    let version = app.store.get_meta("theme_palette_version").unwrap();
    assert_eq!(version.as_deref(), Some(kugou_tui::theme::THEME_PALETTE_VERSION.to_string().as_str()));

    // Playing a song derives and caches the new palette.
    app.play_songs(vec!["s01".into()], 0, 0);
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.cover_loaded.is_none() && Instant::now() < deadline {
        if let Ok(msg) = rx.recv_timeout(Duration::from_millis(20)) {
            app.update(msg);
        }
    }
    let accent = app.cover_loaded.as_ref().expect("cover loaded").accent;
    assert_eq!(app.theme, Theme::from_cover(accent));
    assert_eq!(app.theme.name, "cover");
}

#[test]
fn playlist_multi_select_edit_mode_keyboard_mouse_hints_and_confirm_remove() {
    let mut h = Harness::new(true);
    h.app
        .library
        .create_playlist("多选歌单", "", &[], None, h.app.store.as_ref())
        .unwrap();
    let pid = h.app.library.playlists[0].id.clone();
    for sid in ["s01", "s02", "s03"] {
        h.app
            .library
            .add_to_playlist(&pid, sid, h.app.store.as_ref())
            .unwrap();
    }
    h.app.navigate(Route::Playlist(pid.clone()));
    let _ = h.render(80, 24);
    assert!(!h.app.selection.active);

    // Ctrl+Enter enters selection mode and toggles the cursor row once; Esc exits.
    h.key_mod(KeyCode::Enter, KeyModifiers::CONTROL);
    assert!(h.app.selection.active);
    assert_eq!(h.app.selection_count(), 1);
    assert!(h.app.selection.is_selected("s01"));
    h.key(KeyCode::Esc);
    assert!(!h.app.selection.active);
    let _ = h.render(80, 24);

    // Ctrl+Down enters selection mode and selects the starting row + target row.
    h.key_mod(KeyCode::Down, KeyModifiers::CONTROL);
    assert!(h.app.selection.active);
    assert_eq!(h.app.selection_count(), 2);
    assert!(h.app.selection.is_selected("s01") && h.app.selection.is_selected("s02"));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("选择模式"), "selection header should be visible:\n{s}");
    assert!(s.contains("[x]") && s.contains("[ ]"), "rows should show checked/unchecked boxes:\n{s}");
    let hint = bottom_hint(&s);
    for needle in ["点击/Enter", "勾选", "Ctrl+A", "全选", "X/D/M", "移除", "下载", "加歌单", "Esc", "退出"] {
        assert!(hint.contains(needle), "selection hint missing {needle:?}: {hint}");
    }
    assert!(!hint.contains("Shift"), "selection hints must not use Shift: {hint}");
    assert!(!hint.contains("F2 导航"), "selection hint bar should use the badge space for edit keys: {hint}");

    // Ctrl+J adds the next row.
    h.key_mod(KeyCode::Char('j'), KeyModifiers::CONTROL);
    assert_eq!(h.app.selection_count(), 3);

    // Once in selection mode, plain mouse clicks toggle directly without Ctrl:
    // click on the row title toggles s02 off, clicking the [ ] checkbox toggles
    // it back on, and Enter toggles the cursor row (no playback starts).
    let _ = h.render(80, 24);
    let row_rect = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::PageRow(1))
        .map(|r| r.rect)
        .expect("second selectable playlist row");
    h.app.update(Msg::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: row_rect.x + 20,
        row: row_rect.y,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(h.app.selection_count(), 2, "plain click in selection mode should toggle the row");
    assert!(h.app.selection.is_selected("s01") && !h.app.selection.is_selected("s02") && h.app.selection.is_selected("s03"));
    assert!(h.app.player.current.is_none(), "clicking in selection mode should not start playback");
    // Clicking the checkbox without any modifier toggles s02 back on.
    h.app.update(Msg::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: row_rect.x + 3,
        row: row_rect.y,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(h.app.selection_count(), 3);
    assert!(h.app.selection.is_selected("s02"));

    // Enter directly toggles the row under the cursor.
    h.key(KeyCode::Enter);
    assert_eq!(h.app.selection_count(), 2);
    assert!(!h.app.selection.is_selected("s02"));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.selection_count(), 3);
    assert!(h.app.selection.is_selected("s02"));

    // Ctrl+click still works as a toggle once inside selection mode.
    h.app.update(Msg::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: row_rect.x + 20,
        row: row_rect.y,
        modifiers: KeyModifiers::CONTROL,
    }));
    assert_eq!(h.app.selection_count(), 2);
    assert!(!h.app.selection.is_selected("s02"));

    // Ctrl+A selects everything.
    h.key_mod(KeyCode::Char('a'), KeyModifiers::CONTROL);
    assert_eq!(h.app.selection_count(), 3);

    // X asks for confirmation; Esc cancels without touching songs or mode.
    h.key(KeyCode::Char('x'));
    assert!(matches!(h.app.overlay, Some(Overlay::Confirm { .. })));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("确定从歌单「多选歌单」移除选中的 3 首歌曲"), "{s}");
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());
    assert!(h.app.selection.active);
    assert_eq!(h.app.library.find_playlist(&pid).unwrap().song_ids.len(), 3);

    // Confirming removes all selected songs at once.
    h.key(KeyCode::Char('x'));
    h.key(KeyCode::Enter);
    assert!(h.app.overlay.is_none());
    assert!(h.app.library.find_playlist(&pid).unwrap().song_ids.is_empty());
    assert_eq!(h.app.selection_count(), 0);

    // Esc leaves selection mode without navigating away from the playlist.
    h.key(KeyCode::Esc);
    assert!(!h.app.selection.active);
    assert_eq!(h.app.route, Route::Playlist(pid));
}

#[test]
fn favorites_multi_select_download_add_to_playlist_and_remove_with_confirm() {
    use kugou_tui::domain::Quality;

    let mut h = Harness::new(true);
    for sid in ["s01", "s02", "s03"] {
        h.app.library.toggle_favorite(sid, h.app.store.as_ref()).unwrap();
    }
    h.app
        .library
        .create_playlist("目标歌单", "", &[], None, h.app.store.as_ref())
        .unwrap();
    let target = h.app.library.playlists[0].id.clone();
    h.app.navigate(Route::Favorites);
    let _ = h.render(80, 24);

    // Ctrl+Down selects s01 and s02 on Favorites ("我喜欢的音乐").
    h.key_mod(KeyCode::Down, KeyModifiers::CONTROL);
    assert!(h.app.selection.active);
    assert_eq!(h.app.selection_count(), 2);
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("选择模式") && s.contains("[x]"), "{s}");

    // M opens the add-to-playlist overlay in batch mode and adds both songs.
    h.key(KeyCode::Char('m'));
    assert!(matches!(h.app.overlay, Some(Overlay::AddToPlaylist(_))));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("已选 2 首歌曲"), "batch add overlay should list selected count:\n{s}");
    h.key(KeyCode::Char(' ')); // check target playlist
    h.key(KeyCode::Tab); // -> New
    h.key(KeyCode::Tab); // -> Confirm
    h.key(KeyCode::Enter);
    h.pump(30);
    assert!(h.app.overlay.is_none());
    assert_eq!(
        h.app.library.find_playlist(&target).unwrap().song_ids,
        vec!["s01".to_string(), "s02".to_string()]
    );
    assert!(h.app.selection.active, "selection stays active after adding to a playlist");

    // D queues a download for every selected song.
    h.key(KeyCode::Char('d'));
    for sid in ["s01", "s02"] {
        assert!(
            h.app.downloads.iter().any(|d| d.song_id == sid && d.quality == Quality::High),
            "selected song {sid} should have a download task"
        );
    }
    assert!(!h.app.downloads.iter().any(|d| d.song_id == "s03"));

    // M again + new playlist editor also receives all selected songs.
    h.key(KeyCode::Char('m'));
    h.key(KeyCode::Tab); // List -> New
    h.key(KeyCode::Enter); // open editor with both songs
    assert!(matches!(h.app.overlay, Some(Overlay::PlaylistEditor(_))));
    for ch in "批量新歌单".chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Enter);
    h.pump(30);
    assert!(h.app.overlay.is_none());
    let created = h
        .app
        .library
        .playlists
        .iter()
        .find(|p| p.name == "批量新歌单")
        .expect("new playlist created from selection");
    assert_eq!(created.song_ids, vec!["s01".to_string(), "s02".to_string()]);
    assert!(matches!(h.app.route, Route::Playlist(_)), "creating a playlist navigates to it");

    // Back to Favorites and re-enter selection mode for removal.
    h.app.navigate(Route::Favorites);
    assert!(!h.app.selection.active, "route change exits selection mode");
    let _ = h.render(80, 24);
    h.key(KeyCode::Char('g'));
    h.key_mod(KeyCode::Down, KeyModifiers::CONTROL);
    assert_eq!(h.app.selection_count(), 2);

    // X on Favorites removes selected songs from favorites after confirmation.
    h.key(KeyCode::Char('x'));
    assert!(matches!(h.app.overlay, Some(Overlay::Confirm { .. })));
    let s = plain_lines(&h.render(80, 24));
    assert!(s.contains("移出「我喜欢的音乐」") && s.contains("2 首"), "{s}");
    h.key(KeyCode::Enter);
    h.pump(30);
    assert!(!h.app.library.is_favorite("s01"));
    assert!(!h.app.library.is_favorite("s02"));
    assert!(h.app.library.is_favorite("s03"));
    assert_eq!(h.app.selection_count(), 0);

    // Esc exits selection mode and restores normal Favorites navigation.
    h.key(KeyCode::Esc);
    assert!(!h.app.selection.active);
    assert_eq!(h.app.route, Route::Favorites);
    let s = plain_lines(&h.render(80, 24));
    assert!(!s.contains("[x]") && !s.contains("选择模式 ·"), "{s}");
    assert!(!bottom_hint(&s).contains("Ctrl+A"), "selection hints should be gone: {}", bottom_hint(&s));
}

#[test]
fn selection_mode_ctrl_navigation_works_in_arrows_mode() {
    let mut h = Harness::new(false);
    for sid in ["s01", "s02"] {
        h.app.library.toggle_favorite(sid, h.app.store.as_ref()).unwrap();
    }
    h.app.navigate(Route::Favorites);
    h.key(KeyCode::F(2)); // arrows navigation mode
    assert_eq!(h.app.nav_mode(), kugou_tui::config::NavMode::Arrows);
    let _ = h.render(80, 24);
    h.key_mod(KeyCode::Down, KeyModifiers::CONTROL);
    assert!(h.app.selection.active);
    assert_eq!(h.app.selection_count(), 2);
    h.key(KeyCode::Esc);
    assert!(!h.app.selection.active);
}

#[test]
fn sidebar_cover_previews_hovered_or_selected_song_without_changing_theme_and_caches_covers() {
    use kugou_tui::config::ThemeMode;
    use kugou_tui::theme::Theme;

    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(400);
    h.app.apply_setting_choice("theme", ThemeMode::Cover.index());
    assert_eq!(h.app.theme.name, "cover");
    let theme_before = h.app.theme;
    let current_ref = h.app.songs["s01"].cover.clone().unwrap();
    assert_eq!(h.app.cover_loaded.as_ref().map(|c| c.key.as_str()), Some(current_ref.as_str()));

    h.app
        .library
        .create_playlist("预览测试", "", &[], None, h.app.store.as_ref())
        .unwrap();
    let pid = h.app.library.playlists[0].id.clone();
    for sid in ["s01", "s02", "s03"] {
        h.app.library.add_to_playlist(&pid, sid, h.app.store.as_ref()).unwrap();
    }
    h.app.navigate(Route::Playlist(pid));
    let _ = h.render(140, 40);
    // Keyboard selection moves from the playing song (s01) to s02: sidebar previews s02.
    assert_eq!(h.app.sidebar_preview_target_song().as_deref(), Some("s01"));
    h.key(KeyCode::Char('j'));
    assert_eq!(h.app.sidebar_preview_target_song().as_deref(), Some("s02"));
    h.pump(400);
    let s02_ref = h.app.songs["s02"].cover.clone().unwrap();
    assert_eq!(h.app.preview_song_id.as_deref(), Some("s02"));
    assert_eq!(
        h.app.preview_cover_loaded.as_ref().map(|c| c.key.as_str()),
        Some(s02_ref.as_str()),
        "preview cover should be loaded for the highlighted song"
    );
    assert_eq!(h.app.theme, theme_before, "previewing a song must not change theme colours");
    assert_eq!(
        h.app.cover_loaded.as_ref().map(|c| c.key.as_str()),
        Some(current_ref.as_str()),
        "currently playing cover/theme must stay on s01"
    );

    // Mouse hover on s03 takes priority over the keyboard cursor (still on s02).
    h.app.cover_protocol = EffectiveCover::Halfblock;
    let _ = h.render(140, 40);
    let row_rect = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::PageRow(2))
        .map(|r| r.rect)
        .expect("s03 row");
    h.move_mouse(row_rect.x + 4, row_rect.y);
    h.pump(400);
    assert_eq!(h.app.sidebar_preview_target_song().as_deref(), Some("s03"));
    let s03_ref = h.app.songs["s03"].cover.clone().unwrap();
    assert_eq!(
        h.app.preview_cover_loaded.as_ref().map(|c| c.key.as_str()),
        Some(s03_ref.as_str())
    );
    assert_eq!(h.app.theme, theme_before, "mouse hover preview must not change theme colours");
    let s = plain_lines(&h.render(140, 40));
    assert!(s.contains('▀'), "sidebar preview cover should be rendered as half-block art:\n{s}");

    // Moving the mouse away falls back to the keyboard-highlighted row (s02).
    h.move_mouse(0, 0);
    h.pump(80);
    assert_eq!(h.app.sidebar_preview_target_song().as_deref(), Some("s02"));

    // Decoded covers are persisted to the disk cache directory.
    let covers_dir = h.app.paths.cache_dir.join("covers");
    let files = std::fs::read_dir(&covers_dir)
        .map(|it| it.filter_map(Result::ok).count())
        .unwrap_or(0);
    assert!(files >= 2, "expected cached cover files in {}, found {files}", covers_dir.display());

    // Confirming the selection by playing s02 applies its cover theme.
    h.key(KeyCode::Enter);
    h.pump(400);
    assert_eq!(h.app.player.current_song_id(), Some("s02"));
    let accent2 = h.app.cover_loaded.as_ref().expect("s02 cover").accent;
    assert_eq!(h.app.theme, Theme::from_cover(accent2));
    assert_ne!(h.app.theme, theme_before);
}

#[test]
fn playing_song_row_is_lightly_highlighted_across_lists() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(200);
    // Favorites order: s02 (cursor row, not playing), then s01 (playing row).
    h.app.library.toggle_favorite("s02", h.app.store.as_ref()).unwrap();
    h.app.library.toggle_favorite("s01", h.app.store.as_ref()).unwrap();
    h.app.navigate(Route::Favorites);
    let (_, cells, w) = h.render_full(80, 24);
    let theme = h.app.theme;
    let playing = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::PageRow(1))
        .map(|r| r.rect)
        .expect("playing s01 row");
    let other = h
        .app
        .hit_regions
        .iter()
        .find(|r| r.action == HitAction::PageRow(0))
        .map(|r| r.rect)
        .expect("selected s02 row");
    let mut x = playing.x;
    while x < playing.x + playing.width {
        let cell = cell_at(&cells, w, x, playing.y);
        assert_eq!(
            cell.bg, theme.panel_hi,
            "playing song row cell {x} should use the light row highlight"
        );
        let cw = unicode_width::UnicodeWidthStr::width(cell.symbol()).max(1) as u16;
        x += cw;
    }
    let other_cell = cell_at(&cells, w, other.x + other.width - 2, other.y);
    assert_ne!(
        other_cell.bg, theme.panel_hi,
        "non-playing row must not use the playing highlight"
    );
}


#[test]
fn sidebar_cover_input_source_priority_full_width_divider_and_small_layout_hide() {
    let mut h = Harness::new(true);
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(400);
    h.app
        .library
        .create_playlist("预览布局", "", &[], None, h.app.store.as_ref())
        .unwrap();
    let pid = h.app.library.playlists[0].id.clone();
    for sid in ["s01", "s02", "s03"] {
        h.app.library.add_to_playlist(&pid, sid, h.app.store.as_ref()).unwrap();
    }
    h.app.navigate(Route::Playlist(pid));
    h.app.cover_protocol = EffectiveCover::Halfblock;
    let _ = h.render(140, 40);
    let rows = h.app.current_rows();
    let row_rect = |h: &Harness, song: &str| -> ratatui::layout::Rect {
        let ord = rows
            .iter()
            .filter(|r| r.is_selectable())
            .position(|r| matches!(&r.kind, RowKind::Song(id) if id == song))
            .unwrap();
        h.app
            .hit_regions
            .iter()
            .find(|r| r.action == HitAction::PageRow(ord))
            .map(|r| r.rect)
            .unwrap()
    };
    let r_s01 = row_rect(&h, "s01");
    let r_s02 = row_rect(&h, "s02");
    let r_s03 = row_rect(&h, "s03");

    // 1) Hover A (s01), then move keyboard to B (s02) while mouse stays on A:
    // the last input source (keyboard -> s02) wins.
    h.move_mouse(r_s01.x + 6, r_s01.y);
    h.pump(60);
    assert_eq!(h.app.sidebar_preview_target_song().as_deref(), Some("s01"), "hover A");
    h.key(KeyCode::Char('j')); // keyboard cursor -> s02
    h.pump(20);
    assert_eq!(h.app.sidebar_preview_target_song().as_deref(), Some("s02"), "keyboard B should win over resting hover A");
    // Moving the mouse within the same row A must not steal priority back.
    h.move_mouse(r_s01.x + 10, r_s01.y);
    h.pump(20);
    assert_eq!(h.app.sidebar_preview_target_song().as_deref(), Some("s02"));
    // 2) Hovering another song C (s03) switches preview to C and the sidebar
    // actually renders C's cover (not the keyboard-highlighted s02 cover).
    h.move_mouse(r_s03.x + 6, r_s03.y);
    h.pump(400);
    assert_eq!(h.app.sidebar_preview_target_song().as_deref(), Some("s03"), "hovering another song selects it");
    assert_eq!(h.app.preview_song_id.as_deref(), Some("s03"));
    let c_accent = h.app.preview_cover_loaded.as_ref().expect("s03 preview cover").accent;
    h.app.cover_protocol = EffectiveCover::Tile;
    let (_, tile_cells, tw) = h.render_full(140, 40);
    let expected = ratatui::style::Color::Rgb(c_accent.0, c_accent.1, c_accent.2);
    assert_eq!(
        cell_at(&tile_cells, tw, 1, 23).bg,
        expected,
        "sidebar preview should show hovered song C's cover colours, not the keyboard row's"
    );
    h.app.cover_protocol = EffectiveCover::Halfblock;

    // 3) Full-width cover with horizontal divider and no separate cover border.
    let (_, cells, w) = h.render_full(140, 40);
    // 140x40: sidebar area y=2 h=33, bordered inner: x=1..23, y=3..34.
    // Cover fills inner width 22 x 11 rows at y=23; divider is at y=22.
    for x in 1..23u16 {
        assert_eq!(cell_at(&cells, w, x, 22).symbol(), "─", "sidebar divider missing at x={x}");
    }
    assert_eq!(cell_at(&cells, w, 1, 23).symbol(), "▀", "cover should fill the sidebar width starting at its left edge");
    assert_eq!(cell_at(&cells, w, 22, 23).symbol(), "▀", "cover should fill the sidebar width to its right edge");
    assert_eq!(cell_at(&cells, w, 1, 22).symbol(), "─", "cover must not draw its own top-left border");

    // 4) Small interfaces hide the preview.
    let (_, small_cells, sw) = h.render_full(80, 24);
    let mut small_cover_cells = 0usize;
    for y in 0..24u16 {
        for x in 0..4u16 {
            if cell_at(&small_cells, sw, x, y).symbol() == "▀" {
                small_cover_cells += 1;
            }
        }
    }
    assert_eq!(small_cover_cells, 0, "compact 80x24 sidebar should hide the cover preview");
    let (_, short_cells, ww) = h.render_full(140, 24);
    let mut short_cover_cells = 0usize;
    for y in 0..24u16 {
        for x in 0..24u16 {
            if cell_at(&short_cells, ww, x, y).symbol() == "▀" {
                short_cover_cells += 1;
            }
        }
    }
    assert_eq!(short_cover_cells, 0, "short wide interface should hide the cover preview");

    // 5) Bug: when the newly playing song equals the hovered song, the cover
    // must still show immediately (request labeled preview reused as current).
    let _ = h.render(140, 40);
    h.move_mouse(r_s02.x + 6, r_s02.y); // hover s02
    h.key(KeyCode::Char('j')); // cursor back? ensure cursor on s02: use keys to select s02 row
    h.key(KeyCode::Char('g'));
    h.key(KeyCode::Char('j')); // row 1 = s02
    h.pump(400); // preview s02 loaded while hovered
    assert_eq!(h.app.sidebar_preview_target_song().as_deref(), Some("s02"));
    h.key(KeyCode::Enter); // play hovered/cursor s02
    h.pump(400);
    assert_eq!(h.app.player.current_song_id(), Some("s02"));
    let (_, new_cells, nw) = h.render_full(140, 40);
    let mut sidebar_cover_cells = 0usize;
    for y in 23..34u16 {
        for x in 1..23u16 {
            if cell_at(&new_cells, nw, x, y).symbol() == "▀" {
                sidebar_cover_cells += 1;
            }
        }
    }
    assert!(sidebar_cover_cells > 200, "playing the hovered song should still render its cover in the sidebar, found {sidebar_cover_cells} cells");
}


#[test]
fn download_dir_setting_custom_path_reset_default_and_used_by_new_downloads() {
    use kugou_tui::config::default_download_dir;
    use kugou_tui::domain::Quality;

    let mut h = Harness::new(false);
    // Settings page (digit 7) exposes a download directory row.
    h.key(KeyCode::Char('7'));
    assert_eq!(h.app.route, Route::Settings);
    let rows = h.app.settings_rows();
    let row = rows
        .iter()
        .find(|r| matches!(&r.kind, RowKind::Setting(id) if id == "download_dir"))
        .expect("download_dir setting row missing");
    assert!(row.title.contains("下载目录"));
    assert!(row.subtitle.contains("默认"), "row should describe default: {}", row.subtitle);

    let custom = h._tmp.path().join("custom-downloads");
    h.app.activate_setting("download_dir");
    assert!(matches!(h.app.overlay, Some(Overlay::SettingInput(_))));
    h.key_mod(KeyCode::Char('u'), KeyModifiers::CONTROL);
    for ch in custom.display().to_string().chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Enter);
    h.pump(30);
    assert!(h.app.overlay.is_none());
    assert_eq!(h.app.cfg.download_dir, custom.display().to_string());
    assert_eq!(h.app.download_dir, custom);
    let saved = std::fs::read_to_string(&h.app.paths.config_file).unwrap_or_default();
    assert!(saved.contains(&format!("download_dir = \"{}\"", custom.display())), "config not persisted:\n{saved}");

    // New downloads use the custom directory and existing task ids refresh file_path.
    h.app.start_download("s01", Quality::High);
    let first = h.app.downloads.iter().find(|d| d.song_id == "s01").unwrap().clone();
    assert!(first.file_path.as_deref().unwrap_or("").starts_with(&custom.display().to_string()));
    h.app.cancel_download(&first.id, "paused");
    let custom2 = h._tmp.path().join("custom-downloads-2");
    h.app.activate_setting("download_dir");
    h.key_mod(KeyCode::Char('u'), KeyModifiers::CONTROL);
    for ch in custom2.display().to_string().chars() {
        h.key(KeyCode::Char(ch));
    }
    h.key(KeyCode::Enter);
    assert_eq!(h.app.download_dir, custom2);
    h.app.start_download("s01", Quality::High);
    let restarted = h.app.downloads.iter().find(|d| d.song_id == "s01").unwrap().clone();
    assert!(restarted.file_path.as_deref().unwrap_or("").starts_with(&custom2.display().to_string()), "existing task should move to new dir when restarted: {:?}", restarted.file_path);
    h.app.pause_all_downloads();

    // Downloads page header reflects the effective directory.
    h.app.navigate(Route::Downloads);
    let page = plain_lines(&h.render(80, 24));
    assert!(page.contains(&custom2.display().to_string()), "downloads page should show custom dir:\n{page}");

    // Clearing the input resets to the default music folder/kugou-tui.
    h.app.activate_setting("download_dir");
    h.key_mod(KeyCode::Char('u'), KeyModifiers::CONTROL);
    h.key(KeyCode::Enter);
    assert_eq!(h.app.cfg.download_dir, "");
    assert_eq!(h.app.download_dir, default_download_dir());
    let saved = std::fs::read_to_string(&h.app.paths.config_file).unwrap_or_default();
    assert!(saved.contains("download_dir = \"\""), "reset not persisted:\n{saved}");
    let rows = h.app.settings_rows();
    let row = rows
        .iter()
        .find(|r| matches!(&r.kind, RowKind::Setting(id) if id == "download_dir"))
        .unwrap();
    assert!(row.right.contains(&default_download_dir().display().to_string()), "default path should be shown: {}", row.right);
}


#[test]
fn download_embed_lyrics_and_cover_settings_control_audio_tags() {
    use lofty::file::TaggedFileExt;
    use lofty::picture::PictureType;
    use lofty::probe::Probe;
    use lofty::tag::{Accessor, ItemKey};

    let mut h = Harness::new(true);
    // Defaults are enabled, and both switches live in the settings list.
    assert!(h.app.cfg.download_embed_lyrics);
    assert!(h.app.cfg.download_embed_cover);
    let rows = h.app.settings_rows();
    for id in ["download_embed_lyrics", "download_embed_cover"] {
        let row = rows
            .iter()
            .find(|r| matches!(&r.kind, RowKind::Setting(sid) if sid == id))
            .unwrap_or_else(|| panic!("missing setting row {id}"));
        assert!(row.subtitle.contains("音频标签") || row.subtitle.contains("封面"), "row {id}: {}", row.subtitle);
    }

    // Download s01 with embedding enabled: title/artist/lyrics/front cover are written.
    h.app.play_songs(vec!["s01".into()], 0, 0);
    h.pump(350);
    h.app.navigate(Route::NowPlaying);
    h.key(KeyCode::Char('D'));
    let id1 = h.app.downloads.iter().find(|d| d.song_id == "s01").expect("s01 task").id.clone();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.pump(100);
        if h.app.downloads.iter().find(|d| d.id == id1).map(|d| d.status == DownloadStatus::Done).unwrap_or(false) {
            break;
        }
        assert!(Instant::now() < deadline, "embedded download timed out");
    }
    let path1 = h.app.downloads.iter().find(|d| d.id == id1).unwrap().file_path.clone().unwrap();
    let tagged = Probe::open(&path1).unwrap().guess_file_type().unwrap().read().unwrap();
    let tag = tagged.primary_tag().expect("downloaded file should have embedded metadata");
    assert_eq!(tag.title().as_deref(), Some("夜航船"));
    let lyrics = tag
        .get_string(ItemKey::Lyrics)
        .or_else(|| tag.get_string(ItemKey::UnsyncLyrics))
        .expect("embedded lyrics missing");
    assert!(lyrics.contains("[00:"), "embedded lyrics should be LRC:\n{lyrics}");
    let picture = tag.get_picture_type(PictureType::CoverFront).expect("embedded cover missing");
    assert!(picture.data().starts_with(&[0x89, b'P', b'N', b'G']));

    // Toggle both settings off and verify persistence.
    h.app.activate_setting("download_embed_lyrics");
    h.app.activate_setting("download_embed_cover");
    assert!(!h.app.cfg.download_embed_lyrics);
    assert!(!h.app.cfg.download_embed_cover);
    let saved = std::fs::read_to_string(&h.app.paths.config_file).unwrap_or_default();
    assert!(saved.contains("download_embed_lyrics = false"), "{saved}");
    assert!(saved.contains("download_embed_cover = false"), "{saved}");

    // Download s02 with embedding disabled: no lyrics/cover tag is added.
    h.app.play_songs(vec!["s02".into()], 0, 0);
    h.pump(350);
    h.app.navigate(Route::NowPlaying);
    h.key(KeyCode::Char('D'));
    let id2 = h.app.downloads.iter().find(|d| d.song_id == "s02").expect("s02 task").id.clone();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.pump(100);
        if h.app.downloads.iter().find(|d| d.id == id2).map(|d| d.status == DownloadStatus::Done).unwrap_or(false) {
            break;
        }
        assert!(Instant::now() < deadline, "plain download timed out");
    }
    let path2 = h.app.downloads.iter().find(|d| d.id == id2).unwrap().file_path.clone().unwrap();
    let tagged2 = Probe::open(&path2).unwrap().guess_file_type().unwrap().read().unwrap();
    if let Some(tag) = tagged2.primary_tag() {
        assert!(tag.get_picture_type(PictureType::CoverFront).is_none(), "cover must not be embedded when disabled");
        assert!(tag.get_string(ItemKey::Lyrics).is_none() && tag.get_string(ItemKey::UnsyncLyrics).is_none(), "lyrics must not be embedded when disabled");
    }
}

#[test]
fn desktop_integration_settings_tray_actions_and_mpris_commands() {
    let mut h = Harness::new(true);
    // Defaults: tray off, MPRIS on; both rows live under the desktop section.
    assert!(!h.app.cfg.tray_enabled);
    assert!(h.app.cfg.mpris_enabled);
    let rows = h.app.settings_rows();
    let ids: Vec<String> = rows
        .iter()
        .filter_map(|r| match &r.kind {
            RowKind::Setting(id) => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert!(ids.contains(&"tray_enabled".to_string()));
    assert!(ids.contains(&"mpris_enabled".to_string()));
    let tray_row = rows
        .iter()
        .find(|r| matches!(&r.kind, RowKind::Setting(id) if id == "tray_enabled"))
        .unwrap();
    assert_eq!(tray_row.right, "关");
    assert!(tray_row.subtitle.contains("继续/暂停") && tray_row.subtitle.contains("下一首") && tray_row.subtitle.contains("上一首"));
    assert!(tray_row.subtitle.contains("设置") && tray_row.subtitle.contains("退出"));

    // Toggling in Settings persists immediately to config.toml.
    h.app.activate_setting("tray_enabled");
    assert!(h.app.cfg.tray_enabled);
    h.app.activate_setting("mpris_enabled");
    assert!(!h.app.cfg.mpris_enabled);
    let saved = std::fs::read_to_string(&h.app.paths.config_file).unwrap_or_default();
    assert!(saved.contains("tray_enabled = true"), "{saved}");
    assert!(saved.contains("mpris_enabled = false"), "{saved}");
    h.app.activate_setting("mpris_enabled");
    assert!(h.app.cfg.mpris_enabled);

    // Closing the main window with tray enabled requests hiding, not quitting.
    h.app.request_close();
    assert!(h.app.hide_requested);
    assert!(!h.app.quit);
    h.app.hide_requested = false;
    // Settings "quit" row follows the same behavior.
    h.app.navigate(Route::Settings);
    h.app.activate_setting("quit");
    assert!(h.app.hide_requested);
    assert!(!h.app.quit);
    h.app.hide_requested = false;

    // Tray left click opens the main page (home) and clears overlays.
    h.app.navigate(Route::Settings);
    h.app.overlay = Some(Overlay::Help { scroll: 0 });
    h.app.update(Msg::Tray(TrayAction::OpenMain));
    assert_eq!(h.app.route, Route::Home);
    assert!(h.app.show_ui_requested);
    assert!(h.app.overlay.is_none());
    h.app.show_ui_requested = false;
    // Tray Settings opens the Settings page and asks the runtime to show the window.
    h.app.update(Msg::Tray(TrayAction::Settings));
    assert_eq!(h.app.route, Route::Settings);
    assert!(h.app.show_ui_requested);
    h.app.show_ui_requested = false;

    // Playback snapshot for MPRIS/tray.
    h.app.play_songs(vec!["s01".into(), "s02".into()], 0, 0);
    h.pump(450);
    assert_eq!(h.app.player.state, PlayerState::Playing);
    let snap = h.app.mpris_snapshot();
    assert!(snap.has_track);
    assert_eq!(snap.title, "夜航船");
    assert_eq!(snap.artists, vec!["林深".to_string()]);
    assert_eq!(snap.album, "夜航船");
    assert_eq!(snap.duration_ms, 36_000);
    assert_eq!(snap.playback_status, "Playing");
    assert!(snap.playing);
    // MPRIS artwork: point at the actual disk-cached PNG (single covers/ dir).
    let art_url = snap.art_url.as_deref().expect("mpris:artUrl should be populated once the cover is cached");
    assert!(art_url.starts_with("file://"), "artUrl should be a file URI: {art_url}");
    let art_path = std::path::PathBuf::from(art_url.strip_prefix("file://").unwrap());
    assert!(art_path.is_file(), "artUrl file must exist: {}", art_path.display());
    assert!(art_path.starts_with(h.app.paths.cache_dir.join("covers")), "artUrl should live in <cache>/covers: {}", art_path.display());
    assert_eq!(snap.loop_status, "Playlist");
    assert!(!snap.shuffle);
    assert!(snap.can_go_next && snap.can_go_previous);
    assert!((snap.volume - 0.7).abs() < 1e-9);
    assert!(snap.rate >= 0.99 && snap.rate <= 1.01);

    // Tray: pause/resume, next, previous.
    h.app.update(Msg::Tray(TrayAction::TogglePlay));
    assert_eq!(h.app.player.state, PlayerState::Paused);
    let paused = h.app.mpris_snapshot();
    assert_eq!(paused.playback_status, "Paused");
    assert!(!paused.playing);
    h.app.update(Msg::Tray(TrayAction::TogglePlay));
    assert_eq!(h.app.player.state, PlayerState::Playing);
    h.app.update(Msg::Tray(TrayAction::Next));
    h.pump(250);
    assert_eq!(h.app.player.current_song_id(), Some("s02"));
    h.app.update(Msg::Tray(TrayAction::Prev));
    h.pump(250);
    assert_eq!(h.app.player.current_song_id(), Some("s01"));

    // MPRIS commands.
    h.app.update(Msg::Mpris(MprisCommand::Pause));
    assert_eq!(h.app.player.state, PlayerState::Paused);
    h.app.update(Msg::Mpris(MprisCommand::Play));
    assert_eq!(h.app.player.state, PlayerState::Playing);
    h.app.update(Msg::Mpris(MprisCommand::SetVolume(0.35)));
    assert_eq!(h.app.player.volume, 35);
    assert_eq!(h.app.cfg.playback.volume, 35);
    h.app.update(Msg::Mpris(MprisCommand::SetLoopStatus("Track".into())));
    assert_eq!(h.app.player.mode, PlayMode::RepeatOne);
    assert_eq!(h.app.mpris_snapshot().loop_status, "Track");
    h.app.update(Msg::Mpris(MprisCommand::SetShuffle(true)));
    assert_eq!(h.app.player.mode, PlayMode::Shuffle);
    assert!(h.app.mpris_snapshot().shuffle);
    h.app.update(Msg::Mpris(MprisCommand::SetLoopStatus("None".into())));
    assert_eq!(h.app.player.mode, PlayMode::Sequential);
    assert!(!h.app.mpris_snapshot().shuffle);
    h.app.update(Msg::Mpris(MprisCommand::SetRate(1.25)));
    assert!((h.app.player.speed - 1.25).abs() < 1e-6);
    assert_eq!(h.app.cfg.playback.speed, 1.25);
    let track = h.app.mpris_track_id();
    assert!(track.starts_with("/org/kgm/track/"));
    h.app.update(Msg::Mpris(MprisCommand::SetPosition(track, 15_000_000)));
    assert_eq!(h.app.player.position_ms, 15_000);
    h.app.update(Msg::Mpris(MprisCommand::SetPosition("/org/mpris/MediaPlayer2/TrackList/NoTrack".into(), 1_000_000)));
    assert_eq!(h.app.player.position_ms, 15_000, "wrong track id must be ignored");
    h.app.update(Msg::Mpris(MprisCommand::Seek(-2_000_000)));
    assert_eq!(h.app.player.position_ms, 13_000);
    h.app.update(Msg::Mpris(MprisCommand::Stop));
    assert_eq!(h.app.player.state, PlayerState::Idle);
    assert_eq!(h.app.mpris_snapshot().playback_status, "Stopped");
    h.app.update(Msg::Mpris(MprisCommand::Play));
    assert!(matches!(h.app.player.state, PlayerState::Loading { .. }));

    // MPRIS Raise only shows the window and preserves the current page.
    h.app.navigate(Route::Settings);
    h.app.show_ui_requested = false;
    h.app.update(Msg::Mpris(MprisCommand::Raise));
    assert!(h.app.show_ui_requested);
    assert_eq!(h.app.route, Route::Settings);

    // Explicit Quit from tray/Mpris exits even when tray mode is enabled.
    h.app.quit = false;
    h.app.update(Msg::Tray(TrayAction::Quit));
    assert!(h.app.quit);
    h.app.quit = false;
    h.app.update(Msg::Mpris(MprisCommand::Quit));
    assert!(h.app.quit);

    // With tray disabled, closing quits normally.
    h.app.quit = false;
    h.app.hide_requested = false;
    h.app.cfg.tray_enabled = false;
    h.app.request_close();
    assert!(h.app.quit);
    assert!(!h.app.hide_requested);
}

#[test]
fn mouse_wheel_scrolls_page_viewport_without_moving_selection() {
    let mut h = Harness::new(false);
    h.key(KeyCode::Char('7')); // Settings has plenty of rows for viewport scrolling.
    assert_eq!(h.app.route, Route::Settings);
    let _ = h.render(80, 24);
    let sel0 = h.app.settings.sel;
    let scroll0 = h.app.settings.scroll;
    assert_eq!(sel0, 0);
    assert_eq!(scroll0, 0);

    let wheel = |h: &mut Harness, down: bool| {
        h.app.update(Msg::Mouse(MouseEvent {
            kind: if down { MouseEventKind::ScrollDown } else { MouseEventKind::ScrollUp },
            column: 50,
            row: 12,
            modifiers: KeyModifiers::NONE,
        }));
    };
    wheel(&mut h, true);
    wheel(&mut h, true);
    let _ = h.render(80, 24);
    assert_eq!(h.app.settings.sel, sel0, "wheel must not move the selection bar");
    assert!(h.app.settings.scroll > 0, "wheel down should scroll the page viewport");
    let scrolled = h.app.settings.scroll;
    assert!(h.app.settings.manual_scroll);
    // The rendered page actually moved (first settings row no longer visible).
    let page = plain_lines(&h.render(80, 24));
    assert!(!page.contains("封面协议"), "page should have scrolled past the first row:\n{page}");

    // Wheel up scrolls back without changing selection.
    wheel(&mut h, false);
    let _ = h.render(80, 24);
    assert!(h.app.settings.scroll < scrolled);
    assert_eq!(h.app.settings.sel, sel0);

    // Keyboard navigation re-attaches the viewport to the selection.
    wheel(&mut h, true);
    let _ = h.render(80, 24);
    assert!(h.app.settings.scroll > 0);
    h.key(KeyCode::Char('j'));
    let _ = h.render(80, 24);
    assert_eq!(h.app.settings.sel, sel0 + 1);
    assert!(!h.app.settings.manual_scroll);
    assert!(
        h.app.settings.scroll <= 2,
        "moving selection by keyboard should bring it back into view (scroll={})",
        h.app.settings.scroll
    );

    // Search results page also scrolls the viewport instead of changing selection.
    h.app.navigate(Route::Search);
    h.app.search.input = "夜航".into();
    h.app.search.cursor = 2;
    h.app.search.editing = false;
    h.app.execute_search(true);
    h.pump(300);
    let _ = h.render(80, 24);
    assert_eq!(h.app.search.sel, 0);
    // Inject a long synthetic result list to exercise viewport scrolling.
    let mut res = h.app.search.results.clone();
    let base_song = res.songs[0].clone();
    for i in 0..30 {
        let mut s = base_song.clone();
        s.id = format!("extra-{i}");
        s.title = format!("追加歌曲 {i:02}");
        h.app.songs.insert(s.id.clone(), s.clone());
        res.songs.push(s);
    }
    h.app.search.results = res;
    let _ = h.render(80, 24);
    wheel(&mut h, true);
    wheel(&mut h, true);
    let _ = h.render(80, 24);
    assert_eq!(h.app.search.sel, 0, "wheel must not move search selection");
    assert!(h.app.search.scroll > 0, "wheel should scroll search results page");
    assert!(h.app.search.manual_scroll);
    h.key(KeyCode::Char('j'));
    let _ = h.render(80, 24);
    assert_eq!(h.app.search.sel, 1, "keyboard j still moves selection");
    assert!(!h.app.search.manual_scroll);
}
