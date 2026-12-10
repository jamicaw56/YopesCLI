use super::state::*;
use super::*;

impl App {
    pub(crate) fn select_connect_item(&mut self) -> Action {
        let Some(item) = self.connect.as_ref().and_then(ConnectState::selected_item) else {
            return Action::None;
        };
        let backend_base = self.backend.base_url().trim_end_matches('/').to_owned();
        let backend_has_key = self.backend.api_key().is_some();
        let mut finish_now = false;
        // Fetching needs the whole App (the live key may be reused), so it is
        // done after the connect state is released.
        if item.id == FETCH_MODELS_ID
            && self
                .connect
                .as_ref()
                .is_some_and(|connect| connect.stage == ConnectStage::CustomModels)
        {
            return self.fetch_custom_models();
        }
        if item.id == REMOVE_PROVIDER_ID
            && self
                .connect
                .as_ref()
                .is_some_and(|connect| connect.stage == ConnectStage::CustomModels)
        {
            let custom_id = self
                .connect
                .as_ref()
                .and_then(|c| c.custom_provider_id.clone());
            if let Some(id) = custom_id {
                self.delete_custom_provider(&id);
                if let Some(connect) = self.connect.as_mut() {
                    connect.stage = ConnectStage::Providers;
                    connect.selected = 0;
                    connect.error = None;
                }
            }
            return Action::None;
        }
        let Some(connect) = self.connect.as_mut() else {
            return Action::None;
        };
        match connect.stage {
            ConnectStage::Providers => {
                connect.model_id = None;
                connect.filter.clear();
                connect.selected = 0;
                connect.error = None;
                // A saved endpoint is identified by `custom_id`; its row id can
                // legitimately equal the reserved `custom` id used above.
                if let Some(saved_id) = &item.custom_id {
                    let Some(saved) = connect
                        .saved_custom
                        .iter()
                        .find(|provider| &provider.id == saved_id)
                    else {
                        return Action::None;
                    };
                    connect.custom_flow = true;
                    connect.custom_provider_id = Some(saved.id.clone());
                    connect.custom_name = saved.name.clone();
                    connect.custom_endpoint = saved.base_url.clone();
                    connect.custom_auth = saved.auth;
                    connect.custom_protocol = saved.protocol;
                    connect.custom_models = saved.models.clone();
                    connect.custom_models_url = saved.models_url.clone().unwrap_or_default();
                    connect.custom_token = saved.token.clone().unwrap_or_default();
                    connect.custom_token_dirty = false;
                    connect.token_only_save = false;
                    connect.custom_model_id.clear();
                    connect.custom_model_name.clear();
                    // The endpoint keeps its own key, so coming back to it
                    // does not ask for the key again.
                    connect.stored_secret = Some(saved.secret.clone());
                    connect.unlock_endpoint = saved.base_url.clone();
                    // Land on the manager so the endpoint, key and models can be
                    // edited; the token is one of its rows.
                    connect.stage = ConnectStage::CustomModels;
                } else if item.id == CUSTOM_PROVIDER_ID {
                    connect.custom_flow = true;
                    connect.custom_provider_id = None;
                    connect.custom_name.clear();
                    connect.custom_endpoint.clear();
                    connect.custom_token.clear();
                    connect.custom_auth = config::AuthKind::Bearer;
                    connect.custom_protocol = config::Protocol::ChatCompletions;
                    connect.custom_token_dirty = false;
                    connect.token_only_save = false;
                    connect.custom_models.clear();
                    connect.custom_models_url.clear();
                    connect.custom_model_id.clear();
                    connect.custom_model_name.clear();
                    connect.custom_model_context_window = "128000".to_owned();
                    connect.add_provider_field = AddProviderField::Name;
                    connect.stage = ConnectStage::AddProvider;
                    connect.error = None;
                }
            }
            ConnectStage::Models => return Action::None,
            ConnectStage::CustomModels => {
                if item.id == ADD_MODEL_ID {
                    connect.custom_model_id.clear();
                    connect.custom_model_name.clear();
                    connect.stage = ConnectStage::ModelId;
                    connect.selected = 0;
                    connect.error = None;
                    return Action::None;
                }
                if item.id == EDIT_ENDPOINT_ID {
                    // Keep the current value in the field so it can be amended.
                    connect.stage = ConnectStage::Endpoint;
                    connect.selected = 0;
                    connect.error = None;
                    return Action::None;
                }
                if item.id == EDIT_NAME_ID {
                    connect.stage = ConnectStage::RenameProvider;
                    connect.selected = 0;
                    connect.error = None;
                    return Action::None;
                }
                if item.id == EDIT_TOKEN_ID {
                    connect.stage = ConnectStage::CustomToken;
                    connect.selected = 0;
                    connect.error = None;
                    // A key is opaque: starting the field with the old one on
                    // screen made typing append to it, and the endpoint then
                    // rejected the combined string as an invalid key.
                    connect.custom_token.clear();
                    connect.custom_token_dirty = true;
                    return Action::None;
                }
                if item.id == EDIT_MODELS_URL_ID {
                    connect.stage = ConnectStage::ModelsEndpoint;
                    connect.selected = 0;
                    connect.error = None;
                    return Action::None;
                }
                connect.model_id = Some(item.id);
                connect.password.clear();
                connect.selected = 0;
                connect.error = None;
                // Switching a model on a saved endpoint reuses the key that is
                // already there: the secret is not rewritten, so the
                // encryption password is only asked for when the token itself
                // changed. A stored secret that is already unlocked counts, and
                // so does the live key when this is the active endpoint.
                let key_ready = connect
                    .stored_secret
                    .as_ref()
                    .is_some_and(|secret| secret.plaintext().is_some())
                    || connect.unlocked_key.is_some()
                    || (backend_has_key
                        && connect.custom_provider_id.as_ref().is_some_and(|id| {
                            connect.saved_custom.iter().any(|saved| {
                                &saved.id == id
                                    && saved.base_url.trim_end_matches('/') == backend_base
                            })
                        }));
                let reuse_secret = !connect.custom_token_dirty
                    && (key_ready
                        || connect.custom_provider_id.as_ref().is_some_and(|id| {
                            connect.saved_custom.iter().any(|saved| {
                                &saved.id == id
                                    && (!saved.auth.requires_token() || saved.token.is_some())
                            })
                        }));
                if reuse_secret {
                    finish_now = true;
                } else if connect.custom_token_dirty {
                    connect.stage = ConnectStage::Password;
                } else {
                    // The stored token is encrypted: only its password is
                    // asked for, never the token itself.
                    connect.unlock_endpoint = connect.custom_endpoint.clone();
                    connect.password.clear();
                    connect.stage = ConnectStage::Unlock;
                }
            }
            ConnectStage::ModelContextWindow => {
                if item.id == CUSTOM_CONTEXT_WINDOW_ID {
                    // Custom stays on the picker: the number is typed below.
                    connect.error = None;
                    return Action::None;
                }
                connect.custom_model_context_window = item.id.clone();
                return self.advance_custom_text(ConnectStage::ModelContextWindow);
            }
            ConnectStage::ApiKey
            | ConnectStage::Endpoint
            | ConnectStage::ModelsEndpoint
            | ConnectStage::CustomToken
            | ConnectStage::ModelId
            | ConnectStage::ModelName
            | ConnectStage::Password
            | ConnectStage::Unlock
            | ConnectStage::AddProvider
            | ConnectStage::RenameProvider => {}
        }
        if finish_now {
            return self.finish_custom_connect(None);
        }
        Action::None
    }

