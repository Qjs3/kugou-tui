//! Modal overlays (help, confirm, queue drawer, add-to-playlist, playlist
//! editor) and the transient toast.

use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::Frame;

use crate::app::*;
use crate::theme::Theme;
use crate::ui::*;

fn modal(frame: &mut Frame, area: Rect, width: u16, height: u16, title: &str, theme: &Theme) -> Rect {
    let w = width.min(area.width.saturating_sub(4)).max(20);
    let h = height.min(area.height.saturating_sub(2)).max(6);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let rect = Rect::new(x, y, w, h);
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .title(Line::styled(format!(" {title} "), Style::default().fg(theme.accent).bg(C_PANEL).add_modifier(Modifier::BOLD)))
        .border_style(Style::default().fg(theme.accent).bg(C_PANEL))
        .style(panel_style());
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    // repaint inner base
    frame.render_widget(Block::default().style(panel_style()), inner);
    inner
}

pub fn render_overlay(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(overlay) = app.overlay.clone() else { return };
    match overlay {
        Overlay::Help { scroll } => render_help(frame, app, area, scroll),
        Overlay::Confirm { title, message, focus_yes, .. } => render_confirm(frame, app, area, &title, &message, focus_yes),
        Overlay::Queue(state) => render_queue_drawer(frame, app, area, state),
        Overlay::AddToPlaylist(state) => render_add_to_playlist(frame, app, area, state),
        Overlay::PlaylistEditor(state) => render_playlist_editor(frame, app, area, state),
    }
}

// ---------------------------------------------------------------------------
// Help
// ---------------------------------------------------------------------------

