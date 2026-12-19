# kgm — 酷狗音乐概念版 TUI 客户端

终端里的音乐播放器：**键盘优先、鼠标可选、逐句歌词、底部全局播放条**，内置一套完全离线、可真实出声的 Mock 曲库，并复刻了 [e-cells/E-cells-Music](https://github.com/e-cells/E-cells-Music) 的**每日 VIP 自动领取**流程（Mock 演示 + 酷狗真实协议实现）。在线模式支持真实酷狗 App 扫码登录（终端真二维码）、在线搜索歌曲、解析播放地址、KRC 逐字歌词与在线封面，并把**喜欢的音乐和自建歌单同步到酷狗云端**。封面自动检测：Kitty 终端显示 Kitty 像素图（在线 JPEG 封面自动转 PNG 后发送），其他终端显示 Unicode 半块真实图像。歌词自动平滑滚动，右下角有译文显示按钮（`T`/`Y`）。支持**桌面托盘图标**（设置默认关闭；开启后关闭主窗口继续后台播放，左键打开首页，右键菜单：继续/暂停、下一首、上一首、设置、退出）与 **MPRIS 2 D-Bus 媒体控制**（设置默认开启，`org.mpris.MediaPlayer2.kgm`，可用 playerctl / 桌面媒体键控制）。**所有配置都可在 TUI 的「设置」页（按 `8`）分类修改并自动保存**（调试/技术项集中在「调试（Debug）」独立分区），无需启动参数或手动编辑配置文件。

> 本项目为学习交流用途；Mock 曲库（12 首合成音频、封面、歌词）全部由脚本从零生成，无第三方版权素材。真实酷狗接口仅调用账号自身可领取的每日 VIP 福利，不绕过付费 / VIP 限制。

---

## 1. 快速开始

环境要求：Linux、Rust（`cargo` / `rustc`，edition 2021）、可选 `mpv`（真实出声）、可选 `ffmpeg`（mpv 后端的真实频谱分析；缺少时可视化自动降级关闭）。

```bash
cd /home/evan/Project/kugou-tui

# 1) 默认启动：自动选择 mpv（找不到则无声 Mock 后端回退）
cargo run --release
# 或直接运行已构建的二进制
./target/release/kgm

# 2) 所有配置都在 TUI 内：按 8 打开「设置」，分类修改后自动保存：
#    外观与封面 / 导航与交互 / 播放与音质 / 歌词与可视化 /
#    曲库与在线账号 / 云同步 / 每日 VIP / 调试（Debug） / 帮助与退出
#    · 默认曲库为「酷狗在线」（v2 旧配置的 mock 会自动迁移为 kugou；可在设置页切回 Mock）
#    · 枚举型选项（封面协议/导航模式/播放模式/音质/倍速/可视化样式帧率/曲库模式/音频后端/播放页分栏/...）
#      按 Enter 打开选项弹窗选择，不再循环点击；开关型选项（双语歌词/翻译/悬停/可视化开关/...）仍直接切换
#    · 音频后端、mpv/ffmpeg 路径、会话文件、自定义同步端点：设置 → 调试（Debug），自动重启
#    · 播放页分栏比例（自适应/封面优先/歌词优先/固定宽度）在外观与封面中设置
#    · 按 0 显示酷狗登录二维码，扫码后即可搜索播放并同步云端歌单与「我喜欢」

# 3) 无声演示：设置页 → 调试（Debug）→ 音频后端切到「Mock（模拟）」（或临时用旧参数 --audio mock）
# 4) 无音频设备时：设置页 → 调试（Debug）→ mpv 音频输出填 null（或临时 KGM_MPV_AO=null）
# 5) 启动参数仍兼容（--provider / --audio），但不再是必需：用设置页切换即可

# 4) 使用示例配置 / 自定义数据目录 / 打印生效配置
cargo run --release -- --config ./config.example.toml --data-dir /tmp/kgm-data
cargo run --release -- --print-config

# 6) 自动化测试（171 个测试通过；mpv smoke 与真实酷狗联网测试默认 ignored）
cargo test
KGM_MPV_AO=null cargo test --test mpv_smoke -- --ignored --nocapture   # 可选：真实 mpv 冒烟

# 7) 调试：把任意界面渲染到 TestBackend 并打印（home / search / nowplaying / add / help / queue / editor）
DUMP_SCREEN=nowplaying DUMP_PROTO=tile cargo run --example dump_screens -- 80 24
DUMP_SCREEN=nowplaying DUMP_SONG=s02 DUMP_SEEK_MS=1400 cargo run --example dump_screens -- 80 24  # 逐字高亮
DUMP_SCREEN=nowplaying DUMP_VIZ=1 DUMP_VIZ_STYLE=braille cargo run --example dump_screens -- 140 30
DUMP_SCREEN=home DUMP_NAV=arrows cargo run --example dump_screens -- 80 24                      # 方向键导航模式
```

首次运行会在 `$XDG_CONFIG_HOME/kugou-tui/config.toml` 写入默认配置。数据在 `$XDG_DATA_HOME/kugou-tui/`（`data.db`、`logs/kgm.log`、`kugou_session.json`），缓存在 `$XDG_CACHE_HOME/kugou-tui/`（Mock 音频物化目录、封面缓存）。离线下载默认保存到用户音乐文件夹下的 `kugou-tui` 目录（如 `~/音乐/kugou-tui` 或 `~/Music/kugou-tui`），可在设置页「下载与存储 → 下载目录」自定义或填 `~` 路径；默认下载完成后使用 Lofty 把标题/歌手/专辑、LRC 歌词与专辑封面写入音频标签（MP3 / FLAC / OGG / MP4 等，可在「下载与存储」分别关闭内嵌歌词与内嵌封面）。
### Arch Linux 打包（makepkg）

本项目使用 `packaging/arch/PKGBUILD` 通过 `makepkg` 输出 Arch 软件包（后续发布/更新也统一走这个流程；`PKGBUILD` 会构建当前仓库 checkout，并运行测试 `check()`）：

```bash
cd /home/evan/Project/kugou-tui/packaging/arch
makepkg -f          # 生成 kgm-<版本>-<pkgrel>-x86_64.pkg.tar.zst
# 可选：直接安装到本机
sudo pacman -U ./kgm-0.1.0-17-x86_64.pkg.tar.zst
# 或者构建 + 安装依赖 + 安装：makepkg -sfi
# 跳过测试快速打包：makepkg -f --nocheck
```

- 安装内容：`/usr/bin/kgm`、`/usr/bin/kgm-launch`、桌面入口 `/usr/share/applications/kgm.desktop`、MIT 许可证、README、示例配置与会话样例（`/usr/share/doc/kgm/`）
- 桌面入口通过 `kgm-launch` 启动 `kitty --class kgm`，并覆盖 `window_padding_width=0` / `single_window_padding_width=0` / `window_margin_width=0` / `window_border_width=0` / `draw_window_borders_for_single_window=no` / `hide_window_decorations=yes` / `tab_bar_style=hidden`，在无四周背景边框的 Kitty 窗口中启动 kgm（保留用户字体与配色）；同时为每个实例开启独立的 `--listen-on=unix:@kgm-<pid>` 与 `allow_remote_control=socket`，供托盘图标启用时隐藏/恢复主窗口；并保留 `confirm_os_window_close=1`，通过窗口管理器快捷键（如 Mod+Q）或关闭窗口时会先弹出 kitty 关闭确认，避免误触直接关闭
- 依赖：`glibc`、`gcc-libs`；构建依赖：`cargo`、`rust`、`gcc`；可选依赖：`mpv`（播放）、`ffmpeg`（mpv 频谱）、`kitty`（无边框桌面启动）
- 发布新版本时同步修改 `Cargo.toml` 与 `packaging/arch/PKGBUILD` 的 `pkgver`（以及需要时的 `pkgrel`），然后重新 `makepkg -f`
- `.SRCINFO` 已生成：`makepkg --printsrcinfo > .SRCINFO`


### 首分钟体验路线

1. 启动后按 `/` 进入搜索（自动聚焦输入框），输入 `夜航` —— **输入框内 Space、P、N、Q 等输入字符，不会触发全局播放键**。
2. `Enter` 提交搜索并记入历史（输入时会 200ms 防抖自动搜索）；再次 `Enter` 播放选中的《夜航船》。
3. `Tab` 展开正在播放：封面（Kitty 终端自动使用 Kitty 像素图，其他终端使用 Unicode 半块真实图像；设置页可切换协议）、逐句歌词、底部控制区。
4. `V` 开可视化（Mock 后端）、`T` 或 `Y` 或点击右下角「译文」按钮切换歌词翻译、`←/→` 5 秒、`Shift+←/→` 30 秒、`J/K` 手动滚歌词（暂停跟随，`R` 恢复）、鼠标点歌词跳转；自动跟随时歌词会逐行平滑滚动。
5. `A` 加入歌单（弹层里 Space 勾选、Tab 到「确认加入」、Enter；也可以新建歌单并同时加入），`F` 红心，`Q` 队列抽屉。
6. `9` 打开账号页 → `Enter`「登录演示账号（Mock）」→ 自动走一遍 e-cells 每日 VIP 领取流程（查记录 → 领取 → 等待 1s → 升级概念版 VIP），状态持久化 + 当日去重。
7. 在线模式（默认）：启动后即为「酷狗在线」（可在设置页切回 Mock）；按 `/` 搜索任意在线歌曲 → `Enter` 播放；按 `0` 直接显示酷狗登录二维码（已登录时打开个人资料；也可 `9` 进账号页选「登录」或「扫码登录」）→ 终端显示真二维码（半块字符渲染，80×24 也可完整显示）→ 打开酷狗 App「扫一扫」并确认 → 每 2 秒自动检查，成功自动关闭弹层并保存会话；过期按 `R` 刷新。

---

## 2. 功能清单

### P0（全部实现并经测试）

- 播放 / 暂停、上一首 / 下一首（正在播放页快捷键为 `h` / `l`，替换 `p` / `n`）、进度显示与跳转、音量 ±5%、静音（保留原音量）
- 播放模式：顺序、单曲循环、列表循环、随机（预生成洗牌序列，上一首一致）
- 播放队列：播放整列（替换队列）、`z` 加入队尾、`Shift+Z` 下一首播放、鼠标右键歌曲行加入队尾；队列抽屉 / 队列页支持删除、上移 / 下移、清空（带确认）
- 歌词：LRC 解析（多时间戳、`[offset:]`、逐字 `<mm:ss.xx>`、独立译文 LRC 合并）、逐句推进、当前句高亮加粗反色、自动滚动、手动滚动暂停跟随 +「恢复跟随」横幅 / 点击 / `R`、点击歌词跳转、双语开关持久化、暂无歌词 / 纯音乐 / 解析失败状态、长句换行 + 滚动条
- 搜索：歌曲 / 歌手 / 专辑 / 歌单 / 歌词（含译文）关键词，分类标签（点击或 `[` `]`），历史（去重、倒序、持久化）+ 热门搜索，加载 / 无结果 / 失败重试态，防抖 + 过期响应丢弃
- 歌单与收藏：新建 / 编辑（名称、简介、标签、封面表情）/ 删除 / 置顶（乐观更新，失败回滚并提示）；红心收藏、我喜欢的音乐、最近播放（自动记录、持久化）。**歌单与「我喜欢的音乐」多选编辑模式**：`Ctrl+点击` / `Ctrl+Enter` / `Ctrl+↑↓` / `Ctrl+J/K` 进入选择模式并勾选；进入后直接鼠标点击行任意位置（含 `[ ]` / `[x]` 勾选框）或按 `Enter` 勾选/取消，无需一直按住 Ctrl（选中行显示 `[x]`，顶部与底部提示栏实时显示按键），`Ctrl+A` 全选，`X` / `Delete` 移除选中歌曲（先确认；我喜欢的音乐同步取消收藏与云端），`D` 批量下载选中歌曲，`M` 批量加入已有歌单或新建歌单，`Esc` 退出选择模式
- 主界面：顶部栏（前进后退、面包屑、搜索框、在线/登录/队列/音频后端）、可折叠侧边栏（宽屏完整导航 / 窄屏图标轨，封面焦点高亮；左下角显示当前播放歌曲封面，优先预览鼠标悬停或键盘光标所在歌曲的封面，预览不会改变主题配色）、主内容区、全局 4 行底部播放条；无歌曲显示「未在播放」并禁用传输按钮；加载 / 缓冲 / 失败提示。点击底部播放条最上方信息行（缩略图 / 歌名 / 歌手 / 右侧状态徽标任意位置）都可打开正在播放界面。当前正在播放的歌曲在最近播放 / 歌单 / 收藏等所有列表中整行浅高亮
- 页面：首页/发现（仅每日推荐 + 最近播放）、搜索、最近播放、我的收藏、下载管理、播放队列、设置、账号与每日 VIP、歌单详情、专辑页、歌手页、正在播放
- 正在播放：严格「左侧信息与控制 + 右侧居中歌词 + 底部通栏进度条」布局（无独立顶栏、无光影效果）；方形封面框内支持 Kitty / 半块 / ASCII 真实封面，其余情况为纯文本占位；进度条点击 / 拖动；`V` 可视化开关（平色小条嵌在左栏底部）；`Tab` / `Esc` 返回
- 持久化：配置（TOML，版本迁移）、播放进度/队列/音量/静音/模式/倍速/音质（SQLite）、收藏、歌单、最近播放、搜索历史、VIP 领取状态
- 异常：加载中、空状态、无歌词、无搜索结果、未登录、无版权/不可播（立即跳过并提示，不重试）、网络断开（Provider 错误提示 + 重试）、音频失败自动重试一次后提示并跳下一首、封面默认半块渲染不依赖终端探测、歌词解析失败
- 键盘 + 鼠标：所有列表 / 按钮 / 弹层 / 进度条 / 歌词行都有命中区域
- 每日 VIP 自动领取（复刻 e-cells，见第 6 节）

### P1（接口预留 + 已实现部分）

| 能力 | 状态 |
|---|---|
| 音质切换 标准/高品/无损 | `Quality` + `resolve_stream(quality)`；设置页切换后立即在当前位置重新解析并加载当前歌曲（不重复记最近播放，暂停状态保持） |
| 倍速播放 | 设置页 0.75x–2.0x；Mock / mpv 后端均实现 `set_speed` |
| 断点续播 | 已实现：启动恢复队列 + 当前曲 + 进度（暂停在断点，`resume_on_start` 可关） |
| 音频缓存 / 预加载 | Mock 音频首次播放物化到 `$XDG_CACHE_HOME/kugou-tui/mock_audio/` 并复用；播放时后台预加载下一首音源；离线下载文件优先播放；封面同时使用内存缓存与磁盘缓存（`$XDG_CACHE_HOME/kugou-tui/covers/`，按封面引用哈希保存 PNG，重启后优先读缓存），歌词仅内存缓存 |
| 离线下载管理 | 已实现：真实下载 worker（本地复制 + HTTP Range 断点续传）、暂停/继续/取消/重试/删除、SQLite 持久化与重启恢复、离线优先播放、下载页交互与鼠标入口；下载页提供一键「继续全部（R）」/「暂停全部（P）」按钮与快捷键；最多同时运行 3 个下载 worker，其余任务排队，进度落盘限频且消息循环分批处理，全选大量歌曲下载不再卡住 |
| 双语歌词 / 歌词偏移 / 逐字高亮 | 已全部实现：逐字与 KRC 时间戳自动逐词着色（已唱=强调色、当前词=反色下划线、未唱=正文色）；KRC base64+XOR+zlib 解码与解析（`lyrics::decode_and_parse_krc`），并合并 `[language:…]` 翻译/音译变体（时间戳优先、无时间戳按行序，URL-safe base64 兼容）；自动跟随逐行平滑滚动（约 400ms ease-out，动画期间 60fps 重绘）；`T`/`Y` 快捷键与播放页右下角可点击「译文：显示/隐藏」按钮 |
| 音频可视化 | 已实现：Mock 合成频谱；mpv 真实频谱（独立 FFmpeg PCM tap + `rustfft` FFT）；字符柱状 / Braille 点阵（2×4 点/格）/ 彩色色块；`visualizer.fps` 由音频线程统一限帧；无 ffmpeg 时自动降级关闭并提示 |
| 首页每日推荐 / 最近播放 / 专辑 / 歌手页 | 首页（发现）只显示「每日推荐」与「最近播放」两个区块：在线模式每日推荐调用**酷狗概念版（Lite）在线接口** `POST http://everydayrec.service.kugou.com/everyday_song_recommend`（`platform=android`、Lite `appid=3116`/`clientver=11520` 签名，登录后个性化，匿名也可用；返回 30 首）；Mock 离线模式使用 Provider 内置的确定性轮换兜底。当日结果缓存到 SQLite `meta.daily_recs`（按日期与 provider 失效），启动先用缓存再后台刷新，Home 按 `r` 可手动刷新。最近播放展示最近 8 条；专辑页、歌手页保留。排行榜与分类浏览不再作为顶部 tab / 侧边栏入口 / 数字快捷键，`B` 快捷键也已移除 |
| 加入歌单弹层 | 已实现（搜索、复选、新建并加入、确认、乐观更新） |
| 账户：手机/邮箱/扫码登录入口、资料、多端同步、VIP 领取 | 默认 Mock 模式：离线 MockAuth 完整实现扫码（伪二维码 + Enter 确认）/短信（123456）/邮箱+密码、个人资料与退出、登录成功自动领 VIP、`AuthState` 持久化。`--provider kugou` 在线模式：真实酷狗 Web 二维码登录（`/v2/qrcode` + `/v2/get_userinfo_qrcode`），终端显示真二维码，2 秒轮询等待扫码/已扫码/成功/过期，成功后原子保存 `kugou_session.json`（0600）并自动领取每日 VIP；真实短信/邮箱登录暂未启用。**云同步（在线模式）**：与酷狗账号云端「我喜欢」和自建歌单双向同步，收藏/歌单增删实时回写云端；Mock 模式保留本地共享目录/HTTP 端点同步 |
| 后台播放 / 桌面集成 | **MPRIS 2**（`org.mpris.MediaPlayer2.kgm`，设置默认开启，可关闭）：`org.mpris.MediaPlayer2` + `Player` 接口，支持播放/暂停/切歌/停止/Seek/SetPosition/音量/循环/随机/倍速，暴露 PlaybackStatus、Metadata（曲名/歌手/专辑/封面 `mpris:artUrl` 指向磁盘缓存的 PNG / 时长）、Position 等属性并发出 PropertiesChanged；**托盘图标**（设置默认关闭）：StatusNotifierItem + dbusmenu，关闭主窗口后继续播放（桌面入口的 kitty 实例通过私有 remote socket 隐藏/恢复窗口），左键打开首页，右键菜单：继续/暂停、下一首、上一首、设置、退出 |
| 主题与动态取色 | **整体界面 Material Design 3 动态取色**：由封面主色生成 CIELAB 色调板（primary / secondary / tertiary / neutral / neutral-variant / error），推导整屏背景、面板、高级面板、边框、悬停/选中、正文/次要/弱化文字、语义色与强调色，不只是重点色；同时保持 WCAG AA 文本对比度（设置页「主题模式」弹窗切换并持久化，换封面自动换色）。**强调色更鲜艳**（高 chroma + 更深的 tone，仍满足 WCAG AA）；**黑白 / 低饱和封面保持中性单色 MD3 方案**（不再回退成蓝色种子），表面仅保留轻微种子色染色，避免整体偏蓝；切换歌曲重新取色时只做增量重绘，不再整屏清屏，因此不会闪屏；调色板算法版本升级会自动失效旧缓存。每次动态取色按封面缓存到 SQLite（`meta.theme_cache`），并保存最后一次调色板（`meta.theme_last`），下次启动立即恢复，不会先闪默认 midnight 主题。另内置两套系统主题：`terminal16` 仅使用终端 16 色 ANSI 调色盘、`terminal256` 仅使用 256 色 xterm 调色盘，让界面配色跟随终端配色方案 |

### P1 / P2 / P3 扩展能力（本轮新增）

> 说明：在线模式（`--provider kugou`）已接入真实酷狗扫码登录、在线搜索/播放地址/歌词/封面、酷狗云端歌单与「我喜欢」双向同步（见第 6 节）；真实短信/邮箱登录、在线专辑/歌手/榜单仍未接入；MPRIS 2 与托盘图标已接入（见下）；其余功能均为可直接使用、可自动测试的本地实现，离线即可完整体验。

- **离线下载与缓存（P1）**：`src/download.rs` 实现真实下载 worker —— Mock/已缓存音源按 16KB 分块复制，HTTP(S) 远程流使用 `Range` 断点续传，进度事件约 20/s 回传，支持暂停/取消（保留 `.part`）、恢复/重试、删除任务与文件；任务持久化在 SQLite `downloads` 表，重启时未完成任务自动标记为「已暂停」可恢复；`Shift+D`（或主界面/播放条目标 + `D`）下载选中/当前歌曲（当前音质），下载页顶部动作行「下载当前目标歌曲」提供鼠标路径；默认下载到用户音乐文件夹下的 `kugou-tui` 目录，可在设置页「下载与存储」中自定义下载目录（留空恢复默认，支持 `~` 展开，保存后新下载立即生效）；**离线优先**：已完成下载的歌曲直接从下载文件加载，不经过 Provider；播放时后台预加载下一首音源的缓存/URL；下载页 `Enter` 播放/恢复/重试、`C` 暂停/继续、`X`/`Delete` 删除。`tests/ui_snapshots.rs` 覆盖完整下载→离线播放（删除 Provider 缓存后仍可播放）→删除，以及暂停/恢复/取消；`src/download.rs` 单测覆盖本地复制、进度单调、断点续传、取消与失败。
- **账号与登录（P1）**：新增 `src/auth.rs`：`AuthBackend` trait + `MockAuth` 完整离线实现 —— 扫码（终端伪二维码 + `Enter` 模拟已扫码确认，`R` 刷新，酷狗/微信入口）、手机号验证码（`Tab` 到「发送验证码」，演示验证码 `123456`，校验手机号）、邮箱 + 密码（合法邮箱 + ≥4 位密码，昵称取前缀）；`AuthState`/会话持久化到 SQLite `meta`（`auth_state`），登录成功后触发每日 VIP 自动领取，个人资料弹层显示昵称/账号 ID/登录方式/会员与每日 VIP 状态，可退出登录；账号页提供直达扫码/短信/邮箱入口与「一键演示登录」。`MockAuth` 单测覆盖三种登录流与确定性身份；`tests/ui_snapshots.rs` 覆盖二维码、个人资料/退出、短信、邮箱、错误提示与登录态持久化。
- **社区 / 评论模块已删除**：社区页、侧边栏入口、`C` 快捷键、账号页入口、评论/分享/关注弹层与 `src/social.rs` 均已移除；同步快照仅保留收藏、歌单、最近播放与搜索历史。
- **云同步（在线模式 = 酷狗账号云端；Mock = 本地/HTTP 回退）**：
  - 在线模式（`--provider kugou` 且已扫码登录）：`src/providers/kugou/cloud.rs` 对接真实酷狗云歌单接口 —— `POST /v7/get_all_list` 拉取用户歌单（识别 `is_def=2` /「我喜欢」为喜欢的音乐），`GET /pubsongs/v2/get_other_list_file_nofilt` 拉取歌单曲目（分页、封面、歌手、专辑、时长、`fileid`），`POST /cloudlist.service/v5/add_list` 创建云端歌单，`POST /cloudlist.service/v6/add_song` 添加歌曲，`POST /v4/delete_songs` 移出歌曲，`POST /v2/delete_list` 删除歌单（AES-128-CBC + RSA PKCS#1 加密，对应 `crypto.rs`）。应用启动/登录后自动后台拉取并合并，账号页「☁ 酷狗云端同步（我喜欢 + 歌单）」手动双向同步；本地收藏与本地自建歌单会推送到云端，云端「我喜欢」与歌单曲目会合并到本地（并写入 `songs` 表，重启后仍可显示/播放）。`F` 红心 / `A` 加歌单 / 歌单内 `Del` 移出 / 新建/删除歌单等操作在在线登录状态会立即异步回写酷狗云端，失败时 toast 提示。重命名歌单仅本地生效（酷狗云歌单接口未提供改名，云端仍保留旧名）。
  - Mock 模式或设置 `KGM_SYNC_URL` 时保留原有 `src/sync.rs`：`SyncSnapshot` + 确定性合并（收藏并集、歌单 `updated_at` 新者胜出等）；默认与 `<data_dir>/sync/kgm_sync.json` 双向合并，`KGM_SYNC_URL`（可选 `KGM_SYNC_TOKEN`）走 HTTP `GET/PUT`（10 秒超时）。写入前校验远端 JSON，失败不改动本机也不覆盖远端。
- **首页每日推荐（酷狗概念版在线接口）**：在线模式改为调用酷狗概念版 Lite 端点 `POST http://everydayrec.service.kugou.com/everyday_song_recommend`（`platform=android`、`clientver=11520`、Lite 签名；`song_list` 字段解析 title/歌手/封面/时长/mixsongid），不再使用本地自造推荐算法；登录会话会带上 `userid/token` 获得个性化结果。Mock 模式下由 MockProvider 提供离线确定性轮换（6 首可播歌曲）作为演示兜底。每日推荐结果按 `{date, provider, ids}` 缓存到 SQLite `meta.daily_recs`，启动时先用当日缓存再后台刷新；获取失败保留缓存并显示错误，Home 按 `r` 重试。最近播放最多显示 8 条。排行榜、分类浏览已从顶部页面 tab、侧边栏、数字快捷键中移除。
- **音质热切换 / 预加载（P1 完善）**：设置页「音质」切换后立即在当前进度重新解析并加载当前歌曲（不新增最近播放记录，暂停状态保持暂停）；MockProvider 音源解析与音频缓存物化继续复用，新增下一首预加载。
- **桌面托盘与 MPRIS 2（P1）**：
  - `src/mpris.rs`：`zbus` 实现的 MPRIS 2 服务（`org.mpris.MediaPlayer2.kgm`），`MprisSnapshot` 由 `App::mpris_snapshot()` 每次事件循环发布；外部方法/属性写入转为 `Msg::Mpris` 回主事件循环执行；属性变化由后台线程发送 `PropertiesChanged`。设置页「桌面集成 → MPRIS 媒体控制」默认开启，切换后立即启动/停止服务（无需重启）。
  - `src/tray.rs`：`ksni` 实现的 StatusNotifierItem / dbusmenu 托盘图标（自带 64/32px ARGB 图标），设置页「桌面集成 → 启用托盘图标」默认关闭；菜单动态显示「暂停/继续」、下一首、上一首、设置、退出；操作通过 `Msg::Tray` 回主事件循环。切换设置后立即创建/销毁托盘图标。
  - 关闭主窗口（`Ctrl+Q` / `Ctrl+C` / 设置页关闭主窗口）在托盘启用时由 `App::request_close()` 转为隐藏窗口并保持播放；`src/window.rs` 通过 kitty remote control（`resize-os-window --action=hide/show`、`focus-window`）隐藏/恢复窗口，无 remote 的普通终端退化为后台模式（退出备用屏但进程继续运行，托盘可恢复界面）。左键托盘 = 打开首页；托盘「设置」= 打开设置页；托盘「退出」/ MPRIS `Quit` = 真正退出。`packaging/kgm-launch` 为桌面入口启动的 kitty 实例配置私有 socket。
  - `src/media_controls.rs` 保留早期 `MediaControls` trait / `NoopMediaControls` / `RecordingMediaControls` 参考接口。
- **在线模式（真实酷狗，默认开启）**：账号页第一项为真实酷狗 App 扫码登录：Web 签名请求 `/v2/qrcode` 取 `qrcode` 与 `qrcode_img`，本地以 ECC-L 尽量生成最小二维码矩阵（37×37 或 41×41），用 Unicode 半块字符 + 白色静区在终端渲染（80×24 使用全宽白底紧凑面板并把状态显示在右侧静区之外，≥30 行时使用带标题边框弹层）；登录弹层打开期间每 2 秒后台轮询 `/v2/get_userinfo_qrcode`（`0` 过期 / `1` 等待 / `2` 已扫码待确认 / `4` 成功），同时支持 `Enter` 立即检查、`R` 刷新、`Esc` 关闭；成功后写入 `KugouSession` 与 `kugou_session.json`（0600）并同步给 Provider 与每日 VIP。在线曲库 `KugouProvider` 已接通：`/v3/search/song` 搜索（`x-router: complexsearch.kugou.com`，Default 签名）、`/v5/url` 播放地址（V5 签名 + `key`，按 128/320/flac 音质）、`lyrics.kugou.com` 歌词（优先 KRC 逐字，失败回退 base64 LRC 与译文）、在线封面下载；`parse_lyrics` 自动识别 Provider 返回的 KRC 文本。**酷狗云端同步**已接通：启动/登录自动拉取「我喜欢」和自建歌单，红心/歌单增删等操作异步回写云端，账号页「☁ 酷狗云端同步」可手动双向同步；在线歌曲元数据持久化到 SQLite `songs` 表。**封面**：`cover_protocol = "auto"` 自动检测终端：Kitty（`KITTY_WINDOW_ID` / `TERM` 含 kitty 等）使用 Kitty 像素图（已在真实 kitty 0.51 中截图验证大图与底部栏缩略图），其他终端使用 Unicode 半块真实图像（不依赖 `COLORTERM` 探测、不会退化成纯色块）。在线酷狗封面多为 JPEG，`cover::decode_cover` 会统一转成 PNG 再走 Kitty `f=100` 传输，修复了 Mock 封面正常而在线封面在 Kitty 下不显示的问题。设置页可显式切换 `auto / kitty / halfblock / tile / ascii / off`。**设置页**：按 `8` 打开，分类覆盖全部配置项，字符串项（会话文件 / 同步地址与令牌 / mpv 与 ffmpeg 路径 / mpv 参数）用弹层输入编辑；切换曲库模式、音频后端或 mpv/ffmpeg 路径会自动重启应用应用新配置。其余外部依赖（真实短信/邮箱登录、在线专辑/歌手/榜单、真实账号下的 VIP 领取实测）仍未完成；MPRIS 与托盘图标已接入，见第 6 节。

P2 中依赖远端服务的部分（真实托管云同步）需要外部接口与授权，当前以上述本地实现 + 接口预留交付。

### M1 / M2 交互与体验增强（本轮新增）

- **导航键模式**（设置页「导航键模式」或 `F2` 切换，`ui.nav_mode = "hjkl" | "arrows"`，配置版本 v2）：
  - `hjkl`（默认）：`j/k` 选择、`h/l` 切 tab；方向键 `←/→` 进度 ±5s（`Shift` ±30s）、`↑/↓` 音量；正在播放页 `h/l` 为上一首/下一首、`J/K` 滚歌词。
  - `arrows`：方向键 `↑/↓` 选择、`←/→` 切 tab；`h/l` 进度 ±5s（`Shift+h/l` ±30s）、`j/k` 音量；正在播放页 `h/l` 为上一首/下一首、`↑/↓` 滚歌词。
  - 与模式无关的备用媒体键：`-` / `=` 音量 ±5%，`,` / `.` 进度 ±5s（`<` / `>` ±30s）；`Space` `P/N` `M` `Home/End` `F/A/T/V/Q/Z` 等助记键两模式一致（`P/N` 在正在播放页替换为 `h/l`，在其余页面仍为上一首/下一首）。
  - 文本输入框与弹层内行为不受影响（弹层里方向键与 `hjkl` 都能导航，媒体键不生效；播放条焦点面板方向键始终是媒体键；正在播放页上/下（对应模式的导航上下键）滚动歌词，左/右 seek）。
- **页签切换**：搜索分类页签（综合/歌曲/…/歌词）与顶层页面页签（首页→搜索→最近→收藏→下载→队列→设置→账号，与 `1–8` 顺序一致）都支持当前模式的左右导航键；`[` / `]`、数字键、顶栏 `‹ ›` 点击、侧边栏选择仍然可用。侧边栏聚焦时选中页面/歌单即实时切页，`Enter` / `→` 把焦点交给内容区（`新建歌单`、`帮助` 仍用 Enter 触发）。从页签/顶栏/侧边栏/数字键切入搜索页不会自动打开输入框（防误触），必须按 `/` 或点击搜索框才开始输入。
- **鼠标悬停高亮**：跟踪 `MouseEventKind::Moved`，指针所在按钮 / 页签 / 搜索框 / 列表行 / 侧边栏项 / 歌词行 / 进度条 / 弹层按钮即时高亮（按钮用反色+粗体，行用 `C_HOVER` 底色+下划线，进度条滑块变 `◉` 并提亮轨道）。只有悬停目标变化才重绘；弹层打开时底层不响应悬停；`ui.mouse_hover` 可关闭；窗口失焦清空指针。
- **底部动态按键提示栏**：主界面最底 1 行，根据当前焦点（内容区 / 侧边栏 / 播放条）、页面、文本输入态、弹层焦点、播放状态与导航模式实时生成上下文按键提示；右侧显示 `F2 导航:hjkl` / `F2 导航:方向键` 徽标（可点击切换模式、支持悬停高亮）；80 列放不下时以 `…` 截断。正在播放页为遵守「底部通栏进度条」布局不显示该栏；在正在播放页打开弹层时，底部仍显示弹层的提示栏。
- **逐字高亮**：带 `<mm:ss.xx>`（LRC 增强）或 KRC 词时间的歌词在当前句内逐词着色；翻译行保持整行高亮；长句按显示宽度换行时逐字时间映射保持正确。
- **真实 mpv 频谱**：`viz::SpectrumAnalyzer`（1024 点 Hann 窗 FFT、512 跳步、24 个对数频带 45 Hz–5.2 kHz、dB 映射与平滑）；`viz::FfmpegTap` 用 `ffmpeg -ss … -re -i … -ac 1 -ar 11025 -f s16le -` 实时解码当前曲目，暂停/恢复用 SIGSTOP/SIGCONT，seek / 变速（atempo）时以最新位置重启；解析出的频带经 `AudioBackend::spectrum()` 交给音频线程按 `fps` 节流发出。缺少 ffmpeg 时 App 启动/切换时禁用可视化并给出提示。
- **样式**：可视化可在设置页切换 `bars`（字符柱状）、`braille`（每格 2×4 点的 Unicode 盲文点阵）、`blocks`（`▄/▆/█` 堆叠的实心色块）。正在播放页左栏使用单一强调色的平色绘制（无渐变/光影）；主界面其它入口不再展示可视化。

---

## 3. 技术栈与架构

- **Rust 2021**（`rustc 1.100` 验证）
- **ratatui 0.30.2 + crossterm 0.29**：立即模式渲染 + `TestBackend` 快照测试；事件用 crossterm 原生键盘 / 鼠标事件
- **并发**：`std::thread` + `mpsc`（音频线程、任务线程、主事件循环）；UI 不阻塞，过期响应按 `req_id` / `token` / `song_id` 丢弃
- **SQLite**（`rusqlite` 0.37 bundled，WAL，`PRAGMA user_version` 迁移）+ TOML 配置（`serde` + `toml`）
- **音频后端抽象**：`AudioBackend` trait；`MpvBackend`（子进程 + Unix socket JSON IPC）与 `MockAudioBackend`（模拟时钟 + 合成频谱）
- **封面**：`image` 解码；默认 Unicode 半块（`▀` + 24bit 前景/背景，`auto` 始终生效）真实显示图像；可选 Kitty graphics protocol（`a=T,f=100` PNG 分块传输，4096 base64 分片，`q=2` 静默，按 `id` 删除）直接写终端后置合成；另有显式首字母色块 / ASCII / 关闭模式
- **酷狗协议**（在线曲库 / 扫码登录 / 每日 VIP）：`md-5` 签名（Default / Web / V5）、`ureq`（rustls）HTTP、`qrcode`（登录二维码编码）、`image`（封面 / 二维码 PNG 回退解析）、会话文件 / 环境变量
- `rustfft`（频谱 FFT）、`libc`（FFmpeg tap 的 SIGSTOP/SIGCONT）、`flate2`（KRC zlib 解压）、`clap` CLI、`tracing` + `tracing-appender` 文件日志、`unicode-width` 中文宽字符对齐

### 事件流

```
crossterm Key/Mouse ─┐
Tick (90ms) ─────────┤→ Msg ─→ App::update ─┬→ Player 状态机 ─→ PlayerEffect ─┐
音频线程 AudioEvent ─┤                      ├→ Library（乐观更新+回滚）      ├→ AudioHandle / spawn task / SQLite
worker 线程 TaskDone ┘                      └→ Overlay / 导航 / Toast         ┘
渲染：Terminal::draw(|f| ui::render(f, &mut app)) → CoverCompositor.sync(app.cover_plan) 写 Kitty 转义
```

### 模块划分

| 模块 | 职责 |
|---|---|
| `domain.rs` | `Song/Artist/Album/Playlist/Chart/QueueItem/RecentEntry/SearchHistory/LyricLine(Word)/User/DownloadTask/PlayMode/Quality/PlayerState/PlaybackSnapshot/Vip*` 等模型 |
| `config.rs` | 配置结构、TOML 读写、版本迁移（无版本旧配置 → v1）、XDG 路径 |
| `storage.rs` | SQLite 迁移 v1、`LibraryStore` trait、`SqliteStorage`（状态 / 队列 / 播放 / VIP / meta） |
| `library.rs` | 内存库状态：收藏、歌单、最近播放、搜索历史；每个写操作先快照，存储失败恢复快照并返回错误（乐观更新回滚） |
| `providers/` | `MusicProvider` trait；`mock.rs`（内嵌 2.7MB Mock 曲库）；`kugou/{signer,session,client,vip,provider,auth}.rs`（在线曲库、真实扫码登录、每日 VIP） |
| `lyrics.rs` | LRC 解析与译文合并、逐字词时间、`marked_chars` / `word_state` 逐字映射、`LyricDoc::active_index`（二分、偏移）、KRC 解码（base64+4 字节头+XOR16+zlib）与解析 |
| `player.rs` | 队列、模式、加载 / 播放 / 暂停 / 缓冲 / 错误状态机、重试一次并跳过、恢复、`PlayerEffect` |
| `audio/` | `AudioBackend` + 命令 / 事件循环；`mock.rs`；`mpv.rs` |
| `cover.rs` | 协议探测与降级链、解码、主色簇提取、半块 / ASCII 采样、Kitty 转义、`KittyCompositor`（去重 / 遮挡清除 / 尺寸变化重发） |
| `theme.rs` | `Theme`（midnight / 跟随封面）：主色增饱和、亮度拟合、WCAG 对比度校验、色相偏移第二强调色、选中底色 |
| `viz.rs` | `SpectrumAnalyzer`（Hann FFT → 24 对数频带平滑）与 `FfmpegTap`（实时 PCM 解码进程 + 暂停/恢复 + 重启） |
| `vip.rs` | 每日 VIP 状态机（`VipClaimApi`、`perform_claim`、`apply_result`、`should_auto_run`、`MockVipApi`） |
| `app.rs` | `App` 状态、导航栈、任务派生（搜索 / 歌词 / 封面 / 音频解析 / VIP）、toast、持久化 |
| `app_rows.rs` | 各页面行构建与激活（Sidebar、Home、Rank、Recent、Favorites、Queue、歌单 / 专辑 / 歌手详情、Settings、Account、Search 结果 / 历史热门） |
| `app_input.rs` | 键盘路由（文本输入 > 弹层 > 侧边栏 / 播放条 / 页面 > 全局）、弹层逻辑、鼠标命中与进度拖动 |
| `ui.rs` / `ui_nowplaying.rs` / `ui_overlay.rs` / `ui_hints.rs` | 主壳层、顶栏（含 `‹ ›` 页签箭头）、侧边栏、播放条、列表、搜索页；正在播放（逐字高亮 + 三种可视化样式）；弹层与 toast；底部动态按键提示栏与模式徽标 |
| `runtime.rs` | 终端 guard（raw / alt screen / mouse capture / 恢复）、后端选择、事件循环、Kitty 合成 |
| `providers/assets.rs` | 由脚本生成的 `include_bytes!` 资源表 |

### 文件树

```
kugou-tui/
├── Cargo.toml / Cargo.lock
├── README.md
├── config.example.toml
├── kugou_session.example.json
├── assets/mock/                 # 生成并内嵌（2.7MB）
│   ├── library.json             # 12 首歌曲、6 歌手、6 专辑、5 歌单、3 榜单、7 热门搜索
│   ├── audio/s01..s12.ogg       # 32–44s 程序合成旋律
│   ├── covers/*.png             # 512×512 封面（歌曲 / 歌手）
│   └── lyrics/*.lrc             # 逐行、逐字、翻译、长句、坏歌词样例
├── scripts/gen_mock_assets.py   # 重新生成全部 Mock 资源（PIL + ffmpeg）
├── examples/dump_screens.rs     # 把界面渲染为文本，便于无终端调试
├── src/ ...                     # 含新增模块 auth / download / social / sync / media_controls / theme / viz / ui_hints 等
└── tests/
    ├── lrc.rs (9)               # 解析 / 偏移 / 译文 / 逐字 / 坏输入 / 内嵌样例
    ├── player.rs (14)           # 模式 / 状态机 / 重试 / 队列 / 恢复 / 缓冲 / 事件竞态
    ├── library.rs (5)           # 乐观更新成功与回滚（注入存储失败）
    ├── persistence.rs (6)       # SQLite 往返 / 迁移 / 配置 v0→v1→v2 / v2 交互项 / VIP 状态
    ├── search.rs (7)            # MockProvider 五类搜索 / 歌词 / 流解析 / 详情 / 封面
    ├── vip_kugou.rs (4)         # 酷狗会话 / 未登录快速失败 / 领取分支矩阵
    ├── viz_fps.rs (1)           # 频谱发出受 visualizer.fps 限帧（10 fps vs 30 fps）
    ├── ui_snapshots.rs (55)     # 80×24/宽屏 / 端到端播放 / 鼠标点击与悬停 / 弹层 / VIP / Kitty / 导航模式 / 页签 / 提示栏 / 主题 / 逐字高亮 / 可视化样式 / 下载 / 登录 / 同步 / 首页每日推荐与最近播放 / 侧边栏封面预览 / 正在播放行高亮 / 音质热切换
    └── mpv_smoke.rs (1 ignored) # 真实 mpv 播放 + FFmpeg 频谱冒烟（KGM_MPV_AO=null 本机已跑通）
```

---

## 4. 界面与键位

### 布局

- **主界面**（首页 / 搜索 / 设置等）：
  - 宽屏（≥110 列）：顶栏 1 行（☰、◀ ▶、`‹ 页面标题 ›` 页签切换、完整搜索框、在线/登录/队列/音频后端）；侧边栏 24 列（`Ctrl+B` 折叠为 4 列图标轨）；主内容区；底部 3 行播放条（信息 / 进度 / 控制）+ 最底部 1 行**动态按键提示栏**。
  - 80×24 最小终端：侧边栏为 4 列图标轨（`Ctrl+B` 收起为 0 列）；顶栏精简；播放条使用紧凑标签（`⏸ 暂停`、`＋ 歌单`、`▁▂ 开` 等）；提示栏右侧显示可点击的 `F2 导航:hjkl` 徽标，左侧提示放不下时以 `…` 截断。**小于 80×24 显示尺寸保护页，不绘制、不崩溃。**
- **正在播放页**（`Tab` / 播放条 `▣` 进入，`Tab` / `Esc` 返回）：严格的三段式结构，不使用渐变、阴影、发光或圆角色块等图形光影效果，仅使用平面终端字符与当前主题的强调色：
  1. **左侧栏**（约 35% 宽度，80 列为 30 列）：从上到下依次为 ① 居中的**歌曲名称**（Name）→ ② **正方形专辑封面占位框**（单线边框；真实终端宽度按 `cols = 2 × rows` 保持像素正方形；Kitty / 半块 / ASCII 封面绘制在框内，Tile/Off 或未加载时显示纯文字「专辑封面 / 加载中… / 无封面」）→ ③ 一排三个播放按钮 `⏮  ( ⏸ )  ⏭`（上一首、居中的播放/暂停主按钮用括号框出、下一首）→ ④ 一排四个功能按钮，顺序固定为 `Like`（♥/♡）、`playmode`（模式图标 + 名称，如 `↻ 列表` / `↻ 列表循环`）、`+playlist`（`+歌单` / `+ 歌单`）、`队列`。`V` 开启可视化时，平色频谱小条（3 行，可切换 bars/Braille/blocks）收在功能按钮下方，不改变上述顺序。
  2. **右侧栏（歌词区）**：紧邻一条平面 `│` 分隔线。歌词整体**水平居中**于右栏，每行（原文与译文）按自身宽度居中；**当前行固定在右栏垂直中线**（上下留白对称），前后句以空行分隔上下排列；当前句高亮（LRC 用主题强调色加粗，逐字/ KRC 行按已唱/当前/未唱着色）；译文居中显示在当前句下方；过长歌词按词/字符宽度换行后逐行居中。手动滚动暂停跟随时，右栏顶部居中显示 `已暂停跟随 · 按 R 或点击此处恢复跟随`（可点击恢复），其余歌词仍在右栏内居中；无滚动条、无贴边左对齐。
  3. **底部通栏进度条**：占据页面**最底部整行、横跨整个终端宽度**；格式为 `00:12 ━━━━━●────────── 00:36`：左侧已播放部分用粗线 `━` + 强调色高亮，交界处圆形滑块 `●`（悬停变 `◉` 并提亮已播放段与未播放段），右侧未播放部分用细线 `─` 暗色；无歌曲时显示 `--:-- ──── --:--` 且不响应点击；点击 / 拖动跳转与之前一致。该页不显示全局提示栏、控制行或顶部 header；按 `?` 仍可打开完整帮助。
- 颜色：`midnight` 暗色高对比，设置页「主题模式」可切换「跟随封面」（整体界面 MD3 动态取色，结果缓存供下次启动恢复）、16 色终端调色盘（ANSI）或 256 色终端调色盘（xterm），后两者完全使用终端配色方案；状态同时使用图标 + 文案，不只靠颜色。主界面焦点选中（`theme.selection` 底色）与鼠标悬停（反色/下划线/`C_HOVER` 底色）视觉可区分；正在播放页只使用平面文字与强调色/弱化色/粉色（红心）区分状态。

### 导航模式（`F2` 或 设置页 →「交互与导航」→「导航键模式」）

| 上下文 | `hjkl` 模式（默认） | `arrows` 模式 |
|---|---|---|
| 普通列表 / 首页 / 设置 / 账号 | `J/K` 上下选择，`H/L` 切 tab | `↑/↓` 上下选择，`←/→` 切 tab |
| 搜索页（非输入态） | `O` / `Shift+O` 或 `[` `]` 切搜索分类（`H/L` 不再切分类） | `O` / `Shift+O`、`←/→` 或 `[` `]` 切搜索分类 |
| 非搜索页（内容区） | `H/L` 切顶层页面页签 | `←/→` 切顶层页面页签 |
| 侧边栏聚焦 | `J/K` 移动（选中即切页），`Enter` / `L` 进入内容，`H` 返回内容 | `↑/↓` 移动（选中即切页），`Enter` / `→` 进入内容，`←` 返回内容 |
| 正在播放 | `h/l` 上一首/下一首；`J/K` 滚歌词；`←/→` ±5s（`Shift` ±30s）；`↑/↓` 音量；`p/n` 不再换歌 | `h/l` 上一首/下一首；`↑/↓` 滚歌词；`←/→` ±5s（`Shift` ±30s）；`J/K` 音量；`p/n` 不再换歌 |
| 播放条聚焦 | 方向键仍为媒体键（`←/→` seek、`↑/↓` 音量） | 同左（该面板只负责播放；`J/K` 音量、`H/L` seek 同样可用） |
| 文本输入框 | 方向键移光标、字母照常输入，不触发任何全局键 | 完全一致 |
| 弹层 | 方向键与 `J/K` 均可用于列表 / 按钮导航，媒体键不生效 | 完全一致 |

- 通用备用媒体键（两种模式均有效）：`-` / `=` 音量 ±5%，`,` / `.` 进度 ±5s（`<` / `>` = Shift+`,` / `.` → ±30s）；`Space` 播放/暂停、`P/N` 上/下一首（正在播放页改用 `h/l`）、`M` 静音、`Home/End` 曲首/尾，`F/A/T/V/Q/Z` 助记键不受模式影响。
- 切换模式立即持久化到 `config.toml` 的 `ui.nav_mode`，并反映在底部提示栏徽标与帮助中。

### 页签（tab）切换

- **搜索分类页签**（综合 → 歌曲 → 歌手 → 专辑 → 歌单 → 歌词）：非输入态下用 `O`（下一个）/ `Shift+O`（上一个）、`[` `]`、方向键模式的 `←/→` 或点击标签循环切换；`H/L` 在搜索页不再切分类，避免与导航键重复；查询词非空时立即按新分类重搜（不重复写搜索历史）；输入框内方向键仍是移动光标。
- **顶层页面页签**（首页 → 搜索 → 最近 → 收藏 → 下载 → 队列 → 设置 → 账号，与 `1–8` 顺序一致）：在非搜索页的内容区用当前模式的左右导航键循环切换（带历史栈，`Esc` 可返回）；顶栏 `‹ 页面标题 ›` 两侧箭头可点击（悬停高亮）；`1–8` 仍可直接跳转。排行榜与分类浏览不再是顶部 tab，侧边栏与快捷键入口已移除。
- **侧边栏**：`F6` 聚焦后，上下导航键移动选择并**立即切换页面**（`我喜欢的音乐`/歌单/QUEUE/设置/账号等）；`Enter` / `→` 将焦点交给内容区；`＋ 新建歌单` 与 `帮助` 是动作项，仍需 `Enter` / `→` 触发。`e` / `x` / `p` 对本地歌单编辑 / 删除 / 置顶。侧边栏左下角显示当前播放歌曲封面，宽度占满侧边栏且无独立外框，并以水平分界线与导航区隔开；鼠标悬停或键盘光标选中歌曲时优先预览其封面（按最近一次输入源决定：鼠标悬停 A 后键盘移动到 B 预览 B，再悬浮到其它歌曲则切回鼠标预览；预览不改变主题配色，确认播放后才应用主题，播放歌曲与悬浮歌曲相同时仍正常显示）；窗口过小（窄屏图标轨或高度不足）时隐藏封面预览；封面会持久化缓存到磁盘。
- 注：`Tab` 键仍然只负责「展开 / 收起正在播放」（弹层内切换焦点），与页签（tab）切换是两件事。

### 其他键位（`?` 可随时打开完整帮助）

| 键 | 作用 |
|---|---|
| `F2` | 切换导航键模式（`hjkl` ↔ 方向键） |
| `F6` | 焦点环：主内容区 → 侧边栏 → 底部播放条；`Ctrl+B` 折叠 / 展开侧边栏 |
| `g` / `G`、`PageUp/PageDown`（或 `d`/`u`） | 列表首 / 尾；翻 5 项 |
| `Enter` | 激活当前项（播歌 / 进详情 / 触发设置行）；播放条焦点或正在播放页为展开 / 收起 |
| `Esc` | 返回上一页；弹层内关闭；文本输入时先退出输入；焦点不在内容区时先收回内容区 |
| `1…8` | 快速跳转：首页 / 搜索 / 最近 / 收藏 / 下载 / 队列 / 设置 / 账号 |
| `?` | 快捷键与帮助弹层（内容覆盖导航模式、页签、鼠标悬停、主题、逐字歌词、可视化等） |
| `Ctrl+C`（全局，含输入框 / 弹层）、`Ctrl+Q` | 保存进度与配置后退出；启用托盘图标时改为隐藏主窗口继续播放（托盘菜单「退出」或 MPRIS Quit 完全退出） |
| `/` | 聚焦搜索框（输入框内捕获可打印字符、方向键/Home/End/Delete/Backspace、`Esc` 退出、`Ctrl+U` 清空）；输入 200ms 防抖自动搜索，`Enter` 提交并记入历史 |
| 侧边栏 `p` / `e` / `x`；歌单详情 `E` / `X` / `P` / `Delete` | 本地歌单置顶 / 编辑（重命名·简介·标签·封面表情）/ 删除（确认框）；详情页移出选中歌曲；精选 Mock 歌单只读并提示 |
| 歌单 / 我喜欢的音乐多选编辑 | `Ctrl+点击` / `Ctrl+Enter` / `Ctrl+↑↓` / `Ctrl+J/K` 进入选择模式并勾选；进入后直接鼠标点击行任意位置（含 `[ ]` / `[x]` 勾选框）或按 `Enter` 勾选/取消，无需一直按住 Ctrl；`Ctrl+A` 全选；`X` / `Delete` 移除选中歌曲（确认框）；`D` 下载选中歌曲；`M` 将选中歌曲加入歌单（可批量新建歌单）；`Esc` 退出选择模式；选择时底部提示栏与列表顶部显示按键提示 |
| `Space` / `P` / `N` | 播放暂停 / 上一首 / 下一首（进度 >3 秒时 `P` 先回本曲开头；正在播放页改用 `h` / `l`，`p/n` 在该页无效）；`Error` 时 `Space` 重试 |
| `Home` / `End`、`M` | 曲首 / 曲尾；静音（保留原音量） |
| `F` / `A` | 红心收藏 / 加入歌单弹层（目标 = 主内容区选中歌曲，否则当前播放歌曲；乐观更新失败回滚并 toast） |
| `z` / `Shift+Z` | 目标歌曲加入队列末尾 / 下一首播放；鼠标右键歌曲行 = 加入队列末尾 |
| `D` / `Shift+D` | 下载选中/当前歌曲（当前音质）；下载页（`6`）`R` 继续全部任务、`P` 暂停全部任务（也可点击页面顶部按钮）、`Enter` 播放/恢复/重试、`C` 暂停/继续单项、`X`/`Delete` 删除 |
| 账号 / 登录（`8` / `0`） | `8` 进入账号页（登录弹层、个人资料、云同步）；`0` 直接打开登录，未登录时直达扫码：Mock 模式为伪二维码（`Enter` 模拟确认、验证码 `123456`），`--provider kugou` 为真实酷狗 App 扫码登录（每 2 秒自动轮询，`Enter` 立即检查，`R` 刷新，`Esc` 关闭） |
| `T` / `V` / `Q` | 双语歌词开关 / 可视化开关 / 队列抽屉 |
| 正在播放：滚轮或上下导航键 | 手动滚动歌词（暂停跟随并在右栏顶部显示「已暂停跟随 · 按 R 或点击恢复」）；`R` 或点击提示恢复跟随；点击居中歌词行跳到该句并恢复跟随 |
| 正在播放：点击/拖动底部进度条 | 跳转到对应时间；悬停时滑块变为 `◉` 且已播放粗线/未播放细线提亮；返回用 `Tab` / `Esc` |
| 队列抽屉 / 队列页 | 上下导航键选择；`Shift+J/K` 上移/下移；`X`/`Delete` 移除；`C` 清空（确认框）；`Enter` 播放选中项；抽屉内 `Tab` 在列表与「清空/关闭」按钮间切换焦点 |
| 弹层通用 | `Esc` 关闭；`Tab` / `Shift+Tab` 切换焦点；`↑/↓` 与 `J/K` 选择；`Space` / `Enter` 勾选或确认；编辑器 `Enter` 保存、`Esc` 取消、`Ctrl+U` 清空字段 |

### 鼠标悬停高亮与底部提示栏

- **鼠标滚轮**：在普通页面滚动内容视口（每次 3 行），不会移动当前选中行/高亮栏；键盘上下键移动选中行后视口自动重新跟随选中项；在正在播放页滚轮继续滚动歌词；弹层内滚轮滚动弹层列表而不移动选中项。
- **悬停**：指针移到可点击元素上即高亮——按钮 / 页签 / 搜索框 / 顶栏控件使用反色+粗体；列表行、侧边栏项、加入歌单行、编辑字段使用 `C_HOVER` 底色 + 下划线（当前选中行悬停保持选中底色并加下划线）；歌词行悬停加淡底 + 下划线；进度条悬停时滑块变 `◉`、已播放段高亮；弹层打开时底层控件不响应悬停，弹层按钮/行正常高亮；`ui.mouse_hover = false` 或设置页关闭后不再响应 `Moved`。指针在同一目标内移动不触发重绘；窗口失焦（`Event::FocusLost`）清空悬停状态。
- **动态提示栏**：主界面最底部 1 行实时显示当前上下文最常用的按键（如首页 `J/K 选择 · Enter 播放/打开 · H/L 切页签 · / 搜索 …`、搜索输入态 `Enter 搜索并记入历史 · Esc 退出输入 · Ctrl+U 清空 · Tab 正在播放`、设置/账号/队列/侧边栏/播放条焦点各有专属提示、弹层内对应焦点提示、错误态 `Space 重试当前 · l 下一首 …`）。它会随导航模式（`J/K` ↔ `↑/↓`、`H/L` ↔ `←/→`）、焦点、页面、弹层焦点、可视化开关状态自动变化；右侧 `F2 导航:…` 徽标点击即可切换模式。正在播放页因底部为通栏进度条不显示该栏；在正在播放页打开弹层（队列 / 帮助 / 加入歌单等）时提示栏临时显示弹层提示。
- 鼠标左键点击按钮 / 行 / 标签 / 歌词行，按住拖动进度条；右键歌曲行加入队列；滚轮滚动列表 / 歌词 / 帮助 / 弹层列表。

## 5. 数据模型与持久化

核心类型在 `src/domain.rs`：

```rust
pub struct Song { id, title, artist_ids, album_id, duration_ms, cover, source,
                  qualities: Vec<Quality>, playable, restricted_reason, tags, track_no,
                  audio, lyric, translation, instrumental }
pub struct Artist { id, name, avatar, bio }
pub struct Album  { id, name, artist_ids, cover, release_date, description, song_ids }
pub struct Playlist { id, name, description, tags, cover_color, emoji, song_ids,
                      pinned, created_at, updated_at, origin /* mock | local */ }
pub struct LyricLine { start_ms, end_ms, text, translation, words: Vec<LyricWord> }
pub struct LyricWord { start_ms, end_ms, text }
pub struct QueueItem { uid, song_id }
pub struct RecentEntry { song_id, played_at, play_count }
pub struct SearchHistory { query, kind, at }
pub struct User { id, nickname, avatar, login_kind, is_guest, vip: VipInfo }        // P1 预留
pub struct DownloadTask { id, song_id, quality, status, bytes_done, bytes_total, … } // P1 预留
pub enum   PlayerState { Idle, Loading{song_id}, Playing, Paused, Buffering, Error{song_id,message,attempt} }
pub struct PlaybackSnapshot { current_uid, position_ms, volume, muted, mode, speed, quality } // 持久化 = PlaybackState
pub struct VipPersisted { auto_enabled, last_status, last_message, last_time, last_run_key }
```

SQLite（`$data_dir/data.db`，WAL，`PRAGMA user_version = 1`）：

- `playlists` + `playlist_songs(playlist_id, song_id, position)`（顺序保留）
- `favorites(song_id, created_at)`、`recent_plays(song_id, played_at, play_count)`
- `search_history(query, kind, created_at)`（`UNIQUE(query, kind)`，应用层再按时间倒序）
- `queue(position, uid, song_id)`、`playback_state(id=1, current_uid, position_ms, volume, muted, mode, speed, quality, updated_at)`
- `downloads(...)`（P1 表已建）、`songs(...)`（Provider 缓存预留）
- `meta(key, value)`：`vip_persisted`、`mock_vip_records`、`mock_logged_in` 等 JSON

行为：
- 启停 / 跳转 / 切歌 / 模式或音量变化立即持久化；播放中每 5 秒写一次进度；`Ctrl+C` / 退出时保存。
- 状态切换以内存快照为准，SQLite 写失败时回滚并 toast（`Library` 的每个写方法都返回 `Result`，单测用注入失败的 `MemStore` 验证）。
- 配置迁移：无 `version` 的旧配置自动升级到 v1（并把 `[provider].type` 改名为 `kind`）；高于当前版本拒绝加载并报错。

---

## 6. 每日 VIP 自动领取（复刻 e-cells）

参考 [e-cells/E-cells-Music](https://github.com/e-cells/E-cells-Music)：原项目是 Flutter UI + Rust `kugou_engine`，每日 VIP 逻辑在 `lib/services/vip_background_task.dart` 与 `rust/src/services/youth.rs`，协议在 `rust/src/kugou/{signer,transport,session,session_store}.rs`。本仓库按其**流程与协议**独立实现（未复制源码）。

### 流程（`src/vip.rs::perform_claim`，与 e-cells `_performClaim` 一致）

1. 查询本月记录：`GET /youth/v1/activity/get_month_vip_record?latest_limit=100`
2. 记录里没有今天（`day == 本地日期 YYYY-MM-DD`）：
   - `POST /youth/v1/recharge/receive_vip_listen_song?source_id=90139&receive_day=YYYY-MM-DD`
   - 失败 → `Failed("领取失败（error_code）")`
   - 成功 → 等待 1 秒 → `POST /youth/v1/listen_song/upgrade_vip_reward?kugouid=<userid>&ad_type=1`
     - 升级成功 → `Success("今日已领取并升级为概念版 VIP")`
     - 升级失败 → `Success("今日 VIP 已领取，升级未成功")`
3. 今天已有记录且 `vip_type == "tvip"`：再次调用升级接口
   - 成功 → `Success("已升级为概念版 VIP")`；失败 → `AlreadyClaimed("今日概念版 VIP 已领取")`
4. 今天已有记录且不是 `tvip` → `AlreadyClaimed("今日 VIP 已领取")`
5. 记录查询失败（`status != 1` 或异常）→ `Failed("查询领取记录失败（error_code）")`

去重与持久化（与 e-cells 相同）：
- 去重键 `身份@YYYY-MM-DD`；身份取第一个非空值：`userid → session_id → token`（`KugouSession::identity` / `identity_from_parts`）。
- **只**在 `Success` 或 `AlreadyClaimed` 时写入 `last_run_key`；`Failed` 不写，所以下次触发会自动重试。
- 上次状态 / 消息 / 时间（`VipPersisted`）与 Mock 领取记录持久化在 SQLite `meta`，跨重启保留。
- 自动触发时机：应用启动、Mock 演示账号登录成功、运行中每 60 秒检查（跨天会再触发）、在设置 / 账号页重新打开开关或手动「立即领取」。手动领取不受当日去重键限制（仍会查记录并走完整流程）。

### 两种模式

| `--provider` | 曲库 | 每日 VIP 实现 | 适用 |
|---|---|---|---|
| `mock`（默认） | Mock | `MockVipApi`：内存/持久化领取记录，只读登录演示账号，离线可完整演示「领取 → 等待 1s → 升级 → 写入 tvip → 去重 / 再次手动领取」 | 离线演示、测试 |
| `kugou` | **真实酷狗在线曲库**（`KugouProvider`：搜索 / 播放地址 / KRC&LRC 歌词 / 封面） | `KugouVipApi`：真实 HTTP + 签名，调用上述三个 `/youth/*` 接口 | 在线听歌、真实扫码登录、领取每日 VIP |

真实模式配置（无需改代码）：

```bash
# 推荐：直接运行在线模式，在程序内扫码登录（自动写入会话文件）
./target/release/kgm --provider kugou
#   按 0（未登录时直接显示真实登录二维码；或 9 进入账号页 → 选中「登录」/「扫码登录」→ Enter）
#   → 打开酷狗 App 扫一扫并确认

# 也可以手动提供已有会话（权限 600；会话文件位置：
# provider.kugou_session_file → $KUGOU_SESSION_FILE → <data_dir>/kugou_session.json）
cp kugou_session.example.json ~/.local/share/kugou-tui/kugou_session.json
chmod 600 ~/.local/share/kugou-tui/kugou_session.json
# 编辑 userid / token / dfid（dfid 可留空）
KUGOU_SESSION_FILE=/path/to/kugou_session.json ./target/release/kgm --provider kugou

# 或者使用环境变量（没有会话文件时生效）
KUGOU_USERID=... KUGOU_TOKEN=... KUGOU_DFID=... ./target/release/kgm --provider kugou
```

### 在线模式使用说明（真实酷狗）

- **开启在线模式**：按 `8` 打开设置 → 「曲库与在线账号」→ 选中「曲库 / 账号模式」按 `Enter` 切到「酷狗在线（真实登录/搜索/云端）」，应用会自动重启；也可以沿用启动参数 `--provider kugou`（仅作为快捷方式）。
- **扫码登录**：按 `0` 直接弹出真实登录二维码（已登录时会打开个人资料；也可按 `9` 进账号页，选「登录 / 注册」→ Enter → 第一项「酷狗 App 扫码登录（真实）」）。弹层会显示真实登录二维码（37×37 或 41×41 模块，按 Unicode 半块字符渲染，白底黑块并带白色静区；80×24 终端使用全宽白底紧凑面板，二维码右侧留出 ≥4 列静区后显示扫码状态，终端更矮时会提示最大化终端）。
  - 打开手机酷狗 App「扫一扫」扫描并确认；程序每 2 秒自动查询状态：等待扫码 / 已扫码待确认 / 登录成功 / 已过期。
  - `Enter` 立即检查，`R` 重新生成二维码，`Esc` 关闭；登录成功后自动关闭弹层，提示「酷狗扫码登录成功：昵称」，会话写入 `kugou_session.json`（0600）并触发每日 VIP 自动领取。
  - 也可以在登录前先按 `/` 搜索并播放部分免费歌曲（匿名会话）；需要登录后才能播放的 VIP/付费歌曲会提示受限/未登录并自动跳过。
- **在线搜索与播放**：`/` 搜索歌名 / 歌手，`Enter` 播放当前音质对应地址（标准 128 / 高品 320 / 无损 flac，可在设置页切换音质热更新）；播放/封面/歌词均在线获取，界面不阻塞（后台线程 + 消息回传）。
- **在线歌词**：优先请求 KRC（逐字 + 翻译变体自动合并），不可用时回退 LRC（含 base64 译文）；`lyrics::parse_lyrics` 自动识别 KRC 文本。
- **在线封面**：从搜索结果封面 URL 下载并走现有 Kitty / 半块封面链路与动态主题。
- **云端同步（酷狗账号）**：登录后启动时自动在后台双向同步「我喜欢」与自建歌单；随时可在账号页（`9`）按 `Enter` 触发「☁ 酷狗云端同步（我喜欢 + 歌单）」。
  - 拉取：云端「我喜欢」（`is_def=2` /「我喜欢」）合并到本地收藏；云端自建歌单（`type=0, source=1`）同步为本地歌单（显示为 ☁ 歌单，可正常播放/管理），曲目信息写入 SQLite `songs` 表，重启后仍在。
  - 回写：本地收藏（在线歌曲）实时加入/移出云端「我喜欢」；本地新建/删除歌单、歌单内加歌/移出歌曲即时异步同步到酷狗云端。歌单改名不会同步到云端（接口未提供改名）；最近播放/搜索历史等仍只保存在本机（Mock 模式的旧本地/HTTP 同步仍保留）。
- **当前限制**：在线专辑/歌手/榜单尚未映射（返回空或「暂未接入」提示，不伪造数据）；真实短信/邮箱登录未启用（协议需要 AES/RSA 设备加密，请用扫码）；云端歌单重命名仅本地生效；切勿把 `kugou_session.json` 提交到版本库。

联网实测（默认 ignored，需联网）：

```bash
# 真实二维码生成 + 未扫码等待态轮询；在线搜索 / KRC 歌词 / 封面 / 免费歌曲播放地址
cargo test --test kugou_live -- --ignored --nocapture
# 已登录会话可额外测试真实云端拉取（只读）与创建→加歌→移出→删除临时歌单往返：
#   KUGOU_SESSION_FILE=~/.local/share/kugou-tui/kugou_session.json cargo test --test kugou_live live_cloud -- --ignored --nocapture
```

- 会话文件位置：`provider.kugou_session_file` → `$KUGOU_SESSION_FILE` → `<data_dir>/kugou_session.json`；文件不存在时回退读 `KUGOU_USERID` / `KUGOU_TOKEN`（可选 `KUGOU_DFID`）。`KUGOU_GATEWAY` 可覆盖默认 `https://gateway.kugou.com`。
- 协议对齐点（`src/providers/kugou/`）：
  - 签名：`md5(LITE_SALT + 按字节序排序的 k=v 无分隔拼接 + body + LITE_SALT)`，小写 hex，作为 `signature` query 参数；salt / appid / clientver / UA / kg-rc / kg-thash / kg-rec / kg-rf 等常量与参考一致。
  - 默认参数：`appid=3116, clientver=11440, dfid, mid, uuid, userid, clienttime, token(非空)`；`mid = md5(dfid)` 的十进制 128 位整数表示（`calc_new_mid`），`uuid = md5(dfid + mid)`，每次请求从 `dfid` 重新派生（与参考 transport 一致）。
  - Headers：`User-Agent`、`dfid`、`mid`、`clienttime`、`kg-rc/kg-thash/kg-rec/kg-rf`、`Cookie: userid=…; token=…; vip_type=…; vip_token=…`。
  - 响应提升：成功后把 `data` 提升为根对象并回填 `status` / `error_code`（`promote_data` 对齐参考的 `api_response::parse`）。
  - 未登录（会话缺少 userid/token 或 userid 为 `0`）在发 HTTP 前快速失败，账号页 / toast 提示如何配置。
  - Web 签名（扫码登录）：`md5(WEB_SALT + 按 key 字节序的 k=v 无分隔拼接 + WEB_SALT)`，不包含 body；`dfid` 默认 `-`，`mid`/`uuid` 从 `dfid` 重新派生。
  - V5 签名（播放地址）：在 Default 签名基础上追加 `key = md5(hash + V5_KEY_SALT + appid + mid + userid)`（小写 hash）。
  - 通用传输层 `client.rs`：统一默认参数 / 签名 / headers / Cookie / 响应 `data` 提升（成功 `status=1/200` 且 `error_code=0/缺省` 时把 `data` 提升为根并回填 `status`/`error_code`）。
  - 设备身份补充：匿名请求保持 `dfid = "-"`；随机伪造的 `dfid` 会被上游视为未知设备并返回空播放地址，因此不随机化。

### 验证情况与说明

- 已自动化验证（`tests/vip_kugou.rs` + `src/vip.rs` + `tests/ui_snapshots.rs`）：完整 Mock 领取流程、所有分支（记录失败、领取失败、升级失败、tvip 重试、非 tvip 已领取、跨天）、去重键写入规则、自动 / 手动触发、开关持久化、未登录快速失败、会话文件解析与设备身份派生、签名与响应提升。
- **未做真实账号在线验证**：当前环境没有可用的酷狗账号 token；`KugouVipApi` 的 HTTP 调用路径（`ureq` POST 空 body、真实响应字段）只按参考实现对齐并通过了离线单测。若真实接口字段 / 风控有变，可能需要在 `src/providers/kugou/vip.rs` 微调。
- 扫码登录已接入真实协议并通过离线单测 + 联网测试（生成二维码、未扫码等待态轮询）；扫码确认成功后的真实响应字段（token/userid/vip_type/t1 等）按参考实现容错解析，需用真实账号扫码后端到端确认一次。
- 真实短信/邮箱登录仍未启用（AES/RSA 设备加密协议未移植）；真实账号下的每日 VIP 领取与 VIP 歌曲播放需登录后实测。**不要把会话文件提交到版本库。**
- 参考仓库根目录未声明 LICENSE；按你的要求忽略其 LICENSE 限制，仅做协议层面的独立实现。

---

## 7. Provider / 音频后端接口

```rust
pub trait MusicProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn home(&self) -> ProviderResult<HomeFeed>;
    fn search(&self, req: &SearchRequest) -> ProviderResult<SearchResults>; // 综合/歌曲/歌手/专辑/歌单/歌词
    fn hot_searches(&self) -> ProviderResult<Vec<String>>;
    fn song(&self, id: &SongId) -> ProviderResult<Song>;
    fn resolve_stream(&self, id: &SongId, quality: Quality) -> ProviderResult<StreamInfo>;
    fn lyrics(&self, id: &SongId) -> ProviderResult<RawLyrics>;
    fn cover(&self, reference: &str) -> ProviderResult<CoverImage>;
    fn playlist(&self, id: &PlaylistId) -> ProviderResult<PlaylistDetail>;
    fn album(&self, id: &AlbumId) -> ProviderResult<AlbumDetail>;
    fn artist(&self, id: &ArtistId) -> ProviderResult<ArtistDetail>;
    fn charts(&self) -> ProviderResult<Vec<Chart>>;
    // 目录缓存辅助（默认空实现）
    fn all_songs(&self) -> Vec<Song>; fn all_playlists(&self) -> Vec<Playlist>; /* ... */
}

pub trait AudioBackend: Send {
    fn load(&mut self, source: &str, start_ms: u64, duration_hint: Option<u64>) -> Result<(), String>;
    fn play(&mut self) -> Result<(), String>;
    fn pause(&mut self) -> Result<(), String>;
    fn seek(&mut self, pos_ms: u64) -> Result<(), String>;
    fn set_volume(&mut self, volume: u8, muted: bool) -> Result<(), String>;
    fn set_speed(&mut self, speed: f32) -> Result<(), String>;
    fn stop(&mut self) -> Result<(), String>;
    fn poll(&mut self) -> Vec<AudioEvent>;                  // Started / Position / Buffering / Ended / Error / Spectrum
    fn spectrum(&mut self) -> Option<Vec<f32>> { None }      // None => 不产生频谱；App 依据后端能力决定是否允许开启
}

// AudioCmd 额外包含 ConfigureViz { enabled, fps }：由音频线程按 fps 统一节流
// 调用 backend.spectrum() 并发送 AudioEvent::Spectrum；Mock 与 mpv 后端共用该限帧逻辑。
```

- `MusicProvider` 的调用只出现在 worker 线程（搜索、歌词、封面、音源解析）或启动缓存；`ui*` 与 `player` 不依赖具体 Provider。
- `AudioCmd::{Load, Play, Pause, Seek, SetVolume, SetSpeed, Stop, Shutdown}` 经通道送入音频线程；线程每 16ms 轮询并回调 `AudioEvent`。
- `MockAudioBackend`：`Instant` 时钟、`Ended` 自动触发、确定性 24 段频谱；用于测试与无声演示。
- `MpvBackend`：`mpv --no-video --idle=yes --input-ipc-server=<sock>`；`loadfile <path> replace 0 start=<s>`、`observe_property time-pos/duration/paused-for-cache`、`end-file` 区分 `eof` 与错误；退出时 `quit` + `kill` + 清理 socket。`KGM_MPV_AO=null` 可在无声卡环境完整走 IPC（已实测）；`KGM_MPV_BIN`、`KGM_MPV_EXTRA_ARGS` 可覆盖。

---

## 8. Mock 数据

`assets/mock/library.json`（节选）：

```json
{
  "hot_searches": ["夜航船", "林深", "潮汐", "晚风", "纯音乐", "南方以南", "霓虹"],
  "songs": [
    { "id": "s01", "title": "夜航船", "artist_ids": ["ar1"], "album_id": "al1",
      "duration_ms": 36000, "cover": "covers/s01.png", "source": "mock",
      "qualities": ["standard", "high", "lossless"], "playable": true,
      "tags": ["流行", "民谣"], "track_no": 1, "audio": "audio/s01.ogg",
      "lyric": "lyrics/s01.lrc", "translation": "lyrics/s01.trans.lrc", "instrumental": false }
  ],
  "playlists": [
    { "id": "pl1", "name": "深夜电台", "description": "夜深了，把耳机戴上，让这些歌陪你到天亮。",
      "tags": ["夜晚", "治愈", "民谣"], "cover": "#6d28d9", "emoji": "🌙", "pinned": true,
      "song_ids": ["s01", "s07", "s09", "s06", "s03"] }
  ]
}
```

12 首曲目覆盖的演示场景：

| 歌曲 | 特点 |
|---|---|
| s01 夜航船 | 标准逐行 LRC + 独立英文译文 LRC（`T` 切换） |
| s02 潮汐之间 / s10 逆风信号 | 增强逐字时间戳 `<mm:ss.xx>` → 正在播放页逐字高亮（s02 首句可配合 `DUMP_SEEK_MS=1400` 调试） |
| s03 晚风来信 | 纯音乐 → 「纯音乐，请欣赏」 |
| s04 星际漫游 | 无歌词 → 「暂无歌词」 |
| s05 街角笔记 | 不可播（`playable: false`）→ 立即提示并跳过，不触发重试 |
| s06 南方以南 / s07 雨停之前 | 常规 / 带译文歌词 |
| s08 霓虹回声、s09 凌晨三点 | 常规歌词 |
| s11 坏掉的唱片 | 非法 LRC → 「歌词解析失败」，不影响播放 |
| s12 开往南方以南的… | 超长歌名 + 超长歌词行，验证换行与滚动 |

搜索 `林深`、`潮汐`、`治愈`、`灯塔`、`harbor`（英文译文）可分别命中歌手 / 专辑 / 歌单 / 歌词 / 译文歌词。资源重新生成：`python3 scripts/gen_mock_assets.py`（依赖 PIL、ffmpeg，含 libvorbis）。Mock 音频首次播放时物化到缓存目录，随后直接复用。

---

## 9. 异常与状态机

- **`PlayerState`**：`Idle → Loading → Playing ⇄ Paused`；`Playing → Buffering → Playing`；任意加载 / 播放错误进入重试或 `Error`。
- **音频或音源解析失败**：第一次失败 → toast「正在自动重试」并从原进度重新解析 / 加载；第二次失败 → 标记该队列项失败，toast「已重试，自动跳到下一首」，按当前模式找下一首可播项；全部失败 → `Error`（按 `Space` 重试当前，正在播放页 `l` 下一首）。重试状态由 `retry_attempt` 独立记录，避免 `Loading` 状态导致无限重试（单测覆盖）。
- **不可播（`playable=false` / `Restricted`）**：`on_stream_restricted` 直接跳过，不重试，toast「不可播放：原因，已跳过」；队列全部不可播时停在 `Error`。
- **切歌竞态**：每次装载递增 `load_token`；过期的 `StreamResolved` / `on_stream_failed` 直接忽略。搜索用递增 `req_id` 丢弃旧结果；歌词 / 封面用 `song_id` / `key` 校验。
- **加载超时**：`Loading` 超过 15 秒按错误处理（重试一次后跳过）。
- **列表空状态**：收藏 / 最近播放 / 队列 / 搜索无结果 / 下载管理均有图标 + 文案 + 下一步提示。
- **封面协议与可靠性**：`auto` 检测到 Kitty（`KITTY_WINDOW_ID` / `TERM_PROGRAM=kitty` / `TERM` 含 `kitty`、`ghostty`、`wezterm`）时使用 Kitty 像素图，否则使用 Unicode 半块真实图像（真实 24-bit 色彩，不依赖 `COLORTERM` 探测、不会退化成空白框或纯色块）。可在设置页切换 `auto / kitty / halfblock / tile / ascii / off`，或设置 `cover_protocol = "kitty"` / `KGM_FORCE_KITTY=1` 强制 Kitty。封面加载中保留旧图直到新图解码完成（不闪烁）；Kitty 图片在弹层打开时删除避免透出，关闭后重发；退出 / 尺寸变化由合成器去重或重发。已在真实 kitty 0.51 通过远程控制截图验证 Kitty 大封面与底部缩略图正常显示。
- 日志：`<data_dir>/logs/kgm.log`（`RUST_LOG=debug` 可加详细度），记录启动参数、后端起停、歌词 / 封面失败、持久化失败等；不向 stdout 输出。

---

## 10. 配置

> 界面细节：顶部栏 2 行（含底部分隔线），底部播放条 4 行（分隔线 + 信息 / 进度 / 控制）；点击最上方信息行任意位置都可打开正在播放页（不再仅限最左侧缩略图）。上一首/下一首按钮左右各加 1 格点击区（3 列宽）。终端缩放后 Kitty 封面会由合成器强制失效并重发，不会因缩放消失。歌词悬浮下划线只覆盖歌词文字本身，鼠标移出文字或窗口右侧即消失。

**所有配置都可以直接在 TUI 中修改**：按 `8` 进入「设置」页，按分类编辑并自动保存到 `$XDG_CONFIG_HOME/kugou-tui/config.toml`：

| 分类 | 包含项 |
|---|---|
| 外观与封面 | 封面协议（选项弹窗）、主题模式（选项弹窗：midnight 固定 / 跟随封面整体界面 MD3 取色 + WCAG 校验并缓存 / 16 色终端调色盘 / 256 色终端调色盘）、播放页分栏比例（自适应 35% / 封面优先 44% / 歌词优先 28% / 旧版固定 28–46 列，随窗口动态调整）、侧边栏默认折叠 |
| 下载与存储 | 下载目录（输入弹层，留空默认 `~/音乐/kugou-tui` 或 `XDG_MUSIC_DIR/kugou-tui`，支持 `~`，保存后新下载任务立即使用新目录并更新同名任务路径）、下载内嵌歌词（开关，默认开，把 LRC/译文写入音频标签 MP3 USLT / FLAC·OGG/MP4 标签）、下载内嵌封面（开关，默认开，把专辑封面写入 Front Cover APIC / PICTURE） |
| 导航与交互 | 导航键模式（hjkl / 方向键）、鼠标悬停高亮 |
| 播放与音质 | 播放模式、音量 ±5%、音质（标准/高品/无损，热切换）、倍速、启动时恢复播放 |
| 歌词与可视化 | 双语歌词、歌词偏移 ±100ms、可视化开关/样式/帧率上限 |
| 曲库与在线账号 | 曲库/账号模式（Mock / 酷狗在线，切换自动重启） |
| 云同步 | 立即同步（在线模式同步酷狗云端「我喜欢」+ 歌单；Mock 同步本地目录；自定义 URL 走 HTTP 快照） |
| 每日 VIP | 自动领取、立即领取、账号与 VIP 详情 |
| **桌面集成** | 启用托盘图标（默认关；关闭主窗口继续播放，左键打开首页，右键菜单 继续/暂停、下一首、上一首、设置、退出）、MPRIS 媒体控制（默认开；`org.mpris.MediaPlayer2.kgm`，切换立即生效） |
| **调试（Debug）** | 独立技术分区：音频后端（自动/mpv/Mock）、mpv 路径 / --ao / 额外参数、ffmpeg 路径、酷狗会话文件路径、自定义同步 URL / Bearer 令牌、配置与数据路径（字符串项均为弹层输入） |
| 帮助与退出 | 快捷键与帮助、保存并退出 |

枚举型设置（封面协议、主题模式、导航模式、播放模式、音质、倍速、可视化样式/帧率、曲库模式、音频后端、播放页分栏比例）按 `Enter` 打开选项弹窗（`j/k` 或方向键选择，`Enter` 或鼠标点击应用，`Esc` 取消），不再每次 Enter 循环所有选项；开关型设置（双语歌词、鼠标悬停、恢复播放、可视化开关、自动领取 VIP、侧边栏折叠）仍直接切换。字符串配置项通过输入弹层（`Enter` 保存、`Ctrl+U` 清空、`Esc` 取消）；切换曲库/音频后端或工具路径会自动在进程内重启应用使新配置生效。命令行 `--provider` / `--audio`、环境变量仍兼容（仅作为可选快捷方式 / 未填写配置项时的回退），但不再是必需。

配置文件仍可在需要时手动查看/备份，见 `config.example.toml`（字段带注释）。关键项：

```toml
version = 3
# [ui]
cover_protocol = "auto"     # auto（Kitty 优先，否则半块）| kitty | halfblock | tile | ascii | off
nowplaying_split = "auto"   # auto（动态 35%）| cover（44%）| lyrics（28%）| fixed（旧版 28-46 列）
theme = "midnight"          # midnight | cover | terminal16 | terminal256
follow_cover_theme = false  # 旧配置兼容；theme = "cover" 时同步为 true
nav_mode = "hjkl"           # hjkl | arrows（F2 也可切换）
mouse_hover = true          # 鼠标悬停高亮
# [playback]
mode = "repeat_all"         # sequential | repeat_one | repeat_all | shuffle
# [lyrics]
show_translation = true
offset_ms = 0
# [visualizer]
enabled = false             # 开关（Mock 或 mpv+ffmpeg 可用）
fps = 15                    # 10 / 15 / 20 / 30，由音频线程节流
style = "bars"              # bars | braille | blocks
# [audio]
backend = "auto"            # auto | mpv | mock
# [provider]
kind = "kugou"              # kugou（默认在线）| mock（离线演示）
```
桌面集成关键项（也可在设置页修改）：

```toml
tray_enabled = false   # 托盘图标默认关闭；开启后关闭主窗口继续播放
mpris_enabled = true   # MPRIS 2 默认开启（org.mpris.MediaPlayer2.kgm）
```

配置迁移：v0（无 `version`）→ v1 补 `version` 并把 `[provider].type` 改名为 `kind`；v1 → v2 补齐 `ui.nav_mode = "hjkl"`、`ui.mouse_hover = true`；v2 → v3 将默认曲库切换为在线模式（旧 v2 配置里的旧默认 `mock` 自动迁移为 `kugou`，在 v3 配置里显式选择 `mock` 会被保留）。测试覆盖 v0/v1/v2 迁移、v3 往返与未来版本拒绝。

环境变量（可选备用；均可在设置页配置）：`KGM_FORCE_KITTY=1`（强制 Kitty 封面，用于测试/tmux 透传）、`KGM_MPV_AO`、`KGM_MPV_BIN`、`KGM_MPV_EXTRA_ARGS`、`KGM_FFMPEG_BIN`、`KGM_SYNC_URL` / `KGM_SYNC_TOKEN`（自定义 HTTP 同步端点与 Bearer 令牌）、`KUGOU_SESSION_FILE`、`KUGOU_USERID`、`KUGOU_TOKEN`、`KUGOU_DFID`、`KUGOU_GATEWAY`。设置页填写的值优先于环境变量。

---

## 11. P1 / P2 接口预留与测试清单

### P1 接口预留

- **真实曲库 Provider**：`MusicProvider` 已覆盖搜索 / 歌单 / 专辑 / 歌手 / 流 / 歌词 / 封面；`providers/kugou::{signer,session}` 可直接复用。需要补 `/search/song`、`/play/song`、歌词 KRC（`crypto::decode_lyrics` 参考）等 service 映射。
- **真实登录 / 账户**：`AuthProvider` 可承载 QR（酷狗 / 微信）、手机验证码、邮箱；账户页已有登录入口与 `KugouSession` 会话模型。`onClaimSuccess` 后的资料刷新在 P0 无真实资料接口，留待接入。
- **下载管理**：`DownloadTask` / `DownloadStatus` / `downloads` 表；worker 复用 `resolve_stream` + Range 断点续传 + 临时文件原子 rename；下载页在 `app_rows.rs::downloads_rows` 与 `ui.rs` 中已有接入点。
- **音频缓存 / 预加载**：Mock 已物化并复用；真实 Provider 可在 `resolve_stream` 前查缓存索引。
- **音频可视化**：已落地 FFmpeg PCM tap + `rustfft` FFT + 音频线程限帧（M2）。后续可优化音画同步（用 mpv 的 `time-pos` 校准，当前 tap 独立实时解码，可能有百毫秒级漂移）、为真实远程流直接分析解码器 PCM、增加峰值保持/镜像等样式。
- **逐字歌词**：已实现逐字高亮与 KRC 解码/解析（M2）。后续在真实 Kugou Provider 接入时把 KRC 的 `[language:...]` 翻译/音译变体合并进 `LyricDoc`（当前 KRC 解析保留行级翻译接口，LRC 译文已完整支持）。
- **MPRIS / 媒体键**：已通过 `src/mpris.rs`（`zbus`）实现 `org.mpris.MediaPlayer2.kgm`，支持 `playerctl` 与桌面媒体键；托盘图标通过 `src/tray.rs`（`ksni`）实现。
- **主题系统**：已实现整体界面 Material Design 3 动态取色（CIELAB 色调板 + WCAG 对比度校验）与按封面缓存/上次主题恢复；内置 `midnight`、`cover`、`terminal16`（ANSI 16 色）、`terminal256`（xterm 256 色）四种主题模式。
- **同步 / 社交（P2）**：`SyncProvider` 接口与云端冲突合并策略待设计；当前数据全在本地 SQLite。

### 测试清单（`cargo test`：125 通过 / 1 ignored）

- `tests/lrc.rs`：普通 / 多时间戳 / offset / 译文合并 / 逐字 / 纯音乐 / 无歌词 / 坏时间戳不崩溃 / 内嵌 LRC 样例 / 边界二分。
- `tests/player.rs`：播放暂停往返、seek clamp、音量与静音还原、顺序到末尾、单曲循环自动 vs 手动、列表循环单曲队列回绕、随机遍历全部且上一首一致、错误重试一次后跳下一首、全部失败停在 `Error` 后 `Space` 重试（正在播放页 `l` 下一首）、不可播直接跳过、过期 token 忽略、队列追加 / 下一首插入 / 移动 / 移除当前 / 清空、恢复断点并暂停、缓冲切换、模式循环、加载中位置事件忽略。
- `tests/library.rs`：收藏乐观更新 + 失败回滚、歌单增删改 / 置顶 / 加歌 / 移除与回滚、空名校验、重复加歌、搜索历史去重与回滚、最近播放计数与回滚。
- `tests/persistence.rs`：SQLite 全量往返（含重复歌曲顺序）、迁移幂等、meta、配置默认值与 TOML 往返、v0→v1→v2 迁移、v2 交互项（`nav_mode`/`mouse_hover`/follow_cover_theme）往返、未来版本拒绝、损坏 TOML 报错、保存原子替换。
- `tests/search.rs`：曲库完整性、五类搜索与大小写 / 标签匹配、歌词原文与译文命中、空查询 / 无结果、原始歌词各形态、音频物化与复用、不可播 `Restricted`、一次性网络失败后成功、详情页一致性、封面 PNG 解码。
- `tests/vip_kugou.rs`：未登录快速失败不触网、会话文件解析 / 归一化 / 身份回退、缺失 / 损坏会话提示、领取分支矩阵（记录失败、领取失败、升级失败仍成功、非 tvip 已领取、昨日记录不算今天）。
- `src/vip.rs` 单测：完整流程调用序列、tvip 再次升级、升级失败仍记已领取、查询 / 领取异常、去重键只在成功 / 已领取后推进、自动开关 / 登出 / 换日条件。
- `src/cover.rs` 单测：`auto` 在 Kitty 环境选 Kitty、否则 halfblock，显式 Kitty/Tile/Ascii/Off 生效、JPEG 在线封面自动转 PNG 供 Kitty 传输、Kitty 分片转义格式与单块 `m=0`、合成器去重 / 移动重发 / 清理、半块 / ASCII 尺寸、坏图解码失败、主色簇偏爱高饱和多数色；`src/providers/kugou/cloud.rs` 单测覆盖云端歌单/歌曲解析、hash 校验、同步状态与上传去重；`crypto.rs` 单测覆盖 AES 往返与 RSA PKCS#1 输出。
- `src/theme.rs` 单测：midnight 与 9 种封面主色（黑/白/深蓝/浅黄/红/绿/紫/灰/亮黄）派生的主题全部满足强调色/背景、文字/强调色、强调色2/背景与面板、文字/选中底色 ≥ 4.5:1；确定性；极端对比度计算。
- `src/lyrics.rs`（逐字/KRC 单测）：KRC 编码往返（zlib+XOR+4 字节头+base64）、解析行/逐字时间/offset、`[language:…]` 翻译变体（时间戳/行序/URL-safe base64/非法载荷忽略）、非法输入报错、`word_state` 边界、`marked_chars` 空格与文本不一致回退。
- `src/viz.rs` 单测：440 Hz 正弦峰值落在预期频带、静音/短块保持平坦、多频混合与范围钳制。
- `tests/viz_fps.rs`：同一音频线程下 10 fps 与 30 fps 的 520ms 窗口内 `Spectrum` 事件数量差异（5 帧左右 vs 15 帧左右）。
- `src/providers/kugou/{signer,vip}.rs` 单测：MD5 空串怪癖、`calc_new_mid`、签名手算对照、响应提升与 `op_result`。
- `tests/ui_snapshots.rs`（55 个 `TestBackend` 测试）：80×24 主界面、140 宽屏、小于最小尺寸保护、全部核心页面（80×24 与 140×40）、侧边栏与快捷键导航、搜索端到端与历史、防抖与空结果、播放端到端（封面 / 歌词 / 译文切换 / 可视化不挤压控制 / 键盘 seek / 音量 / 静音 / 暂停 / 自动下一首 / 逐字歌词 / 纯音乐 / 无歌词 / 解析失败 / 不可播跳过）、纯不可播队列进入 `Error`、歌词滚动暂停跟随 + 点击恢复 + 点击歌词跳转、鼠标点击队列按钮与抽屉内播放 / 移动、队列页重排 / 移除 / 清空确认、加入歌单弹层 + 新建并加入 + 二次加入 + 编辑名称与封面表情 + 置顶 + 移出 + 删除、帮助滚动、设置项切换与配置落盘、未登录领取提示、Mock 登录自动领取 / 去重 / 手动再次领取、Kitty 占位计划（仅 Kitty 模式且正在播放可见时生成，弹层时被抑制，宽屏播放条缩略图 2×1，80 列降级）、只读精选歌单保护、缺失详情页；**M1/M2 新增**：`nav_mode` 双模式全上下文语义（列表/搜索/侧边栏/正在播放/播放条/输入态/备用媒体键 `-/=,/.`/`[ ]`/F2 持久化/Shift+h/l ±30s）、侧边栏选中即切页、顶栏 `‹ ›` 点击切页签、底部提示栏各上下文/弹层/两种模式下的动态文案与徽标点击（正在播放页底部为进度条、弹层时恢复提示栏）、新播放器布局（左栏标题/方形边框封面/三按钮居中括号主按钮/四个功能按钮顺序 Like→playmode→+playlist→队列、右栏歌词水平居中且当前行位于垂直中线、底部通栏进度条含粗线/圆滑块/细线并始终位于最后一行）、鼠标悬停（按钮反色、行/侧边栏悬停底色+下划线、同目标不重绘、离开恢复、弹层打开时底层不悬停而弹层按钮悬停、设置关闭后失效、设置项切回）、跟随封面主题（对比度、换封面更新、设置行文案、顶栏用动态 accent2、关闭回 midnight 再开立即生效）、逐字高亮（已唱 accent 前景 / 当前词 accent 背景+contrast 前景+下划线 / 未唱白色）、可视化三种样式（bars 字符、Braille 点阵字符、blocks 色块）与样式/帧率设置落盘；**新增**：右下角译文按钮位置/点击与 `T`/`Y` 快捷键、歌词平滑滚动动画中间帧与结束归位、整体 MD3 动态配色渲染校验（背景/面板/边框按封面着色）、设置页独立「调试（Debug）」分区、设置文本弹层输入与切换曲库/音频后端自动重启标记；**本轮新增**：播放页分栏比例选项弹窗与随窗宽动态缩放（Auto 35% / Cover 44% / Lyrics 28% / Fixed 46 列上限）、歌词悬浮下划线仅覆盖文字且移出文字/右侧即清除、顶部栏 2 行 + 底部播放条 4 行与上一首/下一首点击区左右各加 1 格、枚举设置选项弹窗键盘选择、默认在线模式 v2→v3 迁移、Kitty 窗口缩放后强制重发封面、在线 JPEG 封面转 PNG、弹层打开/关闭与动态主题切换时整屏重绘；弹层左右各额外清理 1 列，避免宽字符被弹层边界截断导致 popup 左边框消失（覆盖 80–96 列宽度回归测试）；主题模式选项弹窗、16/256 色终端调色盘渲染与配置持久化、动态取色按封面缓存与下次启动立即恢复、播放条最上方信息行任意位置点击打开正在播放页；歌单 /「我喜欢的音乐」多选编辑模式（Ctrl+点击/Enter 进入选择模式、选择模式内鼠标点击行/勾选框与 Enter 直接勾选/取消、`[x]` 勾选与按键提示、`Ctrl+A` 全选、`X` 确认移除、`D` 批量下载、`M` 批量加入已有/新建歌单、`Esc` 退出、两种导航模式）；下载页一键继续全部/暂停全部按钮与 R/P 快捷键、12 首全选下载并发上限与排队（UI 保持响应）；首页仅显示每日推荐与最近播放、排行榜/分类浏览 tab 与入口移除、1–8 新映射；每日推荐改为酷狗概念版在线接口（Lite `/everyday_song_recommend`，含 fixture 签名/路径测试与真实联网 ignored 测试）、当日缓存与 Home `r` 刷新；正在播放页 `h/l` 替换 `p/n` 上一首/下一首（两种导航模式、全局 `p/n` 保持、提示与帮助文案）；删除社区/评论/分享/关注模块；搜索页不再自动打开输入框（按 `/` 或点击才编辑）；侧边栏左下角当前/预览歌曲封面（占满侧边栏宽度、无独立外框、水平分界线、最近输入源优先、播放与悬浮同曲正常显示、小界面隐藏、预览不改变主题，确认播放后应用）、封面磁盘缓存与 Kitty 多图 placement；正在播放歌曲列表行整行浅高亮；弹层/主题切换导致整屏重绘时强制重发 Kitty 封面，修复预览歌曲与播放歌曲相同时封面临时消失；自定义下载目录设置（默认用户音乐文件夹/kugou-tui，支持 ~ 展开与留空恢复默认）；下载音频内嵌歌词与封面设置（默认开启，Lofty 写入标签，含 Mock OGG 实测与关闭开关验证）。
- `tests/mpv_smoke.rs`（`#[ignore]`）：真实 mpv 播放 36s OGG、`Position` 推进、暂停，以及 `spectrum()` 经 FFmpeg PCM tap 返回非静音频带（本机 `KGM_MPV_AO=null` 实测 `spectrum_seen=true, max_band≈0.74`）。命令：`KGM_MPV_AO=null cargo test --test mpv_smoke -- --ignored --nocapture`（本机已通过）。
- 手工 / PTY 验证（本次交付前已完成）：80×24 PTY 启动 → 搜索「夜航」→ 播放 → 打开正在播放 → 开启可视化 → 队列抽屉 → 发送 SGR 鼠标移动事件（`\x1b[<35;x;yM`）→ F2 切模式 / 页签切换 → 退出；Mock 与 mpv（`KGM_MPV_AO=null`，同时启动 FFmpeg 频谱 tap）各跑通一次，退出码 0，数据落盘（`recent_plays=1`、`search_history=1`、`playback_state.position_ms≈6031`、无残留 mpv/ffmpeg 进程、Kitty 转义已写入、终端 alt screen 正常恢复）；真实 mpv smoke test 实测 `spectrum_seen=true, max_band≈0.74`。

---

## 12. 已知限制

- **真实酷狗在线曲库 / 登录 / 下载未接入**：`--provider kugou` 在 P0 仅让每日 VIP 走真实接口，曲库仍是 Mock；真实登录入口（扫码 / 短信 / 邮箱）为 P1 占位。真实 VIP 接口未经在线账号实测（见第 6 节）。
- **正在播放页控件取舍**：按最新布局，该页只保留「上一首 / 播放暂停 / 下一首」与「Like / playmode / +playlist / 队列」两排按钮；音量、静音、可视化开关不在该页显示按钮，仍可用键盘（`V`、`M`、音量/进度键）或在主界面播放条操作；歌曲名称下方不显示歌手/专辑文字。
- **提示栏例外**：正在播放页底部是通栏进度条，因此不显示动态提示栏（弹层打开时除外）。
- **歌词垂直对称**：当前行固定在右栏垂直中线，前后句围绕它上下分布；因为原文 + 译文行高不同、首尾句可能没有足够歌词，视觉上不是严格逐行镜像对称。
- **可视化同步与成本**：mpv 的频谱来自独立 ffmpeg 进程（`-re` 实时解码当前文件），与 mpv 实际输出可能有百毫秒级漂移；每次 seek / 变速会重启 ffmpeg tap（短暂空窗）；远程 URL 也交给 ffmpeg 解码。无法启动 ffmpeg 时自动降级关闭。Mock 频谱仍是按播放时间合成的演示数据。
- **Kitty 图片**：支持 Kitty 协议终端（及 Ghostty / WezTerm 等兼容终端）；默认 `auto` 在检测到 Kitty 时使用像素图，否则使用半块真实图像；未实现 tmux 透传、Sixel。显式设置 `cover_protocol = "kitty"` 或 `KGM_FORCE_KITTY=1` 可强制。
- **封面**：Mock 封面 512×512 PNG，仅 Song / Artist 封面；Playlist 封面为持久化的色块 + Emoji（不读取图片文件）。Kitty 图片在弹层打开时被移除，关闭后下一帧重发（不是 alpha 融合淡入）。
- **逐字高亮**对带逐字/KRC 词时间的行生效；普通 LRC 行仍整行高亮。KRC 的 `[language:...]` 翻译变体已支持；音译变体目前与翻译一样写入译文槽位，尚未单独显示；LRC 译文合并按最近时间戳 ≤200ms，非独立双轨滚动。
- **歌词偏移**方向：正值延后、负值提前；`[offset:]` 标签按 LRC 惯例正值提前，两者独立叠加。封面同时缓存于内存与磁盘（`$XDG_CACHE_HOME/kugou-tui/covers/`）；歌词缓存仅保存在内存中。
- **`Enter` 在列表中为激活选中项**（而非切换正在播放）；`Tab` 在所有普通页面均切换正在播放。
- **`↑/↓` 全局调音量**，普通页面列表用 `J/K` 选择。
- 已下载任务保留其创建时的文件路径；修改下载目录只影响之后新建/重新开始的任务。搜索历史最多 30 条、最近播放最多 100 条。
- 真实 Provider 的网络搜索 / 歌词 / 封面均会阻塞 worker 线程，目前只有 Mock Provider；尚无真实网络超时重试的集成测试。
- 退出时若被 `SIGKILL`，可能丢失最近 5 秒进度（`Ctrl+C` / `Esc` 退出 / 正常关闭都会保存）。
- 参考仓库根目录未见 LICENSE 声明；本项目按其要求忽略该限制，仅借鉴协议流程并独立实现，本仓库代码以 MIT 许可发布（见 `LICENSE`）。

---

## 13. 从源码重新生成 / 排查

```bash
# 重新生成 Mock 资源（修改脚本里的歌曲 / 歌词后）
python3 scripts/gen_mock_assets.py
cargo build --release

# 日志：debug 级别可看 provider / 音频细节
RUST_LOG=debug cargo run --release -- --audio mock
tail -f ~/.local/share/kugou-tui/logs/kgm.log

# 无终端 / 无 TTY 调试界面
DUMP_SCREEN=search cargo run --example dump_screens -- 80 24
DUMP_SCREEN=nowplaying DUMP_PROTO=halfblock cargo run --example dump_screens -- 140 30
```

文件对应关系：配置 / 数据目录见 `src/config.rs::Paths`；数据库迁移在 `src/storage.rs::MIGRATIONS`；键位在 `src/app_input.rs` 与 `src/ui_overlay.rs::help_entries`；Provider 接口在 `src/providers/mod.rs`；每日 VIP 在 `src/vip.rs` 与 `src/providers/kugou/vip.rs`。
