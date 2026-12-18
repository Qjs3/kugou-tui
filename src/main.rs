use clap::Parser;
use tracing_subscriber::EnvFilter;

use kugou_tui::cli::Cli;
use kugou_tui::config::{Config, Paths};

fn main() {
    let cli = Cli::parse();
    if let Err(e) = real_main(cli) {
        eprintln!("kgm: {e}");
        std::process::exit(1);
    }
}

fn real_main(cli: Cli) -> Result<(), String> {
    let paths = Paths::resolve(cli.config.as_deref(), cli.data_dir.as_deref());
    let existed = paths.config_file.exists();

    if cli.print_config {
        let mut cfg = Config::load_or_default(&paths.config_file)?;
        cli.apply(&mut cfg);
        println!("# config: {}", paths.config_file.display());
        println!("# data:   {}", paths.data_dir.display());
        println!("# cache:  {}", paths.cache_dir.display());
        print!("{}", cfg.to_toml_string());
        return Ok(());
    }

    // File logging (never stdout: the TUI owns the terminal).
    let _log_guard = init_logging(&paths);

    let mut first_launch = true;
    loop {
        let mut cfg = Config::load_or_default(&paths.config_file)?;
        // Command line overrides apply to the initial launch only. Settings
        // changed inside the TUI are saved to config.toml and take effect on
        // the in-process restart without being overridden again.
        if first_launch {
            cli.apply(&mut cfg);
        }
        if first_launch && !existed {
            // Write a first-run config so users can discover and edit all options.
            let _ = cfg.save(&paths.config_file);
        }

        tracing::info!(
            version = env!("CARGO_PKG_VERSION"),
            config = %paths.config_file.display(),
            data = %paths.data_dir.display(),
            provider = ?cfg.provider.kind,
            audio = ?cfg.audio.backend,
            "kgm starting"
        );

        match kugou_tui::runtime::run(cfg, paths.clone()) {
            Ok(kugou_tui::runtime::RunExit::Quit) => {
                tracing::info!("kgm exited cleanly");
                return Ok(());
            }
            Ok(kugou_tui::runtime::RunExit::Restart) => {
                tracing::info!("kgm restarting with updated config");
                first_launch = false;
                continue;
            }
            Err(e) => {
                tracing::error!("kgm exited with error: {e}");
                return Err(e);
            }
        }
    }
}

fn init_logging(paths: &Paths) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let _ = std::fs::create_dir_all(paths.log_dir());
    let appender = tracing_appender::rolling::never(paths.log_dir(), "kgm.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(non_blocking)
        .with_ansi(false)
        .try_init();
    Some(guard)
}
