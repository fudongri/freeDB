pub mod claude;
pub mod config;
pub mod openai;
pub mod prompt;
pub mod tools;

use std::fmt;

use tokio::sync::mpsc;

/// 工具定义 — 注册给 AI 的可调用工具
#[derive(Debug, Clone, serde::Serialize)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// AI 请求调用的工具
#[derive(Debug, Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// 流式结果：文本片段由调用方通过 channel 直接接收；本结构携带结构化返回
#[derive(Debug, Clone, Default)]
pub struct ChatStreamResult {
    pub tool_calls: Vec<ToolCall>,
    /// 思考模式模型的推理内容（OpenAI 兼容 thinking 模型），需要在下一轮回传
    pub reasoning_content: String,
}

/// 一次完整对话的结果
#[derive(Debug, Clone)]
pub struct ChatResponse {
    pub text: String,
    /// 思考模式模型的推理内容，需在下一轮回传
    pub reasoning_content: String,
}

impl ChatResponse {
    pub fn empty() -> Self {
        Self {
            text: String::new(),
            reasoning_content: String::new(),
        }
    }
}

/// 工具执行器 trait — 由 app 层实现，传入 chat_with_tools
#[async_trait::async_trait]
pub trait ToolExecutor: Send + Sync {
    async fn execute(&self, name: &str, arguments: &str) -> String;
}

/// 为闭包实现 ToolExecutor
#[async_trait::async_trait]
impl<F, Fut> ToolExecutor for F
where
    F: Fn(String, String) -> Fut + Send + Sync,
    Fut: std::future::Future<Output = String> + Send,
{
    async fn execute(&self, name: &str, arguments: &str) -> String {
        (self)(name.to_string(), arguments.to_string()).await
    }
}

