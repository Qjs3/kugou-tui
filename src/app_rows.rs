//! Row building and activation for every page (kept separate from input
//! handling to keep `app.rs` manageable).

use chrono::TimeZone;

use crate::app::*;
use crate::config::ProviderKind;
use crate::cover::effective_protocol;
use crate::domain::*;
use crate::social;

impl App {
    // -----------------------------------------------------------------------
    // Sidebar
    // -----------------------------------------------------------------------

    pub fn sidebar_entries(&self) -> Vec<SidebarEntry> {
        let mut out = vec![
            SidebarEntry { kind: SidebarKind::Nav(Route::Home), icon: "◆", label: "发现 / 首页".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Search), icon: "⌕", label: "搜索".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Rank), icon: "♛", label: "排行榜".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Community), icon: "💬", label: "社区 / 评论".into(), header: false, local_playlist: false },
            SidebarEntry { kind: SidebarKind::Nav(Route::Browse), icon: "🏷", label: "分类浏览".into(), header: false, local_playlist: false },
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
        if self.songs.is_empty() {
            rows.push(PageRow::header("在线模式 · 酷狗音乐"));
            rows.push(PageRow::header("按 / 搜索线上歌曲：输入歌名 / 歌手 / 专辑关键词，Enter 搜索，再 Enter 播放"));
            rows.push(PageRow::header("登录：按 0 直接显示酷狗登录二维码 → 打开酷狗 App 扫一扫并确认（或 9 进入账号页）"));
            rows.push(PageRow::header("提示：VIP / 付费歌曲需要登录并具备相应权益；每日 VIP 可在账号页领取"));
            rows.push(PageRow::header("已自动同步酷狗云端「我喜欢」与自建歌单；在线专辑/歌手/榜单接口可按需扩展"));
            return rows;
        }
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
        rows.push(PageRow::header("新专辑"));
        let mut albums: Vec<&Album> = self.albums.values().collect();
        albums.sort_by(|a, b| b.release_date.cmp(&a.release_date).then(a.name.cmp(&b.name)));
        for al in albums.into_iter().take(4) {
            let names: Vec<&str> = al.artist_ids.iter().filter_map(|id| self.artists.get(id).map(|a| a.name.as_str())).collect();
            rows.push(PageRow::selectable(
                RowKind::Album(al.id.clone()),
                format!("💿  {}", al.name),
                format!("{} · {} 首", names.join(" / "), al.song_ids.len()),
                al.release_date.clone().unwrap_or_default(),
            ));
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
        rows.push(PageRow::header("相似推荐"));
        let seed = self.player.current_song_id().map(str::to_owned).unwrap_or_else(|| "s01".into());
        for s in self.similar_songs(&seed, 4) {
            if let Some(r) = self.song_row(&s.id, None) {
                rows.push(r);
            }
        }
        rows.push(PageRow::header("探索"));
        rows.push(PageRow::selectable(
            RowKind::Browse("open".into()),
            "🏷  分类浏览 · 标签筛选与排序",
            "按标签过滤歌曲，并按默认 / 标题 / 时长 / 歌手排序；也可以按 B 进入",
            "Enter".to_string(),
        ));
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

    fn download_status_text(t: &DownloadTask) -> String {
        match t.status {
            DownloadStatus::Queued => "排队中".to_string(),
            DownloadStatus::Running => {
                if let Some(total) = t.bytes_total.filter(|v| *v > 0) {
                    format!("下载中 {}%", ((t.bytes_done as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as u32)
                } else {
                    format!("下载中 {} KB", t.bytes_done / 1024)
                }
            }
            DownloadStatus::Paused => "已暂停（可恢复）".to_string(),
            DownloadStatus::Done => "已完成 · Enter 播放".to_string(),
            DownloadStatus::Failed => "失败 · Enter 重试".to_string(),
            DownloadStatus::Cancelled => "已取消 · Enter 恢复".to_string(),
        }
    }

    pub fn downloads_rows(&self) -> Vec<PageRow> {
        let mut rows = Vec::new();
        rows.push(PageRow::header(format!("下载管理 · 离线目录：{}", self.download_dir.display())));
        let target_title = self
            .player
            .current_song_id()
            .and_then(|id| self.songs.get(id).map(|s| s.title.clone()))
            .unwrap_or_else(|| "当前未在播放（会下载主内容区选中的歌曲）".into());
        rows.push(PageRow::selectable(
            RowKind::Download("current".into()),
            "＋ 下载当前目标歌曲（Shift+D）",
            format!("目标：{} · 音质：{} · Mock 为本地复制，远程流走 Range 断点续传", target_title, self.player.quality.label()),
            "开始下载".to_string(),
        ));
        if self.downloads.is_empty() {
            rows.push(PageRow::header("暂无下载任务 · 在任意页面选中歌曲按 Shift+D，或在上方选择下载当前歌曲"));
        } else {
            rows.push(PageRow::header("下载任务（Enter：播放/恢复/重试 · C：暂停/继续 · X/Delete：删除任务与文件）"));
            for t in &self.downloads {
                let title = self.songs.get(&t.song_id).map(|s| s.title.clone()).unwrap_or_else(|| t.song_id.clone());
                let total = t.bytes_total.filter(|v| *v > 0);
                let size = match total {
                    Some(tot) => format!("{} KB / {} KB", t.bytes_done / 1024, tot / 1024),
                    None => format!("{} KB", t.bytes_done / 1024),
                };
                let mut subtitle = format!("{} · {} · {}", self.player.quality.label(), size, self.download_dir.display());
                let _ = &mut subtitle;
                let sub = match &t.error {
                    Some(e) if t.status == DownloadStatus::Failed => format!("{} · {} · 错误：{}", t.quality.label(), size, e),
                    _ => format!("{} · {}", t.quality.label(), size),
                };
                let icon = match t.status {
                    DownloadStatus::Queued => "◌",
                    DownloadStatus::Running => "↓",
                    DownloadStatus::Paused => "⏸",
                    DownloadStatus::Done => "✓",
                    DownloadStatus::Failed => "⚠",
                    DownloadStatus::Cancelled => "✕",
                };
                rows.push(PageRow::selectable(
                    RowKind::Download(t.id.clone()),
                    format!("{icon} {title}"),
                    sub,
                    Self::download_status_text(t),
                ));
            }
        }
        rows
    }

    /// Similar songs in the local catalogue: shared tags (2 pts each), same artist
    /// (3 pts), same album (1 pt). Excludes the seed song itself.
    pub fn similar_songs(&self, seed_id: &str, limit: usize) -> Vec<Song> {
        let Some(seed) = self.songs.get(seed_id) else {
            return Vec::new();
        };
        let mut scored: Vec<(i32, String, Song)> = Vec::new();
        for s in self.songs.values() {
            if s.id == seed.id {
                continue;
            }
            let mut score = 0;
            for t in &s.tags {
                if seed.tags.contains(t) {
                    score += 2;
                }
            }
            if s.artist_ids.iter().any(|a| seed.artist_ids.contains(a)) {
                score += 3;
            }
            if s.album_id.is_some() && s.album_id == seed.album_id {
                score += 1;
            }
            if score > 0 {
                scored.push((score, s.id.clone(), s.clone()));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        scored.into_iter().take(limit).map(|(_, _, s)| s).collect()
    }

    pub fn browse_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = self.songs.values().flat_map(|s| s.tags.iter().cloned()).collect();
        tags.sort();
        tags.dedup();
        tags
    }

    pub fn browse_rows(&self) -> Vec<PageRow> {
        let tags = self.browse_tags();
        let mut rows = Vec::new();
        rows.push(PageRow::header("分类浏览 · 标签筛选与排序"));
        let tag_label = self.browse_tag.clone().unwrap_or_else(|| "全部".into());
        rows.push(PageRow::selectable(
            RowKind::Browse("tag".into()),
            format!("🏷  标签筛选：{tag_label}"),
            format!("Enter 在 全部 → {} 间循环；当前共 {} 个标签", tags.join(" → "), tags.len()),
            "切换".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Browse("sort".into()),
            format!("↕  排序方式：{}", self.browse_sort.label()),
            "默认（曲库顺序）/ 标题 / 时长 / 歌手；Enter 循环切换".to_string(),
            "切换".to_string(),
        ));
        let mut songs: Vec<&Song> = self
            .songs
            .values()
            .filter(|s| match &self.browse_tag {
                Some(t) => s.tags.iter().any(|x| x == t),
                None => true,
            })
            .collect();
        match self.browse_sort {
            BrowseSort::Default => songs.sort_by(|a, b| a.id.cmp(&b.id)),
            BrowseSort::Title => songs.sort_by(|a, b| a.title.cmp(&b.title)),
            BrowseSort::Duration => songs.sort_by(|a, b| a.duration_ms.cmp(&b.duration_ms)),
            BrowseSort::Artist => songs.sort_by(|a, b| self.artist_names(a).cmp(&self.artist_names(b)).then(a.title.cmp(&b.title))),
        }
        rows.push(PageRow::header(format!("歌曲（{}）", songs.len())));
        if songs.is_empty() {
            rows.push(PageRow::header("没有符合该标签的歌曲，按 Enter 切换标签"));
        }
        for s in songs {
            if let Some(r) = self.song_row(&s.id, None) {
                rows.push(r);
            }
        }
        rows
    }

    pub fn community_rows(&self) -> Vec<PageRow> {
        let Some(song_id) = self.player.current_song_id() else {
            return vec![
                PageRow::header("社区 · 评论与分享"),
                PageRow::header("当前没有正在播放的歌曲"),
                PageRow::header("先播放或选中一首歌，再回到这里发表评论、点赞、关注歌手与分享"),
            ];
        };
        let Some(song) = self.songs.get(song_id) else {
            return vec![PageRow::header("社区 · 歌曲信息缺失")];
        };
        let artist_id = song.artist_ids.first().cloned();
        let artist_name = artist_id.as_ref().and_then(|id| self.artists.get(id)).map(|a| a.name.clone()).unwrap_or_else(|| "未知歌手".into());
        let following = artist_id.as_ref().map(|id| self.social.is_following(id)).unwrap_or(false);
        let mut rows = Vec::new();
        rows.push(PageRow::header(format!("社区 · 《{}》— {}", song.title, artist_name)));
        rows.push(PageRow::selectable(
            RowKind::Community("comment".into()),
            "✍  发表评论",
            format!("当前身份：{} · 评论保存在本地社区数据，可同步", self.auth.user.as_ref().map(|u| u.nickname.clone()).unwrap_or_else(|| "我（未登录）".into())),
            "Enter".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Community("share".into()),
            "↗  分享当前歌曲",
            "生成分享文案（歌名/歌手/专辑/当前歌词/标签/链接）；Enter 后可用 OSC52 复制到剪贴板",
            "Enter".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Community("follow".into()),
            if following { format!("✓ 已关注歌手：{artist_name}") } else { format!("＋ 关注歌手：{artist_name}") },
            "Enter 关注 / 取消关注（保存在本地社交状态）",
            if following { "已关注" } else { "关注" }.to_string(),
        ));
        let comments = social::comments_for(&self.social, song);
        rows.push(PageRow::header(format!("评论（{}）· Enter 点赞 · X/Delete 删除自己的评论", comments.len())));
        for c in &comments {
            let liked = self.social.is_liked(&c.id);
            let when = chrono::Local
                .timestamp_opt(c.created_at, 0)
                .single()
                .map(|d| d.format("%m-%d %H:%M").to_string())
                .unwrap_or_default();
            let tag = if c.is_mine { "我" } else { "听众" };
            rows.push(PageRow::selectable(
                RowKind::Comment(c.id.clone()),
                format!("{}：{}", c.author, c.text),
                format!("{when} · {tag}{}", if c.is_seed { " · 演示评论" } else { "" }),
                format!("{} {}", if liked { "♥" } else { "♡" }, social::likes_for(&self.social, c)),
            ));
        }
        rows
    }

    pub fn settings_rows(&self) -> Vec<PageRow> {
        let mut rows = Vec::new();
        let text_or = |v: &str, fallback: &str| -> String {
            let t = v.trim();
            if t.is_empty() { fallback.to_string() } else { t.to_string() }
        };

        rows.push(PageRow::header("外观与封面"));
        rows.push(PageRow::selectable(
            RowKind::Setting("cover_protocol".into()),
            "封面协议",
            format!(
                "自动：检测到 Kitty 时用 Kitty 像素图，否则 Unicode 半块真实图像（当前环境 Kitty {}）· 当前生效：{}",
                if self.kitty_env { "可用" } else { "不可用" },
                self.cover_protocol.label()
            ),
            self.cfg.ui.cover_protocol.label().to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("theme".into()),
            "主题模式",
            format!(
                "跟随封面 + WCAG 校验：整体界面 MD3 取色（背景/面板/文字/边框/强调色）/ midnight 固定 · 当前：{}",
                self.theme.name
            ),
            if self.cfg.ui.follow_cover_theme { "跟随封面" } else { "midnight" }.to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("sidebar_collapsed".into()),
            "侧边栏默认折叠",
            "启动时把左侧栏折叠为 4 列图标轨（运行中 Ctrl+B 可随时切换）",
            if self.cfg.ui.sidebar_collapsed { "折叠" } else { "展开" }.to_string(),
        ));

        rows.push(PageRow::header("导航与交互"));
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

        rows.push(PageRow::header("播放与音质"));
        rows.push(PageRow::selectable(
            RowKind::Setting("play_mode".into()),
            "播放模式",
            "顺序播放 / 单曲循环 / 列表循环 / 随机播放；也可在播放条点击循环图标",
            self.player.mode.label().to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("volume_minus".into()),
            "音量 −5%",
            format!("当前音量 {}%（范围 0–100；也可用 -/= 或方向键调节）", self.player.volume),
            format!("{}%", self.player.volume),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("volume_plus".into()),
            "音量 +5%",
            format!("当前音量 {}%（范围 0–100；静音开关按 M）", self.player.volume),
            format!("{}%", self.player.volume),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("quality".into()),
            "音质",
            "标准 128k / 高品 320k / 无损 FLAC；切换后立即从当前进度重新加载当前歌曲",
            self.player.quality.label().to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("speed".into()),
            "倍速播放",
            "0.75x / 1.0x / 1.25x / 1.5x / 2.0x（Mock 与 mpv 后端均支持）",
            format!("{:.2}x", self.player.speed),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("resume_on_start".into()),
            "启动时恢复播放",
            "启动后恢复上次的播放进度与暂停状态（关闭则重新开始）",
            if self.cfg.playback.resume_on_start { "开" } else { "关" }.to_string(),
        ));

        rows.push(PageRow::header("歌词与可视化"));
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

        let real = self.cfg.provider.kind == ProviderKind::Kugou;
        rows.push(PageRow::header("曲库与在线账号"));
        rows.push(PageRow::selectable(
            RowKind::Setting("provider_kind".into()),
            "曲库 / 账号模式",
            "Mock：离线演示曲库；酷狗在线：真实扫码登录、搜索播放、云端歌单与「我喜欢」同步（切换后自动重启应用）",
            self.cfg.provider.kind.label().to_string(),
        ));

        let custom_url = self.configured_sync_url();
        let sync_desc = if !custom_url.is_empty() {
            format!("自定义 HTTP 端点：{custom_url}（在「调试（Debug）」分区修改）")
        } else if real {
            if self.vip_identity().is_some() {
                "与酷狗账号云端双向同步「我喜欢」和自建歌单".to_string()
            } else {
                "未登录酷狗：先按 0 扫码登录，再同步云端歌单与喜欢的音乐".to_string()
            }
        } else {
            format!("Mock 模式：与本地共享目录 {} 双向合并（无酷狗账号）", self.paths.data_dir.join("sync").join("kgm_sync.json").display())
        };
        rows.push(PageRow::header("云同步"));
        rows.push(PageRow::selectable(
            RowKind::Setting("cloud_sync_now".into()),
            if self.cloud_syncing { "立即同步（正在同步…）" } else { "立即同步" },
            sync_desc,
            if self.cloud_syncing { "同步中…".to_string() } else { "Enter".to_string() },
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

        rows.push(PageRow::header("调试（Debug）"));
        rows.push(PageRow::selectable(
            RowKind::Setting("audio_backend".into()),
            "音频后端",
            "自动（优先 mpv，找不到回退无声 Mock）/ 强制 mpv / 强制 Mock（模拟时钟与频谱）；切换后自动重启音频后端",
            self.cfg.audio.backend.label().to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("audio_mpv_bin".into()),
            "mpv 可执行文件路径",
            "留空自动使用 KGM_MPV_BIN 或 PATH 中的 mpv；修改后自动重启",
            text_or(&self.cfg.audio.mpv_bin, &format!("自动（{}）", self.cfg.audio.mpv_bin_path())),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("audio_mpv_ao".into()),
            "mpv 音频输出（--ao）",
            "例如 null / pipewire / pulse / alsa；留空使用 mpv 默认输出（也可用 KGM_MPV_AO）",
            text_or(&self.cfg.audio.mpv_ao, "默认"),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("audio_mpv_extra_args".into()),
            "mpv 额外参数",
            "追加到 mpv 命令行的额外参数（空格分隔，如 --volume=80）；修改后自动重启",
            text_or(&self.cfg.audio.mpv_extra_args, "无"),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("audio_ffmpeg_bin".into()),
            "ffmpeg 可执行文件路径",
            "mpv 真实频谱分析使用的 ffmpeg；留空自动使用 KGM_FFMPEG_BIN 或 PATH 中的 ffmpeg；修改后自动重启",
            text_or(&self.cfg.audio.ffmpeg_bin, &format!("自动（{}）", self.cfg.audio.ffmpeg_bin_path())),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("provider_session_file".into()),
            "酷狗会话文件（JSON）",
            "留空使用默认 <data_dir>/kugou_session.json（也支持 KUGOU_SESSION_FILE 环境变量）；修改后自动重启",
            text_or(self.cfg.provider.kugou_session_file.as_deref().unwrap_or(""), "默认"),
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("sync_url".into()),
            "自定义同步地址（URL）",
            "留空：在线模式使用酷狗账号云端（「我喜欢」+ 歌单），Mock 模式使用本地共享目录；填写 http(s) URL 则改用远程快照接口",
            if custom_url.is_empty() { "未设置".to_string() } else { custom_url.clone() },
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("sync_token".into()),
            "同步令牌（Bearer Token）",
            "自定义 HTTP 同步接口的 Authorization: Bearer 令牌（可选；保存后立即生效，界面掩码显示）",
            if self.configured_sync_token().is_empty() { "未设置".to_string() } else { "已设置".to_string() },
        ));
        rows.push(PageRow::selectable(
            RowKind::Setting("data_dir".into()),
            "数据与配置路径",
            format!("配置：{}", self.paths.config_file.display()),
            self.paths.data_dir.display().to_string(),
        ));

        rows.push(PageRow::header("帮助与退出"));
        rows.push(PageRow::selectable(
            RowKind::Setting("help".into()),
            "快捷键与帮助",
            "完整键位、鼠标操作、焦点规则",
            "?".to_string(),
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
        rows.push(PageRow::header("登录入口与账号中心"));
        let real = self.cfg.provider.kind == ProviderKind::Kugou;
        rows.push(PageRow::selectable(
            RowKind::Account("login".into()),
            if self.auth.user.is_some() {
                if real { "👤 个人资料 / 切换账号（酷狗 App 扫码）" } else { "👤 个人资料 / 切换账号（扫码 · 手机号 · 邮箱）" }
            } else if real {
                "👤 登录 / 注册（酷狗 App 扫码，真实）"
            } else {
                "👤 登录（扫码 · 手机号 · 邮箱）"
            },
            if real {
                "真实酷狗扫码登录（也可直接按 0）：终端显示真二维码，酷狗 App 扫一扫并确认"
            } else {
                "离线 Mock 登录流（伪二维码 / 验证码 123456 / 邮箱+密码）；真实酷狗会话仍可用 kugou_session.json 导入"
            },
            "Enter".to_string(),
        ));
        if !real {
            rows.push(PageRow::selectable(
                RowKind::Account("mock_login".into()),
                if self.mock_logged_in { "退出演示账号（Mock）" } else { "一键登录演示账号（Mock）" },
                "离线演示：登录后触发自动领取每日 VIP；不访问真实酷狗账号",
                "Enter".to_string(),
            ));
        }
        rows.push(PageRow::selectable(
            RowKind::Account("login_qr".into()),
            "扫码登录（酷狗 App 扫一扫）",
            if real {
                "打开真实扫码登录：终端显示可扫描二维码，每 2 秒自动检查；也可直接按 0"
            } else {
                "打开登录弹层并直达扫码：绘制终端二维码（演示为伪二维码），Enter 模拟扫码确认"
            },
            "→".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Account("login_sms".into()),
            if real { "手机号验证码登录（暂未启用）" } else { "手机号验证码登录" },
            if real { "真实酷狗短信登录暂未启用，请使用酷狗 App 扫码登录" } else { "打开登录弹层并直达短信登录：手机号 + 演示验证码 123456" },
            "→".to_string(),
        ));
        rows.push(PageRow::selectable(
            RowKind::Account("login_email".into()),
            if real { "邮箱登录（暂未启用）" } else { "邮箱登录" },
            if real { "真实酷狗邮箱登录暂未启用，请使用酷狗 App 扫码登录" } else { "打开登录弹层并直达邮箱 + 密码登录（至少 4 位密码）" },
            "→".to_string(),
        ));
        rows.push(PageRow::header("社交与云同步（P2）"));
        rows.push(PageRow::selectable(
            RowKind::Account("community".into()),
            "💬 社区 / 评论 / 分享 / 关注",
            format!("正在关注 {} 位歌手 · 我的评论 {} 条 · 也可按 C 进入", self.social.following.len(), self.social.user_comments.len()),
            "→".to_string(),
        ));
        let last_sync = self
            .last_sync_at
            .and_then(|t| chrono::Local.timestamp_opt(t, 0).single())
            .map(|d| d.format("%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "尚未同步".into());
        let custom_url = self.configured_sync_url();
        let custom_remote = !custom_url.is_empty();
        let cloud = real && !custom_remote;
        let sync_title = if cloud {
            if self.cloud_syncing { "☁ 酷狗云端同步（正在同步…）" } else { "☁ 酷狗云端同步（我喜欢 + 歌单）" }
        } else if custom_remote {
            "☁ 云同步（HTTP 远端端点双向合并）"
        } else {
            "☁ 云同步（本地共享目录双向合并）"
        };
        let sync_detail = if cloud {
            if self.vip_identity().is_some() {
                format!(
                    "与酷狗账号云端双向同步「我喜欢」和自建歌单 · 上次：{}{}",
                    last_sync,
                    self.last_sync_msg.as_ref().map(|m| format!(" · {m}")).unwrap_or_default()
                )
            } else {
                "未登录酷狗：按 0 扫码登录后即可与云端同步歌单和喜欢的音乐".to_string()
            }
        } else {
            let target = if custom_remote {
                custom_url
            } else {
                self.paths.data_dir.join("sync").join("kgm_sync.json").display().to_string()
            };
            format!("{} · 上次：{}{}", target, last_sync, self.last_sync_msg.as_ref().map(|m| format!(" · {m}")).unwrap_or_default())
        };
        rows.push(PageRow::selectable(
            RowKind::Account("sync".into()),
            sync_title,
            sync_detail,
            if self.cloud_syncing { "同步中…".to_string() } else { "Enter 同步".to_string() },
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
            Route::Community => self.community_rows(),
            Route::Browse => self.browse_rows(),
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
            Route::Downloads => self.downloads_page,
            Route::Community => self.community,
            Route::Browse => self.browse,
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
            RowKind::Download(id) => {
                if id == "current" {
                    self.download_target();
                } else if let Some(task) = self.downloads.iter().find(|d| d.id == id).cloned() {
                    if task.status == DownloadStatus::Done {
                        self.play_downloaded(&id);
                    } else if matches!(task.status, DownloadStatus::Queued | DownloadStatus::Running) {
                        self.toast("正在下载中，请稍候…（C 可暂停，X 可删除）", false);
                    } else {
                        self.retry_download(&id);
                    }
                }
                false
            }
            RowKind::Community(id) => {
                match id.as_str() {
                    "comment" => self.open_comment_editor(),
                    "share" => self.open_share(),
                    "follow" => self.toggle_follow_target_artist(),
                    _ => {}
                }
                false
            }
            RowKind::Comment(id) => {
                self.toggle_like_comment(&id);
                false
            }
            RowKind::Browse(id) => {
                match id.as_str() {
                    "open" => self.navigate(Route::Browse),
                    "tag" => {
                        let tags = self.browse_tags();
                        self.browse_tag = match &self.browse_tag {
                            None => tags.first().cloned(),
                            Some(cur) => {
                                let pos = tags.iter().position(|t| t == cur);
                                match pos {
                                    Some(i) if i + 1 < tags.len() => Some(tags[i + 1].clone()),
                                    _ => None,
                                }
                            }
                        };
                        self.browse = ListState::default();
                    }
                    "sort" => {
                        self.browse_sort = self.browse_sort.next();
                    }
                    _ => {}
                }
                self.clamp_current_selection();
                false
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
            "sidebar_collapsed" => {
                self.sidebar_collapsed = !self.sidebar_collapsed;
                self.cfg.ui.sidebar_collapsed = self.sidebar_collapsed;
                self.save_config();
                self.sidebar_clamp();
                self.toast(format!("侧边栏默认状态：{}", if self.sidebar_collapsed { "折叠" } else { "展开" }), false);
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
            "play_mode" => {
                let effects = self.player.cycle_mode();
                self.apply_effects(effects);
                self.cfg.playback.mode = self.player.mode;
                self.save_config();
            }
            "volume_minus" | "volume_plus" => {
                let delta = if id == "volume_minus" { -5 } else { 5 };
                let effects = self.player.adjust_volume(delta);
                self.apply_effects(effects);
                self.cfg.playback.volume = self.player.volume;
                self.save_config();
                self.toast(format!("音量：{}%", self.player.volume), false);
            }
            "resume_on_start" => {
                self.cfg.playback.resume_on_start = !self.cfg.playback.resume_on_start;
                self.save_config();
                self.toast(format!("启动时恢复播放：{}", if self.cfg.playback.resume_on_start { "开" } else { "关" }), false);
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
                let was_playing = matches!(self.player.state, PlayerState::Playing | PlayerState::Buffering);
                let had_track = self.player.current.is_some()
                    && matches!(self.player.state, PlayerState::Playing | PlayerState::Paused | PlayerState::Buffering);
                let pos = self.player.position_ms;
                let effects = self.player.cycle_quality();
                self.apply_effects(effects);
                self.cfg.playback.quality = self.player.quality;
                self.save_config();
                // Re-resolve the stream at the same position so the new quality
                // takes effect immediately instead of waiting for the next track.
                if had_track {
                    let eff = self.player.reload_current(pos, was_playing);
                    self.apply_effects(eff);
                    let label = self.player.quality.label();
                    self.toast(format!("音质切换为 {label}：正在从 {} 重新加载当前歌曲", fmt_ms(pos)), false);
                }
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
                self.cfg.playback.speed = self.player.speed;
                self.save_config();
                self.toast(format!("倍速：{:.2}x", self.player.speed), false);
            }
            "provider_kind" => {
                self.cfg.provider.kind = self.cfg.provider.kind.next();
                self.save_config();
                self.toast(format!("曲库模式：{} · 正在重启应用…", self.cfg.provider.kind.label()), false);
                self.restart_requested = true;
            }
            "provider_session_file" => {
                let cur = self.cfg.provider.kugou_session_file.clone().unwrap_or_default();
                self.open_setting_input(
                    "provider_session_file",
                    "酷狗会话文件（JSON）",
                    "填写会话 JSON 文件路径；留空使用默认 <data_dir>/kugou_session.json（或 KUGOU_SESSION_FILE）。保存后自动重启应用。",
                    &cur,
                    false,
                );
            }
            "sync_url" => {
                let cur = self.cfg.sync.url.clone();
                self.open_setting_input(
                    "sync_url",
                    "自定义同步地址（URL）",
                    "留空：在线模式用酷狗账号云端，Mock 模式用本地共享目录。填写 http(s) URL 则作为远程 JSON 快照端点（GET/PUT）。",
                    &cur,
                    false,
                );
            }
            "sync_token" => {
                let cur = self.cfg.sync.token.clone();
                self.open_setting_input(
                    "sync_token",
                    "同步令牌（Bearer Token）",
                    "自定义 HTTP 同步端点使用的 Authorization: Bearer 令牌（可选）。留空表示不使用令牌。",
                    &cur,
                    true,
                );
            }
            "cloud_sync_now" => self.sync_now(),
            "audio_backend" => {
                self.cfg.audio.backend = self.cfg.audio.backend.next();
                self.save_config();
                self.toast(format!("音频后端：{} · 正在重启应用…", self.cfg.audio.backend.label()), false);
                self.restart_requested = true;
            }
            "audio_mpv_bin" => {
                let cur = self.cfg.audio.mpv_bin.clone();
                self.open_setting_input(
                    "audio_mpv_bin",
                    "mpv 可执行文件路径",
                    "留空：使用 KGM_MPV_BIN 或 PATH 中的 mpv。填写绝对路径或命令名；保存后自动重启应用。",
                    &cur,
                    false,
                );
            }
            "audio_mpv_ao" => {
                let cur = self.cfg.audio.mpv_ao.clone();
                self.open_setting_input(
                    "audio_mpv_ao",
                    "mpv 音频输出（--ao）",
                    "例如 null / pipewire / pulse / alsa；留空使用 mpv 默认输出或 KGM_MPV_AO。保存后自动重启应用。",
                    &cur,
                    false,
                );
            }
            "audio_mpv_extra_args" => {
                let cur = self.cfg.audio.mpv_extra_args.clone();
                self.open_setting_input(
                    "audio_mpv_extra_args",
                    "mpv 额外参数",
                    "追加到 mpv 命令行的额外参数（空格分隔，例如 --volume=80 --audio-display=no）；保存后自动重启应用。",
                    &cur,
                    false,
                );
            }
            "audio_ffmpeg_bin" => {
                let cur = self.cfg.audio.ffmpeg_bin.clone();
                self.open_setting_input(
                    "audio_ffmpeg_bin",
                    "ffmpeg 可执行文件路径",
                    "mpv 频谱分析使用的 ffmpeg；留空使用 KGM_FFMPEG_BIN 或 PATH 中的 ffmpeg。保存后自动重启应用。",
                    &cur,
                    false,
                );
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
            "login" => self.open_login_overlay(),
            "login_qr" => {
                self.open_login_overlay();
                self.login_menu_select(0);
            }
            "login_sms" => {
                self.open_login_overlay();
                self.login_menu_select(1);
            }
            "login_email" => {
                self.open_login_overlay();
                self.login_menu_select(2);
            }
            "community" => self.navigate(Route::Community),
            "sync" => self.sync_now(),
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
            Route::Downloads => self.downloads_page = clamped,
            Route::Community => self.community = clamped,
            Route::Browse => self.browse = clamped,
            Route::Playlist(_) | Route::Album(_) | Route::Artist(_) => self.detail = clamped,
            Route::Search | Route::NowPlaying => {}
        }
    }
}
