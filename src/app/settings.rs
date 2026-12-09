//! The `/settings` popup: one row per user-facing setting, changed with the
//! arrow keys so no command name or key has to be remembered.
//!
//! The rows drive the same setters the rest of the app uses, so a value
//! changed here and a value changed by a typed command never disagree, and
//! the result is saved and reported the same way.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SettingRow {
    /// The `/set` key this row drives.
    pub key: &'static str,
    pub label: &'static str,
    /// Set when Enter opens a page of its own instead of changing a value:
    /// the rows that cannot be read at a glance get a screen of their own.
    pub page: Option<SettingsPage>,
}

/// A settings page: a handful of related rows on their own screen, reached
/// with Enter from `/settings` and left with Esc.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SettingsPage {
    Appearance,
    Connection,
}

impl SettingsPage {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Connection => "Connection",
        }
    }

    /// The rows the page lists, in order.
    pub(crate) fn rows(self) -> &'static [SettingRow] {
        match self {
            Self::Appearance => &APPEARANCE_ROWS,
            Self::Connection => &CONNECTION_ROWS,
        }
    }
}

/// The top level: the settings that are one word long, then the pages whose
/// values need room to be read or a screen of their own.
pub(crate) const SETTING_ROWS: [SettingRow; 9] = [
    SettingRow {
        key: "tools",
        label: "Permission",
        page: None,
    },
    SettingRow {
        key: "mode",
        label: "Session mode",
        page: None,
    },
    SettingRow {
        key: "effort",
        label: "Reasoning effort",
        page: None,
    },
    SettingRow {
        key: "compact",
        label: "Auto compact",
        page: None,
    },
    SettingRow {
        key: "diff",
        label: "Diff view",
        page: None,
    },
    SettingRow {
        key: "discord",
        label: "Discord presence",
        page: None,
    },
    SettingRow {
        key: "music",
        label: "Music player",
        page: None,
    },
    SettingRow {
        key: "page:appearance",
        label: "Appearance",
        page: Some(SettingsPage::Appearance),
    },
    SettingRow {
        key: "page:connection",
        label: "Connection",
        page: Some(SettingsPage::Connection),
    },
];

/// How the interface looks: the theme, the colors painted over it, the frame
/// shape and how much of a frame is allowed to move.
const APPEARANCE_ROWS: [SettingRow; 4] = [
    SettingRow {
        key: "theme",
        label: "Theme",
        page: None,
    },
    // Enter on this row opens the color editor: a palette is a set of names,
    // the editor is where each one is repainted.
    SettingRow {
        key: "customize",
        label: "Customize colors",
        page: None,
    },
    SettingRow {
        key: "border",
        label: "Frame style",
        page: None,
    },
    // The governor picks the decoration level on its own; this pins it.
    SettingRow {
        key: "motion",
        label: "Animation",
        page: None,
    },
];

/// How chat and image requests go out: a URL, a proxy URL, a certificate path
/// and a header line are all long enough that listing them beside the
/// one-word settings would crowd the top level out.
const CONNECTION_ROWS: [SettingRow; 6] = [
    // A URL cannot be cycled with an arrow: Enter on this row opens the
    // command in the composer so the endpoint is typed, not guessed.
    SettingRow {
        key: "chat-endpoint",
        label: "Chat endpoint",
        page: None,
    },
    SettingRow {
        key: "image-endpoint",
        label: "Image endpoint",
        page: None,
    },
    SettingRow {
        key: "http2",
        label: "HTTP/2",
        page: None,
    },
    SettingRow {
        key: "proxy",
        label: "Proxy",
        page: None,
    },
    SettingRow {
        key: "ca",
        label: "Custom CA",
        page: None,
    },
    SettingRow {
        key: "header",
        label: "Extra headers",
        page: None,
    },
];

/// Every row of every page, so a test can name a setting and find where it
/// sits instead of hard-coding the position.
#[cfg(test)]
pub(crate) fn all_rows() -> impl Iterator<Item = &'static SettingRow> {
    SETTING_ROWS
        .iter()
        .chain(APPEARANCE_ROWS.iter())
        .chain(CONNECTION_ROWS.iter())
}

