//! HTTP client for OpenAI-compatible and Ollama endpoints.
//!
//! `mod.rs` holds `Backend`, the public entry point, and `StreamEvent`, the
//! vocabulary it reports back with. `messages` builds the request bodies,
//! `retry` sends them with backoff, and `sse` parses the streamed replies.

mod messages;
#[cfg(test)]
mod protocol_tests;
mod responses;
mod retry;
mod sse;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::Client;
use tokio::sync::mpsc;

use crate::{
    config::{AuthKind, Config, Protocol, ProviderKind, SavedModel},
    session::{Message, Role, ToolCall},
    tools::{self, Prompt},
};

use messages::{
    ImageStyle, anthropic_request_payload, anthropic_tools, gemini_request_payload, gemini_tools,
    interactions_request_payload, request_messages,
};
use retry::send_with_retry;
use sse::{
    OpenAiState, Stalled, consume_lines, parse_anthropic_line, parse_gemini_line,
    parse_interaction_line, parse_ollama_line, parse_openai_line, reasoning_effort_rejected,
    send_parsed, tool_call_rejected,
};

#[derive(Debug)]
pub enum StreamEvent {
    Delta {
        request_id: u64,
        text: String,
    },
    Reasoning {
        request_id: u64,
        text: String,
    },
    ToolProgress {
        request_id: u64,
        name: String,
        detail: String,
        bytes: u64,
    },
    Usage {
        request_id: u64,
        prompt_tokens: u64,
        completion_tokens: u64,
    },
    ToolCalls {
        request_id: u64,
        calls: Vec<ToolCall>,
    },
    /// A request failed and is being tried again.
    Retrying {
        request_id: u64,
        attempt: u32,
        delay_secs: u64,
        reason: String,
    },
    /// A stream went silent or closed before the response finished. The
    /// request itself is over; the interface resumes the turn automatically
    /// instead of reporting the response as dead.
    Stalled {
        request_id: u64,
        message: String,
    },
    /// The reply hit the provider's output token cap (`finish_reason:
    /// "length"`). The request is over; the interface keeps the partial text
    /// and asks the model to continue instead of reporting a failure.
    OutputLimit {
        request_id: u64,
    },
    Done {
        request_id: u64,
    },
    Error {
        request_id: u64,
        message: String,
    },
}

impl StreamEvent {
    pub fn request_id(&self) -> u64 {
        match self {
            Self::Delta { request_id, .. }
            | Self::Reasoning { request_id, .. }
            | Self::ToolProgress { request_id, .. }
            | Self::Usage { request_id, .. }
            | Self::ToolCalls { request_id, .. }
            | Self::Retrying { request_id, .. }
            | Self::Done { request_id }
            | Self::Stalled { request_id, .. }
            | Self::OutputLimit { request_id }
            | Self::Error { request_id, .. } => *request_id,
        }
    }

    /// Streamed text that can wait for the fixed redraw cadence.
    pub fn is_text(&self) -> bool {
        matches!(
            self,
            Self::Delta { .. } | Self::Reasoning { .. } | Self::ToolProgress { .. }
        )
    }

    /// The request is over once one of these arrives.
    pub fn is_final(&self) -> bool {
        matches!(
            self,
            Self::Done { .. }
                | Self::Error { .. }
                | Self::OutputLimit { .. }
                | Self::Stalled { .. }
        )
    }
}

#[derive(Clone)]
pub struct Backend {
    protocol: Protocol,
    provider: ProviderKind,
    provider_label: String,
    model: String,
    base_url: String,
    /// Endpoint `/generate` calls, when the user set one that is not
    /// `<base_url>/images/generations`.
    image_url: Option<String>,
    /// Endpoint chat-mode requests go to, when the user set one: the same
    /// model, protocol and key, routed somewhere other than the provider.
    chat_url: Option<String>,
    api_key: Option<String>,
    auth: AuthKind,
    models: Vec<SavedModel>,
    /// Custom system prompt text, appended to the built-in one.
    custom_prompt: Option<String>,
    /// Reasoning effort hint sent with OpenAI-compatible requests.
    reasoning_effort: Option<String>,
    /// `base_url|model|effort` keys a provider has already refused: the hint is
    /// dropped for the rest of the process instead of costing a failed request
    /// on every turn. Shared between clones, so every tab learns once.
    rejected_effort: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    client: Client,
}

impl Default for Backend {
    /// An unconfigured placeholder for parked tab snapshots; `open_tab`
    /// swaps in a clone of the current backend right after.
    fn default() -> Self {
        Self {
            provider: ProviderKind::Unconfigured,
            protocol: Protocol::default(),
            provider_label: "unconfigured".to_owned(),
            model: String::new(),
            base_url: String::new(),
            image_url: None,
            chat_url: None,
            api_key: None,
            auth: AuthKind::None,
            models: Vec::new(),
            custom_prompt: None,
            reasoning_effort: None,
            rejected_effort: Default::default(),
            client: Client::new(),
        }
    }
}

