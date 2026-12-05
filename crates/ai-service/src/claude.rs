use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::{AiError, AiProvider, ChatMessage, ChatStreamResult, Role, ToolCall, ToolDef, map_status_error};

pub struct ClaudeProvider {
    client: Client,
    api_key: String,
    base_url: String,
    model: String,
}

impl ClaudeProvider {
    pub fn new(api_key: String, base_url: String, model: String) -> Self {
        Self {
            client: crate::http_client(),
            api_key,
            base_url,
            model,
        }
    }

    fn request_url(&self) -> String {
        format!(
            "{}/v1/messages",
            self.base_url.trim_end_matches('/')
        )
    }

    fn build_request_body(messages: &[ChatMessage]) -> Value {
        let mut system = String::new();
        let mut api_messages: Vec<Value> = Vec::new();

        for msg in messages {
            match msg.role {
                Role::System => {
                    if !system.is_empty() {
                        system.push('\n');
                    }
                    system.push_str(&msg.content);
                }
                Role::User => {
                    api_messages.push(json!({ "role": "user", "content": msg.content }));
                }
                Role::Assistant => {
                    if let Some(ref tool_calls) = msg.tool_calls {
                        // 包含 tool_use 的 assistant 消息
                        let mut content: Vec<Value> = Vec::new();
                        if !msg.content.is_empty() {
                            content.push(json!({ "type": "text", "text": msg.content }));
                        }
                        for tc in tool_calls {
                            let input: Value = serde_json::from_str(&tc.arguments)
                                .unwrap_or(serde_json::json!({}));
                            content.push(json!({
                                "type": "tool_use",
                                "id": tc.id,
                                "name": tc.name,
                                "input": input
                            }));
                        }
                        api_messages.push(json!({ "role": "assistant", "content": content }));
                    } else {
                        api_messages.push(json!({ "role": "assistant", "content": msg.content }));
                    }
                }
                Role::Tool => {
                    // 工具结果作为 user 消息的 tool_result 内容块
                    let call_id = msg.tool_call_id.as_deref().unwrap_or("");
                    api_messages.push(json!({
                        "role": "user",
                        "content": [{
                            "type": "tool_result",
                            "tool_use_id": call_id,
                            "content": msg.content
                        }]
                    }));
                }
            }
        }

        let mut body = json!({
            "model": "",
            "max_tokens": 8192,
            "messages": api_messages,
            "stream": true,
        });

        if !system.is_empty() {
            body["system"] = json!(system);
        }

        body
    }

    /// 发送一次请求（不重试），把可重试的错误交给上层 `retry_attempt`。
    async fn send_once(&self, body: &Value) -> Result<reqwest::Response, crate::AttemptError> {
        let response = self
            .client
            .post(&self.request_url())
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .header("Content-Type", "application/json")
            .json(body)
            .send()
            .await
            .map_err(|e| {
                crate::AttemptError::new(
                    AiError::NetworkError(e.to_string()),
                    crate::is_retryable_transport_error(&e),
                )
            })?;

        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let text = response.text().await.unwrap_or_default();
        Err(crate::AttemptError::new(
            map_status_error(status, text),
            crate::is_retryable_status(status),
        ))
    }

    /// 单次流式尝试：发送并解析到流结束。
    ///
    /// 返回的错误携带"是否已输出文本"，上层据此决定能否重试。
    async fn stream_once(
        &self,
        body: &Value,
        tx: &mpsc::UnboundedSender<String>,
    ) -> Result<(), crate::AttemptError> {
        let response = self.send_once(body).await?;
        let mut stream = response.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        let mut emitted = false;
        let mut saw_stop_reason = false;

        while let Some(chunk_result) = stream.next().await {
            let chunk = chunk_result.map_err(|e| crate::AttemptError {
                emitted,
                ..crate::AttemptError::new(
                    AiError::NetworkError(e.to_string()),
                    crate::is_retryable_transport_error(&e),
                )
            })?;
            buffer.extend_from_slice(&chunk);

            for line in crate::take_sse_lines(&mut buffer)? {
                let Some(data) = line.trim().strip_prefix("data:") else {
                    continue;
                };
                let Ok(parsed) = serde_json::from_str::<Value>(data.trim()) else {
                    continue;
                };
                if let Some(error) = crate::stream_error(&parsed) {
                    return Err(AiError::ProviderError(error).into());
                }
                match parsed.get("type").and_then(|t| t.as_str()).unwrap_or("") {
                    "content_block_delta" => {
                        if let Some(text) = parsed
                            .get("delta")
                            .and_then(|d| d.get("text"))
                            .and_then(|t| t.as_str())
                        {
                            // 空片段不算已产出文本，不影响重试
                            if !text.is_empty() {
                                let _ = tx.send(text.to_string());
                                emitted = true;
                            }
                        }
                    }
                    "message_delta" => {
                        if parsed
                            .get("delta")
                            .and_then(|d| d.get("stop_reason"))
                            .is_some_and(|value| !value.is_null())
                        {
                            saw_stop_reason = true;
                        }
                    }
                    "message_stop" => return Ok(()),
                    _ => {}
                }
            }
        }

        // 对端在 message_stop / stop_reason 之前关闭：半截回答不能当成功返回
        if !saw_stop_reason {
            return Err(crate::stream_incomplete_error().into());
        }
        Ok(())
    }

