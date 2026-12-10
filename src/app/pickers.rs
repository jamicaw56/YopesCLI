use super::*;

impl App {
    pub(crate) fn model_matches(&self) -> Vec<&ModelChoice> {
        let (filter, provider_filter) = self.model_picker.as_ref().map_or(("", None), |picker| {
            (picker.filter.as_str(), picker.provider_filter.as_deref())
        });
        model_matching_with_provider(&self.model_choices, filter, provider_filter)
    }

    /// Rows shown in the `/models` popup for its current filter.
    pub(crate) fn model_picker_count(&self) -> usize {
        self.model_matches().len()
    }

    /// Rows of the `/models` popup: provider section headers between model
    /// runs on the All view, a flat list once one provider is cycled.
    pub(crate) fn model_picker_rows(&self) -> Vec<ModelRow> {
        let models = self.model_matches();
        if self
            .model_picker
            .as_ref()
            .is_some_and(|picker| picker.provider_filter.is_some())
        {
            return (0..models.len()).map(ModelRow::Model).collect();
        }
        // Group by provider name in first-occurrence order, so same-named
        // providers share one section even when their models are not
        // adjacent in the list.
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for (index, model) in models.iter().enumerate() {
            match groups.iter_mut().find(|(name, _)| name == &model.provider) {
                Some((_, group)) => group.push(index),
                None => groups.push((model.provider.clone(), vec![index])),
            }
        }
        let mut rows = Vec::new();
        for (name, group) in groups {
            rows.push(ModelRow::Header(name));
            rows.extend(group.into_iter().map(ModelRow::Model));
        }
        rows
    }

    /// Every model offered by a connected provider, active provider first.
    pub(crate) fn build_model_choices(&self) -> Vec<ModelChoice> {
        let mut choices: Vec<ModelChoice> = Vec::new();
        let active = self.backend.base_url().trim_end_matches('/').to_owned();
        let mut seen = std::collections::HashSet::new();
        let push = |choices: &mut Vec<ModelChoice>,
                    seen: &mut std::collections::HashSet<(String, String)>,
                    provider: &str,
                    base_url: &str,
                    model: &SavedModel,
                    active_provider: bool| {
            if model.id.trim().is_empty() {
                return;
            }
            let key = (base_url.to_owned(), model.id.clone());
            if !seen.insert(key) {
                return;
            }
            let name = if model.name.trim().is_empty() {
                model.id.clone()
            } else {
                model.name.clone()
            };
            choices.push(ModelChoice {
                provider: provider.to_owned(),
                base_url: base_url.to_owned(),
                id: model.id.clone(),
                name,
                active_provider,
            });
        };
        for model in self.backend.saved_models() {
            push(
                &mut choices,
                &mut seen,
                self.backend.provider_label(),
                &active,
                model,
                true,
            );
        }
        for provider in config::load_connected_providers(&self.config_path) {
            for model in &provider.models {
                push(
                    &mut choices,
                    &mut seen,
                    &provider.name,
                    provider.base_url.trim_end_matches('/'),
                    model,
                    false,
                );
            }
        }
        for provider in &self.custom_providers {
            for model in &provider.models {
                push(
                    &mut choices,
                    &mut seen,
                    &provider.name,
                    provider.base_url.trim_end_matches('/'),
                    model,
                    false,
                );
            }
        }
        choices
    }

    /// `/provider models` with no argument: a popup over every connected provider's
    /// models; empty lists fall back to the info notice.
    pub(crate) fn open_model_picker(&mut self) {
        self.model_choices = self.build_model_choices();
        if self.model_choices.is_empty() {
            self.info("No saved model list — run /provider connect to browse models.");
            return;
        }
        self.model_picker = Some(ListPicker::default());
    }

    /// Make one popup choice active, switching provider when it belongs to
    /// another connected endpoint.
    pub(crate) fn pick_model(&mut self, choice: ModelChoice) {
        if choice.base_url.trim_end_matches('/') == self.backend.base_url().trim_end_matches('/') {
            self.backend.set_model(choice.id.clone());
            self.persist_model(&choice.id);
            self.info(format!("Model changed to {}", choice.id));
            return;
        }
        let base = choice.base_url.trim_end_matches('/').to_owned();
        let custom = self
            .custom_providers
            .iter()
            .find(|provider| provider.base_url.trim_end_matches('/') == base)
            .cloned();
        let connected = config::load_connected_providers(&self.config_path)
            .into_iter()
            .find(|provider| provider.base_url.trim_end_matches('/') == base);
        let secret = custom
            .as_ref()
            .map(|provider| provider.secret.clone())
            .or_else(|| config::load_endpoint_secret(&self.config_path, &base));
        let api_key = secret
            .as_ref()
            .and_then(|secret| secret.plaintext().map(str::to_owned))
            .or_else(|| custom.as_ref().and_then(|provider| provider.token.clone()));
        let auth = custom
            .as_ref()
            .map_or(AuthKind::Bearer, |provider| provider.auth);
        if auth.requires_token() && api_key.is_none() {
            if secret.as_ref().is_some_and(|secret| secret.has_key()) {
                self.error(format!(
                    "{} has an encrypted key — run /provider connect to unlock it.",
                    choice.provider
                ));
            } else {
                self.error(format!(
                    "{} has no API key stored — run /provider connect to enter one.",
                    choice.provider
                ));
            }
            return;
        }
        let models = custom
            .as_ref()
            .map(|provider| provider.models.clone())
            .or_else(|| connected.as_ref().map(|provider| provider.models.clone()))
            .unwrap_or_default();
        let kind = if custom.is_some() {
            ProviderKind::Custom
        } else if let Some(connected) = &connected {
            connected.provider_kind
        } else {
            ProviderKind::OpenAi
        };
        let protocol = custom
            .as_ref()
            .map(|provider| provider.protocol)
            .or_else(|| connected.as_ref().map(|provider| provider.protocol))
            .unwrap_or_else(|| Protocol::for_provider(kind));
        self.backend.configure(
            kind,
            choice.provider.clone(),
            choice.id.clone(),
            base.clone(),
            api_key.filter(|_| auth.requires_token()),
            auth,
            models.clone(),
        );
        self.backend.set_protocol(protocol);
        let connection = Connection {
            protocol,
            provider: kind,
            provider_name: choice.provider.clone(),
            model: choice.id.clone(),
            base_url: base,
            api_key: None,
            api_key_env: None,
            auth,
            models,
            models_url: custom
                .as_ref()
                .and_then(|provider| provider.models_url.clone()),
            custom_provider_id: custom.as_ref().map(|provider| provider.id.clone()),
            provider_id: connected.and_then(|provider| provider.provider_id),
            reuse_secret: true,
        };
        if let Err(error) = config::save_connection(&self.config_path, &connection, None) {
            self.error(format!("Could not save the model: {error:#}"));
        }
        self.info(format!(
            "Model changed to {} · {}",
            choice.id, choice.provider
        ));
    }

