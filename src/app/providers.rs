use super::turn::endpoints_match;
use super::*;

impl App {
    /// Forget the key stored for one endpoint, resetting the session when it is
    /// the provider in use.
    pub(crate) fn disconnect_endpoint(&mut self, target: &str) {
        if self.is_busy() {
            self.info("Finish the current turn before disconnecting.");
            return;
        }
        match config::disconnect_provider(&self.config_path, target) {
            Ok(()) => {
                // The active connection goes with it: the app is unconfigured
                // until the user connects another endpoint.
                if self.backend.base_url().trim_end_matches('/') == target.trim_end_matches('/') {
                    self.backend.reset_connection();
                }
                self.custom_providers = config::load_custom_providers(&self.config_path);
                if let Some(connect) = self.connect.as_mut() {
                    // The row loses its tick immediately.
                    connect.saved_custom = self.custom_providers.clone();
                    connect.active_base_url = self.backend.base_url().to_owned();
                    connect.error = None;
                }
                self.info("Disconnected. The key is asked for again next time.");
            }
            Err(error) => self.error(format!("Could not disconnect: {error:#}")),
        }
    }

    /// Remove a saved custom provider, resetting the session when it is the
    /// provider in use.
    pub(crate) fn delete_custom_provider(&mut self, id: &str) {
        if self.is_busy() {
            self.info("Finish the current turn before removing a provider.");
            return;
        }
        let target_endpoint = self
            .custom_providers
            .iter()
            .find(|provider| provider.id == id)
            .map(|provider| provider.base_url.trim_end_matches('/').to_owned());
        match config::delete_custom_provider(&self.config_path, id) {
            Ok(()) => {
                if let Some(target) = target_endpoint {
                    if self.backend.base_url().trim_end_matches('/') == target {
                        self.backend.reset_connection();
                    }
                }
                self.custom_providers = config::load_custom_providers(&self.config_path);
                if let Some(connect) = self.connect.as_mut() {
                    connect.saved_custom = self.custom_providers.clone();
                    connect.active_base_url = self.backend.base_url().to_owned();
                    connect.error = None;
                }
                self.info("Provider removed.");
            }
            Err(error) => self.error(format!("Could not remove provider: {error:#}")),
        }
    }

    /// Rename a saved custom provider, updating active backend if it matches.
    pub(crate) fn rename_custom_provider(&mut self, id: &str, new_name: &str) {
        let new_name = new_name.trim();
        if new_name.is_empty() {
            self.connect_error("Provider name cannot be empty.");
            return;
        }
        let target_endpoint = self
            .custom_providers
            .iter()
            .find(|provider| provider.id == id)
            .map(|provider| provider.base_url.trim_end_matches('/').to_owned());
        match config::rename_custom_provider(&self.config_path, id, new_name) {
            Ok(()) => {
                if let Some(target) = target_endpoint {
                    if self.backend.base_url().trim_end_matches('/') == target {
                        self.backend.set_provider_label(new_name.to_owned());
                    }
                }
                self.custom_providers = config::load_custom_providers(&self.config_path);
                if let Some(connect) = self.connect.as_mut() {
                    connect.saved_custom = self.custom_providers.clone();
                    connect.custom_name = new_name.to_owned();
                    connect.error = None;
                    connect.stage = ConnectStage::CustomModels;
                }
                self.info(format!("Provider renamed to {new_name}."));
            }
            Err(error) => self.connect_error(format!("Could not rename provider: {error:#}")),
        }
    }

    /// Disconnect a provider by name, provider id, or endpoint.
    // ponytail: linear scan over providers; fast enough for typical <20 saved endpoints.
    pub(crate) fn disconnect_named_provider(&mut self, target: &str) {
        let needle = target.trim().to_ascii_lowercase();
        if let Some(custom) = self
            .custom_providers
            .iter()
            .find(|p| p.id.to_ascii_lowercase() == needle || p.name.to_ascii_lowercase() == needle)
        {
            let id = custom.id.clone();
            self.delete_custom_provider(&id);
            return;
        }
        let connected = config::load_connected_providers(&self.config_path);
        if let Some(provider) = connected.iter().find(|p| {
            p.provider_id
                .as_ref()
                .is_some_and(|id| id.to_ascii_lowercase() == needle)
                || p.name.to_ascii_lowercase() == needle
                || endpoints_match(&p.base_url, target)
        }) {
            let endpoint = provider.base_url.clone();
            self.disconnect_endpoint(&endpoint);
            return;
        }
        if self.backend.provider_label().to_ascii_lowercase() == needle
            || endpoints_match(self.backend.base_url(), target)
        {
            let endpoint = self.backend.base_url().to_owned();
            self.disconnect_endpoint(&endpoint);
            return;
        }
        self.info(format!("No saved provider matches '{target}'."));
    }

    /// Store the model of the active connection, so the choice survives a
    /// restart.
    pub(crate) fn persist_model(&mut self, model: &str) {
        if let Err(error) = config::save_model(&self.config_path, model) {
            self.error(format!("Could not save the model: {error:#}"));
        }
    }

    pub(crate) fn begin_connect(&mut self) -> Action {
        if self.is_busy() {
            self.info("Finish the current turn before connecting a provider.");
            return Action::None;
        }
        self.palette_hidden = true;
        let mut connect = ConnectState::loading();
        connect.saved_custom = self.custom_providers.clone();
        connect.active_base_url = self.backend.base_url().to_owned();
        if self.backend.provider_kind() == ProviderKind::Custom {
            connect.custom_endpoint = self.backend.base_url().to_owned();
            connect.custom_auth = self.backend.auth();
            connect.custom_models = self.backend.saved_models().to_vec();
            if let Some(matched) = self
                .custom_providers
                .iter()
                .find(|provider| provider.base_url == connect.custom_endpoint)
            {
                connect.custom_provider_id = Some(matched.id.clone());
                connect.custom_name = matched.name.clone();
                connect.custom_token = matched.token.clone().unwrap_or_default();
            }
        }
        self.connect = Some(connect);
        Action::None
    }
}
