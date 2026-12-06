//! SSE parsing: turning a provider's streamed lines into `StreamEvent`s.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use reqwest::Response;
use serde::Deserialize;
use tokio::sync::mpsc;

use super::StreamEvent;
use crate::session::ToolCall;

/// How long a stream may go silent before we stop waiting on it.
///
/// A provider that stops sending bytes has usually hung: a proxy holding the
/// connection, a dropped socket the OS has not noticed yet. Sixty seconds is
/// long enough for a slow first token on a big model and short enough that a
/// hang becomes a retry instead of a spinner that never ends.
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// A stream that went silent or closed before the response finished: a
/// dropped connection, a proxy timeout, or a provider that stopped halfway.
/// Typed so the interface can tell a stall worth resuming from a provider
/// rejecting the request.
#[derive(Debug)]
pub(super) struct Stalled(pub(super) String);

impl std::fmt::Display for Stalled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Stalled {}

/// The stream closed without the parser seeing a completion marker: the
/// reply was cut short, not finished. Before this was an error, a dropped
/// connection quietly truncated the reply and the turn looked finished.
const STREAM_CUT_SHORT: &str = "the provider closed the stream before the response finished";

/// Whether a transport-level failure means the body was cut short rather
/// than the provider refusing the request: a dropped connection, a reset, a
/// proxy that closed mid-body (the `unexpected EOF during chunk size line`
/// reqwest reports), or a body read that failed halfway.
///
/// These arrive from the body stream itself, before any completion marker, so
/// they are stalls worth resuming: treating them as hard errors ended turns
/// that a retry would have finished.
fn transport_failure(error: &anyhow::Error) -> bool {
    if let Some(io) = error.downcast_ref::<std::io::Error>() {
        return !matches!(io.kind(), std::io::ErrorKind::InvalidData);
    }
    if let Some(request) = error.downcast_ref::<reqwest::Error>() {
        return request.is_body() || request.is_decode() || request.is_timeout();
    }
    // A decode error wraps the io error that caused it; the message names it
    // even when the concrete type was boxed away.
    let text = format!("{error:#}").to_ascii_lowercase();
    const CUT_SHORT: [&str; 6] = [
        "unexpected eof",
        "error reading a body from connection",
        "connection reset",
        "connection closed",
        "incomplete message",
        "body write aborted",
    ];
    CUT_SHORT.iter().any(|phrase| text.contains(phrase))
}