    pub(crate) fn trigger_fetch_models_for_filter(
        &mut self,
        provider_filter: Option<&str>,
    ) -> Action {
        let is_custom = self.backend.provider_kind() == ProviderKind::Custom;
        let active_base = self.backend.base_url().to_owned();
        let target_prov = provider_filter.map(str::to_ascii_lowercase);

        if let Some(filter_name) = &target_prov {
            if let Some(custom) = self
                .custom_providers
                .iter()
                .find(|p| p.name.to_ascii_lowercase() == *filter_name)
            {
                let url = custom
                    .models_url
                    .clone()
                    .unwrap_or_else(|| custom.protocol.models_url(&custom.base_url));
                let token = custom.token.clone();
                let auth = custom.auth;
                self.fetching_models = true;
                return Action::FetchCustomModels {
                    url,
                    base_url: Some(custom.base_url.clone()),
                    token,
                    auth,
                    protocol: custom.protocol,
                };
            }
            return Action::None;
        }

        if is_custom {
            let custom = self
                .custom_providers
                .iter()
                .find(|p| p.base_url.trim_end_matches('/') == active_base.trim_end_matches('/'));
            let url = custom
                .and_then(|c| c.models_url.clone())
                .unwrap_or_else(|| self.backend.protocol().models_url(&active_base));
            let token = custom.and_then(|c| c.token.clone());
            let auth = self.backend.auth();
            self.fetching_models = true;
            Action::FetchCustomModels {
                url,
                base_url: Some(active_base.clone()),
                token,
                auth,
                protocol: self.backend.protocol(),
            }
        } else if self.backend.provider_kind() != ProviderKind::Unconfigured {
            Action::None
        } else {
            Action::None
        }
    }

    /// Fetch the model list of the endpoint a picker row belongs to.
    ///
    /// The endpoint is the identity: two providers can share a display name,
    /// and matching by name alone would refresh whichever one was saved first.
    pub(crate) fn trigger_fetch_models_for_choice(&mut self, choice: &ModelChoice) -> Action {
        let endpoint = choice.base_url.trim_end_matches('/');
        if let Some(custom) = self
            .custom_providers
            .iter()
            .find(|provider| provider.base_url.trim_end_matches('/') == endpoint)
        {
            let url = custom
                .models_url
                .clone()
                .unwrap_or_else(|| custom.protocol.models_url(&custom.base_url));
            let token = custom.token.clone();
            let auth = custom.auth;
            let protocol = custom.protocol;
            let base_url = custom.base_url.clone();
            self.fetching_models = true;
            return Action::FetchCustomModels {
                url,
                base_url: Some(base_url),
                token,
                auth,
                protocol,
            };
        }
        if let Some(connected) = config::load_connected_providers(&self.config_path)
            .into_iter()
            .find(|provider| provider.base_url.trim_end_matches('/') == endpoint)
        {
            let token = config::load_endpoint_secret(&self.config_path, &connected.base_url)
                .and_then(|secret| secret.plaintext().map(str::to_owned));
            let url = connected.protocol.models_url(&connected.base_url);
            let protocol = connected.protocol;
            let base_url = connected.base_url.clone();
            self.fetching_models = true;
            return Action::FetchCustomModels {
                url,
                base_url: Some(base_url),
                token,
                auth: AuthKind::Bearer,
                protocol,
            };
        }
        // A row with no persisted endpoint (an old in-memory entry): the
        // provider name is the best key left.
        let name = choice.provider.clone();
        self.trigger_fetch_models_for_filter(Some(&name))
    }

    pub(crate) fn handle_model_picker_key(&mut self, key: KeyEvent) -> Action {
        if key.code == KeyCode::Esc {
            self.model_picker = None;
            return Action::None;
        }
        let Some(picker) = self.model_picker.as_ref() else {
            return Action::None;
        };
        // Refreshing acts on the row under the cursor: a list that spans
        // providers must fetch the one the reader is looking at, not whichever
        // endpoint happens to be connected at the top.
        let refresh = key.code == KeyCode::F(5)
            || (key.code == KeyCode::Char('r') && key.modifiers.contains(KeyModifiers::CONTROL));
        if refresh {
            let matches = model_matching_with_provider(
                &self.model_choices,
                &picker.filter,
                picker.provider_filter.as_deref(),
            );
            let fallback = picker.provider_filter.clone();
            let choice = matches
                .get(picker.selected.min(matches.len().saturating_sub(1)))
                .map(|choice| (*choice).clone());
            return match choice {
                Some(choice) => self.trigger_fetch_models_for_choice(&choice),
                None => self.trigger_fetch_models_for_filter(fallback.as_deref()),
            };
        }
        let Some(picker) = self.model_picker.as_mut() else {
            return Action::None;
        };
        match key.code {
            KeyCode::Up => picker.selected = picker.selected.saturating_sub(1),
            KeyCode::Down => {
                let count = model_matching_with_provider(
                    &self.model_choices,
                    &picker.filter,
                    picker.provider_filter.as_deref(),
                )
                .len();
                picker.selected = (picker.selected + 1).min(count.saturating_sub(1));
            }
            KeyCode::Tab => {
                let providers = provider_names_from_choices(&self.model_choices);
                if !providers.is_empty() {
                    let next = match &picker.provider_filter {
                        None => Some(providers[0].clone()),
                        Some(current) => {
                            let idx = providers.iter().position(|p| p == current);
                            match idx {
                                Some(i) if i + 1 < providers.len() => {
                                    Some(providers[i + 1].clone())
                                }
                                _ => None,
                            }
                        }
                    };
                    picker.provider_filter = next;
                    picker.selected = 0;
                }
            }
            KeyCode::BackTab => {
                let providers = provider_names_from_choices(&self.model_choices);
                if !providers.is_empty() {
                    let prev = match &picker.provider_filter {
                        None => Some(providers.last().unwrap().clone()),
                        Some(current) => {
                            let idx = providers.iter().position(|p| p == current);
                            match idx {
                                Some(0) => None,
                                Some(i) => Some(providers[i - 1].clone()),
                                None => None,
                            }
                        }
                    };
                    picker.provider_filter = prev;
                    picker.selected = 0;
                }
            }
            KeyCode::Backspace => {
                picker.filter.pop();
                picker.selected = 0;
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                picker.filter.push(character);
                picker.selected = 0;
            }
            KeyCode::Enter => {
                let picked = {
                    let matches = model_matching_with_provider(
                        &self.model_choices,
                        &picker.filter,
                        picker.provider_filter.as_deref(),
                    );
                    matches
                        .get(picker.selected.min(matches.len().saturating_sub(1)))
                        .map(|model| (*model).clone())
                };
                self.model_picker = None;
                if let Some(model) = picked {
                    self.pick_model(model);
                }
            }
            _ => {}
        }
        Action::None
    }

    pub(crate) fn open_session_picker(&mut self) {
        if self.is_busy() || self.connect.is_some() {
            self.info("Finish the current turn before switching sessions.");
            return;
        }
        self.queue_session_entries();
        self.session_picker = Some(ListPicker::default());
    }