    pub(crate) fn submit_add_provider(&mut self) -> Action {
        let (name, endpoint, models_url, model_name, model_id, context_window_str) = {
            let Some(connect) = self.connect.as_ref() else {
                return Action::None;
            };
            (
                connect.custom_name.trim().to_owned(),
                connect.custom_endpoint.trim().to_owned(),
                connect.custom_models_url.trim().to_owned(),
                connect.custom_model_name.trim().to_owned(),
                connect.custom_model_id.trim().to_owned(),
                connect.custom_model_context_window.trim().to_owned(),
            )
        };
        if name.is_empty() {
            self.connect_error("Provider name cannot be empty.");
            return Action::None;
        }
        if endpoint.is_empty() {
            self.connect_error("Completion URL cannot be empty.");
            return Action::None;
        }
        if !endpoint.starts_with("http://") && !endpoint.starts_with("https://") {
            self.connect_error("Completion URL must start with http:// or https://.");
            return Action::None;
        }
        if !models_url.is_empty()
            && !models_url.starts_with("http://")
            && !models_url.starts_with("https://")
        {
            self.connect_error("Model fetching URL must start with http:// or https://.");
            return Action::None;
        }
        if model_id.is_empty() && model_name.is_empty() {
            // Connecting provider without models is allowed.
        }
        let has_model = !model_id.is_empty() || !model_name.is_empty();
        let (final_id, final_models) = if has_model {
            let final_id = if model_id.is_empty() {
                model_name.clone()
            } else {
                model_id.clone()
            };
            let final_name = if model_name.is_empty() {
                final_id.clone()
            } else {
                model_name
            };
            let context_window = if context_window_str.is_empty() {
                crate::models::context_window(&final_id).or(Some(128_000))
            } else {
                context_window_str
                    .parse::<u64>()
                    .ok()
                    .or_else(|| crate::models::context_window(&final_id))
                    .or(Some(128_000))
            };
            (
                Some(final_id.clone()),
                vec![config::SavedModel {
                    id: final_id,
                    name: final_name,
                    context_window,
                    input_cost: None,
                    output_cost: None,
                }],
            )
        } else {
            (None, Vec::new())
        };

        if let Some(connect) = self.connect.as_mut() {
            connect.custom_flow = true;
            connect.custom_name = name;
            connect.custom_endpoint = endpoint;
            connect.custom_models_url = models_url;
            connect.model_id = final_id;
            connect.custom_models = final_models;
            connect.error = None;
        }
        self.finish_custom_connect(None)
    }

