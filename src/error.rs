//! Ошибки MCP-сервера и их представление для клиента.

use rmcp::model::{CallToolResult, ContentBlock};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("config: {0}")]
    Config(String),
    #[error("ABF API: {0}")]
    Api(String),
    #[error("HTTP: {0}")]
    Http(#[from] reqwest::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Ollama is disabled in config")]
    OllamaDisabled,
    #[error("Ollama: {0}")]
    Ollama(String),
    #[error("write operations are disabled (mcp.enable_write = false)")]
    WriteDisabled,
    #[error("destructive operation requires confirm = true")]
    ConfirmRequired,
    #[error("path is outside allowed roots: {0}")]
    PathNotAllowed(String),
    #[error("cycle: {0}")]
    Cycle(String),
    #[error("blocking task failed: {0}")]
    Join(String),
    #[error("bad request: {0}")]
    BadRequest(String),
}

impl AppError {
    /// Код ошибки для структурированного ответа инструмента.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Config(_) => "ABF_CONFIG",
            Self::Api(msg) if msg.contains("HTTP 401") => "ABF_AUTH",
            Self::Api(msg) if msg.contains("HTTP 403") => "ABF_FORBIDDEN",
            Self::Api(msg) if msg.contains("HTTP 404") => "ABF_NOT_FOUND",
            Self::Api(msg) if msg.contains("HTTP 429") => "ABF_RATE_LIMIT",
            Self::Api(_) => "ABF_API",
            Self::Http(_) => "ABF_NETWORK",
            Self::Json(_) => "ABF_JSON",
            Self::OllamaDisabled => "OLLAMA_DISABLED",
            Self::Ollama(_) => "OLLAMA_ERROR",
            Self::WriteDisabled => "ABF_WRITE_DISABLED",
            Self::ConfirmRequired => "ABF_CONFIRM_REQUIRED",
            Self::PathNotAllowed(_) => "ABF_PATH_NOT_ALLOWED",
            Self::Cycle(_) => "ABF_CYCLE",
            Self::Join(_) => "ABF_INTERNAL",
            Self::BadRequest(_) => "ABF_BAD_REQUEST",
        }
    }

    pub fn to_tool_result(&self) -> CallToolResult {
        CallToolResult::error(vec![ContentBlock::text(format!(
            "{}: {}",
            self.code(),
            self
        ))])
    }
}

impl rmcp::handler::server::tool::IntoCallToolResult for AppError {
    fn into_call_tool_result(
        self,
    ) -> std::result::Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        Ok(self.to_tool_result().into())
    }
}

pub type AppResult<T> = std::result::Result<T, AppError>;

/// Псевдоним для остальных модулей (в `tools.rs` не используется: макросы
/// rmcp разворачивают собственный `Result`, который конфликтует с псевдонимом).
pub type Result<T> = AppResult<T>;

pub fn ok_json(value: &serde_json::Value) -> CallToolResult {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    CallToolResult::success(vec![ContentBlock::text(text)])
}

pub fn ok_text(text: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text.into())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_status_is_mapped_to_specific_codes() {
        assert_eq!(
            AppError::Api("HTTP 401 Unauthorized".into()).code(),
            "ABF_AUTH"
        );
        assert_eq!(
            AppError::Api("HTTP 403 Forbidden".into()).code(),
            "ABF_FORBIDDEN"
        );
        assert_eq!(
            AppError::Api("HTTP 404 Not Found".into()).code(),
            "ABF_NOT_FOUND"
        );
        assert_eq!(
            AppError::Api("HTTP 429 Too Many Requests".into()).code(),
            "ABF_RATE_LIMIT"
        );
        assert_eq!(AppError::Api("HTTP 500 Internal".into()).code(), "ABF_API");
    }
}