    /// `/session search <words>`: the session browser, filtered by what was
    /// said in each conversation, not only by its title.
    pub(crate) fn open_session_search(&mut self, query: &str) {
        self.open_session_picker();
        if let Some(picker) = self.session_picker.as_mut() {
            picker.filter = query.trim().to_owned();
            picker.selected = 0;
        }
    }

    /// Collect session paths and modification times without parsing JSON yet.
    /// `step_session_load` parses one file per tick so opening `/session`
    /// stays responsive even with many large transcripts.
    fn queue_session_entries(&mut self) {
        let mut paths: Vec<PathBuf> = Vec::new();
        if let Some(dir) = &self.sessions_dir {
            if let Ok(list) = fs::read_dir(dir) {
                paths.extend(
                    list.flatten()
                        .map(|entry| entry.path())
                        .filter(|path| path.extension().is_some_and(|x| x == "json")),
                );
            }
            if let Some(current) = &self.session_path {
                if !current.starts_with(dir) {
                    paths.push(current.clone());
                }
            }
        } else if let Some(current) = &self.session_path {
            paths.push(current.clone());
        }
        let mut pending: Vec<(PathBuf, Option<SystemTime>)> = paths
            .into_iter()
            .map(|path| {
                let modified = fs::metadata(&path)
                    .ok()
                    .and_then(|metadata| metadata.modified().ok());
                (path, modified)
            })
            .collect();
        pending.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
        pending.truncate(80);
        self.session_entries.clear();
        self.session_load_total = pending.len();
        self.session_load_queue = pending.into();
    }

    /// Parse one queued session JSON file per tick while the `/session` picker
    /// is open.
    pub(crate) fn step_session_load(&mut self) {
        if self.session_picker.is_none() {
            self.session_load_queue.clear();
            self.session_load_total = 0;
            return;
        }
        let Some((path, modified)) = self.session_load_queue.pop_front() else {
            return;
        };
        // A file deleted while the list is still loading never shows up.
        if !path.exists() {
            return;
        }
        let entry = session_entry_with_modified(path, modified);
        let is_current = self.session_path.as_ref() == Some(&entry.path);
        self.session_entries.push(entry);
        if is_current {
            if let Some(picker) = self.session_picker.as_mut() {
                if picker.filter.is_empty() && picker.selected == 0 {
                    picker.selected = self.session_entries.len().saturating_sub(1);
                }
            }
        }
    }

    /// `(loaded, total)` while `/session` is still reading JSON files.
    pub(crate) fn session_load_progress(&self) -> Option<(usize, usize)> {
        (!self.session_load_queue.is_empty())
            .then_some((self.session_entries.len(), self.session_load_total))
    }

