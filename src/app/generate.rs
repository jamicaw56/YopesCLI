//! `/generate`: an image model call whose result is written into the
//! workspace as a PNG, so it can be opened, attached or committed like any
//! other file.

use super::*;

impl App {
    /// `/generate [--model <id>] <prompt>`: ask the image endpoint for one
    /// picture.
    ///
    /// Without `--model` the connected provider's selected model is used.
    pub(crate) fn generate_image(&mut self, request: &str) -> Action {
        let request = request.trim();
        if request.is_empty() {
            self.info(format!(
                "Usage: /generate <prompt> · model {} · saved as image-<stamp>.<ext> in the workspace",
                self.backend.model()
            ));
            return Action::None;
        }
        let (model, prompt) = match request.strip_prefix("--model ") {
            Some(rest) => match rest.trim().split_once(char::is_whitespace) {
                Some((model, prompt)) => (model.to_owned(), prompt.trim().to_owned()),
                None => {
                    self.error("Usage: /generate --model <id> <prompt>");
                    return Action::None;
                }
            },
            None => (self.backend.model().to_owned(), request.to_owned()),
        };
        if prompt.is_empty() {
            self.error("Usage: /generate --model <id> <prompt>");
            return Action::None;
        }
        let base_url = self.backend.base_url().trim().to_owned();
        let endpoint = match self
            .backend
            .image_url()
            .map(str::trim)
            .filter(|url| !url.is_empty())
        {
            Some(url) => url.to_owned(),
            None => {
                if base_url.is_empty() {
                    self.error(
                        "Connect a provider first: /generate needs an endpoint, or \
                         /set image-endpoint <url>",
                    );
                    return Action::None;
                }
                crate::image_api::url_for(&base_url)
            }
        };
        if self.generating_image {
            self.info("An image request is already running.");
            return Action::None;
        }
        self.generating_image = true;
        self.info(format!("Generating an image with {model}…"));
        Action::GenerateImage {
            endpoint,
            auth: self.backend.auth(),
            key: self.backend.api_key().map(str::to_owned),
            model,
            prompt,
        }
    }

    /// `/set image-endpoint [url]`: where `/generate` sends its request.
    /// With no URL it shows the current one; `off`/`default` goes back to the
    /// connected provider's `<base>/images/generations`.
    pub(crate) fn set_image_endpoint(&mut self, value: &str) {
        let value = value.trim();
        let fallback = {
            let base = self.backend.base_url().trim();
            if base.is_empty() {
                "<base>/images/generations".to_owned()
            } else {
                crate::image_api::url_for(base)
            }
        };
        if value.is_empty() {
            match self.backend.image_url() {
                Some(url) => self.info(format!(
                    "Image endpoint: {url} · /set image-endpoint default restores {fallback}"
                )),
                None => self.info(format!(
                    "Image endpoint: {fallback} · /set image-endpoint <url> to change it"
                )),
            }
            return;
        }
        if matches!(
            value.to_ascii_lowercase().as_str(),
            "off" | "default" | "none"
        ) {
            if let Err(error) = crate::config::save_image_url(&self.config_path, None) {
                self.error(format!("Could not save the image endpoint: {error:#}"));
                return;
            }
            self.backend.set_image_url(None);
            self.info(format!("Image endpoint: {fallback}"));
            return;
        }
        if !value.starts_with("http://") && !value.starts_with("https://") {
            self.error(
                "Image endpoint: give a full URL, http:// or https:// · \
                 /set image-endpoint default restores the provider's own",
            );
            return;
        }
        if let Err(error) = crate::config::save_image_url(&self.config_path, Some(value.to_owned()))
        {
            self.error(format!("Could not save the image endpoint: {error:#}"));
            return;
        }
        self.backend.set_image_url(Some(value.to_owned()));
        self.info(format!("Image endpoint: {value}"));
    }

    /// `/set chat-endpoint [url]`: where chat-mode requests go. The model,
    /// protocol and key stay the connected provider's; only the base URL
    /// changes, so chat can be served by a mirror or a local box.
    pub(crate) fn set_chat_endpoint(&mut self, value: &str) {
        let value = value.trim();
        if value.is_empty() {
            match self.backend.chat_url() {
                Some(url) => self.info(format!(
                    "Chat endpoint: {url} · /set chat-endpoint default uses the provider's own"
                )),
                None => self.info(
                    "Chat endpoint: the provider's own · /set chat-endpoint <url> to route chat mode elsewhere",
                ),
            }
            return;
        }
        if matches!(
            value.to_ascii_lowercase().as_str(),
            "off" | "default" | "none"
        ) {
            if let Err(error) = crate::config::save_chat_url(&self.config_path, None) {
                self.error(format!("Could not save the chat endpoint: {error:#}"));
                return;
            }
            self.backend.set_chat_url(None);
            self.info("Chat endpoint: the provider's own");
            return;
        }
        if !value.starts_with("http://") && !value.starts_with("https://") {
            self.error(
                "Chat endpoint: give a full URL, http:// or https:// · \
                 /set chat-endpoint default uses the provider's own",
            );
            return;
        }
        if let Err(error) = crate::config::save_chat_url(&self.config_path, Some(value.to_owned()))
        {
            self.error(format!("Could not save the chat endpoint: {error:#}"));
            return;
        }
        self.backend.set_chat_url(Some(value.to_owned()));
        self.info(format!(
            "Chat endpoint: {value} — chat mode calls it with the same model and key"
        ));
    }