/// 将 HTTP 状态码映射为 AiError
pub fn map_status_error(status: reqwest::StatusCode, body: String) -> AiError {
    if status == reqwest::StatusCode::UNAUTHORIZED {
        AiError::AuthError
    } else if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        AiError::RateLimitExceeded
    } else {
        AiError::ProviderError(format!("HTTP {}: {}", status, body))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

impl Default for Role {
    fn default() -> Self {
        Role::User
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
    pub tool_calls: Option<Vec<ToolCall>>,
    pub tool_call_id: Option<String>,
    /// 思考模式模型的推理内容（OpenAI 兼容 thinking 模型），下一轮需原样回传
    pub reasoning_content: Option<String>,
}

impl ChatMessage {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            ..Default::default()
        }
    }

    pub fn tool_result(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: Role::Tool,
            content: content.into(),
            tool_call_id: Some(call_id.into()),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiError {
    NetworkError(String),
    AuthError,
    RateLimitExceeded,
    InvalidResponse(String),
    ProviderError(String),
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiError::NetworkError(e) => write!(f, "{}", i18n::tr!("网络错误: {}", e)),
            AiError::AuthError => write!(f, "{}", i18n::tr!("API Key 无效或权限不足")),
            AiError::RateLimitExceeded => write!(f, "{}", i18n::tr!("请求频率超限，请稍后重试")),
            AiError::InvalidResponse(e) => write!(f, "{}", i18n::tr!("响应解析失败: {}", e)),
            AiError::ProviderError(e) => write!(f, "{}", i18n::tr!("AI 服务错误: {}", e)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AiProviderKind {
    OpenAI {
        /// API Key 只存加密库；序列化时跳过，避免随配置明文落盘。
        #[serde(default, skip_serializing)]
        api_key: String,
        base_url: String,
        model: String,
    },
    Claude {
        /// API Key 只存加密库；序列化时跳过，避免随配置明文落盘。
        #[serde(default, skip_serializing)]
        api_key: String,
        base_url: String,
        model: String,
    },
}

/// SSE 未换行缓冲的上限。长时间收不到换行时不能无限积压，否则内存会被撑爆。
pub(crate) const MAX_SSE_BUFFER_BYTES: usize = 8 * 1024 * 1024;

/// 从 SSE 字节缓冲中切出所有完整行。
///
/// 不能对每个 TCP 包单独 `from_utf8_lossy`：一个汉字/emoji 可能跨包，
/// 断点两侧会被替换成 U+FFFD，长中文回答会稳定出现乱码。
/// 剩余的半行超过 [`MAX_SSE_BUFFER_BYTES`] 时直接报错，避免缓冲无界增长。
pub(crate) fn take_sse_lines(buffer: &mut Vec<u8>) -> Result<Vec<String>, AiError> {
    let mut lines = Vec::new();
    while let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
        let mut line: Vec<u8> = buffer.drain(..=position).collect();
        line.pop(); // 去掉 \n
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        lines.push(String::from_utf8_lossy(&line).into_owned());
    }
    if buffer.len() > MAX_SSE_BUFFER_BYTES {
        return Err(AiError::InvalidResponse(
            i18n::tr!("SSE 数据流缓冲区超过 8 MiB 上限，连接可能异常").to_string(),
        ));
    }
    Ok(lines)
}

/// 流在终止标记之前结束：半截回答不能当成功返回。
pub(crate) fn stream_incomplete_error() -> AiError {
    AiError::InvalidResponse(i18n::tr!("网络流意外中断，回答可能不完整").to_string())
}

/// 需要重试的 HTTP 状态：限流与网关/上游临时故障。
pub(crate) fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 502 | 503 | 504)
}

/// 传输层错误（连接失败、超时、连接被重置）值得重试。
pub(crate) fn is_retryable_transport_error(error: &reqwest::Error) -> bool {
    error.is_connect() || error.is_timeout() || error.is_request() || error.is_body()
}

/// 单次请求尝试的失败信息。
pub(crate) struct AttemptError {
    pub(crate) error: AiError,
    /// 是否可重试，由错误产生处判定（传输错误或 429/502/503/504）
    pub(crate) retryable: bool,
    /// 本次尝试是否已通过 tx 输出过文本；输出过就不能重试，否则会重复内容
    pub(crate) emitted: bool,
}

impl AttemptError {
    pub(crate) fn new(error: AiError, retryable: bool) -> Self {
        Self {
            error,
            retryable,
            emitted: false,
        }
    }
}

/// 非重试类错误（解析失败、流被截断）直接用 `?` 转换。
impl From<AiError> for AttemptError {
    fn from(error: AiError) -> Self {
        Self::new(error, false)
    }
}

/// 可重试请求的最大重试次数（总尝试次数 = 1 + MAX_RETRIES）。
const MAX_RETRIES: usize = 2;

/// 指数退避：500ms、1500ms。
fn retry_delay(retried: usize) -> std::time::Duration {
    const BACKOFF_MILLIS: [u64; MAX_RETRIES] = [500, 1500];
    std::time::Duration::from_millis(BACKOFF_MILLIS[retried])
}

/// 执行一次可能失败的请求，失败时按需重试。
///
/// 流式请求一旦向调用方输出过文本就不能重试，否则会重复发送内容。
pub(crate) async fn retry_attempt<F, Fut, T>(mut attempt: F) -> Result<T, AiError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, AttemptError>>,
{
    let mut retried = 0;
    loop {
        match attempt().await {
            Ok(value) => return Ok(value),
            Err(failure) => {
                if failure.emitted || !failure.retryable || retried >= MAX_RETRIES {
                    return Err(failure.error);
                }
                tokio::time::sleep(retry_delay(retried)).await;
                retried += 1;
            }
        }
    }
}

/// 提取 SSE 流内错误事件（HTTP 200 + `{"error": {...}}`，部分上游用它表示过载/限流）。
pub(crate) fn stream_error(parsed: &serde_json::Value) -> Option<String> {
    let error = parsed.get("error")?;
    // 部分兼容实现会在正常分片里带 `"error": null`
    if error.is_null() || !error.is_object() {
        return None;
    }
    let kind = error
        .get("type")
        .and_then(|value| value.as_str())
        .unwrap_or("error");
    let message = error
        .get("message")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    if message.is_empty() {
        Some(kind.to_string())
    } else {
        Some(format!("{kind}: {message}"))
    }
}

/// 统一的 HTTP 客户端（进程级单例）：复用连接池与 TLS 会话。
///
/// 连接超时 15s，整体超时 600s：思考型模型的长回答可能超过 3 分钟，
/// 超时值太小会把正常输出拦腰截断；网络异常仍由连接超时兜底。
pub(crate) fn http_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(15))
                .timeout(std::time::Duration::from_secs(600))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

