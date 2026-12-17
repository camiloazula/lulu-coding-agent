//! Why a store could not answer.

use std::fmt;

/// Why a secret could not be read, written or deleted. The text never holds a
/// secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialError {
    /// There is no keyring to ask: no backend on this platform, no Secret
    /// Service running, or the store is locked and cannot prompt.
    Unavailable(String),
    /// The keyring is left alone by the person's choice (`key_store: env`,
    /// `LULU_KEYRING=memory`): nothing asked it, and nothing was kept. The
    /// text is the whole reason, worded to be read alone, so [`fmt::Display`]
    /// adds no "no OS keyring is available" lead-in that would contradict the
    /// choice.
    Off(String),
    /// The keyring refused: the user denied access.
    Denied(String),
    /// Anything else the backend reported.
    Backend(String),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(why) => write!(formatter, "no OS keyring is available: {why}"),
            Self::Off(why) => formatter.write_str(why),
            Self::Denied(why) => write!(formatter, "the OS keyring denied access: {why}"),
            Self::Backend(why) => write!(formatter, "the OS keyring failed: {why}"),
        }
    }
}

impl std::error::Error for CredentialError {}

impl CredentialError {
    /// The reason alone, without the lead-in [`fmt::Display`] adds.
    #[must_use]
    pub fn reason(&self) -> &str {
        match self {
            Self::Unavailable(why) | Self::Off(why) | Self::Denied(why) | Self::Backend(why) => why,
        }
    }

    /// Whether no keyring could be used at all, for want of one or by choice
    /// ([`Self::Unavailable`], [`Self::Off`]): every call of the store
    /// answers the same, so a caller stops asking.
    #[must_use]
    pub const fn is_unavailable(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::Off(_))
    }
}
