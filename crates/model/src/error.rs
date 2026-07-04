use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamErrorKind {
    Transport,
    Timeout,
    Provider,
    Malformed,
    Truncated,
    Empty,
}

#[derive(Debug, Error)]
pub enum ModelError {
    #[error("HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("auth error HTTP {status}: {body}")]
    Auth { status: u16, body: String },
    #[error("invalid request HTTP {status}: {body}")]
    InvalidRequest { status: u16, body: String },
    #[error("stream error: {message}")]
    Stream {
        kind: StreamErrorKind,
        message: String,
        retryable: bool,
    },
    #[error("context overflow")]
    ContextOverflow,
    /// HTTP 429 (or a provider's explicit rate-limit signal). Carries the
    /// server-advertised back-off when present (parsed from `Retry-After`)
    /// so callers can wait the right amount before retrying.
    #[error("rate limited{}", match .retry_after_secs { Some(s) => format!(" (retry after {s}s)"), None => String::new() })]
    RateLimited { retry_after_secs: Option<u64> },
    #[error("request: {0}")]
    Request(#[from] reqwest::Error),
}

impl ModelError {
    pub fn stream(
        kind: StreamErrorKind,
        message: impl Into<String>,
        retryable: bool,
    ) -> ModelError {
        ModelError::Stream {
            kind,
            message: message.into(),
            retryable,
        }
    }
}
