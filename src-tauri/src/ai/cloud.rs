pub mod azure;
mod managed;

use std::collections::HashSet;
use std::time::Duration;

use reqwest::{Client, Method, RequestBuilder, Response};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};

pub const CLAUDE_REQUEST_BYTES: usize = 128_000_000;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Openai,
    Azure,
    Anthropic,
    Gemini,
}

impl Provider {
    fn id(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Azure => "azure",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
        }
    }

    fn from_id(id: &str) -> AppResult<Self> {
        match id {
            "openai" => Ok(Self::Openai),
            "azure" => Ok(Self::Azure),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" => Ok(Self::Gemini),
            _ => Err(AppError::Msg("Unknown AI provider".into())),
        }
    }

    fn entry(self) -> AppResult<crate::credentials::Entry> {
        crate::credentials::Entry::new("dev.gitmage.desktop", &format!("ai:{}", self.id()))
            .map_err(keychain_error)
    }

    fn credential(self) -> AppResult<String> {
        if let Some(key) = managed::key(self)? {
            return Ok(key);
        }
        self.personal_credential()
    }

    fn personal_credential(self) -> AppResult<String> {
        self.entry()?.get_password().map_err(|error| match error {
            keyring::Error::NoEntry => AppError::Msg("Save an API key in AI settings first".into()),
            _ => keychain_error(error),
        })
    }

    fn url(self, route: &str) -> AppResult<reqwest::Url> {
        let api = match self {
            Self::Openai => "https://api.openai.com/v1",
            Self::Azure => {
                return Err(AppError::Msg(
                    "Azure OpenAI requires a resource endpoint".into(),
                ))
            }
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta",
        };
        reqwest::Url::parse(&format!("{api}/{route}"))
            .map_err(|error| AppError::Msg(format!("Invalid provider request URL: {error}")))
    }

    fn request(
        self,
        client: &Client,
        method: Method,
        url: reqwest::Url,
        key: &str,
    ) -> AppResult<RequestBuilder> {
        let request = client.request(method, url);
        Ok(match self {
            Self::Openai => request.bearer_auth(key),
            Self::Anthropic => request
                .header("anthropic-version", "2026-10-21")
                .bearer_auth(key),
            Self::Azure | Self::Gemini => {
                let mut header = reqwest::header::HeaderValue::from_str(key)
                    .map_err(|_| AppError::Msg("Enter a valid API key".into()))?;
                header.set_sensitive(true);
                let name = match self {
                    Self::Azure => "api-key",
                    _ => "x-goog-api-key",
                };
                request.header(name, header)
            }
        })
    }

    fn preferred(self) -> &'static str {
        match self {
            Self::Openai => "gpt-5.6-terra",
            Self::Azure => "",
            Self::Anthropic => "claude-sonnet-5",
            Self::Gemini => "gemini-3.8-flash",
        }
    }
}

fn keychain_error(error: keyring::Error) -> AppError {
    AppError::Msg(format!("AI keychain: {error}"))
}

fn client() -> AppResult<Client> {
    crate::http::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|error| AppError::Msg(format!("AI client: {error}")))
}

async fn send(request: RequestBuilder) -> AppResult<Response> {
    let response = request
        .send()
        .await
        .map_err(|error| AppError::Msg(format!("AI request: {error}")))?;
    let status = response.status();
    if !status.is_success() {
        return Err(AppError::Msg(match status.as_u16() {
            401 | 403 => format!(
                "AI provider declined access ({status}). Check the API key and model access."
            ),
            429 => "AI provider rate limit or quota reached".into(),
            _ => format!("AI provider request failed ({status})"),
        }));
    }
    Ok(response)
}

async fn read(request: RequestBuilder) -> AppResult<Value> {
    send(request)
        .await?
        .json()
        .await
        .map_err(|error| AppError::Msg(format!("Could not read the AI response: {error}")))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 150
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
}