    pub(crate) fn session_matches(&self) -> Vec<SessionEntry> {
        let filter = self
            .session_picker
            .as_ref()
            .map_or("", |picker| picker.filter.as_str());
        session_matching(&self.session_entries, filter)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Rows shown in the `/session` popup for its current filter.
    pub(crate) fn session_picker_count(&self) -> usize {
        self.session_matches().len()
    }

    /// The row the session browser has selected: the one Delete acts on.
    fn selected_session_path(&self, picker: &ListPicker) -> Option<PathBuf> {
        let matches = session_matching(&self.session_entries, &picker.filter);
        matches
            .get(picker.selected.min(matches.len().saturating_sub(1)))
            .map(|entry| entry.path.clone())
    }

    pub(crate) fn handle_session_picker_key(&mut self, key: KeyEvent) -> Action {
        // Editing a clone and writing it back keeps the borrow rules simple:
        // helper methods borrow the whole App, not single fields.
        let Some(mut picker) = self.session_picker.clone() else {
            return Action::None;
        };
        // A pending delete owns the keyboard until it is answered, so the next
        // keystroke can never remove a file by accident.
        if let Some(path) = picker.delete_confirm.clone() {
            match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                    picker.delete_confirm = None;
                    self.session_picker = Some(picker);
                    self.delete_session(path);
                }
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                    picker.delete_confirm = None;
                    self.session_picker = Some(picker);
                }
                _ => {}
            }
            return Action::None;
        }
        if key.code == KeyCode::Esc {
            self.session_picker = None;
            self.session_load_queue.clear();
            self.session_load_total = 0;
            return Action::None;
        }
        match key.code {
            KeyCode::Up => picker.selected = picker.selected.saturating_sub(1),
            KeyCode::Down => {
                let count = session_matching(&self.session_entries, &picker.filter).len();
                picker.selected = (picker.selected + 1).min(count.saturating_sub(1));
            }
            KeyCode::Backspace => {
                picker.filter.pop();
                picker.selected = 0;
            }
            // Delete asks first; Ctrl+D does the same for keyboards whose
            // delete key sends a backspace.
            KeyCode::Delete => {
                let target = self.selected_session_path(&picker);
                picker.delete_confirm = target;
            }
            KeyCode::Char('d' | 'D') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                let target = self.selected_session_path(&picker);
                picker.delete_confirm = target;
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                picker.filter.push(character);
                picker.selected = 0;
            }
            KeyCode::Enter => {
                let matches = session_matching(&self.session_entries, &picker.filter);
                let target = matches
                    .get(picker.selected.min(matches.len().saturating_sub(1)))
                    .map(|entry| entry.path.clone());
                self.session_picker = None;
                self.session_load_queue.clear();
                self.session_load_total = 0;
                if let Some(path) = target {
                    self.switch_session(path);
                }
                return Action::None;
            }
            _ => return Action::None,
        }
        self.session_picker = Some(picker);
        Action::None
    }

    /// Remove a saved session from disk and from the `/session` browser.
    ///
    /// Deleting the session that is open moves to a fresh one first: the file
    /// being removed is the one it saves to, so a later save would recreate
    /// it.
    pub(crate) fn delete_session(&mut self, path: PathBuf) {
        if self.is_busy() {
            self.info("Finish the current turn before deleting a session.");
            return;
        }
        let title = self
            .session_entries
            .iter()
            .find(|entry| entry.path == path)
            .map(|entry| entry.title.clone())
            .unwrap_or_else(|| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "session".to_owned())
            });
        let current = self.session_path.as_ref() == Some(&path);
        if current {
            self.new_session();
            match self.session_path.clone() {
                // No sessions directory: the conversation is kept, in memory only.
                Some(fresh) if fresh == path => self.session_path = None,
                Some(fresh) => {
                    // Write the new file and wait for it, so a save still
                    // queued for the deleted path is dropped before returning.
                    self.session_saver
                        .save_and_wait(fresh, self.session.clone());
                }
                None => {}
            }
        }
        // A file that is already gone still leaves the list, so the row never
        // points at nothing.
        let removed = match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
        match removed {
            Ok(()) => {
                self.session_entries.retain(|entry| entry.path != path);
                if let Some(picker) = self.session_picker.as_mut() {
                    let count = session_matching(&self.session_entries, &picker.filter).len();
                    picker.selected = picker.selected.min(count.saturating_sub(1));
                }
                self.info(if current {
                    format!("Deleted “{title}” · started a new session")
                } else {
                    format!("Deleted “{title}”")
                });
            }
            Err(error) => self.error(format!("Could not delete “{title}”: {error}")),
        }
    }

    /// Swap in the saved session at `path`; future saves go there too.
    pub(crate) fn switch_session(&mut self, path: PathBuf) {
        if Some(&path) == self.session_path.as_ref() {
            return;
        }
        match Session::load(&path) {
            Ok(session) => {
                self.session = session;
                self.session_path = Some(path);
                self.reset_session_view();
                self.save_session();
                self.info(format!("Loaded: {}", self.session.title));
            }
            Err(error) => self.error(format!("Could not load session: {error:#}")),
        }
    }

    /// State that belongs to the view of one session, reset on `/session new` or switch.
    /// Parked subagent reports go with the session they belong to, so a
    /// report from the old conversation never lands in the new one. Parked
    /// talk messages go with it for the same reason.
    pub(crate) fn reset_session_view(&mut self) {
        self.scroll = 0;
        self.follow_tail = true;
        self.pending_scroll_to_message = None;
        self.timeline_picker = None;
        self.notice = None;
        self.pending_tools.clear();
        self.approval = None;
        self.approved_tools.clear();
        self.markdown_cache.clear();
        self.tool_frames.clear();
        self.prompt_started = None;
        self.pending_reports.clear();
        self.pending_talks.clear();
    }

    /// After the first completed reply, ask the model for a short title;
    /// it replaces the prompt-derived fallback and lands back through
    /// on_session_title.
    pub(crate) fn maybe_name_session(&mut self) -> Action {
        if !self.backend.is_configured()
            || self.backend.model().trim().is_empty()
            || self.session.auto_named
        {
            return Action::None;
        }
        let excerpt = |text: &str| -> String {
            text.split('\n')
                .find(|line| !line.trim().is_empty())
                .unwrap_or("")
                .trim()
                .chars()
                .take(400)
                .collect()
        };
        let Some(user) = self
            .session
            .messages
            .iter()
            .find(|message| message.role == Role::User && !message.content.trim().is_empty())
        else {
            return Action::None;
        };
        let Some(reply) =
            self.session.messages.iter().find(|message| {
                message.role == Role::Assistant && !message.content.trim().is_empty()
            })
        else {
            return Action::None;
        };
        // Sent exactly once: a failed request is never retried.
        self.session.auto_named = true;
        Action::NameSession {
            task: format!(
                "Name this conversation with a title of at most five words, capitalized, \
                 no quotes and no final period.\n\nUser message:\n{}\n\nAssistant reply:\n{}\n\n\
                 Answer with only the title.",
                excerpt(&user.content),
                excerpt(&reply.content),
            ),
        }
    }

    /// Result of the background naming request, handled in the main loop.
    /// The id keeps a fast `/session` switch from stealing another session's name.
    pub(crate) fn on_session_title(&mut self, session_id: u64, raw: String) {
        if self.session.id != session_id {
            return;
        }
        let title: String = raw
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
            .trim_matches(|character: char| matches!(character, '"' | '\'' | '`' | '*' | '#'))
            .chars()
            .take(48)
            .collect();
        let title = title.trim();
        if title.is_empty() || title.eq_ignore_ascii_case("new session") {
            return;
        }
        self.session.title = title.to_owned();
        self.save_session();
    }

    /// `/revert` with no argument: a popup over every prompt sent this
    /// session. Picking one truncates the session back to it and refills the
    /// composer for editing.
    pub(crate) fn open_revert_picker(&mut self) {
        if !self
            .session
            .messages
            .iter()
            .any(|message| message.role == Role::User && !message.content.trim().is_empty())
        {
            self.info("Nothing to revert — no prompts sent yet.");
            return;
        }
        self.revert_picker = Some(ListPicker::default());
    }

    /// `/timeline`: a popup over every prompt sent this session. Picking one
    /// scrolls the transcript directly to that prompt without modifying history.
    pub(crate) fn open_timeline_picker(&mut self) {
        if !self
            .session
            .messages
            .iter()
            .any(|message| message.role == Role::User && !message.content.trim().is_empty())
        {
            self.info("Nothing in timeline — no prompts sent yet.");
            return;
        }
        self.timeline_picker = Some(ListPicker::default());
    }

    /// `/timeline` rows, newest first: (message index, first-line excerpt).
    pub(crate) fn timeline_matches(&self) -> Vec<(usize, String)> {
        let filter = self
            .timeline_picker
            .as_ref()
            .map_or("", |picker| picker.filter.as_str());
        let filter = filter.to_ascii_lowercase();
        let mut matches: Vec<(usize, String)> = self
            .session
            .messages
            .iter()
            .enumerate()
            .filter(|(_, message)| message.role == Role::User && !message.content.trim().is_empty())
            .map(|(index, message)| {
                (
                    index,
                    message
                        .content
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_owned(),
                )
            })
            .filter(|(_, excerpt)| {
                filter.is_empty() || excerpt.to_ascii_lowercase().contains(&filter)
            })
            .collect();
        matches.reverse();
        matches
    }

    /// Rows shown in the `/timeline` popup for its current filter.
    pub(crate) fn timeline_picker_count(&self) -> usize {
        self.timeline_matches().len()
    }

    pub(crate) fn handle_timeline_picker_key(&mut self, key: KeyEvent) -> Action {
        if key.code == KeyCode::Esc {
            self.timeline_picker = None;
            return Action::None;
        }
        let Some(mut picker) = self.timeline_picker.clone() else {
            return Action::None;
        };
        match key.code {
            KeyCode::Up => picker.selected = picker.selected.saturating_sub(1),
            KeyCode::Down => {
                let count = self.timeline_matches().len();
                picker.selected = (picker.selected + 1).min(count.saturating_sub(1));
            }
            KeyCode::Backspace => {
                picker.filter.pop();
                picker.selected = 0;
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                picker.filter.push(character);
                picker.selected = 0;
            }
            KeyCode::Enter => {
                let matches = self.timeline_matches();
                let target = matches
                    .get(picker.selected.min(matches.len().saturating_sub(1)))
                    .map(|(index, _)| *index);
                self.timeline_picker = None;
                if let Some(index) = target {
                    self.jump_to_prompt(index);
                }
                return Action::None;
            }
            _ => return Action::None,
        }
        self.timeline_picker = Some(picker);
        Action::None
    }

    /// Scroll the transcript to the prompt at `index` on the next render.
    pub(crate) fn jump_to_prompt(&mut self, index: usize) {
        if index >= self.session.messages.len() || self.session.messages[index].role != Role::User {
            return;
        }
        self.pending_scroll_to_message = Some(index);
        self.follow_tail = false;
    }

    /// `/revert` rows, newest first: (message index, first-line excerpt).
    pub(crate) fn revert_matches(&self) -> Vec<(usize, String)> {
        let filter = self
            .revert_picker
            .as_ref()
            .map_or("", |picker| picker.filter.as_str());
        let filter = filter.to_ascii_lowercase();
        let mut matches: Vec<(usize, String)> = self
            .session
            .messages
            .iter()
            .enumerate()
            .filter(|(_, message)| message.role == Role::User && !message.content.trim().is_empty())
            .map(|(index, message)| {
                (
                    index,
                    message
                        .content
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_owned(),
                )
            })
            .filter(|(_, excerpt)| {
                filter.is_empty() || excerpt.to_ascii_lowercase().contains(&filter)
            })
            .collect();
        matches.reverse();
        matches
    }

    /// Rows shown in the `/revert` popup for its current filter.
    pub(crate) fn revert_picker_count(&self) -> usize {
        self.revert_matches().len()
    }

    pub(crate) fn handle_revert_picker_key(&mut self, key: KeyEvent) -> Action {
        if key.code == KeyCode::Esc {
            self.revert_picker = None;
            return Action::None;
        }
        let Some(mut picker) = self.revert_picker.clone() else {
            return Action::None;
        };
        match key.code {
            KeyCode::Up => picker.selected = picker.selected.saturating_sub(1),
            KeyCode::Down => {
                let count = self.revert_matches().len();
                picker.selected = (picker.selected + 1).min(count.saturating_sub(1));
            }
            KeyCode::Backspace => {
                picker.filter.pop();
                picker.selected = 0;
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                picker.filter.push(character);
                picker.selected = 0;
            }
            KeyCode::Enter => {
                let matches = self.revert_matches();
                let target = matches
                    .get(picker.selected.min(matches.len().saturating_sub(1)))
                    .map(|(index, _)| *index);
                self.revert_picker = None;
                if let Some(index) = target {
                    self.perform_revert(index);
                }
                return Action::None;
            }
            _ => return Action::None,
        }
        self.revert_picker = Some(picker);
        Action::None
    }

    /// Cut the session back to the prompt at `index`: the prompt and every
    /// reply after it leave the history, its text (and any pasted images)
    /// return to the composer, and the next send re-runs from there.
    pub(crate) fn perform_revert(&mut self, index: usize) {
        if index >= self.session.messages.len() || self.session.messages[index].role != Role::User {
            return;
        }
        let total = self.session.messages.len();
        let message = self.session.messages[index].clone();
        if index == 0 {
            self.session.summary = None;
        }
        self.session.messages.truncate(index);
        self.reset_session_view();
        self.input.set(message.content);
        for image in &message.images {
            let attachment = format!("paste-{}.png", self.next_image);
            self.next_image += 1;
            let placeholder = format!("[Image {}]", self.attachments.len() + 1);
            self.attachments.push(ImageAttachment {
                name: attachment.clone(),
                data: image.data.clone(),
                thumbnail: image.thumbnail,
            });
            self.image_paths.insert(
                placeholder.clone(),
                PastedImage {
                    path: None,
                    attachment,
                },
            );
            self.input.insert_str(&placeholder);
        }
        self.save_session();
        self.info(format!(
            "Editing message {} of {total} — edit and send to re-run from here.",
            index + 1
        ));
    }
}