    /// The secret already stored for an endpoint, if the user connected it.
    pub(crate) fn stored_secret_for(&self, base_url: &str) -> Option<config::StoredSecret> {
        config::load_endpoint_secret(&self.config_path, base_url)
    }

    /// Fetch the model list from the custom provider's models endpoint.
    pub(crate) fn fetch_custom_models(&mut self) -> Action {
        let (endpoint, configured, auth, token, protocol) = {
            let Some(connect) = self.connect.as_ref() else {
                return Action::None;
            };
            let endpoint = connect.custom_endpoint.trim_end_matches('/').to_owned();
            let configured = connect.custom_models_url.trim().to_owned();
            let typed = connect.custom_token.trim().to_owned();
            let same_endpoint = self.backend.base_url().trim_end_matches('/') == endpoint;
            let token = if typed.is_empty() {
                connect
                    .unlocked_key
                    .clone()
                    .or_else(|| {
                        connect
                            .stored_secret
                            .as_ref()
                            .and_then(|secret| secret.plaintext().map(str::to_owned))
                    })
                    .or_else(|| {
                        same_endpoint
                            .then(|| self.backend.api_key().map(str::to_owned))
                            .flatten()
                    })
            } else {
                Some(typed)
            };
            (
                endpoint,
                configured,
                connect.custom_auth,
                token.filter(|_| connect.custom_auth.requires_token()),
                connect.custom_protocol,
            )
        };
        if endpoint.is_empty() {
            self.connect_error("Enter the completion endpoint first.");
            return Action::None;
        }
        let url = if configured.is_empty() {
            protocol.models_url(&endpoint)
        } else {
            configured
        };
        if let Some(connect) = self.connect.as_mut() {
            connect.loading = true;
            connect.error = None;
        }
        Action::FetchCustomModels {
            url,
            base_url: Some(endpoint.clone()),
            token,
            auth,
            protocol,
        }
    }

