//! Fetch model IDs from a user-configured OpenAI-compatible API endpoint.

use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::config::{AuthKind, Protocol};

/// Fetch an OpenAI-compatible model list from a custom provider's models endpoint.
///
/// The endpoint is whatever the user stored, so providers whose model list
/// lives somewhere other than `<base>/models` still work.
pub async fn fetch_models(
    url: &str,
    auth: AuthKind,
    key: Option<&str>,
    protocol: Protocol,
) -> Result<Vec<(String, String)>> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("yopes/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("creating the models client")?;
    let mut request = client.get(url.trim());
    if protocol == Protocol::Messages {
        request = request.header("anthropic-version", "2023-06-01");
    }
    if let Some(key) = key.map(str::trim).filter(|key| !key.is_empty()) {
        request = match auth {
            AuthKind::Bearer | AuthKind::Jwt => request.bearer_auth(key),
            AuthKind::XApiKey => request.header("x-api-key", key),
            AuthKind::None => request,
        };
    }
    let parsed: serde_json::Value = request
        .send()
        .await
        .context("contacting the models endpoint")?
        .error_for_status()
        .context("fetching the model list")?
        .json()
        .await
        .context("reading the model list")?;
    parse_models(parsed, protocol)
}

fn parse_models(value: serde_json::Value, protocol: Protocol) -> Result<Vec<(String, String)>> {
    if protocol == Protocol::Gemini {
        let entries = value
            .get("models")
            .and_then(serde_json::Value::as_array)
            .context("the Gemini models response has no models array")?;
        return Ok(entries
            .iter()
            .filter_map(|entry| {
                let id = entry.get("name")?.as_str()?.trim_start_matches("models/");
                Some((
                    id.to_owned(),
                    entry["displayName"]
                        .as_str()
                        .unwrap_or("")
                        .trim()
                        .to_owned(),
                ))
            })
            .collect());
    }
    let parsed: OpenAiModels = serde_json::from_value(value)?;
    Ok(parsed
        .data
        .into_iter()
        .map(|model| {
            let name = if model.name.is_empty() {
                model.display_name
            } else {
                model.name
            };
            (model.id, name.trim().to_owned())
        })
        .collect())
}

#[derive(Deserialize)]
struct OpenAiModels {
    #[serde(default)]
    data: Vec<OpenAiModel>,
}

#[derive(Deserialize)]
struct OpenAiModel {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    display_name: String,
}

#[cfg(test)]
mod tests {
    use super::OpenAiModels;

    #[test]
    fn openai_models_response_parses() {
        let parsed: OpenAiModels = serde_json::from_str(
            r#"{"object":"list","data":[{"id":"model-a"},{"id":"model-b","name":"Model B"}]}"#,
        )
        .unwrap();
        assert_eq!(parsed.data.len(), 2);
        assert_eq!(parsed.data[0].id, "model-a");
        assert_eq!(parsed.data[1].name, "Model B");
    }

    #[test]
    fn native_anthropic_and_gemini_model_lists_parse() {
        let anthropic = super::parse_models(
            serde_json::json!({"data":[{"id":"claude","display_name":"Claude"}]}),
            crate::config::Protocol::Messages,
        )
        .unwrap();
        assert_eq!(anthropic, [("claude".to_owned(), "Claude".to_owned())]);
        let gemini = super::parse_models(
            serde_json::json!({"models":[{"name":"models/gemini-pro","displayName":"Gemini Pro"}]}),
            crate::config::Protocol::Gemini,
        )
        .unwrap();
        assert_eq!(gemini, [("gemini-pro".to_owned(), "Gemini Pro".to_owned())]);
    }
}