enum HelpEntry {
    Header(&'static str),
    Key(&'static str, &'static str),
    Text(&'static str),
}

fn help_entries() -> Vec<HelpEntry> {
    use HelpEntry::*;
    vec![
        Header("导航模式（F2 切换 / 设置页「导航键模式」）"),
        Key("hjkl 模式", "默认：j/k 或 h/l 导航；方向键 ←/→ 调进度、↑/↓ 调音量（Shift+←/→ ±30 秒）"),
        Key("方向键模式", "方向键 ↑/↓ 选择、←/→ 切 tab；h/l 调进度（Shift+h/l ±30 秒）、j/k 调音量"),
        Key("通用备用键", "- / = 音量 ±5%；, / . 调进度（Shift 为 ±30 秒）；文本输入框内两种模式行为一致"),
        Header("焦点、页签与 tab 切换"),
        Key("F6", "焦点环：主内容区 → 侧边栏 → 底部播放条（焦点始终高亮可见）"),
        Key("Ctrl+B", "折叠 / 展开侧边栏（窄屏为图标轨，宽屏为完整导航）"),
        Key("导航键", "Up/Down 选择列表项；Left/Right 切换 tab（搜索页切分类，其他页切顶层页签）"),
        Key("H/L 或 ←/→", "搜索页（非输入态）切搜索分类；其他页面按 首页→搜索→榜单→…→账号 循环切页签"),
        Key("[ / ]", "任何普通页面都可切 tab（同 Left/Right 的作用）· 顶栏「‹ ›」可点击切页签"),
        Key("1…9", "快速跳转：1 首页 2 搜索 3 榜单 4 最近 5 收藏 6 下载 7 队列 8 设置 9 账号"),
        Key("g / G", "跳到列表首项 / 末项 · PageUp/PageDown 或 d/u 翻 5 项"),
        Key("Enter", "激活当前项；播放条焦点或正在播放页为展开 / 收起；侧边栏为进入内容区"),
        Key("Tab", "展开或收起正在播放（弹层内改为切换焦点）；与页签切换无关"),
        Key("Esc", "返回上一页 / 退出输入 / 关闭弹层；根页面回到首页"),
        Header("侧边栏 / 歌单"),
        Key("F6 + Up/Down", "聚焦侧边栏后，选中导航项或歌单即切换页面；Enter / Right 把焦点交给内容区"),
        Key("p / e / x", "选中本地歌单后：置顶 / 编辑（重命名·简介·标签·封面表情）/ 删除（确认后乐观更新）"),
        Key("A", "把当前歌曲（或主内容区选中的歌曲）加入歌单：搜索、Space 勾选、Tab 到确认、Enter"),
        Key("E / X / P", "歌单详情页：编辑 / 删除 / 置顶（仅自己的歌单）· Delete 把选中歌曲移出歌单"),
        Key("Enter /→", "「＋ 新建歌单」「帮助」等动作项仍需 Enter / Right 触发"),
        Header("搜索"),
        Key("/", "聚焦搜索框；输入自动搜索（200ms 防抖），Enter 提交并记入历史"),
        Key("输入态", "方向键移动光标、hjkl 输入字母、Space 输入空格；Esc 退出输入"),
        Key("非输入态", "导航键选择结果；H/L 或 ←/→ 或 [ ] 切分类（综合/歌曲/歌手/专辑/歌单/歌词）"),
        Key("Tab / 鼠标", "历史与热门搜索可直接 Enter 或点击；点击分类标签也可切换"),
        Header("播放（文本输入和弹层外全局生效）"),
        Key("Space", "播放 / 暂停；Error 状态下重试当前歌曲"),
        Key("P / N", "上一首 / 下一首（进度超过 3 秒时 P 先回到本曲开头）"),
        Key("媒体键", "hjkl 模式用方向键，方向键模式用 h/l（进度）与 j/k（音量）；备用 -/= ,/."),
        Key("Home / End", "曲首 / 曲尾 · M 静音（保留原音量）"),
        Key("F", "红心收藏（选中歌曲或当前播放歌曲，乐观更新、失败回滚并提示）"),
        Key("T / V", "歌词翻译开关 / 音频可视化开关（当前后端不支持时自动降级并提示）"),
        Key("Q", "打开 / 关闭播放队列抽屉"),
        Key("z / Shift+Z", "选中歌曲（或当前歌曲）加入队列末尾 / 下一首播放；鼠标右键歌曲行 = 加入队列"),
        Key("? / Ctrl+C", "打开本帮助 / 保存并退出（Ctrl+Q 也可退出）"),
        Header("正在播放（Tab 或播放条 ▣ 展开）"),
        Key("导航上下键", "手动滚动歌词（hjkl 模式为 J/K，方向键模式为 ↑/↓）；暂停跟随并显示恢复横幅"),
        Key("R / 点击横幅", "恢复歌词自动跟随 · 点击歌词行跳转到该句时间戳并恢复跟随"),
        Key("进度", "hjkl 模式 ←/→，方向键模式 h/l（Shift ±30 秒）；Home/End 曲首尾；点击 / 拖动进度条"),
        Key("逐字高亮", "带逐字 / KRC 时间戳的歌词自动逐词着色：已唱=强调色，当前词=反色下划线，未唱=白色"),
        Key("鼠标进度条", "点击或按住拖动跳转；音质 / 倍速在设置页可切换"),
        Key("可视化", "默认关闭，可记忆；样式可选 字符柱状 / Braille 点阵 / 色块，固定 4 行，不挤压歌词与进度条"),
        Key("真实频谱", "mpv 后端使用 FFmpeg PCM tap + FFT 分析当前曲目；没有 ffmpeg 时自动降级关闭"),
        Header("队列抽屉 / 队列页"),
        Key("导航上下键", "选择队列项（弹层内 ↑/↓ 与 J/K 始终都可用）"),
        Key("Shift+J / K", "把选中项下移 / 上移（两种导航模式下都可用）"),
        Key("X / Delete", "从队列移除选中项；移除当前项会自动播放下一首"),
        Key("C", "清空队列（弹出确认，确认后停止播放）· Enter 播放选中项"),
        Header("弹层通用"),
        Key("Esc", "关闭弹层（确认框中等同取消，不执行操作）"),
        Key("Tab / Shift+Tab", "切换焦点（加入歌单：搜索 → 列表 → 新建 → 确认；编辑器切换字段）"),
        Key("Space / Enter", "勾选歌单 / 确认；编辑器中 Enter 保存、Esc 取消、Ctrl+U 清空字段"),
        Header("鼠标与主题"),
        Key("悬停高亮", "指针移到按钮 / 页签 / 列表行 / 侧边栏 / 歌词行 / 进度条时高亮，离开恢复（设置页可关）"),
        Key("点击", "左键点击按钮 / 行 / 标签 / 歌词行；按住拖动进度条；右键歌曲行加入队列；滚轮滚动"),
        Key("动态主题", "设置页「主题」可切到跟随封面：量化主色 + WCAG 对比度校验（≥ 4.5:1），封面加载后生效"),
        Header("每日 VIP（复刻 e-cells 自动领取）"),
        Key("账号页", "侧边栏「☺」或数字 9：查看登录状态、上次结果、今日记录"),
        Key("Mock", "provider=mock 时可登录演示账号：启动/登录/每 60 秒自动检查并领取"),
        Key("Kugou 真实", "provider=kugou 时读取 kugou_session.json（userid/token）并调用 /youth/* 真实接口"),
        Key("去重键", "身份@YYYY-MM-DD；仅在成功或今日已领取后写入，失败下次自动重试"),
        Text("按 Esc / Enter / ? 关闭本帮助；导航上下键或滚轮滚动"),
    ]
}

fn help_lines_wrapped(width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let width = width.max(24);
    let mut out: Vec<Line<'static>> = Vec::new();
    for entry in help_entries() {
        match entry {
            HelpEntry::Header(h) => {
                out.push(Line::styled(
                    truncate_display(h, width),
                    Style::default().fg(theme.accent2).bg(C_PANEL).add_modifier(Modifier::BOLD),
                ));
            }
            HelpEntry::Key(k, desc) => {
                let prefix = format!("  {k:<16}");
                let prefix_w = sw(&prefix).min(width.saturating_sub(12));
                let prefix_text = truncate_display(&prefix, prefix_w);
                let actual_prefix_w = sw(&prefix_text);
                let desc_w = width.saturating_sub(actual_prefix_w).max(8);
                let parts = wrap_display(desc, desc_w);
                for (i, part) in parts.into_iter().enumerate() {
                    if i == 0 {
                        out.push(Line::from(vec![
                            Span::styled(prefix_text.clone(), Style::default().fg(theme.accent).bg(C_PANEL).add_modifier(Modifier::BOLD)),
                            Span::styled(part, Style::default().fg(C_TEXT).bg(C_PANEL)),
                        ]));
                    } else {
                        out.push(Line::styled(
                            format!("{}{}", " ".repeat(actual_prefix_w), part),
                            Style::default().fg(C_TEXT).bg(C_PANEL),
                        ));
                    }
                }
            }
            HelpEntry::Text(t) => {
                for part in wrap_display(t, width) {
                    out.push(Line::styled(part, Style::default().fg(C_MUTED).bg(C_PANEL)));
                }
            }
        }
    }
    out
}

fn render_help(frame: &mut Frame, app: &mut App, area: Rect, scroll: usize) {
    let inner = modal(frame, area, 92, area.height.saturating_sub(4).min(32), "快捷键与帮助", &app.theme);
    if inner.height < 3 {
        return;
    }
    let list_h = inner.height.saturating_sub(2);
    let lines = help_lines_wrapped(inner.width.saturating_sub(1) as usize, &app.theme);
    let max_scroll = lines.len().saturating_sub(list_h as usize);
    let s = scroll.min(max_scroll);
    if let Some(Overlay::Help { scroll: sc }) = &mut app.overlay {
        *sc = s;
    }
    let visible: Vec<Line<'static>> = lines.into_iter().skip(s).take(list_h as usize).collect();
    let rect = Rect::new(inner.x, inner.y, inner.width, list_h);
    frame.render_widget(Paragraph::new(visible).style(panel_style()), rect);

    let btn_y = inner.y + inner.height - 1;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    let theme = app.theme;
    b.click(" Esc 关闭 ", Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD), app, HitAction::OverlayButton("help_close".into()));
    b.plain("   J/K 或滚轮滚动 · 问号 ? 可再次打开", Style::default().fg(C_DIM).bg(C_PANEL));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
}

// ---------------------------------------------------------------------------
// Confirm
// ---------------------------------------------------------------------------

fn render_confirm(frame: &mut Frame, app: &mut App, area: Rect, title: &str, message: &str, focus_yes: bool) {
    let inner = modal(frame, area, 64, 9, title, &app.theme);
    if inner.height < 4 {
        return;
    }
    let msg_lines: Vec<Line<'static>> = wrap_display(message, inner.width.saturating_sub(2) as usize)
        .into_iter()
        .map(|l| Line::styled(l, Style::default().fg(C_TEXT).bg(C_PANEL)))
        .collect();
    let msg_area = Rect::new(inner.x + 1, inner.y + 1, inner.width.saturating_sub(2), inner.height.saturating_sub(4));
    frame.render_widget(Paragraph::new(msg_lines).style(panel_style()), msg_area);

    let btn_y = inner.y + inner.height - 2;
    let theme = app.theme;
    let yes_style = if focus_yes {
        Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(C_TEXT).bg(C_PANEL_HI)
    };
    let no_style = if !focus_yes {
        Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(C_TEXT).bg(C_PANEL_HI)
    };
    let mut b = LineBuild::new(inner.x + 1, btn_y, inner.width.saturating_sub(2));
    b.click(" 确定 (Enter / Y) ", yes_style, app, HitAction::OverlayButton("confirm_yes".into()));
    b.plain("    ", panel_style());
    b.click(" 取消 (Esc / N) ", no_style, app, HitAction::OverlayButton("confirm_no".into()));
    b.plain("    Tab / ←/→ 切换焦点", Style::default().fg(C_DIM).bg(C_PANEL));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));

    let hint_y = inner.y + inner.height - 1;
    frame.render_widget(
        Paragraph::new(Line::styled("乐观更新：确认后立即生效；若写入失败会自动回滚并提示。", Style::default().fg(C_DIM).bg(C_PANEL))),
        Rect::new(inner.x + 1, hint_y, inner.width.saturating_sub(2), 1),
    );
}

