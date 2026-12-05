use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::{AiError, AiProvider, ChatMessage, ChatStreamResult, Role, ToolCall, ToolDef, map_status_error};

pub struct OpenAiProvider {
    client: Client,
    api_key: String,
    base_url: String,
    model: String,
}

impl OpenAiProvider {
    pub fn new(api_key: String, base_url: String, model: String) -> Self {
        Self {
            client: crate::http_client(),
            api_key,
            base_url,
            model,
        }
    }

    fn build_messages(messages: &[ChatMessage]) -> Vec<Value> {
        messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    Role::System => "system",
                    Role::User => "user",
                    Role::Assistant => "assistant",
                    Role::Tool => "tool",
                };
                let mut msg = json!({ "role": role, "content": m.content });
                // 思考模式模型要求历史 assistant 消息回传推理内容。
                // 字段必须存在（即使为空字符串），否则 DeepSeek 返回 400。
                if role == "assistant" {
                    if let Some(ref rc) = m.reasoning_content {
                        msg["reasoning_content"] = json!(rc);
                    }
                }
                if let Some(ref tool_calls) = m.tool_calls {
                    msg["tool_calls"] = serde_json::to_value(tool_calls.iter().map(|tc| {
                        json!({
                            "id": tc.id,
                            "type": "function",
                            "function": { "name": tc.name, "arguments": tc.arguments }
                        })
                    }).collect::<Vec<_>>()).unwrap_or_default();
                }
                if let Some(ref call_id) = m.tool_call_id {
                    msg["tool_call_id"] = json!(call_id);
                }
                msg
            })
            .collect()
    }

    fn request_url(&self) -> String {
        format!(
            "{}/chat/completions",
            self.base_url.trim_end_matches('/')
        )
    }

    /// 发送一次请求（不重试），把可重试的错误交给上层 `retry_attempt`。
    async fn send_once(&self, body: &Value) -> Result<reqwest::Response, crate::AttemptError> {
        let response = build_request(&self.client, &self.request_url(), &self.api_key, body)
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
        let mut saw_finish_reason = false;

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
                let data = data.trim();
                if data == "[DONE]" {
                    return Ok(());
                }
                let Ok(parsed) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                if let Some(error) = crate::stream_error(&parsed) {
                    return Err(AiError::ProviderError(error).into());
                }
                let Some(choice) = parsed.get("choices").and_then(|c| c.get(0)) else {
                    continue;
                };
                if choice
                    .get("finish_reason")
                    .is_some_and(|value| !value.is_null())
                {
                    saw_finish_reason = true;
                }
                if let Some(delta) = choice
                    .get("delta")
                    .and_then(|d| d.get("content"))
                    .and_then(|c| c.as_str())
                {
                    // 空片段不算已产出文本，不影响重试
                    if !delta.is_empty() {
                        let _ = tx.send(delta.to_string());
                        emitted = true;
                    }
                }
            }
        }

        // 对端在终止标记前关闭：半截回答不能当成功返回
        if !saw_finish_reason {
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

        // tool_calls 累积器：按 index 分组
        let mut tool_calls_map: std::collections::BTreeMap<usize, (String, String, String)> =
            std::collections::BTreeMap::new();
        // 思考模式模型的推理内容累积
        let mut reasoning = String::new();

        let mut stream = response.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        let mut emitted = false;
        let mut saw_done = false;
        let mut saw_finish_reason = false;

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
                let data = data.trim();
                if data == "[DONE]" {
                    // 不能只 break 内层循环，否则会继续等流直到读超时
                    saw_done = true;
                    break 'stream;
                }
                let Ok(parsed) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                if let Some(error) = crate::stream_error(&parsed) {
                    return Err(AiError::ProviderError(error).into());
                }
                let Some(choice) = parsed.get("choices").and_then(|c| c.get(0)) else {
                    continue;
                };
                if choice
                    .get("finish_reason")
                    .is_some_and(|value| !value.is_null())
                {
                    // finish_reason == "tool_calls" 也是正常终止
                    saw_finish_reason = true;
                }
                let Some(delta) = choice.get("delta") else {
                    continue;
                };
                // 处理文本内容
                if let Some(content) = delta.get("content").and_then(|c| c.as_str()) {
                    // 空片段不算已产出文本，不影响重试
                    if !content.is_empty() {
                        let _ = tx.send(content.to_string());
                        emitted = true;
                    }
                }
                // 思考模式：累积 reasoning_content（不回显给用户）
                if let Some(rc) = delta.get("reasoning_content").and_then(|c| c.as_str()) {
                    reasoning.push_str(rc);
                }
                // 处理 tool_calls 增量
                if let Some(tool_calls) = delta.get("tool_calls").and_then(|tc| tc.as_array()) {
                    for tc in tool_calls {
                        let index = tc
                            .get("index")
                            .and_then(|i| i.as_u64())
                            .unwrap_or(0) as usize;
                        let entry = tool_calls_map.entry(index).or_default();
                        if let Some(id) = tc.get("id").and_then(|i| i.as_str()) {
                            entry.0 = id.to_string();
                        }
                        if let Some(name) = tc
                            .get("function")
                            .and_then(|f| f.get("name"))
                            .and_then(|n| n.as_str())
                        {
                            entry.1 = name.to_string();
                        }
                        if let Some(args) = tc
                            .get("function")
                            .and_then(|f| f.get("arguments"))
                            .and_then(|a| a.as_str())
                        {
                            entry.2.push_str(args);
                        }
                    }
                }
            }
        }

        // 对端在 [DONE]/finish_reason 之前关闭：不能把半截结果当成功
        if !saw_done && !saw_finish_reason {
            return Err(crate::stream_incomplete_error().into());
        }

        let tool_calls = tool_calls_map
            .into_values()
            .filter(|(id, name, _)| !id.is_empty() && !name.is_empty())
            .map(|(id, name, arguments)| ToolCall {
                id,
                name,
                arguments,
            })
            .collect();

        Ok(ChatStreamResult {
            tool_calls,
            reasoning_content: reasoning,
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
        json.get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(|c| c.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| AiError::InvalidResponse("missing content in response".into()).into())
    }
}

