//! The environment variables a provider key may be read from, and the names
//! a variable may have.

use model::ProviderName;

/// Every fixed environment variable a credential may sit in. The single list
/// the shell tool scrubs from a child's environment, so a model-run `env`
/// cannot read the provider or search plugin keys back. Extend it when a new
/// key-bearing variable is introduced.
///
/// The variables the legacy provider names fall back to (see
/// [`api_key_env_var`]) and the variables the search plugins read their key
/// from (lulu reads none of them, but a person who exports one for a plugin
/// must not have the model read it back through `env`). The variable a provider's
/// `api_key_env` names is user data and not in this list: the shell tool
/// scrubs [`Config::secret_env_vars`], which adds those.
pub const SECRET_ENV_VARS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "EXA_API_KEY",
    "TAVILY_API_KEY",
    "BRAVE_API_KEY",
];

/// Whether `name` is a plausible environment variable name: ASCII letters,
/// digits and `_`, not starting with a digit. What a name that holds a pasted
/// secret is not, so a message may echo a name that passes and must not echo
/// one that fails.
#[must_use]
pub fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Whether `name` is usable as an `api_key_env`: ASCII letters, digits and `_`,
/// not starting with a digit (a name made of escape bytes must never reach a
/// terminal), and not a variable a process needs to run (`PATH`, `HOME`, `SHELL`, `USER`, `LOGNAME`, `TMPDIR`, `PWD`, `TERM`, `LANG`, `LC_*`, ...):
/// naming one would send its value (`$PATH`) as a bearer token and strip it from
/// the shell tool's environment.
#[must_use]
pub fn is_key_variable_name(name: &str) -> bool {
    is_variable_name(name) && !is_system_variable(name)
}

/// Whether `name` is a variable every process relies on, compared without
/// regard to case: `PATH`, `HOME`, `SHELL`, `USER`, `LOGNAME`, `TMPDIR`, `PWD`,
/// `OLDPWD`, `TERM`, `LANG`, `IFS`, `SSH_AUTH_SOCK`, and the `LC_*`, `LD_*` and
/// `DYLD_*` families. Never a key variable.
fn is_system_variable(name: &str) -> bool {
    const EXACT: &[&str] = &[
        "PATH",
        "HOME",
        "SHELL",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "PWD",
        "OLDPWD",
        "TERM",
        "LANG",
        "IFS",
        "SSH_AUTH_SOCK",
    ];
    let upper = name.to_ascii_uppercase();
    EXACT.contains(&upper.as_str())
        || ["LC_", "LD_", "DYLD_"]
            .iter()
            .any(|prefix| upper.starts_with(prefix))
}

/// The environment variable a provider's API key falls back to when the config
/// carries none: `ANTHROPIC_API_KEY` for the provider named `anthropic`,
/// `OPENAI_API_KEY` for the one named `openai`, and none for every other name.
/// A key from the environment must never reach another provider's endpoint
/// (an `OpenAI` key sent to a `Groq` base URL), so the fallback is by NAME, not
/// by protocol.
#[must_use]
pub fn api_key_env_var(provider: &ProviderName) -> Option<&'static str> {
    match provider.legacy_protocol() {
        Some(model::BackendProtocol::Anthropic) => Some("ANTHROPIC_API_KEY"),
        Some(model::BackendProtocol::OpenAi) => Some("OPENAI_API_KEY"),
        None => None,
    }
}
