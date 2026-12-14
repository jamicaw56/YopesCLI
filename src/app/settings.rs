//! The `/settings` popup: one row per user-facing setting, changed with the
//! arrow keys so no command name or key has to be remembered.
//!
//! `/settings` is four pages — Behavior, Appearance, Connection, Integrations —
//! so every setting has a home of its own instead of a long mixed list. A row
//! either cycles its value with the arrows or opens a screen built for it: the
//! color editor, the provider wizard, the model picker, or a one-field editor
//! for a URL, a path, a city or the system prompt.
//!
//! Every row drives the same setter the matching `/set` command uses, so a
//! value changed here and a value changed by a typed command never disagree,
//! and the result is saved and reported the same way.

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
    Behavior,
    Appearance,
    Connection,
    Integrations,
}

impl SettingsPage {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Behavior => "Behavior",
            Self::Appearance => "Appearance",
            Self::Connection => "Connection",
            Self::Integrations => "Integrations",
        }
    }

    /// The rows the page lists, in order.
    pub(crate) fn rows(self) -> &'static [SettingRow] {
        match self {
            Self::Behavior => &BEHAVIOR_ROWS,
            Self::Appearance => &APPEARANCE_ROWS,
            Self::Connection => &CONNECTION_ROWS,
            Self::Integrations => &INTEGRATIONS_ROWS,
        }
    }
}

/// How a turn is answered: what the model may do, what it is asked for, how a
/// long conversation is carried, and the prompt appended to every request.
const BEHAVIOR_ROWS: [SettingRow; 5] = [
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
    // A paragraph of text, so the row opens the editor instead of showing
    // itself in a column: the value reads "set" or "none".
    SettingRow {
        key: "system",
        label: "System prompt",
        page: None,
    },
];

/// The top level: the pages, one screen each, so every setting has a home of
/// its own instead of a long list of mixed shapes.
pub(crate) const SETTING_ROWS: [SettingRow; 4] = [
    SettingRow {
        key: "page:behavior",
        label: "Behavior",
        page: Some(SettingsPage::Behavior),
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
    SettingRow {
        key: "page:integrations",
        label: "Integrations",
        page: Some(SettingsPage::Integrations),
    },
];

/// How the interface looks: the theme, the colors painted over it, the frame
/// shape, how much of a frame is allowed to move, and how a diff is laid out.
const APPEARANCE_ROWS: [SettingRow; 6] = [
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
    SettingRow {
        key: "diff",
        label: "Diff view",
        page: None,
    },
    // The forecast only shows under the `auto` theme, so it lives here beside
    // the palette that draws it.
    SettingRow {
        key: "weather",
        label: "Weather city",
        page: None,
    },
];

/// How chat and image requests go out: a URL, a proxy URL, a certificate path
/// and a header line are all long enough that listing them beside the
/// one-word settings would crowd the top level out.
const CONNECTION_ROWS: [SettingRow; 8] = [
    // Enter opens the provider dialog: the model, the key and the protocol are
    // one connection, so they are set where the connection is made.
    SettingRow {
        key: "provider",
        label: "Provider",
        page: None,
    },
    // Enter opens the model picker, which is the dedicated GUI for the list.
    SettingRow {
        key: "model",
        label: "Model",
        page: None,
    },
    // A URL cannot be cycled with an arrow: Enter on this row opens the
    // editor so the endpoint is typed, not guessed.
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

/// The extras that are not about the model or the frame: the presence card
/// with its long numeric id, the music player, and the place the weather
/// backdrop follows.
const INTEGRATIONS_ROWS: [SettingRow; 3] = [
    SettingRow {
        key: "discord",
        label: "Discord presence",
        page: None,
    },
    // The application id outlives the on/off switch, so it gets a row of its
    // own rather than being only reachable by typing the command.
    SettingRow {
        key: "discord-id",
        label: "Discord app id",
        page: None,
    },
    SettingRow {
        key: "music",
        label: "Music player",
        page: None,
    },
];

/// Every row of every page, so a test can name a setting and find where it
/// sits instead of hard-coding the position.
#[cfg(test)]
pub(crate) fn all_rows() -> impl Iterator<Item = &'static SettingRow> {
    SETTING_ROWS
        .iter()
        .chain(BEHAVIOR_ROWS.iter())
        .chain(APPEARANCE_ROWS.iter())
        .chain(CONNECTION_ROWS.iter())
        .chain(INTEGRATIONS_ROWS.iter())
}

/// A row whose value is typed rather than cycled: a URL, a path, a header
/// line, a city, a paragraph of prompt text. Enter opens a small editor over
/// the settings popup, so the change is made and reported where the row lives
/// instead of through the composer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TextEditor {
    /// The title of the editor window, after `set ·`.
    pub title: &'static str,
    /// What the value looks like and how to clear it: the hint is shown on
    /// the bottom edge over the key list, so it has to fit beside it.
    pub hint: &'static str,
    /// Whether the value may span lines: only the system prompt does.
    pub multiline: bool,
}