    /// The custom endpoint's model list arrived: merge it into the manager.
    pub(crate) fn on_custom_models(
        &mut self,
        base_url: Option<String>,
        result: Result<Vec<(String, String)>, String>,
    ) {
        self.fetching_models = false;
        let Some(connect) = self.connect.as_mut() else {
            match result {
                Err(error) => self.error(format!("Could not fetch models: {error}")),
                Ok(raw_models) => {
                    let mut saved_models: Vec<SavedModel> = Vec::new();
                    for (id, name) in raw_models {
                        let id = id.trim().to_owned();
                        if id.is_empty() {
                            continue;
                        }
                        let display_name = if name.trim().is_empty() {
                            id.clone()
                        } else {
                            name
                        };
                        let context_window = crate::models::context_window(&id);
                        saved_models.push(SavedModel {
                            id,
                            name: display_name,
                            context_window,
                            ..SavedModel::default()
                        });
                    }
                    // The /models response is the source of truth: keep a
                    // context window that was set by hand for models that
                    // remain; the saved lists are rewritten without the
                    // ones the endpoint no longer lists.
                    let count = saved_models.len();
                    let base_url = base_url.unwrap_or_else(|| self.backend.base_url().to_owned());
                    let previous = config::load_endpoint_models(&self.config_path, &base_url);
                    for model in &mut saved_models {
                        if let Some(old) = previous.iter().find(|m| m.id == model.id) {
                            model.context_window = old.context_window;
                        }
                    }
                    for cp in &mut self.custom_providers {
                        if cp.base_url.trim_end_matches('/') == base_url.trim_end_matches('/') {
                            cp.models = saved_models.clone();
                        }
                    }
                    if self.backend.base_url().trim_end_matches('/')
                        == base_url.trim_end_matches('/')
                        && self.backend.provider_kind() == ProviderKind::Custom
                    {
                        self.backend.set_saved_models(saved_models.clone());
                    }
                    let _ =
                        config::update_endpoint_models(&self.config_path, &base_url, &saved_models);
                    self.model_choices = self.build_model_choices();
                    // Name the endpoint that answered, not the active backend:
                    // a refresh under the cursor belongs to that provider, and
                    // saying otherwise makes it look like the top one fetched.
                    let endpoint = base_url.trim_end_matches('/');
                    let provider = self
                        .custom_providers
                        .iter()
                        .find(|provider| provider.base_url.trim_end_matches('/') == endpoint)
                        .map(|provider| provider.name.clone())
                        .or_else(|| {
                            config::load_connected_providers(&self.config_path)
                                .into_iter()
                                .find(|provider| {
                                    provider.base_url.trim_end_matches('/') == endpoint
                                })
                                .map(|provider| provider.name)
                        })
                        .unwrap_or_else(|| base_url.clone());
                    self.info(format!("Fetched {count} models for {provider}."));
                }
            }
            return;
        };
        connect.loading = false;
        match result {
            Err(error) => connect.error = Some(format!("Could not fetch models: {error}")),
            Ok(models) => {
                // The endpoint is the source of truth: models it no longer lists
                // are dropped, not kept as stale entries.
                let fetched: Vec<SavedModel> = models
                    .into_iter()
                    .filter_map(|(id, name)| {
                        let id = id.trim().to_owned();
                        (!id.is_empty()).then_some(SavedModel {
                            id,
                            name,
                            ..SavedModel::default()
                        })
                    })
                    .collect();
                let mut fetched = fetched;
                for model in &mut fetched {
                    // Keep a context window the user set by hand.
                    if let Some(old) = connect.custom_models.iter().find(|m| m.id == model.id) {
                        model.context_window = old.context_window;
                    }
                }
                // The endpoint is the source of truth: the same pruned list
                // goes to the saved config, so models it no longer lists are
                // gone from disk too, even when the manager is left without
                // picking a model.
                let _ = config::update_endpoint_models(
                    &self.config_path,
                    &connect.custom_endpoint,
                    &fetched,
                );
                connect.custom_models = fetched;
                connect.stage = ConnectStage::CustomModels;
                connect.selected = 0;
                connect.error = if connect.custom_models.is_empty() {
                    Some("The models endpoint returned no models; add one manually.".to_owned())
                } else {
                    None
                };
            }
        }
    }