// ---------------------------------------------------------------------------
// Queue drawer
// ---------------------------------------------------------------------------

fn render_queue_drawer(frame: &mut Frame, app: &mut App, area: Rect, state: QueueDrawerState) {
    let inner = modal(frame, area, 76, area.height.saturating_sub(4).min(26), "播放队列（Q / Esc 关闭）", &app.theme);
    if inner.height < 5 {
        return;
    }
    let theme = app.theme;
    let list_h = inner.height.saturating_sub(4) as usize; // info + list + blank + buttons
    let info_y = inner.y;
    let info = format!(
        "{} 首 · 当前第 {} 首 · 模式：{} · 点击列表项播放 · Shift+J/K 调整顺序",
        app.player.queue.len(),
        app.player.current.map(|i| i + 1).unwrap_or(0),
        app.player.mode.label()
    );
    frame.render_widget(
        Paragraph::new(Line::styled(truncate_display(&info, inner.width as usize), Style::default().fg(C_MUTED).bg(C_PANEL))),
        Rect::new(inner.x, info_y, inner.width, 1),
    );

    let list_area = Rect::new(inner.x, inner.y + 1, inner.width, list_h as u16);
    let rows = app.queue_rows();
    if rows.is_empty() {
        render_empty_state(frame, list_area, "≡", "播放队列是空的", &["在首页/搜索选中歌曲按 Enter 播放", "按 Q 或 Esc 关闭"]);
        // keep state sane
        if let Some(Overlay::Queue(s)) = &mut app.overlay {
            s.scroll = 0;
        }
    } else {
        let total = rows.len();
        let sel = state.sel.min(total - 1);
        let mut scroll = state.scroll.min(total.saturating_sub(1));
        if sel < scroll {
            scroll = sel;
        }
        if sel >= scroll + list_h {
            scroll = sel + 1 - list_h;
        }
        let max_scroll = total.saturating_sub(list_h);
        scroll = scroll.min(max_scroll);
        if let Some(Overlay::Queue(s)) = &mut app.overlay {
            s.scroll = scroll;
            s.sel = sel;
        }
        for (i, row) in rows.iter().enumerate().skip(scroll).take(list_h) {
            let y = list_area.y + (i - scroll) as u16;
            let rect = Rect::new(list_area.x, y, list_area.width, 1);
            let selected = i == sel;
            let hovered = app.pointer_in(rect);
            let line = row_line(row, selected, list_area.width as usize, &theme, hovered);
            frame.render_widget(Paragraph::new(line).style(panel_style()), rect);
            app.hit_regions.push(HitRegion { rect, action: HitAction::OverlayRow(i) });
        }
    }

    // Buttons row
    let btn_y = inner.y + inner.height - 2;
    let focus_btn = state.button_focus;
    let clear_style = if focus_btn && state.button == 0 {
        Style::default().fg(C_DARK).bg(C_ERROR).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(C_ERROR).bg(C_PANEL_HI).add_modifier(Modifier::BOLD)
    };
    let close_style = if focus_btn && state.button == 1 {
        Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(C_TEXT).bg(C_PANEL_HI)
    };
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 清空队列 (C) ", clear_style, app, HitAction::OverlayButton("queue_clear".into()));
    b.plain("  ", panel_style());
    b.click(" 关闭 (Esc) ", close_style, app, HitAction::OverlayButton("queue_close".into()));
    b.plain("   Tab 切换按钮焦点 · Enter 触发", Style::default().fg(C_DIM).bg(C_PANEL));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));

    let hint_y = inner.y + inner.height - 1;
    let hint = if focus_btn {
        "按钮焦点：←/→ 选择按钮，Enter 触发；Tab 返回列表"
    } else {
        "J/K 或 ↑/↓ 选择 · Shift+J/K 上移/下移 · X/Delete 移除 · C 清空 · Enter 播放 · 列表外按 z / 右键歌曲行可加入队列"
    };
    frame.render_widget(
        Paragraph::new(Line::styled(truncate_display(hint, inner.width as usize), Style::default().fg(C_DIM).bg(C_PANEL))),
        Rect::new(inner.x, hint_y, inner.width, 1),
    );
}