pub(super) async fn consume_lines<F>(response: Response, mut on_line: F) -> Result<()>
where
    F: FnMut(&str) -> Result<bool>,
{
    let mut stream = response.bytes_stream();
    let mut buffer = Vec::new();
    loop {
        let chunk = match tokio::time::timeout(STREAM_IDLE_TIMEOUT, stream.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            // The body read failed halfway: the same cut-short reply a
            // closed stream gives, so the turn resumes instead of dying.
            Ok(Some(Err(error))) => {
                let error = anyhow::Error::new(error);
                if transport_failure(&error) {
                    return Err(Stalled(format!(
                        "the response body was cut short mid-stream: {error}"
                    ))
                    .into());
                }
                return Err(error.context("reading the response stream"));
            }
            // The stream ended: flush a last line that had no trailing
            // newline, then report the cut-short reply below.
            Ok(None) => break,
            Err(_) => {
                return Err(Stalled(format!(
                    "the provider stopped sending for {}s; the connection may have dropped",
                    STREAM_IDLE_TIMEOUT.as_secs()
                ))
                .into());
            }
        };
        buffer.extend_from_slice(&chunk);
        while let Some(newline) = buffer.iter().position(|byte| *byte == b'\n') {
            let bytes = buffer.drain(..=newline).collect::<Vec<_>>();
            let line = std::str::from_utf8(&bytes[..newline])?.trim_end_matches('\r');
            if !on_line(line)? {
                return Ok(());
            }
        }
    }
    if !buffer.is_empty() && !on_line(std::str::from_utf8(&buffer)?)? {
        return Ok(());
    }
    Err(Stalled(STREAM_CUT_SHORT.to_owned()).into())
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum ParsedEvent {
    Delta(String),
    Reasoning(String),
    ToolProgress {
        name: String,
        detail: String,
        bytes: u64,
    },
    Usage {
        prompt_tokens: u64,
        completion_tokens: u64,
    },
}

pub(super) fn send_parsed(
    request_id: u64,
    events: Vec<ParsedEvent>,
    done: bool,
    sender: &mpsc::UnboundedSender<StreamEvent>,
) -> Result<bool> {
    for event in events {
        match event {
            ParsedEvent::Delta(text) => {
                sender.send(StreamEvent::Delta { request_id, text })?;
            }
            ParsedEvent::Reasoning(text) => {
                sender.send(StreamEvent::Reasoning { request_id, text })?;
            }
            ParsedEvent::ToolProgress {
                name,
                detail,
                bytes,
            } => {
                sender.send(StreamEvent::ToolProgress {
                    request_id,
                    name,
                    detail,
                    bytes,
                })?;
            }
            ParsedEvent::Usage {
                prompt_tokens,
                completion_tokens,
            } => {
                sender.send(StreamEvent::Usage {
                    request_id,
                    prompt_tokens,
                    completion_tokens,
                })?;
            }
        }
    }
    Ok(!done)
}

#[derive(Default)]
pub(super) struct OpenAiState {
    calls: BTreeMap<usize, ToolCallBuilder>,
    /// A Gemini thought signature that arrived on a part before the function
    /// call it belongs to (Gemini 2.5 puts it on the first part of the reply).
    pending_signature: Option<String>,
    /// The provider ended the reply with `finish_reason: "length"`: it hit the
    /// output token cap, so the reply (and any tool call) is incomplete.
    pub(super) truncated: bool,
    /// Inside an inline `<think>` block that some OpenAI-compatible proxies
    /// put in `content` instead of a reasoning field.
    in_think: bool,
    /// Tail of the last chunk that may be the start of a split tag.
    pending_tag: String,
}

const THINK_OPEN: &str = "<think>";
const THINK_CLOSE: &str = "</think>";

/// Length of the longest suffix of `text` that is a proper prefix of `tag`.
fn partial_tag_len(text: &str, tag: &str) -> usize {
    (1..tag.len())
        .rev()
        .find(|&len| text.ends_with(&tag[..len]))
        .unwrap_or(0)
}

impl OpenAiState {
    /// Emit a held partial tag as plain text once the stream ends.
    fn flush_think(&mut self) -> Option<ParsedEvent> {
        let text = std::mem::take(&mut self.pending_tag);
        (!text.is_empty()).then_some({
            if self.in_think {
                ParsedEvent::Reasoning(text)
            } else {
                ParsedEvent::Delta(text)
            }
        })
    }

    /// Split streamed content on inline `<think>` tags; tags may straddle chunks.
    fn split_think(&mut self, chunk: &str) -> Vec<ParsedEvent> {
        let mut text = std::mem::take(&mut self.pending_tag);
        text.push_str(chunk);
        let mut events = Vec::new();
        let mut rest = text.as_str();
        loop {
            let tag = if self.in_think {
                THINK_CLOSE
            } else {
                THINK_OPEN
            };
            let (before, found) = match rest.find(tag) {
                Some(at) => (&rest[..at], Some(at + tag.len())),
                None => {
                    let keep = partial_tag_len(rest, tag);
                    self.pending_tag = rest[rest.len() - keep..].to_owned();
                    (&rest[..rest.len() - keep], None)
                }
            };
            if !before.is_empty() {
                events.push(if self.in_think {
                    ParsedEvent::Reasoning(before.to_owned())
                } else {
                    ParsedEvent::Delta(before.to_owned())
                });
            }
            match found {
                Some(end) => {
                    self.in_think = !self.in_think;
                    rest = &rest[end..];
                }
                None => return events,
            }
        }
    }

    fn record(&mut self, calls: Vec<OpenAiToolCall>) -> Vec<ParsedEvent> {
        for call in calls {
            let builder = self.calls.entry(call.index).or_default();
            if let Some(id) = call.id.filter(|id| !id.is_empty()) {
                if builder.id.is_empty() {
                    builder.id = id;
                }
            }
            let Some(function) = call.function else {
                continue;
            };
            if let Some(name) = function.name.filter(|name| !name.is_empty()) {
                if builder.name.is_empty() {
                    builder.name = name;
                } else if !builder.name.ends_with(&name) {
                    builder.name.push_str(&name);
                }
            }
            if let Some(arguments) = function.arguments {
                builder.arguments.push_str(&arguments);
            }
        }
        self.progress()
    }

    fn progress(&mut self) -> Vec<ParsedEvent> {
        self.calls
            .values_mut()
            .filter_map(|builder| {
                let bytes = builder.arguments.len() as u64;
                let fresh = !builder.name.is_empty() && !builder.progressed;
                let grew = bytes - builder.progress_bytes >= PROGRESS_STEP;
                if !fresh && !grew {
                    return None;
                }
                builder.progressed = true;
                builder.progress_bytes = bytes;
                let detail = progress_detail(&builder.name, &builder.arguments);
                Some(ParsedEvent::ToolProgress {
                    name: builder.name.clone(),
                    detail,
                    bytes,
                })
            })
            .collect()
    }

    pub(super) fn record_tool_start(
        &mut self,
        index: usize,
        id: String,
        name: String,
    ) -> Vec<ParsedEvent> {
        let builder = self.calls.entry(index).or_default();
        if !id.is_empty() {
            builder.id = id;
        }
        if !name.is_empty() {
            builder.name = name;
        }
        self.progress()
    }

    pub(super) fn record_tool_delta(
        &mut self,
        index: usize,
        partial_json: &str,
    ) -> Vec<ParsedEvent> {
        let builder = self.calls.entry(index).or_default();
        builder.arguments.push_str(partial_json);
        self.progress()
    }

    pub(super) fn record_full_tool_call(
        &mut self,
        name: String,
        arguments: String,
        thought_signature: Option<String>,
    ) -> Vec<ParsedEvent> {
        let index = self.calls.len();
        let pending = self.pending_signature.take();
        let builder = self.calls.entry(index).or_default();
        builder.name = name;
        builder.arguments = arguments;
        builder.thought_signature = thought_signature.or(pending);
        self.progress()
    }

    pub(super) fn finish(self, request_id: u64) -> Vec<ToolCall> {
        self.calls
            .into_iter()
            .filter_map(|(index, builder)| {
                let name = builder.name.trim();
                if name.is_empty() {
                    return None;
                }
                let id = if builder.id.is_empty() {
                    format!("call_{request_id}_{index}")
                } else {
                    builder.id
                };
                let arguments = if builder.arguments.trim().is_empty() {
                    "{}".to_owned()
                } else {
                    builder.arguments
                };
                let mut call = ToolCall::new(id, name, arguments);
                call.thought_signature = builder.thought_signature;
                Some(call)
            })
            .collect()
    }
}

#[derive(Default)]
struct ToolCallBuilder {
    id: String,
    name: String,
    arguments: String,
    thought_signature: Option<String>,
    progressed: bool,
    progress_bytes: u64,
}

const PROGRESS_STEP: u64 = 1024;

/// Best-effort read of one string field from partially streamed tool arguments.
pub(super) fn progress_detail(name: &str, arguments: &str) -> String {
    let key = match name {
        "list_dir" | "read_file" | "write_file" | "edit_file" => "path",
        "run_command" => "command",
        _ => return String::new(),
    };
    let marker = format!("\"{key}\"");
    let Some(start) = arguments.find(&marker) else {
        return String::new();
    };
    let rest = arguments[start + marker.len()..].trim_start();
    let Some(rest) = rest.strip_prefix(':').map(str::trim_start) else {
        return String::new();
    };
    let Some(rest) = rest.strip_prefix('"') else {
        return String::new();
    };
    let mut value = String::new();
    let mut escaped = false;
    for character in rest.chars() {
        if escaped {
            value.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => break,
            _ => value.push(character),
        }
    }
    value
}

#[derive(Deserialize)]
struct OpenAiChunk {
    #[serde(default)]
    choices: Vec<OpenAiChoice>,
    error: Option<OpenAiError>,
    #[serde(default)]
    usage: Option<OpenAiUsage>,
}

#[derive(Deserialize)]
struct OpenAiUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

#[derive(Deserialize)]
struct OpenAiChoice {
    delta: OpenAiDelta,
    /// Present on the final chunk of a reply; a provider that closes the
    /// stream without `data: [DONE]` still ends cleanly when this arrives.
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct OpenAiDelta {
    content: Option<String>,
    reasoning_content: Option<String>,
    /// OpenRouter and several proxies name the field `reasoning`.
    reasoning: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<OpenAiToolCall>>,
}

#[derive(Deserialize)]
struct OpenAiToolCall {
    #[serde(default)]
    index: usize,
    id: Option<String>,
    function: Option<OpenAiFunctionDelta>,
}

#[derive(Deserialize)]
struct OpenAiFunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Deserialize)]
struct OpenAiError {
    message: String,
}