    /// Rewrite the key of an endpoint that is already saved.
    ///
    /// Only the secret changes: the active model, the model list and the
    /// endpoint stay as they are, so editing a key can never leave the
    /// session pointed at an endpoint without a model.
    pub(crate) fn finish_custom_token_change(&mut self, password: Option<String>) -> Action {
        let Some(connect) = self.connect.as_ref() else {
            return Action::None;
        };
        let endpoint = connect.custom_endpoint.trim_end_matches('/').to_owned();
        let token = connect.custom_token.trim().to_owned();
        let name = connect.custom_name.clone();
        if endpoint.is_empty() {
            self.connect_error("Enter the completion endpoint first.");
            return Action::None;
        }
        if token.is_empty() {
            self.connect_error(format!(
                "Enter a token for {}.",
                connect.custom_auth.label()
            ));
            return Action::None;
        }
        let saved =
            config::save_endpoint_secret(&self.config_path, &endpoint, &token, password.as_deref());
        if let Some(connect) = self.connect.as_mut() {
            connect.token_only_save = false;
            connect.token_only_save = false;
            connect.custom_token_dirty = false;
            connect.stage = ConnectStage::CustomModels;
            connect.selected = 0;
            connect.error = None;
        }
        // The live key follows when this is the endpoint the session is on.
        if self.backend.base_url().trim_end_matches('/') == endpoint {
            self.backend.set_api_key(Some(token));
        }
        match saved {
            Ok(()) => {
                self.custom_providers = config::load_custom_providers(&self.config_path);
                self.info(format!("Key updated for {name}"));
            }
            Err(error) => self.connect_error(format!("Could not save the key: {error:#}")),
        }
        Action::None
    }

    pub(crate) fn finish_custom_connect(&mut self, password: Option<String>) -> Action {
        let plan = {
            let Some(connect) = self.connect.as_ref() else {
                return Action::None;
            };
            if !connect.custom_flow {
                return Action::None;
            }
            (
                connect.custom_endpoint.trim().to_owned(),
                connect.model_id.clone(),
                connect.custom_auth,
                connect.custom_token.trim().to_owned(),
                connect.custom_models.clone(),
                if connect.custom_name.trim().is_empty() {
                    "Custom".to_owned()
                } else {
                    connect.custom_name.trim().to_owned()
                },
                connect.custom_provider_id.clone(),
                connect.unlocked_key.clone(),
                {
                    let url = connect.custom_models_url.trim();
                    (!url.is_empty()).then(|| url.to_owned())
                },
                connect.custom_protocol,
            )
        };
        let (
            endpoint,
            model_id,
            auth,
            token,
            models,
            name,
            custom_provider_id,
            unlocked,
            models_url,
            protocol,
        ) = plan;
        let effective_model_id = if let Some(ref mid) = model_id {
            if !models.iter().any(|model| &model.id == mid) && !models.is_empty() {
                self.connect_error("Choose a model.");
                return Action::None;
            }
            mid.clone()
        } else {
            String::new()
        };
        if endpoint.is_empty() {
            self.connect_error("Enter the completion endpoint.");
            return Action::None;
        }
        let stored_key = if auth.requires_token() && !token.is_empty() {
            Some(token)
        } else {
            None
        };
        // A saved endpoint keeps its key on disk. When it is the active
        // endpoint, reuse the live key so switching models never asks for the
        // encryption password again.
        let runtime_key = if auth.requires_token() {
            stored_key.clone().or_else(|| unlocked.clone()).or_else(|| {
                (self.backend.base_url().trim_end_matches('/') == endpoint.trim_end_matches('/'))
                    .then(|| self.backend.api_key().map(str::to_owned))
                    .flatten()
            })
        } else {
            None
        };
        if auth.requires_token() && runtime_key.is_none() {
            if let Some(connect) = self.connect.as_mut() {
                if connect.stage == ConnectStage::AddProvider {
                    connect.add_provider_field = AddProviderField::Token;
                } else {
                    connect.stage = ConnectStage::CustomToken;
                }
                connect.error = Some(format!("Enter a token for {}.", auth.label()));
            }
            return Action::None;
        }
        // An unlocked key is already on disk: it is not written again, so an
        // encrypted token stays encrypted.
        let reuse_secret = stored_key.is_none() && unlocked.is_some();
        let connection = Connection {
            protocol,
            provider: ProviderKind::Custom,
            provider_name: name.clone(),
            model: effective_model_id.clone(),
            base_url: endpoint.clone(),
            api_key: stored_key.clone(),
            api_key_env: None,
            auth,
            models: models.clone(),
            models_url,
            custom_provider_id,
            provider_id: None,
            reuse_secret,
        };
        let saved = config::save_connection(&self.config_path, &connection, password.as_deref());
        self.backend.configure(
            ProviderKind::Custom,
            name.clone(),
            effective_model_id.clone(),
            endpoint,
            runtime_key,
            auth,
            models,
        );
        self.backend.set_protocol(protocol);
        self.connect = None;
        if let Err(error) = saved {
            self.error(format!("Connected, but could not save: {error:#}"));
        } else {
            self.custom_providers = config::load_custom_providers(&self.config_path);
            if effective_model_id.is_empty() {
                self.info(format!("Connected to {name}"));
            } else {
                self.info(format!("Connected to {name} · {effective_model_id}"));
            }
        }
        Action::None
    }

