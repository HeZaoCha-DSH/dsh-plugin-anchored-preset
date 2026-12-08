//! Error envelope shared across the Rust core and N-API boundary.

use serde::Serialize;
use thiserror::Error;

/// Stable error categories surfaced across N-API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidRequest,
    Internal,
}

impl ErrorCode {
    /// Wire code embedded in the JS error prefix.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::Internal => "internal",
        }
    }
}

#[derive(Serialize)]
struct ErrorPayload<'a> {
    code: ErrorCode,
    message: &'a str,
}

/// Core failure value. Never carries raw user prompts or secrets.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("AnchoredError:{}:{message}", code.as_str())]
pub struct CoreError {
    pub code: ErrorCode,
    pub message: String,
}

impl CoreError {
    /// Caller supplied malformed JSON or out-of-range configuration.
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::InvalidRequest,
            message: message.into(),
        }
    }

    /// Unexpected internal invariant or panic boundary failure.
    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::Internal,
            message: message.into(),
        }
    }

    /// Format as `AnchoredError:<code>:<json>` for deterministic JS parsing.
    pub fn js_message(&self) -> String {
        let payload = ErrorPayload {
            code: self.code,
            message: &self.message,
        };
        let encoded = serde_json::to_string(&payload).unwrap_or_else(|_| {
            format!(
                "{{\"code\":\"{}\",\"message\":\"serialization failure\"}}",
                self.code.as_str()
            )
        });
        format!("AnchoredError:{}:{encoded}", self.code.as_str())
    }
}