impl Backend {
    pub fn new(config: &Config) -> Result<Self> {
        // The client keeps the shared keepalive, pool and proxy tuning, plus
        // the saved extra headers a gateway insists on.
        let client = crate::net::provider_client()?;
        Ok(Self {
            provider: config.provider,
            protocol: config.protocol,
            provider_label: config.provider_label.clone(),
            model: config.model.clone(),
            base_url: config.base_url.trim_end_matches('/').to_owned(),
            image_url: config.image_url.clone(),
            chat_url: config.chat_url.clone(),
            api_key: config.api_key.clone(),
            auth: config.auth,
            models: config.models.clone(),
            custom_prompt: config.system_prompt.clone(),
            reasoning_effort: config.reasoning_effort.clone(),
            rejected_effort: Default::default(),
            client,
        })
    }

    /// Rebuild the HTTP client after a `/set proxy`, `/set ca`, `/set http2`
    /// or `/set header`: the next request uses the new settings.
    pub fn reload_client(&mut self) -> Result<()> {
        self.client = crate::net::provider_client()?;
        Ok(())
    }

    pub const fn is_configured(&self) -> bool {
        !matches!(self.provider, ProviderKind::Unconfigured)
    }

    pub const fn provider_kind(&self) -> ProviderKind {
        self.provider
    }

    pub fn provider_label(&self) -> &str {
        &self.provider_label
    }

    pub fn set_provider_label(&mut self, label: String) {
        self.provider_label = label;
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Human-readable model name: uses the saved model's `name` if non-empty,
    /// otherwise falls back to the raw model id.
    pub fn model_display(&self) -> &str {
        self.models
            .iter()
            .find(|m| m.id == self.model && !m.name.trim().is_empty())
            .map(|m| m.name.as_str())
            .unwrap_or(&self.model)
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The endpoint `/generate` calls: the user's own URL when they set one,
    /// the connected provider's `<base>/images/generations` otherwise.
    pub fn image_url(&self) -> Option<&str> {
        self.image_url.as_deref()
    }

    pub fn set_image_url(&mut self, url: Option<String>) {
        self.image_url = url;
    }

    /// The endpoint chat mode calls: the user's own URL when they set one,
    /// the provider's base URL otherwise.
    pub fn chat_url(&self) -> Option<&str> {
        self.chat_url.as_deref()
    }

    pub fn set_chat_url(&mut self, url: Option<String>) {
        self.chat_url = url;
    }

    /// The base URL one request goes to: chat mode may be pointed at its own
    /// endpoint, and only the base changes — model, protocol and key stay the
    /// provider's.
    fn request_base(&self, prompt: Prompt) -> &str {
        match (prompt.chat(), self.chat_url.as_deref()) {
            (true, Some(url)) if !url.trim().is_empty() => url,
            _ => self.base_url.as_str(),
        }
    }

    pub fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    pub const fn auth(&self) -> AuthKind {
        self.auth
    }

    pub const fn protocol(&self) -> Protocol {
        self.protocol
    }

    pub fn set_protocol(&mut self, protocol: Protocol) {
        self.protocol = protocol;
    }

    /// Whether this request goes to the Interactions API. Only a
    /// Gemini-protocol connection whose model names the Antigravity agent
    /// takes that endpoint; every other Gemini model keeps
    /// `:streamGenerateContent`.
    fn uses_interactions(&self) -> bool {
        let gemini_protocol = self.provider == ProviderKind::Gemini
            || (self.provider == ProviderKind::Custom && self.protocol == Protocol::Gemini);
        gemini_protocol && is_antigravity_agent(&self.model)
    }

    fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match (self.auth, self.api_key.as_deref()) {
            (AuthKind::Bearer | AuthKind::Jwt, Some(key)) => request.bearer_auth(key),
            (AuthKind::XApiKey, Some(key)) => request.header("x-api-key", key),
            _ => request,
        }
    }

    pub fn saved_models(&self) -> &[SavedModel] {
        &self.models
    }

    pub fn set_saved_models(&mut self, models: Vec<SavedModel>) {
        self.models = models;
    }

    /// Dollars per million tokens for the active model, when the catalog that
    /// saved this connection listed a price.
    pub fn model_price(&self) -> Option<(f64, f64)> {
        self.models
            .iter()
            .find(|saved| {
                saved.id.eq_ignore_ascii_case(&self.model)
                    || (!saved.name.is_empty() && saved.name.eq_ignore_ascii_case(&self.model))
            })
            .and_then(|saved| saved.input_cost.zip(saved.output_cost))
    }
    pub fn set_model(&mut self, model: String) {
        self.model = model;
    }

    /// Replace the live key, e.g. right after the user edited the endpoint's
    /// key in the connect dialog.
    pub fn set_api_key(&mut self, api_key: Option<String>) {
        self.api_key = api_key;
    }

    /// A failover backend: the same connection pointed at another model — and
    /// at another provider's endpoint when the failover crosses providers.
    pub fn failover(
        &self,
        model: &str,
        base_url: &str,
        api_key: Option<&str>,
        auth: AuthKind,
    ) -> Self {
        let mut clone = self.clone();
        clone.model = model.to_owned();
        clone.base_url = base_url.trim_end_matches('/').to_owned();
        clone.api_key = api_key.map(str::to_owned);
        clone.auth = auth;
        if base_url.trim_end_matches('/') != self.base_url {
            clone.provider = ProviderKind::Custom;
        }
        clone
    }

    pub fn update_model_context_window(&mut self, model_id: &str, context_window: Option<u64>) {
        for model in &mut self.models {
            if model.id.eq_ignore_ascii_case(model_id) {
                model.context_window = context_window;
            }
        }
    }

    pub fn system_prompt(&self) -> Option<&str> {
        self.custom_prompt.as_deref()
    }

    pub fn set_system_prompt(&mut self, value: Option<String>) {
        self.custom_prompt = value;
    }

    pub fn reasoning_effort(&self) -> Option<&str> {
        self.reasoning_effort.as_deref()
    }

    pub fn set_reasoning_effort(&mut self, value: Option<String>) {
        self.reasoning_effort = value;
    }

    /// The effort to send: the configured one unless this endpoint already
    /// refused that exact value for this model. Changing the value (or the
    /// model) tries again, because another value may be the supported one.
    fn effort_to_send(&self) -> Option<String> {
        let effort = self
            .reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|effort| !effort.is_empty())?;
        let key = self.effort_key(effort);
        let refused = self
            .rejected_effort
            .lock()
            .map(|keys| keys.contains(&key))
            .unwrap_or(false);
        (!refused).then(|| effort.to_owned())
    }