// ---------------------------------------------------------------------------
// Add to playlist
// ---------------------------------------------------------------------------

fn render_add_to_playlist(frame: &mut Frame, app: &mut App, area: Rect, state: AddToPlaylistState) {
    let song_title = app.songs.get(&state.song_id).map(|s| s.title.clone()).unwrap_or_else(|| state.song_id.clone());
    let inner = modal(frame, area, 68, 16, "加入歌单", &app.theme);
    if inner.height < 8 {
        return;
    }
    let theme = app.theme;
    let w = inner.width as usize;

    // Song line
    frame.render_widget(
        Paragraph::new(Line::styled(
            truncate_display(&format!("歌曲：{song_title}"), w),
            Style::default().fg(theme.accent2).bg(C_PANEL).add_modifier(Modifier::BOLD),
        )),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );

    // Search field
    let search_y = inner.y + 1;
    let search_text = if state.query.is_empty() {
        "⌕ 搜索歌单（名称 / 标签 / 简介）…".to_string()
    } else if state.focus == AddFocus::Search {
        let chars: Vec<char> = state.query.chars().collect();
        let cur = state.cursor.min(chars.len());
        format!("⌕ {}▏{}", chars[..cur].iter().collect::<String>(), chars[cur..].iter().collect::<String>())
    } else {
        format!("⌕ {}", state.query)
    };
    let search_rect = Rect::new(inner.x, search_y, inner.width, 1);
    let search_hover = app.pointer_in(search_rect);
    let mut search_style = if state.focus == AddFocus::Search {
        Style::default().fg(C_TEXT).bg(C_PANEL_HI).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(if state.query.is_empty() { C_DIM } else { C_TEXT }).bg(C_PANEL_HI)
    };
    if search_hover {
        search_style = search_style.bg(C_HOVER).add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
    }
    frame.render_widget(Paragraph::new(Line::styled(pad_right(&search_text, w), search_style)), search_rect);
    app.hit_regions.push(HitRegion { rect: search_rect, action: HitAction::OverlayButton("add_focus_search".into()) });

    let hint_y = inner.y + 2;
    frame.render_widget(
        Paragraph::new(Line::styled(
            truncate_display("Tab 切换焦点 · Space/Enter 勾选 · A 新建 · Esc 关闭", w),
            Style::default().fg(C_DIM).bg(C_PANEL),
        )),
        Rect::new(inner.x, hint_y, inner.width, 1),
    );

    let buttons_h = 2u16;
    let list_top = inner.y + 3;
    let list_h = inner.height.saturating_sub(3 + buttons_h + 1) as usize;
    let list = app.add_filtered_playlists(&state.query);
    let list_area = Rect::new(inner.x, list_top, inner.width, list_h as u16);

    if list.is_empty() {
        render_empty_state(
            frame,
            list_area,
            "♫",
            "还没有可加入的自建歌单",
            &["按 A 或 Tab 到「新建歌单」并 Enter 创建（会同时加入这首歌）", "已勾选的歌单与新建歌单互不冲突；Esc 取消"],
        );
    } else if list_h > 0 {
        let total = list.len();
        let sel = state.sel.min(total - 1);
        let mut scroll = state.scroll.min(total.saturating_sub(1));
        if sel < scroll {
            scroll = sel;
        }
        if sel >= scroll + list_h {
            scroll = sel + 1 - list_h;
        }
        scroll = scroll.min(total.saturating_sub(list_h));
        for (i, p) in list.iter().enumerate().skip(scroll).take(list_h) {
            let y = list_top + (i - scroll) as u16;
            let checked = state.selected.contains(&p.id);
            let row_selected = state.focus == AddFocus::List && i == sel;
            let row_rect = Rect::new(inner.x, y, inner.width, 1);
            let row_hover = app.pointer_in(row_rect);
            let bg = if row_selected {
                theme.selection
            } else if row_hover {
                C_HOVER
            } else {
                C_PANEL
            };
            let prefix = if row_selected { "▌" } else { " " };
            let check = if checked { "[x]" } else { "[ ]" };
            let text = format!("{prefix} {check} {} {}  · {} 首 · {}", p.emoji, p.name, p.song_ids.len(), if p.tags.is_empty() { "无标签".to_string() } else { p.tags.join(" ") });
            let mut mods = if row_selected || checked { Modifier::BOLD } else { Modifier::empty() };
            if row_hover {
                mods |= Modifier::UNDERLINED | Modifier::BOLD;
            }
            let style = Style::default()
                .fg(if row_selected || row_hover { Color::White } else if checked { theme.accent } else { C_TEXT })
                .bg(bg)
                .add_modifier(mods);
            frame.render_widget(Paragraph::new(Line::styled(pad_right(&text, w), style)), row_rect);
            app.hit_regions.push(HitRegion { rect: row_rect, action: HitAction::OverlayRow(i) });
        }
    }

    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    let new_style = if state.focus == AddFocus::New {
        Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(C_TEXT).bg(C_PANEL_HI)
    };
    let ok_style = if state.focus == AddFocus::Confirm {
        Style::default().fg(C_DARK).bg(C_GOOD).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(C_TEXT).bg(C_PANEL_HI)
    };
    b.click(" ＋ 新建歌单 ", new_style, app, HitAction::OverlayButton("add_new".into()));
    b.plain("  ", panel_style());
    let ok_enabled = !state.selected.is_empty();
    let ok_style = if ok_enabled { ok_style } else { Style::default().fg(C_DIM).bg(C_PANEL_HI) };
    b.click(format!(" 确认加入（{}） ", state.selected.len()), ok_style, app, HitAction::OverlayButton("add_confirm".into()));
    b.plain("  ", panel_style());
    b.click(" 关闭 ", Style::default().fg(C_TEXT).bg(C_PANEL_HI), app, HitAction::OverlayButton("add_close".into()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));

    let tip_y = inner.y + inner.height - 1;
    let tip = if state.focus == AddFocus::Confirm {
        "确认加入：Enter 执行；失败会逐项回滚并提示".to_string()
    } else if state.focus == AddFocus::New {
        "新建歌单：Enter 打开编辑弹层，创建后自动加入当前歌曲".to_string()
    } else {
        format!("已选 {} 个歌单 · Shift+Tab 回到搜索 · 点击歌单行可直接勾选", state.selected.len())
    };
    frame.render_widget(
        Paragraph::new(Line::styled(truncate_display(&tip, w), Style::default().fg(C_DIM).bg(C_PANEL))),
        Rect::new(inner.x, tip_y, inner.width, 1),
    );
}