/// One line of a server-sent event stream.
enum SseLine<'a> {
    /// Blank, a comment, or a non-data field such as `event:`.
    Skip,
    /// The `data: [DONE]` sentinel.
    Done,
    Data(&'a str),
}

fn sse_data(line: &str) -> SseLine<'_> {
    match line.trim().strip_prefix("data:").map(str::trim) {
        None => SseLine::Skip,
        Some("[DONE]") => SseLine::Done,
        Some(data) => SseLine::Data(data),
    }
}

/// Whether a provider error says it rejected the OpenAI tool-call schema.
/// Custom endpoints often accept `tools` but not `tool_calls` in assistant
/// history, or reject the `tool_call_id` on a result. Strict servers answer
/// with a union of Pydantic errors naming those fields, so the request is
/// worth retrying once with the tool history stripped.
pub(super) fn tool_call_rejected(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    let names_tools = detail.contains("tool_calls")
        || detail.contains("tool_call_id")
        || detail.contains("tool_choice")
        || detail.contains("tools");
    let rejection = detail.contains("extra inputs are not permitted")
        || detail.contains("field required")
        || detail.contains("unrecognized request argument")
        || detail.contains("unexpected")
        || detail.contains("not supported")
        || detail.contains("unsupported");
    names_tools && rejection
}

/// The exact 400 this ladder exists for: a strict server rejecting `max`.
#[cfg(test)]
mod reasoning_tests {
    use super::reasoning_effort_rejected;

    #[test]
    fn a_rejected_effort_is_recognised_and_other_failures_are_not() {
        let strict = "provider API returned 400: BadRequestError: literal_error, \
                      loc: ('body', 'reasoning_effort'), msg: \"Input should be 'none', \
                      'low', 'medium', 'high' or 'max'\", input: 'max'";
        assert!(reasoning_effort_rejected(strict));
        assert!(!reasoning_effort_rejected(
            "provider API returned 400: invalid request: messages[1] is not valid"
        ));
        // A plain auth failure must not drop the hint.
        assert!(!reasoning_effort_rejected(
            "provider API returned 401: invalid api key"
        ));
    }
}

/// Whether a provider error says it rejected `reasoning_effort`.
///
/// The vocabulary differs by endpoint: strict servers answer 400 with a
/// Pydantic `literal_error` listing their allowed values (`xhigh` is not one
/// everywhere), while others call the argument unsupported. Naming the field
/// is enough: a request that fails for another reason does not mention it.
pub(super) fn reasoning_effort_rejected(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    detail.contains("reasoning_effort") || detail.contains("reasoning effort")
}

pub(super) fn parse_openai_line(
    line: &str,
    state: &mut OpenAiState,
) -> Result<(Vec<ParsedEvent>, bool)> {
    let data = match sse_data(line) {
        SseLine::Skip => return Ok((Vec::new(), false)),
        SseLine::Done => return Ok((state.flush_think().into_iter().collect(), true)),
        SseLine::Data(data) => data,
    };
    let chunk: OpenAiChunk = serde_json::from_str(data).context("invalid OpenAI stream chunk")?;
    if let Some(error) = chunk.error {
        bail!("provider stream error: {}", error.message);
    }
    let mut events = Vec::new();
    let mut done = false;
    if let Some(usage) = chunk.usage {
        if usage.prompt_tokens > 0 || usage.completion_tokens > 0 {
            events.push(ParsedEvent::Usage {
                prompt_tokens: usage.prompt_tokens,
                completion_tokens: usage.completion_tokens,
            });
        }
    }
    for choice in chunk.choices {
        if let Some(text) = choice.delta.content.filter(|text| !text.is_empty()) {
            events.extend(state.split_think(&text));
        }
        if let Some(text) = choice
            .delta
            .reasoning_content
            .or(choice.delta.reasoning)
            .filter(|text| !text.is_empty())
        {
            events.push(ParsedEvent::Reasoning(text));
        }
        if let Some(calls) = choice.delta.tool_calls {
            events.extend(state.record(calls));
        }
        if let Some(reason) = choice.finish_reason {
            done = true;
            if reason == "length" {
                state.truncated = true;
            }
        }
    }
    if done {
        events.extend(state.flush_think());
    }
    Ok((events, done))
}