    pub(crate) fn connect_move(&mut self, forward: bool) {
        if let Some(connect) = self.connect.as_mut() {
            if matches!(
                connect.stage,
                ConnectStage::Providers
                    | ConnectStage::Models
                    | ConnectStage::CustomModels
                    | ConnectStage::ModelContextWindow
            ) {
                connect.move_selection(forward);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Session;
    use crate::backend::Backend;
    use crate::config::{AuthKind, Connection, ProviderKind, SavedModel};

    #[test]
    fn add_provider_persists_protocol_and_auth_and_reconnects_them() {
        for protocol in Protocol::ALL {
            for auth in [AuthKind::Bearer, AuthKind::XApiKey, AuthKind::None] {
                let dir = crate::temp::unique_dir("provider-protocol-auth");
                let mut app = crate::app::test_app();
                app.config_path = dir.join("config.json");
                app.begin_connect();
                let connect = app.connect.as_mut().unwrap();
                connect.stage = ConnectStage::AddProvider;
                connect.custom_name = "Chosen provider".to_owned();
                connect.custom_endpoint = "https://example.test/v1".to_owned();
                connect.custom_protocol = protocol;
                connect.custom_auth = auth;
                connect.custom_token = "test-key".to_owned();
                connect.custom_model_id = "test-model".to_owned();
                app.submit_add_provider();
                assert!(app.connect.is_none());
                assert_eq!(app.backend.protocol(), protocol);
                assert_eq!(app.backend.auth(), auth);
                assert_eq!(
                    app.backend.api_key(),
                    auth.requires_token().then_some("test-key")
                );
                let saved = config::load_custom_providers(&app.config_path);
                assert_eq!(saved.len(), 1);
                assert_eq!(saved[0].protocol, protocol);
                assert_eq!(saved[0].auth, auth);
                let raw: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&app.config_path).unwrap()).unwrap();
                assert_eq!(raw["protocol"], serde_json::to_value(protocol).unwrap());
                assert_eq!(raw["auth"], serde_json::to_value(auth).unwrap());
                app.begin_connect();
                app.select_connect_item();
                assert_eq!(app.connect.as_ref().unwrap().custom_protocol, protocol);
                assert_eq!(app.connect.as_ref().unwrap().custom_auth, auth);
                app.finish_custom_connect(None);
                assert_eq!(app.backend.protocol(), protocol);
                assert_eq!(app.backend.auth(), auth);
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    #[test]
    fn missing_bearer_key_keeps_selectors_available_in_the_add_form() {
        let mut app = crate::app::test_app();
        app.begin_connect();
        let connect = app.connect.as_mut().unwrap();
        connect.stage = ConnectStage::AddProvider;
        connect.custom_name = "Local".to_owned();
        connect.custom_endpoint = "http://localhost:8181/v1".to_owned();
        app.submit_add_provider();
        let connect = app.connect.as_ref().unwrap();
        assert_eq!(connect.stage, ConnectStage::AddProvider);
        assert_eq!(
            connect.custom_auth,
            AuthKind::Bearer,
            "never silently override the visible auth choice"
        );
        assert_eq!(connect.add_provider_field, AddProviderField::Token);
        assert!(connect.error.as_ref().unwrap().contains("token"));
    }

    /// Editing a saved endpoint's key replaces it: the field starts empty
    /// instead of holding the old key, and Enter writes the new one to disk
    /// without touching the endpoint's models.
    #[test]
    fn editing_the_key_replaces_the_stored_one() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let temp = crate::temp::unique_dir("yopes-key-edit-test");
        let config_path = temp.join("config.json");
        let base = "https://example.test/v1";
        let connection = Connection {
            provider: ProviderKind::Custom,
            provider_name: "Test".to_owned(),
            model: "model-a".to_owned(),
            base_url: base.to_owned(),
            api_key: Some("sk-old".to_owned()),
            api_key_env: None,
            auth: AuthKind::Bearer,
            protocol: crate::config::Protocol::ChatCompletions,
            models: vec![SavedModel {
                id: "model-a".to_owned(),
                name: "Model A".to_owned(),
                ..SavedModel::default()
            }],
            models_url: None,
            custom_provider_id: None,
            provider_id: None,
            reuse_secret: false,
        };
        config::save_connection(&config_path, &connection, None).expect("saving the connection");
        let saved = config::load_custom_providers(&config_path);
        let id = saved[0].id.clone();

        let mut app = crate::app::turn::tests::test_app();
        app.config_path = config_path.clone();
        app.custom_providers = saved.clone();
        let mut connect = ConnectState::loading();
        connect.custom_flow = true;
        connect.custom_provider_id = Some(id);
        connect.custom_name = "Test".to_owned();
        connect.custom_endpoint = base.to_owned();
        connect.custom_auth = AuthKind::Bearer;
        connect.custom_models = connection.models.clone();
        connect.custom_token = "sk-old".to_owned();
        connect.stored_secret = config::load_endpoint_secret(&config_path, base);
        connect.stage = ConnectStage::CustomModels;
        connect.selected = connect
            .items()
            .iter()
            .position(|item| item.id == EDIT_TOKEN_ID)
            .expect("the key row");
        app.connect = Some(connect);

        app.select_connect_item();
        let connect = app.connect.as_ref().expect("the dialog stays open");
        assert_eq!(connect.stage, ConnectStage::CustomToken);
        assert!(
            connect.custom_token.is_empty(),
            "the key field must not carry the old key: {}",
            connect.custom_token
        );

        for character in "sk-new".chars() {
            app.handle_connect_key(KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE));
        }
        app.handle_connect_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            app.connect.as_ref().map(|connect| connect.stage),
            Some(ConnectStage::Password),
            "the new key asks for a passphrase before it is written"
        );
        // An empty passphrase stores the key in the clear, as /provider did.
        app.handle_connect_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        let stored = config::load_endpoint_secret(&config_path, base).expect("a stored key");
        assert_eq!(stored.plaintext(), Some("sk-new"));
        // The model list is untouched by a key edit.
        let models = config::load_endpoint_models(&config_path, base);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "model-a");

        let _ = std::fs::remove_dir_all(&temp);
    }