#[async_trait::async_trait]
pub trait AiProvider: Send + Sync {
    /// 流式发送消息，通过 channel 返回文本片段
    async fn chat_stream(
        &self,
        messages: Vec<ChatMessage>,
        tx: mpsc::UnboundedSender<String>,
    ) -> Result<(), AiError>;

    /// 非流式发送，返回完整回复
    async fn chat(&self, messages: Vec<ChatMessage>) -> Result<String, AiError>;

    /// 带工具的流式调用：流式输出文本到 tx，返回 tool_calls 与 reasoning_content
    async fn chat_stream_with_tools(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDef>,
        tx: mpsc::UnboundedSender<String>,
    ) -> Result<ChatStreamResult, AiError> {
        // 默认实现：忽略 tools，走普通流式调用
        let _ = tools;
        self.chat_stream(messages, tx).await?;
        Ok(ChatStreamResult::default())
    }
}

/// 根据配置创建对应的 AI Provider 实例
pub fn create_provider(kind: &AiProviderKind) -> Box<dyn AiProvider> {
    match kind {
        AiProviderKind::OpenAI {
            api_key,
            base_url,
            model,
        } => Box::new(openai::OpenAiProvider::new(
            api_key.clone(),
            base_url.clone(),
            model.clone(),
        )),
        AiProviderKind::Claude {
            api_key,
            base_url,
            model,
        } => Box::new(claude::ClaudeProvider::new(
            api_key.clone(),
            base_url.clone(),
            model.clone(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_lines_decode_multibyte_chars_split_across_chunks() {
        let text = "data: {\"text\":\"中文回答\"}\n";
        let bytes = text.as_bytes();
        let cut = text.find('中').unwrap() + 1; // 从一个汉字的中间切开
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&bytes[..cut]);
        // 行还没结束时不解码，也就不会产生替换字符
        assert!(take_sse_lines(&mut buffer).unwrap().is_empty());
        buffer.extend_from_slice(&bytes[cut..]);
        let lines = take_sse_lines(&mut buffer).unwrap();
        assert_eq!(lines, vec!["data: {\"text\":\"中文回答\"}"]);
        assert!(!lines[0].contains('\u{fffd}'));
    }

    #[test]
    fn sse_lines_strip_carriage_return() {
        let mut buffer = b"data: x\r\ndata: y\n".to_vec();
        assert_eq!(take_sse_lines(&mut buffer).unwrap(), vec!["data: x", "data: y"]);
        assert!(buffer.is_empty());
    }

    #[test]
    fn sse_lines_reject_oversized_buffer() {
        // 长时间收不到换行：缓冲区超过上限必须报错，而不是继续增长
        let mut buffer = vec![b'a'; MAX_SSE_BUFFER_BYTES + 1];
        let error = take_sse_lines(&mut buffer).unwrap_err();
        assert!(matches!(error, AiError::InvalidResponse(_)));
    }

    #[tokio::test]
    async fn retry_attempt_stops_when_text_already_emitted() {
        let mut attempts = 0;
        let result: Result<(), AiError> = retry_attempt(|| {
            attempts += 1;
            async {
                Err(AttemptError {
                    error: AiError::NetworkError("connection reset".into()),
                    retryable: true,
                    emitted: true,
                })
            }
        })
        .await;
        assert!(result.is_err());
        assert_eq!(attempts, 1);
    }

    #[test]
    fn stream_error_extracts_type_and_message() {
        let error = serde_json::json!({
            "error": { "type": "overloaded_error", "message": "busy" }
        });
        assert_eq!(
            stream_error(&error).as_deref(),
            Some("overloaded_error: busy")
        );
        assert!(stream_error(&serde_json::json!({ "choices": [] })).is_none());
    }
}
