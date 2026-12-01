//! OpenAI Responses requests and typed SSE events. Tool calls are published
//! only after response.completed, never from an incomplete argument delta.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;

impl Backend {
    pub(super) async fn stream_responses(
        &self,
        request_id: u64,
        messages: &[Message],
        prompt: Prompt,
        mode_note: Option<String>,
        workspace: &Path,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        let history = request_messages(
            messages,
            prompt,
            ImageStyle::Parts,
            self.custom_prompt.as_deref(),
            mode_note.as_deref(),
            workspace,
        )?;
        let mut body = json!({
            "model": self.model,
            "input": responses_input(history, messages),
            "stream": true,
            "store": false,
        });
        if prompt.tools() {
            body["tools"] = responses_tools(tools::definitions());
            body["include"] = json!(["reasoning.encrypted_content"]);
        }
        if let Some(effort) = self.effort_to_send() {
            body["reasoning"] = json!({"effort": effort});
        }
        let url = generation_url(&self.base_url, "/responses");
        let response = send_with_retry("Responses API", request_id, events, || {
            self.authorize(self.client.post(&url).json(&body))
        })
        .await?;
        let mut state = ResponsesState::default();
        consume_lines(response, |line| state.line(line, request_id, events)).await?;
        let calls = state.finish()?;
        if !calls.is_empty() {
            events.send(StreamEvent::ToolCalls { request_id, calls })?;
        }
        Ok(())
    }
}

fn responses_tools(definitions: Value) -> Value {
    Value::Array(
        definitions
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|tool| {
                let mut function = tool.get("function")?.clone();
                function["type"] = json!("function");
                // Chat tool schemas were not authored for strict mode's required-field
                // restrictions. Responses defaults must not silently change them.
                function["strict"] = json!(false);
                Some(function)
            })
            .collect(),
    )
}

