//! Dynamic bottom key-hint bar.
//!
//! The chips reflect the active overlay, focused pane, page, playback state and
//! navigation mode. The right-hand badge shows the current navigation scheme
//! and can be clicked (or F2 pressed) to switch between `hjkl` and arrow
//! navigation.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::*;
use crate::config::NavMode;
use crate::domain::PlayerState;
use crate::ui::*;

pub fn render_hint_bar(frame: &mut Frame, app: &mut App, area: Rect, _content_area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let theme = app.theme;
    let bg = c_panel_hi();
    frame.render_widget(Paragraph::new("").style(Style::default().bg(bg)), area);

    let chips = hint_chips(app);
    let badge = match app.nav_mode() {
        NavMode::Hjkl => " F2 导航:hjkl ",
        NavMode::Arrows => " F2 导航:方向键 ",
    };
    let badge_w = sw(badge) as u16;
    let selection_hints = app.selection.active && app.overlay.is_none() && app.route_supports_selection();
    // In multi-select edit mode the hint bar prioritises the edit keys; the
    // mode badge yields the space so every action stays visible at 80 columns.
    let show_badge = !selection_hints && area.width >= 60 && badge_w + 10 < area.width;
    let left_w = if show_badge { area.width - badge_w } else { area.width };
    let left_rect = Rect::new(area.x, area.y, left_w, 1);
    let budget = left_w as usize;

    let key_style = Style::default().fg(theme.accent).bg(bg).add_modifier(Modifier::BOLD);
    let desc_style = Style::default().fg(c_text()).bg(bg);
    let sep_style = Style::default().fg(c_border()).bg(bg);
    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.push(Span::styled(" ", Style::default().bg(bg)));
    let mut x = 1usize;
    let mut first = true;
    for (key, desc) in &chips {
        let key_part = format!(" {key} ");
        let desc_part = format!(" {desc} ");
        let chip_w = sw(&key_part) + sw(&desc_part);
        let sep_w = if first { 0 } else { 3 };
        if x + sep_w + chip_w > budget {
            if x + 2 <= budget {
                spans.push(Span::styled(" …", Style::default().fg(c_dim()).bg(bg)));
            }
            break;
        }
        if !first {
            spans.push(Span::styled(" · ", sep_style));
            x += 3;
        }
        spans.push(Span::styled(key_part, key_style));
        spans.push(Span::styled(desc_part, desc_style));
        x += chip_w;
        first = false;
    }
    let used = x.min(budget);
    if used > 0 && used < budget {
        // Paragraph background fills the remainder; no need for explicit padding.
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)), left_rect);

    if show_badge {
        let bx = area.x + area.width - badge_w;
        let mut b = LineBuild::new(bx, area.y, badge_w);
        let style = Style::default().fg(theme.accent).bg(bg).add_modifier(Modifier::BOLD);
        if app.overlay.is_none() {
            b.click(badge, style, app, HitAction::NavModeToggle);
        } else {
            b.plain(badge, Style::default().fg(c_dim()).bg(bg));
        }
        frame.render_widget(Paragraph::new(b.line()).style(Style::default().bg(bg)), Rect::new(bx, area.y, badge_w, 1));
    }
}

fn vkey(app: &App) -> &'static str {
    match app.nav_mode() {
        NavMode::Hjkl => "J/K",
        NavMode::Arrows => "↑/↓",
    }
}

fn hkey(app: &App) -> &'static str {
    match app.nav_mode() {
        NavMode::Hjkl => "H/L",
        NavMode::Arrows => "←/→",
    }
}

fn np_lyric_keys(app: &App) -> &'static str {
    vkey(app)
}

fn np_seek_keys(_app: &App) -> &'static str {
    // In NowPlaying, h/l are previous/next track (in both nav modes); seek
    // remains on the arrow keys and the fallback ,/. keys.
    "←/→"
}

fn np_volume_keys(app: &App) -> &'static str {
    match app.nav_mode() {
        NavMode::Hjkl => "↑/↓",
        NavMode::Arrows => "J/K",
    }
}

fn chip(k: impl Into<String>, d: impl Into<String>) -> (String, String) {
    (k.into(), d.into())
}