    /// The image came back: write it beside the code and say where.
    pub(crate) fn on_generated_image(&mut self, result: Result<Vec<u8>, String>) {
        self.generating_image = false;
        let bytes = match result {
            Ok(bytes) => bytes,
            Err(error) => {
                self.error(format!("Image generation failed: {error}"));
                return;
            }
        };
        let dir = self.working_dir().to_path_buf();
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let extension = crate::image_api::extension(&bytes);
        let name = crate::image_api::file_name(&dir, &stamp, extension);
        let path = dir.join(&name);
        match std::fs::write(&path, &bytes) {
            Ok(()) => self.info(format!(
                "Image saved to {} · {} KB · @{name} attaches it",
                short_path(&path, &dir),
                bytes.len().div_ceil(1024)
            )),
            Err(error) => self.error(format!("Could not save the image: {error}")),
        }
    }
}

/// The image path relative to the workspace, which is how the user thinks of
/// it; a path outside it is shown whole.
fn short_path(path: &std::path::Path, dir: &std::path::Path) -> String {
    path.strip_prefix(dir)
        .map(|relative| relative.display().to_string())
        .unwrap_or_else(|_| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_asks_for_the_selected_provider_model() {
        let mut app = crate::app::test_app();
        app.backend.set_model("flux-1-dev".to_owned());
        match app.command("/generate a red bicycle") {
            Action::GenerateImage {
                endpoint,
                model,
                prompt,
                ..
            } => {
                assert_eq!(model, "flux-1-dev");
                assert_eq!(prompt, "a red bicycle");
                assert_eq!(
                    endpoint, "https://api.openai.com/v1/images/generations",
                    "{endpoint}"
                );
            }
            _ => panic!("no image request"),
        }
        assert!(app.generating_image);
        // A second request while one is running is refused, not queued.
        app.command("/generate another");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("already running"))
        );
    }

    #[test]
    fn the_image_endpoint_can_be_changed_and_put_back() {
        let dir = crate::temp::unique_dir("yopes-generate-endpoint");
        let mut app = crate::app::test_app();
        app.config_path = dir.join("config.json");

        app.command("/set image-endpoint https://images.example.com/v1/generate");
        assert_eq!(
            app.backend.image_url(),
            Some("https://images.example.com/v1/generate")
        );
        let saved = std::fs::read_to_string(dir.join("config.json")).expect("config file");
        assert!(
            saved.contains("https://images.example.com/v1/generate"),
            "{saved}"
        );

        match app.command("/generate a red bicycle") {
            Action::GenerateImage { endpoint, .. } => {
                assert_eq!(endpoint, "https://images.example.com/v1/generate");
            }
            _ => panic!("no image request"),
        }

        // `/set image-endpoint default` goes back to the provider's own URL.
        app.command("/set image-endpoint default");
        assert_eq!(app.backend.image_url(), None);
        // The first request is still "in flight" in this test.
        app.generating_image = false;
        match app.command("/generate a red bicycle") {
            Action::GenerateImage { endpoint, .. } => {
                assert_eq!(endpoint, "https://api.openai.com/v1/images/generations");
            }
            _ => panic!("no image request"),
        }

        // Anything that is not a URL is refused, and the setting stays put.
        app.command("/set image-endpoint images.example.com/generate");
        assert_eq!(app.backend.image_url(), None);
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("full URL"))
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_explicit_model_and_an_empty_prompt() {
        let mut app = crate::app::test_app();
        match app.command("/generate --model flux-1 a cat") {
            Action::GenerateImage { model, prompt, .. } => {
                assert_eq!(model, "flux-1");
                assert_eq!(prompt, "a cat");
            }
            _ => panic!("no image request"),
        }
        let mut app = crate::app::test_app();
        assert!(matches!(app.command("/generate"), Action::None));
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("Usage: /generate"))
        );
    }

    #[test]
    fn the_written_image_lands_in_the_workspace() {
        let dir = crate::temp::unique_dir("yopes-generate-write");
        let mut app = crate::app::test_app();
        app.working_dir = dir.clone();
        app.generating_image = true;
        app.on_generated_image(Ok(b"\x89PNG\r\n".to_vec()));
        assert!(!app.generating_image);
        let saved: Vec<_> = std::fs::read_dir(&dir)
            .expect("workspace")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(saved.len(), 1, "{saved:?}");
        assert!(saved[0].starts_with("image-"), "{saved:?}");
        assert!(saved[0].ends_with(".png"), "{saved:?}");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("Image saved to"))
        );

        // A failure is reported, not written.
        app.on_generated_image(Err("boom".to_owned()));
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("failed"))
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
