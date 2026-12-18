//! Command line arguments.

use std::path::PathBuf;

use clap::{Parser, ValueEnum};

use crate::config::{AudioBackendKind, Config, ProviderKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ProviderArg {
    /// Offline demo library + deterministic Mock daily-VIP API
    Mock,
    /// Real online Kugou library/login/cloud (can also be selected in TUI Settings)
    Kugou,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AudioArg {
    /// Use mpv when available, otherwise silent Mock backend
    Auto,
    /// Force mpv
    Mpv,
    /// Force the silent, clock-driven Mock backend
    Mock,
}

#[derive(Debug, Parser)]
#[command(
    name = "kgm",
    version,
    about = "酷狗音乐概念版 TUI 客户端（离线 Mock / 酷狗在线 / Kitty 封面 / 云端歌单与喜欢）",
    long_about = None
)]
pub struct Cli {
    /// Config file (TOML). Defaults to $XDG_CONFIG_HOME/kugou-tui/config.toml
    #[arg(long)]
    pub config: Option<PathBuf>,

    /// Data directory (data.db, logs, kugou_session.json).
    #[arg(long)]
    pub data_dir: Option<PathBuf>,

    /// Override provider.kind from config.
    #[arg(long, value_enum)]
    pub provider: Option<ProviderArg>,

    /// Override audio.backend from config.
    #[arg(long, value_enum)]
    pub audio: Option<AudioArg>,

    /// Print effective configuration and paths, then exit.
    #[arg(long)]
    pub print_config: bool,
}

impl Cli {
    pub fn apply(&self, cfg: &mut Config) {
        if let Some(p) = self.provider {
            cfg.provider.kind = match p {
                ProviderArg::Mock => ProviderKind::Mock,
                ProviderArg::Kugou => ProviderKind::Kugou,
            };
        }
        if let Some(a) = self.audio {
            cfg.audio.backend = match a {
                AudioArg::Auto => AudioBackendKind::Auto,
                AudioArg::Mpv => AudioBackendKind::Mpv,
                AudioArg::Mock => AudioBackendKind::Mock,
            };
        }
    }
}
