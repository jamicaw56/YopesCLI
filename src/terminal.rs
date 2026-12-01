//! Terminal setup: raw mode, the alternate screen, and the RAII guard that
//! restores the terminal on every exit path.

use std::{
    future::Future,
    io::{self, Stdout},
    pin::Pin,
};

use anyhow::{Context, Result};
use crossterm::{
    cursor::Show,
    event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture},
    execute,
    terminal::{
        EnterAlternateScreen, LeaveAlternateScreen, SetTitle, disable_raw_mode, enable_raw_mode,
    },
};
use ratatui::{Terminal, backend::CrosstermBackend};

pub(crate) struct TerminalGuard {
    pub(crate) terminal: Terminal<CrosstermBackend<Stdout>>,
    title: TerminalTitle,
}

/// Cache the displayed title, not the raw session name: different control
/// characters can sanitize to the same title and need no terminal write.
#[derive(Default)]
struct TerminalTitle {
    current: Option<String>,
    /// Reused while comparing, so an unchanged title costs no allocation.
    safe: String,
    display: String,
}

impl TerminalTitle {
    fn sync(
        &mut self,
        session_title: &str,
        set_title: impl FnOnce(&str) -> io::Result<()>,
    ) -> io::Result<()> {
        // OSC title sequences must never contain terminal control characters,
        // including ESC, BEL, and the C1 controls from loaded session files.
        self.safe.clear();
        self.safe
            .extend(session_title.chars().filter(|ch| !ch.is_control()));
        let name = self.safe.trim();
        self.display.clear();
        self.display.push_str("YP / ");
        self.display
            .push_str(if name.is_empty() { "New session" } else { name });
        if self.current.as_deref() != Some(self.display.as_str()) {
            set_title(&self.display)?;
            self.current = Some(self.display.clone());
        }
        Ok(())
    }
}

/// The teardown every exit path shares: mouse, paste, alternate screen, cursor.
fn restore_terminal(writer: &mut impl io::Write) -> io::Result<()> {
    execute!(
        writer,
        DisableMouseCapture,
        DisableBracketedPaste,
        LeaveAlternateScreen,
        Show
    )
}

pub(crate) fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = restore_terminal(&mut io::stdout());
        default_hook(info);
    }));
}

impl TerminalGuard {
    pub(crate) fn new() -> Result<Self> {
        enable_raw_mode().context("enabling terminal raw mode")?;
        let mut stdout = io::stdout();
        if let Err(error) = execute!(
            stdout,
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableMouseCapture,
            Show
        ) {
            let _ = disable_raw_mode();
            let _ = restore_terminal(&mut stdout);
            return Err(error).context("initializing terminal");
        }
        let backend = CrosstermBackend::new(stdout);
        match Terminal::new(backend) {
            Ok(terminal) => Ok(Self {
                terminal,
                title: TerminalTitle::default(),
            }),
            Err(error) => {
                let _ = disable_raw_mode();
                let _ = restore_terminal(&mut io::stdout());
                Err(error).context("creating terminal")
            }
        }
    }

    pub(crate) fn sync_title(&mut self, session_title: &str) -> io::Result<()> {
        self.title.sync(session_title, |title| {
            execute!(self.terminal.backend_mut(), SetTitle(title))
        })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = restore_terminal(self.terminal.backend_mut());
        let _ = self.terminal.show_cursor();
    }
}

/// Resolves when the user interrupts. Works on every platform, including when
/// the key event itself is swallowed.
pub(crate) fn ctrl_c_interrupt() -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async {
        let _ = tokio::signal::ctrl_c().await;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_title_tracks_session_changes_without_redundant_writes() {
        let mut title = TerminalTitle::default();
        let mut writes = Vec::new();
        for name in [
            "New session",
            "New session",
            "First message",
            "Renamed session",
            "Other tab",
            "Renamed session",
            "Renamed session",
        ] {
            title
                .sync(name, |value| {
                    writes.push(value.to_owned());
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(
            writes,
            [
                "YP / New session",
                "YP / First message",
                "YP / Renamed session",
                "YP / Other tab",
                "YP / Renamed session",
            ]
        );
    }

    #[test]
    fn terminal_title_removes_controls_and_preserves_unicode() {
        let mut title = TerminalTitle::default();
        title
            .sync(
                "  \0\x07\x1b\r\n\t\u{7f}\u{85}\u{9b}\u{9c}修正 café 🦀  ",
                |value| {
                    assert_eq!(value, "YP / 修正 café 🦀");
                    assert!(!value.chars().any(char::is_control));
                    Ok(())
                },
            )
            .unwrap();
        title
            .sync("修正 café 🦀", |_| {
                panic!("unchanged title was written")
            })
            .unwrap();
    }

    #[test]
    fn terminal_title_uses_new_session_for_empty_names() {
        let mut title = TerminalTitle::default();
        title
            .sync(" \n\x1b\x07\0\t ", |value| {
                assert_eq!(value, "YP / New session");
                Ok(())
            })
            .unwrap();
        title
            .sync("", |_| panic!("unchanged fallback was written"))
            .unwrap();
    }

    #[test]
    fn terminal_title_retries_after_a_failed_write() {
        let mut title = TerminalTitle::default();
        let error = title
            .sync("Retry", |_| Err(io::Error::other("title write failed")))
            .unwrap_err();
        assert_eq!(error.to_string(), "title write failed");
        assert!(title.current.is_none());
        title
            .sync("Retry", |value| {
                assert_eq!(value, "YP / Retry");
                Ok(())
            })
            .unwrap();
        title
            .sync("Retry", |_| panic!("successful title was written again"))
            .unwrap();
    }
}