/// The values a row cycles through, in order.
///
/// `tools` leaves `dangerous` out on purpose: that mode stays reachable by
/// `/set tools dangerous` only, never from a key that sits next to the ones
/// people press all day.
fn choices(key: &str) -> Vec<&'static str> {
    match key {
        "tools" => vec!["on", "yolo", "ask", "off"],
        "mode" => vec!["build", "plan", "chat"],
        "theme" => crate::theme::list(),
        "motion" => crate::perf::motion_choices().to_vec(),
        "border" => crate::theme::BORDER_NAMES.to_vec(),
        "effort" => vec!["off", "low", "medium", "high", "max"],
        "compact" => vec!["on", "off"],
        "http2" => vec!["on", "off"],
        "diff" => vec!["side-by-side", "unified"],
        // Two states: `on` is the shared application, or the user's own id
        // when `/set discord <id>` set one.
        "discord" => vec!["off", "on"],
        "music" => vec!["off", "on"],
        _ => Vec::new(),
    }
}

impl App {
    /// `/settings`: open the popup on the first row.
    pub(crate) fn open_settings(&mut self) {
        if self.approval.is_some() {
            self.info("Approve or deny the pending tool first.");
            return;
        }
        if self.connect.is_some() {
            self.info("Finish the provider dialog first.");
            return;
        }
        self.settings_open = true;
        self.settings_page = None;
        self.settings_return = 0;
        self.settings_index = 0;
        self.palette_hidden = true;
    }

    /// The value a row shows, read from the live state rather than a copy.
    pub(crate) fn setting_value(&self, key: &str) -> String {
        match key {
            "tools" => self.tools_mode.label().to_owned(),
            "mode" => self.mode.label().to_owned(),
            "theme" => crate::theme::current_name().to_owned(),
            "customize" => {
                let count = crate::theme::custom_map().len();
                if count == 0 {
                    "palette".to_owned()
                } else {
                    format!("{count} custom")
                }
            }
            "motion" => crate::perf::pin_name().to_owned(),
            "border" => crate::theme::border_name().to_owned(),
            "effort" => self
                .backend
                .reasoning_effort()
                .unwrap_or("default")
                .to_owned(),
            "compact" => if self.auto_compact { "on" } else { "off" }.to_owned(),
            "diff" => if self.diff_sides {
                "side-by-side"
            } else {
                "unified"
            }
            .to_owned(),
            "discord" => if self.discord_client_id.is_some() {
                "on"
            } else {
                "off"
            }
            .to_owned(),
            "music" => if self.music_enabled { "on" } else { "off" }.to_owned(),
            "chat-endpoint" => self
                .backend
                .chat_url()
                .unwrap_or("provider default")
                .to_owned(),
            "image-endpoint" => self
                .backend
                .image_url()
                .unwrap_or("provider default")
                .to_owned(),
            "http2" => if config::load_network(&self.config_path).http2 {
                "on"
            } else {
                "off"
            }
            .to_owned(),
            "proxy" => config::load_network(&self.config_path)
                .proxy
                .unwrap_or_else(|| "env".to_owned()),
            "ca" => config::load_network(&self.config_path)
                .ca_bundle
                .unwrap_or_else(|| "off".to_owned()),
            "header" => {
                let count = config::load_network(&self.config_path).headers.len();
                if count == 0 {
                    "none".to_owned()
                } else {
                    format!("{count} set")
                }
            }
            // A page row has no value of its own: the arrow beside it says
            // that Enter goes somewhere.
            _ => String::new(),
        }
    }