/// Whether a row's value is typed rather than cycled, so the popup knows to
/// show the way in (`enter`) instead of the cycle arrows. A row that opens a
/// screen of its own counts too: Enter is what reaches it.
pub(crate) fn opens_on_enter(key: &str) -> bool {
    text_editor(key).is_some() || matches!(key, "model" | "provider" | "customize")
}

/// The editor a row opens, or `None` when the row cycles its value.
fn text_editor(key: &str) -> Option<TextEditor> {
    let single = |title, hint| {
        Some(TextEditor {
            title,
            hint,
            multiline: false,
        })
    };
    match key {
        "chat-endpoint" => single(
            "chat endpoint",
            "http(s)://host/v1 · empty uses the provider's own",
        ),
        "image-endpoint" => single(
            "image endpoint",
            "http(s)://host/v1/generate · empty uses the provider's own",
        ),
        "proxy" => single("proxy", "http://host:port · empty follows the environment"),
        "ca" => single(
            "custom CA",
            "path to a PEM bundle · empty keeps the system trust store",
        ),
        "header" => single(
            "extra headers",
            "Name: Value · \"Name off\" removes one · \"off\" clears them",
        ),
        "weather" => single("weather city", "a city name · \"off\" stops the forecast"),
        "discord-id" => single(
            "discord app id",
            "numeric Client ID from the portal · empty just switches presence on",
        ),
        "system" => Some(TextEditor {
            title: "system prompt",
            hint: "appended to the built-in prompt · empty removes it",
            multiline: true,
        }),
        _ => None,
    }
}

/// The value a row starts its editor with, so a URL is edited instead of
/// retyped from memory. `None` starts empty for a value with nothing saved.
fn seeded_value(app: &App, key: &str) -> String {
    match key {
        "chat-endpoint" => app.backend.chat_url().unwrap_or_default().to_owned(),
        "image-endpoint" => app.backend.image_url().unwrap_or_default().to_owned(),
        "proxy" => config::load_network(&app.config_path)
            .proxy
            .unwrap_or_default(),
        "ca" => config::load_network(&app.config_path)
            .ca_bundle
            .unwrap_or_default(),
        "weather" => config::load_weather(&app.config_path)
            .map(|place| place.name)
            .unwrap_or_default(),
        "system" => app.backend.system_prompt().unwrap_or_default().to_owned(),
        // The shared application is the default, not something to edit: only
        // the user's own id is worth seeding.
        "discord-id" => app
            .discord_client_id
            .as_deref()
            .filter(|id| *id != crate::discord::SHARED_CLIENT_ID)
            .unwrap_or_default()
            .to_owned(),
        // Headers are a set of lines, not one value; the row already says how
        // many are set, and the hint says how to add or drop one.
        _ => String::new(),
    }
}