#[derive(Deserialize)]
struct OllamaChunk {
    message: Option<OllamaMessage>,
    done: Option<bool>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct OllamaMessage {
    #[serde(default)]
    content: String,
    /// Reasoning from thinking models when the request set `think`.
    #[serde(default)]
    thinking: String,
}

pub(super) fn parse_ollama_line(line: &str) -> Result<(Vec<ParsedEvent>, bool)> {
    if line.trim().is_empty() {
        return Ok((Vec::new(), false));
    }
    let chunk: OllamaChunk = serde_json::from_str(line).context("invalid Ollama stream chunk")?;
    if let Some(error) = chunk.error {
        bail!("Ollama stream error: {error}");
    }
    if chunk.done.unwrap_or(false) {
        return Ok((Vec::new(), true));
    }
    let mut events = Vec::new();
    if let Some(message) = chunk.message {
        if !message.thinking.is_empty() {
            events.push(ParsedEvent::Reasoning(message.thinking));
        }
        if !message.content.is_empty() {
            events.push(ParsedEvent::Delta(message.content));
        }
    }
    Ok((events, false))
}

#[derive(Deserialize)]
struct AnthropicChunk {
    #[serde(rename = "type")]
    kind: String,
    index: Option<usize>,
    message: Option<AnthropicMessage>,
    content_block: Option<AnthropicContentBlock>,
    delta: Option<AnthropicDelta>,
    usage: Option<AnthropicUsage>,
    error: Option<AnthropicError>,
}

#[derive(Deserialize)]
struct AnthropicMessage {
    usage: Option<AnthropicUsage>,
}

#[derive(Deserialize)]
struct AnthropicUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    /// With prompt caching on, `input_tokens` counts only the uncached tail;
    /// these two carry the rest of the prompt.
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
}

impl AnthropicUsage {
    fn prompt_tokens(&self) -> u64 {
        [
            self.input_tokens,
            self.cache_read_input_tokens,
            self.cache_creation_input_tokens,
        ]
        .into_iter()
        .flatten()
        .sum()
    }
}

#[derive(Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type")]
    kind: String,
    id: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize)]
struct AnthropicDelta {
    #[serde(rename = "type")]
    kind: Option<String>,
    text: Option<String>,
    thinking: Option<String>,
    partial_json: Option<String>,
}

#[derive(Deserialize)]
struct AnthropicError {
    message: String,
}