    /// Record that this endpoint refused one effort value, so later turns skip
    /// it instead of paying a failed request first.
    fn reject_effort(&self, effort: &str) {
        if let Ok(mut keys) = self.rejected_effort.lock() {
            keys.insert(self.effort_key(effort));
        }
    }

    fn effort_key(&self, effort: &str) -> String {
        format!("{}|{}|{effort}", self.base_url, self.model)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn configure(
        &mut self,
        provider: ProviderKind,
        provider_label: String,
        model: String,
        base_url: String,
        api_key: Option<String>,
        auth: AuthKind,
        models: Vec<SavedModel>,
    ) {
        self.provider = provider;
        self.protocol = Protocol::for_provider(provider);
        self.provider_label = provider_label;
        self.model = model;
        self.base_url = base_url.trim_end_matches('/').to_owned();
        self.api_key = api_key;
        self.auth = auth;
        self.models = models;
    }

    /// Forget the live connection: no provider, model or key, so the interface
    /// asks the user to connect one before the next turn.
    pub fn reset_connection(&mut self) {
        let default = Self::default();
        self.provider = default.provider;
        self.protocol = default.protocol;
        self.provider_label = default.provider_label;
        self.model = default.model;
        self.base_url = default.base_url;
        self.api_key = default.api_key;
        self.auth = default.auth;
        self.models = default.models;
    }

    /// One helper request: empty conversation, no tools, and the answer text
    /// as the result. Used for the `delegate` tool and the naming requests.
    /// `mode_note` is appended to the system prompt; `workspace` is the root
    /// the prompt's working-directory line shows.
    pub async fn complete_once(
        self,
        brief: &'static str,
        task: &str,
        workspace: PathBuf,
    ) -> Result<String> {
        // The request id never reaches the app: this channel is task-local.
        let request_id = u64::MAX;
        let (events, mut receiver) = mpsc::unbounded_channel();
        let messages = vec![Message::new(Role::User, task)];
        self.stream(
            request_id,
            messages,
            Prompt::NoTools,
            Some(brief.to_owned()),
            workspace,
            events,
        )
        .await;
        let mut text = String::new();
        while let Some(event) = receiver.recv().await {
            match event {
                StreamEvent::Delta { text: delta, .. } => text.push_str(&delta),
                StreamEvent::Stalled { message, .. } => bail!("{message}"),
                StreamEvent::Error { message, .. } => bail!("{message}"),
                StreamEvent::OutputLimit { .. } => bail!("{OUTPUT_LIMIT}"),
                StreamEvent::Done { .. } => break,
                _ => {}
            }
        }
        if text.is_empty() {
            bail!("the subagent returned no content");
        }
        Ok(text.trim().to_owned())
    }

    pub async fn stream(
        self,
        request_id: u64,
        messages: Vec<Message>,
        prompt: Prompt,
        mode_note: Option<String>,
        workspace: PathBuf,
        events: mpsc::UnboundedSender<StreamEvent>,
    ) {
        // A provider that cannot carry tool calls takes the prompt without the
        // tool text; a request to the Antigravity agent does too, because that
        // agent runs its own tools in a remote sandbox. A chat turn keeps its
        // bare prompt either way.
        let tools_unsupported = self.uses_interactions()
            || !matches!(
                self.provider,
                ProviderKind::OpenAi
                    | ProviderKind::Custom
                    | ProviderKind::Anthropic
                    | ProviderKind::Gemini
            );
        let prompt = if prompt.tools() && tools_unsupported {
            Prompt::NoTools
        } else {
            prompt
        };
        let result = match self.provider {
            ProviderKind::Unconfigured => Err(anyhow!(
                "no provider connected; run /provider connect to get started"
            )),
            _ if self.model.trim().is_empty() => Err(anyhow!(
                "no model selected; run /provider models or /provider connect"
            )),
            _ if self.base_url.trim().is_empty() => {
                Err(anyhow!("no endpoint URL configured; run /provider connect"))
            }
            _ if self.auth.requires_token() && self.api_key.is_none() => {
                Err(anyhow!("no API key configured; run /provider connect"))
            }
            ProviderKind::OpenAi | ProviderKind::Custom => match self.protocol {
                Protocol::ChatCompletions => {
                    self.stream_openai(
                        request_id,
                        &messages,
                        prompt,
                        mode_note.clone(),
                        &workspace,
                        &events,
                    )
                    .await
                }
                Protocol::Responses => {
                    self.stream_responses(
                        request_id,
                        &messages,
                        prompt,
                        mode_note.clone(),
                        &workspace,
                        &events,
                    )
                    .await
                }
                Protocol::Messages => {
                    self.stream_anthropic(
                        request_id,
                        &messages,
                        prompt,
                        mode_note.clone(),
                        &workspace,
                        &events,
                    )
                    .await
                }
                Protocol::Gemini => {
                    self.stream_gemini_route(
                        request_id,
                        &messages,
                        prompt,
                        mode_note.clone(),
                        &workspace,
                        &events,
                    )
                    .await
                }
            },
            ProviderKind::Ollama => {
                self.stream_ollama(
                    request_id,
                    &messages,
                    prompt,
                    mode_note.clone(),
                    &workspace,
                    &events,
                )
                .await
            }
            ProviderKind::Anthropic => {
                self.stream_anthropic(
                    request_id,
                    &messages,
                    prompt,
                    mode_note.clone(),
                    &workspace,
                    &events,
                )
                .await
            }
            ProviderKind::Gemini => {
                self.stream_gemini_route(
                    request_id,
                    &messages,
                    prompt,
                    mode_note.clone(),
                    &workspace,
                    &events,
                )
                .await
            }
        };
        match result {
            Ok(()) => {
                let _ = events.send(StreamEvent::Done { request_id });
            }
            Err(error) => {
                // A stall is typed: the interface resumes the turn instead of
                // reporting the response as dead. So is a capped reply: the
                // interface keeps the partial text and continues it.
                let stalled = error.downcast_ref::<Stalled>().is_some();
                let capped = error.downcast_ref::<OutputLimit>().is_some();
                let _ = events.send(if stalled {
                    StreamEvent::Stalled {
                        request_id,
                        message: format!("{error:#}"),
                    }
                } else if capped {
                    StreamEvent::OutputLimit { request_id }
                } else {
                    StreamEvent::Error {
                        request_id,
                        message: format!("{error:#}"),
                    }
                });
            }
        }
    }

    async fn stream_openai(
        &self,
        request_id: u64,
        messages: &[Message],
        prompt: Prompt,
        mode_note: Option<String>,
        workspace: &Path,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        // A custom endpoint may refuse the optional parts of the request: the
        // tool schema, or the `reasoning_effort` hint. Each is dropped once
        // and the request retried, so a hint the endpoint does not know never
        // costs the turn. Both flags only ever go from on to off, so the
        // ladder ends.
        let mut tooling = prompt.tools();
        let mut effort = self.effort_to_send();
        loop {
            // Chat keeps its chat prompt; an agent turn that lost its tools
            // falls back to the plain agent prompt.
            let once_prompt = if tooling || prompt.chat() {
                prompt
            } else {
                Prompt::NoTools
            };
            let result = self
                .stream_openai_once(
                    request_id,
                    messages,
                    once_prompt,
                    effort.as_deref(),
                    mode_note.clone(),
                    workspace,
                    events,
                )
                .await;
            let error = match result {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            let detail = format!("{error:#}");
            if let Some(refused) = effort.as_deref() {
                if reasoning_effort_rejected(&detail) {
                    self.reject_effort(refused);
                    // No guessing at a value this endpoint does take: the
                    // hint is dropped for this model, and `/set effort <other>`
                    // asks again with a value the provider may accept.
                    effort = None;
                    let _ = events.send(StreamEvent::Retrying {
                        request_id,
                        attempt: 1,
                        delay_secs: 0,
                        reason: "provider rejected the reasoning effort; retrying without it"
                            .to_owned(),
                    });
                    continue;
                }
            }
            if tooling && tool_call_rejected(&detail) {
                tooling = false;
                let _ = events.send(StreamEvent::Retrying {
                    request_id,
                    attempt: 1,
                    delay_secs: 0,
                    reason: "provider rejected tool calls; continuing without tools".to_owned(),
                });
                continue;
            }
            return Err(error);
        }
    }

    async fn stream_openai_once(
        &self,
        request_id: u64,
        messages: &[Message],
        prompt: Prompt,
        effort: Option<&str>,
        mode_note: Option<String>,
        workspace: &Path,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        let tooling = prompt.tools();
        let mut request = serde_json::json!({
            "model": self.model,
            "messages": request_messages(
                messages,
                prompt,
                if matches!(
                    self.provider,
                    ProviderKind::OpenAi | ProviderKind::Custom
                ) {
                    ImageStyle::Parts
                } else {
                    ImageStyle::None
                },
                self.custom_prompt.as_deref(),
                mode_note.as_deref(),
                workspace,
            )?,
            "stream": true,
            "stream_options": { "include_usage": true },
        });
        if tooling {
            request["tools"] = tools::definitions();
        }
        if let Some(effort) = effort.filter(|effort| !effort.trim().is_empty()) {
            request["reasoning_effort"] = serde_json::Value::String(effort.to_owned());
        }
        let response = send_with_retry("provider API", request_id, events, || {
            let mut builder = self
                .client
                .post(completion_url(self.request_base(prompt)))
                .json(&request);
            if let Some(api_key) = &self.api_key {
                builder = match self.auth {
                    AuthKind::Bearer | AuthKind::Jwt => builder.bearer_auth(api_key),
                    AuthKind::XApiKey => builder.header("x-api-key", api_key.as_str()),
                    AuthKind::None => builder,
                };
            }
            builder
        })
        .await?;
        let mut state = OpenAiState::default();
        consume_lines(response, |line| {
            let (parsed, done) = parse_openai_line(line, &mut state)?;
            let more = send_parsed(request_id, parsed, done, events)?;
            // Text of the final chunk is already sent; a capped reply is
            // reported as its own event so the turn continues instead of
            // passing as a finished one.
            if done && state.truncated {
                return Err(OutputLimit.into());
            }
            Ok(more)
        })
        .await?;
        let calls = state.finish(request_id);
        if !calls.is_empty() {
            events.send(StreamEvent::ToolCalls { request_id, calls })?;
        }
        Ok(())
    }

    async fn stream_ollama(
        &self,
        request_id: u64,
        messages: &[Message],
        prompt: Prompt,
        mode_note: Option<String>,
        workspace: &Path,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        let mut request = serde_json::json!({
            "model": self.model,
            "messages": request_messages(
                messages,
                prompt,
                ImageStyle::Ollama,
                self.custom_prompt.as_deref(),
                mode_note.as_deref(),
                workspace,
            )?,
            "stream": true,
        });
        // Ollama only streams `message.thinking` when asked; a model without
        // thinking support rejects the flag, so it follows the effort setting.
        if self
            .reasoning_effort
            .as_deref()
            .is_some_and(|effort| !effort.trim().is_empty())
        {
            request["think"] = serde_json::Value::Bool(true);
        }
        let response = send_with_retry("Ollama", request_id, events, || {
            self.client
                .post(format!("{}/api/chat", self.request_base(prompt)))
                .json(&request)
        })
        .await?;
        consume_lines(response, |line| {
            let (parsed, done) = parse_ollama_line(line)?;
            send_parsed(request_id, parsed, done, events)
        })
        .await
    }

    async fn stream_anthropic(
        &self,
        request_id: u64,
        messages: &[Message],
        prompt: Prompt,
        mode_note: Option<String>,
        workspace: &Path,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        let tooling = prompt.tools();
        let (system, payload_messages) = anthropic_request_payload(
            messages,
            prompt,
            self.custom_prompt.as_deref(),
            mode_note.clone(),
            workspace,
        )?;
        let mut request = serde_json::json!({
            "model": self.model,
            "max_tokens": 8192,
            "messages": payload_messages,
            "stream": true,
        });
        // Prompt caching: breakpoints after the system prompt, the tool list
        // and the newest message, so each turn rereads the stable prefix at
        // the cached rate instead of paying for the whole history again.
        let cached = serde_json::json!({"type": "ephemeral"});
        if let Some(sys) = system {
            request["system"] = serde_json::json!([{
                "type": "text",
                "text": sys,
                "cache_control": cached,
            }]);
        }
        if tooling {
            let mut tools = anthropic_tools();
            if let Some(last) = tools.as_array_mut().and_then(|tools| tools.last_mut()) {
                last["cache_control"] = cached.clone();
            }
            request["tools"] = tools;
        }
        if let Some(block) = request["messages"]
            .as_array_mut()
            .and_then(|messages| messages.last_mut())
            .and_then(|message| message["content"].as_array_mut())
            .and_then(|content| content.last_mut())
        {
            block["cache_control"] = cached;
        }
        if let Some(effort) = self
            .reasoning_effort
            .as_deref()
            .filter(|effort| !effort.trim().is_empty())
        {
            let budget = match effort {
                "low" => 1024,
                "medium" => 2048,
                "high" => 4096,
                "max" => 8192,
                _ => 2048,
            };
            request["thinking"] = serde_json::json!({
                "type": "enabled",
                "budget_tokens": budget,
            });
            request["max_tokens"] = serde_json::json!(budget + 4096);
        }
        let url = anthropic_url(self.request_base(prompt));
        let response = send_with_retry("Anthropic", request_id, events, || {
            let mut builder = self
                .client
                .post(&url)
                .header("anthropic-version", "2023-06-01")
                .header("content-type", "application/json")
                .json(&request);
            if self.provider == ProviderKind::Custom {
                builder = self.authorize(builder);
            } else if let Some(api_key) = &self.api_key {
                builder = builder.header("x-api-key", api_key.as_str());
            }
            builder
        })
        .await?;
        let mut state = OpenAiState::default();
        consume_lines(response, |line| {
            let (parsed, done) = parse_anthropic_line(line, &mut state)?;
            send_parsed(request_id, parsed, done, events)
        })
        .await?;
        let calls = state.finish(request_id);
        if !calls.is_empty() {
            events.send(StreamEvent::ToolCalls { request_id, calls })?;
        }
        Ok(())
    }

    async fn stream_gemini_route(
        &self,
        request_id: u64,
        messages: &[Message],
        prompt: Prompt,
        mode_note: Option<String>,
        workspace: &Path,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        if self.uses_interactions() {
            self.stream_interactions(request_id, messages, prompt, mode_note, workspace, events)
                .await
        } else {
            self.stream_gemini(request_id, messages, prompt, mode_note, workspace, events)
                .await
        }
    }

    /// The Antigravity agent is reachable only through the Interactions API
    /// (`POST <base>/interactions`), which streams typed steps instead of the
    /// `:streamGenerateContent` candidates. The agent works in its own sandbox,
    /// so no client tools are declared and no tool calls come back.
    async fn stream_interactions(
        &self,
        request_id: u64,
        messages: &[Message],
        prompt: Prompt,
        mode_note: Option<String>,
        workspace: &Path,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        let request = interactions_request_payload(
            &self.model,
            messages,
            prompt,
            self.custom_prompt.as_deref(),
            mode_note,
            workspace,
        )?;
        let url = interactions_url(self.request_base(prompt));
        let response = send_with_retry("Interactions", request_id, events, || {
            let mut builder = self
                .client
                .post(&url)
                .header("content-type", "application/json")
                .json(&request);
            if self.provider == ProviderKind::Custom {
                builder = self.authorize(builder);
            } else if let Some(api_key) = &self.api_key {
                builder = builder.header("x-goog-api-key", api_key.as_str());
            }
            builder
        })
        .await?;
        let mut state = OpenAiState::default();
        consume_lines(response, |line| {
            let (parsed, done) = parse_interaction_line(line, &mut state)?;
            let more = send_parsed(request_id, parsed, done, events)?;
            if done && state.truncated {
                return Err(OutputLimit.into());
            }
            Ok(more)
        })
        .await
    }

    async fn stream_gemini(
        &self,
        request_id: u64,
        messages: &[Message],
        prompt: Prompt,
        mode_note: Option<String>,
        workspace: &Path,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        let tooling = prompt.tools();
        let (system_instruction, contents) = gemini_request_payload(
            messages,
            prompt,
            self.custom_prompt.as_deref(),
            mode_note.clone(),
            workspace,
        )?;
        let mut request = serde_json::json!({
            "contents": contents,
        });
        if let Some(system) = system_instruction {
            request["systemInstruction"] = system;
        }
        if tooling {
            request["tools"] = gemini_tools();
        }
        let url = gemini_url(self.request_base(prompt), &self.model);
        let response = send_with_retry("Gemini", request_id, events, || {
            let mut builder = self
                .client
                .post(&url)
                .header("content-type", "application/json")
                .json(&request);
            if self.provider == ProviderKind::Custom {
                builder = self.authorize(builder);
            } else if let Some(api_key) = &self.api_key {
                builder = builder.header("x-goog-api-key", api_key.as_str());
            }
            builder
        })
        .await?;
        let mut state = OpenAiState::default();
        consume_lines(response, |line| {
            let (parsed, done) = parse_gemini_line(line, &mut state)?;
            send_parsed(request_id, parsed, done, events)
        })
        .await?;
        let calls = state.finish(request_id);
        if !calls.is_empty() {
            events.send(StreamEvent::ToolCalls { request_id, calls })?;
        }
        Ok(())
    }
}

/// Shown when a provider ends a reply with `finish_reason: "length"` and the
/// automatic continuation has run out of attempts.
pub(crate) const OUTPUT_LIMIT: &str = "the provider stopped the reply at its output token limit \
(finish_reason: length). Reasoning tokens count toward it, so long thinking can use the whole \
budget before any answer. Lower it with /set effort low, or raise the model's output budget.";

/// Typed error: the reply stopped at the output token cap. The interface keeps
/// the partial text and continues the reply instead of reporting a failure.
#[derive(Debug)]
pub(crate) struct OutputLimit;

impl std::fmt::Display for OutputLimit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(OUTPUT_LIMIT)
    }
}

