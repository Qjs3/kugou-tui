//! Row building and activation for every page (kept separate from input
//! handling to keep `app.rs` manageable).

use chrono::TimeZone;

use crate::app::*;
use crate::cover::effective_protocol;
use crate::domain::*;

impl App {
    // -----------------------------------------------------------------------
    // Sidebar
    // -----------------------------------------------------------------------

    pub fn sidebar_entries(&self) -> Vec<SidebarEntry> {
        let mut out = vec![
            SidebarEntry { kind: SidebarKind::Nav(Route::Home), icon: "◆", label: "发现 / 首页".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Search), icon: "⌕", label: "搜索".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Rank), icon: "♛", label: "排行榜".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Recent), icon: "◷", label: "最近播放".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Favorites), icon: "♥", label: "我的收藏".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Downloads), icon: "↓", label: "下载管理".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Queue), icon: "≡", label: "播放队列".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Favorites), icon: " ", label: "── 我的音乐 ──".into(), header: true, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Favorites), icon: "♥", label: "我喜欢的音乐".into(), header: false, local_playlist: false },
        ];
        for p in &self.library.playlists {
            out.push(SidebarEntry {
                kind: SidebarKind::Playlist(p.id.clone()),
                icon: if p.pinned { "📌" } else { "♫" },
                label: p.name.clone(),
                header: false,
                local_playlist: true,
            });
        }
        out.push(SidebarEntry {
            kind: SidebarKind::NewPlaylist,
            icon: "＋",
            label: "新建歌单".into(),
            header: false,
            local_playlist: false,
        });
        out.push(SidebarEntry { kind: SidebarKind::Nav(Route::Home), icon: " ", label: "──────────".into(), header: true, local_playlist: false });
        out.push(SidebarEntry {
            kind: SidebarKind::Account,
            icon: "☺",
            label: self.vip_identity_label(),
            header: false,
            local_playlist: false,
        });
        out.push(SidebarEntry { kind: SidebarKind::Settings, icon: "⚙", label: "设置".into(), header: false, local_playlist: false });
        out.push(SidebarEntry { kind: SidebarKind::Help, icon: "?", label: "帮助 / 快捷键".into(), header: false, local_playlist: false });
        out
    }

    pub fn sidebar_selectable_indices(&self) -> Vec<usize> {
        self.sidebar_entries()
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.header)
            .map(|(i, _)| i)
            .collect()
    }

    pub fn sidebar_clamp(&mut self) {
        let n = self.sidebar_selectable_indices().len();
        if n == 0 {
            self.sidebar_selected = 0;
        } else if self.sidebar_selected >= n {
            self.sidebar_selected = n - 1;
        }
    }

    pub fn sidebar_selected_entry(&self) -> Option<SidebarEntry> {
        let idxs = self.sidebar_selectable_indices();
        let row = *idxs.get(self.sidebar_selected)?;
        self.sidebar_entries().get(row).cloned()
    }

    pub fn activate_sidebar(&mut self) {
        let Some(entry) = self.sidebar_selected_entry() else { return };
        self.activate_sidebar_entry(entry);
    }

    pub fn activate_sidebar_entry(&mut self, entry: SidebarEntry) {
        match entry.kind {
            SidebarKind::Nav(route) => self.navigate(route),
            SidebarKind::Playlist(id) => self.navigate(Route::Playlist(id)),
            SidebarKind::NewPlaylist => self.open_playlist_editor(None, None),
            SidebarKind::Account => self.navigate(Route::Account),
            SidebarKind::Settings => self.navigate(Route::Settings),
            SidebarKind::Help => self.open_help(),
        }
    }

    // -----------------------------------------------------------------------
    // Row builders
    // -----------------------------------------------------------------------

    pub fn route_title(&self) -> String {
        match &self.route {
            Route::Playlist(id) => match self.find_playlist(id) {
                Some(p) => format!("歌单 · {}", p.name),
                None => "歌单 · 已删除".into(),
            },
            Route::Album(id) => match self.albums.get(id) {
                Some(a) => format!("专辑 · {}", a.name),
                None => "专辑 · 未知".into(),
            },
            Route::Artist(id) => match self.artists.get(id) {
                Some(a) => format!("歌手 · {}", a.name),
                None => "歌手 · 未知".into(),
            },
            other => other.title(),
        }
    }

    pub fn song_row(&self, id: &str, right_override: Option<String>) -> Option<PageRow> {
        let s = self.songs.get(id)?;
        let mut right = right_override.unwrap_or_else(|| fmt_ms(s.duration_ms));
        if !s.playable {
            right = format!("⊘ 不可播 · {right}");
        }
        Some(PageRow::selectable(
            RowKind::Song(id.to_string()),
            format!("{}  {}", if s.playable { "♪" } else { "⊘" }, s.title),
            format!("{} · {}", self.artist_names(s), self.album_name(s)),
            right,
        ))
    }

    pub fn home_rows(&self) -> Vec<PageRow> {
        let mut rows = Vec::new();
        rows.push(PageRow::header("推荐歌单"));
        let mut playlists = self.all_playlists();
        playlists.sort_by(|a, b| b.pinned.cmp(&a.pinned));
        for p in &playlists {
            rows.push(PageRow::selectable(
                RowKind::Playlist(p.id.clone()),
                format!("{}  {}", p.emoji, p.name),
                format!("{} 首 · {}", p.song_ids.len(), if p.description.is_empty() { "暂无简介" } else { &p.description }),
                if p.pinned { format!("置顶 · {}", p.tags.join(" ")) } else { p.tags.join(" ") },
            ));
        }
        rows.push(PageRow::header("新歌速递"));
        let mut new_songs: Vec<&Song> = self.songs.values().collect();
        new_songs.sort_by(|a, b| b.id.cmp(&a.id));
        for s in new_songs.into_iter().take(5) {
            if let Some(r) = self.song_row(&s.id, None) {
                rows.push(r);
            }
        }
        rows.push(PageRow::header("排行榜"));
        for c in &self.charts {
            rows.push(PageRow::selectable(
                RowKind::Chart(c.id.clone()),
                format!("♛  {}", c.name),
                c.description.clone(),
                format!("{} 首", c.song_ids.len()),
            ));
        }
        let recent: Vec<&RecentEntry> = self.library.recent.iter().take(4).collect();
        if !recent.is_empty() {
            rows.push(PageRow::header("最近播放"));
            for r in recent {
                if let Some(row) = self.song_row(&r.song_id, None) {
                    rows.push(row);
                }
            }
        }
        rows
    }

    pub fn rank_rows(&self) -> Vec<PageRow> {
        let mut rows = Vec::new();
        for c in &self.charts {
            rows.push(PageRow::header(format!("♛ {} · {}", c.name, c.description)));
            for (i, sid) in c.song_ids.iter().enumerate() {
                if let Some(row) = self.song_row(sid, Some(format!("#{} · {}", i + 1, self.songs.get(sid).map(|s| fmt_ms(s.duration_ms)).unwrap_or_default()))) {
                    rows.push(row);
                }
            }
        }
        rows
    }

    pub fn recent_rows(&self) -> Vec<PageRow> {
        let mut rows = Vec::new();
        for r in &self.library.recent {
            if let Some(row) = self.song_row(&r.song_id, None) {
                rows.push(row);
            }
        }
        rows
    }

    pub fn favorites_rows(&self) -> Vec<PageRow> {
        self.library
            .favorites
            .iter()
            .filter_map(|id| self.song_row(id, None))
            .collect()
    }

    pub fn queue_rows(&self) -> Vec<PageRow> {
        self.player
            .queue
            .iter()
            .enumerate()
            .filter_map(|(i, q)| {
                let s = self.songs.get(&q.song_id)?;
                let marker = if self.player.current == Some(i) { "▶" } else { " " };
                Some(PageRow::selectable(
                    RowKind::QueueItem(q.uid.clone()),
                    format!("{marker} {:>2}. {}", i + 1, s.title),
                    format!("{} · {}", self.artist_names(s), self.album_name(s)),
                    fmt_ms(s.duration_ms),
                ))
            })
            .collect()
    }

    pub fn playlist_rows(&self, id: &str) -> Vec<PageRow> {
        let Some(p) = self.find_playlist(id) else {
            return vec![PageRow::header("歌单不存在或已被删除")];
        };
        let mut rows = vec![
            PageRow::header(format!("{} {}", p.emoji, p.name)),
            PageRow::header(if p.description.is_empty() { "（暂无简介）".to_string() } else { format!("简介：{}", p.description) }),
            PageRow::header(format!(
                "标签：{} · {} 首{}   [e 编辑 · x 删除 · p 置顶 · Del 移出歌曲]",
                if p.tags.is_empty() { "无".into() } else { p.tags.join(" / ") },
                p.song_ids.len(),
                if p.is_editable() { "" } else { " · 精选歌单（只读）" }
            )),
        ];
        if p.song_ids.is_empty() {
            rows.push(PageRow::header("这个歌单还是空的 · 在别处选中歌曲按 A 即可加入"));
        }
        for sid in &p.song_ids {
            if let Some(row) = self.song_row(sid, None) {
                rows.push(row);
            }
        }
        rows
    }

    pub fn album_rows(&self, id: &str) -> Vec<PageRow> {
        let Some(a) = self.albums.get(id) else {
            return vec![PageRow::header("专辑不存在")];
        };
        let names: Vec<&str> = a.artist_ids.iter().filter_map(|id| self.artists.get(id).map(|x| x.name.as_str())).collect();
        let mut rows = vec![
            PageRow::header(format!("专辑 · {}", a.name)),
            PageRow::header(format!("歌手：{} · 发行：{}", names.join(" / "), a.release_date.clone().unwrap_or_else(|| "未知".into()))),
            PageRow::header(format!("简介：{}", if a.description.is_empty() { "暂无" } else { &a.description })),
        ];
        for sid in &a.song_ids {
            if let Some(row) = self.song_row(sid, None) {
                rows.push(row);
            }
        }
        rows
    }

    pub fn artist_rows(&self, id: &str) -> Vec<PageRow> {
        let Some(a) = self.artists.get(id) else {
            return vec![PageRow::header("歌手不存在")];
        };
        let mut rows = vec![
            PageRow::header(format!("歌手 · {}", a.name)),
            PageRow::header(format!("简介：{}", if a.bio.is_empty() { "暂无" } else { &a.bio })),
            PageRow::header("热门歌曲"),
        ];
        let mut songs: Vec<&Song> = self.songs.values().filter(|s| s.artist_ids.contains(&a.id)).collect();
        songs.sort_by_key(|s| s.track_no.unwrap_or(0));
        for s in songs {
            if let Some(row) = self.song_row(&s.id, None) {
                rows.push(row);
            }
        }
        rows.push(PageRow::header("专辑"));
        let mut albums: Vec<&Album> = self.albums.values().filter(|al| al.artist_ids.contains(&a.id)).collect();
        albums.sort_by(|x, y| x.name.cmp(&y.name));
        for al in albums {
            rows.push(PageRow::selectable(
                RowKind::Album(al.id.clone()),
                format!("💿  {}", al.name),
                format!("{} · {} 首", al.release_date.clone().unwrap_or_else(|| "未知发行".into()), al.song_ids.len()),
                "",
            ));
        }
        rows
    }

    pub fn downloads_rows(&self) -> Vec<PageRow> {
        vec![
            PageRow::header("下载管理"),
            PageRow::header("P1 预留：离线下载、断点续传、音质选择与下载队列将在此管理。"),
            PageRow::header("当前版本尚未启用下载任务（DownloadTask 数据模型与 downloads 表已就绪，接口见 README）。"),
        ]
    }

    pub fn settings_rows(&self) -> Vec<PageRow> {
        let mut rows = Vec::new();
        rows.push(PageRow::header("交互与导航"));
        rows.push(PageRow::selectable(
            RowKind::Setting("nav_mode".into()),
            "导航键模式",
            format!("{} · F2 可随时切换", self.nav_mode().hint()),
            self.nav_mode().label().to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("mouse_hover".into()),
            "鼠标悬停高亮",
            "指针移到按钮 / 页签 / 列表行 / 歌词行时高亮，离开恢复",
            if self.cfg.ui.mouse_hover { "开" } else { "关" }.to_string(),
        ));
        rows.push(PageRow::header("外观与封面"));
        rows.push(PageRow::selectable(
            RowKind::Setting("cover_protocol".into()),
            "封面协议",
            format!("当前生效：{}（Kitty 自动探测为{}）", self.cover_protocol.label(), if self.kitty_env { "可用" } else { "不可用" }),
            self.cfg.ui.cover_protocol.label().to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("theme".into()),
            "主题",
            format!(
                "midnight 固定 / 跟随封面 Material 取色（主色量化 + WCAG 对比度校验）· 当前：{}",
                self.theme.name
            ),
            if self.cfg.ui.follow_cover_theme { "跟随封面" } else { "midnight" }.to_string(),
        ));
        rows.push(PageRow::header("歌词"));
        rows.push(PageRow::selectable(
            RowKind::Setting("translation".into()),
            "双语歌词（翻译）",
            "原文下方显示译文；NowPlaying 中按 T 同样可切换",
            if self.cfg.lyrics.show_translation { "开" } else { "关" }.to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("offset_minus".into()),
            "歌词偏移 −100ms",
            "让歌词更早出现（NowPlaying 中如歌词整体偏慢可调）",
            format!("{} ms", self.cfg.lyrics.offset_ms),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("offset_plus".into()),
            "歌词偏移 +100ms",
            "让歌词更晚出现（歌词整体偏快可调）",
            format!("{} ms", self.cfg.lyrics.offset_ms),
        ));
        rows.push(PageRow::header("播放与可视化"));
        rows.push(PageRow::selectable(
            RowKind::Setting("viz".into()),
            "音频可视化",
            if self.viz_supported {
                match self.audio_kind {
                    ResolvedAudio::Mock => "Mock 合成频谱：字符柱状 / Braille 点阵 / 色块，受帧率上限约束；正在播放中按 V 切换",
                    ResolvedAudio::Mpv => "mpv 真实频谱：FFmpeg PCM tap + FFT（MPV 播放，独立解码分析）；正在播放中按 V 切换",
                }
            } else {
                "当前后端不可用：mpv 频谱需要 ffmpeg（未找到或无法启动），已自动降级关闭"
            },
            if self.cfg.visualizer.enabled { "开" } else { "关" }.to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("viz_style".into()),
            "可视化样式",
            "字符柱状 / Braille 点阵（2×4 点/格）/ 彩色色块",
            self.viz_style_label().to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("viz_fps".into()),
            "可视化帧率上限",
            "可选 10 / 15 / 20 / 30 fps；实际取帧由音频线程节流",
            format!("{} fps", self.cfg.visualizer.fps),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("quality".into()),
            "音质（P1 接口已预留）",
            "标准 / 高品 / 无损；切换后将在下次解析音源时生效",
            self.player.quality.label().to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("speed".into()),
            "倍速播放",
            "0.75x / 1.0x / 1.25x / 1.5x / 2.0x（Mock 与 mpv 后端均支持）",
            format!("{:.2}x", self.player.speed),
        ));
        rows.push(PageRow::header("每日 VIP"));
        rows.push(PageRow::selectable(
            RowKind::Setting("vip_auto".into()),
            "自动领取每日 VIP",
            self.vip_status_line(),
            if self.vip_persisted.auto_enabled { "开" } else { "关" }.to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("vip_now".into()),
            "立即领取每日 VIP",
            format!("方式：{} · 查记录 → 领取 → 升级概念版 VIP", self.vip_mode_label()),
            "Enter".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("vip_account".into()),
            "账号与 VIP 详情",
            self.vip_identity_label(),
            "→".to_string(),
        ));
        rows.push(PageRow::header("数据与帮助"));
        rows.push(PageRow::selectable(
            RowKind::Setting("help".into()),
            "快捷键与帮助",
            "完整键位、鼠标操作、焦点规则",
            "?".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("data_dir".into()),
            "数据目录",
            format!("配置：{}", self.paths.config_file.display()),
            self.paths.data_dir.display().to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("quit".into()),
            "保存并退出",
            "保存播放进度、队列与配置",
            "Ctrl+C".to_string(),
        ));
        rows
    }

    pub fn account_rows(&self) -> Vec<PageRow> {
        let mut rows = Vec::new();
        rows.push(PageRow::header("账号"));
        rows.push(PageRow::selectable(
            RowKind::Account("identity".into()),
            format!("☺ {}", self.vip_identity_label()),
            format!(
                "Provider：{} · 每日 VIP 方式：{} · 自动去重键：身份@日期{}",
                self.provider_id,
                self.vip_mode_label(),
                self.vip_persisted
                    .last_run_key
                    .as_ref()
                    .map(|k| format!("（上次 {}）", k))
                    .unwrap_or_default()
            ),
            "",
        ));
        rows.push(PageRow::header("每日 VIP · 复刻 e-cells 自动领取"));
        rows.push(PageRow::selectable(
            RowKind::Account("vip_now".into()),
            if self.vip_claiming { "⏳ 正在领取每日 VIP…" } else { "🎁 立即领取每日 VIP" },
            format!("{} · 流程：查询本月记录 → 未领取则领取 1 天 VIP → 等待 1 秒 → 升级为概念版 VIP", self.vip_status_line()),
            "Enter".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Account("vip_auto".into()),
            "自动领取每日 VIP",
            "启动、登录成功、每 60 秒检查；成功后按 身份@日期 去重，失败不记录以便重试",
            if self.vip_persisted.auto_enabled { "开" } else { "关" }.to_string(),
        ));
        let today = crate::vip::today_local();
        let today_record = self.mock_vip_records.iter().find(|r| r.day == today);
        rows.push(PageRow::header(format!(
            "Mock 演示记录：今日{} · 共 {} 条{}",
            today_record
                .map(|r| format!("已领取（{}）", r.vip_type.clone().unwrap_or_else(|| "未知".into())))
                .unwrap_or_else(|| "尚未领取".into()),
            self.mock_vip_records.len(),
            if let Some(t) = self.vip_persisted.last_time {
                chrono::Local
                    .timestamp_opt(t, 0)
                    .single()
                    .map(|d| format!(" · 上次结果时间 {}", d.format("%m-%d %H:%M:%S")))
                    .unwrap_or_default()
            } else {
                String::new()
            }
        )));
        rows.push(PageRow::header("登录入口"));
        rows.push(PageRow::selectable(
            RowKind::Account("mock_login".into()),
            if self.mock_logged_in { "退出演示账号（Mock）" } else { "登录演示账号（Mock）" },
            "离线演示：登录后触发自动领取每日 VIP；不访问真实酷狗账号",
            "Enter".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Account("login_sms".into()),
            "手机号验证码登录",
            "P1 预留：e-cells 使用 /login/mobile 发送验证码并校验；当前版本未接入发送短信",
            "P1".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Account("login_email".into()),
            "邮箱登录",
            "P1 预留：登录接口抽象已定义（AuthProvider），当前版本仅展示入口",
            "P1".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Account("login_qr".into()),
            "扫码登录（酷狗 / 微信）",
            "P1 预留：参考 e-cells 的二维码生成与轮询状态机；真实酷狗会话可用 kugou_session.json 导入",
            "P1".to_string(),
        ));
        rows
    }

    pub fn search_quick_rows(&self) -> Vec<PageRow> {
        let mut rows = Vec::new();
        if !self.library.search_history.is_empty() {
            rows.push(PageRow::header("搜索历史"));
            for h in self.library.search_history.iter().take(8) {
                rows.push(PageRow::selectable(
                    RowKind::SearchQuick(h.query.clone()),
                    format!("◷  {}", h.query),
                    format!("{} · 点击或 Enter 再次搜索", h.kind.label()),
                    "历史".to_string(),
                ));
            }
        }
        rows.push(PageRow::header("热门搜索"));
        for q in &self.hot_searches {
            rows.push(PageRow::selectable(
                RowKind::SearchQuick(q.clone()),
                format!("🔥  {}", q),
                "热门搜索",
                "热门".to_string(),
            ));
        }
        if rows.iter().all(|r| !r.is_selectable()) {
            rows.push(PageRow::header("输入关键词开始搜索：歌曲 / 歌手 / 专辑 / 歌单 / 歌词"));
        }
        rows
    }

    pub fn search_result_rows(&self) -> Vec<PageRow> {
        let res = &self.search.results;
        let kind = self.search.kind;
        let mut rows = Vec::new();
        let want = |k: SearchKind| kind == SearchKind::All || kind == k;

        if want(SearchKind::Song) && !res.songs.is_empty() {
            rows.push(PageRow::header(format!("歌曲 ({})", res.songs.len())));
            for s in &res.songs {
                if let Some(row) = self.song_row(&s.id, None) {
                    rows.push(row);
                }
            }
        }
        if want(SearchKind::Lyric) && !res.lyrics.is_empty() {
            rows.push(PageRow::header(format!("歌词 ({})", res.lyrics.len())));
            for hit in &res.lyrics {
                rows.push(PageRow::selectable(
                    RowKind::LyricHit { song_id: hit.song.id.clone(), start_ms: hit.start_ms },
                    format!("❝ {} — {}", hit.song.title, hit.line),
                    format!(
                        "{} · {}{}",
                        self.artist_names(&hit.song),
                        if hit.matched_translation { "译文命中 · " } else { "" },
                        "Enter 从该句播放"
                    ),
                    fmt_ms(hit.start_ms),
                ));
            }
        }
        if want(SearchKind::Playlist) && !res.playlists.is_empty() {
            rows.push(PageRow::header(format!("歌单 ({})", res.playlists.len())));
            for p in &res.playlists {
                rows.push(PageRow::selectable(
                    RowKind::Playlist(p.id.clone()),
                    format!("{}  {}", p.emoji, p.name),
                    format!("{} 首 · {}", p.song_ids.len(), if p.description.is_empty() { "暂无简介" } else { &p.description }),
                    p.tags.join(" "),
                ));
            }
        }
        if want(SearchKind::Artist) && !res.artists.is_empty() {
            rows.push(PageRow::header(format!("歌手 ({})", res.artists.len())));
            for a in &res.artists {
                rows.push(PageRow::selectable(
                    RowKind::Artist(a.id.clone()),
                    format!("☺  {}", a.name),
                    a.bio.clone(),
                    "歌手".to_string(),
                ));
            }
        }
        if want(SearchKind::Album) && !res.albums.is_empty() {
            rows.push(PageRow::header(format!("专辑 ({})", res.albums.len())));
            for a in &res.albums {
                rows.push(PageRow::selectable(
                    RowKind::Album(a.id.clone()),
                    format!("💿  {}", a.name),
                    format!("{} · {} 首", a.release_date.clone().unwrap_or_else(|| "未知发行".into()), a.song_ids.len()),
                    "专辑".to_string(),
                ));
            }
        }
        rows
    }

    /// Rows currently visible on the search page (history/hot picks vs results).
    pub fn search_visible_rows(&self) -> Vec<PageRow> {
        if self.search.input.trim().is_empty() {
            self.search_quick_rows()
        } else {
            self.search_result_rows()
        }
    }

    pub fn current_rows(&self) -> Vec<PageRow> {
        match &self.route {
            Route::Home => self.home_rows(),
            Route::Search => self.search_visible_rows(),
            Route::Rank => self.rank_rows(),
            Route::Recent => self.recent_rows(),
            Route::Favorites => self.favorites_rows(),
            Route::Downloads => self.downloads_rows(),
            Route::Queue => self.queue_rows(),
            Route::Settings => self.settings_rows(),
            Route::Account => self.account_rows(),
            Route::Playlist(id) => self.playlist_rows(id),
            Route::Album(id) => self.album_rows(id),
            Route::Artist(id) => self.artist_rows(id),
            Route::NowPlaying => vec![],
        }
    }

    pub fn current_list_state(&self) -> ListState {
        match &self.route {
            Route::Home => self.home,
            Route::Search => ListState { sel: self.search.sel, scroll: self.search.scroll },
            Route::Rank => self.rank,
            Route::Recent => self.recent,
            Route::Favorites => self.favorites,
            Route::Queue => self.queue_page,
            Route::Settings => self.settings,
            Route::Account => self.account,
            Route::Downloads => self.downloads,
            Route::Playlist(_) | Route::Album(_) | Route::Artist(_) => self.detail,
            Route::NowPlaying => ListState::default(),
        }
    }

    // -----------------------------------------------------------------------
    // Activation
    // -----------------------------------------------------------------------

    pub fn activate_selected_row(&mut self) {
        let rows = self.current_rows();
        let state = self.current_list_state();
        let Some(row_idx) = selected_row_index(&rows, state.sel) else {
            return;
        };
        let activate = self.activate_row(&rows, row_idx);
        let _ = activate;
        // clamp selection after the page may have changed
        self.clamp_current_selection();
    }

    fn activate_row(&mut self, rows: &[PageRow], row_idx: usize) -> bool {
        let Some(row) = rows.get(row_idx).cloned() else { return false };
        match row.kind {
            RowKind::Header => false,
            RowKind::Song(_song_id) => {
                let context: Vec<String> = rows
                    .iter()
                    .filter_map(|r| match &r.kind {
                        RowKind::Song(id) => Some(id.clone()),
                        _ => None,
                    })
                    .collect();
                let start = rows[..row_idx]
                    .iter()
                    .filter(|r| matches!(r.kind, RowKind::Song(_)))
                    .count();
                self.play_songs(context, start, 0);
                true
            }
            RowKind::LyricHit { song_id, start_ms } => {
                self.play_songs(vec![song_id], 0, start_ms);
                self.toast(format!("从 {} 开始播放", fmt_ms(start_ms)), false);
                true
            }
            RowKind::Playlist(id) => {
                self.navigate(Route::Playlist(id));
                true
            }
            RowKind::Artist(id) => {
                self.navigate(Route::Artist(id));
                true
            }
            RowKind::Album(id) => {
                self.navigate(Route::Album(id));
                true
            }
            RowKind::Chart(_) => {
                self.navigate(Route::Rank);
                true
            }
            RowKind::QueueItem(uid) => {
                if let Some(index) = self.player.queue.iter().position(|q| q.uid == uid) {
                    let effects = self.player.jump_to(index);
                    self.apply_effects(effects);
                    true
                } else {
                    false
                }
            }
            RowKind::SearchQuick(query) => {
                self.search.input = query.clone();
                self.search.cursor = query.chars().count();
                self.search.editing = false;
                self.execute_search(true);
                true
            }
            RowKind::Setting(id) => {
                self.activate_setting(&id);
                false
            }
            RowKind::Account(id) => {
                self.activate_account(&id);
                false
            }
        }
    }

    pub fn activate_setting(&mut self, id: &str) {
        match id {
            "cover_protocol" => {
                self.cfg.ui.cover_protocol = self.cfg.ui.cover_protocol.next();
                self.cover_protocol = effective_protocol(self.cfg.ui.cover_protocol, self.kitty_env, self.truecolor);
                self.save_config();
                self.toast(format!("封面协议：{}（生效：{}）", self.cfg.ui.cover_protocol.label(), self.cover_protocol.label()), false);
            }
            "nav_mode" => self.cycle_nav_mode(),
            "mouse_hover" => {
                self.cfg.ui.mouse_hover = !self.cfg.ui.mouse_hover;
                if !self.cfg.ui.mouse_hover {
                    self.pointer = None;
                    self.hover_action = None;
                }
                self.save_config();
                self.toast(format!("鼠标悬停高亮：{}", if self.cfg.ui.mouse_hover { "开" } else { "关" }), false);
            }
            "theme" => {
                let on = !self.cfg.ui.follow_cover_theme;
                self.set_follow_cover_theme(on);
            }
            "translation" => self.toggle_translation(),
            "offset_minus" => {
                self.cfg.lyrics.offset_ms = (self.cfg.lyrics.offset_ms - 100).clamp(-10_000, 10_000);
                self.save_config();
                self.toast(format!("歌词偏移：{} ms（负值让歌词更早出现）", self.cfg.lyrics.offset_ms), false);
            }
            "offset_plus" => {
                self.cfg.lyrics.offset_ms = (self.cfg.lyrics.offset_ms + 100).clamp(-10_000, 10_000);
                self.save_config();
                self.toast(format!("歌词偏移：{} ms（正值让歌词更晚出现）", self.cfg.lyrics.offset_ms), false);
            }
            "viz" => self.toggle_visualizer(),
            "viz_fps" => {
                self.cfg.visualizer.fps = match self.cfg.visualizer.fps {
                    0..=10 => 15,
                    11..=15 => 20,
                    16..=20 => 30,
                    _ => 10,
                };
                self.save_config();
                self.sync_audio_viz();
                self.toast(format!("可视化帧率上限：{} fps（已应用到音频线程）", self.cfg.visualizer.fps), false);
            }
            "viz_style" => {
                let next = self.next_viz_style().to_string();
                self.cfg.visualizer.style = next;
                self.save_config();
                self.toast(format!("可视化样式：{}", self.viz_style_label()), false);
            }
            "quality" => {
                let effects = self.player.cycle_quality();
                self.apply_effects(effects);
            }
            "speed" => {
                let next = match self.player.speed {
                    s if s < 0.9 => 1.0,
                    s if s < 1.1 => 1.25,
                    s if s < 1.4 => 1.5,
                    s if s < 1.9 => 2.0,
                    _ => 0.75,
                };
                let effects = self.player.set_speed(next);
                self.apply_effects(effects);
                self.toast(format!("倍速：{:.2}x", self.player.speed), false);
            }
            "vip_auto" => self.toggle_vip_auto(),
            "vip_now" => self.start_vip_claim(true),
            "vip_account" => self.navigate(Route::Account),
            "help" => self.open_help(),
            "data_dir" => {
                self.toast(format!("数据目录：{} · 配置：{}", self.paths.data_dir.display(), self.paths.config_file.display()), false);
            }
            "quit" => {
                self.persist_player();
                self.save_config();
                self.quit = true;
            }
            _ => {}
        }
    }

    pub fn activate_account(&mut self, id: &str) {
        match id {
            "vip_now" => self.start_vip_claim(true),
            "vip_auto" => self.toggle_vip_auto(),
            "mock_login" => self.toggle_mock_login(),
            "login_sms" | "login_email" | "login_qr" => {
                self.toast("真实登录入口为 P1 预留；酷狗每日 VIP 可通过 kugou_session.json 配置会话（见 README）", false);
            }
            "identity" => {
                self.toast(format!("{} · 去重键：{}", self.vip_identity_label(), self.vip_persisted.last_run_key.clone().unwrap_or_else(|| "尚未成功领取".into())), false);
            }
            _ => {}
        }
    }

    pub fn clamp_current_selection(&mut self) {
        let rows = self.current_rows();
        if self.route == Route::Search {
            let count = selectable_count(&rows);
            if count == 0 {
                self.search.sel = 0;
            } else if self.search.sel >= count {
                self.search.sel = count - 1;
            }
            return;
        }
        let mut state = self.current_list_state();
        clamp_list(&mut state, &rows);
        let clamped = state;
        match &self.route {
            Route::Home => self.home = clamped,
            Route::Rank => self.rank = clamped,
            Route::Recent => self.recent = clamped,
            Route::Favorites => self.favorites = clamped,
            Route::Queue => self.queue_page = clamped,
            Route::Settings => self.settings = clamped,
            Route::Account => self.account = clamped,
            Route::Downloads => self.downloads = clamped,
            Route::Playlist(_) | Route::Album(_) | Route::Artist(_) => self.detail = clamped,
            Route::Search | Route::NowPlaying => {}
        }
    }
}