fn model_id(provider: Provider, value: &Value) -> Option<&str> {
    let id = match provider {
        Provider::Azure => return None,
        Provider::Openai => {
            let id = value["id"].as_str()?;
            // The OpenAI list has no endpoint capability metadata. Keep the
            // general-purpose GPT families that support structured responses.
            if !(id.starts_with("gpt-5") || id.starts_with("gpt-6") || id.starts_with("gpt-4.1"))
                || [
                    "audio",
                    "realtime",
                    "transcribe",
                    "search",
                    "image",
                    "chat-latest",
                ]
                .iter()
                .any(|fragment| id.contains(fragment))
            {
                return None;
            }
            id
        }
        Provider::Anthropic => {
            if value["lifecycle"]
                .as_str()
                .is_some_and(|status| status != "active")
            {
                return None;
            }
            value["id"].as_str()?
        }
        Provider::Gemini => {
            if !value["supportedGenerationMethods"]
                .as_array()?
                .iter()
                .any(|method| method == "generateContent")
            {
                return None;
            }
            let name = value["name"].as_str()?.strip_prefix("models/")?;
            if !name.starts_with("gemini-")
                || ["image", "tts", "audio", "live", "robotics"]
                    .iter()
                    .any(|fragment| name.contains(fragment))
            {
                return None;
            }
            name
        }
    };
    valid_id(id).then_some(id)
}

async fn catalog(provider: Provider, key: &str) -> AppResult<Vec<String>> {
    let client = client()?;
    let mut models = Vec::new();
    let mut known = HashSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut url = provider.url("models")?;
        match provider {
            Provider::Openai | Provider::Azure => {}
            Provider::Anthropic => {
                let mut query = url.query_pairs_mut();
                query
                    .append_pair("limit", "100")
                    .append_pair("lifecycle[]", "active");
                if let Some(after) = &cursor {
                    query.append_pair("after_id", after);
                }
            }
            Provider::Gemini => {
                let mut query = url.query_pairs_mut();
                query.append_pair("pageSize", "100");
                if let Some(page) = &cursor {
                    query.append_pair("pageToken", page);
                }
            }
        }
        let value = read(
            provider
                .request(&client, Method::GET, url, key)?
                .timeout(Duration::from_secs(15)),
        )
        .await?;
        let collection = match provider {
            Provider::Gemini => "models",
            _ => "data",
        };
        if let Some(records) = value[collection].as_array() {
            models.extend(
                records
                    .iter()
                    .filter_map(|record| model_id(provider, record))
                    .map(str::to_owned),
            );
        }
        let next = match provider {
            Provider::Openai | Provider::Azure => None,
            Provider::Anthropic if value["has_more"] == true => value["last_id"].as_str(),
            Provider::Anthropic => None,
            Provider::Gemini => value["nextPageToken"]
                .as_str()
                .filter(|token| !token.is_empty()),
        };
        let Some(next) = next else {
            break;
        };
        if !known.insert(next.to_owned()) {
            return Err(AppError::Msg(
                "The AI provider repeated a model catalog page".into(),
            ));
        }
        cursor = Some(next.to_owned());
    }
    models.sort_by(|left, right| {
        let is_preferred = |model: &str| model == provider.preferred();
        is_preferred(right)
            .cmp(&is_preferred(left))
            .then_with(|| right.cmp(left))
    });
    models.dedup();
    Ok(models)
}

pub async fn models(provider: Provider) -> AppResult<Vec<String>> {
    match provider {
        Provider::Azure => Ok(vec![azure::credential()?
            .resource()
            .deployment()
            .to_owned()]),
        _ => catalog(provider, &provider.credential()?).await,
    }
}

pub fn key_managed(provider: Provider) -> AppResult<bool> {
    managed::configured(provider)
}

pub fn key_configured(provider: Provider) -> AppResult<bool> {
    if managed::configured(provider)? {
        return Ok(true);
    }
    personal_key_configured(provider)
}

