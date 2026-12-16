//! Why a plugin's manifest cannot be read, and why its hooks declaration is
//! refused before or after its parse.

use crate::hooks::HooksError;
use crate::manifest::MAX_MANIFEST_BYTES;

/// Why `plugin.json` cannot be read: the plugin is rejected.
#[derive(Debug, thiserror::Error)]
pub(super) enum ManifestReadError {
    #[error("no plugin.json")]
    Missing,
    /// It cannot be opened (a link on the way is refused too).
    #[error("plugin.json cannot be read: {error}")]
    Open { error: std::io::Error },
    /// It opened and cannot be read through.
    #[error("plugin.json cannot be read: {error}")]
    Read { error: std::io::Error },
    #[error("plugin.json is larger than {} bytes", MAX_MANIFEST_BYTES)]
    TooLarge,
}

/// Why a plugin's hooks declaration is refused whole: the plugin loads
/// without hooks, its gates deny, and its MCP servers do not start.
#[derive(Debug, thiserror::Error)]
pub(super) enum HooksDeclarationError {
    #[error(
        "plugin.json extensions is not an object of objects, so extensions[\"dev.lulu\"] cannot be read"
    )]
    ExtensionsIgnored,
    /// The declaration, inline or in its file, does not parse.
    #[error(transparent)]
    Parse(HooksError),
    #[error("hooks.json cannot be read: {error}")]
    Unreadable { error: std::io::Error },
    #[error("dev.lulu/hooks.json is not a file")]
    FileNotFile,
    /// `why` finishes the sentence: a link, unreadable, or neither a file
    /// nor a folder.
    #[error("dev.lulu/hooks.json {why}")]
    FileInvalid { why: String },
    #[error("dev.lulu is not a folder")]
    FolderNotFolder,
    /// `why` finishes the sentence, as for the file.
    #[error("dev.lulu {why}")]
    FolderInvalid { why: String },
    /// A secret names no stdio server of the plugin that loaded: `why` says
    /// which, and how.
    #[error("secrets is refused: {why}")]
    SecretsUnplaced { why: String },
}
