//! Model names and counts, and the words for a setting with no value of its own.

use super::SECRET_MASK;

/// A model's id by its short name, for a row too narrow for the whole of it:
/// the last path component of the id, up to its first `-` or `:`
/// (`nemotron-3.5-lightning` is `nemotron`, `mlx-community/Qwen3-30B` is
/// `Qwen3`). The TUI's status row and the app's tray both use it.
#[must_use]
pub fn short_model_name(id: &str) -> &str {
    let name = id.rsplit('/').next().unwrap_or(id);
    name.split(['-', ':'])
        .find(|part| !part.is_empty())
        .unwrap_or(name)
}

/// A count of models, as the connection test says what a server offers:
/// `1 model`, `12 models`.
#[must_use]
pub fn models(count: usize) -> String {
    match count {
        1 => "1 model".to_string(),
        n => format!("{n} models"),
    }
}

/// A setting with no value of its own, in exactly one of the words the design
/// spec (§8) allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unset<'a> {
    /// Unset, so the default applies; with the default's value when known.
    Default(Option<&'a str>),
    /// Unset, with no default.
    NotSet,
    /// A secret that is set: its mask, then `set`.
    Secret,
    /// A key that cannot be kept: the OS keyring is unavailable.
    KeyringUnavailable,
    /// A key being written to the OS keyring right now (the write is off the
    /// event loop, so the row says so until the keyring answers).
    Saving,
}

impl Unset<'_> {
    /// `default` or `60 seconds  default`, `not set`, `••••••••  set`, `no
    /// key needed`, `keyring unavailable`, `saving…`.
    #[must_use]
    pub fn render(self) -> String {
        match self {
            Unset::Default(None) => "default".to_string(),
            Unset::Default(Some(value)) => format!("{value}  default"),
            Unset::NotSet => "not set".to_string(),
            Unset::Secret => format!("{SECRET_MASK}  set"),
            Unset::KeyringUnavailable => "keyring unavailable".to_string(),
            Unset::Saving => "saving…".to_string(),
        }
    }
}
