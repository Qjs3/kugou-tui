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

/// Clear an overlay rectangle while also resetting one extra column on each
/// side. Background pages often contain double-width CJK glyphs; if an overlay
/// starts in the middle of one (e.g. at odd/even terminal widths), leaving the
/// leading half behind corrupts the terminal cell grid and can make the popup
/// border disappear. Clearing the side margins prevents split wide characters.
fn clear_overlay_rect(frame: &mut Frame, area: Rect, rect: Rect) {
    let area_right = area.x + area.width;
    let left = rect.x.saturating_sub(1).max(area.x);
    let right = (rect.x + rect.width + 1).min(area_right);
    let expanded = Rect::new(left, rect.y, right.saturating_sub(left), rect.height);
    frame.render_widget(Clear, expanded);
    frame.render_widget(Block::default().style(base_style()), expanded);
    frame.render_widget(Clear, rect);
}

fn modal(frame: &mut Frame, area: Rect, width: u16, height: u16, title: &str, theme: &Theme) -> Rect {
    let w = width.min(area.width.saturating_sub(4)).max(20);
    let h = height.min(area.height.saturating_sub(2)).max(6);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let rect = Rect::new(x, y, w, h);
    clear_overlay_rect(frame, area, rect);
    let block = Block::bordered()
        .title(Line::styled(format!(" {title} "), Style::default().fg(theme.accent).bg(c_panel()).add_modifier(Modifier::BOLD)))
        .border_style(Style::default().fg(theme.accent).bg(c_panel()))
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
        Overlay::Login(state) => render_login(frame, app, area, state),
        Overlay::CommentEditor(state) => render_comment_editor(frame, app, area, state),
        Overlay::Share(state) => render_share(frame, app, area, state),
        Overlay::SettingInput(state) => render_setting_input(frame, app, area, state),
        Overlay::SettingChoice(state) => render_setting_choice(frame, app, area, state),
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
        Key("H/L 或 ←/→", "搜索页（非输入态）切搜索分类；其他页面按 首页→搜索→最近→收藏→下载→队列→设置→账号 循环切页签"),
        Key("[ / ]", "任何普通页面都可切 tab（同 Left/Right 的作用）· 顶栏「‹ ›」可点击切页签"),
        Key("0 / 1…8", "0 打开登录（未登录直达扫码）；1 首页 2 搜索 3 最近 4 收藏 5 下载 6 队列 7 设置 8 账号"),
        Key("g / G", "跳到列表首项 / 末项 · PageUp/PageDown 或 d/u 翻 5 项"),
        Key("Enter", "激活当前项；播放条焦点或正在播放页为展开 / 收起；侧边栏为进入内容区"),
        Key("Tab", "展开或收起正在播放（弹层内改为切换焦点）；与页签切换无关"),
        Key("Esc", "返回上一页 / 退出输入 / 关闭弹层；根页面回到首页"),
        Header("侧边栏 / 歌单"),
        Key("F6 + Up/Down", "聚焦侧边栏后，选中导航项或歌单即切换页面；Enter / Right 把焦点交给内容区"),
        Key("p / e / x", "选中本地歌单后：置顶 / 编辑（重命名·简介·标签·封面表情）/ 删除（确认后乐观更新）"),
        Key("A", "把当前歌曲（或主内容区选中的歌曲）加入歌单：搜索、Space 勾选、Tab 到确认、Enter"),
        Key("E / X / P", "歌单详情页：编辑 / 删除 / 置顶（仅自己的歌单）· Delete 把选中歌曲移出歌单"),
        Header("歌单 / 我喜欢的音乐 · 多选编辑模式"),
        Key("Ctrl+点击 / Ctrl+Enter / Ctrl+↑↓ / Ctrl+J/K", "进入选择模式并勾选当前/目标歌曲（Ctrl+点击或 Ctrl+Enter 立即进入并勾选；Ctrl+方向键进入并加选）"),
        Key("点击 / Enter", "选择模式内直接勾选或取消勾选：鼠标点击行任意位置（包括左侧 [ ] / [x] 勾选框）或按 Enter 切换光标所在行，无需一直按住 Ctrl"),
        Key("Ctrl+A", "全选当前歌单 / 我喜欢的音乐中的全部歌曲"),
        Key("X / Delete", "移除选中歌曲（先弹出确认框；我喜欢的音乐会取消收藏并同步云端）"),
        Key("D", "下载选中的全部歌曲（使用当前音质）"),
        Key("M", "把选中的全部歌曲加入歌单（可多选目标歌单或新建歌单）"),
        Key("Esc", "退出选择模式（不返回上一页）"),
        Key("Enter /→", "「＋ 新建歌单」「帮助」等动作项仍需 Enter / Right 触发"),
        Header("搜索"),
        Key("/", "聚焦搜索框；输入自动搜索（200ms 防抖），Enter 提交并记入历史"),
        Key("输入态", "方向键移动光标、hjkl 输入字母、Space 输入空格；Esc 退出输入"),
        Key("非输入态", "导航键选择结果；H/L 或 ←/→ 或 [ ] 切分类（综合/歌曲/歌手/专辑/歌单/歌词）"),
        Key("Tab / 鼠标", "历史与热门搜索可直接 Enter 或点击；点击分类标签也可切换"),
        Header("播放（文本输入和弹层外全局生效）"),
        Key("Space", "播放 / 暂停；Error 状态下重试当前歌曲"),
        Key("P / N", "上一首 / 下一首（正在播放页改用 h / l；进度超过 3 秒时 P 先回到本曲开头）"),
        Key("媒体键", "hjkl 模式用方向键，方向键模式用 h/l（进度）与 j/k（音量）；备用 -/= ,/."),
        Key("Home / End", "曲首 / 曲尾 · M 静音（保留原音量）"),
        Key("F", "红心收藏（选中歌曲或当前播放歌曲，乐观更新、失败回滚并提示）"),
        Key("T 或 Y", "显示 / 隐藏歌词翻译（正在播放页右下角也有可点击按钮「译文」）；V 开关音频可视化"),
        Key("Q", "打开 / 关闭播放队列抽屉"),
        Key("z / Shift+Z", "选中歌曲（或当前歌曲）加入队列末尾 / 下一首播放；鼠标右键歌曲行 = 加入队列"),
        Key("? / Ctrl+C", "打开本帮助 / 保存并退出（Ctrl+Q 也可退出）"),
        Header("正在播放（Tab 或播放条 ▣ 展开）"),
        Key("导航上下键", "手动滚动歌词（hjkl 模式为 J/K，方向键模式为 ↑/↓）；暂停跟随并显示恢复横幅；自动跟随时逐行平滑滚动"),
        Key("h / l", "上一首 / 下一首（仅正在播放页，替换原 P / N；两种导航模式都可用）"),
        Key("R / 点击横幅", "恢复歌词自动跟随 · 点击歌词行跳转到该句时间戳并恢复跟随"),
        Key("进度", "←/→ 或 ,/.（Shift ±30 秒）；Home/End 曲首尾；点击 / 拖动进度条；h/l 在正在播放页为换歌而非 seek"),
        Key("分栏比例", "设置页「播放页分栏比例」可切换 自适应/封面优先/歌词优先/固定宽度，随窗口宽度动态缩放"),
        Key("逐字高亮", "带逐字 / KRC 时间戳的歌词自动逐词着色：已唱=强调色，当前词=反色下划线，未唱=白色"),
        Key("鼠标进度条", "点击或按住拖动跳转；音质 / 倍速在设置页可切换"),
        Key("译文按钮", "正在播放页右下角（进度条上方）：「译文：显示/隐藏 [T/Y]」可点击切换，状态持久化"),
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
        Key("动态主题", "设置页「主题模式」可切到跟随封面：整体界面 Material Design 3 取色（背景/面板/文字/边框/强调色全部随封面变化，WCAG 校验），结果会缓存供下次启动立即恢复"),
        Key("终端调色盘", "主题模式还可选 16 色 ANSI 或 256 色 xterm 调色盘，界面配色跟随终端配色方案"),
        Header("下载 · 账号 · 社区 · 云同步（P1/P2）"),
        Key("D / Shift+D", "下载主内容区选中歌曲（或当前播放歌曲），使用当前音质；下载页（6）R=继续全部，P=暂停全部，Enter=播放/恢复/重试，C=暂停/继续单项，X/Delete=删除任务与文件；同时最多并行 3 个下载任务，其余排队"),
        Key("离线优先", "已完成下载的歌曲直接播放下载文件（不经过 Provider）；播放中自动预加载下一首，取消/失败保留 .part 可断点续传"),
        Key("C", "打开社区（当前歌曲的评论/分享/关注）；社区页 N 写评论 · S 分享 · X/Delete 删除自己的评论"),
        Key("社区页", "N 写评论 · S 分享（弹层中 Enter 通过 OSC52 复制终端剪贴板）· Enter 点赞评论 · X/Delete 删除自己的评论"),
        Key("登录弹层", "按 0 或账号页（9）→ 登录：Mock 模式扫码 Enter 模拟确认；--provider kugou 为真实酷狗扫码（每 2 秒轮询，Enter 立即检查，R 刷新）；手机号（演示验证码 123456）、邮箱+密码（≥4 位）"),
        Key("云同步", "在线模式：与酷狗云端「我喜欢」和自建歌单双向同步（收藏/歌单增删实时回写）；Mock 模式：与本地/HTTP 快照合并"),
        Key("设置页（8）", "所有配置都在 TUI 设置页分类修改并自动保存；枚举项 Enter 打开选项弹窗，开关项直接切换；调试/高级选项集中在「调试（Debug）」分区"),
        Key("音质切换", "设置页切换音质后立即从当前位置重新解析当前歌曲；暂停状态保持不变"),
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
                    Style::default().fg(theme.accent2).bg(c_panel()).add_modifier(Modifier::BOLD),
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
                            Span::styled(prefix_text.clone(), Style::default().fg(theme.accent).bg(c_panel()).add_modifier(Modifier::BOLD)),
                            Span::styled(part, Style::default().fg(c_text()).bg(c_panel())),
                        ]));
                    } else {
                        out.push(Line::styled(
                            format!("{}{}", " ".repeat(actual_prefix_w), part),
                            Style::default().fg(c_text()).bg(c_panel()),
                        ));
                    }
                }
            }
            HelpEntry::Text(t) => {
                for part in wrap_display(t, width) {
                    out.push(Line::styled(part, Style::default().fg(c_muted()).bg(c_panel())));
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
    b.plain("   J/K 或滚轮滚动 · 问号 ? 可再次打开", Style::default().fg(c_dim()).bg(c_panel()));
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
        .map(|l| Line::styled(l, Style::default().fg(c_text()).bg(c_panel())))
        .collect();
    let msg_area = Rect::new(inner.x + 1, inner.y + 1, inner.width.saturating_sub(2), inner.height.saturating_sub(4));
    frame.render_widget(Paragraph::new(msg_lines).style(panel_style()), msg_area);

    let btn_y = inner.y + inner.height - 2;
    let theme = app.theme;
    let yes_style = if focus_yes {
        Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(c_text()).bg(c_panel_hi())
    };
    let no_style = if !focus_yes {
        Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(c_text()).bg(c_panel_hi())
    };
    let mut b = LineBuild::new(inner.x + 1, btn_y, inner.width.saturating_sub(2));
    b.click(" 确定 (Enter / Y) ", yes_style, app, HitAction::OverlayButton("confirm_yes".into()));
    b.plain("    ", panel_style());
    b.click(" 取消 (Esc / N) ", no_style, app, HitAction::OverlayButton("confirm_no".into()));
    b.plain("    Tab / ←/→ 切换焦点", Style::default().fg(c_dim()).bg(c_panel()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));

    let hint_y = inner.y + inner.height - 1;
    frame.render_widget(
        Paragraph::new(Line::styled("乐观更新：确认后立即生效；若写入失败会自动回滚并提示。", Style::default().fg(c_dim()).bg(c_panel()))),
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
        Paragraph::new(Line::styled(truncate_display(&info, inner.width as usize), Style::default().fg(c_muted()).bg(c_panel()))),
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
        Style::default().fg(c_bg()).bg(c_error()).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(c_error()).bg(c_panel_hi()).add_modifier(Modifier::BOLD)
    };
    let close_style = if focus_btn && state.button == 1 {
        Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(c_text()).bg(c_panel_hi())
    };
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 清空队列 (C) ", clear_style, app, HitAction::OverlayButton("queue_clear".into()));
    b.plain("  ", panel_style());
    b.click(" 关闭 (Esc) ", close_style, app, HitAction::OverlayButton("queue_close".into()));
    b.plain("   Tab 切换按钮焦点 · Enter 触发", Style::default().fg(c_dim()).bg(c_panel()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));

    let hint_y = inner.y + inner.height - 1;
    let hint = if focus_btn {
        "按钮焦点：←/→ 选择按钮，Enter 触发；Tab 返回列表"
    } else {
        "J/K 或 ↑/↓ 选择 · Shift+J/K 上移/下移 · X/Delete 移除 · C 清空 · Enter 播放 · 列表外按 z / 右键歌曲行可加入队列"
    };
    frame.render_widget(
        Paragraph::new(Line::styled(truncate_display(hint, inner.width as usize), Style::default().fg(c_dim()).bg(c_panel()))),
        Rect::new(inner.x, hint_y, inner.width, 1),
    );
}

// ---------------------------------------------------------------------------
// Add to playlist
// ---------------------------------------------------------------------------

fn render_add_to_playlist(frame: &mut Frame, app: &mut App, area: Rect, state: AddToPlaylistState) {
    let song_line = if state.song_ids.len() <= 1 {
        let sid = state.song_ids.first().cloned().unwrap_or_default();
        let song_title = app.songs.get(&sid).map(|s| s.title.clone()).unwrap_or(sid);
        format!("歌曲：{song_title}")
    } else {
        let names: Vec<String> = state
            .song_ids
            .iter()
            .take(3)
            .map(|sid| app.songs.get(sid).map(|s| s.title.clone()).unwrap_or_else(|| sid.clone()))
            .collect();
        let more = if state.song_ids.len() > 3 { format!(" 等 {} 首", state.song_ids.len()) } else { String::new() };
        format!("已选 {} 首歌曲：{}{more}", state.song_ids.len(), names.join("、"))
    };
    let inner = modal(frame, area, 68, 16, "加入歌单", &app.theme);
    if inner.height < 8 {
        return;
    }
    let theme = app.theme;
    let w = inner.width as usize;

    // Song line
    frame.render_widget(
        Paragraph::new(Line::styled(
            truncate_display(&song_line, w),
            Style::default().fg(theme.accent2).bg(c_panel()).add_modifier(Modifier::BOLD),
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
        Style::default().fg(c_text()).bg(c_panel_hi()).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(if state.query.is_empty() { c_dim() } else { c_text() }).bg(c_panel_hi())
    };
    if search_hover {
        search_style = search_style.bg(c_hover()).add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
    }
    frame.render_widget(Paragraph::new(Line::styled(pad_right(&search_text, w), search_style)), search_rect);
    app.hit_regions.push(HitRegion { rect: search_rect, action: HitAction::OverlayButton("add_focus_search".into()) });

    let hint_y = inner.y + 2;
    frame.render_widget(
        Paragraph::new(Line::styled(
            truncate_display("Tab 切换焦点 · Space/Enter 勾选 · A 新建 · Esc 关闭", w),
            Style::default().fg(c_dim()).bg(c_panel()),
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
                c_hover()
            } else {
                c_panel()
            };
            let prefix = if row_selected { "▌" } else { " " };
            let check = if checked { "[x]" } else { "[ ]" };
            let text = format!("{prefix} {check} {} {}  · {} 首 · {}", p.emoji, p.name, p.song_ids.len(), if p.tags.is_empty() { "无标签".to_string() } else { p.tags.join(" ") });
            let mut mods = if row_selected || checked { Modifier::BOLD } else { Modifier::empty() };
            if row_hover {
                mods |= Modifier::UNDERLINED | Modifier::BOLD;
            }
            let style = Style::default()
                .fg(if row_selected || row_hover { c_text() } else if checked { theme.accent } else { c_text() })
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
        Style::default().fg(c_text()).bg(c_panel_hi())
    };
    let ok_style = if state.focus == AddFocus::Confirm {
        Style::default().fg(c_bg()).bg(c_good()).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(c_text()).bg(c_panel_hi())
    };
    b.click(" ＋ 新建歌单 ", new_style, app, HitAction::OverlayButton("add_new".into()));
    b.plain("  ", panel_style());
    let ok_enabled = !state.selected.is_empty();
    let ok_style = if ok_enabled { ok_style } else { Style::default().fg(c_dim()).bg(c_panel_hi()) };
    b.click(format!(" 确认加入（{}） ", state.selected.len()), ok_style, app, HitAction::OverlayButton("add_confirm".into()));
    b.plain("  ", panel_style());
    b.click(" 关闭 ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("add_close".into()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));

    let tip_y = inner.y + inner.height - 1;
    let tip = if state.focus == AddFocus::Confirm {
        "确认加入：Enter 执行；失败会逐项回滚并提示".to_string()
    } else if state.focus == AddFocus::New {
        "新建歌单：Enter 打开编辑弹层，创建后自动加入所选歌曲".to_string()
    } else {
        format!("已选 {} 个歌单 · Shift+Tab 回到搜索 · 点击歌单行可直接勾选", state.selected.len())
    };
    frame.render_widget(
        Paragraph::new(Line::styled(truncate_display(&tip, w), Style::default().fg(c_dim()).bg(c_panel()))),
        Rect::new(inner.x, tip_y, inner.width, 1),
    );
}

// ---------------------------------------------------------------------------
// Playlist editor
// ---------------------------------------------------------------------------

fn render_playlist_editor(frame: &mut Frame, app: &mut App, area: Rect, state: PlaylistEditorState) {
    let title = if state.playlist_id.is_some() { "编辑歌单" } else if !state.then_add_songs.is_empty() { "新建歌单并加入歌曲" } else { "新建歌单" };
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
            Style::default().fg(theme.accent).bg(c_panel()).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(c_muted()).bg(c_panel())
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
            Style::default().fg(c_text()).bg(c_panel_hi()).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(c_text()).bg(c_panel_hi())
        };
        if field_hover {
            field_style = field_style.bg(c_hover()).add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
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
                Style::default().fg(c_error()).bg(c_panel()).add_modifier(Modifier::BOLD),
            )),
            Rect::new(inner.x, error_y, inner.width, 1),
        );
    } else {
        frame.render_widget(
            Paragraph::new(Line::styled(
                truncate_display("Tab / ↑/↓ 切换字段 · Enter 保存 · Esc 取消 · 点击输入框定位", w),
                Style::default().fg(c_dim()).bg(c_panel()),
            )),
            Rect::new(inner.x, error_y, inner.width, 1),
        );
    }

    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 保存 (Enter) ", Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD), app, HitAction::OverlayButton("editor_save".into()));
    b.plain("  ", panel_style());
    b.click(" 取消 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("editor_cancel".into()));
    b.plain("  标签用逗号分隔，保存后立即写入 SQLite（失败自动回滚）", Style::default().fg(c_dim()).bg(c_panel()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));

    let tip_y = inner.y + inner.height - 1;
    frame.render_widget(
        Paragraph::new(Line::styled(
            truncate_display("Esc 取消并关闭 · 名称不能为空 · 标签可留空 · 完成后可在「我的歌单」中置顶 / 编辑 / 删除", w),
            Style::default().fg(c_dim()).bg(c_panel()),
        )),
        Rect::new(inner.x, tip_y, inner.width, 1),
    );
}

// ---------------------------------------------------------------------------
// Login overlay (P1: QR / SMS / e-mail / profile, Mock flows)
// ---------------------------------------------------------------------------

fn render_login(frame: &mut Frame, app: &mut App, area: Rect, st: LoginState) {
    let theme = app.theme;
    match st.stage {
        LoginStage::Menu => {
            let real = app.auth_backend.id() == "kugou";
            let title = if real { "登录 / 酷狗账号（真实扫码）" } else { "登录 / 账号中心（离线演示）" };
            let inner = modal(frame, area, 68, 15, title, &theme);
            if inner.height < 8 {
                return;
            }
            let w = inner.width as usize;
            let top = inner.y;
            let real_items: [(&str, &str); 4] = [
                ("▣  酷狗 App 扫码登录（真实）", "终端显示真实登录二维码；打开酷狗 App 扫一扫并确认，自动轮询登录状态"),
                ("☎  手机号验证码登录", "真实短信登录暂未启用（协议需要 AES/RSA 设备加密），请使用扫码"),
                ("✉  邮箱 + 密码登录", "真实邮箱登录暂未启用，请使用酷狗 App 扫码登录"),
                ("👤  我的资料 / 退出登录", "查看酷狗账号、VIP 状态并退出登录（清除本地会话文件）"),
            ];
            let demo_items: [(&str, &str); 4] = [
                ("▣  酷狗 / 微信扫码登录", "终端绘制二维码（演示为伪二维码），Enter 模拟已扫码并确认"),
                ("☎  手机号验证码登录", "手机号 + 演示验证码 123456；支持发送验证码提示"),
                ("✉  邮箱 + 密码登录", "合法邮箱 + 至少 4 位密码；昵称取邮箱前缀"),
                ("👤  我的资料 / 退出登录", "查看当前账号、登录方式、VIP 状态并退出登录"),
            ];
            let items: [(&str, &str); 4] = if real { real_items } else { demo_items };
            for (i, (title, sub)) in items.iter().enumerate() {
                let y = top + i as u16;
                let selected = st.focus == i;
                let hovered = app.pointer_in(Rect::new(inner.x, y, inner.width, 1));
                let bg = if selected { theme.selection } else if hovered { c_hover() } else { c_panel() };
                let title_style = Style::default().fg(c_text()).bg(bg).add_modifier(Modifier::BOLD);
                let sub_style = Style::default().fg(if selected { c_text() } else { c_muted() }).bg(bg);
                let marker = if selected { "▌ " } else { "  " };
                let t = truncate_display(&format!("{marker}{title}"), w);
                let sline = truncate_display(&format!("    {sub}"), w);
                frame.render_widget(Paragraph::new(Line::styled(pad_right(&t, w), title_style)), Rect::new(inner.x, y, inner.width, 1));
                if (i as u16 + 1) * 2 + 2 <= inner.height.saturating_sub(2) {
                    frame.render_widget(Paragraph::new(Line::styled(pad_right(&sline, w), sub_style)), Rect::new(inner.x, y + 1, inner.width, 1));
                }
                app.hit_regions.push(HitRegion { rect: Rect::new(inner.x, y, inner.width, 2.min(inner.height.saturating_sub(i as u16))), action: HitAction::OverlayRow(i) });
                // extra vertical spacer row is folded into the next item's y below
            }
            let msg_y = inner.y + inner.height.saturating_sub(3);
            if let Some(err) = &st.error {
                frame.render_widget(Paragraph::new(Line::styled(truncate_display(&format!("⚠ {err}"), w), Style::default().fg(c_error()).bg(c_panel()).add_modifier(Modifier::BOLD))), Rect::new(inner.x, msg_y, inner.width, 1));
            } else {
                let note = if real {
                    "真实扫码登录：会话保存到 kugou_session.json（0600），登录成功后自动领取每日 VIP，并用于线上搜索/播放"
                } else {
                    "说明：登录为离线 Mock 演示，不访问真实酷狗账号；真实酷狗会话请使用 kugou_session.json"
                };
                frame.render_widget(Paragraph::new(Line::styled(truncate_display(note, w), Style::default().fg(c_dim()).bg(c_panel()))), Rect::new(inner.x, msg_y, inner.width, 1));
            }
            let mut b = LineBuild::new(inner.x, inner.y + inner.height - 2, inner.width);
            b.click(" 关闭 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_close".into()));
            b.plain("   ↑/↓ 或 J/K 选择 · Enter 确认 · Tab 在弹层间切换焦点", Style::default().fg(c_dim()).bg(c_panel()));
            frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, inner.y + inner.height - 2, inner.width, 1));
        }
        LoginStage::Qr => {
            let real_qr = st.qr_matrix.as_ref().filter(|m| !m.is_empty() && !m[0].is_empty());
            let title = if app.auth_backend.id() == "kugou" { "扫码登录（酷狗 App 扫一扫）" } else { "扫码登录（演示二维码）" };
            if let Some(matrix) = real_qr {
                render_real_qr_panel(frame, app, area, &st, matrix, title, theme);
                return;
            }
            let inner = modal(frame, area, 66, 20, title, &theme);
            if inner.height < 10 {
                return;
            }
            let w = inner.width as usize;
            let qr_rows = if st.qr_rows.is_empty() { crate::auth::pseudo_qr_rows(&st.qr_url, 13) } else { st.qr_rows.clone() };
            let max_rows = inner.height.saturating_sub(6) as usize;
            let mut y = inner.y;
            for (i, row) in qr_rows.iter().take(max_rows).enumerate() {
                let lead = inner.width.saturating_sub(sw(row) as u16) / 2;
                let line = Line::styled(format!("{}{}", " ".repeat(lead as usize), row), Style::default().fg(c_text()).bg(c_bg()));
                frame.render_widget(Paragraph::new(line).style(base_style()), Rect::new(inner.x, y + i as u16, inner.width, 1));
            }
            y += qr_rows.len().min(max_rows) as u16;
            let info = st.info.clone().unwrap_or_else(|| "Enter 模拟扫码并确认 · R 刷新 · Esc 关闭".into());
            frame.render_widget(Paragraph::new(Line::styled(truncate_display(&info, w), Style::default().fg(c_muted()).bg(c_panel()))), Rect::new(inner.x, y, inner.width, 1));
            if let Some(err) = &st.error {
                frame.render_widget(Paragraph::new(Line::styled(truncate_display(&format!("⚠ {err}"), w), Style::default().fg(c_error()).bg(c_panel()).add_modifier(Modifier::BOLD))), Rect::new(inner.x, y + 1, inner.width, 1));
            } else {
                frame.render_widget(Paragraph::new(Line::styled(truncate_display(&format!("URL: {}", st.qr_url), w), Style::default().fg(c_dim()).bg(c_panel()))), Rect::new(inner.x, y + 1, inner.width, 1));
            }
            let btn_y = inner.y + inner.height - 2;
            let mut b = LineBuild::new(inner.x, btn_y, inner.width);
            b.click(" Enter 模拟扫码确认 ", Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD), app, HitAction::OverlayButton("login_qr_confirm".into()));
            b.plain("  ", panel_style());
            b.click(" R 刷新 ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_qr_regen".into()));
            b.plain("  ", panel_style());
            b.click(" 关闭 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_close".into()));
            frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
            frame.render_widget(Paragraph::new(Line::styled(truncate_display("演示二维码不可扫描；Enter 直接模拟手机端已确认。真实酷狗扫码登录需使用 --provider kugou。", w), Style::default().fg(c_dim()).bg(c_panel()))), Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1));
        }
        LoginStage::Sms => render_login_sms(frame, app, area, st, theme),
        LoginStage::Email => render_login_email(frame, app, area, st, theme),
        LoginStage::Profile => render_login_profile(frame, app, area, st, theme),
    }
}