/// Filter state of the `/model` popup.
#[derive(Debug, Clone, Default)]
pub struct ListPicker {
    pub filter: String,
    pub selected: usize,
    pub provider_filter: Option<String>,
    /// `/session` browser only: the row waiting for a `y` before its file is
    /// removed. Every other picker leaves this `None`.
    pub delete_confirm: Option<PathBuf>,
}

/// One row of the `/models` popup: a model on any connected provider.
#[derive(Clone, Debug)]
pub struct ModelChoice {
    pub provider: String,
    pub base_url: String,
    pub id: String,
    pub name: String,
    /// True when the row belongs to the provider the session is using now.
    pub active_provider: bool,
}

/// One row of the `/models` popup: a provider section header or a model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ModelRow {
    /// Header naming the provider of the models below it.
    Header(String),
    /// Index into the filtered model list.
    Model(usize),
}

pub(crate) fn provider_names_from_choices(choices: &[ModelChoice]) -> Vec<String> {
    let mut names = Vec::new();
    for choice in choices {
        if !names.iter().any(|n| n == &choice.provider) {
            names.push(choice.provider.clone());
        }
    }
    names
}

/// Saved models matching the picker filter, in stored order.
#[allow(dead_code)]
pub(crate) fn model_matching<'a>(models: &'a [ModelChoice], filter: &str) -> Vec<&'a ModelChoice> {
    model_matching_with_provider(models, filter, None)
}

/// Saved models matching the picker filter and optional provider filter, in stored order.
pub(crate) fn model_matching_with_provider<'a>(
    models: &'a [ModelChoice],
    filter: &str,
    provider_filter: Option<&str>,
) -> Vec<&'a ModelChoice> {
    let filter = filter.to_ascii_lowercase();
    models
        .iter()
        .filter(|model| {
            if let Some(pf) = provider_filter {
                if !model.provider.eq_ignore_ascii_case(pf) {
                    return false;
                }
            }
            filter.is_empty()
                || model.name.to_ascii_lowercase().contains(&filter)
                || model.id.to_ascii_lowercase().contains(&filter)
                || (provider_filter.is_none()
                    && model.provider.to_ascii_lowercase().contains(&filter))
        })
        .collect()
}

/// One row of the `/session` popup: a saved session file with its title and
/// the words said in it, so the filter can search the conversation itself
/// instead of only its name.
#[derive(Clone)]
pub struct SessionEntry {
    pub path: PathBuf,
    pub title: String,
    pub modified: Option<SystemTime>,
    /// User and assistant text of the session, flattened and capped. Searched
    /// in memory so a keystroke never re-reads a session file; `Arc` so the
    /// picker hands out rows without copying the text.
    search: std::sync::Arc<str>,
}

/// How much of one conversation the picker keeps searchable.
/// shortcut: only this much of a session is indexed, so a search in a very
/// long conversation matches its opening; raise it (or index per message and
/// match lazily) when sessions routinely run past it.
const SEARCH_CAP: usize = 32_000;

impl SessionEntry {
    /// The words that matched inside the conversation, cut to one line around
    /// the hit. None when the title already explains the match, so a title hit
    /// reads exactly as it did before content search existed.
    pub(crate) fn snippet(&self, filter: &str) -> Option<String> {
        let filter = filter.trim().to_ascii_lowercase();
        if filter.is_empty() || self.title.to_ascii_lowercase().contains(&filter) {
            return None;
        }
        let at = find_ignore_ascii_case(&self.search, &filter)?;
        Some(around(&self.search, at, 40))
    }
}

/// Byte offset of `needle` in `haystack`, matched without ASCII case. Both a
/// typed filter and source code are ASCII often enough that this beats
/// lowercasing a whole transcript on every keystroke.
fn find_ignore_ascii_case(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let nee = needle.as_bytes();
    if nee.is_empty() || nee.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - nee.len()).find(|&at| hay[at..at + nee.len()].eq_ignore_ascii_case(nee))
}

