//! 酷狗音乐概念版 TUI 客户端（kgm）.
//!
//! The crate is split into a UI-agnostic core (`domain`, `providers`, `player`,
//! `audio`, `storage`, `library`, `lyrics`, `vip`, `cover`, `config`) and the
//! TUI layer (`app`, `ui*`, `runtime`). Core modules are unit-tested without a
//! terminal; the full app can be rendered into ratatui's `TestBackend`.

pub mod app;
pub mod auth;
pub mod app_input;
pub mod app_rows;
pub mod audio;
pub mod cli;
pub mod config;
pub mod cover;
pub mod domain;
pub mod download;
pub mod embed;
pub mod library;
pub mod lyrics;
pub mod media_controls;
pub mod mpris;
pub mod player;
pub mod providers;
pub mod runtime;
pub mod storage;
pub mod sync;
pub mod theme;
pub mod tray;
pub mod ui;
pub mod ui_hints;
pub mod ui_nowplaying;
pub mod ui_overlay;
pub mod vip;
pub mod viz;
pub mod window;
