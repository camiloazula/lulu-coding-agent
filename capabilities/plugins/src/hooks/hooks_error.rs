//! Why a hooks declaration is refused.

/// Why a whole hooks declaration is invalid: the plugin loads without hooks,
/// and its gates deny.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HooksError {
    #[error("hooks.json is not valid JSON: {0}")]
    NotJson(String),
    #[error("the hooks declaration is not a JSON object")]
    NotObject,
    #[error("the hooks declaration has no protocol")]
    MissingProtocol,
    #[error("the hooks declaration has protocol {0}, and lulu speaks 1")]
    Protocol(String),
    #[error("the hooks declaration has an unknown field {0:?}")]
    UnknownField(String),
    #[error("the hooks declaration's `hooks` is not an object")]
    HooksNotObject,
    #[error("{0:?} is not a hook point")]
    UnknownHookPoint(String),
    #[error("egress_proxy is refused: {0}")]
    EgressProxy(String),
    #[error("secrets is refused: {0}")]
    Secrets(String),
    #[error("outside_sandbox is refused: {0}")]
    OutsideSandbox(String),
}