fn personal_key_configured(provider: Provider) -> AppResult<bool> {
    match provider.entry()?.get_password() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(error) => Err(keychain_error(error)),
    }
}

pub async fn save_key(provider: Provider, key: &str) -> AppResult<()> {
    managed::ensure_editable(provider)?;
    if matches!(provider, Provider::Azure) {
        return Err(AppError::Msg(
            "Azure OpenAI requires a resource endpoint and deployment name".into(),
        ));
    }
    let key = key.trim();
    if key.is_empty() || key.bytes().any(|byte| !byte.is_ascii_graphic()) {
        return Err(AppError::Msg("Enter a valid API key".into()));
    }
    catalog(provider, key).await?;
    managed::ensure_editable(provider)?;
    provider.entry()?.set_password(key).map_err(keychain_error)
}

pub fn clear_key(provider: Provider) -> AppResult<()> {
    managed::ensure_editable(provider)?;
    match provider.entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(keychain_error(error)),
    }
}

fn draft_request(
    provider: Provider,
    model: &str,
    instructions: &str,
    data: String,
    schema: Value,
) -> (String, Value) {
    match provider {
        Provider::Openai | Provider::Azure => (
            "responses".into(),
            json!({
                "model": model, "store": false, "instructions": instructions, "input": data,
                "text": {"format": {"type": "json_schema", "name": "git_draft", "strict": true, "schema": schema}}
            }),
        ),
        Provider::Anthropic => (
            "messages".into(),
            json!({
                "model": model, "system": instructions,
                "messages": [{"role": "user", "content": data}],
                "tools": [{"name": "git_draft", "description": "Return the draft to GitMage", "input_schema": schema}],
                "tool_choice": {"type": "tool", "name": "git_draft"}
            }),
        ),
        Provider::Gemini => (
            format!("models/{model}:generateContent"),
            json!({
                "systemInstruction": {"parts": [{"text": instructions}]},
                "contents": [{"role": "user", "parts": [{"text": data}]}],
                "generationConfig": {"responseMimeType": "application/json", "responseJsonSchema": schema}
            }),
        ),
    }
}

fn draft_content(provider: Provider, response: &Value) -> AppResult<String> {
    let missing = || AppError::Msg("AI provider returned no complete draft".into());
    match provider {
        Provider::Openai | Provider::Azure => {
            if response["status"] != "completed" {
                return Err(missing());
            }
            let text: String = response["output"]
                .as_array()
                .ok_or_else(missing)?
                .iter()
                .filter_map(|item| item["content"].as_array())
                .flatten()
                .filter(|item| item["type"] == "output_text")
                .filter_map(|item| item["text"].as_str())
                .collect();
            if text.trim().is_empty() {
                return Err(missing());
            }
            Ok(text)
        }
        Provider::Anthropic => Err(missing()),
        Provider::Gemini => {
            let candidate = response.pointer("/candidates/0").ok_or_else(missing)?;
            if candidate["finishReason"] != "STOP" {
                return Err(missing());
            }
            let text: String = candidate["content"]["parts"]
                .as_array()
                .ok_or_else(missing)?
                .iter()
                .filter(|item| item["thought"] != true)
                .filter_map(|item| item["text"].as_str())
                .collect();
            if text.trim().is_empty() {
                return Err(missing());
            }
            Ok(text)
        }
    }
}

struct ClaudeLimits {
    input: u64,
    output: u64,
}

impl ClaudeLimits {
    fn from_model(metadata: &Value) -> AppResult<Self> {
        let positive = |name| {
            metadata
                .get(name)
                .and_then(Value::as_u64)
                .filter(|limit| *limit != 0)
        };
        match (positive("max_input_tokens"), positive("max_tokens")) {
            (Some(input), Some(output)) => Ok(Self { input, output }),
            _ => Err(AppError::Msg(
                "Claude did not report this model's input and output limits".into(),
            )),
        }
    }

