//! Keyboard and mouse routing.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::app::*;
use crate::config::NavMode;
use crate::domain::*;

impl App {
    // -----------------------------------------------------------------------
    // Keyboard entry point
    // -----------------------------------------------------------------------

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        self.dirty = true;

        // Global quit: Ctrl+C always works, even inside inputs/overlays.
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C')) {
            self.persist_player();
            self.save_config();
            self.quit = true;
            return;
        }

        if self.overlay.is_some() {
            self.handle_overlay_key(key);
            return;
        }

        if self.route == Route::Search && self.search.editing {
            self.handle_search_input(key);
            return;
        }

        // Esc exits playlist/Favorites multi-select mode before any page
        // navigation shortcut (an open overlay above still takes priority).
        if key.code == KeyCode::Esc && self.selection.active {
            self.exit_selection_mode();
            return;
        }

        // Focus-specific handlers may consume the key first.
        if self.focus == FocusPane::Sidebar && self.handle_sidebar_key(key) {
            return;
        }
        if self.focus == FocusPane::PlayerBar && self.handle_player_bar_key(key) {
            return;
        }
        if self.focus == FocusPane::Content && self.handle_content_key(key) {
            return;
        }
        self.handle_global_key(key);
    }

    fn handle_search_input(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('u') | KeyCode::Char('U') => {
                    self.search.input.clear();
                    self.search.cursor = 0;
                    self.search.pending_since = None;
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Esc => {
                self.search.editing = false;
            }
            KeyCode::Enter => {
                self.search.editing = false;
                self.search.explicit_submit = true;
                self.execute_search(true);
            }
            KeyCode::Tab => {
                self.toggle_now_playing();
            }
            _ => {
                let mut input = std::mem::take(&mut self.search.input);
                let mut cursor = self.search.cursor;
                if apply_text_key(key, &mut input, &mut cursor) {
                    clamp_cursor(&input, &mut cursor);
                    let changed = input != self.search.last_requested && input.trim() != self.search.last_requested;
                    self.search.input = input;
                    self.search.cursor = cursor;
                    if changed {
                        self.search.pending_since = Some(std::time::Instant::now());
                        self.search.sel = 0;
                        self.search.scroll = 0;
                    }
                } else {
                    self.search.input = input;
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Semantic navigation / media helpers (mode-aware: hjkl <-> arrows swap)
    // -----------------------------------------------------------------------

    fn nav_dir(&self, key: &KeyEvent) -> Option<NavDir> {
        if key.modifiers.contains(KeyModifiers::CONTROL) || key.modifiers.contains(KeyModifiers::ALT) {
            return None;
        }
        let shift = key_shift(key);
        match self.cfg.ui.nav_mode {
            NavMode::Hjkl => {
                if shift {
                    return None;
                }
                match key.code {
                    KeyCode::Char('j') => Some(NavDir::Down),
                    KeyCode::Char('k') => Some(NavDir::Up),
                    KeyCode::Char('h') => Some(NavDir::Left),
                    KeyCode::Char('l') => Some(NavDir::Right),
                    _ => None,
                }
            }
            NavMode::Arrows => match key.code {
                KeyCode::Up => Some(NavDir::Up),
                KeyCode::Down => Some(NavDir::Down),
                KeyCode::Left => Some(NavDir::Left),
                KeyCode::Right => Some(NavDir::Right),
                _ => None,
            },
        }
    }

    /// Playback/volume keys that live on the arrow family in `hjkl` mode and
    /// move to the hjkl family in `arrows` mode.
    fn media_action(&self, key: &KeyEvent) -> Option<MediaKey> {
        if key.modifiers.contains(KeyModifiers::CONTROL) || key.modifiers.contains(KeyModifiers::ALT) {
            return None;
        }
        let shift = key_shift(key);
        match self.cfg.ui.nav_mode {
            NavMode::Hjkl => arrow_as_media(key),
            NavMode::Arrows => match key.code {
                KeyCode::Char('j') | KeyCode::Char('J') if !shift => Some(MediaKey::VolDown),
                KeyCode::Char('k') | KeyCode::Char('K') if !shift => Some(MediaKey::VolUp),
                KeyCode::Char('h') | KeyCode::Char('H') => {
                    Some(if shift { MediaKey::SeekBackFar } else { MediaKey::SeekBack })
                }
                KeyCode::Char('l') | KeyCode::Char('L') => {
                    Some(if shift { MediaKey::SeekFwdFar } else { MediaKey::SeekFwd })
                }
                _ => None,
            },
        }
    }

    /// Mode-independent fallback media keys: `-`/`=` volume, `,`/`.` seek.
    fn fallback_media(&self, key: &KeyEvent) -> Option<MediaKey> {
        if key.modifiers.contains(KeyModifiers::CONTROL) || key.modifiers.contains(KeyModifiers::ALT) {
            return None;
        }
        let shift = key_shift(key);
        match key.code {
            KeyCode::Char('-') | KeyCode::Char('_') => Some(MediaKey::VolDown),
            KeyCode::Char('=') | KeyCode::Char('+') => Some(MediaKey::VolUp),
            KeyCode::Char(',') | KeyCode::Char('<') => Some(if shift { MediaKey::SeekBackFar } else { MediaKey::SeekBack }),
            KeyCode::Char('.') | KeyCode::Char('>') => Some(if shift { MediaKey::SeekFwdFar } else { MediaKey::SeekFwd }),
            _ => None,
        }
    }

    pub fn apply_media(&mut self, media: MediaKey) {
        match media {
            MediaKey::VolUp | MediaKey::VolDown => {
                let delta = if media == MediaKey::VolUp { 5 } else { -5 };
                let effects = self.player.adjust_volume(delta);
                self.apply_effects(effects);
                self.toast(
                    format!("音量 {}%{}", self.player.volume, if self.player.muted { "（已静音）" } else { "" }),
                    false,
                );
            }
            MediaKey::SeekBack | MediaKey::SeekFwd | MediaKey::SeekBackFar | MediaKey::SeekFwdFar => {
                let delta = match media {
                    MediaKey::SeekBack => -5_000,
                    MediaKey::SeekFwd => 5_000,
                    MediaKey::SeekBackFar => -30_000,
                    _ => 30_000,
                };
                let effects = self.player.seek_relative(delta);
                self.apply_effects(effects);
            }
        }
    }

    /// Switch the sidebar highlight to a page live (used while the sidebar has
    /// focus). Action entries (new playlist / help) only highlight and still
    /// require Enter / Right.
    fn sidebar_live_activate(&mut self) {
        let Some(entry) = self.sidebar_selected_entry() else { return };
        let target = match entry.kind {
            SidebarKind::Nav(route) => Some(route),
            SidebarKind::Playlist(id) => Some(Route::Playlist(id)),
            SidebarKind::Account => Some(Route::Account),
            SidebarKind::Settings => Some(Route::Settings),
            SidebarKind::NewPlaylist | SidebarKind::Help => None,
        };
        if let Some(route) = target {
            if self.route != route {
                let keep_focus = self.focus;
                self.navigate(route);
                self.focus = keep_focus;
                if keep_focus == FocusPane::Sidebar {
                    self.search.editing = false;
                }
                self.sync_sidebar_to_route();
            }
        }
    }

    /// Enter / Right on the sidebar: for pages move focus into content (and
    /// start typing when landing on Search); for action entries trigger them.
    fn enter_sidebar_selection(&mut self) {
        let Some(entry) = self.sidebar_selected_entry() else { return };
        match entry.kind {
            SidebarKind::NewPlaylist => self.open_playlist_editor(None, None),
            SidebarKind::Help => self.open_help(),
            _ => {
                self.sidebar_live_activate();
                self.focus = FocusPane::Content;
                if self.route == Route::Search {
                    self.search.editing = true;
                    self.search.cursor = self.search.input.chars().count();
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Focus-pane key handlers
    // -----------------------------------------------------------------------

    /// Returns true when the key was consumed.
    fn handle_sidebar_key(&mut self, key: KeyEvent) -> bool {
        let shift = key_shift(&key);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        if let Some(dir) = self.nav_dir(&key) {
            match dir {
                NavDir::Up => {
                    self.sidebar_selected = self.sidebar_selected.saturating_sub(1);
                    self.sidebar_clamp();
                    self.sidebar_live_activate();
                }
                NavDir::Down => {
                    self.sidebar_selected = self.sidebar_selected.saturating_add(1);
                    self.sidebar_clamp();
                    self.sidebar_live_activate();
                }
                NavDir::Right => self.enter_sidebar_selection(),
                NavDir::Left => {
                    self.focus = FocusPane::Content;
                    if self.route == Route::Search {
                        self.search.editing = true;
                        self.search.cursor = self.search.input.chars().count();
                    }
                }
            }
            return true;
        }

        match key.code {
            KeyCode::Char('g') if !shift && !ctrl && !alt => {
                self.sidebar_selected = 0;
                self.sidebar_live_activate();
                true
            }
            KeyCode::Char('G') if !ctrl && !alt => {
                self.sidebar_selected = self.sidebar_selectable_indices().len().saturating_sub(1);
                self.sidebar_live_activate();
                true
            }
            KeyCode::Enter => {
                self.enter_sidebar_selection();
                true
            }
            KeyCode::Char('e') | KeyCode::Char('E') if !shift && !ctrl && !alt => {
                if let Some(entry) = self.sidebar_selected_entry() {
                    if let SidebarKind::Playlist(id) = entry.kind {
                        if self.library.find_playlist(&id).is_some() {
                            self.open_playlist_editor(Some(id), None);
                        } else {
                            self.toast("精选歌单为只读，复制到自己的歌单后再编辑吧", false);
                        }
                        return true;
                    }
                }
                false
            }
            KeyCode::Char('x') if !shift && !ctrl && !alt => {
                if let Some(entry) = self.sidebar_selected_entry() {
                    if let SidebarKind::Playlist(id) = entry.kind {
                        if let Some(p) = self.library.find_playlist(&id).cloned() {
                            self.open_confirm(
                                "删除歌单",
                                &format!("确定删除歌单「{}」吗？此操作不可撤销（会乐观更新，失败自动回滚）。", p.name),
                                ConfirmAction::DeletePlaylist(id),
                            );
                        } else {
                            self.toast("精选歌单不可删除", false);
                        }
                        return true;
                    }
                }
                false
            }
            KeyCode::Char('p') if !shift && !ctrl && !alt => {
                if let Some(entry) = self.sidebar_selected_entry() {
                    if let SidebarKind::Playlist(id) = entry.kind {
                        self.toggle_pin_playlist(&id);
                        return true;
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn handle_player_bar_key(&mut self, key: KeyEvent) -> bool {
        // The player-bar pane is purely about playback: arrow keys keep their
        // media meaning here in both navigation modes.
        if let Some(media) = arrow_as_media(&key) {
            self.apply_media(media);
            return true;
        }
        match key.code {
            KeyCode::Enter => {
                self.toggle_now_playing();
                true
            }
            KeyCode::Esc => {
                self.focus = FocusPane::Content;
                true
            }
            _ => false,
        }
    }

    /// Page-specific keys while the content pane has focus. Returning false
    /// lets the key fall through to the global keymap.
    fn handle_content_key(&mut self, key: KeyEvent) -> bool {
        let shift = key_shift(&key);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let plain = !shift && !ctrl && !alt;

        // NowPlaying: h/l switch tracks (replacing the global p/n bindings on
        // this page); arrow Left/Right seek; Up/Down (or j/k in hjkl mode)
        // scroll lyrics.
        if self.route == Route::NowPlaying {
            match key.code {
                KeyCode::Char('h') if plain => {
                    let effects = self.player.prev();
                    self.apply_effects(effects);
                    return true;
                }
                KeyCode::Char('l') if plain => {
                    let effects = self.player.next(true);
                    self.apply_effects(effects);
                    return true;
                }
                // Previous/next moved to h/l on NowPlaying; swallow p/n so the
                // global player bindings do not also fire here.
                KeyCode::Char('p') | KeyCode::Char('P') | KeyCode::Char('n') | KeyCode::Char('N')
                    if !ctrl && !alt =>
                {
                    return true;
                }
                _ => {}
            }
            if let Some(dir) = self.nav_dir(&key) {
                match dir {
                    NavDir::Up | NavDir::Down => {
                        let delta: i64 = if dir == NavDir::Up { -1 } else { 1 };
                        self.lyric_scroll = (self.lyric_scroll + delta).clamp(-2000, 1_000_000);
                        if self.lyric.follow {
                            self.lyric.follow = false;
                            self.lyric_scroll_anim_animating_stop();
                            self.toast("已暂停歌词跟随 · 按 R 或点击「恢复跟随」继续", false);
                        }
                    }
                    NavDir::Left => self.apply_media(if shift { MediaKey::SeekBackFar } else { MediaKey::SeekBack }),
                    NavDir::Right => self.apply_media(if shift { MediaKey::SeekFwdFar } else { MediaKey::SeekFwd }),
                }
                return true;
            }
            match key.code {
                KeyCode::Enter => {
                    self.toggle_now_playing();
                    return true;
                }
                KeyCode::Char('r') | KeyCode::Char('R') if !ctrl && !alt => {
                    self.lyric.follow = true;
                    self.toast("歌词跟随已恢复", false);
                    return true;
                }
                _ => return false,
            }
        }

        let route = self.route.clone();

        // Playlist / Favorites multi-select edit mode.
        if self.route_supports_selection() {
            if ctrl && matches!(key.code, KeyCode::Char('a') | KeyCode::Char('A')) {
                self.select_all_current_songs();
                return true;
            }
            // Ctrl+Enter enters selection mode and toggles the cursor row.
            if ctrl && key.code == KeyCode::Enter {
                if let Some(song_id) = self.song_id_at_selection_cursor() {
                    self.toggle_selection_song(&song_id);
                }
                return true;
            }
            if let Some(delta) = self.selection_ctrl_delta(&key) {
                self.selection_ctrl_move(delta);
                return true;
            }
            if self.selection.active {
                if key.code == KeyCode::Enter {
                    if let Some(song_id) = self.song_id_at_selection_cursor() {
                        self.toggle_selection_song(&song_id);
                    }
                    return true;
                }
                if key.code == KeyCode::Delete {
                    self.open_remove_selected_confirm();
                    return true;
                }
                if plain {
                    match key.code {
                        KeyCode::Char('x') => {
                            self.open_remove_selected_confirm();
                            return true;
                        }
                        KeyCode::Char('d') => {
                            self.download_selected_songs();
                            return true;
                        }
                        KeyCode::Char('m') => {
                            self.open_add_selected_to_playlist();
                            return true;
                        }
                        _ => {}
                    }
                }
            }
        }

        // Page-level shortcuts before list navigation.
        if let KeyCode::Char(c) = key.code {
            let lower = c.to_ascii_lowercase();
            match &route {
                Route::Playlist(id) => {
                    if plain && lower == 'e' && c == 'e' {
                        if self.library.find_playlist(id).is_some() {
                            self.open_playlist_editor(Some(id.clone()), None);
                        } else {
                            self.toast("精选歌单只读，不能编辑；可以在账号/设置中新建自己的歌单", false);
                        }
                        return true;
                    }
                    if plain && c == 'x' {
                        if let Some(p) = self.library.find_playlist(id).cloned() {
                            self.open_confirm(
                                "删除歌单",
                                &format!("确定删除歌单「{}」吗？此操作不可撤销。", p.name),
                                ConfirmAction::DeletePlaylist(id.clone()),
                            );
                        } else {
                            self.toast("精选歌单不可删除", false);
                        }
                        return true;
                    }
                    if plain && c == 'p' {
                        self.toggle_pin_playlist(id);
                        return true;
                    }
                }
                Route::Queue => {
                    // Shift+J / Shift+K reorder in both navigation modes.
                    if matches!(key.code, KeyCode::Char('J')) && shift {
                        self.queue_move_selected(1);
                        return true;
                    }
                    if matches!(key.code, KeyCode::Char('K')) && shift {
                        self.queue_move_selected(-1);
                        return true;
                    }
                    if plain && c == 'x' {
                        self.queue_remove_selected();
                        return true;
                    }
                    if plain && c == 'c' {
                        self.open_confirm("清空播放队列", "确定清空播放队列并停止播放吗？", ConfirmAction::ClearQueue);
                        return true;
                    }
                }
                Route::Favorites => {
                    if plain && c == 'x' {
                        self.favorite_remove_selected();
                        return true;
                    }
                }
                Route::Downloads => {
                    if plain && c == 'r' {
                        self.resume_all_downloads();
                        return true;
                    }
                    if plain && c == 'p' {
                        self.pause_all_downloads();
                        return true;
                    }
                    if plain && c == 'x' {
                        self.download_delete_selected();
                        return true;
                    }
                    if plain && c == 'c' {
                        self.download_cancel_selected();
                        return true;
                    }
                }
                Route::Community => {
                    if plain && c == 'x' {
                        self.comment_delete_selected();
                        return true;
                    }
                    if plain && c == 'n' {
                        self.open_comment_editor();
                        return true;
                    }
                    if plain && c == 's' {
                        self.open_share();
                        return true;
                    }
                }
                Route::Settings => {
                    if c == '?' {
                        self.open_help();
                        return true;
                    }
                }
                _ => {}
            }
        }

        // Generic list keys that don't depend on the navigation mode.
        match key.code {
            KeyCode::Char('g') if plain => {
                self.move_content_selection(i64::MIN / 2);
                return true;
            }
            KeyCode::Char('G') if !ctrl && !alt => {
                self.move_content_selection(i64::MAX / 2);
                return true;
            }
            KeyCode::PageDown => {
                self.move_content_selection(5);
                return true;
            }
            KeyCode::PageUp => {
                self.move_content_selection(-5);
                return true;
            }
            KeyCode::Char('d') if plain => {
                self.move_content_selection(5);
                return true;
            }
            KeyCode::Char('u') if plain => {
                self.move_content_selection(-5);
                return true;
            }
            KeyCode::Delete | KeyCode::Backspace if matches!(route, Route::Playlist(_)) => {
                self.playlist_remove_selected_song();
                return true;
            }
            KeyCode::Delete if matches!(route, Route::Favorites) => {
                self.favorite_remove_selected();
                return true;
            }
            KeyCode::Delete if matches!(route, Route::Queue) => {
                self.queue_remove_selected();
                return true;
            }
            KeyCode::Delete if matches!(route, Route::Downloads) => {
                self.download_delete_selected();
                return true;
            }
            KeyCode::Delete if matches!(route, Route::Community) => {
                self.comment_delete_selected();
                return true;
            }
            KeyCode::Enter => {
                self.activate_selected_row();
                return true;
            }
            _ => {}
        }

        // Mode-aware navigation: Up/Down move the selection, Left/Right switch
        // tabs (search categories on the Search page, page tabs elsewhere).
        if let Some(dir) = self.nav_dir(&key) {
            match dir {
                NavDir::Up => self.move_content_selection(-1),
                NavDir::Down => self.move_content_selection(1),
                NavDir::Left => self.switch_tab(-1),
                NavDir::Right => self.switch_tab(1),
            }
            return true;
        }
        false
    }

    /// Ctrl + ↑/↓ / J/K on playlist/Favorites pages: enter selection mode /
    /// keyboard multi-select. Ctrl is used instead of Shift because many
    /// terminals reserve Shift for text selection or mouse override shortcuts.
    fn selection_ctrl_delta(&self, key: &KeyEvent) -> Option<i64> {
        if !key.modifiers.contains(KeyModifiers::CONTROL) || key.modifiers.contains(KeyModifiers::ALT) {
            return None;
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('J') => Some(1),
            KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('K') => Some(-1),
            _ => None,
        }
    }

    fn selection_ctrl_move(&mut self, delta: i64) {
        let rows = self.current_rows();
        let count = selectable_count(&rows);
        if count == 0 {
            return;
        }
        let song_at = |rows: &[PageRow], ordinal: usize| -> Option<String> {
            selected_row_index(rows, ordinal).and_then(|idx| match &rows[idx].kind {
                RowKind::Song(id) => Some(id.clone()),
                _ => None,
            })
        };
        let mut state = self.current_list_state();
        let cur = state.sel.min(count - 1);
        let was_active = self.selection.active;
        if !was_active {
            self.enter_selection_mode();
        }
        if let Some(id) = song_at(&rows, cur) {
            self.selection.selected.insert(id);
        }
        let next = (cur as i64 + delta).clamp(0, count as i64 - 1) as usize;
        if next != cur {
            state.sel = next;
            clamp_list(&mut state, &rows);
            self.store_list_state(state);
        }
        if let Some(id) = song_at(&rows, next) {
            self.selection.selected.insert(id);
        }
    }

    fn handle_global_key(&mut self, key: KeyEvent) {
        let mods = key.modifiers;
        let shift = mods.contains(KeyModifiers::SHIFT);
        let ctrl = mods.contains(KeyModifiers::CONTROL);
        let alt = mods.contains(KeyModifiers::ALT);

        // F2 toggles navigation mode; F6 cycles focus panes.
        if key.code == KeyCode::F(2) && !ctrl && !alt {
            self.cycle_nav_mode();
            return;
        }
        if key.code == KeyCode::F(6) {
            self.focus = match self.focus {
                FocusPane::Content => FocusPane::Sidebar,
                FocusPane::Sidebar => FocusPane::PlayerBar,
                FocusPane::PlayerBar => FocusPane::Content,
            };
            self.toast(
                format!(
                    "焦点：{}",
                    match self.focus {
                        FocusPane::Content => "主内容区",
                        FocusPane::Sidebar => "侧边栏",
                        FocusPane::PlayerBar => "底部播放条",
                    }
                ),
                false,
            );
            return;
        }
        if ctrl && matches!(key.code, KeyCode::Char('b') | KeyCode::Char('B')) {
            self.sidebar_collapsed = !self.sidebar_collapsed;
            self.save_config();
            return;
        }
        if ctrl && matches!(key.code, KeyCode::Char('q') | KeyCode::Char('Q')) {
            self.persist_player();
            self.save_config();
            self.quit = true;
            return;
        }

        // Mode-aware media keys (and the mode-independent -/=/ ,/. fallbacks).
        if let Some(media) = self.media_action(&key).or_else(|| self.fallback_media(&key)) {
            self.apply_media(media);
            return;
        }

        match key.code {
            KeyCode::Esc => {
                if self.focus != FocusPane::Content {
                    self.focus = FocusPane::Content;
                } else if self.route == Route::NowPlaying {
                    self.go_back();
                } else if !self.back.is_empty() {
                    self.go_back();
                } else if self.route != Route::Home {
                    self.navigate(Route::Home);
                } else {
                    self.focus = FocusPane::Content;
                }
                return;
            }
            KeyCode::Tab => {
                self.toggle_now_playing();
                return;
            }
            KeyCode::Char('/') => {
                if self.route == Route::Search {
                    self.focus = FocusPane::Content;
                    self.search.editing = true;
                    self.search.cursor = self.search.input.chars().count();
                } else {
                    self.navigate(Route::Search);
                }
                return;
            }
            KeyCode::Char('?') => {
                self.open_help();
                return;
            }
            KeyCode::Char('[') if !ctrl && !alt => {
                self.switch_tab(-1);
                return;
            }
            KeyCode::Char(']') if !ctrl && !alt => {
                self.switch_tab(1);
                return;
            }
            _ => {}
        }

        // `0`: login shortcut. Logged out -> open the login overlay and start
        // the QR flow immediately (real Kugou QR when --provider kugou).
        if key.code == KeyCode::Char('0') && !shift && !ctrl && !alt {
            self.focus = FocusPane::Content;
            let logged_in = self.auth.user.is_some();
            self.open_login_overlay();
            if !logged_in {
                self.login_menu_select(0);
            }
            return;
        }

        // Quick nav digits 1..8 jump directly to the top-level page tabs.
        if let KeyCode::Char(c) = key.code {
            if !shift && !ctrl && !alt {
                let quick = match c {
                    '1' => Some(0usize),
                    '2' => Some(1),
                    '3' => Some(2),
                    '4' => Some(3),
                    '5' => Some(4),
                    '6' => Some(5),
                    '7' => Some(6),
                    '8' => Some(7),
                    _ => None,
                };
                if let Some(idx) = quick {
                    self.focus = FocusPane::Content;
                    self.navigate(PAGE_TABS[idx].clone());
                    return;
                }
            }
        }

        // Shift+C = Community (captured by inputs/overlays earlier).
        if !ctrl && !alt && key.code == KeyCode::Char('C') {
            self.focus = FocusPane::Content;
            self.navigate(Route::Community);
        }

        // Remaining global player keymap (mnemonic keys, unchanged by nav mode).
        match key.code {
            KeyCode::Char(' ') => {
                let effects = self.player.toggle();
                self.apply_effects(effects);
            }
            KeyCode::Char('p') | KeyCode::Char('P') if !ctrl && !alt => {
                let effects = self.player.prev();
                self.apply_effects(effects);
            }
            KeyCode::Char('n') | KeyCode::Char('N') if !ctrl && !alt => {
                let effects = self.player.next(true);
                self.apply_effects(effects);
            }
            KeyCode::Home => {
                let effects = self.player.seek(0);
                self.apply_effects(effects);
            }
            KeyCode::End => {
                if self.player.duration_ms > 0 {
                    let d = self.player.duration_ms;
                    let effects = self.player.seek(d);
                    self.apply_effects(effects);
                }
            }
            KeyCode::Char('m') | KeyCode::Char('M') if !ctrl && !alt => {
                let effects = self.player.toggle_mute();
                self.apply_effects(effects);
                self.toast(format!("静音：{}", if self.player.muted { "开" } else { "关" }), false);
            }
            KeyCode::Char('f') | KeyCode::Char('F') if !ctrl && !alt => self.toggle_favorite_target(),
            KeyCode::Char('a') | KeyCode::Char('A') if !ctrl && !alt => self.open_add_to_playlist(),
            KeyCode::Char('D') if !ctrl && !alt => self.download_target(),
            KeyCode::Char('z') if !ctrl && !alt => self.queue_target(false),
            KeyCode::Char('Z') if !ctrl && !alt => self.queue_target(true),
            KeyCode::Char('t') | KeyCode::Char('T') | KeyCode::Char('y') | KeyCode::Char('Y') if !ctrl && !alt => self.toggle_translation(),
            KeyCode::Char('v') | KeyCode::Char('V') if !ctrl && !alt => self.toggle_visualizer(),
            KeyCode::Char('q') | KeyCode::Char('Q') if !ctrl && !alt => self.toggle_queue_drawer(),
            KeyCode::Char('r') | KeyCode::Char('R') if !ctrl && !alt && self.route == Route::NowPlaying => {
                self.lyric.follow = true;
                self.toast("歌词跟随已恢复", false);
            }
            KeyCode::Enter => {
                if self.focus == FocusPane::PlayerBar || self.route == Route::NowPlaying {
                    self.toggle_now_playing();
                }
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------
    // List helpers
    // -----------------------------------------------------------------------

    fn store_list_state(&mut self, state: ListState) {
        match &self.route {
            Route::Home => self.home = state,
            Route::Rank => self.rank = state,
            Route::Recent => self.recent = state,
            Route::Favorites => self.favorites = state,
            Route::Queue => self.queue_page = state,
            Route::Settings => self.settings = state,
            Route::Account => self.account = state,
            Route::Downloads => self.downloads_page = state,
            Route::Playlist(_) | Route::Album(_) | Route::Artist(_) => self.detail = state,
            Route::Community => self.community = state,
            Route::Browse => self.browse = state,
            Route::Search | Route::NowPlaying => {}
        }
    }

    pub fn set_current_scroll(&mut self, scroll: usize) {
        if self.route == Route::Search {
            self.search.scroll = scroll;
            return;
        }
        let mut state = self.current_list_state();
        state.scroll = scroll;
        self.store_list_state(state);
    }

    pub fn move_content_selection(&mut self, delta: i64) {
        if self.route == Route::Search {
            let rows = self.search_visible_rows();
            let count = selectable_count(&rows);
            if count == 0 {
                self.search.sel = 0;
                return;
            }
            let cur = self.search.sel as i64;
            let next = if delta > 1000 {
                count as i64 - 1
            } else if delta < -1000 {
                0
            } else {
                (cur + delta).clamp(0, count as i64 - 1)
            };
            self.search.sel = next as usize;
            return;
        }
        let rows = self.current_rows();
        let count = selectable_count(&rows);
        if count == 0 {
            return;
        }
        let mut state = self.current_list_state();
        let cur = state.sel as i64;
        let next = if delta > 1000 {
            count as i64 - 1
        } else if delta < -1000 {
            0
        } else {
            (cur + delta).clamp(0, count as i64 - 1)
        };
        state.sel = next as usize;
        clamp_list(&mut state, &rows);
        self.store_list_state(state);
    }

    fn selected_comment_id(&self) -> Option<String> {
        if self.route != Route::Community {
            return None;
        }
        let rows = self.community_rows();
        let state = self.current_list_state();
        let row_idx = selected_row_index(&rows, state.sel)?;
        match &rows[row_idx].kind {
            RowKind::Comment(id) => Some(id.clone()),
            _ => None,
        }
    }

    fn comment_delete_selected(&mut self) {
        match self.selected_comment_id() {
            Some(id) => self.delete_own_comment(&id),
            None => self.toast("请选择一条评论（只能删除自己发表的评论）", false),
        }
    }

    fn selected_download_id(&self) -> Option<String> {
        if self.route != Route::Downloads {
            return None;
        }
        let rows = self.downloads_rows();
        let state = self.current_list_state();
        let row_idx = selected_row_index(&rows, state.sel)?;
        match &rows[row_idx].kind {
            RowKind::Download(id) if !matches!(id.as_str(), "current" | "resume_all" | "pause_all") => Some(id.clone()),
            _ => None,
        }
    }

    fn download_delete_selected(&mut self) {
        match self.selected_download_id() {
            Some(id) => {
                self.delete_download(&id);
            }
            None => self.toast("请选择一个下载任务（「下载当前目标歌曲」是动作行）", false),
        }
    }

    fn download_cancel_selected(&mut self) {
        match self.selected_download_id() {
            Some(id) => self.pause_or_resume_download(&id),
            None => self.toast("请选择一个下载任务", false),
        }
    }

    fn queue_selected_uid(&self) -> Option<String> {
        let rows = self.queue_rows();
        let state = self.current_list_state();
        let row_idx = selected_row_index(&rows, state.sel)?;
        match &rows[row_idx].kind {
            RowKind::QueueItem(uid) => Some(uid.clone()),
            _ => None,
        }
    }

    fn queue_remove_selected(&mut self) {
        let Some(uid) = self.queue_selected_uid() else {
            self.toast("队列为空或未选中歌曲", false);
            return;
        };
        let effects = self.player.remove_item(&uid);
        self.apply_effects(effects);
        self.clamp_current_selection();
        self.toast("已从播放队列移除", false);
    }

    fn queue_move_selected(&mut self, delta: i32) {
        let Some(uid) = self.queue_selected_uid() else {
            return;
        };
        let effects = self.player.move_item(&uid, delta);
        self.apply_effects(effects);
        // keep selection on the moved item
        if let Some(pos) = self.player.queue.iter().position(|q| q.uid == uid) {
            let rows = self.queue_rows();
            if let Some(row_idx) = rows.iter().position(|r| matches!(&r.kind, RowKind::QueueItem(u) if u == &uid)) {
                let ordinal = rows[..row_idx].iter().filter(|r| r.is_selectable()).count();
                let mut state = self.current_list_state();
                state.sel = ordinal;
                self.store_list_state(state);
            }
            let _ = pos;
        }
    }

    fn favorite_remove_selected(&mut self) {
        let rows = self.favorites_rows();
        let state = self.current_list_state();
        let Some(row_idx) = selected_row_index(&rows, state.sel) else { return };
        let RowKind::Song(song_id) = rows[row_idx].kind.clone() else { return };
        self.toggle_favorite_of(&song_id);
        self.clamp_current_selection();
    }

    fn playlist_remove_selected_song(&mut self) {
        let Route::Playlist(pid) = self.route.clone() else { return };
        if self.library.find_playlist(&pid).is_none() {
            self.toast("精选歌单不可移除歌曲", false);
            return;
        }
        let rows = self.playlist_rows(&pid);
        let state = self.current_list_state();
        let Some(row_idx) = selected_row_index(&rows, state.sel) else { return };
        let RowKind::Song(song_id) = rows[row_idx].kind.clone() else { return };
        let title = self.songs.get(&song_id).map(|s| s.title.clone()).unwrap_or_else(|| song_id.clone());
        match self.library.remove_from_playlist(&pid, &song_id, self.store.as_ref()) {
            Ok(()) => {
                self.toast("已从歌单移出", false);
                self.cloud_song_removed_from_playlist(&pid, &song_id, &title);
                self.clamp_current_selection();
            }
            Err(e) => self.toast(e, true),
        }
    }

    pub fn toggle_pin_playlist(&mut self, id: &str) {
        if self.library.find_playlist(id).is_none() {
            self.toast("精选歌单不可置顶", false);
            return;
        }
        match self.library.toggle_pin(id, self.store.as_ref()) {
            Ok(pinned) => self.toast(if pinned { "已置顶歌单" } else { "已取消置顶" }, false),
            Err(e) => self.toast(e, true),
        }
        self.sidebar_clamp();
    }

    // -----------------------------------------------------------------------
    // Overlay keyboard handling
    // -----------------------------------------------------------------------

    fn handle_overlay_key(&mut self, key: KeyEvent) {
        let Some(overlay) = self.overlay.clone() else { return };
        match overlay {
            Overlay::Help { .. } => match key.code {
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter => self.overlay = None,
                KeyCode::Char('j') | KeyCode::Down => {
                    if let Some(Overlay::Help { scroll }) = &mut self.overlay {
                        *scroll = scroll.saturating_add(1);
                    }
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    if let Some(Overlay::Help { scroll }) = &mut self.overlay {
                        *scroll = scroll.saturating_sub(1);
                    }
                }
                KeyCode::PageDown => {
                    if let Some(Overlay::Help { scroll }) = &mut self.overlay {
                        *scroll = scroll.saturating_add(8);
                    }
                }
                KeyCode::PageUp => {
                    if let Some(Overlay::Help { scroll }) = &mut self.overlay {
                        *scroll = scroll.saturating_sub(8);
                    }
                }
                _ => {}
            },
            Overlay::Confirm { focus_yes, .. } => match key.code {
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => self.overlay = None,
                KeyCode::Tab | KeyCode::Left | KeyCode::Right | KeyCode::BackTab | KeyCode::Char('h') | KeyCode::Char('l') => {
                    if let Some(Overlay::Confirm { focus_yes, .. }) = &mut self.overlay {
                        *focus_yes = !*focus_yes;
                    }
                }
                KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => {
                    if focus_yes {
                        self.confirm_overlay_action();
                    } else {
                        self.overlay = None;
                    }
                }
                _ => {}
            },
            Overlay::Queue(mut state) => {
                if key.code == KeyCode::Esc || matches!(key.code, KeyCode::Char('q') | KeyCode::Char('Q')) {
                    self.overlay = None;
                    return;
                }
                if key.code == KeyCode::Tab || key.code == KeyCode::BackTab {
                    state.button_focus = !state.button_focus;
                    self.overlay = Some(Overlay::Queue(state));
                    return;
                }
                if state.button_focus {
                    match key.code {
                        KeyCode::Left | KeyCode::Char('h') => state.button = 0,
                        KeyCode::Right | KeyCode::Char('l') => state.button = 1,
                        KeyCode::Enter | KeyCode::Char(' ') => {
                            if state.button == 0 {
                                self.overlay = Some(Overlay::Queue(state));
                                self.open_confirm("清空播放队列", "确定清空播放队列并停止播放吗？", ConfirmAction::ClearQueue);
                            } else {
                                self.overlay = None;
                            }
                            return;
                        }
                        _ => {}
                    }
                    self.overlay = Some(Overlay::Queue(state));
                    return;
                }
                let total = self.player.queue.len();
                match key.code {
                    KeyCode::Char('J') if shift_pressed(key.modifiers) => {
                        self.overlay = Some(Overlay::Queue(state.clone()));
                        self.queue_drawer_move(&mut state, 1);
                        return;
                    }
                    KeyCode::Char('K') if shift_pressed(key.modifiers) => {
                        self.overlay = Some(Overlay::Queue(state.clone()));
                        self.queue_drawer_move(&mut state, -1);
                        return;
                    }
                    KeyCode::Down | KeyCode::Char('j') if !shift_pressed(key.modifiers) => {
                        if total > 0 {
                            state.sel = (state.sel + 1).min(total - 1);
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') if !shift_pressed(key.modifiers) => {
                        state.sel = state.sel.saturating_sub(1);
                    }
                    KeyCode::Enter => {
                        self.overlay = Some(Overlay::Queue(state.clone()));
                        if state.sel < total {
                            let effects = self.player.jump_to(state.sel);
                            self.apply_effects(effects);
                        }
                        return;
                    }
                    KeyCode::Delete | KeyCode::Char('x') => {
                        self.overlay = Some(Overlay::Queue(state.clone()));
                        if let Some(uid) = self.player.queue.get(state.sel).map(|q| q.uid.clone()) {
                            let effects = self.player.remove_item(&uid);
                            self.apply_effects(effects);
                            self.toast("已从播放队列移除", false);
                        }
                        if let Some(Overlay::Queue(s)) = &mut self.overlay {
                            let n = self.player.queue.len();
                            if n == 0 {
                                s.sel = 0;
                            } else if s.sel >= n {
                                s.sel = n - 1;
                            }
                        }
                        return;
                    }
                    KeyCode::Char('c') if !shift_pressed(key.modifiers) => {
                        self.overlay = Some(Overlay::Queue(state));
                        self.open_confirm("清空播放队列", "确定清空播放队列并停止播放吗？", ConfirmAction::ClearQueue);
                        return;
                    }
                    _ => {}
                }
                if let Some(Overlay::Queue(s)) = &mut self.overlay {
                    s.sel = state.sel;
                }
            }
            Overlay::AddToPlaylist(mut state) => {
                match key.code {
                    KeyCode::Esc => {
                        self.overlay = None;
                        return;
                    }
                    KeyCode::Tab => {
                        state.focus = match state.focus {
                            AddFocus::Search => AddFocus::List,
                            AddFocus::List => AddFocus::New,
                            AddFocus::New => AddFocus::Confirm,
                            AddFocus::Confirm => AddFocus::Search,
                        };
                        self.overlay = Some(Overlay::AddToPlaylist(state));
                        return;
                    }
                    KeyCode::BackTab => {
                        state.focus = match state.focus {
                            AddFocus::Search => AddFocus::Confirm,
                            AddFocus::List => AddFocus::Search,
                            AddFocus::New => AddFocus::List,
                            AddFocus::Confirm => AddFocus::New,
                        };
                        self.overlay = Some(Overlay::AddToPlaylist(state));
                        return;
                    }
                    _ => {}
                }
                match state.focus {
                    AddFocus::Search => {
                        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('u') | KeyCode::Char('U')) {
                            state.query.clear();
                            state.cursor = 0;
                            state.sel = 0;
                            state.scroll = 0;
                        } else if key.code == KeyCode::Enter {
                            state.focus = AddFocus::List;
                        } else {
                            let mut q = state.query.clone();
                            let mut c = state.cursor;
                            if apply_text_key(key, &mut q, &mut c) {
                                state.query = q;
                                state.cursor = c;
                                state.sel = 0;
                                state.scroll = 0;
                            }
                        }
                    }
                    AddFocus::List => {
                        let list = self.add_filtered_playlists(&state.query);
                        match key.code {
                            KeyCode::Down | KeyCode::Char('j') if !shift_pressed(key.modifiers) => {
                                if !list.is_empty() {
                                    state.sel = (state.sel + 1).min(list.len() - 1);
                                }
                            }
                            KeyCode::Up | KeyCode::Char('k') if !shift_pressed(key.modifiers) => {
                                state.sel = state.sel.saturating_sub(1);
                            }
                            KeyCode::Char(' ') | KeyCode::Enter => {
                                if let Some(p) = list.get(state.sel) {
                                    if state.selected.contains(&p.id) {
                                        state.selected.remove(&p.id);
                                    } else {
                                        state.selected.insert(p.id.clone());
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    AddFocus::New => {
                        if key.code == KeyCode::Enter {
                            let song_ids = state.song_ids.clone();
                            self.open_playlist_editor_for(None, song_ids);
                            return;
                        }
                    }
                    AddFocus::Confirm => {
                        if key.code == KeyCode::Enter {
                            self.overlay = Some(Overlay::AddToPlaylist(state.clone()));
                            self.confirm_add_to_playlist();
                            return;
                        }
                    }
                }
                self.overlay = Some(Overlay::AddToPlaylist(state));
            }
            Overlay::PlaylistEditor(mut state) => {
                match key.code {
                    KeyCode::Esc => {
                        self.overlay = None;
                        return;
                    }
                    KeyCode::Enter => {
                        self.overlay = Some(Overlay::PlaylistEditor(state));
                        self.save_playlist_editor();
                        return;
                    }
                    KeyCode::Tab | KeyCode::Down => {
                        state.focus = (state.focus + 1) % 4;
                        state.cursor = self.editor_field(&state, state.focus).chars().count();
                        state.error = None;
                        self.overlay = Some(Overlay::PlaylistEditor(state));
                        return;
                    }
                    KeyCode::BackTab | KeyCode::Up => {
                        state.focus = (state.focus + 3) % 4;
                        state.cursor = self.editor_field(&state, state.focus).chars().count();
                        state.error = None;
                        self.overlay = Some(Overlay::PlaylistEditor(state));
                        return;
                    }
                    _ => {}
                }
                if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('u') | KeyCode::Char('U')) {
                    match state.focus {
                        0 => state.name.clear(),
                        1 => state.description.clear(),
                        2 => state.tags.clear(),
                        _ => state.emoji.clear(),
                    }
                    state.cursor = 0;
                    state.error = None;
                    self.overlay = Some(Overlay::PlaylistEditor(state));
                    return;
                }
                let mut text = self.editor_field(&state, state.focus).clone();
                let mut cursor = state.cursor;
                if apply_text_key(key, &mut text, &mut cursor) {
                    match state.focus {
                        0 => state.name = text,
                        1 => state.description = text,
                        2 => state.tags = text,
                        _ => state.emoji = text,
                    }
                    state.cursor = cursor;
                    state.error = None;
                }
                self.overlay = Some(Overlay::PlaylistEditor(state));
            }
            Overlay::CommentEditor(mut st) => {
                match key.code {
                    KeyCode::Esc => {
                        self.overlay = None;
                        return;
                    }
                    KeyCode::Enter => {
                        self.overlay = Some(Overlay::CommentEditor(st));
                        self.submit_comment();
                        return;
                    }
                    _ => {}
                }
                if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('u') | KeyCode::Char('U')) {
                    st.text.clear();
                    st.cursor = 0;
                    st.error = None;
                } else {
                    let mut t = st.text.clone();
                    let mut c = st.cursor;
                    if apply_text_key(key, &mut t, &mut c) {
                        st.text = t;
                        st.cursor = c;
                        st.error = None;
                    }
                }
                self.overlay = Some(Overlay::CommentEditor(st));
            }
            Overlay::Share(st) => match key.code {
                KeyCode::Esc => self.overlay = None,
                KeyCode::Enter | KeyCode::Char('c') | KeyCode::Char('C') => {
                    self.overlay = Some(Overlay::Share(st));
                    self.copy_share_to_clipboard();
                }
                _ => {}
            },
            Overlay::SettingChoice(mut st) => {
                let n = st.labels.len();
                match key.code {
                    KeyCode::Esc => {
                        self.overlay = None;
                        return;
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if n > 0 {
                            st.selected = (st.selected + 1).min(n - 1);
                        }
                        self.overlay = Some(Overlay::SettingChoice(st));
                        return;
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        st.selected = st.selected.saturating_sub(1);
                        self.overlay = Some(Overlay::SettingChoice(st));
                        return;
                    }
                    KeyCode::Home | KeyCode::Char('g') => {
                        st.selected = 0;
                        self.overlay = Some(Overlay::SettingChoice(st));
                        return;
                    }
                    KeyCode::End | KeyCode::Char('G') => {
                        st.selected = n.saturating_sub(1);
                        self.overlay = Some(Overlay::SettingChoice(st));
                        return;
                    }
                    KeyCode::Enter => {
                        self.overlay = Some(Overlay::SettingChoice(st.clone()));
                        self.apply_setting_choice(&st.key, st.selected);
                        return;
                    }
                    _ => {}
                }
                self.overlay = Some(Overlay::SettingChoice(st));
            }
            Overlay::SettingInput(mut st) => {
                match key.code {
                    KeyCode::Esc => {
                        self.overlay = None;
                        return;
                    }
                    KeyCode::Enter => {
                        self.overlay = Some(Overlay::SettingInput(st));
                        self.submit_setting_input();
                        return;
                    }
                    _ => {}
                }
                if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('u') | KeyCode::Char('U')) {
                    st.value.clear();
                    st.cursor = 0;
                } else {
                    let mut v = st.value.clone();
                    let mut c = st.cursor;
                    if apply_text_key(key, &mut v, &mut c) {
                        st.value = v;
                        st.cursor = c;
                    }
                }
                self.overlay = Some(Overlay::SettingInput(st));
            }
            Overlay::Login(mut st) => {
                let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                match st.stage {
                    LoginStage::Menu => match key.code {
                        KeyCode::Esc => {
                            self.overlay = None;
                            return;
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            st.focus = (st.focus + 1) % 4;
                            st.error = None;
                        }
                        KeyCode::Up | KeyCode::Char('k') => {
                            st.focus = (st.focus + 3) % 4;
                            st.error = None;
                        }
                        KeyCode::Enter => {
                            let idx = st.focus.min(3);
                            self.overlay = Some(Overlay::Login(st));
                            self.login_menu_select(idx);
                            return;
                        }
                        _ => {}
                    },
                    LoginStage::Qr => match key.code {
                        KeyCode::Esc => {
                            self.overlay = None;
                            return;
                        }
                        KeyCode::Enter => {
                            self.overlay = Some(Overlay::Login(st));
                            self.login_qr_confirm();
                            return;
                        }
                        KeyCode::Char('r') | KeyCode::Char('R') => {
                            self.overlay = Some(Overlay::Login(st));
                            self.login_menu_select(0);
                            return;
                        }
                        _ => {}
                    },
                    LoginStage::Sms => {
                        match key.code {
                            KeyCode::Esc => {
                                self.overlay = None;
                                return;
                            }
                            KeyCode::Tab | KeyCode::Down => {
                                st.focus = (st.focus + 1) % 4;
                                st.error = None;
                                st.cursor = if st.focus == 0 { st.phone.chars().count() } else if st.focus == 1 { st.code.chars().count() } else { 0 };
                            }
                            KeyCode::BackTab | KeyCode::Up => {
                                st.focus = (st.focus + 3) % 4;
                                st.error = None;
                                st.cursor = if st.focus == 0 { st.phone.chars().count() } else if st.focus == 1 { st.code.chars().count() } else { 0 };
                            }
                            _ => {
                                if st.focus == 0 || st.focus == 1 {
                                    if key.code == KeyCode::Enter {
                                        st.focus = 1;
                                        st.cursor = st.code.chars().count();
                                    } else if ctrl && matches!(key.code, KeyCode::Char('u') | KeyCode::Char('U')) {
                                        if st.focus == 0 { st.phone.clear(); } else { st.code.clear(); }
                                        st.cursor = 0;
                                        st.error = None;
                                    } else {
                                        let mut field = if st.focus == 0 { st.phone.clone() } else { st.code.clone() };
                                        let mut c = st.cursor;
                                        if apply_text_key(key, &mut field, &mut c) {
                                            if st.focus == 0 { st.phone = field; } else { st.code = field; }
                                            st.cursor = c;
                                            st.error = None;
                                        }
                                    }
                                } else if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
                                    let focus = st.focus;
                                    self.overlay = Some(Overlay::Login(st));
                                    if focus == 2 { self.login_send_sms(); } else { self.login_submit_sms(); }
                                    return;
                                }
                            }
                        }
                    }
                    LoginStage::Email => {
                        match key.code {
                            KeyCode::Esc => {
                                self.overlay = None;
                                return;
                            }
                            KeyCode::Tab | KeyCode::Down => {
                                st.focus = (st.focus + 1) % 3;
                                st.error = None;
                                st.cursor = if st.focus == 0 { st.email.chars().count() } else if st.focus == 1 { st.password.chars().count() } else { 0 };
                            }
                            KeyCode::BackTab | KeyCode::Up => {
                                st.focus = (st.focus + 2) % 3;
                                st.error = None;
                                st.cursor = if st.focus == 0 { st.email.chars().count() } else if st.focus == 1 { st.password.chars().count() } else { 0 };
                            }
                            _ => {
                                if st.focus < 2 {
                                    if key.code == KeyCode::Enter {
                                        st.focus += 1;
                                        st.cursor = if st.focus == 1 { st.password.chars().count() } else { 0 };
                                    } else if ctrl && matches!(key.code, KeyCode::Char('u') | KeyCode::Char('U')) {
                                        if st.focus == 0 { st.email.clear(); } else { st.password.clear(); }
                                        st.cursor = 0;
                                        st.error = None;
                                    } else {
                                        let mut field = if st.focus == 0 { st.email.clone() } else { st.password.clone() };
                                        let mut c = st.cursor;
                                        if apply_text_key(key, &mut field, &mut c) {
                                            if st.focus == 0 { st.email = field; } else { st.password = field; }
                                            st.cursor = c;
                                            st.error = None;
                                        }
                                    }
                                } else if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
                                    self.overlay = Some(Overlay::Login(st));
                                    self.login_submit_email();
                                    return;
                                }
                            }
                        }
                    }
                    LoginStage::Profile => match key.code {
                        KeyCode::Esc => {
                            self.overlay = None;
                            return;
                        }
                        KeyCode::Enter => {
                            self.overlay = Some(Overlay::Login(st));
                            self.logout_auth();
                            return;
                        }
                        _ => {}
                    },
                }
                self.overlay = Some(Overlay::Login(st));
            }
        }
    }

    fn queue_drawer_move(&mut self, state: &mut QueueDrawerState, delta: i32) {
        let Some(uid) = self.player.queue.get(state.sel).map(|q| q.uid.clone()) else { return };
        let effects = self.player.move_item(&uid, delta);
        self.apply_effects(effects);
        if let Some(pos) = self.player.queue.iter().position(|q| q.uid == uid) {
            state.sel = pos;
        }
        self.overlay = Some(Overlay::Queue(state.clone()));
    }

    pub fn editor_field<'a>(&self, state: &'a PlaylistEditorState, field: usize) -> &'a String {
        match field {
            0 => &state.name,
            1 => &state.description,
            2 => &state.tags,
            _ => &state.emoji,
        }
    }

    pub fn add_filtered_playlists(&self, query: &str) -> Vec<Playlist> {
        let q = query.trim().to_lowercase();
        self.library
            .playlists
            .iter()
            .filter(|p| {
                q.is_empty()
                    || p.name.to_lowercase().contains(&q)
                    || p.description.to_lowercase().contains(&q)
                    || p.tags.iter().any(|t| t.to_lowercase().contains(&q))
            })
            .cloned()
            .collect()
    }

    pub fn confirm_overlay_action(&mut self) {
        let Some(Overlay::Confirm { action, .. }) = self.overlay.clone() else { return };
        self.overlay = None;
        match action {
            ConfirmAction::DeletePlaylist(id) => {
                if let Some(p) = self.library.find_playlist(&id).cloned() {
                    let cloud_ref = self.cloud_state.playlists.get(&id).cloned();
                    match self.library.delete_playlist(&id, self.store.as_ref()) {
                        Ok(()) => {
                            self.toast(format!("已删除歌单「{}」", p.name), false);
                            if let Some(ref_) = cloud_ref {
                                self.cloud_playlist_deleted(&id, ref_, &p.name);
                            }
                            if self.route == Route::Playlist(id) {
                                self.route = Route::Home;
                                self.back.clear();
                                self.forward.clear();
                                self.on_route_changed_pub();
                            }
                            self.sidebar_clamp();
                            self.clamp_current_selection();
                        }
                        Err(e) => self.toast(e, true),
                    }
                }
            }
            ConfirmAction::ClearQueue => {
                let effects = self.player.clear_queue();
                self.apply_effects(effects);
                self.queue_page = ListState::default();
                self.toast("播放队列已清空", false);
            }
            ConfirmAction::RemoveSelectedSongs { route, song_ids } => match route {
                Route::Favorites => match self.library.remove_favorites(&song_ids, self.store.as_ref()) {
                    Ok(removed) => {
                        for id in &removed {
                            self.selection.selected.remove(id);
                            self.cloud_favorite_changed(id, false);
                        }
                        self.clamp_current_selection();
                        self.toast(format!("已从「我喜欢的音乐」移除 {} 首歌曲", removed.len()), false);
                    }
                    Err(e) => self.toast(e, true),
                },
                Route::Playlist(pid) => match self.library.remove_many_from_playlist(&pid, &song_ids, self.store.as_ref()) {
                    Ok(removed) => {
                        for id in &removed {
                            let title = self.songs.get(id).map(|s| s.title.clone()).unwrap_or_else(|| id.clone());
                            self.cloud_song_removed_from_playlist(&pid, id, &title);
                            self.selection.selected.remove(id);
                        }
                        self.clamp_current_selection();
                        self.toast(format!("已从歌单移除 {} 首歌曲", removed.len()), false);
                    }
                    Err(e) => self.toast(e, true),
                },
                _ => {}
            },
        }
    }

    pub fn on_route_changed_pub(&mut self) {
        let rows = self.current_rows();
        self.clamp_current_selection();
        let _ = rows;
    }

    pub fn save_playlist_editor(&mut self) {
        let Some(Overlay::PlaylistEditor(state)) = self.overlay.clone() else { return };
        let tags: Vec<String> = state
            .tags
            .split([',', '，', ';', '；'])
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let emoji = Some(state.emoji.as_str());
        if state.playlist_id.is_some() {
            match self.library.update_playlist_full(state.playlist_id.as_deref().unwrap_or(""), &state.name, &state.description, &tags, emoji, self.store.as_ref()) {
                Ok(()) => {
                    self.overlay = None;
                    self.toast("歌单已更新", false);
                }
                Err(e) => {
                    if let Some(Overlay::PlaylistEditor(s)) = &mut self.overlay {
                        s.error = Some(e.clone());
                    }
                    self.toast(e, true);
                }
            }
        } else {
            match self.library.create_playlist_with_songs(&state.name, &state.description, &tags, &state.then_add_songs, emoji, self.store.as_ref()) {
                Ok(id) => {
                    self.overlay = None;
                    let msg = if !state.then_add_songs.is_empty() { "已创建歌单并加入歌曲" } else { "歌单已创建" };
                    self.toast(msg, false);
                    self.cloud_playlist_created(&id);
                    self.sidebar_clamp();
                    self.navigate(Route::Playlist(id));
                }
                Err(e) => {
                    if let Some(Overlay::PlaylistEditor(s)) = &mut self.overlay {
                        s.error = Some(e.clone());
                    }
                    self.toast(e, true);
                }
            }
        }
    }

    pub fn confirm_add_to_playlist(&mut self) {
        let Some(Overlay::AddToPlaylist(state)) = self.overlay.clone() else { return };
        if state.selected.is_empty() {
            self.toast("请先勾选至少一个歌单（Space 勾选，Tab 切换焦点）", true);
            return;
        }
        let mut ids: Vec<String> = state.selected.iter().cloned().collect();
        ids.sort();
        let mut added = 0usize;
        let mut existed = 0usize;
        let mut errors = Vec::new();
        let mut added_pairs: Vec<(String, String)> = Vec::new();
        for id in &ids {
            for song_id in &state.song_ids {
                match self.library.add_to_playlist(id, song_id, self.store.as_ref()) {
                    Ok(true) => {
                        added += 1;
                        added_pairs.push((id.clone(), song_id.clone()));
                    }
                    Ok(false) => existed += 1,
                    Err(e) => errors.push(e),
                }
            }
        }
        for (id, song_id) in &added_pairs {
            self.cloud_song_added_to_playlist(id, song_id);
        }
        if errors.is_empty() {
            self.overlay = None;
            let mut parts = Vec::new();
            if added > 0 {
                if state.song_ids.len() > 1 {
                    parts.push(format!("已加入 {added} 首歌曲到 {} 个歌单", ids.len()));
                } else {
                    parts.push(format!("已加入 {added} 个歌单"));
                }
            }
            if existed > 0 {
                if state.song_ids.len() > 1 {
                    parts.push(format!("{existed} 项已存在"));
                } else {
                    parts.push(format!("{existed} 个歌单中已存在"));
                }
            }
            self.toast(parts.join("，"), false);
        } else {
            // Keep overlay open only if nothing succeeded? Rollback already happened for failed ones.
            self.overlay = None;
            self.toast(errors.join("；"), true);
        }
    }

    pub fn on_mouse(&mut self, ev: MouseEvent) {
        // Pointer motion only updates hover state; redraw only when the hovered
        // target actually changes so moving inside one button is cheap.
        if matches!(ev.kind, MouseEventKind::Moved) {
            self.pointer = Some((ev.column, ev.row));
            let new_hover = if self.cfg.ui.mouse_hover && !self.dragging_progress {
                let overlay_open = self.overlay.is_some();
                self.hit_regions
                    .iter()
                    .rev()
                    .find(|r| mouse_inside(r.rect, ev.column, ev.row))
                    .map(|r| r.action.clone())
                    .filter(|a| {
                        if overlay_open {
                            matches!(a, HitAction::OverlayRow(_) | HitAction::OverlayButton(_))
                        } else {
                            true
                        }
                    })
            } else {
                None
            };
            if new_hover != self.hover_action {
                self.hover_action = new_hover;
                self.dirty = true;
            }
            return;
        }
        self.dirty = true;
        match ev.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.dragging_progress = false;
                let hit = self
                    .hit_regions
                    .iter()
                    .rev()
                    .find(|r| mouse_inside(r.rect, ev.column, ev.row))
                    .cloned();
                let Some(region) = hit else { return };
                if self.overlay.is_some()
                    && !matches!(region.action, HitAction::OverlayRow(_) | HitAction::OverlayButton(_))
                {
                    return;
                }
                self.handle_hit(region, ev.column, ev.modifiers);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.dragging_progress = false;
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if self.dragging_progress {
                    if let Some(rect) = self
                        .hit_regions
                        .iter()
                        .find(|r| r.action == HitAction::ProgressBar)
                        .map(|r| r.rect)
                    {
                        self.seek_from_click(rect, ev.column);
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                // Right-clicking a song row appends it to the play queue (mouse path
                // for building a queue without replacing what is playing).
                if self.overlay.is_some() {
                    return;
                }
                let hit = self
                    .hit_regions
                    .iter()
                    .rev()
                    .find(|r| mouse_inside(r.rect, ev.column, ev.row))
                    .cloned();
                if let Some(HitRegion { action: HitAction::PageRow(sel), .. }) = hit {
                    let rows = self.current_rows();
                    let song_id = selected_row_index(&rows, sel).and_then(|idx| match &rows[idx].kind {
                        RowKind::Song(id) => Some(id.clone()),
                        RowKind::LyricHit { song_id, .. } => Some(song_id.clone()),
                        _ => None,
                    });
                    if let Some(id) = song_id {
                        self.queue_songs(vec![id]);
                    }
                }
            }
            MouseEventKind::ScrollDown => self.handle_scroll(ev.column, ev.row, true),
            MouseEventKind::ScrollUp => self.handle_scroll(ev.column, ev.row, false),
            _ => {}
        }
    }

    fn seek_from_click(&mut self, rect: Rect, col: u16) {
        let duration = self.player.duration_ms;
        if duration == 0 || rect.width == 0 {
            return;
        }
        let w = rect.width.saturating_sub(1).max(1) as f64;
        let ratio = ((col.saturating_sub(rect.x)) as f64 / w).clamp(0.0, 1.0);
        let ms = (ratio * duration as f64).round() as u64;
        let effects = self.player.seek(ms);
        self.apply_effects(effects);
    }

    fn handle_hit(&mut self, region: HitRegion, col: u16, modifiers: KeyModifiers) {
        let action = region.action.clone();
        match action {
            HitAction::SidebarToggle => {
                self.sidebar_collapsed = !self.sidebar_collapsed;
                self.save_config();
            }
            HitAction::SidebarEntry(ordinal) => {
                self.sidebar_selected = ordinal;
                self.activate_sidebar();
            }
            HitAction::TopBack => self.go_back(),
            HitAction::TopForward => self.go_forward(),
            HitAction::TopSearch => {
                if self.route == Route::Search {
                    self.focus = FocusPane::Content;
                    self.search.editing = true;
                    self.search.cursor = self.search.input.chars().count();
                } else {
                    self.navigate(Route::Search);
                }
            }
            HitAction::PageTabPrev => self.switch_page_tab(-1),
            HitAction::PageTabNext => self.switch_page_tab(1),
            HitAction::PlayPrev => {
                let effects = self.player.prev();
                self.apply_effects(effects);
            }
            HitAction::PlayToggle => {
                let effects = self.player.toggle();
                self.apply_effects(effects);
            }
            HitAction::PlayNext => {
                let effects = self.player.next(true);
                self.apply_effects(effects);
            }
            HitAction::PlayMode => {
                let effects = self.player.cycle_mode();
                self.apply_effects(effects);
            }
            HitAction::PlayMute => {
                let effects = self.player.toggle_mute();
                self.apply_effects(effects);
                self.toast(format!("静音：{}", if self.player.muted { "开" } else { "关" }), false);
            }
            HitAction::PlayHeart => self.toggle_favorite_target(),
            HitAction::PlayAdd => self.open_add_to_playlist(),
            HitAction::PlayQueue => self.toggle_queue_drawer(),
            HitAction::PlayNowPlaying => self.toggle_now_playing(),
            HitAction::PlayViz => self.toggle_visualizer(),
            HitAction::PlayVolumeUp => {
                let effects = self.player.adjust_volume(5);
                self.apply_effects(effects);
            }
            HitAction::PlayVolumeDown => {
                let effects = self.player.adjust_volume(-5);
                self.apply_effects(effects);
            }
            HitAction::ProgressBar => {
                self.dragging_progress = true;
                self.seek_from_click(region.rect, col);
            }
            HitAction::LyricRow(line_idx) => {
                if let Some(line) = self.lyric.doc.lines.get(line_idx) {
                    let ms = line.start_ms;
                    let effects = self.player.seek(ms);
                    self.apply_effects(effects);
                    self.lyric.follow = true;
                    self.toast(format!("跳转到歌词 {}（点击后恢复跟随）", fmt_ms(ms)), false);
                }
            }
            HitAction::ResumeFollow => {
                self.lyric.follow = true;
                self.toast("歌词跟随已恢复", false);
            }
            HitAction::ToggleTranslation => self.toggle_translation(),
            HitAction::PageRow(sel) => {
                if self.focus != FocusPane::Content {
                    self.focus = FocusPane::Content;
                }
                if self.route == Route::Search {
                    self.search.editing = false;
                    self.search.sel = sel;
                    self.activate_selected_row();
                } else {
                    let mut state = self.current_list_state();
                    state.sel = sel;
                    let rows = self.current_rows();
                    clamp_list(&mut state, &rows);
                    self.store_list_state(state);
                    if self.route_supports_selection() {
                        let ctrl = modifiers.contains(KeyModifiers::CONTROL);
                        // Ctrl+click enters selection mode and toggles the row.
                        // Once inside, plain clicks anywhere on a row (including
                        // its [ ]/[x] checkbox) directly toggle selection.
                        if self.selection.active || ctrl {
                            let song_id = selected_row_index(&rows, sel).and_then(|idx| match &rows[idx].kind {
                                RowKind::Song(id) => Some(id.clone()),
                                _ => None,
                            });
                            if let Some(song_id) = song_id {
                                self.toggle_selection_song(&song_id);
                            }
                            return;
                        }
                    }
                    self.activate_selected_row();
                }
            }
            HitAction::SearchTab(kind) => {
                if self.search.kind != kind {
                    self.search.kind = kind;
                    self.search.sel = 0;
                    self.search.scroll = 0;
                    if !self.search.input.trim().is_empty() && self.search.status != SearchStatus::Loading {
                        self.execute_search(false);
                    }
                }
                self.search.editing = false;
                self.focus = FocusPane::Content;
            }
            HitAction::OverlayRow(i) => self.handle_overlay_row(i),
            HitAction::OverlayButton(id) => self.handle_overlay_button(&id),
            HitAction::NavModeToggle => self.cycle_nav_mode(),
        }
    }

    fn handle_overlay_row(&mut self, i: usize) {
        let Some(overlay) = self.overlay.clone() else { return };
        match overlay {
            Overlay::AddToPlaylist(mut state) => {
                state.focus = AddFocus::List;
                let list = self.add_filtered_playlists(&state.query);
                if let Some(p) = list.get(i) {
                    if state.selected.contains(&p.id) {
                        state.selected.remove(&p.id);
                    } else {
                        state.selected.insert(p.id.clone());
                    }
                    state.sel = i;
                }
                self.overlay = Some(Overlay::AddToPlaylist(state));
            }
            Overlay::SettingChoice(mut st) => {
                if i < st.labels.len() {
                    st.selected = i;
                    self.overlay = Some(Overlay::SettingChoice(st.clone()));
                    self.apply_setting_choice(&st.key, i);
                }
            }
            Overlay::PlaylistEditor(mut state) => {
                if i < 4 {
                    state.focus = i;
                    state.cursor = self.editor_field(&state, i).chars().count();
                    self.overlay = Some(Overlay::PlaylistEditor(state));
                }
            }
            Overlay::Queue(mut state) => {
                if i < self.player.queue.len() {
                    state.sel = i;
                    state.button_focus = false;
                    let effects = self.player.jump_to(i);
                    self.apply_effects(effects);
                    self.overlay = Some(Overlay::Queue(state));
                }
            }
            Overlay::Login(mut st) => match st.stage {
                LoginStage::Menu => {
                    if i < 4 {
                        st.focus = i;
                        self.overlay = Some(Overlay::Login(st));
                        self.login_menu_select(i);
                    }
                }
                LoginStage::Sms => {
                    if i < 4 {
                        st.focus = i;
                        self.overlay = Some(Overlay::Login(st));
                    }
                }
                LoginStage::Email => {
                    if i < 3 {
                        st.focus = i;
                        self.overlay = Some(Overlay::Login(st));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn handle_overlay_button(&mut self, id: &str) {
        let Some(overlay) = self.overlay.clone() else { return };
        match (overlay, id) {
            (Overlay::AddToPlaylist(mut state), "add_focus_search") => {
                state.focus = AddFocus::Search;
                self.overlay = Some(Overlay::AddToPlaylist(state));
            }
            (Overlay::AddToPlaylist(mut state), "add_new") => {
                state.focus = AddFocus::New;
                self.overlay = Some(Overlay::AddToPlaylist(state));
                let song_ids = match &self.overlay {
                    Some(Overlay::AddToPlaylist(s)) => s.song_ids.clone(),
                    _ => return,
                };
                self.open_playlist_editor_for(None, song_ids);
            }
            (Overlay::AddToPlaylist(_), "add_confirm") => self.confirm_add_to_playlist(),
            (Overlay::AddToPlaylist(_), "add_close") | (Overlay::Help { .. }, "help_close") | (Overlay::Confirm { .. }, "confirm_no") => {
                self.overlay = None;
            }
            (Overlay::Confirm { .. }, "confirm_yes") => self.confirm_overlay_action(),
            (Overlay::PlaylistEditor(_), "editor_save") => self.save_playlist_editor(),
            (Overlay::PlaylistEditor(_), "editor_cancel") => self.overlay = None,
            (Overlay::Queue(mut state), "queue_clear") => {
                state.button_focus = true;
                state.button = 0;
                self.overlay = Some(Overlay::Queue(state));
                self.open_confirm("清空播放队列", "确定清空播放队列并停止播放吗？", ConfirmAction::ClearQueue);
            }
            (Overlay::Queue(_), "queue_close") => self.overlay = None,
            (Overlay::Login(st), "login_qr_confirm") => {
                self.overlay = Some(Overlay::Login(st));
                self.login_qr_confirm();
            }
            (Overlay::Login(st), "login_qr_regen") => {
                self.overlay = Some(Overlay::Login(st));
                self.login_menu_select(0);
            }
            (Overlay::Login(mut st), "login_send_sms") => {
                st.focus = 2;
                self.overlay = Some(Overlay::Login(st));
                self.login_send_sms();
            }
            (Overlay::Login(mut st), "login_submit_sms") => {
                st.focus = 3;
                self.overlay = Some(Overlay::Login(st));
                self.login_submit_sms();
            }
            (Overlay::Login(mut st), "login_submit_email") => {
                st.focus = 2;
                self.overlay = Some(Overlay::Login(st));
                self.login_submit_email();
            }
            (Overlay::Login(_), "login_logout") => self.logout_auth(),
            (Overlay::Login(_), "login_close") => self.overlay = None,
            (Overlay::SettingChoice(_), "setting_choice_close") => self.overlay = None,
            (Overlay::SettingInput(_), "setting_input_submit") => self.submit_setting_input(),
            (Overlay::SettingInput(_), "setting_input_cancel") => self.overlay = None,
            (Overlay::CommentEditor(_), "comment_submit") => self.submit_comment(),
            (Overlay::CommentEditor(_), "comment_cancel") => self.overlay = None,
            (Overlay::Share(_), "share_copy") => self.copy_share_to_clipboard(),
            (Overlay::Share(_), "share_close") => self.overlay = None,
            _ => {}
        }
    }

    fn handle_scroll(&mut self, _col: u16, _row: u16, down: bool) {
        let step: i64 = if down { 1 } else { -1 };
        let Some(overlay) = self.overlay.clone() else {
            if self.route == Route::NowPlaying {
                let d = if down { 3 } else { -3 };
                self.lyric_scroll = (self.lyric_scroll + d).clamp(-2000, 1_000_000);
                if self.lyric.follow {
                    self.lyric.follow = false;
                    self.lyric_scroll_anim_animating_stop();
                    self.toast("已暂停歌词跟随 · 按 R 或点击「恢复跟随」继续", false);
                }
                return;
            }
            if self.focus == FocusPane::Sidebar {
                let n = self.sidebar_selectable_indices().len();
                if n > 0 {
                    let cur = self.sidebar_selected as i64;
                    self.sidebar_selected = (cur + step).clamp(0, n as i64 - 1) as usize;
                }
                return;
            }
            if self.focus == FocusPane::Content {
                self.move_content_selection(step);
            }
            return;
        };
        match overlay {
            Overlay::Help { scroll } => {
                if let Some(Overlay::Help { scroll: s }) = &mut self.overlay {
                    *s = (*s as i64 + step).max(0) as usize;
                }
                let _ = scroll;
            }
            Overlay::Queue(mut state) => {
                let n = self.player.queue.len();
                if n > 0 && !state.button_focus {
                    state.sel = ((state.sel as i64 + step).clamp(0, n as i64 - 1)) as usize;
                }
                self.overlay = Some(Overlay::Queue(state));
            }
            Overlay::AddToPlaylist(mut state) => {
                if state.focus == AddFocus::List {
                    let n = self.add_filtered_playlists(&state.query).len();
                    if n > 0 {
                        state.sel = ((state.sel as i64 + step).clamp(0, n as i64 - 1)) as usize;
                    }
                }
                self.overlay = Some(Overlay::AddToPlaylist(state));
            }
            _ => {}
        }
    }
}

/// Shared text editing helper for single-line inputs. Returns true when the
/// key was a text-editing key (and therefore consumed).
pub fn apply_text_key(key: KeyEvent, text: &mut String, cursor: &mut usize) -> bool {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return false;
    }
    match key.code {
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::ALT) => {
            input_insert(text, cursor, c);
            true
        }
        KeyCode::Backspace => {
            input_backspace(text, cursor);
            true
        }
        KeyCode::Delete => {
            input_delete(text, cursor);
            true
        }
        KeyCode::Left => {
            *cursor = cursor.saturating_sub(1);
            true
        }
        KeyCode::Right => {
            let n = text.chars().count();
            *cursor = (*cursor + 1).min(n);
            true
        }
        KeyCode::Home => {
            *cursor = 0;
            true
        }
        KeyCode::End => {
            *cursor = text.chars().count();
            true
        }
        _ => false,
    }
}


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavDir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKey {
    VolUp,
    VolDown,
    SeekBack,
    SeekFwd,
    SeekBackFar,
    SeekFwdFar,
}

/// True for Shift+key, treating uppercase letter codes as shifted as well
/// (crossterm reports Shift+h as Char('H') + SHIFT, but synthetic events in
/// tests sometimes omit the modifier).
fn key_shift(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::SHIFT)
        || matches!(key.code, KeyCode::Char(c) if c.is_ascii_uppercase())
}

/// Arrow keys interpreted as media keys (used in default `hjkl` mode and in
/// playback-only contexts such as the player-bar pane).
fn arrow_as_media(key: &KeyEvent) -> Option<MediaKey> {
    if key.modifiers.contains(KeyModifiers::CONTROL) || key.modifiers.contains(KeyModifiers::ALT) {
        return None;
    }
    let shift = key_shift(key);
    match key.code {
        KeyCode::Up => Some(MediaKey::VolUp),
        KeyCode::Down => Some(MediaKey::VolDown),
        KeyCode::Left => Some(if shift { MediaKey::SeekBackFar } else { MediaKey::SeekBack }),
        KeyCode::Right => Some(if shift { MediaKey::SeekFwdFar } else { MediaKey::SeekFwd }),
        _ => None,
    }
}
