use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::oneshot;

use super::backend::ChatBackend;
use super::error::InferenceError;
use super::types::{ChatMessage, ModelTurn, ToolCall, ToolCallFunction};

const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434";
const DEFAULT_MODEL: &str = "qwen3.5:9b";

#[derive(Debug, Clone)]
pub struct OllamaConfig {
    pub base_url: String,
    pub model: String,
}

impl Default for OllamaConfig {
    /// Reads `PILOT_OLLAMA_BASE_URL` and `PILOT_MODEL` from the process
    /// environment (including values loaded from a repo-root `.env` at startup).
    fn default() -> Self {
        Self {
            base_url: std::env::var("PILOT_OLLAMA_BASE_URL")
                .unwrap_or_else(|_| DEFAULT_BASE_URL.to_string()),
            model: std::env::var("PILOT_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OllamaClient {
    http: Client,
    config: OllamaConfig,
}

impl OllamaClient {
    pub fn new(config: OllamaConfig) -> Self {
        Self {
            http: Client::new(),
            config,
        }
    }

    pub fn from_env() -> Self {
        Self::new(OllamaConfig::default())
    }

    pub fn default_model(&self) -> &str {
        &self.config.model
    }

    #[allow(dead_code)] // Kept for streaming-only callers / live integration tests.
    pub async fn chat_stream<F>(
        &self,
        model: &str,
        messages: &[ChatMessage],
        mut on_chunk: F,
        mut cancel_rx: oneshot::Receiver<()>,
    ) -> Result<(), InferenceError>
    where
        F: FnMut(String) -> Result<(), InferenceError>,
    {
        let turn = self
            .chat_turn_inner(
                model,
                messages,
                None,
                true,
                &mut cancel_rx,
                Some(&mut on_chunk),
            )
            .await?;

        match turn {
            ModelTurn::Text { content } if content.is_empty() => Err(InferenceError::Empty),
            ModelTurn::Text { .. } | ModelTurn::ToolCalls { .. } => Ok(()),
        }
    }

    async fn chat_turn_inner<F>(
        &self,
        model: &str,
        messages: &[ChatMessage],
        tools: Option<&Value>,
        stream: bool,
        cancel_rx: &mut oneshot::Receiver<()>,
        on_chunk: Option<&mut F>,
    ) -> Result<ModelTurn, InferenceError>
    where
        F: FnMut(String) -> Result<(), InferenceError>,
    {
        let url = format!("{}/api/chat", self.config.base_url.trim_end_matches('/'));

        let body = OllamaChatRequest {
            model: model.to_string(),
            messages: messages.iter().map(OllamaChatMessage::from).collect(),
            stream,
            tools: tools.cloned(),
        };

        let request = self.http.post(&url).json(&body);
        let response = tokio::select! {
            biased;
            _ = &mut *cancel_rx => {
                return Err(InferenceError::Cancelled);
            }
            response = request.send() => {
                match response {
                    Ok(response) => response,
                    Err(error) => return Err(InferenceError::from(error)),
                }
            }
        };

        if !response.status().is_success() {
            let status = response.status();
            let body_text = response.text().await.unwrap_or_else(|_| String::new());
            let detail = if body_text.trim().is_empty() {
                format!("Ollama returned HTTP {status}")
            } else {
                format!("Ollama returned HTTP {status}: {body_text}")
            };

            if status.as_u16() == 404 || body_text.to_lowercase().contains("not found") {
                return Err(InferenceError::Model(detail));
            }

            return Err(InferenceError::Internal(detail));
        }

        if stream {
            self.read_streaming_turn(response, cancel_rx, on_chunk)
                .await
        } else {
            self.read_buffered_turn(response, cancel_rx).await
        }
    }

    async fn read_buffered_turn(
        &self,
        response: reqwest::Response,
        cancel_rx: &mut oneshot::Receiver<()>,
    ) -> Result<ModelTurn, InferenceError> {
        let body = tokio::select! {
            biased;
            _ = &mut *cancel_rx => {
                return Err(InferenceError::Cancelled);
            }
            body = response.text() => {
                match body {
                    Ok(body) => body,
                    Err(error) => return Err(InferenceError::from(error)),
                }
            }
        };

        let parsed: OllamaChatResponse = serde_json::from_str(&body).map_err(|error| {
            InferenceError::Internal(format!("Failed to parse Ollama response: {error}"))
        })?;

        if let Some(error) = parsed.error {
            return Err(map_ollama_error_message(&error));
        }

        let message = parsed.message.ok_or_else(|| {
            InferenceError::Internal("Ollama response missing message".to_string())
        })?;

        turn_from_message(message)
    }

    async fn read_streaming_turn<F>(
        &self,
        response: reqwest::Response,
        cancel_rx: &mut oneshot::Receiver<()>,
        mut on_chunk: Option<&mut F>,
    ) -> Result<ModelTurn, InferenceError>
    where
        F: FnMut(String) -> Result<(), InferenceError>,
    {
        let mut stream = response.bytes_stream();
        let mut buffer = String::new();
        let mut content = String::new();
        let mut tool_calls: Vec<ToolCall> = Vec::new();
        let mut saw_done = false;

        loop {
            tokio::select! {
                biased;

                _ = &mut *cancel_rx => {
                    return Err(InferenceError::Cancelled);
                }

                next = stream.next() => {
                    match next {
                        None => break,
                        Some(Err(error)) => {
                            return Err(InferenceError::from(error));
                        }
                        Some(Ok(bytes)) => {
                            let chunk_text = String::from_utf8_lossy(&bytes);
                            buffer.push_str(&chunk_text);

                            while let Some(newline_at) = buffer.find('\n') {
                                let line = buffer[..newline_at].trim().to_string();
                                buffer.drain(..=newline_at);

                                if line.is_empty() {
                                    continue;
                                }

                                let outcome = process_stream_line(&line, &mut content, &mut tool_calls, on_chunk.as_mut())?;
                                if matches!(outcome, StreamLineOutcome::Done) {
                                    saw_done = true;
                                    break;
                                }
                            }

                            if saw_done {
                                break;
                            }
                        }
                    }
                }
            }
        }

        if !saw_done {
            let trailing = buffer.trim();
            if !trailing.is_empty() {
                let _ = process_stream_line(
                    trailing,
                    &mut content,
                    &mut tool_calls,
                    on_chunk.as_mut(),
                )?;
            }
        }

        // Empty text is returned to the orchestrator (not failed here) so a
        // successful tool loop can still complete when the model skips a finale.
        if tool_calls.is_empty() {
            Ok(ModelTurn::Text { content })
        } else {
            Ok(ModelTurn::ToolCalls {
                content,
                tool_calls,
            })
        }
    }
}

impl ChatBackend for OllamaClient {
    async fn chat_turn(
        &self,
        model: &str,
        messages: &[ChatMessage],
        tools: &Value,
        mut cancel_rx: oneshot::Receiver<()>,
    ) -> Result<ModelTurn, InferenceError> {
        // Non-stream tool turns are more reliable for aggregating tool_calls.
        let mut noop = |_text: String| -> Result<(), InferenceError> { Ok(()) };
        self.chat_turn_inner(
            model,
            messages,
            Some(tools),
            false,
            &mut cancel_rx,
            Some(&mut noop),
        )
        .await
    }
}

#[derive(Debug)]
enum StreamLineOutcome {
    Continue,
    Done,
}

fn process_stream_line<F>(
    line: &str,
    content: &mut String,
    tool_calls: &mut Vec<ToolCall>,
    on_chunk: Option<&mut F>,
) -> Result<StreamLineOutcome, InferenceError>
where
    F: FnMut(String) -> Result<(), InferenceError>,
{
    let parsed: OllamaChatChunk = serde_json::from_str(line).map_err(|error| {
        InferenceError::Internal(format!("Failed to parse Ollama stream chunk: {error}"))
    })?;

    if let Some(error) = parsed.error {
        return Err(map_ollama_error_message(&error));
    }

    if let Some(message) = parsed.message {
        if !message.content.is_empty() {
            content.push_str(&message.content);
            if let Some(callback) = on_chunk {
                callback(message.content)?;
            }
        }
        if let Some(calls) = message.tool_calls {
            for call in calls {
                tool_calls.push(normalize_tool_call(call)?);
            }
        }
    }

    if parsed.done {
        Ok(StreamLineOutcome::Done)
    } else {
        Ok(StreamLineOutcome::Continue)
    }
}

fn turn_from_message(message: OllamaMessageDelta) -> Result<ModelTurn, InferenceError> {
    let tool_calls = match message.tool_calls {
        Some(calls) if !calls.is_empty() => {
            let mut normalized = Vec::with_capacity(calls.len());
            for call in calls {
                normalized.push(normalize_tool_call(call)?);
            }
            Some(normalized)
        }
        _ => None,
    };

    if let Some(tool_calls) = tool_calls {
        Ok(ModelTurn::ToolCalls {
            content: message.content,
            tool_calls,
        })
    } else {
        // Empty content is a valid ModelTurn; the orchestrator / chat_stream
        // decide whether that is an error (no tools) or a successful finale.
        Ok(ModelTurn::Text {
            content: message.content,
        })
    }
}

fn normalize_tool_call(call: OllamaToolCall) -> Result<ToolCall, InferenceError> {
    let function = call
        .function
        .ok_or_else(|| InferenceError::Internal("tool call missing function".to_string()))?;
    let name = function.name.unwrap_or_default();
    if name.trim().is_empty() {
        return Err(InferenceError::Internal(
            "tool call missing function name".to_string(),
        ));
    }

    let arguments = match function.arguments {
        None => Value::Object(serde_json::Map::new()),
        Some(Value::String(raw)) => serde_json::from_str(&raw).unwrap_or(Value::String(raw)),
        Some(other) => other,
    };

    Ok(ToolCall {
        function: ToolCallFunction { name, arguments },
    })
}

fn map_ollama_error_message(message: &str) -> InferenceError {
    let lower = message.to_lowercase();
    if lower.contains("not found") || lower.contains("pull") {
        InferenceError::Model(message.to_string())
    } else {
        InferenceError::Internal(message.to_string())
    }
}

#[derive(Debug, Serialize)]
struct OllamaChatRequest {
    model: String,
    messages: Vec<OllamaChatMessage>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Value>,
}

#[derive(Debug, Serialize)]
struct OllamaChatMessage {
    role: String,
    content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<ToolCall>>,
}

impl From<&ChatMessage> for OllamaChatMessage {
    fn from(message: &ChatMessage) -> Self {
        Self {
            role: message.role.as_ollama_str().to_string(),
            content: message.content.clone(),
            tool_name: message.tool_name.clone(),
            tool_calls: message.tool_calls.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct OllamaChatResponse {
    message: Option<OllamaMessageDelta>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaChatChunk {
    message: Option<OllamaMessageDelta>,
    #[serde(default)]
    done: bool,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaMessageDelta {
    #[serde(default)]
    content: String,
    #[serde(default)]
    tool_calls: Option<Vec<OllamaToolCall>>,
}

#[derive(Debug, Deserialize)]
struct OllamaToolCall {
    function: Option<OllamaToolFunction>,
}

#[derive(Debug, Deserialize)]
struct OllamaToolFunction {
    name: Option<String>,
    arguments: Option<Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inference::ChatRole;

    #[test]
    fn process_stream_line_emits_content() {
        let line = r#"{"message":{"role":"assistant","content":"Hi"},"done":false}"#;
        let mut content = String::new();
        let mut tool_calls = Vec::new();
        let mut chunks = Vec::new();
        let outcome = process_stream_line(
            line,
            &mut content,
            &mut tool_calls,
            Some(&mut |text| {
                chunks.push(text);
                Ok(())
            }),
        )
        .expect("line should parse");

        assert!(matches!(outcome, StreamLineOutcome::Continue));
        assert_eq!(chunks, vec!["Hi".to_string()]);
        assert_eq!(content, "Hi");
    }

    #[test]
    fn process_stream_line_done_without_content() {
        let line = r#"{"message":{"role":"assistant","content":""},"done":true}"#;
        let mut content = String::new();
        let mut tool_calls = Vec::new();
        let mut noop = |_text: String| Ok(());
        let outcome = process_stream_line(line, &mut content, &mut tool_calls, Some(&mut noop))
            .expect("line should parse");
        assert!(matches!(outcome, StreamLineOutcome::Done));
    }

    #[test]
    fn process_stream_line_maps_model_errors() {
        let line = r#"{"error":"model \"missing\" not found, try pulling it first"}"#;
        let mut content = String::new();
        let mut tool_calls = Vec::new();
        let mut noop = |_text: String| Ok(());
        let error =
            process_stream_line(line, &mut content, &mut tool_calls, Some(&mut noop)).unwrap_err();
        assert!(matches!(error, InferenceError::Model(_)));
    }

    #[test]
    fn turn_from_message_parses_tool_calls() {
        let message = OllamaMessageDelta {
            content: String::new(),
            tool_calls: Some(vec![OllamaToolCall {
                function: Some(OllamaToolFunction {
                    name: Some("list_directory".to_string()),
                    arguments: Some(serde_json::json!({"path":"/tmp"})),
                }),
            }]),
        };
        let turn = turn_from_message(message).expect("turn");
        match turn {
            ModelTurn::ToolCalls { tool_calls, .. } => {
                assert_eq!(tool_calls.len(), 1);
                assert_eq!(tool_calls[0].function.name, "list_directory");
            }
            ModelTurn::Text { .. } => panic!("expected tool calls"),
        }
    }

    #[test]
    fn default_config_uses_documented_defaults() {
        let config = OllamaConfig {
            base_url: DEFAULT_BASE_URL.to_string(),
            model: DEFAULT_MODEL.to_string(),
        };
        assert_eq!(config.base_url, "http://127.0.0.1:11434");
        assert_eq!(config.model, "qwen3.5:9b");
    }

    #[test]
    fn chat_role_maps_to_ollama_strings() {
        assert_eq!(ChatRole::User.as_ollama_str(), "user");
        assert_eq!(ChatRole::Assistant.as_ollama_str(), "assistant");
        assert_eq!(ChatRole::System.as_ollama_str(), "system");
        assert_eq!(ChatRole::Tool.as_ollama_str(), "tool");
    }

    #[tokio::test]
    #[ignore = "requires local Ollama with the default model"]
    async fn live_ollama_streams_content() {
        let client = OllamaClient::from_env();
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        let mut chunks = Vec::new();

        client
            .chat_stream(
                client.default_model(),
                &[ChatMessage::user("Reply with exactly the word: hello")],
                |text| {
                    chunks.push(text);
                    Ok(())
                },
                cancel_rx,
            )
            .await
            .expect("live Ollama stream should succeed");

        let combined = chunks.join("");
        assert!(
            combined.to_lowercase().contains("hello"),
            "expected hello in streamed content, got {combined:?}"
        );
    }
}