/// The editor open over the settings popup: which row it will save, what it
/// looks like, and the text being typed.
pub(crate) struct SettingEdit {
    pub key: &'static str,
    pub editor: TextEditor,
    pub input: Input,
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
        self.setting_edit = None;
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
            "discord-id" => match self.discord_client_id.as_deref() {
                Some(id) if id == crate::discord::SHARED_CLIENT_ID => "shared".to_owned(),
                Some(id) => id.to_owned(),
                None => "off".to_owned(),
            },
            "music" => if self.music_enabled { "on" } else { "off" }.to_owned(),
            // The two connection rows show the live values, so the page says
            // who is answering before anything is typed into a URL field.
            "provider" => {
                let label = self.backend.provider_label().trim();
                if label.is_empty() {
                    "unconfigured".to_owned()
                } else {
                    label.to_owned()
                }
            }
            "model" => {
                let model = self.backend.model().trim();
                if model.is_empty() {
                    "none".to_owned()
                } else {
                    model.to_owned()
                }
            }
            // A paragraph cannot live in a column: the row says whether one is
            // set, and Enter opens the editor to read or change it.
            "system" => match self.backend.system_prompt() {
                Some(prompt) if !prompt.trim().is_empty() => "set".to_owned(),
                _ => "none".to_owned(),
            },
            "weather" => config::load_weather(&self.config_path)
                .map_or_else(|| "off".to_owned(), |place| place.name),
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
                // The provider and model rows open the dialogs built for
                // them: the wizard for a connection, the picker for a model.
                if let Some(row) = row {
                    match row.key {
                        "provider" => {
                            self.settings_open = false;
                            self.settings_page = None;
                            return self.begin_connect();
                        }
                        "model" => {
                            self.settings_open = false;
                            self.settings_page = None;
                            self.open_model_picker();
                            return Action::None;
                        }
                        _ => {}
                    }
                }
                // A typed value opens its own editor over the popup: the
                // endpoint, the proxy URL, the certificate path, the header
                // line, the city, the prompt. The row stays where it was, so
                // saving returns to it instead of to the conversation.
                if let Some(row) = row
                    && let Some(editor) = text_editor(row.key)
                {
                    let seed = seeded_value(self, row.key);
                    let mut input = Input::default();
                    input.set(seed);
                    self.setting_edit = Some(SettingEdit {
                        key: row.key,
                        editor,
                        input,
                    });
                }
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