/// Render a real QR code: exact module grid with half-block cells on a white
/// background and white quiet-zone rows. On 80x24 use a borderless full-height
/// panel; on taller terminals use the usual bordered modal with title.
fn draw_qr_rows(frame: &mut Frame, x: u16, y: u16, width: u16, rows: u16, matrix: &[Vec<bool>], w_px: usize) {
    let w = width as usize;
    let white = Style::default().fg(Color::Rgb(0, 0, 0)).bg(Color::Rgb(255, 255, 255));
    let white_bg = Style::default().bg(Color::Rgb(255, 255, 255));
    let lead = w.saturating_sub(w_px) / 2;
    for ry in 0..rows as usize {
        let mut spans: Vec<Span<'static>> = Vec::new();
        spans.push(Span::styled(" ".repeat(lead), white_bg));
        for mx in 0..w_px {
            let top = matrix.get(ry * 2).and_then(|r| r.get(mx)).copied().unwrap_or(false);
            let bot = matrix.get(ry * 2 + 1).and_then(|r| r.get(mx)).copied().unwrap_or(false);
            let ch = match (top, bot) {
                (true, true) => "█",
                (true, false) => "▀",
                (false, true) => "▄",
                _ => " ",
            };
            spans.push(Span::styled(ch, white));
        }
        let tail = w.saturating_sub(lead + w_px);
        spans.push(Span::styled(" ".repeat(tail), white_bg));
        frame.render_widget(Paragraph::new(Line::from(spans)), Rect::new(x, y + ry as u16, width, 1));
    }
}

