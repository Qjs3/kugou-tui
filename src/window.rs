//! Best-effort control of the enclosing terminal window.
//!
//! The packaged desktop entry launches kgm inside kitty with a private
//! remote-control socket (`allow_remote_control=socket`). When the tray icon
//! is enabled, "close main window" hides that kitty OS window while the kgm
//! process keeps playing; clicking the tray icon shows/focuses it again.
//! Plain terminals simply report `hide()` failure and the runtime falls back to
//! a headless background mode.

use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
struct KittyRemote {
    listen_on: String,
    window_id: String,
}

impl KittyRemote {
    fn detect() -> Option<Self> {
        let listen_on = std::env::var("KITTY_LISTEN_ON").ok()?;
        let window_id = std::env::var("KITTY_WINDOW_ID").ok()?;
        if listen_on.trim().is_empty() || window_id.trim().is_empty() {
            return None;
        }
        Some(Self { listen_on, window_id })
    }

    fn run(&self, args: &[&str]) -> bool {
        let status = Command::new("kitten")
            .arg("@")
            .arg("--to")
            .arg(&self.listen_on)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match status {
            Ok(s) => s.success(),
            Err(e) => {
                tracing::debug!("kitten remote command failed: {e}");
                false
            }
        }
    }

    fn hide(&self) -> bool {
        let target = format!("id:{}", self.window_id);
        self.run(&["resize-os-window", "--action=hide", "--match", &target])
    }

    fn show(&self) -> bool {
        let target = format!("id:{}", self.window_id);
        // `show` un-hides the OS window; `focus-window` activates its tab and
        // asks the compositor to focus the window.
        let shown = self.run(&["resize-os-window", "--action=show", "--match", &target]);
        let focused = self.run(&["focus-window", "--match", &target]);
        shown || focused
    }
}

#[derive(Debug, Clone)]
pub struct WindowController {
    kitty: Option<KittyRemote>,
}

impl WindowController {
    pub fn detect() -> Self {
        Self { kitty: KittyRemote::detect() }
    }

    /// True when kitty remote control is configured for this process.
    pub fn can_hide(&self) -> bool {
        self.kitty.is_some()
    }

    /// Hide the enclosing kitty window. Returns false when unsupported/failed.
    pub fn hide(&self) -> bool {
        match &self.kitty {
            Some(remote) => remote.hide(),
            None => false,
        }
    }

    /// Show and focus the enclosing kitty window.
    pub fn show(&self) -> bool {
        match &self.kitty {
            Some(remote) => remote.show(),
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kitty_remote_from_parts() {
        let remote = KittyRemote { listen_on: "unix:@kgm-1".into(), window_id: "7".into() };
        assert_eq!(remote.listen_on, "unix:@kgm-1");
        assert_eq!(remote.window_id, "7");
    }

    #[test]
    fn controller_without_kitty_is_noop() {
        let c = WindowController { kitty: None };
        assert!(!c.can_hide());
        assert!(!c.hide());
        assert!(!c.show());
    }
}