// ---------------------------------------------------------------------------
// Playlist editor
// ---------------------------------------------------------------------------

fn render_playlist_editor(frame: &mut Frame, app: &mut App, area: Rect, state: PlaylistEditorState) {
    let title = if state.playlist_id.is_some() { "编辑歌单" } else if state.then_add_song.is_some() { "新建歌单并加入歌曲" } else { "新建歌单" };
    let inner = modal(frame, area, 66, 16, title, &app.theme);
    if inner.height < 12 {
        return;
    }
    let theme = app.theme;
    let w = inner.width as usize;
    let fields: [(&str, &String, &str); 4] = [
        ("名称 *", &state.name, "必填，例如：深夜电台"),
        ("简介", &state.description, "可选，一句话描述这个歌单"),
        ("标签", &state.tags, "逗号分隔，例如：夜晚, 治愈, 民谣"),
        ("封面表情", &state.emoji, "可选，例如：🌙（留空则自动生成封面色块）"),
    ];
    let mut y = inner.y;
    for (i, (label, text, placeholder)) in fields.iter().enumerate() {
        let focused = state.focus == i;
        let label_style = if focused {
            Style::default().fg(theme.accent).bg(C_PANEL).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_MUTED).bg(C_PANEL)
        };
        frame.render_widget(
            Paragraph::new(Line::styled(format!(" {label}  ·  {placeholder}"), label_style)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        let shown = if text.is_empty() && !focused {
            String::new()
        } else if text.is_empty() {
            "▏".to_string()
        } else if focused {
            let chars: Vec<char> = text.chars().collect();
            let cur = state.cursor.min(chars.len());
            format!(" {}▏{}", chars[..cur].iter().collect::<String>(), chars[cur..].iter().collect::<String>())
        } else {
            format!(" {text}")
        };
        let field_rect = Rect::new(inner.x, y, inner.width, 1);
        let field_hover = !focused && app.pointer_in(field_rect);
        let mut field_style = if focused {
            Style::default().fg(C_TEXT).bg(C_PANEL_HI).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_TEXT).bg(C_PANEL_HI)
        };
        if field_hover {
            field_style = field_style.bg(C_HOVER).add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
        }
        frame.render_widget(Paragraph::new(Line::styled(pad_right(&shown, w), field_style)), field_rect);
        app.hit_regions.push(HitRegion { rect: field_rect, action: HitAction::OverlayRow(i) });
        y += 1;
    }

    let error_y = y;
    if let Some(err) = &state.error {
        frame.render_widget(
            Paragraph::new(Line::styled(
                truncate_display(&format!("⚠ {err}"), w),
                Style::default().fg(C_ERROR).bg(C_PANEL).add_modifier(Modifier::BOLD),
            )),
            Rect::new(inner.x, error_y, inner.width, 1),
        );
    } else {
        frame.render_widget(
            Paragraph::new(Line::styled(
                truncate_display("Tab / ↑/↓ 切换字段 · Enter 保存 · Esc 取消 · 点击输入框定位", w),
                Style::default().fg(C_DIM).bg(C_PANEL),
            )),
            Rect::new(inner.x, error_y, inner.width, 1),
        );
    }

    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 保存 (Enter) ", Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD), app, HitAction::OverlayButton("editor_save".into()));
    b.plain("  ", panel_style());
    b.click(" 取消 (Esc) ", Style::default().fg(C_TEXT).bg(C_PANEL_HI), app, HitAction::OverlayButton("editor_cancel".into()));
    b.plain("  标签用逗号分隔，保存后立即写入 SQLite（失败自动回滚）", Style::default().fg(C_DIM).bg(C_PANEL));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));

    let tip_y = inner.y + inner.height - 1;
    frame.render_widget(
        Paragraph::new(Line::styled(
            truncate_display("Esc 取消并关闭 · 名称不能为空 · 标签可留空 · 完成后可在「我的歌单」中置顶 / 编辑 / 删除", w),
            Style::default().fg(C_DIM).bg(C_PANEL),
        )),
        Rect::new(inner.x, tip_y, inner.width, 1),
    );
}

