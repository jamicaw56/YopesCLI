//! Exercise the actual HTTP request path for each protocol/auth combination.
use super::*;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn capture(
    protocol: Protocol,
    auth: AuthKind,
    reply: String,
    messages: Vec<Message>,
) -> (String, Value, Vec<StreamEvent>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let (header, start, length) = loop {
            let mut chunk = [0; 8192];
            let read = socket.read(&mut chunk).await.unwrap();
            assert!(read > 0);
            bytes.extend_from_slice(&chunk[..read]);
            if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                let header = String::from_utf8(bytes[..end].to_vec()).unwrap();
                let length = header
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|value| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if bytes.len() >= end + 4 + length {
                    break (header, end + 4, length);
                }
            }
        };
        let body = serde_json::from_slice(&bytes[start..start + length]).unwrap();
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
            reply.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        (header, body)
    });
    let mut backend = Backend::default();
    backend.configure(
        ProviderKind::Custom,
        "test".to_owned(),
        "test-model".to_owned(),
        format!("http://{address}/v1?route=test"),
        Some("test-secret".to_owned()),
        auth,
        Vec::new(),
    );
    backend.set_protocol(protocol);
    let (tx, mut rx) = mpsc::unbounded_channel();
    backend
        .stream(5, messages, Prompt::Tools, None, PathBuf::new(), tx)
        .await;
    let (header, body) = server.await.unwrap();
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    (header, body, events)
}

fn sse(events: Vec<Value>) -> String {
    events
        .into_iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect()
}

#[tokio::test]
async fn every_protocol_sends_selected_headers_and_native_payload() {
    for protocol in Protocol::ALL {
        for auth in [AuthKind::Bearer, AuthKind::XApiKey, AuthKind::None] {
            let (path, reply) = match protocol {
                Protocol::ChatCompletions => (
                    "/v1/chat/completions?route=test",
                    format!(
                        "{}data: [DONE]\n\n",
                        sse(vec![json!({"choices":[{"delta":{"content":"hello"}}]})])
                    ),
                ),
                Protocol::Responses => (
                    "/v1/responses?route=test",
                    sse(vec![
                        json!({"type":"response.output_text.delta","delta":"hello","output_index":0}),
                        json!({"type":"response.completed","response":{"status":"completed"}}),
                    ]),
                ),
                Protocol::Messages => (
                    "/v1/messages?route=test",
                    sse(vec![
                        json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"hello"}}),
                        json!({"type":"message_stop"}),
                    ]),
                ),
                Protocol::Gemini => (
                    "/v1/models/test-model:streamGenerateContent?route=test&alt=sse",
                    sse(vec![
                        json!({"candidates":[{"content":{"parts":[{"text":"hello"}]},"finishReason":"STOP"}]}),
                    ]),
                ),
            };
            let (header, body, events) = capture(
                protocol,
                auth,
                reply,
                vec![Message::new(Role::User, "hello")],
            )
            .await;
            assert!(
                header.starts_with(&format!("POST {path} HTTP/1.1")),
                "{header}"
            );
            let lower = header.to_ascii_lowercase();
            assert_eq!(
                lower.contains("authorization: bearer test-secret"),
                auth == AuthKind::Bearer,
                "{header}"
            );
            assert_eq!(
                lower.contains("x-api-key: test-secret"),
                auth == AuthKind::XApiKey,
                "{header}"
            );
            assert!(
                !lower.contains("x-goog-api-key:"),
                "custom auth must not be overridden: {header}"
            );
            if protocol == Protocol::Messages {
                assert!(lower.contains("anthropic-version: 2023-06-01"));
            }
            match protocol {
                Protocol::ChatCompletions => assert!(body["messages"].is_array()),
                Protocol::Responses => {
                    assert!(body["input"].is_array());
                    assert_eq!(body["store"], false);
                    assert!(body.get("messages").is_none());
                }
                Protocol::Messages => {
                    assert!(body["messages"].is_array());
                    assert!(body["system"][0]["text"].is_string());
                }
                Protocol::Gemini => {
                    assert!(body["contents"].is_array());
                    assert!(body.get("messages").is_none());
                }
            }
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event, StreamEvent::Delta{text,..} if text == "hello")),
                "{events:?}"
            );
            assert!(
                matches!(events.last(), Some(StreamEvent::Done { .. })),
                "{events:?}"
            );
        }
    }
}

#[tokio::test]
async fn responses_tools_round_trip_and_eof_does_not_execute_partial_call() {
    let call = json!({"type":"function_call","id":"fc_1","call_id":"call_1","name":"list_dir","arguments":"{}"});
    let reply = sse(vec![
        json!({"type":"response.output_item.done","output_index":0,"item":call}),
        json!({"type":"response.completed","response":{"status":"completed","output":[call],"usage":{"input_tokens":4,"output_tokens":2}}}),
    ]);
    let (_, _, events) = capture(
        Protocol::Responses,
        AuthKind::None,
        reply,
        vec![Message::new(Role::User, "list files")],
    )
    .await;
    let calls = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::ToolCalls { calls, .. } => Some(calls.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "call_1");
    let mut assistant = Message::new(Role::Assistant, "");
    assistant.tool_calls = Some(calls);
    let messages = vec![
        Message::new(Role::User, "list files"),
        assistant,
        Message::tool_result("call_1", "src/"),
    ];
    let (_, body, events) = capture(Protocol::Responses, AuthKind::None,
        sse(vec![json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"src exists"}]}]}})]), messages).await;
    let input = body["input"].as_array().unwrap();
    assert!(
        input
            .iter()
            .any(|item| item["type"] == "function_call" && item["call_id"] == "call_1")
    );
    assert!(
        input
            .iter()
            .any(|item| item["type"] == "function_call_output" && item["output"] == "src/")
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, StreamEvent::Delta{text,..} if text == "src exists"))
    );

    let (_, _, events) = capture(
        Protocol::Responses,
        AuthKind::None,
        sse(vec![
            json!({"type":"response.output_item.done","output_index":0,"item":call}),
        ]),
        vec![Message::new(Role::User, "go")],
    )
    .await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, StreamEvent::Stalled { .. })),
        "{events:?}"
    );
    assert!(!events.iter().any(|event| matches!(
        event,
        StreamEvent::ToolCalls { .. } | StreamEvent::Done { .. }
    )));
}

#[test]
fn full_endpoints_and_queries_are_normalized_once() {
    for protocol in Protocol::ALL {
        let endpoint = match protocol {
            Protocol::ChatCompletions => "https://example.test/v1/chat/completions?key=k",
            Protocol::Responses => "https://example.test/v1/responses?key=k",
            Protocol::Messages => "https://example.test/v1/messages?key=k",
            Protocol::Gemini => {
                "https://example.test/v1beta/models/old:streamGenerateContent?key=k&alt=sse"
            }
        };
        assert_eq!(
            protocol.models_url(endpoint),
            if protocol == Protocol::Gemini {
                "https://example.test/v1beta/models?key=k"
            } else {
                "https://example.test/v1/models?key=k"
            }
        );
    }
    assert_eq!(
        generation_url("https://example.test/v1/responses?route=a", "/responses"),
        "https://example.test/v1/responses?route=a"
    );
    assert_eq!(
        gemini_url(
            "https://example.test/v1beta/models/old:streamGenerateContent?key=k",
            "new"
        ),
        "https://example.test/v1beta/models/new:streamGenerateContent?key=k&alt=sse"
    );
}