    /// Move one row's value forward or back, applying and saving it exactly
    /// as the matching `/set` command would.
    pub(crate) fn cycle_setting(&mut self, index: usize, forward: bool) {
        let rows = self.settings_rows();
        let Some(row) = rows.get(index).copied() else {
            return;
        };
        let choices = choices(row.key);
        if choices.is_empty() {
            return;
        }
        let current = self.setting_value(row.key);
        // "default" is the effort row's word for "no value set": it sits on
        // the off position, so the first Right press steps past it.
        let position = choices
            .iter()
            .position(|choice| choice.eq_ignore_ascii_case(&current))
            .or_else(|| (current == "default").then_some(0));
        let next = match position {
            Some(position) if forward => (position + 1) % choices.len(),
            Some(position) => (position + choices.len() - 1) % choices.len(),
            // An unknown value starts the cycle at the first choice.
            None => 0,
        };
        let value = choices[next].to_owned();
        match row.key {
            "tools" => self.set_tools_mode(&value),
            "mode" => {
                self.mode = match value.as_str() {
                    "plan" => Mode::Plan,
                    "chat" => Mode::Chat,
                    _ => Mode::Build,
                };
                self.info(format!(
                    "Mode: {} — Tab again to cycle build · plan · chat",
                    self.mode.label()
                ));
            }
            "theme" => self.set_theme(&value),
            "border" => {
                if crate::theme::set_border(&value) {
                    if let Err(error) = config::save_border(&self.config_path, &value) {
                        self.error(format!("Could not save the frame style: {error:#}"));
                    }
                }
                self.info(format!("Frame style: {}", crate::theme::border_name()));
            }
            "motion" => {
                crate::perf::pin_by_name(&value);
                if let Err(error) = config::save_motion(&self.config_path, crate::perf::pin_name())
                {
                    self.error(format!("Could not save the animation level: {error:#}"));
                }
                self.info(format!(
                    "Animation: {} · auto lets the frame cost decide",
                    crate::perf::pin_name()
                ));
            }
            "effort" => self.set_effort(&value),
            "compact" => {
                self.set_compact(&value);
            }
            "diff" => {
                let sides = value == "side-by-side";
                if sides != self.diff_sides {
                    self.toggle_diff_view();
                }
                self.info(format!(
                    "Diff view: {}",
                    if self.diff_sides {
                        "side-by-side"
                    } else {
                        "unified"
                    }
                ));
            }
            "discord" => self.set_discord(&value),
            "music" => self.set_music(&value),
            "http2" => self.set_http2(&value),
            _ => {}
        }
    }

