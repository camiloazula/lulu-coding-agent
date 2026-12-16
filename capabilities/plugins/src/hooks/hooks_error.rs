//! Why a hooks declaration is refused, whole or one entry or stanza of it.

use super::{MAX_OUTSIDE_SANDBOX_WHY, MAX_STATUS_MESSAGE};

/// Why a whole hooks declaration is invalid: the plugin loads without hooks,
/// and its gates deny.
#[derive(Debug, thiserror::Error)]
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
    EgressProxy(EgressStanzaError),
    #[error("secrets is refused: {0}")]
    Secrets(SecretsStanzaError),
    #[error("outside_sandbox is refused: {0}")]
    OutsideSandbox(OutsideSandboxError),
}

/// A `matcher` that is not an exact name, a list or `*`, and does not
/// compile as a pattern; `error` is the regex crate's.
#[derive(Debug, thiserror::Error)]
#[error("matcher {pattern:?} is not a pattern: {error}")]
pub struct MatcherError {
    pub pattern: String,
    pub error: regex::Error,
}

/// Why the `egress_proxy` stanza cannot be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EgressStanzaError {
    #[error("it is not an object")]
    NotObject,
    #[error("it has an unknown field {field:?}")]
    UnknownField { field: String },
    #[error("server must be the name of a server in mcp.json")]
    ServerName,
    #[error("it has no server")]
    NoServer,
    #[error("give arg or env, not both")]
    ArgAndEnv,
    #[error("arg must hold {{proxy}}, where the address goes")]
    ArgNoProxy,
    #[error("arg must be one line")]
    ArgLines,
    #[error("env must be an environment variable name")]
    EnvName,
    #[error("env names {name}: lulu sets it, and a plugin may not")]
    EnvReserved { name: String },
    #[error(
        "env names {name}: a variable that loads code or speaks to lulu, which a plugin may not set"
    )]
    EnvUnsafe { name: String },
    #[error("arg must be a string")]
    ArgNotString,
    #[error("env must be a string")]
    EnvNotString,
}

/// Why the `secrets` stanza cannot be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SecretsStanzaError {
    /// It is not a list of declarations, in serde's words.
    #[error(transparent)]
    Decode(serde_json::Error),
    #[error("server must be the name of a server in mcp.json")]
    ServerName,
    #[error("{env} of server {server:?}: {why}")]
    Spec {
        env: String,
        server: String,
        why: capabilities_core::SecretSpecError,
    },
    #[error(
        "{env} of server {server:?}: a variable that loads code or speaks to lulu, which a plugin may not name"
    )]
    Unsafe { env: String, server: String },
    #[error("{env} is declared twice for server {server:?}")]
    Twice { env: String, server: String },
}

/// Why the `outside_sandbox` stanza cannot be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OutsideSandboxError {
    #[error("it is not a list")]
    NotList,
    #[error("an entry is not an object")]
    EntryNotObject,
    #[error("an entry has an unknown field {field:?}")]
    UnknownField { field: String },
    #[error("server must be the name of a server in mcp.json")]
    ServerName,
    #[error("an entry has no server")]
    NoServer,
    #[error("the server {server:?} has no why: say why it runs outside")]
    NoWhy { server: String },
    #[error("why must be a string")]
    WhyNotString,
    #[error("why must be one line")]
    WhyLines,
    #[error("why is longer than {} characters", MAX_OUTSIDE_SANDBOX_WHY)]
    WhyTooLong,
    #[error("the server {server:?} is named twice")]
    Twice { server: String },
}

/// Why the loader refuses one hook entry: the entry is skipped, and a gate's
/// refusal closes the gate.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HookEntryError {
    #[error("the entry is not an object")]
    NotObject,
    #[error("command must be a list, never a shell string")]
    CommandString,
    /// The entry does not have the entry's shape, in serde's words.
    #[error(transparent)]
    Decode(serde_json::Error),
    #[error("command is empty")]
    CommandEmpty,
    #[error("command[0] is empty")]
    ProgramEmpty,
    #[error("command[0] holds a space: a command is a list of arguments, never a shell string")]
    ProgramSpace,
    #[error("command[0] names no program")]
    NoProgram,
    #[error("command[0] {program:?} is neither a bare name nor a ./-relative path")]
    ProgramNotRelative { program: String },
    #[error("timeout_ms must be above zero")]
    TimeoutZero,
    #[error("matcher is for tool hooks, not {point}")]
    MatcherNotTool { point: &'static str },
    #[error(transparent)]
    Matcher(MatcherError),
    #[error("async is not allowed on {point}")]
    AsyncNotAllowed { point: &'static str },
    #[error("status_message is longer than {} characters", MAX_STATUS_MESSAGE)]
    StatusTooLong,
    #[error("status_message must be one line")]
    StatusLines,
}
