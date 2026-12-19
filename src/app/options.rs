use super::*;

impl App {
    /// `/set` with no key: every setting and its current value on one line,
    /// so the keys are discoverable without a manual.
    pub(crate) fn show_settings(&mut self) {
        let effort = self
            .backend
            .reasoning_effort()
            .unwrap_or("default")
            .to_owned();
        let system = self.backend.system_prompt().map_or_else(
            || "none".to_owned(),
            |prompt| prompt.chars().take(40).collect::<String>(),
        );
        let auto_compact = if self.auto_compact { "on" } else { "off" };
        let diff = if self.diff_sides {
            "side-by-side"
        } else {
            "unified"
        };
        let message = format!(
            "Settings · tools {} · mode {} · theme {} · effort {effort} · \
             auto compact {auto_compact} · diff {diff} · system {system} · image {} · chat {} · /set {SET_KEYS}",
            self.tools_mode.label(),
            self.mode.label(),
            crate::theme::current_name(),
            self.backend.image_url().unwrap_or("provider default"),
            self.backend.chat_url().unwrap_or("provider default"),
        );
        self.info(message);
    }

    /// `/set tools <mode>`: the permission mode Shift+Tab cycles.
    pub(crate) fn set_tools_mode(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Tools: {} — {} · /set tools on|yolo|ask|off|dangerous",
                self.tools_mode.label(),
                self.tools_mode.detail()
            ));
            return;
        }
        let Some(mode) = ToolsMode::parse(&value) else {
            self.error("Usage: /set tools on|yolo|ask|off|dangerous");
            return;
        };
        self.tools_mode = mode;
        self.persist_permission();
        let suffix = if mode.advertised()
            && !matches!(
                self.backend.provider_kind(),
                ProviderKind::OpenAi
                    | ProviderKind::Custom
                    | ProviderKind::Anthropic
                    | ProviderKind::Gemini
            ) {
            " · tools require an OpenAI, Anthropic, or Gemini provider"
        } else {
            ""
        };
        self.info(format!(
            "Tools: {} — {}{suffix}",
            mode.label(),
            mode.detail()
        ));
        if mode == ToolsMode::Dangerous {
            // Approval is off for everything, so name what that means before
            // the first automated click or command lands.
            self.info(
                "Dangerous: no tool asks for approval, computer_use included. \
                 /set tools on restores the prompts; Shift+Tab leaves this mode.",
            );
        }
    }

    /// `/set theme [name]`: the color theme, saved to the config.
    pub(crate) fn set_theme(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Theme: {} · /set theme <name> · {}",
                crate::theme::current_name(),
                crate::theme::names()
            ));
        } else if crate::theme::set(&value) {
            if let Err(error) = config::save_theme(&self.config_path, &value) {
                self.error(format!("Could not save the theme: {error:#}"));
            }
            // The forecast is only fetched while `auto` is the theme.
            crate::weather::follow(
                config::load_weather(&self.config_path).as_ref(),
                crate::theme::current_name() == "auto",
            );
            self.info(format!("Theme: {}", crate::theme::current_name()));
        } else {
            self.error(format!("Usage: /set theme <{}>", crate::theme::names()));
        }
    }

    /// `/set border [rounded|square|double|thick]`: the shape every panel's
    /// frame is drawn with.
    pub(crate) fn set_border(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Frame style: {} · /set border <{}>",
                crate::theme::border_name(),
                crate::theme::BORDER_NAMES.join(" · ")
            ));
            return;
        }
        if !crate::theme::set_border(&value) {
            self.error(format!(
                "Usage: /set border <{}>, not `{value}`",
                crate::theme::BORDER_NAMES.join(" · ")
            ));
            return;
        }
        if let Err(error) = config::save_border(&self.config_path, crate::theme::border_name()) {
            self.error(format!("Could not save the frame style: {error:#}"));
            return;
        }
        self.info(format!("Frame style: {}", crate::theme::border_name()));
    }

    /// `/set motion [auto|full|calm|still]`: how much of a frame may move. The
    /// frame-cost governor picks on its own under `auto`.
    pub(crate) fn set_motion(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Animation: {} · /set motion <{}>",
                crate::perf::pin_name(),
                crate::perf::motion_choices().join(" · ")
            ));
            return;
        }
        if !crate::perf::pin_by_name(&value) {
            self.error(format!(
                "Usage: /set motion <{}>, not `{value}`",
                crate::perf::motion_choices().join(" · ")
            ));
            return;
        }
        if let Err(error) = config::save_motion(&self.config_path, crate::perf::pin_name()) {
            self.error(format!("Could not save the animation level: {error:#}"));
            return;
        }
        self.info(format!(
            "Animation: {} · auto lets the frame cost decide",
            crate::perf::pin_name()
        ));
    }

    /// `/set http2 [on|off]`: whether provider clients may speak HTTP/2.
    pub(crate) fn set_http2(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        let on = match value.as_str() {
            "" => {
                self.info(format!(
                    "HTTP/2: {} · /set http2 on|off",
                    if config::load_network(&self.config_path).http2 {
                        "on"
                    } else {
                        "off"
                    }
                ));
                return;
            }
            "on" | "true" | "yes" => true,
            "off" | "false" | "no" => false,
            other => {
                self.error(format!("Usage: /set http2 on|off, not `{other}`"));
                return;
            }
        };
        if let Err(error) = config::save_http2(&self.config_path, on) {
            self.error(format!("Could not save HTTP/2: {error:#}"));
            return;
        }
        self.reload_network();
        self.info(format!(
            "HTTP/2: {} — clients rebuilt",
            if on { "on" } else { "off, HTTP/1.1" }
        ));
    }

    /// `/set proxy <url|off>`: a proxy for every outbound client. `off` hands
    /// the choice back to the environment's own `HTTPS_PROXY`.
    pub(crate) fn set_proxy(&mut self, value: &str) {
        let value = value.trim();
        let from_env = value.is_empty()
            || value.eq_ignore_ascii_case("off")
            || value.eq_ignore_ascii_case("env");
        if !from_env
            && !(value.starts_with("http://")
                || value.starts_with("https://")
                || value.starts_with("socks5://"))
        {
            self.error("Usage: /set proxy <http://host:port|off>");
            return;
        }
        let saved = if from_env {
            None
        } else {
            Some(value.to_owned())
        };
        if let Err(error) = config::save_proxy(&self.config_path, saved.clone()) {
            self.error(format!("Could not save the proxy: {error:#}"));
            return;
        }
        self.reload_network();
        match saved {
            Some(proxy) => self.info(format!("Proxy: {proxy} — clients rebuilt")),
            None => {
                self.info("Proxy: environment · HTTPS_PROXY / ALL_PROXY / NO_PROXY are honored")
            }
        }
    }

    /// `/set ca <path|off>`: an extra root certificate bundle for a gateway
    /// that re-signs TLS.
    pub(crate) fn set_custom_ca(&mut self, value: &str) {
        let value = value.trim();
        let cleared = value.is_empty() || value.eq_ignore_ascii_case("off");
        let saved = if cleared {
            None
        } else {
            Some(value.to_owned())
        };
        if let Some(path) = &saved
            && !std::path::Path::new(path).is_file()
        {
            self.error(format!("No certificate bundle at {path}"));
            return;
        }
        if let Err(error) = config::save_ca_bundle(&self.config_path, saved.clone()) {
            self.error(format!("Could not save the certificate bundle: {error:#}"));
            return;
        }
        self.reload_network();
        match (saved, crate::net::warning()) {
            (Some(path), None) => self.info(format!("Extra roots: {path}")),
            (Some(_), Some(warning)) => self.error(warning),
            (None, _) => self.info("Extra roots: off — the system trust store only"),
        }
    }

    /// `/set header <Name: Value>`: one extra header on every provider
    /// request. `Name off` removes it, `off` clears them all.
    pub(crate) fn set_header(&mut self, value: &str) {
        let value = value.trim();
        let mut headers = config::load_network(&self.config_path).headers;
        if value.is_empty() {
            self.info(format!(
                "Extra headers: {} · /set header Name: Value · /set header Name off · /set header off",
                if headers.is_empty() {
                    "none".to_owned()
                } else {
                    headers.keys().cloned().collect::<Vec<_>>().join(", ")
                }
            ));
            return;
        }
        if value.eq_ignore_ascii_case("off") {
            if let Err(error) = config::clear_headers(&self.config_path) {
                self.error(format!("Could not clear the headers: {error:#}"));
                return;
            }
            self.reload_network();
            self.info("Extra headers: none");
            return;
        }
        // "Name off" removes one; "Name: Value" sets one.
        if let Some(name) = value
            .strip_suffix(" off")
            .or_else(|| value.strip_suffix(" OFF"))
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            headers.remove(name);
            if let Err(error) = config::save_headers(&self.config_path, &headers) {
                self.error(format!("Could not save the headers: {error:#}"));
                return;
            }
            self.reload_network();
            self.info(format!("Removed header {name}"));
            return;
        }
        let Some((name, header)) = value.split_once(':') else {
            self.error("Usage: /set header Name: Value");
            return;
        };
        let (name, header) = (name.trim(), header.trim());
        if name.is_empty() || header.is_empty() {
            self.error("Usage: /set header Name: Value");
            return;
        }
        if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err()
            || reqwest::header::HeaderValue::from_str(header).is_err()
        {
            self.error(format!("`{name}: {header}` is not a valid HTTP header"));
            return;
        }
        headers.insert(name.to_owned(), header.to_owned());
        if let Err(error) = config::save_headers(&self.config_path, &headers) {
            self.error(format!("Could not save the headers: {error:#}"));
            return;
        }
        self.reload_network();
        self.info(format!("Header set: {name} · {} in total", headers.len()));
    }

    /// Re-read the network settings and hand the provider a fresh client, so a
    /// `/set` takes effect on the next request instead of the next run.
    fn reload_network(&mut self) {
        let network = config::load_network(&self.config_path);
        crate::net::configure(
            network.http2,
            network.proxy.clone(),
            network.ca_bundle.clone(),
            &network.headers,
        );
        if let Err(error) = self.backend.reload_client() {
            self.error(format!("Could not rebuild the HTTP client: {error:#}"));
        }
        if let Some(warning) = crate::net::warning() {
            self.error(warning);
        }
    }

    /// `/set weather [city|off]`: opt in to weather in theme `auto`. The saved
    /// coordinates are the only thing sent to Open-Meteo, and only while
    /// `auto` is the theme.
    pub(crate) fn set_weather(&mut self, value: &str) {
        let value = value.trim();
        let auto = crate::theme::current_name() == "auto";
        let hint = if auto {
            ""
        } else {
            " · shows under /set theme auto"
        };
        if value.is_empty() {
            match config::load_weather(&self.config_path) {
                Some(place) => self.info(format!(
                    "Weather: {} · {} · /set weather off{hint}",
                    place.name,
                    crate::weather::current().label()
                )),
                None => self.info("Weather: off · /set weather <city> to follow the forecast"),
            }
        } else if matches!(value.to_ascii_lowercase().as_str(), "off" | "none") {
            if let Err(error) = config::save_weather(&self.config_path, None) {
                self.error(format!("Could not save the weather: {error:#}"));
            }
            crate::weather::stop();
            self.info("Weather: off");
        } else {
            match crate::weather::locate(value) {
                Ok(place) => {
                    if let Err(error) = config::save_weather(&self.config_path, Some(place.clone()))
                    {
                        self.error(format!("Could not save the weather: {error:#}"));
                    }
                    crate::weather::follow(Some(&place), auto);
                    self.info(format!("Weather: {}{hint}", place.name));
                }
                Err(error) => self.error(format!("Weather: {error:#} · /set weather <city>")),
            }
        }
    }

    /// `/set websearch [auto|tavily|exa|duckduckgo|off]`: which provider
    /// web_search uses. `auto` tries every keyed provider in turn and falls
    /// back to DuckDuckGo; a named provider alone never fails over.
    pub(crate) fn set_websearch(&mut self, value: &str) {
        let value = value.trim();
        if value.is_empty() {
            let settings = config::load_websearch_at(&self.config_path);
            let missing = |name: &str, present: bool| {
                if present {
                    String::new()
                } else {
                    format!(" · no {name} key set")
                }
            };
            let detail = match settings.provider.as_str() {
                "off" => " · web_search is hidden from the model".to_owned(),
                "tavily" => missing(
                    "Tavily",
                    self.tavily_key().is_some_and(|key| !key.trim().is_empty()),
                ),
                "exa" => missing(
                    "Exa",
                    settings
                        .exa_api_key
                        .as_deref()
                        .is_some_and(|key| !key.trim().is_empty()),
                ),
                "duckduckgo" => " · no key needed".to_owned(),
                _ => " · keyed providers first, DuckDuckGo last".to_owned(),
            };
            self.info(format!(
                "Web search: {}{detail} · /set websearch {}",
                settings.provider,
                config::WEBSEARCH_CHOICES
            ));
            return;
        }
        let Some(choice) = config::websearch_choice(value) else {
            self.error(format!(
                "Usage: /set websearch {}, not `{value}`",
                config::WEBSEARCH_CHOICES
            ));
            return;
        };
        if let Err(error) = config::save_websearch_choice(&self.config_path, choice) {
            self.error(format!("Could not save the web search provider: {error:#}"));
            return;
        }
        let note = match choice {
            "tavily" if self.tavily_key().is_none_or(|key| key.trim().is_empty()) => {
                " · TAVILY_API_KEY is not set"
            }
            "exa"
                if config::load_websearch_at(&self.config_path)
                    .exa_api_key
                    .as_deref()
                    .is_none_or(|key| key.trim().is_empty()) =>
            {
                " · EXA_API_KEY is not set"
            }
            "off" => " · web_search hidden from the model",
            _ => "",
        };
        self.info(format!("Web search: {choice}{note}"));
    }

    /// `/set system [text]`: the custom system prompt, or `off` to clear it.
    pub(crate) fn set_custom_system_prompt(&mut self, value: &str) {
        let value = value.trim().to_owned();
        let current = self.backend.system_prompt().map(str::to_owned);
        if value.is_empty() {
            if let Some(current) = current {
                self.info(format!("Custom system prompt: {current}"));
            } else {
                self.info(
                    "No custom system prompt · /set system <text> to set one, \
                     /set system off to remove it",
                );
            }
        } else if matches!(value.as_str(), "off" | "clear" | "none") {
            self.backend.set_system_prompt(None);
            self.persist_system_prompt(None);
            self.info("Custom system prompt removed");
        } else {
            self.backend.set_system_prompt(Some(value.clone()));
            self.persist_system_prompt(Some(value));
            self.info("Custom system prompt set");
        }
    }

    /// `/set discord [on|off|<application id>]`: Rich Presence, off until it is
    /// asked for. `on` uses the shared application in
    /// `discord::SHARED_CLIENT_ID`, so nobody uploads an asset; an id points the
    /// card at the user's own application instead.
    pub(crate) fn set_discord(&mut self, value: &str) {
        let value = value.trim();
        if value.is_empty() {
            match &self.discord_client_id {
                Some(id) => self.info(format!(
                    "Discord presence: on · {} {id} · /set discord off to stop",
                    Self::discord_application_kind(id)
                )),
                None => self.info("Discord presence: off · /set discord on to show the card again"),
            }
            return;
        }
        if matches!(value.to_ascii_lowercase().as_str(), "off" | "none") {
            if let Err(error) = config::save_discord_client_id(&self.config_path, None) {
                self.error(format!("Could not save the Discord setting: {error:#}"));
                return;
            }
            self.discord_client_id = None;
            self.info("Discord presence: off");
            return;
        }
        if matches!(
            value.to_ascii_lowercase().as_str(),
            "on" | "shared" | "default"
        ) {
            if let Err(error) = config::enable_discord(&self.config_path) {
                self.error(format!("Could not save the Discord setting: {error:#}"));
                return;
            }
            let id = config::load_discord_client_id(&self.config_path)
                .unwrap_or_else(|| crate::discord::SHARED_CLIENT_ID.to_owned());
            self.discord_client_id = Some(id.clone());
            self.info(format!(
                "Discord presence: on · {} {id}",
                Self::discord_application_kind(&id)
            ));
            return;
        }
        // A Discord application id is a long decimal number; anything else is
        // a typo worth naming instead of failing silently inside the socket.
        if !value.chars().all(|character| character.is_ascii_digit()) || value.len() < 15 {
            self.error(
                "Discord presence: the application id is the numeric Client ID from the Discord \
                 developer portal · /set discord off",
            );
            return;
        }
        if let Err(error) =
            config::save_discord_client_id(&self.config_path, Some(value.to_owned()))
        {
            self.error(format!("Could not save the Discord setting: {error:#}"));
            return;
        }
        self.discord_client_id = Some(value.to_owned());
        self.info(format!(
            "Discord presence: on · own application {value} · upload `yopes_logo` under \
             Rich Presence → Art Assets, or /set discord on for the shared one"
        ));
    }

    /// Which application the card is drawn with, for the one-line reports.
    fn discord_application_kind(id: &str) -> &'static str {
        if id == crate::discord::SHARED_CLIENT_ID {
            "shared application"
        } else {
            "own application"
        }
    }

    /// `/set effort [level]`: the reasoning effort, or `off` for the backend
    /// default.
    pub(crate) fn set_effort(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            match self.backend.reasoning_effort() {
                Some(effort) => {
                    self.info(format!("Reasoning effort: {effort} · {EFFORT_CHOICES}"));
                }
                None => self.info(format!(
                    "Reasoning effort: backend default · {EFFORT_CHOICES}"
                )),
            }
        } else if matches!(value.as_str(), "off" | "none") {
            self.persist_reasoning_effort(None);
            self.backend.set_reasoning_effort(None);
            self.info("Reasoning effort off — the backend default applies");
        } else if matches!(value.as_str(), "low" | "medium" | "high" | "max") {
            self.persist_reasoning_effort(Some(value.clone()));
            self.backend.set_reasoning_effort(Some(value.clone()));
            self.info(format!("Reasoning effort set to {value}"));
        } else {
            self.error(format!("Usage: {EFFORT_CHOICES}"));
        }
    }

    /// `/set compact [on|off|now]`: auto compaction, or summarize right now.
    pub(crate) fn set_compact(&mut self, value: &str) -> Action {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() || value == "now" {
            let keep = self
                .model_context_window()
                .map(|window| window / COMPACTION_KEEP_FRAC)
                .unwrap_or(DEFAULT_CONTEXT_WINDOW / COMPACTION_KEEP_FRAC);
            if !self.backend.is_configured() {
                self.error("No provider connected. Run /provider connect to get started.");
            } else if self.backend.model().trim().is_empty() {
                self.error("No model selected. Run /provider models or /provider connect.");
            } else if let Some(split) = self
                .session
                .compaction_split(keep)
                .filter(|split| *split > 0)
                // A manual compaction runs whenever there is an earlier turn
                // to fold, even when the whole transcript fits the budget.
                .or_else(|| self.session.forced_compaction_split())
            {
                return self.begin_compaction(split, 0);
            } else {
                self.info(format!(
                    "Nothing to compact: no earlier turn to summarize · auto compact {} · \
                     /set compact on|off|now",
                    if self.auto_compact { "on" } else { "off" }
                ));
            }
        } else if matches!(value.as_str(), "on" | "off") {
            self.auto_compact = value == "on";
            self.persist_auto_compact(self.auto_compact);
            self.info(if self.auto_compact {
                "Auto compact on — older turns summarize once the context fills".to_owned()
            } else {
                "Auto compact off — the full history is sent; /set compact now summarizes it \
                 manually"
                    .to_owned()
            });
        } else {
            self.error("Usage: /set compact on|off|now");
        }
        Action::None
    }

    pub(crate) fn set_music(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Music player: {} · /set music on|off",
                if self.music_enabled { "on" } else { "off" }
            ));
            return;
        }
        match value.as_str() {
            "on" => {
                if !crate::music::yt_dlp_available() {
                    self.error(
                        "yt-dlp is not installed or not on PATH — install yt-dlp to enable the music player.",
                    );
                    return;
                }
                self.music_enabled = true;
                if let Err(err) = config::save_music(&self.config_path, true) {
                    self.error(format!("Could not save music setting: {err}"));
                    return;
                }
                self.info("Music player enabled — press Alt+M or /music to open the sidebar.");
            }
            "off" => {
                self.music_enabled = false;
                self.music.stop();
                self.music.open = false;
                self.music.focused = false;
                if let Err(err) = config::save_music(&self.config_path, false) {
                    self.error(format!("Could not save music setting: {err}"));
                    return;
                }
                self.info("Music player disabled.");
            }
            _ => self.error("Usage: /set music on|off"),
        }
    }

    pub(crate) fn handle_music_command(&mut self, args: &str) {
        if !self.music_enabled {
            self.info("Music player is disabled · enable it in /settings or /set music on");
            return;
        }
        let trimmed = args.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "" => {
                self.music.open = !self.music.open;
                self.music.focused = self.music.open;
            }
            "pause" | "resume" | "toggle" => {
                self.music.toggle_pause();
            }
            "stop" => {
                self.music.stop();
            }
            "next" | "skip" => {
                self.music.next();
            }
            "close" | "hide" => {
                self.music.open = false;
                self.music.focused = false;
            }
            _ => {
                self.music.open = true;
                self.music.play_or_queue(trimmed.to_owned());
            }
        }
    }

    /// List what is installed, one line per skill, including where it came
    /// from. Nothing here reads files; discovery only checks names.
    pub(crate) fn show_skills(&mut self) {
        let message = skills::summary(self.working_dir()).unwrap_or_else(|| {
            "No skills installed · /skills add writes one, or drop SKILL.md files under \
             ~/.yopes/skills/<name>/ or .yopes/skills/<name>/"
                .to_owned()
        });
        self.info(message);
    }
}