fn overlay_chips(app: &App) -> Vec<(String, String)> {
    let Some(overlay) = &app.overlay else { return vec![] };
    let v = vkey(app);
    match overlay {
        Overlay::Help { .. } => vec![chip(v, "滚动"), chip("Esc / ?", "关闭")],
        Overlay::Confirm { focus_yes, .. } => vec![
            chip("Enter / Y", "确定"),
            chip("Esc / N", "取消"),
            chip(if *focus_yes { "Tab / ←→" } else { "Tab / ←→" }, "换按钮"),
        ],
        Overlay::Queue(state) => {
            if state.button_focus {
                vec![
                    chip("←/→ 或 H/L", "选按钮"),
                    chip("Enter", "触发"),
                    chip("Tab", "回到列表"),
                    chip("Esc", "关闭"),
                ]
            } else {
                vec![
                    chip(v, "选择"),
                    chip("Shift+J/K", "上移/下移"),
                    chip("X / Del", "移除"),
                    chip("C", "清空"),
                    chip("Enter", "播放"),
                    chip("Tab", "按钮"),
                    chip("Esc", "关闭"),
                ]
            }
        }
        Overlay::AddToPlaylist(state) => match state.focus {
            AddFocus::Search => vec![
                chip("输入", "过滤歌单"),
                chip("Enter", "到列表"),
                chip("Tab", "切焦点"),
                chip("Esc", "关闭"),
            ],
            AddFocus::List => vec![
                chip(v, "选择"),
                chip("Space / Enter", "勾选"),
                chip("Tab", "切焦点"),
                chip("Esc", "关闭"),
            ],
            AddFocus::New => vec![
                chip("Enter", "新建歌单并加入"),
                chip("Tab", "切焦点"),
                chip("Esc", "关闭"),
            ],
            AddFocus::Confirm => vec![
                chip("Enter", "确认加入"),
                chip("Tab", "切焦点"),
                chip("Esc", "关闭"),
            ],
        },
        Overlay::PlaylistEditor(_) => vec![
            chip("输入", "编辑字段"),
            chip("Tab / ↑/↓", "换字段"),
            chip("Ctrl+U", "清空字段"),
            chip("Enter", "保存"),
            chip("Esc", "取消"),
        ],
        Overlay::CommentEditor(_) => vec![
            chip("输入", "评论内容"),
            chip("Ctrl+U", "清空"),
            chip("Enter", "发表评论"),
            chip("Esc", "取消"),
        ],
        Overlay::Share(_) => vec![chip("Enter", "复制文案（OSC52）"), chip("Esc", "关闭")],
        Overlay::SettingChoice(_) => vec![
            chip(v, "选择"),
            chip("Enter / 点击", "应用选项"),
            chip("Esc", "取消"),
        ],
        Overlay::SettingInput(_) => vec![
            chip("输入", "编辑配置值"),
            chip("Ctrl+U", "清空"),
            chip("Enter", "保存应用"),
            chip("Esc", "取消"),
        ],
        Overlay::Login(st) => match st.stage {
            LoginStage::Menu => vec![
                chip(v, "选择登录方式"),
                chip("Enter", "进入 / 查看资料"),
                chip("Esc", "关闭"),
            ],
            LoginStage::Qr => {
                if app.auth_backend.id() == "kugou" {
                    vec![chip("Enter", "检查"), chip("自动", "每2秒"), chip("R", "刷新"), chip("Esc", "关闭")]
                } else {
                    vec![chip("Enter", "模拟扫码并确认"), chip("R", "刷新二维码"), chip("Esc", "关闭")]
                }
            }
            LoginStage::Sms => vec![
                chip("Tab / ↑/↓", "切换字段/按钮"),
                chip("输入", "手机号 / 验证码"),
                chip("Ctrl+U", "清空字段"),
                chip("Enter", "下一项 / 发送 / 登录"),
                chip("Esc", "关闭"),
            ],
            LoginStage::Email => vec![
                chip("Tab / ↑/↓", "切换字段/按钮"),
                chip("输入", "邮箱 / 密码"),
                chip("Ctrl+U", "清空字段"),
                chip("Enter", "下一项 / 登录"),
                chip("Esc", "关闭"),
            ],
            LoginStage::Profile => vec![chip("Enter", "退出登录"), chip("Esc", "关闭")],
        },
    }
}

