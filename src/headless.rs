//! Output for `yopes run`: the reply on stdout, or one JSON object.
//!
//! The interface never draws in a headless run, so this is the whole visible
//! surface: the last thing the agent said, and nothing else. No ANSI at all,
//! so a pipe, a log file and `NO_COLOR` all get the same clean text.

use std::io::{self, Write};

use anyhow::{Context, Result};
use serde_json::json;

use crate::session::{Message, Role};

/// What a finished headless run reports.
pub(crate) struct Report<'a> {
    pub messages: &'a [Message],
    pub model: &'a str,
    pub provider: &'a str,
    pub session: Option<&'a str>,
    pub error: Option<&'a str>,
}

impl Report<'_> {
    /// The run's answer: the newest assistant message that said something.
    fn reply(&self) -> Option<&Message> {
        self.messages
            .iter()
            .rev()
            .find(|message| message.role == Role::Assistant && !message.content.trim().is_empty())
    }
}

/// Write the run's output: the reply text, or one JSON object with `--json`.
pub(crate) fn emit(report: &Report<'_>, as_json: bool) -> Result<()> {
    let text = if as_json {
        let Some(object) = to_json(report) else {
            return Err(anyhow::anyhow!("serializing the run report"));
        };
        format!("{object}\n")
    } else {
        to_text(report).unwrap_or_default()
    };
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .context("writing the run output")
}

fn to_text(report: &Report<'_>) -> Option<String> {
    let reply = report.reply()?;
    let body = reply.content.trim_end();
    (!body.is_empty()).then(|| format!("{body}\n"))
}

fn to_json(report: &Report<'_>) -> Option<serde_json::Value> {
    let reply = report.reply();
    let usage = reply.and_then(|message| message.usage).map(|usage| {
        json!({
            "prompt_tokens": usage.prompt_tokens,
            "completion_tokens": usage.completion_tokens,
            "elapsed_ms": usage.elapsed_ms,
            "ttft_ms": usage.ttft_ms,
        })
    });
    Some(json!({
        "ok": report.error.is_none(),
        "reply": reply.map_or("", |message| message.content.trim_end()),
        "error": report.error,
        "model": report.model,
        "provider": report.provider,
        "session": report.session,
        "usage": usage,
    }))
}

#[cfg(test)]
mod tests {
    use super::{Report, to_json, to_text};
    use crate::session::{Message, Role, Usage};

    fn report(messages: &[Message]) -> Report<'_> {
        Report {
            messages,
            model: "gpt-5",
            provider: "openai",
            session: Some("/tmp/s.json"),
            error: None,
        }
    }

    #[test]
    fn text_is_the_newest_reply_with_one_final_newline() {
        let messages = [
            Message::new(Role::User, "fix it"),
            Message::new(Role::Assistant, "old reply"),
            Message::new(Role::Assistant, "  fixed. \n\n"),
        ];
        assert_eq!(to_text(&report(&messages)).as_deref(), Some("  fixed.\n"));
    }

    #[test]
    fn tool_rounds_without_text_do_not_count_as_a_reply() {
        let mut calling = Message::new(Role::Assistant, "");
        calling.tool_calls = Some(vec![crate::session::ToolCall::new("1", "read_file", "{}")]);
        let messages = [
            Message::new(Role::Assistant, "the answer"),
            calling,
            Message::new(Role::Tool, "file body"),
        ];
        assert_eq!(to_text(&report(&messages)).as_deref(), Some("the answer\n"));
    }

    #[test]
    fn a_silent_run_prints_nothing() {
        let messages = [Message::new(Role::User, "do it")];
        assert_eq!(to_text(&report(&messages)), None);
    }

    #[test]
    fn json_carries_the_reply_usage_and_failure() {
        let mut reply = Message::new(Role::Assistant, "done\n");
        reply.usage = Some(Usage {
            prompt_tokens: 10,
            completion_tokens: 4,
            elapsed_ms: 250,
            ttft_ms: 40,
        });
        let messages = [Message::new(Role::User, "do it"), reply];
        let value = to_json(&report(&messages)).unwrap();
        assert_eq!(value["ok"], serde_json::json!(true));
        assert_eq!(value["reply"], serde_json::json!("done"));
        assert_eq!(value["model"], serde_json::json!("gpt-5"));
        assert_eq!(value["provider"], serde_json::json!("openai"));
        assert_eq!(value["session"], serde_json::json!("/tmp/s.json"));
        assert_eq!(value["usage"]["completion_tokens"], serde_json::json!(4));

        let failed = Report {
            error: Some("401 unauthorized"),
            ..report(&messages)
        };
        let value = to_json(&failed).unwrap();
        assert_eq!(value["ok"], serde_json::json!(false));
        assert_eq!(value["error"], serde_json::json!("401 unauthorized"));
    }
}