    /// A fetch from a custom provider rewrites the saved model list with what
    /// the `/models` response holds: models the endpoint no longer lists are
    /// gone, and a hand-set context window of a kept model survives.
    #[test]
    fn a_fetch_drops_saved_models_the_endpoint_no_longer_lists() {
        let temp = crate::temp::unique_dir("fetch-models-test");
        let config_path = temp.join("config.json");
        let base = "http://localhost:9999/v1";
        let connection = Connection {
            provider: ProviderKind::Custom,
            provider_name: "Test".to_owned(),
            model: "model-a".to_owned(),
            base_url: base.to_owned(),
            api_key: None,
            api_key_env: None,
            auth: AuthKind::None,
            protocol: crate::config::Protocol::ChatCompletions,
            models: vec![
                SavedModel {
                    id: "model-a".to_owned(),
                    name: "Model A".to_owned(),
                    context_window: Some(4096),
                    ..SavedModel::default()
                },
                SavedModel {
                    id: "model-b".to_owned(),
                    name: "Model B".to_owned(),
                    ..SavedModel::default()
                },
            ],
            models_url: None,
            custom_provider_id: None,
            provider_id: None,
            reuse_secret: false,
        };
        config::save_connection(&config_path, &connection, None).expect("saving the connection");

        let app_config = crate::config::Config {
            provider: ProviderKind::Custom,
            provider_label: "Test".to_owned(),
            model: "model-a".to_owned(),
            base_url: base.to_owned(),
            api_key: None,
            auth: AuthKind::None,
            protocol: crate::config::Protocol::ChatCompletions,
            models: connection.models.clone(),
            system_prompt: None,
            custom_providers: Vec::new(),
            session_path: None,
            sessions_dir: None,
            config_path: config_path.clone(),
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
        let backend = Backend::new(&app_config).expect("backend");
        let mut app = App::new(
            Session::new(),
            backend,
            None,
            None,
            config_path.clone(),
            Vec::new(),
            None,
            false,
        );

        // The endpoint now lists only model-a.
        app.on_custom_models(
            Some(base.to_owned()),
            Ok(vec![("model-a".to_owned(), "Model A".to_owned())]),
        );

        let saved = config::load_endpoint_models(&config_path, base);
        assert_eq!(saved.len(), 1, "model-b should be gone from the saved list");
        assert_eq!(saved[0].id, "model-a");
        assert_eq!(saved[0].context_window, Some(4096), "hand-set window kept");

        let custom = config::load_custom_providers(&config_path)
            .into_iter()
            .find(|provider| provider.base_url == base)
            .expect("the custom provider entry");
        assert_eq!(custom.models.len(), 1);
        assert_eq!(custom.models[0].context_window, Some(4096));

        let _ = std::fs::remove_dir_all(&temp);
    }

    /// The row the cursor is on is the endpoint Enter opens. The list puts the
    /// endpoint in use on top, so the highlighted row has to be read from the
    /// same order the dialog draws.
    #[test]
    fn enter_opens_the_provider_row_under_the_cursor() {
        use crate::app::turn::tests::test_app;
        use crate::config::{CustomProvider, StoredSecret};

        let provider = |id: &str, name: &str, url: &str| CustomProvider {
            id: id.to_owned(),
            name: name.to_owned(),
            base_url: url.to_owned(),
            auth: AuthKind::Bearer,
            protocol: crate::config::Protocol::ChatCompletions,
            models: Vec::new(),
            models_url: None,
            token: None,
            encrypted: false,
            secret: StoredSecret::default(),
        };
        let mut app = test_app();
        // Zeta is the connected endpoint, so it is drawn on the first row even
        // though Alpha sorts before it by name.
        let zeta = app.backend.base_url().to_owned();
        app.custom_providers = vec![
            provider("a", "Alpha", "https://alpha.test/v1"),
            provider("z", "Zeta", &zeta),
        ];
        app.begin_connect();
        let connect = app.connect.as_ref().expect("the dialog is open");
        assert_eq!(connect.selected, 0);
        assert_eq!(connect.selected_item().expect("a row").id, "z");
        app.handle_connect_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let connect = app.connect.as_ref().expect("the dialog stays open");
        assert_eq!(connect.stage, ConnectStage::CustomModels);
        assert_eq!(connect.custom_provider_id.as_deref(), Some("z"));

        // And the second row is the other provider, not the one on top.
        let mut app = test_app();
        let zeta = app.backend.base_url().to_owned();
        app.custom_providers = vec![
            provider("a", "Alpha", "https://alpha.test/v1"),
            provider("z", "Zeta", &zeta),
        ];
        app.begin_connect();
        app.handle_connect_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        let connect = app.connect.as_ref().expect("the dialog is open");
        assert_eq!(connect.selected_item().expect("a row").id, "a");
        app.handle_connect_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let connect = app.connect.as_ref().expect("the dialog stays open");
        assert_eq!(connect.custom_provider_id.as_deref(), Some("a"));
    }
}