pub(super) fn parse_anthropic_line(
    line: &str,
    state: &mut OpenAiState,
) -> Result<(Vec<ParsedEvent>, bool)> {
    let data = match sse_data(line) {
        SseLine::Skip => return Ok((Vec::new(), false)),
        SseLine::Done => return Ok((Vec::new(), true)),
        SseLine::Data(data) => data,
    };
    let chunk: AnthropicChunk =
        serde_json::from_str(data).context("invalid Anthropic stream chunk")?;
    if let Some(err) = chunk.error {
        bail!("Anthropic stream error: {}", err.message);
    }
    let mut events = Vec::new();

    if let Some(usage) = chunk.message.and_then(|m| m.usage) {
        let in_tokens = usage.prompt_tokens();
        if in_tokens > 0 {
            events.push(ParsedEvent::Usage {
                prompt_tokens: in_tokens,
                completion_tokens: 0,
            });
        }
    }
    if let Some(usage) = chunk.usage {
        if let Some(out_tokens) = usage.output_tokens.filter(|t| *t > 0) {
            events.push(ParsedEvent::Usage {
                prompt_tokens: 0,
                completion_tokens: out_tokens,
            });
        }
    }

    match chunk.kind.as_str() {
        "content_block_start" => {
            if let Some(block) = chunk.content_block {
                if block.kind == "tool_use" {
                    let index = chunk.index.unwrap_or(0);
                    let id = block.id.unwrap_or_default();
                    let name = block.name.unwrap_or_default();
                    events.extend(state.record_tool_start(index, id, name));
                }
            }
        }
        "content_block_delta" => {
            if let Some(delta) = chunk.delta {
                match delta.kind.as_deref() {
                    Some("text_delta") => {
                        if let Some(text) = delta.text.filter(|t| !t.is_empty()) {
                            events.push(ParsedEvent::Delta(text));
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(thinking) = delta.thinking.filter(|t| !t.is_empty()) {
                            events.push(ParsedEvent::Reasoning(thinking));
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(partial) = delta.partial_json {
                            let index = chunk.index.unwrap_or(0);
                            events.extend(state.record_tool_delta(index, &partial));
                        }
                    }
                    _ => {
                        if let Some(text) = delta.text.filter(|t| !t.is_empty()) {
                            events.push(ParsedEvent::Delta(text));
                        } else if let Some(thinking) = delta.thinking.filter(|t| !t.is_empty()) {
                            events.push(ParsedEvent::Reasoning(thinking));
                        }
                    }
                }
            }
        }
        "message_stop" => {
            return Ok((events, true));
        }
        _ => {}
    }

    Ok((events, false))
}

#[derive(Deserialize)]
struct GeminiChunk {
    candidates: Option<Vec<GeminiCandidate>>,
    #[serde(rename = "usageMetadata")]
    usage_metadata: Option<GeminiUsage>,
    error: Option<GeminiError>,
}

#[derive(Deserialize)]
struct GeminiCandidate {
    content: Option<GeminiContent>,
    #[serde(rename = "finishReason")]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct GeminiContent {
    parts: Option<Vec<GeminiPart>>,
}

#[derive(Deserialize)]
struct GeminiPart {
    text: Option<String>,
    thought: Option<bool>,
    #[serde(rename = "functionCall")]
    function_call: Option<GeminiFunctionCall>,
    /// Encrypted reasoning state that Gemini 3+ requires replayed with the
    /// function call in the next request. Some responses use snake_case.
    #[serde(rename = "thoughtSignature", alias = "thought_signature")]
    thought_signature: Option<String>,
}

#[derive(Deserialize)]
struct GeminiFunctionCall {
    name: String,
    args: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct GeminiUsage {
    #[serde(rename = "promptTokenCount")]
    prompt_token_count: Option<u64>,
    #[serde(rename = "candidatesTokenCount")]
    candidates_token_count: Option<u64>,
}

#[derive(Deserialize)]
struct GeminiError {
    message: String,
}

pub(super) fn parse_gemini_line(
    line: &str,
    state: &mut OpenAiState,
) -> Result<(Vec<ParsedEvent>, bool)> {
    let data = match sse_data(line) {
        SseLine::Skip => return Ok((Vec::new(), false)),
        SseLine::Done => return Ok((Vec::new(), true)),
        SseLine::Data(data) => data,
    };
    let chunk: GeminiChunk = serde_json::from_str(data).context("invalid Gemini stream chunk")?;
    if let Some(err) = chunk.error {
        bail!("Gemini stream error: {}", err.message);
    }
    let mut events = Vec::new();
    let mut done = false;

    if let Some(usage) = chunk.usage_metadata {
        let prompt_tokens = usage.prompt_token_count.unwrap_or(0);
        let completion_tokens = usage.candidates_token_count.unwrap_or(0);
        if prompt_tokens > 0 || completion_tokens > 0 {
            events.push(ParsedEvent::Usage {
                prompt_tokens,
                completion_tokens,
            });
        }
    }

    if let Some(candidates) = chunk.candidates {
        for candidate in candidates {
            if let Some(content) = candidate.content {
                if let Some(parts) = content.parts {
                    for part in parts {
                        let signature = part.thought_signature.filter(|s| !s.is_empty());
                        if part.thought == Some(true) {
                            if let Some(text) = part.text.filter(|t| !t.is_empty()) {
                                events.push(ParsedEvent::Reasoning(text));
                            }
                        } else if let Some(text) = part.text.filter(|t| !t.is_empty()) {
                            events.push(ParsedEvent::Delta(text));
                        }
                        if let Some(call) = part.function_call {
                            let args_str = match call.args {
                                Some(serde_json::Value::String(s)) => s,
                                Some(v) => {
                                    serde_json::to_string(&v).unwrap_or_else(|_| "{}".to_owned())
                                }
                                None => "{}".to_owned(),
                            };
                            events.extend(
                                state.record_full_tool_call(call.name, args_str, signature),
                            );
                        } else if signature.is_some() && state.calls.is_empty() {
                            // Gemini 2.5 puts the signature on the first part
                            // of the reply, which can arrive before the call.
                            state.pending_signature = signature;
                        }
                    }
                }
            }
            if candidate.finish_reason.is_some() {
                done = true;
            }
        }
    }

    Ok((events, done))
}

#[derive(Deserialize)]
struct InteractionEvent {
    event_type: Option<String>,
    delta: Option<InteractionDelta>,
    interaction: Option<InteractionSummary>,
    error: Option<GeminiError>,
}

#[derive(Deserialize)]
struct InteractionDelta {
    #[serde(rename = "type")]
    kind: Option<String>,
    text: Option<String>,
    /// A thinking summary arrives wrapped in a content object.
    content: Option<InteractionText>,
}

#[derive(Deserialize)]
struct InteractionText {
    text: Option<String>,
}

#[derive(Deserialize)]
struct InteractionSummary {
    status: Option<String>,
    usage: Option<InteractionUsage>,
}

#[derive(Deserialize)]
struct InteractionUsage {
    total_input_tokens: Option<u64>,
    total_output_tokens: Option<u64>,
}

/// One line of an Interactions API stream (`POST <base>/interactions`), which
/// reports typed steps instead of role-based chunks: answer text arrives as
/// `step.delta` with `delta.type == "text"`, thinking as `thought_summary`,
/// and the token counts with the closing `interaction.completed`.
pub(super) fn parse_interaction_line(
    line: &str,
    state: &mut OpenAiState,
) -> Result<(Vec<ParsedEvent>, bool)> {
    let data = match sse_data(line) {
        SseLine::Skip => return Ok((Vec::new(), false)),
        SseLine::Done => return Ok((Vec::new(), true)),
        SseLine::Data(data) => data,
    };
    let event: InteractionEvent =
        serde_json::from_str(data).context("invalid Interactions stream event")?;
    if let Some(error) = event.error {
        bail!("Interactions stream error: {}", error.message);
    }
    let mut events = Vec::new();
    let mut done = false;
    match event.event_type.as_deref() {
        Some("step.delta") => {
            if let Some(delta) = event.delta {
                let parsed = match delta.kind.as_deref() {
                    Some("text") => delta
                        .text
                        .filter(|text| !text.is_empty())
                        .map(ParsedEvent::Delta),
                    Some("thought_summary") => delta
                        .content
                        .and_then(|content| content.text)
                        .filter(|text| !text.is_empty())
                        .map(ParsedEvent::Reasoning),
                    // Signatures, images and audio carry nothing the
                    // transcript shows.
                    _ => None,
                };
                events.extend(parsed);
            }
        }
        Some("interaction.completed") => {
            done = true;
            if let Some(interaction) = event.interaction {
                if let Some(usage) = interaction.usage {
                    let prompt_tokens = usage.total_input_tokens.unwrap_or(0);
                    let completion_tokens = usage.total_output_tokens.unwrap_or(0);
                    if prompt_tokens > 0 || completion_tokens > 0 {
                        events.push(ParsedEvent::Usage {
                            prompt_tokens,
                            completion_tokens,
                        });
                    }
                }
                match interaction.status.as_deref() {
                    // The agent stopped at its output cap: the reply is cut
                    // short, so the turn continues instead of passing as a
                    // finished one.
                    Some("incomplete") => state.truncated = true,
                    Some(status @ ("failed" | "cancelled")) => {
                        bail!("the interaction ended with status {status}");
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    Ok((events, done))
}

#[cfg(test)]
mod tests {
    use super::{
        OpenAiState, ParsedEvent, parse_anthropic_line, parse_gemini_line, parse_interaction_line,
        parse_ollama_line, parse_openai_line, progress_detail, tool_call_rejected,
        transport_failure,
    };
    use crate::backend::retry::response_error_detail;

    #[test]
    fn recognizes_a_provider_rejecting_tool_call_history() {
        let detail = "provider stream error: [{'type': 'extra_forbidden', \
            'loc': ('body', 'messages', 2, 'typed-dict', 'tool_calls'), \
            'msg': 'Extra inputs are not permitted'}, \
            {'type': 'missing', 'loc': ('body', 'messages', 2, 'tool_call_id'), \
            'msg': 'Field required'}]";
        assert!(tool_call_rejected(detail));
        assert!(tool_call_rejected(
            "unrecognized request argument supplied: tools"
        ));
        assert!(!tool_call_rejected(
            "provider stream error: invalid API key"
        ));
        assert!(!tool_call_rejected(
            "provider stream error: the model timed out"
        ));
    }

    #[test]
    fn parses_openai_deltas_and_done() {
        let mut state = OpenAiState::default();
        assert_eq!(
            parse_openai_line(": keep-alive", &mut state).unwrap(),
            (Vec::new(), false)
        );
        assert_eq!(
            parse_openai_line("event: message", &mut state).unwrap(),
            (Vec::new(), false)
        );
        let (events, done) = parse_openai_line(
            r#"data: {"choices":[{"delta":{"content":"Hello"}}]}"#,
            &mut state,
        )
        .unwrap();
        assert!(!done);
        assert_eq!(events.len(), 1);
        match &events[0] {
            ParsedEvent::Delta(text) => assert_eq!(text, "Hello"),
            other => panic!("expected delta, got {other:?}"),
        }
        assert_eq!(
            parse_openai_line("data: [DONE]", &mut state).unwrap(),
            (Vec::new(), true)
        );
    }

    #[test]
    fn accumulates_streamed_tool_calls() {
        let mut state = OpenAiState::default();
        parse_openai_line(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_a","function":{"name":"write_file","arguments":"{\"path\":"}}]}}]}"#,
            &mut state,
        )
        .unwrap();
        parse_openai_line(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"test.html\"}"}}]}}]}"#,
            &mut state,
        )
        .unwrap();
        parse_openai_line(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":1,"id":"call_b","function":{"name":"read_file","arguments":"{\"path\":\"src/main.rs\"}"}}]}}]}"#,
            &mut state,
        )
        .unwrap();

        let calls = state.finish(7);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "call_a");
        assert_eq!(calls[0].function.name, "write_file");
        assert_eq!(calls[0].function.arguments, r#"{"path":"test.html"}"#);
        assert_eq!(calls[1].id, "call_b");
        assert_eq!(calls[1].function.name, "read_file");
    }

    #[test]
    fn length_finish_reason_marks_the_reply_truncated() {
        let mut state = OpenAiState::default();
        let (events, done) = parse_openai_line(
            r#"data: {"choices":[{"delta":{"content":"tail"},"finish_reason":"length"}]}"#,
            &mut state,
        )
        .unwrap();
        assert!(done);
        assert!(state.truncated);
        assert_eq!(events, vec![ParsedEvent::Delta("tail".to_owned())]);
        let mut state = OpenAiState::default();
        parse_openai_line(
            r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
            &mut state,
        )
        .unwrap();
        assert!(!state.truncated);
    }

    #[test]
    fn parses_ollama_deltas_and_done() {
        assert_eq!(
            parse_ollama_line(r#"{"message":{"content":"Hi"},"done":false}"#).unwrap(),
            (vec![ParsedEvent::Delta("Hi".to_owned())], false)
        );
        assert_eq!(
            parse_ollama_line(r#"{"done":true}"#).unwrap(),
            (Vec::new(), true)
        );
    }

    #[test]
    fn ollama_thinking_is_reasoning() {
        assert_eq!(
            parse_ollama_line(
                r#"{"message":{"role":"assistant","content":"","thinking":"hmm"},"done":false}"#
            )
            .unwrap(),
            (vec![ParsedEvent::Reasoning("hmm".to_owned())], false)
        );
    }

    #[test]
    fn stream_errors_are_not_silently_ignored() {
        let mut state = OpenAiState::default();
        assert!(parse_openai_line(r#"data: {"error":{"message":"bad key"}}"#, &mut state).is_err());
        assert!(parse_ollama_line(r#"{"error":"model missing"}"#).is_err());
        assert_eq!(
            response_error_detail(r#"{"error":{"message":"nope"}}"#),
            "nope"
        );
    }

    #[test]
    fn usage_arrives_from_the_final_chunk() {
        let mut state = OpenAiState::default();
        let (events, done) = parse_openai_line(
            r#"data: {"choices":[],"usage":{"prompt_tokens":1234,"completion_tokens":57}}"#,
            &mut state,
        )
        .unwrap();
        assert!(!done);
        assert_eq!(
            events,
            vec![ParsedEvent::Usage {
                prompt_tokens: 1234,
                completion_tokens: 57
            }]
        );
        // Zero usage (intermediate chunks) stays silent.
        let (events, _) = parse_openai_line(
            r#"data: {"choices":[],"usage":{"prompt_tokens":0,"completion_tokens":0}}"#,
            &mut state,
        )
        .unwrap();
        assert!(events.is_empty());
    }

    #[test]
    fn reasoning_stays_apart_from_content() {
        let mut state = OpenAiState::default();
        let (events, _) = parse_openai_line(
            r#"data: {"choices":[{"delta":{"reasoning_content":"Let me think...","content":"So the"}}],"usage":{"prompt_tokens":3,"completion_tokens":9}}"#,
            &mut state,
        )
        .unwrap();
        assert_eq!(
            events,
            vec![
                ParsedEvent::Usage {
                    prompt_tokens: 3,
                    completion_tokens: 9
                },
                ParsedEvent::Delta("So the".to_owned()),
                ParsedEvent::Reasoning("Let me think...".to_owned())
            ]
        );
    }

    #[test]
    fn reasoning_field_alias_is_reasoning() {
        let mut state = OpenAiState::default();
        let (events, _) = parse_openai_line(
            r#"data: {"choices":[{"delta":{"reasoning":"hmm"}}]}"#,
            &mut state,
        )
        .unwrap();
        assert_eq!(events, vec![ParsedEvent::Reasoning("hmm".to_owned())]);
    }

    #[test]
    fn inline_think_tags_split_across_chunks() {
        let mut state = OpenAiState::default();
        let mut events = Vec::new();
        for chunk in ["<thi", "nk>plan</th", "ink>answer"] {
            events.extend(state.split_think(chunk));
        }
        assert_eq!(
            events,
            vec![
                ParsedEvent::Reasoning("plan".to_owned()),
                ParsedEvent::Delta("answer".to_owned())
            ]
        );
    }

    #[test]
    fn tool_progress_tracks_arguments_as_they_stream() {
        let mut state = OpenAiState::default();
        let (events, _) = parse_openai_line(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_a","function":{"name":"write_file","arguments":"{\"path\":\"test.html\",\"content\":\"<h1>hi</h1>\""}}]}}]}"#,
            &mut state,
        )
        .unwrap();
        let mut progress = events
            .into_iter()
            .filter_map(|event| match event {
                ParsedEvent::ToolProgress {
                    name,
                    detail,
                    bytes,
                } => Some((name, detail, bytes)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(progress.len(), 1);
        let (name, detail, bytes) = progress.remove(0);
        assert_eq!(name, "write_file");
        assert_eq!(detail, "test.html");
        assert!(bytes > 0);

        // Small deltas do not re-emit; a big one does.
        for _ in 0..3 {
            let (events, _) = parse_openai_line(
                r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"a"}}]}}]}"#,
                &mut state,
            )
            .unwrap();
            assert!(
                events
                    .iter()
                    .all(|event| !matches!(event, ParsedEvent::ToolProgress { .. }))
            );
        }
        let big = format!(r#"{{"path":"test.html","content":"{}"}}"#, "x".repeat(2048));
        let chunk = serde_json::json!({
            "choices": [{
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "function": { "arguments": big }
                    }]
                }
            }]
        });
        let (events, _) = parse_openai_line(&format!("data: {chunk}"), &mut state).unwrap();
        assert!(
            events.iter().any(
                |event| matches!(event, ParsedEvent::ToolProgress { bytes, .. } if *bytes > 0)
            )
        );

        let calls = state.finish(7);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function.name, "write_file");
        assert!(
            calls[0]
                .function
                .arguments
                .contains("x".repeat(2048).as_str())
        );
    }

    #[test]
    fn progress_detail_reads_partial_json() {
        assert_eq!(
            progress_detail(
                "write_file",
                r##"{"path":"src/app.rs","content":"# [incomplete"##
            ),
            "src/app.rs"
        );
        assert_eq!(
            progress_detail("run_command", r#"{"command":"echo \"hi\" and more"}"#),
            "echo \"hi\" and more"
        );
        assert_eq!(
            progress_detail("write_file", r#"{"cont[incomplete without key"#),
            ""
        );
        assert_eq!(progress_detail("list_dir", "{}"), "");
    }

    #[test]
    fn parses_anthropic_stream_events() {
        let mut state = OpenAiState::default();
        // ping / message_start
        assert_eq!(
            parse_anthropic_line("event: message_start", &mut state).unwrap(),
            (Vec::new(), false)
        );
        let (events, done) = parse_anthropic_line(
            r#"data: {"type":"message_start","message":{"usage":{"input_tokens":15}}}"#,
            &mut state,
        )
        .unwrap();
        assert!(!done);
        assert_eq!(
            events,
            vec![ParsedEvent::Usage {
                prompt_tokens: 15,
                completion_tokens: 0
            }]
        );

        // text delta
        let (events, _) = parse_anthropic_line(
            r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello world"}}"#,
            &mut state,
        )
        .unwrap();
        assert_eq!(events, vec![ParsedEvent::Delta("Hello world".to_owned())]);

        // thinking delta
        let (events, _) = parse_anthropic_line(
            r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Hmm..."}}"#,
            &mut state,
        )
        .unwrap();
        assert_eq!(events, vec![ParsedEvent::Reasoning("Hmm...".to_owned())]);

        // tool use start & input delta
        parse_anthropic_line(
            r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_01","name":"read_file"}}"#,
            &mut state,
        )
        .unwrap();
        parse_anthropic_line(
            r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"Cargo.toml\"}"}}"#,
            &mut state,
        )
        .unwrap();

        // message_stop
        let (_, done) =
            parse_anthropic_line(r#"data: {"type":"message_stop"}"#, &mut state).unwrap();
        assert!(done);

        let calls = state.finish(1);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "toolu_01");
        assert_eq!(calls[0].function.name, "read_file");
        assert_eq!(calls[0].function.arguments, "{\"path\":\"Cargo.toml\"}");
    }

    #[test]
    fn parses_gemini_stream_events() {
        let mut state = OpenAiState::default();
        let (events, done) = parse_gemini_line(
            r#"data: {"candidates":[{"content":{"parts":[{"text":"Gemini reply"}],"role":"model"}}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":6}}"#,
            &mut state,
        )
        .unwrap();
        assert!(!done);
        assert_eq!(
            events,
            vec![
                ParsedEvent::Usage {
                    prompt_tokens: 12,
                    completion_tokens: 6
                },
                ParsedEvent::Delta("Gemini reply".to_owned())
            ]
        );

        // thinking / thought
        let (events, _) = parse_gemini_line(
            r#"data: {"candidates":[{"content":{"parts":[{"thought":true,"text":"Thinking..."}],"role":"model"}}]}"#,
            &mut state,
        )
        .unwrap();
        assert_eq!(
            events,
            vec![ParsedEvent::Reasoning("Thinking...".to_owned())]
        );

        // functionCall, with the signature Gemini 3 requires back on replay
        parse_gemini_line(
            r#"data: {"candidates":[{"content":{"parts":[{"functionCall":{"name":"list_dir","args":{"path":"."}},"thoughtSignature":"sig-abc"}],"role":"model"},"finishReason":"STOP"}]}"#,
            &mut state,
        )
        .unwrap();

        let calls = state.finish(2);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function.name, "list_dir");
        assert!(calls[0].function.arguments.contains(r#""path":".""#));
        assert_eq!(calls[0].thought_signature.as_deref(), Some("sig-abc"));
    }

    /// Gemini 2.5 puts the signature on the first part of the reply, which can
    /// arrive before the function call it belongs to.
    #[test]
    fn a_gemini_signature_on_an_earlier_part_sticks_to_the_call() {
        let mut state = OpenAiState::default();
        parse_gemini_line(
            r#"data: {"candidates":[{"content":{"parts":[{"thought":true,"text":"Thinking...","thoughtSignature":"sig-before"}],"role":"model"}}]}"#,
            &mut state,
        )
        .unwrap();
        parse_gemini_line(
            r#"data: {"candidates":[{"content":{"parts":[{"functionCall":{"name":"read_file","args":{"path":"a.txt"}}}],"role":"model"},"finishReason":"STOP"}]}"#,
            &mut state,
        )
        .unwrap();

        let calls = state.finish(3);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].thought_signature.as_deref(), Some("sig-before"));
    }
    /// The truncated-body error the user kept hitting must be a resumable
    /// stall, not a hard failure: a proxy or provider that closes mid-body
    /// cut the reply short, and the resume ladder finishes it.
    #[test]
    fn a_cut_short_body_is_a_stall_and_a_rejection_is_not() {
        let cut = anyhow::anyhow!(
            "error decoding response body: error reading a body from connection:              unexpected EOF during chunk size line"
        );
        assert!(transport_failure(&cut), "{cut:#}");
        let reset = anyhow::anyhow!("connection reset by peer");
        assert!(transport_failure(&reset));
        let io = anyhow::Error::new(std::io::Error::other("unexpected end of file"));
        assert!(transport_failure(&io));

        // A provider refusing the request is a real error, reported as one.
        let rejected = anyhow::anyhow!("provider API returned 401: invalid api key");
        assert!(!transport_failure(&rejected), "{rejected:#}");
        let bad_json = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        ));
        assert!(!transport_failure(&bad_json));
    }

    /// The Interactions API streams typed steps: answer text, thinking
    /// summaries, and the token counts on the closing event.
    #[test]
    fn an_interactions_stream_reports_steps_usage_and_completion() {
        let mut state = OpenAiState::default();
        let mut events = Vec::new();
        let mut done = false;
        for line in [
            r#"event: interaction.created"#,
            r#"data: {"interaction":{"id":"v1_1","status":"in_progress","model":"antigravity-preview-09-2026"},"event_type":"interaction.created"}"#,
            r#"data: {"index":0,"step":{"type":"thought"},"event_type":"step.start"}"#,
            r#"data: {"index":0,"delta":{"type":"thought_summary","content":{"type":"text","text":"Planning"}},"event_type":"step.delta"}"#,
            r#"data: {"index":1,"delta":{"type":"text","text":"Hi"},"event_type":"step.delta"}"#,
            r#"data: {"index":1,"delta":{"type":"thought_signature","signature":"sig"},"event_type":"step.delta"}"#,
            r#"data: {"interaction":{"id":"v1_1","status":"completed","usage":{"total_input_tokens":7,"total_output_tokens":2}},"event_type":"interaction.completed"}"#,
        ] {
            let (parsed, finished) = parse_interaction_line(line, &mut state).unwrap();
            events.extend(parsed);
            done |= finished;
        }
        assert!(done);
        assert_eq!(
            events,
            vec![
                ParsedEvent::Reasoning("Planning".to_owned()),
                ParsedEvent::Delta("Hi".to_owned()),
                ParsedEvent::Usage {
                    prompt_tokens: 7,
                    completion_tokens: 2
                },
            ]
        );
        assert!(!state.truncated);

        // The `[DONE]` sentinel ends the stream as well.
        let (_, finished) = parse_interaction_line("data: [DONE]", &mut state).unwrap();
        assert!(finished);
    }

    /// An agent that ran out of output tokens reports `incomplete`, so the
    /// turn continues the reply instead of passing it off as finished.
    #[test]
    fn an_incomplete_interaction_marks_the_reply_truncated() {
        let mut state = OpenAiState::default();
        let (_, done) = parse_interaction_line(
            r#"data: {"interaction":{"status":"incomplete"},"event_type":"interaction.completed"}"#,
            &mut state,
        )
        .unwrap();
        assert!(done);
        assert!(state.truncated);
    }

    /// The provider sends a failure as its own SSE event; the turn reports it
    /// instead of looking like an empty reply.
    #[test]
    fn an_interactions_error_event_is_an_error() {
        let mut state = OpenAiState::default();
        let error = parse_interaction_line(
            r#"data: {"error":{"message":"Deadline expired","code":"gateway_timeout"},"event_type":"error"}"#,
            &mut state,
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("Deadline expired"),
            "{error:#}"
        );
    }
}