    fn generation_payload(&self, mut payload: Value, count: &Value) -> AppResult<Value> {
        let input = count["input_tokens"]
            .as_u64()
            .ok_or_else(|| AppError::Msg("Claude did not return an input token count".into()))?;
        let remaining = self.input.saturating_sub(input);
        if remaining == 0 {
            return Err(AppError::Msg(format!(
                "This draft needs {input} input tokens and leaves no output space in the Claude model's {}-token context window. Select fewer changes or a model with a larger window.",
                self.input,
            )));
        }
        payload["max_tokens"] = json!(self.output.min(remaining));
        payload["stream"] = json!(true);
        Ok(payload)
    }
}

fn claude_body(payload: &Value) -> AppResult<Vec<u8>> {
    struct BoundedBody(Vec<u8>);
    impl std::io::Write for BoundedBody {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if data.len() > CLAUDE_REQUEST_BYTES.saturating_sub(self.0.len()) {
                return Err(std::io::Error::other(
                    "Claude's request size limit was exceeded",
                ));
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut body = BoundedBody(Vec::new());
    serde_json::to_writer(&mut body, payload)
        .map_err(|error| AppError::Msg(format!("Could not encode the Claude request: {error}")))?;
    Ok(body.0)
}

#[derive(Default)]
struct ClaudeStream {
    line: Vec<u8>,
    tool_index: Option<u64>,
    tool_json: String,
    tool_closed: bool,
    tool_stop: bool,
    finished: bool,
}

impl ClaudeStream {
    fn push(&mut self, mut chunk: &[u8]) -> AppResult<()> {
        while let Some(end) = chunk.iter().position(|byte| *byte == b'\n') {
            self.buffer(&chunk[..end])?;
            let line = std::mem::take(&mut self.line);
            if let Some(data) = line.strip_prefix(b"data:") {
                let event: Value = serde_json::from_slice(data).map_err(|_| {
                    AppError::Msg("Claude returned an invalid streaming event".into())
                })?;
                self.event(&event)?;
            }
            chunk = &chunk[end + 1..];
        }
        self.buffer(chunk)
    }

    fn buffer(&mut self, bytes: &[u8]) -> AppResult<()> {
        if bytes.len() > CLAUDE_REQUEST_BYTES.saturating_sub(self.line.len()) {
            return Err(AppError::Msg(
                "A Claude streaming event exceeded the request size limit".into(),
            ));
        }
        self.line.extend_from_slice(bytes);
        Ok(())
    }

    fn event(&mut self, event: &Value) -> AppResult<()> {
        let index = event["index"].as_u64();
        match event["type"].as_str() {
            Some("content_block_start")
                if event["content_block"]["type"] == "tool_use"
                    && event["content_block"]["name"] == "git_draft" =>
            {
                if self.tool_index.is_some() || index.is_none() {
                    return Err(AppError::Msg(
                        "Claude returned multiple or invalid drafts".into(),
                    ));
                }
                self.tool_index = index;
            }
            Some("content_block_delta")
                if self.tool_index.is_some()
                    && self.tool_index == index
                    && event["delta"]["type"] == "input_json_delta" =>
            {
                let part = event["delta"]["partial_json"].as_str().ok_or_else(|| {
                    AppError::Msg("Claude returned an invalid draft fragment".into())
                })?;
                if part.len() > CLAUDE_REQUEST_BYTES.saturating_sub(self.tool_json.len()) {
                    return Err(AppError::Msg(
                        "The Claude draft exceeded the request size limit".into(),
                    ));
                }
                self.tool_json.push_str(part);
            }
            Some("content_block_stop") if self.tool_index.is_some() && self.tool_index == index => {
                self.tool_closed = true;
            }
            Some("message_delta") => match event["delta"]["stop_reason"].as_str() {
                Some("tool_use") => self.tool_stop = true,
                Some("model_context_window_exceeded" | "max_tokens") => {
                    return Err(AppError::Msg(
                        "Claude ran out of output space. Select fewer changes or a model with a larger context window".into(),
                    ));
                }
                _ => {}
            },
            Some("message_stop") => self.finished = true,
            Some("error") => {
                return Err(AppError::Msg(
                    "Claude reported an error while generating the draft".into(),
                ))
            }
            _ => {}
        }
        Ok(())
    }

    fn complete(self) -> AppResult<String> {
        if self.finished && self.tool_closed && self.tool_stop && !self.tool_json.trim().is_empty()
        {
            Ok(self.tool_json)
        } else {
            Err(AppError::Msg("Claude returned an incomplete draft".into()))
        }
    }
}

async fn generate_claude(
    client: &Client,
    key: &str,
    model: &str,
    payload: Value,
) -> AppResult<String> {
    let provider = Provider::Anthropic;
    let metadata = read(
        provider
            .request(
                client,
                Method::GET,
                provider.url(&format!("models/{model}"))?,
                key,
            )?
            .timeout(Duration::from_secs(15)),
    )
    .await?;
    let limits = ClaudeLimits::from_model(&metadata)?;
    let count = read(
        provider
            .request(
                client,
                Method::POST,
                provider.url("messages/count_tokens")?,
                key,
            )?
            .header("content-type", "application/json")
            .body(claude_body(&payload)?),
    )
    .await?;
    let payload = limits.generation_payload(payload, &count)?;
    let mut response = send(
        provider
            .request(client, Method::POST, provider.url("messages")?, key)?
            .timeout(Duration::from_secs(900))
            .header("content-type", "application/json")
            .header("accept", "text/event-stream")
            .body(claude_body(&payload)?),
    )
    .await?;
    let mut stream = ClaudeStream::default();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        AppError::Msg(format!("Could not read the Claude draft stream: {error}"))
    })? {
        stream.push(&chunk)?;
        if stream.finished {
            break;
        }
    }
    stream.complete()
}