impl std::error::Error for OutputLimit {}

fn anthropic_url(base_url: &str) -> String {
    generation_url(base_url, "/messages")
}

/// Whether the model id names the Antigravity agent (`antigravity`,
/// `antigravity-preview-09-2026`, optionally behind a `models/` prefix). A
/// provider prefix such as `antigravity/claude-sonnet-4-6` names another
/// routing scheme, so only the last path segment counts.
fn is_antigravity_agent(model: &str) -> bool {
    let id = model.trim().rsplit('/').next().unwrap_or_default();
    id.trim_start_matches("models/")
        .to_ascii_lowercase()
        .starts_with("antigravity")
}

fn interactions_url(base_url: &str) -> String {
    let base = generation_url(base_url, "/interactions");
    let Ok(mut url) = reqwest::Url::parse(&base) else {
        return base;
    };
    // `alt=sse` asks generateContent for SSE; the Interactions API streams on
    // the body's own `stream` field, so the parameter is dropped. Proxy
    // routing keys stay.
    let query = url
        .query_pairs()
        .filter(|(key, _)| key != "alt")
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect::<Vec<_>>();
    url.set_query(None);
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    url.to_string()
}

fn gemini_url(base_url: &str, model: &str) -> String {
    let base = generation_url(
        base_url,
        &format!(
            "/models/{}:streamGenerateContent",
            model.trim_start_matches("models/")
        ),
    );
    let Ok(mut url) = reqwest::Url::parse(&base) else {
        return base;
    };
    let query = url
        .query_pairs()
        .filter(|(key, _)| key != "alt")
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect::<Vec<_>>();
    url.set_query(None);
    url.query_pairs_mut()
        .extend_pairs(query)
        .append_pair("alt", "sse");
    url.to_string()
}