    /// The rows the settings popup is showing: the top level, or the page the
    /// user stepped into.
    pub(crate) fn settings_rows(&self) -> &'static [SettingRow] {
        match self.settings_page {
            Some(page) => page.rows(),
            None => &SETTING_ROWS,
        }
    }

    /// Step into the page a row opens, with the selection on its first row.
    pub(crate) fn open_settings_page(&mut self, page: SettingsPage) {
        self.settings_return = self.settings_index;
        self.settings_page = Some(page);
        self.settings_index = 0;
    }

    /// Esc out of a page back to the top level, on the row that opened it;
    /// `false` when already there.
    pub(crate) fn back_out_of_settings_page(&mut self) -> bool {
        let was_open = self.settings_page.is_some();
        if was_open {
            self.settings_page = None;
            self.settings_index = self.settings_return;
        }
        was_open
    }

    /// `/settings` → Customize: the full-screen color editor. The overrides in
    /// place are remembered so Esc can put the palette back, and whether the
    /// settings popup was up so closing the editor returns to it.
    pub(crate) fn open_customize(&mut self) {
        self.customize_before = crate::theme::CUSTOM_ROLES
            .iter()
            .map(|role| crate::theme::custom(role))
            .collect();
        self.customize_reopen = std::mem::take(&mut self.settings_open);
        self.customize_open = true;
        self.customize_index = 0;
    }

    /// Leave the color editor, back on the screen it was opened from: the
    /// settings popup (on the page it was showing), or the conversation.
    fn close_customize(&mut self) {
        self.customize_open = false;
        if std::mem::take(&mut self.customize_reopen) {
            self.settings_open = true;
        }
    }

    /// Put every override back the way it was when the editor opened.
    fn revert_customize(&mut self) {
        let before = std::mem::take(&mut self.customize_before);
        for (role, color) in crate::theme::CUSTOM_ROLES.iter().zip(before) {
            match color {
                Some(color) => crate::theme::set_custom(role, color),
                None => crate::theme::clear_custom(role),
            }
        }
    }

    /// Keep the colors and write them to the config.
    fn save_customize(&mut self) {
        self.customize_before.clear();
        self.close_customize();
        let colors = crate::theme::custom_map();
        match config::save_custom_theme(&self.config_path, &colors) {
            Ok(()) => self.info(format!(
                "Colors saved: {} role{} customized",
                colors.len(),
                if colors.len() == 1 { "" } else { "s" }
            )),
            Err(error) => self.error(format!("Could not save the colors: {error:#}")),
        }
    }

    /// Keys while the color editor is open: it owns the keyboard until it
    /// closes, the way the popup it was opened from did.
    pub(crate) fn handle_customize_key(&mut self, key: KeyEvent) -> Action {
        let count = crate::theme::CUSTOM_ROLES.len();
        let index = self.customize_index.min(count - 1);
        let role = crate::theme::CUSTOM_ROLES[index];
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'Q') => {
                self.revert_customize();
                self.close_customize();
            }
            KeyCode::Enter => self.save_customize(),
            KeyCode::Up | KeyCode::BackTab => {
                self.customize_index = (index + count - 1) % count;
            }
            KeyCode::Down | KeyCode::Tab => {
                self.customize_index = (index + 1) % count;
            }
            // Left/Right walk the hue, Shift+Left/Right lift or sink the
            // lightness: two axes, no color picker to type into.
            KeyCode::Left | KeyCode::Right => {
                let forward = key.code == KeyCode::Right;
                let step = if forward { 1.0 } else { -1.0 };
                let base = crate::theme::custom(role)
                    .unwrap_or_else(|| crate::theme::editable(crate::theme::role_color(role)));
                let shifted = if key.modifiers.contains(KeyModifiers::SHIFT) {
                    crate::theme::adjust(base, 0.0, step * 0.05)
                } else {
                    crate::theme::adjust(base, step * 12.0, 0.0)
                };
                crate::theme::set_custom(role, shifted);
            }
            // `r` drops the override on this row, so the palette's own color
            // comes back without re-opening the editor.
            KeyCode::Char('r' | 'R') => crate::theme::clear_custom(role),
            _ => {}
        }
        Action::None
    }

    /// Keys while the popup is open: it owns the keyboard until it closes.
    pub(crate) fn handle_settings_key(&mut self, key: KeyEvent) -> Action {
        let rows = self.settings_rows();
        let count = rows.len();
        match key.code {
            KeyCode::Enter => {
                let row = rows.get(self.settings_index).copied();
                if let Some(page) = row.and_then(|row| row.page) {
                    self.open_settings_page(page);
                    return Action::None;
                }
                if row.is_some_and(|row| row.key == "customize") {
                    self.open_customize();
                    return Action::None;
                }
                // A text value opens its own command: the endpoint, the proxy
                // URL, the certificate path, the header line.
                let prefix = match row.map(|row| row.key) {
                    Some("chat-endpoint") => Some("/set chat-endpoint "),
                    Some("image-endpoint") => Some("/set image-endpoint "),
                    Some("proxy") => Some("/set proxy "),
                    Some("ca") => Some("/set ca "),
                    Some("header") => Some("/set header "),
                    _ => None,
                };
                if let Some(prefix) = prefix {
                    self.input.set(prefix.to_owned());
                }
                self.settings_open = false;
                self.settings_page = None;
            }
            // Esc steps out of a page first, so leaving a page does not also
            // throw away the reader's place in the list they came from.
            KeyCode::Esc | KeyCode::Char('q' | 'Q') => {
                if !self.back_out_of_settings_page() {
                    self.settings_open = false;
                }
            }
            KeyCode::Up | KeyCode::BackTab => {
                self.settings_index = (self.settings_index + count - 1) % count.max(1);
            }
            KeyCode::Down | KeyCode::Tab => {
                self.settings_index = (self.settings_index + 1) % count.max(1);
            }
            KeyCode::Left => self.cycle_setting(self.settings_index, false),
            KeyCode::Right => self.cycle_setting(self.settings_index, true),
            _ => {}
        }
        Action::None
    }
}