fn responses_input(history: Vec<Value>, messages: &[Message]) -> Vec<Value> {
    let contexts = messages
        .iter()
        .filter_map(|message| message.tool_calls.as_ref())
        .flatten()
        .filter(|call| !call.responses_context.is_empty())
        .map(|call| (call.id.as_str(), &call.responses_context))
        .collect::<std::collections::HashMap<_, _>>();
    let mut input = Vec::new();
    for message in history {
        let role = message["role"].as_str().unwrap_or("user");
        if role == "assistant" {
            let saved = message["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|call| call["id"].as_str().and_then(|id| contexts.get(id)))
                .next();
            if let Some(items) = saved {
                input.extend(items.iter().cloned());
                continue;
            }
        }
        if role == "tool" {
            input.push(
                json!({"type":"function_call_output", "call_id":message["tool_call_id"],
                "output":message["content"]}),
            );
            continue;
        }
        let mut content = Vec::new();
        let text_type = if role == "assistant" {
            "output_text"
        } else {
            "input_text"
        };
        match &message["content"] {
            Value::String(text) if !text.is_empty() => {
                content.push(json!({"type":text_type,"text":text}))
            }
            Value::Array(parts) => {
                for part in parts {
                    match part["type"].as_str() {
                        Some("text") => content.push(json!({"type":text_type,"text":part["text"]})),
                        Some("image_url") => content.push(
                            json!({"type":"input_image", "image_url":part["image_url"]["url"]}),
                        ),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if !content.is_empty() {
            input.push(json!({"role":role,"content":content}));
        }
        if let Some(calls) = message["tool_calls"].as_array() {
            for call in calls {
                input.push(json!({"type":"function_call", "call_id":call["id"],
                    "name":call["function"]["name"], "arguments":call["function"]["arguments"]}));
            }
        }
    }
    input
}

#[derive(Default)]
struct Call {
    item_id: String,
    call_id: String,
    name: String,
    arguments: String,
    progress_bytes: usize,
    progress_detail: String,
}

#[derive(Default)]
struct ResponsesState {
    calls: BTreeMap<u64, Call>,
    output_items: BTreeMap<u64, Value>,
    // Separate output/content indices keep parallel text and reasoning parts
    // from overwriting one another; snapshots only emit any unseen suffix.
    text: BTreeMap<(u64, u64, bool), String>,
    pending_data: String,
    completed: bool,
}

impl ResponsesState {
    fn line(
        &mut self,
        line: &str,
        id: u64,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<bool> {
        if line.is_empty() && !self.pending_data.is_empty() {
            bail!("incomplete JSON in a Responses SSE event");
        }
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(true);
        };
        let data = data.trim_start();
        if data == "[DONE]" {
            return Err(
                Stalled("Responses stream ended without response.completed".to_owned()).into(),
            );
        }
        if !self.pending_data.is_empty() {
            self.pending_data.push('\n');
        }
        self.pending_data.push_str(data);
        let value: Value = match serde_json::from_str(&self.pending_data) {
            Ok(value) => value,
            Err(error) if error.is_eof() => return Ok(true),
            Err(error) => return Err(error.into()),
        };
        self.pending_data.clear();
        self.event(value, id, events)
    }

    fn text(
        &mut self,
        output: u64,
        part: u64,
        reasoning: bool,
        text: &str,
        snapshot: bool,
        id: u64,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        let previous = self.text.entry((output, part, reasoning)).or_default();
        let delta = if snapshot {
            text.strip_prefix(previous.as_str())
                .context("Responses text snapshot disagrees with streamed text")?
        } else {
            text
        };
        if !delta.is_empty() {
            events.send(if reasoning {
                StreamEvent::Reasoning {
                    request_id: id,
                    text: delta.to_owned(),
                }
            } else {
                StreamEvent::Delta {
                    request_id: id,
                    text: delta.to_owned(),
                }
            })?;
            previous.push_str(delta);
        }
        Ok(())
    }

    fn item(
        &mut self,
        output: u64,
        item: &Value,
        snapshot: bool,
        id: u64,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<()> {
        if snapshot {
            self.output_items.insert(output, item.clone());
        }
        match item["type"].as_str() {
            Some("function_call") => {
                let call = self.calls.entry(output).or_default();
                for (target, key) in [
                    (&mut call.item_id, "id"),
                    (&mut call.call_id, "call_id"),
                    (&mut call.name, "name"),
                ] {
                    if let Some(value) = item[key].as_str().filter(|s| !s.is_empty()) {
                        *target = value.to_owned();
                    }
                }
                if let Some(arguments) = item["arguments"]
                    .as_str()
                    .filter(|s| snapshot || !s.is_empty())
                {
                    call.arguments = arguments.to_owned();
                }
            }
            Some("message") if snapshot => {
                for (part, content) in item["content"].as_array().into_iter().flatten().enumerate()
                {
                    if let Some(text) = content["text"]
                        .as_str()
                        .or_else(|| content["refusal"].as_str())
                    {
                        self.text(output, part as u64, false, text, true, id, events)?;
                    }
                }
            }
            Some("reasoning") if snapshot => {
                for (part, content) in item["summary"].as_array().into_iter().flatten().enumerate()
                {
                    if let Some(text) = content["text"].as_str() {
                        self.text(output, part as u64, true, text, true, id, events)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn event(
        &mut self,
        value: Value,
        id: u64,
        events: &mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<bool> {
        let kind = value["type"].as_str().unwrap_or("");
        let output = value["output_index"].as_u64().unwrap_or(0);
        match kind {
            "response.output_text.delta"
            | "response.reasoning_summary_text.delta"
            | "response.refusal.delta" => {
                self.text(
                    output,
                    value["content_index"]
                        .as_u64()
                        .or_else(|| value["summary_index"].as_u64())
                        .unwrap_or(0),
                    kind.contains("reasoning"),
                    value["delta"].as_str().unwrap_or(""),
                    false,
                    id,
                    events,
                )?;
            }
            "response.output_text.done"
            | "response.reasoning_summary_text.done"
            | "response.refusal.done" => {
                self.text(
                    output,
                    value["content_index"]
                        .as_u64()
                        .or_else(|| value["summary_index"].as_u64())
                        .unwrap_or(0),
                    kind.contains("reasoning"),
                    value["text"]
                        .as_str()
                        .or_else(|| value["refusal"].as_str())
                        .unwrap_or(""),
                    true,
                    id,
                    events,
                )?;
            }
            "response.output_item.added" | "response.output_item.done" => {
                self.item(output, &value["item"], kind.ends_with("done"), id, events)?;
            }
            "response.function_call_arguments.delta" | "response.function_call_arguments.done" => {
                let index = value["output_index"]
                    .as_u64()
                    .or_else(|| {
                        let item_id = value["item_id"].as_str()?;
                        self.calls
                            .iter()
                            .find(|(_, call)| call.item_id == item_id)
                            .map(|(&index, _)| index)
                    })
                    .context("Responses tool arguments have no output index or known item id")?;
                let call = self.calls.entry(index).or_default();
                if kind.ends_with("delta") {
                    call.arguments
                        .push_str(value["delta"].as_str().unwrap_or(""));
                } else if let Some(arguments) = value["arguments"].as_str() {
                    call.arguments = arguments.to_owned();
                }
                if let Some(name) = value["name"].as_str() {
                    call.name = name.to_owned();
                }
                let detail = sse::progress_detail(&call.name, &call.arguments);
                if detail != call.progress_detail
                    || call.arguments.len().saturating_sub(call.progress_bytes) >= 1024
                {
                    events.send(StreamEvent::ToolProgress {
                        request_id: id,
                        name: call.name.clone(),
                        detail: detail.clone(),
                        bytes: call.arguments.len() as u64,
                    })?;
                    call.progress_bytes = call.arguments.len();
                    call.progress_detail = detail;
                }
            }
            "response.completed" => {
                let response = &value["response"];
                if response["status"]
                    .as_str()
                    .is_some_and(|status| status != "completed")
                {
                    bail!(
                        "Responses completed event has non-completed status: {}",
                        response["status"]
                    );
                }
                for (index, item) in response["output"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    self.item(index as u64, item, true, id, events)?;
                }
                if let Some(usage) = response.get("usage").filter(|value| value.is_object()) {
                    events.send(StreamEvent::Usage {
                        request_id: id,
                        prompt_tokens: usage["input_tokens"].as_u64().unwrap_or(0),
                        completion_tokens: usage["output_tokens"].as_u64().unwrap_or(0),
                    })?;
                }
                self.completed = true;
                return Ok(false);
            }
            "response.incomplete" => {
                if value["response"]["incomplete_details"]["reason"] == "max_output_tokens" {
                    return Err(OutputLimit.into());
                }
                bail!(
                    "Responses reply incomplete: {}",
                    value["response"]["incomplete_details"]
                );
            }
            "response.failed" | "error" => {
                bail!(
                    "Responses API error: {}",
                    value
                        .get("error")
                        .or_else(|| value
                            .get("response")
                            .and_then(|response| response.get("error")))
                        .unwrap_or(&value)
                );
            }
            _ => {}
        }
        Ok(true)
    }

    fn finish(mut self) -> Result<Vec<ToolCall>> {
        if !self.completed {
            return Err(Stalled("Responses stream did not complete".to_owned()).into());
        }
        let mut ids = std::collections::HashSet::new();
        for (&index, call) in &self.calls {
            // Some compatible servers omit output_item.done or the final
            // output snapshot. Keep a replayable call for those too.
            let item = self
                .output_items
                .entry(index)
                .or_insert_with(|| json!({"type":"function_call"}));
            item["call_id"] = json!(call.call_id);
            item["name"] = json!(call.name);
            item["arguments"] = json!(call.arguments);
        }
        let mut context = self.output_items.into_values().collect::<Vec<_>>();
        self.calls
            .into_values()
            .map(|call| {
                if call.call_id.is_empty() || call.name.is_empty() {
                    bail!("Responses returned a tool call without call_id or name");
                }
                if !ids.insert(call.call_id.clone()) {
                    bail!("Responses returned a duplicate tool call id");
                }
                let arguments: Value = serde_json::from_str(&call.arguments)
                    .context("invalid Responses tool arguments")?;
                if !arguments.is_object() {
                    bail!("Responses tool arguments must be a JSON object");
                }
                let mut result = ToolCall::new(call.call_id, call.name, call.arguments);
                result.responses_context = std::mem::take(&mut context);
                Ok(result)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_maps_tools_and_images_without_chat_fields() {
        let input = responses_input(
            vec![
                json!({"role":"system","content":"rules"}),
                json!({"role":"user","content":[{"type":"text","text":"look"},{"type":"image_url","image_url":{"url":"data:image/png;base64,AA"}}]}),
                json!({"role":"assistant","content":"checking", "tool_calls":[{"id":"call_1","function":{"name":"read_file","arguments":"{}"}}]}),
                json!({"role":"tool","tool_call_id":"call_1","content":"result"}),
            ],
            &[],
        );
        assert_eq!(input[0]["content"][0]["type"], "input_text");
        assert_eq!(input[1]["content"][1]["type"], "input_image");
        assert_eq!(input[2]["content"][0]["type"], "output_text");
        assert_eq!(input[3]["type"], "function_call");
        assert_eq!(input[4]["call_id"], "call_1");
        assert_eq!(input[4]["type"], "function_call_output");
        let tools = responses_tools(tools::definitions());
        assert!(!tools.as_array().unwrap().is_empty());
        assert_eq!(tools[0]["strict"], false);
        assert!(tools[0].get("function").is_none());
    }

    #[test]
    fn reasoning_and_phase_context_survive_tool_rounds_and_session_serialization() {
        let context = vec![
            json!({"id":"rs_1","type":"reasoning","summary":[],"encrypted_content":"opaque"}),
            json!({"id":"msg_1","type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"checking","annotations":[]}]}),
            json!({"id":"fc_1","type":"function_call","call_id":"call_1","name":"list_dir","arguments":"{}"}),
        ];
        let mut call = ToolCall::new("call_1", "list_dir", "{}");
        call.responses_context = context.clone();
        let mut message = Message::new(Role::Assistant, "checking");
        message.tool_calls = Some(vec![call]);
        let message: Message =
            serde_json::from_value(serde_json::to_value(message).unwrap()).unwrap();
        let history = request_messages(
            &[message.clone()],
            Prompt::Tools,
            ImageStyle::Parts,
            None,
            None,
            Path::new(""),
        )
        .unwrap();
        assert!(
            !history[1]["tool_calls"][0]
                .as_object()
                .unwrap()
                .contains_key("responses_context")
        );
        let input = responses_input(history, &[message]);
        assert_eq!(&input[1..], context.as_slice());
    }

    #[test]
    fn stream_deduplicates_snapshots_and_assembles_parallel_calls() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut state = ResponsesState::default();
        for event in [
            json!({"type":"response.output_text.delta","output_index":0,"delta":"hello"}),
            json!({"type":"response.output_text.done","output_index":0,"text":"hello"}),
            json!({"type":"response.reasoning_summary_text.delta","output_index":1,"delta":"thinking"}),
            json!({"type":"response.output_item.added","output_index":2,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"read_file","arguments":""}}),
            json!({"type":"response.function_call_arguments.delta","item_id":"fc_1","delta":"{\"path\":"}),
            json!({"type":"response.function_call_arguments.delta","output_index":2,"delta":"\"a\"}"}),
            json!({"type":"response.output_item.done","output_index":3,"item":{"type":"function_call","id":"fc_2","call_id":"call_2","name":"list_dir","arguments":"{}"}}),
            json!({"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":12,"output_tokens":7}}}),
        ] {
            state.event(event, 8, &tx).unwrap();
        }
        let calls = state.finish().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].function.arguments, "{\"path\":\"a\"}");
        let mut text = String::new();
        let mut usage = false;
        while let Ok(event) = rx.try_recv() {
            match event {
                StreamEvent::Delta { text: delta, .. } => text.push_str(&delta),
                StreamEvent::Usage {
                    prompt_tokens: 12,
                    completion_tokens: 7,
                    ..
                } => usage = true,
                _ => {}
            }
        }
        assert_eq!(text, "hello");
        assert!(usage);
    }

    #[test]
    fn failed_incomplete_and_unfinished_streams_never_publish_tools() {
        let (tx, _) = mpsc::unbounded_channel();
        let mut state = ResponsesState::default();
        assert!(
            state
                .line("data: [DONE]", 1, &tx)
                .unwrap_err()
                .is::<Stalled>()
        );
        assert!(
            state
                .event(
                    json!({"type":"response.failed","response":{"error":{"message":"bad key"}}}),
                    1,
                    &tx
                )
                .is_err()
        );
        assert!(state.event(json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"}}}), 1, &tx).unwrap_err().is::<OutputLimit>());
        assert!(state.finish().unwrap_err().is::<Stalled>());
    }
}