fn render_real_qr_panel(frame: &mut Frame, app: &mut App, area: Rect, st: &LoginState, matrix: &[Vec<bool>], title: &str, theme: Theme) {
    let n = matrix.len();
    let w_px = matrix.iter().map(|r| r.len()).max().unwrap_or(0);
    if n == 0 || w_px == 0 {
        return;
    }
    let rows = ((n + 1) / 2) as u16; // terminal rows for half-block pixels
    // Bordered layout: 2 white quiet rows top, QR, 1 white quiet row bottom,
    // info, buttons, hint = rows + 6 inner lines + 2 border lines.
    let need_inner = rows + 6;
    let panel_w = 66u16
        .min(area.width.saturating_sub(4))
        .max((w_px as u16 + 8).min(area.width))
        .min(area.width)
        .max(1);
    let white_bg = Style::default().bg(Color::Rgb(255, 255, 255));
    let ink = Color::Rgb(25, 25, 25);

    if area.height >= need_inner + 3 {
        // ---------------- Bordered modal layout (tall terminals) ----------------
        // (one extra row leaves room for the global key-hint bar at the bottom)
        let inner = modal(frame, area, panel_w, need_inner + 2, title, &theme);
        if inner.height < need_inner {
            return;
        }
        let w = inner.width as usize;
        let y_quiet_top1 = inner.y;
        let y_quiet_top2 = inner.y + 1;
        let y_qr = inner.y + 2;
        let y_quiet_bottom = y_qr + rows;
        let y_info = y_quiet_bottom + 1;
        let y_buttons = y_info + 1;
        let y_hint = y_buttons + 1;
        for yy in [y_quiet_top1, y_quiet_top2, y_quiet_bottom] {
            frame.render_widget(Paragraph::new(Line::styled(" ".repeat(w), white_bg)), Rect::new(inner.x, yy, inner.width, 1));
        }
        draw_qr_rows(frame, inner.x, y_qr, inner.width, rows, matrix, w_px);
        let info = st.info.clone().unwrap_or_else(|| "打开酷狗 App 扫一扫并确认登录".into());
        frame.render_widget(Paragraph::new(Line::styled(truncate_display(&info, w), Style::default().fg(c_muted()).bg(c_panel()))), Rect::new(inner.x, y_info, inner.width, 1));
        let mut b = LineBuild::new(inner.x, y_buttons, inner.width);
        b.click(" Enter 立即检查 ", Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD), app, HitAction::OverlayButton("login_qr_confirm".into()));
        b.plain("  ", panel_style());
        b.click(" R 刷新二维码 ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_qr_regen".into()));
        b.plain("  ", panel_style());
        b.click(" 关闭 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_close".into()));
        b.plain("   每 2 秒自动检查扫码状态 · 扫码后在手机上确认", Style::default().fg(c_dim()).bg(c_panel()));
        frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, y_buttons, inner.width, 1));
        if let Some(err) = &st.error {
            frame.render_widget(Paragraph::new(Line::styled(truncate_display(&format!("⚠ {err}"), w), Style::default().fg(c_error()).bg(c_panel()).add_modifier(Modifier::BOLD))), Rect::new(inner.x, y_hint, inner.width, 1));
        } else {
            let hint = "扫码后在手机上确认；登录成功会自动保存会话（kugou_session.json，0600）并领取每日 VIP";
            frame.render_widget(Paragraph::new(Line::styled(truncate_display(hint, w), Style::default().fg(c_dim()).bg(c_panel()))), Rect::new(inner.x, y_hint, inner.width, 1));
        }
        return;
    }

    // The bottom row of the frame is always overwritten by the global hint bar
    // (which already shows "Enter 立即检查 / R 刷新 / Esc 关闭" for the QR
    // overlay), so the compact panel reserves it and uses the full width.
    let compact_h = area.height.saturating_sub(1);
    if compact_h >= rows + 2 {
        // ---------------- Compact white panel (fits 80x24) ----------------
        // Layout: white quiet rows (>=1 top, >=1 bottom) + QR rows; status text
        // sits in the right margin at least 4 columns away from the QR so the
        // quiet zone stays intact and the code remains scannable on 80x24.
        let h = compact_h;
        let rect = Rect::new(area.x, area.y, area.width.max(w_px as u16), h);
        let rect = Rect { width: rect.width.min(area.width), ..rect };
        frame.render_widget(Clear, rect);
        frame.render_widget(Block::default().style(white_bg), rect);
        let top_quiet = ((h - rows) / 2).max(1);
        let y_qr = rect.y + top_quiet;
        draw_qr_rows(frame, rect.x, y_qr, rect.width, rows, matrix, w_px);

        let lead = (rect.width as usize).saturating_sub(w_px) / 2;
        let text_x = rect.x + (lead + w_px + 4) as u16;
        let avail_w = (rect.x + rect.width).saturating_sub(text_x) as usize;
        if avail_w >= 6 {
            let y_start = rect.y + top_quiet + (rows / 2).saturating_sub(4);
            let mut lines: Vec<(String, Style)> = Vec::new();
            if let Some(err) = &st.error {
                let red = Color::Rgb(176, 24, 24);
                lines.push(("⚠ 提示".to_string(), Style::default().fg(red).bg(Color::Rgb(255, 255, 255)).add_modifier(Modifier::BOLD)));
                for l in wrap_display(err, avail_w).into_iter().take(6) {
                    lines.push((l, Style::default().fg(red).bg(Color::Rgb(255, 255, 255))));
                }
            } else {
                let info = st.info.clone().unwrap_or_else(|| "打开酷狗 App 扫一扫并确认登录".into());
                lines.push(("酷狗扫码登录".to_string(), Style::default().fg(ink).bg(Color::Rgb(255, 255, 255)).add_modifier(Modifier::BOLD)));
                lines.push((String::new(), white_bg));
                // Drop the keyboard hints in parentheses; the bottom bar already
                // shows them, keeping the narrow side column readable.
                let short = info.split('（').next().unwrap_or(&info).trim().to_string();
                for l in wrap_display(&short, avail_w).into_iter().take(6) {
                    lines.push((l, Style::default().fg(ink).bg(Color::Rgb(255, 255, 255))));
                }
            }
            for (i, (text, style)) in lines.iter().enumerate() {
                let y = y_start + i as u16;
                if y >= rect.y + rect.height {
                    break;
                }
                frame.render_widget(
                    Paragraph::new(Line::styled(truncate_display(text, avail_w), *style)).style(white_bg),
                    Rect::new(text_x, y, avail_w as u16, 1),
                );
            }
        }
        return;
    }

    // Not enough room for the full QR: explain instead of drawing a broken code.
    let inner = modal(frame, area, panel_w, 9, title, &theme);
    frame.render_widget(
        Paragraph::new(Line::styled("终端高度不足，无法完整显示二维码；请最大化终端后按 R 刷新", Style::default().fg(c_warn()).bg(c_panel()).add_modifier(Modifier::BOLD))),
        Rect::new(inner.x, inner.y + 2, inner.width, 1),
    );
    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" R 刷新 ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_qr_regen".into()));
    b.plain("  ", panel_style());
    b.click(" 关闭 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_close".into()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
}