fn completion_url(base_url: &str) -> String {
    generation_url(base_url, "/chat/completions")
}

/// Change only the URL path: a full generation endpoint and proxy query
/// parameters are both accepted without duplicating protocol suffixes.
fn generation_url(base: &str, suffix: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(base.trim()) else {
        return format!("{}{suffix}", base.trim_end_matches('/'));
    };
    let path = url.path().trim_end_matches('/');
    let root = ["/chat/completions", "/responses", "/messages"]
        .iter()
        .find_map(|end| path.strip_suffix(end))
        .or_else(|| {
            path.split_once("/models/")
                .filter(|(_, tail)| tail.contains(":streamGenerateContent"))
                .map(|(root, _)| root)
        })
        .unwrap_or(path);
    let path = format!("{root}{suffix}");
    url.set_path(&path);
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::{anthropic_url, completion_url, gemini_url};

    /// Stand up a one-shot HTTP server that answers like an OpenAI-compatible
    /// stream with the text `hi`, and hand back the request body it read.
    async fn capture_request(
        backend: super::Backend,
        prompt: super::Prompt,
        workspace: std::path::PathBuf,
    ) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut backend = backend;
        backend.configure(
            crate::config::ProviderKind::OpenAi,
            "test".to_owned(),
            "test-model".to_owned(),
            format!("http://{address}"),
            Some("key".to_owned()),
            crate::config::AuthKind::Bearer,
            Vec::new(),
        );
        let (events, _receiver) = tokio::sync::mpsc::unbounded_channel();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 8192];
            let body_start = loop {
                let read = stream.read(&mut chunk).await.unwrap();
                assert!(read > 0, "the client closed before sending a body");
                buffer.extend_from_slice(&chunk[..read]);
                if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                    break end + 4;
                }
            };
            let head = String::from_utf8_lossy(&buffer[..body_start]).to_ascii_lowercase();
            let length: usize = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map(|value| value.trim().parse().unwrap())
                .expect("a content length");
            while buffer.len() < body_start + length {
                let read = stream.read(&mut chunk).await.unwrap();
                buffer.extend_from_slice(&chunk[..read]);
            }
            let body =
                String::from_utf8_lossy(&buffer[body_start..body_start + length]).into_owned();
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n\
                      data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: [DONE]\n\n",
                )
                .await
                .unwrap();
            stream.flush().await.unwrap();
            body
        });
        let messages = vec![crate::session::Message::new(
            crate::session::Role::User,
            "hello",
        )];
        backend
            .stream(u64::MAX, messages, prompt, None, workspace, events)
            .await;
        server.await.unwrap()
    }

    /// Chat mode must reach the wire as a plain conversation: no tool schema,
    /// no AGENTS.md, no skills listing. A build turn keeps all three.
    #[tokio::test]
    async fn only_an_agent_turn_puts_tools_and_project_files_on_the_wire() {
        let workspace = crate::temp::unique_dir("chat-prompt");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(workspace.join("AGENTS.md"), "cargo build is allowed").unwrap();

        let chat = capture_request(
            super::Backend::default(),
            super::Prompt::Chat,
            workspace.clone(),
        )
        .await;
        // Nothing is injected: no system entry reaches the wire.
        assert!(!chat.contains("system"), "{chat}");
        assert!(!chat.contains("\"tools\":"), "{chat}");
        assert!(!chat.contains("Project Markdown context"), "{chat}");
        assert!(!chat.contains("cargo build is allowed"), "{chat}");
        assert!(!chat.contains("The user installed skills"), "{chat}");

        let build = capture_request(
            super::Backend::default(),
            super::Prompt::Tools,
            workspace.clone(),
        )
        .await;
        assert!(build.contains("\"tools\":"), "{build}");
        assert!(build.contains("Project Markdown context"), "{build}");
        assert!(build.contains("cargo build is allowed"), "{build}");
        let _ = std::fs::remove_dir_all(workspace);
    }

    #[test]
    fn a_refused_effort_is_not_sent_again_for_that_model() {
        use crate::backend::Backend;
        let mut backend = Backend::default();
        backend.base_url = "https://api.example.com/v1".to_owned();
        backend.model = "agnes-2.5-flash".to_owned();
        backend.reasoning_effort = Some("max".to_owned());
        assert_eq!(backend.effort_to_send().as_deref(), Some("max"));
        // The endpoint refuses it once: later turns skip the hint entirely.
        backend.reject_effort("max");
        assert_eq!(backend.effort_to_send(), None);
        // Another value is a fresh question, and another model too.
        backend.reasoning_effort = Some("high".to_owned());
        assert_eq!(backend.effort_to_send().as_deref(), Some("high"));
        backend.reasoning_effort = Some("max".to_owned());
        backend.model = "gpt-4o".to_owned();
        assert_eq!(backend.effort_to_send().as_deref(), Some("max"));
    }

    #[test]
    fn chat_mode_routes_through_its_own_endpoint_and_nothing_else_does() {
        let mut backend = super::Backend::default();
        backend.base_url = "https://provider.test/v1".to_owned();
        backend.chat_url = Some("https://mirror.test/v1".to_owned());
        assert_eq!(
            backend.request_base(super::Prompt::Chat),
            "https://mirror.test/v1"
        );
        // Build, plan and tools-off turns stay on the provider.
        assert_eq!(
            backend.request_base(super::Prompt::Tools),
            "https://provider.test/v1"
        );
        assert_eq!(
            backend.request_base(super::Prompt::NoTools),
            "https://provider.test/v1"
        );
        // A blank route is no route.
        backend.chat_url = Some("   ".to_owned());
        assert_eq!(
            backend.request_base(super::Prompt::Chat),
            "https://provider.test/v1"
        );
    }

    #[test]
    fn reset_connection_leaves_no_provider_behind() {
        let mut backend = super::Backend::default();
        backend.configure(
            super::ProviderKind::OpenAi,
            "endpoint".to_owned(),
            "gpt-4o".to_owned(),
            "https://api.example.com/v1".to_owned(),
            Some("sk-test".to_owned()),
            super::AuthKind::Bearer,
            Vec::new(),
        );
        assert!(backend.is_configured());
        backend.reset_connection();
        assert!(!backend.is_configured());
        assert_eq!(backend.model(), "");
        assert_eq!(backend.base_url(), "");
        assert_eq!(backend.api_key(), None);
    }

    #[test]
    fn completion_url_accepts_a_base_or_full_endpoint() {
        assert_eq!(
            completion_url("https://api.example.com/v1"),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(
            completion_url("https://api.example.com/v1/chat/completions/"),
            "https://api.example.com/v1/chat/completions"
        );
    }

    #[test]
    fn provider_urls_handle_base_and_paths() {
        assert_eq!(
            anthropic_url("https://api.anthropic.com/v1"),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            anthropic_url("https://api.anthropic.com/v1/messages/"),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            gemini_url(
                "https://generativelanguage.googleapis.com/v1beta",
                "gemini-2.0-flash"
            ),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:streamGenerateContent?alt=sse"
        );
    }
}