#[cfg(test)]
mod tests {
    use super::{SETTING_ROWS, all_rows};
    use crate::app::ToolsMode;
    use crate::app::turn::tests::test_app;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn press(app: &mut crate::app::App, code: KeyCode) {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    /// Move the popup onto the row driving a `/set` key, stepping into the
    /// page that holds it. A test names the setting instead of hard-coding
    /// where it sits.
    fn select(app: &mut crate::app::App, key: &str) {
        let top = SETTING_ROWS.iter().position(|row| row.key == key);
        let (page, index) = match top {
            Some(index) => (None, index),
            None => {
                let page = all_rows()
                    .filter_map(|row| row.page)
                    .find(|page| page.rows().iter().any(|row| row.key == key))
                    .expect("a page holds the row");
                let index = page
                    .rows()
                    .iter()
                    .position(|row| row.key == key)
                    .expect("row on its page");
                (Some(page), index)
            }
        };
        app.settings_page = page;
        app.settings_index = index;
    }

    /// The top-level position of the row that opens a page.
    fn page_row(page: super::SettingsPage) -> usize {
        SETTING_ROWS
            .iter()
            .position(|row| row.page == Some(page))
            .expect("page row")
    }

    #[test]
    fn every_row_shows_a_value_and_cycles_it() {
        let _guard = crate::theme::lock();
        // Every row saves through the config, so give the app a real path.
        let dir = crate::temp::unique_dir("yopes-settings-rows");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        // The theme, frame-style and animation rows change process-wide (or
        // thread-wide) switches: put them back, so a case that runs next on
        // this thread draws the screen it expects.
        let theme = crate::theme::current_name();
        let border = crate::theme::border_name();
        let motion = crate::perf::pin_name();
        app.command("/settings");
        for setting in all_rows() {
            // A page row carries no value of its own: Enter opens it, and its
            // own test covers that.
            if setting.page.is_some() {
                assert!(app.setting_value(setting.key).is_empty());
                continue;
            }
            assert!(
                !app.setting_value(setting.key).is_empty(),
                "{} shows no value",
                setting.key
            );
            // A free-text row (an endpoint) cycles nothing: Enter opens the
            // command instead, which its own test covers.
            if super::choices(setting.key).is_empty() {
                continue;
            }
            let before = app.setting_value(setting.key);
            select(&mut app, setting.key);
            press(&mut app, KeyCode::Right);
            assert_ne!(
                app.setting_value(setting.key),
                before,
                "{} did not cycle",
                setting.key
            );
        }
        let _ = std::fs::remove_dir_all(dir);
        // The theme, frame-style and animation rows move switches a later case
        // on this thread would otherwise inherit: put them back.
        let _ = crate::theme::set(theme);
        let _ = crate::theme::set_border(border);
        crate::perf::pin_by_name(motion);
    }

    #[test]
    fn the_discord_row_starts_on_the_shared_application_and_cycles_off_and_on() {
        let _guard = crate::theme::lock();
        let dir = crate::temp::unique_dir("yopes-discord-setting");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        // A fresh config uses the shared application: nothing to set up first.
        assert_eq!(app.setting_value("discord"), "on");
        app.command("/settings");
        select(&mut app, "discord");
        press(&mut app, KeyCode::Right);
        assert_eq!(app.setting_value("discord"), "off");
        press(&mut app, KeyCode::Right);
        assert_eq!(app.setting_value("discord"), "on");
        assert_eq!(
            app.discord_client_id.as_deref(),
            Some(crate::discord::SHARED_CLIENT_ID)
        );
        // A user's own application id wins over the shared one.
        app.command("/set discord 123456789012345678");
        assert_eq!(app.discord_client_id.as_deref(), Some("123456789012345678"));
        app.command("/set discord off");
        assert_eq!(app.setting_value("discord"), "off");
        // Switching back on keeps the own application, not the shared one.
        app.command("/set discord on");
        assert_eq!(app.discord_client_id.as_deref(), Some("123456789012345678"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The Customize row opens the color editor, an arrow press repaints a
    /// role, Esc puts the palette back and Enter writes the override to disk.
    #[test]
    fn the_customize_row_opens_the_color_editor_and_saves_it() {
        let _guard = crate::theme::lock();
        use ratatui::style::Color;

        let dir = crate::temp::unique_dir("yopes-customize");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        let before = crate::theme::role_color("accent");
        app.command("/settings");
        select(&mut app, "customize");
        press(&mut app, KeyCode::Enter);
        assert!(app.customize_open);
        assert!(!app.settings_open);
        press(&mut app, KeyCode::Right);
        let edited = crate::theme::role_color("accent");
        assert_ne!(edited, before, "the accent did not move");
        // Esc is the way out without keeping the change.
        press(&mut app, KeyCode::Esc);
        assert!(!app.customize_open);
        assert_eq!(crate::theme::role_color("accent"), before);

        app.command("/settings");
        select(&mut app, "customize");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Right);
        let edited = crate::theme::role_color("accent");
        press(&mut app, KeyCode::Enter);
        assert!(!app.customize_open);
        let saved = crate::config::load_custom_theme(&app.config_path);
        let expected = match edited {
            Color::Rgb(r, g, b) => [r, g, b],
            other => panic!("the override is not rgb: {other:?}"),
        };
        assert_eq!(saved.get("accent"), Some(&expected));
        // `r` drops the override on the selected row.
        app.command("/settings");
        select(&mut app, "customize");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('r'));
        assert_eq!(crate::theme::role_color("accent"), before);

        crate::theme::load_custom(&std::collections::BTreeMap::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The network rows drive `/set`: HTTP/2 cycles, the text rows open their
    /// command, and a saved value is what the row and the next client read.
    #[test]
    fn the_network_rows_save_their_settings() {
        let _guard = crate::theme::lock();
        let dir = crate::temp::unique_dir("yopes-network-settings");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        app.command("/settings");
        // HTTP/2 starts on and steps to off, and the file says so.
        select(&mut app, "http2");
        assert_eq!(app.setting_value("http2"), "on");
        press(&mut app, KeyCode::Right);
        assert_eq!(app.setting_value("http2"), "off");
        assert!(!crate::config::load_network(&app.config_path).http2);

        // Proxy: saved, shown, and cleared back to the environment.
        app.command("/set proxy http://127.0.0.1:8080");
        assert_eq!(app.setting_value("proxy"), "http://127.0.0.1:8080");
        assert_eq!(
            crate::config::load_network(&app.config_path)
                .proxy
                .as_deref(),
            Some("http://127.0.0.1:8080")
        );
        app.command("/set proxy off");
        assert_eq!(app.setting_value("proxy"), "env");
        // A value that is not a URL is refused instead of saved.
        app.command("/set proxy 127.0.0.1:8080");
        assert_eq!(app.setting_value("proxy"), "env");

        // Custom CA: a path that does not exist is refused, a real bundle is
        // accepted and loaded.
        app.command("/set ca missing.pem");
        assert_eq!(app.setting_value("ca"), "off");
        let bundle =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/extra-root.crt");
        app.command(&format!("/set ca {}", bundle.display()));
        assert_eq!(app.setting_value("ca"), bundle.display().to_string());
        app.command("/set ca off");
        assert_eq!(app.setting_value("ca"), "off");

        // Headers: set, listed, removed one, cleared.
        app.command("/set header X-Org: 42");
        assert_eq!(app.setting_value("header"), "1 set");
        let headers = crate::config::load_network(&app.config_path).headers;
        assert_eq!(headers.get("X-Org").map(String::as_str), Some("42"));
        app.command("/set header X-Org off");
        assert_eq!(app.setting_value("header"), "none");
        app.command("/set header Referer: https://example.test");
        app.command("/set header off");
        assert_eq!(app.setting_value("header"), "none");
        // A line without a colon is a usage error, not a header named "".
        app.command("/set header nope");
        assert_eq!(app.setting_value("header"), "none");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn slash_settings_opens_the_popup_and_esc_closes_it() {
        let mut app = test_app();
        app.command("/settings");
        assert!(app.settings_open);
        assert_eq!(app.settings_index, 0);
        press(&mut app, KeyCode::Esc);
        assert!(!app.settings_open);
    }

    #[test]
    fn arrows_move_the_selection_and_cycle_the_value() {
        let _guard = crate::theme::lock();
        let mut app = test_app();
        app.command("/settings");
        // Row 0 is Permission: Right steps on -> yolo.
        press(&mut app, KeyCode::Right);
        assert_eq!(app.tools_mode, ToolsMode::Auto);
        // Left steps back to on.
        press(&mut app, KeyCode::Left);
        assert_eq!(app.tools_mode, ToolsMode::On);
        // The third row is Reasoning effort, and Right changes its value.
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(
            SETTING_ROWS[app.settings_index].key, "effort",
            "the third row is the reasoning effort"
        );
        let before = app.setting_value("effort");
        press(&mut app, KeyCode::Right);
        assert_ne!(app.setting_value("effort"), before);
        app.command("/set effort default");
        // The selection wraps at both ends instead of sticking.
        let theme = app.settings_index;
        for _ in 0..SETTING_ROWS.len() {
            press(&mut app, KeyCode::Down);
        }
        assert_eq!(app.settings_index, theme);
        for _ in 0..SETTING_ROWS.len() {
            press(&mut app, KeyCode::Up);
        }
        assert_eq!(app.settings_index, theme);
    }

    /// A page row opens its page on Enter, the page lists its own rows, and
    /// Esc goes back up before it closes the popup.
    #[test]
    fn a_page_row_opens_its_page_and_esc_steps_back_out() {
        use super::SettingsPage;

        let mut app = test_app();
        app.command("/settings");
        let opened_from = page_row(SettingsPage::Connection);
        app.settings_index = opened_from;
        press(&mut app, KeyCode::Enter);
        assert!(app.settings_open, "opening a page keeps the popup up");
        assert_eq!(app.settings_page, Some(SettingsPage::Connection));
        assert_eq!(app.settings_index, 0);
        // The page lists exactly the rows it owns.
        assert_eq!(
            app.settings_rows()
                .iter()
                .map(|row| row.key)
                .collect::<Vec<_>>(),
            vec![
                "chat-endpoint",
                "image-endpoint",
                "http2",
                "proxy",
                "ca",
                "header"
            ]
        );
        // Esc back to the top level on the row that opened the page, then Esc
        // again closes.
        press(&mut app, KeyCode::Esc);
        assert!(app.settings_open);
        assert_eq!(app.settings_page, None);
        assert_eq!(
            app.settings_index, opened_from,
            "the reader's place is kept"
        );
        press(&mut app, KeyCode::Esc);
        assert!(!app.settings_open);
    }

    /// The color editor comes back to the page it was opened from, so a
    /// reader who repaints the accent is not dropped into the conversation.
    #[test]
    fn the_color_editor_returns_to_the_page_it_was_opened_from() {
        let _guard = crate::theme::lock();
        let mut app = test_app();
        app.command("/settings");
        app.settings_index = page_row(super::SettingsPage::Appearance);
        press(&mut app, KeyCode::Enter);
        select(&mut app, "customize");
        press(&mut app, KeyCode::Enter);
        assert!(app.customize_open);
        press(&mut app, KeyCode::Esc);
        assert!(!app.customize_open);
        assert!(app.settings_open, "the settings page is back");
        assert_eq!(app.settings_page, Some(super::SettingsPage::Appearance));
    }

    #[test]
    fn the_rgb_theme_paints_every_role_from_the_wheel_and_walks() {
        let _guard = crate::theme::lock();
        use ratatui::style::Color;

        // The walk itself, off the globals so no other test on another thread
        // is drawn in a rainbow while this runs.
        let phase = 0;
        let colors: Vec<Color> = (0..10)
            .map(|role| crate::theme::rgb_role(role, phase))
            .collect();
        for color in &colors {
            assert!(
                matches!(color, Color::Rgb(..)),
                "not an rgb color: {color:?}"
            );
        }
        // Two roles never share a hue: the screen is a rainbow, not one color.
        assert_ne!(colors[0], colors[1]);
        assert_ne!(colors[0], colors[6]);
        // The walk moves: the same role is a different color a few ticks on.
        assert_ne!(
            crate::theme::rgb_role(0, phase),
            crate::theme::rgb_role(0, phase + 3)
        );
        // A full turn comes back around, so the palette cycles rather than
        // drifting off into one hue.
        assert_eq!(
            crate::theme::rgb_role(0, phase),
            crate::theme::rgb_role(0, phase + crate::theme::RGB_TURN)
        );

        // The name is a theme, the palette follows it, and it is saved.
        let dir = crate::temp::unique_dir("yopes-rgb-theme");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        let before = crate::theme::current_name();
        app.command("/set theme rgb");
        assert_eq!(crate::theme::current_name(), "rgb");
        assert_eq!(app.setting_value("theme"), "rgb");
        assert!(crate::theme::rgb());
        let theme = crate::theme::current();
        assert!(matches!(theme.accent, Color::Rgb(..)));
        let saved = std::fs::read_to_string(&app.config_path).expect("config written");
        assert!(saved.contains("\"rgb\""), "{saved}");
        // Leaving it for a palette turns the walk off again.
        app.command("/set theme dark");
        assert!(!crate::theme::rgb());
        assert_eq!(crate::theme::current_name(), "dark");
        let _ = crate::theme::set(before);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The theme row offers rgb among the built-in names.
    #[test]
    fn rgb_is_a_named_theme() {
        let _guard = crate::theme::lock();
        assert!(crate::theme::list().contains(&"rgb"));
        assert!(crate::theme::set("rgb"));
        assert_eq!(crate::theme::current_name(), "rgb");
        assert!(crate::theme::set("nord"));
        assert_eq!(crate::theme::current_name(), "nord");
        assert!(!crate::theme::rgb());
        assert!(crate::theme::set("dark"));
    }

    #[test]
    fn auto_compact_row_steps_between_on_and_off() {
        let mut app = test_app();
        app.command("/settings");
        select(&mut app, "compact");
        // The test app starts with auto compact off: Right turns it on, and
        // Right again turns it back off.
        assert!(!app.auto_compact);
        press(&mut app, KeyCode::Right);
        assert!(app.auto_compact);
        press(&mut app, KeyCode::Right);
        assert!(!app.auto_compact);
    }

    #[test]
    fn the_chat_endpoint_row_shows_the_route_and_enter_opens_the_command() {
        let dir = crate::temp::unique_dir("yopes-chat-endpoint");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        app.command("/settings");
        select(&mut app, "chat-endpoint");
        // Nothing set: chat calls the provider's own base URL.
        assert_eq!(app.setting_value("chat-endpoint"), "provider default");
        // Enter hands the URL to the composer instead of cycling a value.
        press(&mut app, KeyCode::Enter);
        assert!(!app.settings_open);
        assert_eq!(app.input.value, "/set chat-endpoint ");

        app.command("/set chat-endpoint https://chat.example.com/v1");
        assert_eq!(
            app.backend.chat_url(),
            Some("https://chat.example.com/v1"),
            "the route the user typed is live"
        );
        assert_eq!(
            app.setting_value("chat-endpoint"),
            "https://chat.example.com/v1"
        );
        // A bare host is refused, and the provider's own route comes back.
        app.command("/set chat-endpoint chat.example.com");
        assert_eq!(app.backend.chat_url(), Some("https://chat.example.com/v1"));
        app.command("/set chat-endpoint default");
        assert_eq!(app.backend.chat_url(), None);
        assert_eq!(app.setting_value("chat-endpoint"), "provider default");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_session_mode_row_cycles_build_plan_chat() {
        use crate::app::Mode;

        let mut app = test_app();
        app.command("/settings");
        select(&mut app, "mode");
        assert_eq!(app.mode, Mode::Build);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.mode, Mode::Plan);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.mode, Mode::Chat);
        press(&mut app, KeyCode::Left);
        assert_eq!(app.mode, Mode::Plan);
    }

    #[test]
    fn the_diff_view_row_switches_the_transcript_diffs() {
        let mut app = test_app();
        app.command("/settings");
        select(&mut app, "diff");
        // The test app draws diffs side by side.
        assert!(app.diff_sides);
        press(&mut app, KeyCode::Right);
        assert!(!app.diff_sides);
        press(&mut app, KeyCode::Right);
        assert!(app.diff_sides);
    }
}
