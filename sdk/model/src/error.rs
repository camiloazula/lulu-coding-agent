use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamErrorKind {
    Transport,
    Timeout,
    Provider,
    Malformed,
    /// The stream ended before a tool call's arguments were whole.
    Truncated,
    /// The server said, in the stream, that a tool call in the model's output
    /// did not parse, and kept its text back (oMLX's `invalid_tool_call`).
    /// Unlike [`Self::Truncated`] the server did not stop mid-call: it judged
    /// text to be a call, and the calls it delivered before the error, if
    /// any, may be text the model only quoted.
    BrokenCall,
    Empty,
}

#[derive(Debug, Clone, Error)]
pub enum ModelError {
    /// `body` on `Http`, `Auth` and `InvalidRequest` is the server's own
    /// words, trimmed: its error object's message when it sent one, else the
    /// body itself.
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
        /// The server's own code for the error, when its error event named
        /// one (oMLX's `invalid_tool_call`); never invented here.
        code: Option<String>,
    },
    /// The request is over the server's window. `window` is the window the
    /// server named in its error, when it named one: a measurement lulu
    /// learns from (`docs/design/engines.md`, "Learning from errors").
    #[error("context overflow")]
    ContextOverflow { window: Option<usize> },
    /// The server had no memory (or capacity) for the request: a local
    /// engine's prefill memory guard, an HTTP 507. Not an overflow — the
    /// window has room, the machine does not — so it is neither shed nor
    /// retried. `message` is the server's own words.
    #[error("the server ran out of memory: {message}")]
    ServerOutOfMemory { status: u16, message: String },
    /// HTTP 429 (or a provider's explicit rate-limit signal). Carries the
    /// server-advertised back-off when present (parsed from `Retry-After`)
    /// so callers can wait the right amount before retrying.
    #[error("rate limited{}", match .retry_after_secs { Some(secs) => format!(" (retry after {secs}s)"), None => String::new() })]
    RateLimited { retry_after_secs: Option<u64> },
    /// A transport failed before a provider response could be classified.
    ///
    /// The model contract deliberately stores transport-neutral data here;
    /// concrete HTTP error types belong to provider implementations.
    #[error("request: {message}")]
    Request { message: String },
    /// A response whose body did not decode as the answer it should be. Its
    /// words read as [`Self::Request`]'s: callers that do not tell the two
    /// apart treat them the same.
    #[error("request: {message}")]
    Decode { message: String },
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
            code: None,
        }
    }

    /// A stream error that carries the server's own `code`: a no-op on any
    /// other error.
    #[must_use]
    pub fn with_code(mut self, server_code: Option<&str>) -> ModelError {
        if let ModelError::Stream { code, .. } = &mut self {
            *code = server_code.map(str::to_string);
        }
        self
    }

    pub fn request(message: impl Into<String>) -> ModelError {
        ModelError::Request {
            message: message.into(),
        }
    }
}

/// Why lulu could not run a tool call. What the model reads is its
/// `Display`, in the error envelope the run loop builds from it.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ToolFault {
    /// The model's arguments do not decode into the tool's argument type.
    #[error("tool argument decode failed: {0}")]
    Arguments(serde_json::Error),
    /// The tool's result does not encode as JSON.
    #[error("tool result encode failed: {0}")]
    Encode(serde_json::Error),
    /// The tool's handler panicked; `message` is the panic's.
    #[error("tool '{name}' panicked: {message}")]
    Panicked { name: String, message: String },
    /// No tool has the name. The words list what the request advertised.
    #[error("{0}")]
    Unknown(String),
    /// The tool's own failure, as its crate types it.
    #[error(transparent)]
    Failed(Box<dyn std::error::Error + Send + Sync>),
    /// Words a tool wrote for the model.
    #[error("{0}")]
    Words(String),
}

impl ToolFault {
    /// A tool's own typed failure: its `Display` is what the model reads.
    pub fn failed(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Failed(Box::new(error))
    }
}

impl From<String> for ToolFault {
    fn from(words: String) -> Self {
        Self::Words(words)
    }
}

impl From<&str> for ToolFault {
    fn from(words: &str) -> Self {
        Self::Words(words.to_string())
    }
}

/// Why a [`crate::ToolTarget::Text`] template cannot be read: what
/// [`crate::ToolDisplay::argument_keys`] says of a malformed one.
#[derive(Debug, Error)]
pub enum TemplateError {
    #[error("unclosed `{{` in `{template}`")]
    UnclosedHole { template: &'static str },
    #[error("unbalanced `[` or `]` in `{template}`")]
    Unbalanced { template: &'static str },
    #[error("unclosed `[` in `{template}`")]
    UnclosedGroup { template: &'static str },
}
