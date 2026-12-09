//! Whose guide files a session names and holds the model to
//! (`docs/design/projects.md`, "Guide files").

use serde::{Deserialize, Deserializer, Serialize};

/// Which folders of a project have their guide file (`AGENTS.md`, `CLAUDE.md`)
/// named in the prompt and required to be read before a change there: the
/// `guides:` key of a project's entry in the user's `config.yaml`.
///
/// A guide in a source folder, or in a repository nested in the primary (a
/// submodule), may come from another author, and forcing a read is stronger
/// than naming a file, so only [`Self::All`] extends the rule to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GuideScope {
    /// The primary folder's guides only. The default.
    #[default]
    Primary,
    /// Every folder's, source folders and nested repositories included, named
    /// and enforced as the primary's are.
    All,
}

impl GuideScope {
    /// The scope `value` names, without regard to case or surrounding space.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "primary" => Some(Self::Primary),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    /// The word the config spells it with.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::All => "all",
        }
    }
}

/// A `guides:` value that is not `primary` or `all` (a typo, a value a later
/// build knows) reads as unset, which is `primary`, the safe side: one entry
/// must not make the whole file unreadable.
pub(super) fn lenient_scope<'de, D>(deserializer: D) -> Result<Option<GuideScope>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_yaml::Value>::deserialize(deserializer)?;
    Ok(value
        .as_ref()
        .and_then(serde_yaml::Value::as_str)
        .and_then(GuideScope::parse))
}

/// Whether a capability setting's value says "off": `false`, `0`, or the words
/// `false`, `no`, `off`, `0` in any case. Anything else, an unreadable value
/// included, is not off, so a switch that defaults on stays on unless it is
/// clearly turned off.
#[must_use]
pub fn switched_off(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Bool(on) => !on,
        serde_json::Value::Number(number) => number.as_i64() == Some(0),
        serde_json::Value::String(text) => matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "false" | "no" | "off" | "0"
        ),
        _ => false,
    }
}