/// About `width` characters of `text` around `at`, flattened onto one line
/// with an ellipsis where it was cut.
fn around(text: &str, at: usize, width: usize) -> String {
    let mut start = at.saturating_sub(width / 2);
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let window: String = text[start..]
        .chars()
        .map(|character| match character {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        })
        .collect();
    let window = window.trim_start();
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(window.chars().take(width));
    if window.chars().count() > width {
        out.push('…');
    }
    out
}

/// What the picker reads out of a session file: the title, and the words of
/// the conversation. Tool results, reasoning and images are skipped.
#[derive(Default, serde::Deserialize)]
struct SessionProbe {
    #[serde(default)]
    title: String,
    #[serde(default)]
    messages: Vec<ProbeMessage>,
}

#[derive(Default, serde::Deserialize)]
struct ProbeMessage {
    #[serde(default)]
    role: Option<crate::session::Role>,
    #[serde(default)]
    content: String,
}

pub(crate) fn session_entry_with_modified(
    path: PathBuf,
    modified: Option<SystemTime>,
) -> SessionEntry {
    let probe = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<SessionProbe>(&text).ok())
        .unwrap_or_default();
    let title = probe.title.trim().to_owned();
    let title = if title.is_empty() {
        "Untitled".to_owned()
    } else {
        title
    };
    SessionEntry {
        path,
        title,
        modified,
        search: conversation(&probe.messages).into(),
    }
}

/// The user and assistant words of a session, on one line and capped.
fn conversation(messages: &[ProbeMessage]) -> String {
    let mut text = String::new();
    for message in messages {
        if !matches!(
            message.role,
            Some(crate::session::Role::User | crate::session::Role::Assistant)
        ) {
            continue;
        }
        let content = message.content.trim();
        if content.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.extend(content.chars().filter(|character| *character != '\u{0}'));
        if text.chars().count() >= SEARCH_CAP {
            break;
        }
    }
    text.chars().take(SEARCH_CAP).collect()
}