    /// 单次带工具的流式尝试。
    async fn stream_with_tools_once(
        &self,
        body: &Value,
        tx: &mpsc::UnboundedSender<String>,
    ) -> Result<ChatStreamResult, crate::AttemptError> {
        let response = self.send_once(body).await?;

        // 当前正在累积的 tool_use 块
        struct ActiveToolUse {
            id: String,
            name: String,
            arguments: String,
        }

        let mut active_tool: Option<ActiveToolUse> = None;
        let mut completed_tools: Vec<ToolCall> = Vec::new();

        let mut stream = response.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        let mut emitted = false;
        let mut saw_message_stop = false;
        let mut saw_stop_reason = false;

        'stream: while let Some(chunk_result) = stream.next().await {
            let chunk = chunk_result.map_err(|e| crate::AttemptError {
                emitted,
                ..crate::AttemptError::new(
                    AiError::NetworkError(e.to_string()),
                    crate::is_retryable_transport_error(&e),
                )
            })?;
            buffer.extend_from_slice(&chunk);

            for line in crate::take_sse_lines(&mut buffer)? {
                let Some(data) = line.trim().strip_prefix("data:") else {
                    continue;
                };
                let Ok(parsed) = serde_json::from_str::<Value>(data.trim()) else {
                    continue;
                };
                if let Some(error) = crate::stream_error(&parsed) {
                    return Err(AiError::ProviderError(error).into());
                }
                let event_type = parsed.get("type").and_then(|t| t.as_str()).unwrap_or("");
                match event_type {
                    "content_block_start" => {
                        if let Some(block) = parsed.get("content_block") {
                            let block_type =
                                block.get("type").and_then(|t| t.as_str()).unwrap_or("");
                            if block_type == "tool_use" {
                                active_tool = Some(ActiveToolUse {
                                    id: block
                                        .get("id")
                                        .and_then(|i| i.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                    name: block
                                        .get("name")
                                        .and_then(|n| n.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                    arguments: String::new(),
                                });
                            }
                        }
                    }
                    "content_block_delta" => {
                        if let Some(delta) = parsed.get("delta") {
                            let delta_type =
                                delta.get("type").and_then(|t| t.as_str()).unwrap_or("");
                            match delta_type {
                                "text_delta" => {
                                    if let Some(text) =
                                        delta.get("text").and_then(|t| t.as_str())
                                    {
                                        // 空片段不算已产出文本，不影响重试
                                        if !text.is_empty() {
                                            let _ = tx.send(text.to_string());
                                            emitted = true;
                                        }
                                    }
                                }
                                "input_json_delta" => {
                                    if let Some(partial) = delta
                                        .get("partial_json")
                                        .and_then(|p| p.as_str())
                                    {
                                        if let Some(ref mut tool) = active_tool {
                                            tool.arguments.push_str(partial);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    "content_block_stop" => {
                        if let Some(tool) = active_tool.take() {
                            completed_tools.push(ToolCall {
                                id: tool.id,
                                name: tool.name,
                                arguments: tool.arguments,
                            });
                        }
                    }
                    "message_delta" => {
                        if parsed
                            .get("delta")
                            .and_then(|d| d.get("stop_reason"))
                            .is_some_and(|value| !value.is_null())
                        {
                            saw_stop_reason = true;
                        }
                    }
                    "message_stop" => {
                        saw_message_stop = true;
                        break 'stream;
                    }
                    _ => {}
                }
            }
        }

        // 对端在 message_stop / stop_reason 之前关闭：不能把半截结果当成功
        if !saw_message_stop && !saw_stop_reason {
            return Err(crate::stream_incomplete_error().into());
        }

        Ok(ChatStreamResult {
            tool_calls: completed_tools,
            reasoning_content: String::new(),
        })
    }

    /// 单次非流式请求。
    async fn chat_once(&self, body: &Value) -> Result<String, crate::AttemptError> {
        let response = self.send_once(body).await?;

        let json: Value = response
            .json()
            .await
            .map_err(|e| AiError::InvalidResponse(e.to_string()))?;

        if let Some(error) = crate::stream_error(&json) {
            return Err(AiError::ProviderError(error).into());
        }
        json.get("content")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|block| block.get("text"))
            .and_then(|t| t.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| AiError::InvalidResponse("missing content in response".into()).into())
    }
}

#[async_trait]
impl AiProvider for ClaudeProvider {
    async fn chat_stream(
        &self,
        messages: Vec<ChatMessage>,
        tx: mpsc::UnboundedSender<String>,
    ) -> Result<(), AiError> {
        let mut body = Self::build_request_body(&messages);
        body["model"] = json!(self.model);

        crate::retry_attempt(|| self.stream_once(&body, &tx)).await
    }

    async fn chat(&self, messages: Vec<ChatMessage>) -> Result<String, AiError> {
        let mut body = Self::build_request_body(&messages);
        body["model"] = json!(self.model);
        body["stream"] = json!(false);

        crate::retry_attempt(|| self.chat_once(&body)).await
    }

    async fn chat_stream_with_tools(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDef>,
        tx: mpsc::UnboundedSender<String>,
    ) -> Result<ChatStreamResult, AiError> {
        let tools_json: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters
                })
            })
            .collect();

        let mut body = Self::build_request_body(&messages);
        body["model"] = json!(self.model);
        body["tools"] = json!(tools_json);

        crate::retry_attempt(|| self.stream_with_tools_once(&body, &tx)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;
    use serde_json::json;

    fn make_provider(base_url: &str) -> ClaudeProvider {
        ClaudeProvider::new("test-key".into(), base_url.into(), "claude-sonnet-5".into())
    }

    #[test]
    fn build_request_body_separates_system() {
        let messages = vec![
            ChatMessage::new(Role::System, "You are helpful.",),
            ChatMessage::new(Role::User, "Hello",),
            ChatMessage::new(Role::Assistant, "Hi!",),
        ];
        let body = ClaudeProvider::build_request_body(&messages);
        assert_eq!(body["system"], "You are helpful.");
        let msgs = body["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["role"], "user");
        assert_eq!(msgs[0]["content"], "Hello");
        assert_eq!(msgs[1]["role"], "assistant");
        assert_eq!(msgs[1]["content"], "Hi!");
    }

    #[test]
    fn build_request_body_no_system_field_when_absent() {
        let messages = vec![ChatMessage::new(Role::User, "Hi",)];
        let body = ClaudeProvider::build_request_body(&messages);
        assert!(body.get("system").is_none());
    }

    #[test]
    fn build_request_body_multiple_system_messages_concatenated() {
        let messages = vec![
            ChatMessage::new(Role::System, "First instruction.",),
            ChatMessage::new(Role::System, "Second instruction.",),
            ChatMessage::new(Role::User, "Go",),
        ];
        let body = ClaudeProvider::build_request_body(&messages);
        assert_eq!(body["system"], "First instruction.\nSecond instruction.");
        let msgs = body["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["role"], "user");
    }

    #[test]
    fn build_request_body_uses_max_tokens() {
        let messages = vec![ChatMessage::new(Role::User, "Hi",)];
        let body = ClaudeProvider::build_request_body(&messages);
        assert_eq!(body["max_tokens"], 8192);
        assert!(body.get("max_completion_tokens").is_none());
    }

    #[test]
    fn request_url_strips_trailing_slash() {
        let p = make_provider("https://api.anthropic.com/");
        assert_eq!(p.request_url(), "https://api.anthropic.com/v1/messages");
    }

    #[test]
    fn request_url_no_trailing_slash() {
        let p = make_provider("https://api.anthropic.com");
        assert_eq!(p.request_url(), "https://api.anthropic.com/v1/messages");
    }

    #[test]
    fn map_status_auth_error() {
        let err = map_status_error(StatusCode::UNAUTHORIZED, "unauthorized".into());
        assert!(matches!(err, AiError::AuthError));
    }

    #[test]
    fn map_status_rate_limit() {
        let err = map_status_error(StatusCode::TOO_MANY_REQUESTS, "rate limited".into());
        assert!(matches!(err, AiError::RateLimitExceeded));
    }

    #[test]
    fn map_status_server_error() {
        let err = map_status_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal error".into(),
        );
        assert!(matches!(err, AiError::ProviderError(_)));
    }

    #[tokio::test]
    async fn chat_stream_sends_chunks() {
        let sse_body = "\
event: message_start\ndata: {\"type\":\"message_start\",\"message\":{}}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello\"}}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\" world\"}}\n\n\
event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/messages")
            .with_status(200)
            .with_header("content-type", "text/event-stream")
            .with_body(sse_body)
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let (tx, mut rx) = mpsc::unbounded_channel();

        let result = provider
            .chat_stream(
                vec![ChatMessage::new(Role::User, "Hi",)],
                tx,
            )
            .await;

        assert!(result.is_ok());
        let mut chunks = Vec::new();
        while let Some(chunk) = rx.recv().await {
            chunks.push(chunk);
        }
        assert_eq!(chunks, vec!["Hello", " world"]);
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn chat_stream_missing_message_stop_returns_invalid_response() {
        // 对端在 message_stop / stop_reason 之前关闭：不能把半截回答当成功
        let sse_body = "\
event: message_start\ndata: {\"type\":\"message_start\",\"message\":{}}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"half\"}}\n\n";

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/messages")
            .with_status(200)
            .with_header("content-type", "text/event-stream")
            .with_body(sse_body)
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let (tx, _rx) = mpsc::unbounded_channel();

        let result = provider
            .chat_stream(vec![ChatMessage::new(Role::User, "Hi",)], tx)
            .await;

        assert!(matches!(result.unwrap_err(), AiError::InvalidResponse(_)));
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn chat_stream_accepts_message_delta_stop_reason() {
        // 没有 message_stop，但 message_delta 带 stop_reason 也算正常结束
        let sse_body = "\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"done\"}}\n\n\
event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n";

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/messages")
            .with_status(200)
            .with_header("content-type", "text/event-stream")
            .with_body(sse_body)
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let (tx, mut rx) = mpsc::unbounded_channel();

        let result = provider
            .chat_stream(vec![ChatMessage::new(Role::User, "Hi",)], tx)
            .await;

        assert!(result.is_ok());
        assert_eq!(rx.recv().await.as_deref(), Some("done"));
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn chat_retries_after_rate_limit() {
        let mut server = mockito::Server::new_async().await;
        let rate_limited = server
            .mock("POST", "/v1/messages")
            .with_status(429)
            .with_body("rate limited")
            .expect(1)
            .create_async()
            .await;
        let ok = server
            .mock("POST", "/v1/messages")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(json!({ "content": [{ "type": "text", "text": "recovered" }] }).to_string())
            .expect(1)
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let result = provider
            .chat(vec![ChatMessage::new(Role::User, "test",)])
            .await;

        assert_eq!(result.unwrap(), "recovered");
        rate_limited.assert_async().await;
        ok.assert_async().await;
    }

    #[tokio::test]
    async fn chat_returns_content() {
        let response_body = json!({
            "content": [{
                "type": "text",
                "text": "I am fine, thanks!"
            }]
        });

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/messages")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(response_body.to_string())
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let result = provider
            .chat(vec![ChatMessage::new(Role::User, "How are you?",)])
            .await;

        assert_eq!(result.unwrap(), "I am fine, thanks!");
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn chat_auth_error() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/messages")
            .with_status(401)
            .with_body("unauthorized")
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let result = provider
            .chat(vec![ChatMessage::new(Role::User, "test",)])
            .await;

        assert!(matches!(result.unwrap_err(), AiError::AuthError));
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn chat_rate_limit() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/messages")
            .with_status(429)
            .with_body("rate limited")
            // 429 会重试两次，共请求 3 次
            .expect(3)
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let result = provider
            .chat(vec![ChatMessage::new(Role::User, "test",)])
            .await;

        assert!(matches!(result.unwrap_err(), AiError::RateLimitExceeded));
        mock.assert_async().await;
    }
}