/// 通用的请求构建：设置 Authorization 和 Content-Type
fn build_request(
    client: &Client,
    url: &str,
    api_key: &str,
    body: &Value,
) -> reqwest::RequestBuilder {
    client
        .post(url)
        .header("Authorization", format!("Bearer {}", api_key))
        .header("Content-Type", "application/json")
        .json(body)
}

#[async_trait]
impl AiProvider for OpenAiProvider {
    async fn chat_stream(
        &self,
        messages: Vec<ChatMessage>,
        tx: mpsc::UnboundedSender<String>,
    ) -> Result<(), AiError> {
        let body = json!({
            "model": self.model,
            "messages": Self::build_messages(&messages),
            "stream": true,
        });

        crate::retry_attempt(|| self.stream_once(&body, &tx)).await
    }

    async fn chat(&self, messages: Vec<ChatMessage>) -> Result<String, AiError> {
        let body = json!({
            "model": self.model,
            "messages": Self::build_messages(&messages),
            "stream": false,
        });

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
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters
                    }
                })
            })
            .collect();

        let body = json!({
            "model": self.model,
            "messages": Self::build_messages(&messages),
            "tools": tools_json,
            "stream": true,
        });

        crate::retry_attempt(|| self.stream_with_tools_once(&body, &tx)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;
    use serde_json::json;

    fn make_provider(base_url: &str) -> OpenAiProvider {
        OpenAiProvider::new("test-key".into(), base_url.into(), "gpt-4o".into())
    }

    #[test]
    fn build_messages_converts_roles() {
        let messages = vec![
            ChatMessage::new(Role::System, "You are helpful.",),
            ChatMessage::new(Role::User, "Hello",),
            ChatMessage::new(Role::Assistant, "Hi!",),
        ];
        let result = OpenAiProvider::build_messages(&messages);
        assert_eq!(result.len(), 3);
        assert_eq!(result[0]["role"], "system");
        assert_eq!(result[0]["content"], "You are helpful.");
        assert_eq!(result[1]["role"], "user");
        assert_eq!(result[1]["content"], "Hello");
        assert_eq!(result[2]["role"], "assistant");
        assert_eq!(result[2]["content"], "Hi!");
    }

    #[test]
    fn build_messages_empty() {
        let result = OpenAiProvider::build_messages(&[]);
        assert!(result.is_empty());
    }

    #[test]
    fn request_url_strips_trailing_slash() {
        let p = make_provider("https://api.openai.com/v1/");
        assert_eq!(p.request_url(), "https://api.openai.com/v1/chat/completions");
    }

    #[test]
    fn request_url_no_trailing_slash() {
        let p = make_provider("https://api.openai.com/v1");
        assert_eq!(p.request_url(), "https://api.openai.com/v1/chat/completions");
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
        // 构建包含多个 SSE data 行的 mock 响应
        let sse_body = "\
data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"content\":\" world\"}}]}\n\n\
data: [DONE]\n\n";

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/chat/completions")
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
    async fn chat_stream_missing_done_returns_invalid_response() {
        // 对端在 [DONE]/finish_reason 之前关闭：不能把半截回答当成功
        let sse_body = "data: {\"choices\":[{\"delta\":{\"content\":\"half\"}}]}\n\n";

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/chat/completions")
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
    async fn chat_stream_finish_reason_is_valid_terminator() {
        // 没有 [DONE]，但见过 finish_reason 也算正常结束
        let sse_body = "data: {\"choices\":[{\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\n";

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/chat/completions")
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
    async fn chat_stream_with_tools_accepts_tool_calls_finish_reason() {
        // 工具调用轮次：finish_reason == "tool_calls" 且没有 [DONE]，仍然算正常终止
        let sse_body = "\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"list_tables\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n";

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/chat/completions")
            .with_status(200)
            .with_header("content-type", "text/event-stream")
            .with_body(sse_body)
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let (tx, _rx) = mpsc::unbounded_channel();

        let result = provider
            .chat_stream_with_tools(vec![ChatMessage::new(Role::User, "Hi",)], vec![], tx)
            .await
            .unwrap();

        assert_eq!(result.tool_calls.len(), 1);
        assert_eq!(result.tool_calls[0].name, "list_tables");
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn chat_retries_after_rate_limit() {
        let mut server = mockito::Server::new_async().await;
        let rate_limited = server
            .mock("POST", "/chat/completions")
            .with_status(429)
            .with_body("rate limited")
            .expect(1)
            .create_async()
            .await;
        let ok = server
            .mock("POST", "/chat/completions")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(json!({ "choices": [{ "message": { "content": "recovered" } }] }).to_string())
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
    async fn chat_stream_retries_after_rate_limit_before_output() {
        let mut server = mockito::Server::new_async().await;
        let rate_limited = server
            .mock("POST", "/chat/completions")
            .with_status(429)
            .with_body("rate limited")
            .expect(1)
            .create_async()
            .await;
        let ok = server
            .mock("POST", "/chat/completions")
            .with_status(200)
            .with_header("content-type", "text/event-stream")
            .with_body("data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n")
            .expect(1)
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let result = provider
            .chat_stream(vec![ChatMessage::new(Role::User, "Hi",)], tx)
            .await;

        assert!(result.is_ok());
        assert_eq!(rx.recv().await.as_deref(), Some("ok"));
        rate_limited.assert_async().await;
        ok.assert_async().await;
    }

    #[tokio::test]
    async fn chat_returns_content() {
        let response_body = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "I am fine, thanks!"
                }
            }]
        });

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/chat/completions")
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
            .mock("POST", "/chat/completions")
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
            .mock("POST", "/chat/completions")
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

    #[tokio::test]
    async fn chat_missing_content_returns_invalid_response() {
        let bad_body = json!({ "choices": [{}] });

        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/chat/completions")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(bad_body.to_string())
            .create_async()
            .await;

        let provider = make_provider(&server.url());
        let result = provider
            .chat(vec![ChatMessage::new(Role::User, "test",)])
            .await;

        assert!(matches!(result.unwrap_err(), AiError::InvalidResponse(_)));
        mock.assert_async().await;
    }
}