fn input_line_text(text: &str, cursor: usize, focused: bool, mask: bool) -> String {
    let shown: String = if mask { "•".repeat(text.chars().count()) } else { text.to_string() };
    if !focused {
        return shown;
    }
    let chars: Vec<char> = shown.chars().collect();
    let cur = cursor.min(chars.len());
    format!("{}▏{}", chars[..cur].iter().collect::<String>(), chars[cur..].iter().collect::<String>())
}

fn render_login_sms(frame: &mut Frame, app: &mut App, area: Rect, st: LoginState, theme: Theme) {
    let inner = modal(frame, area, 66, 15, "手机号验证码登录（演示）", &theme);
    if inner.height < 10 {
        return;
    }
    let w = inner.width as usize;
    let y = inner.y;
    if let Some(info) = &st.info {
        frame.render_widget(Paragraph::new(Line::styled(truncate_display(info, w), Style::default().fg(c_good()).bg(c_panel()))), Rect::new(inner.x, y, inner.width, 1));
    } else {
        frame.render_widget(Paragraph::new(Line::styled("演示登录：验证码固定为 123456", Style::default().fg(c_muted()).bg(c_panel()))), Rect::new(inner.x, y, inner.width, 1));
    }
    let render_field = |frame: &mut Frame, app: &mut App, row: u16, idx: usize, label: &str, text: &str, cursor: usize, mask: bool, placeholder: &str| {
        let focused = st.focus == idx;
        let rect = Rect::new(inner.x, y + row, inner.width, 1);
        let hovered = app.pointer_in(rect);
        let mut style = if focused {
            Style::default().fg(c_text()).bg(c_panel_hi()).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(c_text()).bg(c_panel_hi())
        };
        if hovered && !focused {
            style = style.bg(c_hover()).add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
        }
        let body = if text.is_empty() && !focused { placeholder.to_string() } else { input_line_text(text, cursor, focused, mask) };
        let line = format!(" {label}：{body}");
        frame.render_widget(Paragraph::new(Line::styled(pad_right(&line, w), style)), rect);
        app.hit_regions.push(HitRegion { rect, action: HitAction::OverlayRow(idx) });
    };
    render_field(frame, app, 2, 0, "手机号", &st.phone, st.cursor, false, "例如 13800138000");
    render_field(frame, app, 3, 1, "验证码", &st.code, st.cursor, false, "6 位数字（演示 123456）");
    // buttons
    let mut yb = y + 5;
    for (idx, label, id, hot) in [(2usize, " 发送验证码 ", "login_send_sms", false), (3usize, " 登录 ", "login_submit_sms", true)] {
        let focus = st.focus == idx;
        let style = if focus {
            if hot { Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD) } else { Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD) }
        } else {
            Style::default().fg(c_text()).bg(c_panel_hi())
        };
        let mut b = LineBuild::new(inner.x, yb, inner.width);
        b.click(label, style, app, HitAction::OverlayButton(id.into()));
        frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, yb, inner.width, 1));
        yb += 1;
    }
    if let Some(err) = &st.error {
        frame.render_widget(Paragraph::new(Line::styled(truncate_display(&format!("⚠ {err}"), w), Style::default().fg(c_error()).bg(c_panel()).add_modifier(Modifier::BOLD))), Rect::new(inner.x, yb, inner.width, 1));
    }
    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 关闭 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_close".into()));
    b.plain("   Tab / ↑↓ 切换字段与按钮 · Enter 下一项/触发 · Ctrl+U 清空字段", Style::default().fg(c_dim()).bg(c_panel()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
}

fn render_login_email(frame: &mut Frame, app: &mut App, area: Rect, st: LoginState, theme: Theme) {
    let inner = modal(frame, area, 66, 13, "邮箱登录（演示）", &theme);
    if inner.height < 9 {
        return;
    }
    let w = inner.width as usize;
    let y = inner.y;
    if let Some(info) = &st.info {
        frame.render_widget(Paragraph::new(Line::styled(truncate_display(info, w), Style::default().fg(c_muted()).bg(c_panel()))), Rect::new(inner.x, y, inner.width, 1));
    } else {
        frame.render_widget(Paragraph::new(Line::styled("演示登录：任意合法邮箱 + 至少 4 位密码", Style::default().fg(c_muted()).bg(c_panel()))), Rect::new(inner.x, y, inner.width, 1));
    }
    let fields: [(usize, &str, &str, bool, &str); 2] = [
        (0, "邮箱", st.email.as_str(), false, "name@example.com"),
        (1, "密码", st.password.as_str(), true, "至少 4 位"),
    ];
    let mut row = 2u16;
    for (idx, label, text, mask, placeholder) in fields {
        let focused = st.focus == idx;
        let rect = Rect::new(inner.x, y + row, inner.width, 1);
        let hovered = app.pointer_in(rect);
        let mut style = if focused { Style::default().fg(c_text()).bg(c_panel_hi()).add_modifier(Modifier::BOLD) } else { Style::default().fg(c_text()).bg(c_panel_hi()) };
        if hovered && !focused {
            style = style.bg(c_hover()).add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
        }
        let body = if text.is_empty() && !focused { placeholder.to_string() } else { input_line_text(text, st.cursor, focused, mask) };
        frame.render_widget(Paragraph::new(Line::styled(pad_right(&format!(" {label}：{body}"), w), style)), rect);
        app.hit_regions.push(HitRegion { rect, action: HitAction::OverlayRow(idx) });
        row += 1;
    }
    row += 1;
    let focus_btn = st.focus == 2;
    let style = if focus_btn { Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD) } else { Style::default().fg(c_text()).bg(c_panel_hi()) };
    let mut b = LineBuild::new(inner.x, y + row, inner.width);
    b.click(" 登录 ", style, app, HitAction::OverlayButton("login_submit_email".into()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, y + row, inner.width, 1));
    if let Some(err) = &st.error {
        frame.render_widget(Paragraph::new(Line::styled(truncate_display(&format!("⚠ {err}"), w), Style::default().fg(c_error()).bg(c_panel()).add_modifier(Modifier::BOLD))), Rect::new(inner.x, y + row + 1, inner.width, 1));
    }
    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 关闭 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_close".into()));
    b.plain("   Tab / ↑↓ 切换字段与按钮 · Enter 下一项/登录 · Ctrl+U 清空字段", Style::default().fg(c_dim()).bg(c_panel()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
}

fn render_login_profile(frame: &mut Frame, app: &mut App, area: Rect, _st: LoginState, theme: Theme) {
    let inner = modal(frame, area, 64, 13, "个人资料", &theme);
    if inner.height < 9 {
        return;
    }
    let w = inner.width as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    if let Some(u) = &app.auth.user {
        lines.push(Line::styled(format!("昵称：{}", u.nickname), Style::default().fg(c_text()).bg(c_panel()).add_modifier(Modifier::BOLD)));
        lines.push(Line::styled(format!("账号 ID：{}", u.id), Style::default().fg(c_muted()).bg(c_panel())));
        lines.push(Line::styled(format!("登录方式：{} · 会话提供方：{}", u.login_kind, if app.auth.provider.is_empty() { "mock" } else { &app.auth.provider }), Style::default().fg(c_muted()).bg(c_panel())));
        lines.push(Line::styled(format!("会员状态：{} · {}", if u.vip.is_vip { "VIP" } else { "普通用户" }, u.vip.label), Style::default().fg(theme.accent2).bg(c_panel())));
        lines.push(Line::raw(""));
        lines.push(Line::styled(format!("关注歌手：{} 位 · 我的评论：{} 条", app.social.following.len(), app.social.user_comments.len()), Style::default().fg(c_muted()).bg(c_panel())));
        lines.push(Line::styled(format!("每日 VIP：{} · 自动领取：{}", app.vip_status_line(), if app.vip_persisted.auto_enabled { "开" } else { "关" }), Style::default().fg(c_muted()).bg(c_panel())));
        lines.push(Line::raw(""));
        lines.push(Line::styled(truncate_display(&format!("Token：{}…", app.auth.token.chars().take(14).collect::<String>()), w), Style::default().fg(c_dim()).bg(c_panel())));
    } else {
        lines.push(Line::styled("未登录", Style::default().fg(c_muted()).bg(c_panel()).add_modifier(Modifier::BOLD)));
    }
    frame.render_widget(Paragraph::new(lines).style(panel_style()), Rect::new(inner.x, inner.y + 1, inner.width, inner.height.saturating_sub(4)));
    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 退出登录 (Enter) ", Style::default().fg(c_bg()).bg(c_error()).add_modifier(Modifier::BOLD), app, HitAction::OverlayButton("login_logout".into()));
    b.plain("  ", panel_style());
    b.click(" 关闭 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("login_close".into()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
    frame.render_widget(Paragraph::new(Line::styled(truncate_display("登录为离线 Mock 演示；真实酷狗账号仍通过 kugou_session.json 提供每日 VIP 会话。", w), Style::default().fg(c_dim()).bg(c_panel()))), Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1));
}

// ---------------------------------------------------------------------------
// Comment editor & share card (P2 social)
// ---------------------------------------------------------------------------

fn render_comment_editor(frame: &mut Frame, app: &mut App, area: Rect, st: CommentEditorState) {
    let title = app.songs.get(&st.song_id).map(|s| format!("发表评论 · {}", s.title)).unwrap_or_else(|| "发表评论".into());
    let inner = modal(frame, area, 68, 10, &title, &app.theme);
    if inner.height < 6 {
        return;
    }
    let w = inner.width as usize;
    let theme = app.theme;
    let author = app.auth.user.as_ref().map(|u| u.nickname.clone()).unwrap_or_else(|| "我".into());
    frame.render_widget(Paragraph::new(Line::styled(truncate_display(&format!("以「{author}」的身份发表 · 评论保存在本地社区数据并参与云同步"), w), Style::default().fg(c_muted()).bg(c_panel()))), Rect::new(inner.x, inner.y, inner.width, 1));
    let field_rect = Rect::new(inner.x, inner.y + 2, inner.width, 1);
    let hovered = app.pointer_in(field_rect);
    let style = if hovered {
        Style::default().fg(c_text()).bg(c_hover()).add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else {
        Style::default().fg(c_text()).bg(c_panel_hi()).add_modifier(Modifier::BOLD)
    };
    let shown = if st.text.is_empty() { "▏".to_string() } else { input_line_text(&st.text, st.cursor, true, false) };
    frame.render_widget(Paragraph::new(Line::styled(pad_right(&format!(" {shown}"), w), style)), field_rect);
    if let Some(err) = &st.error {
        frame.render_widget(Paragraph::new(Line::styled(truncate_display(&format!("⚠ {err}"), w), Style::default().fg(c_error()).bg(c_panel()).add_modifier(Modifier::BOLD))), Rect::new(inner.x, inner.y + 4, inner.width, 1));
    } else {
        frame.render_widget(Paragraph::new(Line::styled(truncate_display("输入评论内容 · Ctrl+U 清空 · Enter 发表 · Esc 取消", w), Style::default().fg(c_dim()).bg(c_panel()))), Rect::new(inner.x, inner.y + 4, inner.width, 1));
    }
    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 发表 (Enter) ", Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD), app, HitAction::OverlayButton("comment_submit".into()));
    b.plain("  ", panel_style());
    b.click(" 取消 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("comment_cancel".into()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
}

fn render_setting_choice(frame: &mut Frame, app: &mut App, area: Rect, st: SettingChoiceState) {
    let n = st.labels.len() as u16;
    let inner = modal(frame, area, 66, n + 7, &st.title, &app.theme);
    if inner.height < n + 4 {
        return;
    }
    let w = inner.width as usize;
    let theme = app.theme;
    for (i, part) in wrap_display(&st.hint, w).into_iter().take(2).enumerate() {
        frame.render_widget(
            Paragraph::new(Line::styled(part, Style::default().fg(c_muted()).bg(c_panel()))),
            Rect::new(inner.x, inner.y + i as u16, inner.width, 1),
        );
    }
    let list_y = inner.y + 3;
    for (i, label) in st.labels.iter().enumerate() {
        let selected = i == st.selected;
        let current = i == st.current;
        let y = list_y + i as u16;
        let marker = if selected { "▌ " } else { "  " };
        let tick = if current { "● " } else { "○ " };
        let text = format!("{marker}{tick}{label}");
        let style = if selected {
            Style::default().fg(c_text()).bg(theme.selection).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(c_text()).bg(c_panel())
        };
        let mut b = LineBuild::new(inner.x, y, inner.width);
        b.click_width(text, inner.width, style, app, HitAction::OverlayRow(i));
        frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, y, inner.width, 1));
    }
    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.plain("  ↑/↓ 或 J/K 选择 · Enter 应用", Style::default().fg(c_dim()).bg(c_panel()));
    let close_label = " 取消 (Esc) ";
    let close_w = sw(close_label) as u16;
    b.pad_to(inner.x + inner.width.saturating_sub(close_w), panel_style());
    b.click(close_label, Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("setting_choice_close".into()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
}

fn render_setting_input(frame: &mut Frame, app: &mut App, area: Rect, st: SettingInputState) {
    let inner = modal(frame, area, 72, 10, &st.title, &app.theme);
    if inner.height < 7 {
        return;
    }
    let w = inner.width as usize;
    let theme = app.theme;
    for (i, part) in wrap_display(&st.hint, w).into_iter().take(2).enumerate() {
        frame.render_widget(
            Paragraph::new(Line::styled(part, Style::default().fg(c_muted()).bg(c_panel()))),
            Rect::new(inner.x, inner.y + i as u16, inner.width, 1),
        );
    }
    let field_y = inner.y + 3;
    let field_rect = Rect::new(inner.x, field_y, inner.width, 1);
    let hovered = app.pointer_in(field_rect);
    let style = if hovered {
        Style::default().fg(c_text()).bg(c_hover()).add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else {
        Style::default().fg(c_text()).bg(c_panel_hi()).add_modifier(Modifier::BOLD)
    };
    let shown = if st.secret {
        let masked = "•".repeat(st.value.chars().count());
        input_line_text(&masked, st.cursor, true, true)
    } else if st.value.is_empty() {
        "▏".to_string()
    } else {
        input_line_text(&st.value, st.cursor, true, false)
    };
    frame.render_widget(Paragraph::new(Line::styled(pad_right(&format!(" {shown}"), w), style)), field_rect);
    frame.render_widget(
        Paragraph::new(Line::styled(
            truncate_display("输入配置值 · Ctrl+U 清空 · Enter 保存并应用 · Esc 取消", w),
            Style::default().fg(c_dim()).bg(c_panel()),
        )),
        Rect::new(inner.x, field_y + 2, inner.width, 1),
    );
    let btn_y = inner.y + inner.height - 2;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 保存并应用 (Enter) ", Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD), app, HitAction::OverlayButton("setting_input_submit".into()));
    b.plain("  ", panel_style());
    b.click(" 取消 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("setting_input_cancel".into()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
}

fn render_share(frame: &mut Frame, app: &mut App, area: Rect, st: ShareState) {
    let inner = modal(frame, area, 68, 15, "分享歌曲", &app.theme);
    if inner.height < 8 {
        return;
    }
    let w = inner.width as usize;
    let theme = app.theme;
    let mut lines: Vec<Line<'static>> = Vec::new();
    for raw in st.text.lines() {
        for part in wrap_centered_public(raw, w) {
            lines.push(Line::styled(part, Style::default().fg(c_text()).bg(c_panel())));
        }
    }
    frame.render_widget(Paragraph::new(lines).style(panel_style()), Rect::new(inner.x, inner.y + 1, inner.width, inner.height.saturating_sub(5)));
    frame.render_widget(Paragraph::new(Line::styled(truncate_display("Enter 通过 OSC52 复制到终端剪贴板（需要终端支持）；也可手动选中上方文案复制", w), Style::default().fg(c_dim()).bg(c_panel()))), Rect::new(inner.x, inner.y + inner.height - 4, inner.width, 1));
    let btn_y = inner.y + inner.height - 3;
    let mut b = LineBuild::new(inner.x, btn_y, inner.width);
    b.click(" 复制到剪贴板 (Enter) ", Style::default().fg(theme.accent_fg).bg(theme.accent).add_modifier(Modifier::BOLD), app, HitAction::OverlayButton("share_copy".into()));
    b.plain("  ", panel_style());
    b.click(" 关闭 (Esc) ", Style::default().fg(c_text()).bg(c_panel_hi()), app, HitAction::OverlayButton("share_close".into()));
    frame.render_widget(Paragraph::new(b.line()).style(panel_style()), Rect::new(inner.x, btn_y, inner.width, 1));
}

/// Simple word wrapper shared with the share card.
fn wrap_centered_public(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let add = if cur.is_empty() { sw(word) } else { sw(word) + 1 };
        if !cur.is_empty() && sw(&cur) + add > width {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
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
    clear_overlay_rect(frame, area, rect);
    let t = crate::theme::active_theme();
    let (bg, fg) = if toast.error {
        (t.error_container, t.text)
    } else {
        (t.selection, t.text)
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