pub async fn generate(
    selection: &str,
    instructions: &str,
    data: String,
    schema: Value,
) -> AppResult<Value> {
    let (provider, model) = selection
        .split_once(':')
        .filter(|(_, model)| valid_id(model))
        .ok_or_else(|| AppError::Msg("Choose a valid cloud AI model".into()))?;
    let provider = Provider::from_id(provider)?;
    let (route, payload) = draft_request(provider, model, instructions, data, schema);
    let client = client()?;
    let content = match provider {
        Provider::Azure => {
            let credential = azure::credential()?;
            if credential.resource().deployment() != model {
                return Err(AppError::Msg(
                    "The Azure OpenAI deployment changed. Reload the model list".into(),
                ));
            }
            let url = credential.resource().url(&route)?;
            let response = read(
                provider
                    .request(&client, Method::POST, url, &credential.key)?
                    .json(&payload),
            )
            .await?;
            draft_content(provider, &response)?
        }
        Provider::Anthropic => {
            generate_claude(&client, &provider.credential()?, model, payload).await?
        }
        _ => {
            let key = provider.credential()?;
            let response = read(
                provider
                    .request(&client, Method::POST, provider.url(&route)?, &key)?
                    .json(&payload),
            )
            .await?;
            draft_content(provider, &response)?
        }
    };
    Ok(json!({"message": {"content": content}}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_catalog_filters_unsupported_models_and_malformed_ids() {
        assert_eq!(
            model_id(Provider::Openai, &json!({"id":"gpt-6-astra"})),
            Some("gpt-6-astra")
        );
        assert!(model_id(Provider::Openai, &json!({"id":"gpt-5-audio"})).is_none());
        assert!(model_id(
            Provider::Anthropic,
            &json!({"id":"claude-opus-5", "lifecycle":"retired"})
        )
        .is_none());
        assert!(model_id(
            Provider::Gemini,
            &json!({
                "name":"models/gemini-3.8-flash",
                "supportedGenerationMethods":["embedContent"]
            })
        )
        .is_none());
        assert!(!valid_id("../models"));
    }

    #[test]
    fn claude_uses_the_model_limits_and_only_returns_a_complete_stream() {
        let limits =
            ClaudeLimits::from_model(&json!({"max_input_tokens": 1_000_000, "max_tokens": 64_000}))
                .unwrap();
        let body = limits
            .generation_payload(json!({}), &json!({"input_tokens": 900_000}))
            .unwrap();
        assert_eq!(body["max_tokens"], 64_000);
        assert_eq!(body["stream"], true);
        let reduced = limits
            .generation_payload(json!({}), &json!({"input_tokens": 999_000}))
            .unwrap();
        assert_eq!(reduced["max_tokens"], 1_000);
        assert!(limits
            .generation_payload(json!({}), &json!({"input_tokens": 1_000_001}))
            .is_err());

        let events = [
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"git_draft"}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"lines\":[\""}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"€\"]}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
            json!({"type":"message_stop"}),
        ];
        let response = events
            .iter()
            .map(|event| format!("data: {event}\r\n\r\n"))
            .collect::<String>();
        let mut stream = ClaudeStream::default();
        for bytes in response.as_bytes().chunks(7) {
            stream.push(bytes).unwrap();
        }
        let draft: Value = serde_json::from_str(&stream.complete().unwrap()).unwrap();
        assert_eq!(draft, json!({"lines":["€"]}));

        let mut incomplete = ClaudeStream::default();
        for event in &events[..events.len() - 1] {
            incomplete.event(event).unwrap();
        }
        assert!(incomplete.complete().is_err());
    }

    #[test]
    fn azure_uses_the_deployment_and_resource_key_with_responses_v1() {
        let client = client().unwrap();
        let (route, payload) = draft_request(
            Provider::Azure,
            "team-deployment",
            "System",
            "Diff".into(),
            json!({"type": "object"}),
        );
        let url = reqwest::Url::parse(&format!("https://test.openai.azure.com/openai/v1/{route}"))
            .unwrap();
        let request = Provider::Azure
            .request(&client, Method::POST, url, "test-key")
            .unwrap()
            .json(&payload)
            .build()
            .unwrap();
        assert_eq!(request.url().path(), "/openai/v1/responses");
        assert_eq!(request.headers()["api-key"], "test-key");
        assert!(request.headers()["api-key"].is_sensitive());
        assert_eq!(payload["model"], "team-deployment");
        assert_eq!(payload["store"], false);
        assert!(payload.get("max_tokens").is_none());
    }

    #[test]
    fn providers_build_structured_draft_requests_and_parse_their_results() {
        let client = client().unwrap();
        let schema = json!({"type":"object","properties":{},"additionalProperties":false});
        let (route, body) = draft_request(
            Provider::Openai,
            "gpt-6-astra",
            "System",
            "Diff".into(),
            schema.clone(),
        );
        assert_eq!(route, "responses");
        assert_eq!(body["store"], false);
        assert_eq!(body["text"]["format"]["schema"], schema);
        assert_eq!(
            draft_content(
                Provider::Openai,
                &json!({"status":"completed","output":[{
                    "content":[{"type":"output_text","text":"{}"}]
                }]})
            )
            .unwrap(),
            "{}"
        );
        assert!(draft_content(
            Provider::Gemini,
            &json!({"promptFeedback":{"blockReason":"SAFETY"}})
        )
        .is_err());

        let provider = Provider::Gemini;
        let (route, body) = draft_request(
            provider,
            "gemini-3.8-flash",
            "System",
            "Diff".into(),
            schema.clone(),
        );
        let request = provider
            .request(&client, Method::POST, provider.url(&route).unwrap(), "fake")
            .unwrap()
            .json(&body)
            .build()
            .unwrap();
        assert_eq!(request.url().as_str(), "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.8-flash:generateContent");
        assert!(request.headers()["x-goog-api-key"].is_sensitive());
        assert_eq!(body["generationConfig"]["responseJsonSchema"], schema);
    }
}