pub fn hint_chips(app: &App) -> Vec<(String, String)> {
    if app.overlay.is_some() {
        return overlay_chips(app);
    }
    let v = vkey(app);
    let h = hkey(app);
    match app.focus {
        FocusPane::Sidebar => {
            return vec![
                chip(v, "选择并切换"),
                chip("Enter / →", "进入内容"),
                chip("E/X/P", "编辑/删除/置顶"),
                chip("F6", "焦点"),
                chip("F2", "导航模式"),
            ];
        }
        FocusPane::PlayerBar => {
            return vec![
                chip("Enter", "展开正在播放"),
                chip("←/→", "进度 ±5s"),
                chip("↑/↓", "音量"),
                chip("M", "静音"),
                chip("F6", "焦点"),
            ];
        }
        FocusPane::Content => {}
    }

    if app.selection.active && app.route_supports_selection() {
        return vec![
            chip("点击/Enter", "勾选"),
            chip("Ctrl+A", "全选"),
            chip("X/D/M", "移除/下载/加歌单"),
            chip("Esc", "退出"),
        ];
    }

    match &app.route {
        Route::NowPlaying => {
            if matches!(app.player.state, PlayerState::Error { .. }) {
                return vec![
                    chip("Space", "重试当前"),
                    chip("h / l", "上一首/下一首"),
                    chip("Q", "队列"),
                    chip("A", "歌单"),
                    chip("Tab / Esc", "收起"),
                ];
            }
            let lyric = np_lyric_keys(app);
            let seek = np_seek_keys(app);
            let vol = np_volume_keys(app);
            vec![
                chip(lyric, "滚动歌词"),
                chip("h / l", "上一首/下一首"),
                chip(seek, "进度 ±5s"),
                chip("Space", "播放/暂停"),
                chip(vol, "音量"),
                chip("F", "红心"),
                chip("A", "歌单"),
                chip("T/Y", "译文"),
                chip("V", if app.cfg.visualizer.enabled { "可视化 开" } else { "可视化" }),
                chip("Q", "队列"),
                chip("R", "跟随歌词"),
                chip(format!("Shift+{seek}"), "±30s"),
                chip("Tab / Esc", "收起"),
            ]
        }
        Route::Search => {
            if app.search.editing {
                vec![
                    chip("输入", "关键词"),
                    chip("Enter", "搜索并记入历史"),
                    chip("Esc", "退出输入"),
                    chip("Ctrl+U", "清空"),
                    chip("Tab", "正在播放"),
                ]
            } else {
                vec![
                    chip(v, "选择"),
                    chip(h, "切分类"),
                    chip("Enter", "播放/打开"),
                    chip("/", "重新输入"),
                    chip("Esc", "返回"),
                ]
            }
        }
        Route::Queue => vec![
            chip(v, "选择"),
            chip("Shift+J/K", "上移/下移"),
            chip("X / Del", "移除"),
            chip("C", "清空"),
            chip("Enter", "播放"),
            chip(h, "切页签"),
        ],
        Route::Settings => vec![
            chip(v, "选择"),
            chip("Enter", "切换/执行"),
            chip(h, "切页签"),
            chip("F2", "导航模式"),
            chip("Esc", "返回"),
        ],
        Route::Account => vec![
            chip(v, "选择"),
            chip("Enter", "执行/切换"),
            chip(h, "切页签"),
            chip("Esc", "返回"),
        ],
        Route::Favorites => vec![
            chip(v, "选择"),
            chip("Enter", "播放"),
            chip("Ctrl", "点击/Enter 多选"),
            chip("X / Del", "取消收藏"),
            chip("A", "加入歌单"),
            chip(h, "切页签"),
        ],
        Route::Playlist(id) => {
            if app.library.find_playlist(id).is_some() {
                vec![
                    chip(v, "选择"),
                    chip("Enter", "播放"),
                    chip("Ctrl", "点击/Enter 多选"),
                    chip("E / X / P", "编辑/删除/置顶"),
                    chip("Del", "移出歌单"),
                    chip("A", "加入歌单"),
                    chip(h, "切页签"),
                ]
            } else {
                vec![
                    chip(v, "选择"),
                    chip("Enter", "播放"),
                    chip("Ctrl", "点击/Enter 多选"),
                    chip(h, "切页签"),
                    chip("Esc", "返回"),
                ]
            }
        }
        Route::Downloads => vec![
            chip(v, "选择"),
            chip("Enter", "执行"),
            chip("R", "继续全部"),
            chip("P", "暂停全部"),
            chip("C", "单项暂停/继续"),
            chip("X / Del", "删除"),
            chip("Esc", "返回"),
        ],
        Route::Community => vec![
            chip(v, "选择"),
            chip("Enter", "评论/分享/关注/点赞"),
            chip("N", "写评论"),
            chip("S", "分享"),
            chip("X / Del", "删除自己的评论"),
            chip(h, "切页签"),
        ],
        Route::Browse => vec![
            chip(v, "选择"),
            chip("Enter", "切换标签/排序/播放"),
            chip(h, "切页签"),
            chip("Esc", "返回"),
        ],
        _ => vec![
            chip(v, "选择"),
            chip("Enter", "播放/打开"),
            chip(h, "切页签"),
            chip("/", "搜索"),
            chip("Space", "播放/暂停"),
            chip("A", "加入歌单"),
            chip("Z", "加入队列"),
            chip("?", "帮助"),
        ],
    }
}