/// Saved sessions matching the picker filter, newest first. The filter is
/// matched against the title and against what was said in the session.
pub(crate) fn session_matching<'a>(
    sessions: &'a [SessionEntry],
    filter: &str,
) -> Vec<&'a SessionEntry> {
    let filter = filter.trim().to_ascii_lowercase();
    sessions
        .iter()
        .filter(|entry| {
            filter.is_empty()
                || entry.title.to_ascii_lowercase().contains(&filter)
                || find_ignore_ascii_case(&entry.search, &filter).is_some()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{ListPicker, ModelChoice, ModelRow, model_matching};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn model_matching_filters_on_name_id_and_provider() {
        let choice = |provider: &str, id: &str, name: &str| ModelChoice {
            provider: provider.to_owned(),
            base_url: "https://example.test/v1".to_owned(),
            id: id.to_owned(),
            name: name.to_owned(),
            active_provider: provider == "active",
        };
        let models = vec![
            choice("active", "glm-4.7", "GLM 4.7"),
            choice("active", "gpt-5.2", ""),
            choice("other", "claude-haiku", "Claude Haiku"),
        ];

        assert_eq!(
            model_matching(&models, "").len(),
            3,
            "empty filter keeps everything"
        );
        let found = model_matching(&models, "GLM");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "glm-4.7");
        let found = model_matching(&models, "gpt");
        assert_eq!(found.len(), 1, "matches the id when the name is empty");
        assert_eq!(found[0].id, "gpt-5.2");
        let found = model_matching(&models, "other");
        assert_eq!(found.len(), 1, "filters by provider too");
        assert_eq!(found[0].id, "claude-haiku");
        assert!(model_matching(&models, "llama").is_empty());

        let found = super::model_matching_with_provider(&models, "", Some("active"));
        assert_eq!(found.len(), 2, "filters down to active provider only");
        let found = super::model_matching_with_provider(&models, "claude", Some("active"));
        assert!(found.is_empty(), "provider filter takes precedence");
    }

    #[test]
    fn model_picker_rows_group_by_provider_on_the_all_view() {
        use crate::app::App;
        use crate::backend::Backend;
        use crate::config::{AuthKind, Config, ProviderKind};
        use crate::session::Session;
        use std::path::PathBuf;

        let config = Config {
            provider: ProviderKind::OpenAi,
            protocol: crate::config::Protocol::ChatCompletions,
            provider_label: "OpenAI".to_owned(),
            model: "gpt-4o".to_owned(),
            base_url: "https://api.openai.com/v1".to_owned(),
            api_key: Some("test-key".to_owned()),
            auth: AuthKind::Bearer,
            models: Vec::new(),
            system_prompt: None,
            custom_providers: Vec::new(),
            session_path: None,
            sessions_dir: None,
            config_path: PathBuf::new(),
            tavily_api_key: None,
            auto_compact: false,
            reasoning_effort: None,
            theme: "dark".to_owned(),
            permission: None,
            diff_sides: None,
            music: false,
            image_url: None,
            http2: true,
            proxy: None,
            ca_bundle: None,
            headers: Default::default(),
            chat_url: None,
            isolate: false,
        };
        let backend = Backend::new(&config).expect("backend");
        let mut app = App::new(
            Session::new(),
            backend,
            None,
            None,
            PathBuf::new(),
            Vec::new(),
            None,
            false,
        );
        let choice = |provider: &str, id: &str| ModelChoice {
            provider: provider.to_owned(),
            base_url: "https://example.test/v1".to_owned(),
            id: id.to_owned(),
            name: id.to_owned(),
            active_provider: provider == "OpenAI",
        };
        app.model_choices = vec![
            choice("OpenAI", "gpt-4o"),
            choice("OpenAI", "gpt-4o-mini"),
            choice("Groq", "llama-3"),
            choice("OpenAI", "o3"),
        ];
        app.model_picker = Some(ListPicker::default());

        // All view: one header per provider (first-seen order), models keep
        // their stored order inside their provider's section.
        let rows = app.model_picker_rows();
        assert_eq!(
            rows,
            vec![
                ModelRow::Header("OpenAI".to_owned()),
                ModelRow::Model(0),
                ModelRow::Model(1),
                ModelRow::Model(3),
                ModelRow::Header("Groq".to_owned()),
                ModelRow::Model(2),
            ]
        );

        // A cycled provider keeps the flat list, no headers.
        app.model_picker = Some(ListPicker {
            provider_filter: Some("Groq".to_owned()),
            ..ListPicker::default()
        });
        assert_eq!(app.model_picker_rows(), vec![ModelRow::Model(0)]);
    }

    #[test]
    fn the_session_filter_searches_what_was_said_too() {
        use crate::session::{Message, Role};

        let dir = crate::temp::unique_dir("yopes-session-search");
        let mut parser = crate::session::Session::new();
        parser.title = "Parser refactor".to_owned();
        parser
            .messages
            .push(Message::new(Role::User, "the lexer chokes on braces"));
        parser
            .messages
            .push(Message::new(Role::Assistant, "fixed in the tokenizer"));
        parser.save(&dir.join("a.json")).unwrap();
        let mut provider = crate::session::Session::new();
        provider.title = "Provider setup".to_owned();
        provider
            .messages
            .push(Message::new(Role::User, "connect a custom endpoint"));
        provider.save(&dir.join("b.json")).unwrap();

        let mut app = crate::app::turn::tests::test_app();
        app.sessions_dir = Some(dir.clone());
        app.session_path = Some(dir.join("a.json"));
        // A word only said in the conversation finds the session.
        app.command("/session search tokenizer");
        for _ in 0..3 {
            app.tick();
        }
        let rows = app.session_matches();
        assert_eq!(rows.len(), 1, "one content match");
        assert_eq!(rows[0].title, "Parser refactor");
        // The row says what matched; a title hit needs no explanation.
        let snippet = rows[0].snippet("tokenizer").expect("snippet");
        assert!(snippet.contains("tokenizer"), "{snippet}");
        assert!(rows[0].snippet("parser").is_none());
        // Case does not matter: the filter is folded before it is matched.
        assert!(rows[0].snippet("FIXED").is_some());
        app.command("/session search FIXED");
        for _ in 0..3 {
            app.tick();
        }
        assert_eq!(app.session_picker_count(), 1);
        app.command("/session search zebra");
        for _ in 0..3 {
            app.tick();
        }
        assert_eq!(app.session_picker_count(), 0);

        let _ = std::fs::remove_dir_all(dir);
    }

    /// A filtered session row that matched on content shows the words that
    /// matched, and the row math holds on a narrow terminal.
    #[test]
    fn a_content_match_shows_its_words_in_the_picker_row() {
        use crate::session::{Message, Role};
        use ratatui::{Terminal, backend::TestBackend};

        let dir = crate::temp::unique_dir("yopes-picker-snippet");
        let mut session = crate::session::Session::new();
        session.title = "Parser refactor".to_owned();
        session
            .messages
            .push(Message::new(Role::User, "the lexer chokes on braces"));
        session
            .messages
            .push(Message::new(Role::Assistant, "fixed in the tokenizer"));
        session.save(&dir.join("a.json")).unwrap();

        let mut app = crate::app::test_app();
        app.sessions_dir = Some(dir.clone());
        app.command("/session search tokenizer");
        app.step_session_load();
        assert_eq!(app.session_picker_count(), 1, "the content match shows up");

        for width in [60u16, 100] {
            let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
            terminal
                .draw(|frame| crate::ui::draw(frame, &mut app))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let screen: String = (0..16)
                .map(|row| {
                    (0..width)
                        .map(|column| buffer[(column, row)].symbol().to_string())
                        .collect::<String>()
                })
                .collect::<Vec<String>>()
                .join("\n");
            assert!(screen.contains("Parser refactor"), "{width}: {screen}");
            if width >= 60 {
                assert!(screen.contains("tokenizer"), "{width}: {screen}");
            }
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    /// Ctrl+R in `/models` refreshes the provider the row under the cursor
    /// belongs to, not the endpoint connected at the top of the list.
    #[test]
    fn refreshing_models_fetches_the_provider_under_the_cursor() {
        use crate::app::{Action, test_app};
        use crate::config::{AuthKind, CustomProvider, Protocol};
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut app = test_app();
        app.custom_providers = vec![CustomProvider {
            id: "alpha".to_owned(),
            name: "Alpha".to_owned(),
            base_url: "https://alpha.test/v1".to_owned(),
            auth: AuthKind::Bearer,
            protocol: Protocol::ChatCompletions,
            models: Vec::new(),
            models_url: None,
            token: Some("alpha-key".to_owned()),
            encrypted: false,
            secret: Default::default(),
        }];
        let choice = |provider: &str, base_url: &str, id: &str, active| ModelChoice {
            provider: provider.to_owned(),
            base_url: base_url.to_owned(),
            id: id.to_owned(),
            name: id.to_owned(),
            active_provider: active,
        };
        app.model_choices = vec![
            choice("OpenAI", app.backend.base_url(), "gpt-4o", true),
            choice("Alpha", "https://alpha.test/v1", "alpha-1", false),
        ];
        // The cursor sits on Alpha's row, under the connected provider on top.
        app.model_picker = Some(ListPicker {
            filter: String::new(),
            selected: 1,
            provider_filter: None,
            ..ListPicker::default()
        });
        match app.handle_model_picker_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL))
        {
            Action::FetchCustomModels { base_url, url, .. } => {
                assert_eq!(base_url.as_deref(), Some("https://alpha.test/v1"));
                assert!(url.contains("alpha.test"), "fetched {url}");
            }
            _ => panic!("ctrl+r did not fetch the row's provider"),
        }
    }

    /// Ctrl+R after walking the list with the arrow keys fetches the provider
    /// the highlight has actually reached, not the first one in the list.
    #[test]
    fn refreshing_models_follows_the_keyboard_down_the_list() {
        use crate::app::{Action, test_app};
        use crate::config::{AuthKind, CustomProvider, Protocol};
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let provider = |name: &str, base: &str, key: &str| CustomProvider {
            id: name.to_ascii_lowercase(),
            name: name.to_owned(),
            base_url: base.to_owned(),
            auth: AuthKind::Bearer,
            protocol: Protocol::ChatCompletions,
            models: Vec::new(),
            models_url: None,
            token: Some(key.to_owned()),
            encrypted: false,
            secret: Default::default(),
        };
        let mut app = test_app();
        app.custom_providers = vec![
            provider("Alpha", "https://alpha.test/v1", "alpha-key"),
            provider("Beta", "https://beta.test/v1", "beta-key"),
        ];
        let choice = |provider: &str, base_url: &str, id: &str, active| ModelChoice {
            provider: provider.to_owned(),
            base_url: base_url.to_owned(),
            id: id.to_owned(),
            name: id.to_owned(),
            active_provider: active,
        };
        app.model_choices = vec![
            choice("OpenAI", app.backend.base_url(), "gpt-4o", true),
            choice("Alpha", "https://alpha.test/v1", "alpha-1", false),
            choice("Alpha", "https://alpha.test/v1", "alpha-2", false),
            choice("Beta", "https://beta.test/v1", "beta-1", false),
        ];
        app.model_picker = Some(ListPicker::default());
        for _ in 0..3 {
            app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        match app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)) {
            Action::FetchCustomModels { base_url, url, .. } => {
                assert_eq!(base_url.as_deref(), Some("https://beta.test/v1"));
                assert!(url.contains("beta.test"), "fetched {url}");
            }
            _ => panic!("ctrl+r did not fetch the provider under the highlight"),
        }
    }

    /// Two endpoints can share a provider name. Refreshing must follow the
    /// endpoint of the highlighted row, not the first provider that matches
    /// the name.
    #[test]
    fn refreshing_models_targets_the_endpoint_not_just_the_name() {
        use crate::app::{Action, test_app};
        use crate::config::{AuthKind, CustomProvider, Protocol};
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let provider = |name: &str, base: &str| CustomProvider {
            id: name.to_ascii_lowercase(),
            name: name.to_owned(),
            base_url: base.to_owned(),
            auth: AuthKind::Bearer,
            protocol: Protocol::ChatCompletions,
            models: Vec::new(),
            models_url: None,
            token: Some("key".to_owned()),
            encrypted: false,
            secret: Default::default(),
        };
        let mut app = test_app();
        app.custom_providers = vec![
            provider("Proxy", "https://proxy-one.test/v1"),
            provider("Proxy", "https://proxy-two.test/v1"),
        ];
        let choice = |base_url: &str, id: &str| ModelChoice {
            provider: "Proxy".to_owned(),
            base_url: base_url.to_owned(),
            id: id.to_owned(),
            name: id.to_owned(),
            active_provider: false,
        };
        app.model_choices = vec![
            choice("https://proxy-one.test/v1", "one-1"),
            choice("https://proxy-two.test/v1", "two-1"),
        ];
        app.model_picker = Some(ListPicker {
            selected: 1,
            ..ListPicker::default()
        });
        match app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)) {
            Action::FetchCustomModels { base_url, url, .. } => {
                assert_eq!(base_url.as_deref(), Some("https://proxy-two.test/v1"));
                assert!(url.contains("proxy-two.test"), "fetched {url}");
            }
            _ => panic!("ctrl+r did not fetch the highlighted endpoint"),
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// Delete in the session browser only removes a file once the question is
    /// answered with `y`; `esc` and `n` leave it alone.
    #[test]
    fn the_session_browser_deletes_a_saved_session_after_a_confirmation() {
        let dir = crate::temp::unique_dir("yopes-session-delete");
        let mut doomed = crate::session::Session::new();
        doomed.title = "Old experiment".to_owned();
        doomed.save(&dir.join("a.json")).unwrap();
        let mut kept = crate::session::Session::new();
        kept.title = "Keep me".to_owned();
        kept.save(&dir.join("b.json")).unwrap();

        let mut app = crate::app::turn::tests::test_app();
        app.sessions_dir = Some(dir.clone());
        app.session_path = Some(dir.join("b.json"));
        app.command("/session list");
        for _ in 0..3 {
            app.tick();
        }
        assert_eq!(app.session_picker_count(), 2);
        let selected = app
            .session_matches()
            .iter()
            .position(|entry| entry.title == "Old experiment")
            .expect("the doomed row");
        app.session_picker.as_mut().unwrap().selected = selected;

        // Delete asks, and Esc keeps the browser and the file.
        app.handle_session_picker_key(key(KeyCode::Delete));
        assert!(
            app.session_picker
                .as_ref()
                .unwrap()
                .delete_confirm
                .is_some()
        );
        app.handle_session_picker_key(key(KeyCode::Esc));
        assert!(app.session_picker.is_some(), "esc keeps the browser open");
        assert!(dir.join("a.json").exists(), "nothing is removed yet");

        // n cancels the same way.
        app.handle_session_picker_key(key(KeyCode::Delete));
        app.handle_session_picker_key(key(KeyCode::Char('n')));
        assert!(dir.join("a.json").exists());
        assert!(
            app.session_picker
                .as_ref()
                .unwrap()
                .delete_confirm
                .is_none()
        );

        // y removes the file and its row, and leaves the browser open.
        app.handle_session_picker_key(key(KeyCode::Delete));
        app.handle_session_picker_key(key(KeyCode::Char('y')));
        assert!(!dir.join("a.json").exists());
        assert!(dir.join("b.json").exists(), "the other session stays");
        assert_eq!(app.session_picker_count(), 1);
        assert!(app.session_picker.is_some());

        // Ctrl+D asks for the same confirmation.
        let mut app_again = crate::app::turn::tests::test_app();
        app_again.sessions_dir = Some(dir.clone());
        app_again.session_path = Some(dir.join("c.json"));
        app_again.command("/session list");
        for _ in 0..2 {
            app_again.tick();
        }
        app_again
            .handle_session_picker_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        assert!(
            app_again
                .session_picker
                .as_ref()
                .unwrap()
                .delete_confirm
                .is_some()
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    /// The session browser marks the row Delete picked and says what `y`
    /// does, so the removal is never a surprise.
    #[test]
    fn the_session_browser_shows_the_delete_confirmation() {
        use crate::session::{Message, Role};
        use ratatui::{Terminal, backend::TestBackend};

        let dir = crate::temp::unique_dir("yopes-session-delete-ui");
        let path = dir.join("a.json");
        let mut session = crate::session::Session::new();
        session.title = "Old experiment".to_owned();
        session.messages.push(Message::new(Role::User, "try it"));
        session.save(&path).unwrap();

        let mut app = crate::app::turn::tests::test_app();
        app.sessions_dir = Some(dir.clone());
        app.session_path = Some(path.clone());
        app.command("/session list");
        for _ in 0..2 {
            app.tick();
        }
        app.session_picker.as_mut().unwrap().delete_confirm = Some(path.clone());

        let width = 80u16;
        let height = 24u16;
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let painted: String = (0..height)
            .map(|row| {
                (0..width)
                    .map(|column| {
                        terminal.backend().buffer()[(column, row)]
                            .symbol()
                            .to_string()
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            painted.contains("delete it? y/enter delete"),
            "the question the answer belongs to: {painted}"
        );
        assert!(
            painted.contains("✗ Old experiment"),
            "the row about to go is marked: {painted}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    /// Deleting the session that is open moves to a fresh file, and a save
    /// still queued for the deleted path does not bring it back.
    #[test]
    fn deleting_the_open_session_never_recreates_its_file() {
        use crate::session::{Message, Role};

        let dir = crate::temp::unique_dir("yopes-session-delete-open");
        let path = dir.join("open.json");
        let mut open = crate::session::Session::new();
        open.title = "Open one".to_owned();
        open.messages.push(Message::new(Role::User, "hello"));
        open.save(&path).unwrap();

        let mut app = crate::app::turn::tests::test_app();
        app.sessions_dir = Some(dir.clone());
        app.session_path = Some(path.clone());
        app.session = crate::session::Session::load(&path).unwrap();
        // A snapshot for the open session is in flight when it is deleted.
        app.save_session();
        app.delete_session(path.clone());

        assert!(!path.exists(), "the file is gone");
        assert_ne!(app.session_path.as_ref(), Some(&path));
        let fresh = app.session_path.clone().expect("a fresh session file");
        assert!(fresh.exists(), "the fresh session is saved");
        assert!(app.session.messages.is_empty(), "a new session started");

        // Later saves land in the fresh file, never in the deleted one.
        app.save_session();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!path.exists(), "the deleted file stays deleted");

        let _ = std::fs::remove_dir_all(dir);
    }
}