    /// Keys while a row's editor is open: it types into the field, saves on
    /// Enter and goes back to the row on Esc.
    pub(crate) fn handle_setting_edit_key(&mut self, key: KeyEvent) -> Action {
        let Some(edit) = self.setting_edit.as_mut() else {
            return Action::None;
        };
        // A URL is usually pasted, so the clipboard keys work in the field the
        // same way they work in the composer.
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('v' | 'V' | 'g' | 'G') => return Action::PasteImage,
                KeyCode::Char('u' | 'U') => {
                    edit.input.clear();
                    return Action::None;
                }
                KeyCode::Char('a' | 'A') => {
                    edit.input.select_all();
                    return Action::None;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Esc => {
                self.setting_edit = None;
                return Action::None;
            }
            KeyCode::Enter
                if edit.editor.multiline
                    && key
                        .modifiers
                        .intersects(KeyModifiers::ALT | KeyModifiers::SHIFT) =>
            {
                edit.input.insert('\n');
                return Action::None;
            }
            KeyCode::Enter => {
                let key = edit.key;
                let value = edit.input.take();
                self.setting_edit = None;
                self.apply_setting_text(key, &value);
                return Action::None;
            }
            KeyCode::Backspace => edit.input.backspace(),
            KeyCode::Delete => edit.input.delete(),
            KeyCode::Left => edit.input.left(false),
            KeyCode::Right => edit.input.right(false),
            KeyCode::Home => edit.input.home(false),
            KeyCode::End => edit.input.end(false),
            // Up and Down walk the lines of a multi-line value; on a
            // one-line field there is no other line, so they do nothing.
            KeyCode::Up => edit.input.move_vertical(false, false),
            KeyCode::Down => edit.input.move_vertical(true, false),
            // Tab indents the prompt rather than leaving the field: the two
            // ways out are Enter and Esc, and a stray Tab must not lose typing.
            KeyCode::Tab if edit.editor.multiline => edit.input.insert_str("  "),
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                edit.input.insert(character);
            }
            _ => {}
        }
        Action::None
    }

    /// Save what a row's editor typed, through the same setter `/set` uses, so
    /// the editor and the command never disagree.
    fn apply_setting_text(&mut self, key: &str, value: &str) {
        let value = value.trim();
        // An empty field is the documented way back to the default for a row
        // that has one; a header line has no default, so it is left alone.
        let value = if value.is_empty() {
            match key {
                "header" => {
                    self.set_header("");
                    return;
                }
                "chat-endpoint" | "image-endpoint" => "default",
                "discord-id" => "on",
                _ => "off",
            }
        } else {
            value
        };
        match key {
            "chat-endpoint" => self.set_chat_endpoint(value),
            "image-endpoint" => self.set_image_endpoint(value),
            "proxy" => self.set_proxy(value),
            "ca" => self.set_custom_ca(value),
            "header" => self.set_header(value),
            "weather" => self.set_weather(value),
            "system" => self.set_custom_system_prompt(value),
            "discord-id" => self.set_discord(value),
            _ => {}
        }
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

    /// Type a string one character at a time, the way a terminal delivers it.
    fn type_text(app: &mut crate::app::App, text: &str) {
        for character in text.chars() {
            press(app, KeyCode::Char(character));
        }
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
    fn the_discord_row_starts_off_and_cycles_on_through_the_shared_application() {
        let _guard = crate::theme::lock();
        let dir = crate::temp::unique_dir("yopes-discord-setting");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        // Opt-in: a fresh config sends nothing to Discord until the row is
        // switched on.
        assert_eq!(app.setting_value("discord"), "off");
        app.command("/settings");
        select(&mut app, "discord");
        press(&mut app, KeyCode::Right);
        assert_eq!(app.setting_value("discord"), "on");
        assert_eq!(
            app.discord_client_id.as_deref(),
            Some(crate::discord::SHARED_CLIENT_ID)
        );
        press(&mut app, KeyCode::Right);
        assert_eq!(app.setting_value("discord"), "off");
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
        // The top level is the four pages: an arrow on one changes nothing,
        // because a page row has no value of its own.
        press(&mut app, KeyCode::Right);
        assert_eq!(app.tools_mode, ToolsMode::On);

        // On the behavior page, row 0 is Permission: Right steps on -> yolo.
        app.open_settings_page(super::SettingsPage::Behavior);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.tools_mode, ToolsMode::Auto);
        // Left steps back to on.
        press(&mut app, KeyCode::Left);
        assert_eq!(app.tools_mode, ToolsMode::On);
        // The third row is Reasoning effort, and Right changes its value.
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(
            app.settings_rows()[app.settings_index].key,
            "effort",
            "the third row is the reasoning effort"
        );
        let before = app.setting_value("effort");
        press(&mut app, KeyCode::Right);
        assert_ne!(app.setting_value("effort"), before);
        app.command("/set effort default");
        // The selection wraps at both ends instead of sticking.
        let theme = app.settings_index;
        for _ in 0..app.settings_rows().len() {
            press(&mut app, KeyCode::Down);
        }
        assert_eq!(app.settings_index, theme);
        for _ in 0..app.settings_rows().len() {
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
                "provider",
                "model",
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

    /// From `/settings` to a saved value with nothing but keys: the arrows
    /// step onto the Connection page, its chat endpoint row, and the field.
    #[test]
    fn the_whole_trip_from_settings_to_a_saved_url_is_keys_only() {
        let dir = crate::temp::unique_dir("yopes-settings-trip");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        app.command("/settings");
        // The top level lists the pages: step down to Connection, then in.
        press(&mut app, KeyCode::Down);
        assert_eq!(
            app.settings_rows()[app.settings_index].key,
            "page:appearance"
        );
        press(&mut app, KeyCode::Down);
        assert_eq!(
            app.settings_rows()[app.settings_index].key,
            "page:connection"
        );
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.settings_page, Some(super::SettingsPage::Connection));
        // Down to Chat endpoint (provider, model, chat endpoint) and in.
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.settings_rows()[app.settings_index].key, "chat-endpoint");
        press(&mut app, KeyCode::Enter);
        assert!(app.setting_edit.is_some());
        type_text(&mut app, "https://chat.example.test/v1");
        press(&mut app, KeyCode::Enter);
        assert!(
            app.setting_edit.is_none(),
            "Enter saved the field and closed it"
        );
        assert_eq!(app.backend.chat_url(), Some("https://chat.example.test/v1"));
        let saved = std::fs::read_to_string(&app.config_path).expect("config written");
        assert!(saved.contains("https://chat.example.test/v1"), "{saved}");
        // Esc back out of the page, then out of the popup.
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.settings_page, None);
        press(&mut app, KeyCode::Esc);
        assert!(!app.settings_open);
        let _ = std::fs::remove_dir_all(dir);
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
    fn the_chat_endpoint_row_opens_the_editor_and_saves_what_is_typed() {
        let dir = crate::temp::unique_dir("yopes-chat-endpoint");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        app.command("/settings");
        select(&mut app, "chat-endpoint");
        // Nothing set: chat calls the provider's own base URL.
        assert_eq!(app.setting_value("chat-endpoint"), "provider default");
        // Enter opens a field over the popup instead of cycling a value, and
        // the popup stays behind it so the reader knows where it will save.
        press(&mut app, KeyCode::Enter);
        assert!(app.settings_open);
        assert!(app.setting_edit.is_some());
        assert_eq!(app.setting_value("chat-endpoint"), "provider default");

        // Esc puts the field away without saving anything.
        press(&mut app, KeyCode::Esc);
        assert!(app.setting_edit.is_none());
        assert!(app.settings_open);
        assert_eq!(app.setting_value("chat-endpoint"), "provider default");

        // Typing a URL and pressing Enter saves it through the same setter
        // `/set chat-endpoint` uses, and the row shows the live value.
        press(&mut app, KeyCode::Enter);
        type_text(&mut app, "https://chat.example.com/v1");
        press(&mut app, KeyCode::Enter);
        assert!(app.setting_edit.is_none());
        assert!(app.settings_open, "the popup is still up on its row");
        assert_eq!(
            app.backend.chat_url(),
            Some("https://chat.example.com/v1"),
            "the route the user typed is live"
        );
        assert_eq!(
            app.setting_value("chat-endpoint"),
            "https://chat.example.com/v1"
        );
        assert_eq!(
            crate::config::load_network(&app.config_path).proxy,
            None,
            "nothing else was written"
        );

        // An empty field is the documented way back to the provider's own
        // route, so clearing the row does not need the command.
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.setting_edit
                .as_ref()
                .map(|edit| edit.input.value.as_str()),
            Some("https://chat.example.com/v1"),
            "the field starts with the value in place, ready to edit"
        );
        for _ in 0.."https://chat.example.com/v1".len() {
            press(&mut app, KeyCode::Backspace);
        }
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.backend.chat_url(), None);
        assert_eq!(app.setting_value("chat-endpoint"), "provider default");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The system prompt row shows whether one is set and opens a multi-line
    /// field, so a paragraph is editable without squeezing it into a row.
    #[test]
    fn the_system_prompt_row_opens_a_multiline_editor() {
        let dir = crate::temp::unique_dir("yopes-system-prompt");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        app.command("/settings");
        select(&mut app, "system");
        assert_eq!(app.setting_value("system"), "none");
        press(&mut app, KeyCode::Enter);
        let edit = app.setting_edit.as_ref().expect("the editor is open");
        assert!(edit.editor.multiline);
        type_text(&mut app, "answer in one line");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.backend.system_prompt(), Some("answer in one line"));
        assert_eq!(app.setting_value("system"), "set");
        // "off" in the field clears it again, the same word `/set system` takes.
        // The field opens holding what is set, so it is cleared first.
        press(&mut app, KeyCode::Enter);
        for _ in 0.."answer in one line".len() {
            press(&mut app, KeyCode::Backspace);
        }
        type_text(&mut app, "off");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.backend.system_prompt(), None);
        assert_eq!(app.setting_value("system"), "none");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The connection page puts the provider and the model where the
    /// endpoints are, and each one opens the dialog built for it instead of
    /// making the reader remember `/provider connect` or `/models`.
    #[test]
    fn the_connection_page_opens_the_provider_dialog_and_the_model_picker() {
        use super::SettingsPage;

        let mut app = test_app();
        app.command("/settings");
        app.open_settings_page(SettingsPage::Connection);
        assert_eq!(app.setting_value("provider"), "OpenAI");
        assert_eq!(app.setting_value("model"), "gpt-4o");
        // The provider row hands the screen to the connect wizard.
        select(&mut app, "provider");
        press(&mut app, KeyCode::Enter);
        assert!(!app.settings_open, "the wizard is up, not the popup");
        assert!(app.connect.is_some());
        app.connect = None;
        // The model row opens the picker when there is a list to pick from.
        app.backend
            .set_saved_models(vec![crate::config::SavedModel {
                id: "gpt-4o-mini".to_owned(),
                name: "gpt-4o-mini".to_owned(),
                ..Default::default()
            }]);
        app.command("/settings");
        select(&mut app, "model");
        press(&mut app, KeyCode::Enter);
        assert!(!app.settings_open);
        assert!(app.model_picker.is_some());
    }

    /// The weather row appears on the appearance page and its editor takes the
    /// city, so the forecast is set without typing `/set weather`.
    #[test]
    fn the_weather_row_opens_the_editor_on_the_appearance_page() {
        use super::SettingsPage;

        let dir = crate::temp::unique_dir("yopes-weather-row");
        let mut app = test_app();
        app.config_path = dir.join("config.json");
        app.command("/settings");
        app.open_settings_page(SettingsPage::Appearance);
        select(&mut app, "weather");
        assert_eq!(app.setting_value("weather"), "off");
        press(&mut app, KeyCode::Enter);
        let edit = app.setting_edit.as_ref().expect("the editor is open");
        assert_eq!(edit.input.value, "", "nothing saved, nothing seeded");
        // The city lookup is a network call, so the editor is left here: what
        // matters is that the row routes its text through `set_weather`.
        press(&mut app, KeyCode::Esc);
        assert!(app.setting_edit.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The integrations page holds the presence switch, its id and the music
    /// player, and the id row opens the editor seeded with the user's own id
    /// rather than the shared application.
    #[test]
    fn the_integrations_page_holds_the_presence_and_music_rows() {
        use super::SettingsPage;

        let mut app = test_app();
        app.command("/settings");
        app.open_settings_page(SettingsPage::Integrations);
        assert_eq!(
            app.settings_rows()
                .iter()
                .map(|row| row.key)
                .collect::<Vec<_>>(),
            vec!["discord", "discord-id", "music"]
        );
        // The shared application is not something to edit: the field starts
        // empty so nothing is typed over the default.
        assert_eq!(app.setting_value("discord-id"), "off");
        select(&mut app, "discord-id");
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.setting_edit
                .as_ref()
                .map(|edit| edit.input.value.as_str()),
            Some("")
        );
        // A short number is not an application id, and the row says so rather
        // than saving it.
        type_text(&mut app, "1234");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.setting_value("discord-id"), "off");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("application id")),
            "the refusal names the field: {:?}",
            app.notice.as_ref().map(|notice| &notice.message)
        );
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