// ---------------------------------------------------------------------------
// Toast
// ---------------------------------------------------------------------------

pub fn render_toast(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(toast) = app.toast.clone() else { return };
    if area.width < 24 || area.height < 6 {
        return;
    }
    let max_w = (area.width as usize).saturating_sub(8).min(72);
    let text_w = max_w.saturating_sub(6).max(12);
    let lines = wrap_display(&toast.text, text_w);
    let h = lines.len().clamp(1, 3) as u16;
    let w = (lines.iter().take(3).map(|l| sw(l)).max().unwrap_or(0) + 6).min(max_w + 2) as u16;
    let x = area.x + area.width.saturating_sub(w + 2);
    let y = area.y + 1;
    let rect = Rect::new(x, y, w, h);
    frame.render_widget(Clear, rect);
    let (bg, fg) = if toast.error {
        (Color::Rgb(127, 29, 29), Color::Rgb(254, 226, 226))
    } else {
        (Color::Rgb(30, 58, 95), Color::Rgb(224, 242, 254))
    };
    let rendered: Vec<Line<'static>> = lines
        .into_iter()
        .take(3)
        .enumerate()
        .map(|(i, l)| {
            let prefix = if i == 0 { if toast.error { " ⚠ " } else { " ◆ " } } else { "   " };
            Line::styled(format!("{prefix}{l}"), Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD))
        })
        .collect();
    frame.render_widget(Paragraph::new(rendered).style(Style::default().bg(bg)), rect);
}
