//! How a tool of the io capability fails when lulu could not run it: what
//! becomes a [`ToolFault`] for the model; and a path a tool cannot place.

use model::ToolFault;

/// The code-intelligence work runs off the async threads; it fails when its
/// worker does not come back, or its result does not encode.
#[derive(Debug, thiserror::Error)]
pub enum WorkerError {
    #[error("repo_map result encode failed: {error}")]
    RepoMapEncode { error: serde_json::Error },
    #[error("repo_map worker failed: {error}")]
    RepoMapWorker { error: tokio::task::JoinError },
    #[error("detect_languages result encode failed: {error}")]
    DetectLanguagesEncode { error: serde_json::Error },
    #[error("detect_languages worker failed: {error}")]
    DetectLanguagesWorker { error: tokio::task::JoinError },
    #[error("ast_search result encode failed: {error}")]
    AstSearchEncode { error: serde_json::Error },
    #[error("ast_search worker failed: {error}")]
    AstSearchWorker { error: tokio::task::JoinError },
    #[error("text_search worker failed: {error}")]
    TextSearchWorker { error: tokio::task::JoinError },
}

impl From<WorkerError> for ToolFault {
    fn from(error: WorkerError) -> Self {
        Self::failed(error)
    }
}

/// A tool's `path` that names nothing it can search: what the tool's error
/// result says, as `<tool> path error`.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PathError {
    #[error("path `{path}` does not exist{}", drive_hint(.path))]
    Missing { path: String },
    #[error("path `{path}` could not be resolved: {error}")]
    Unresolved { path: String, error: std::io::Error },
}

/// What a not-found adds for a drive spelled as Git Bash spells it (`/c/x`) on
/// Windows: the file tools and the permission gate read it as it stands, a
/// folder `c` of the current drive, so the spelling they take is named.
/// Nothing is translated, which would be a path the gate never judged. Empty
/// for every other path, and on every other system.
pub(crate) fn drive_hint(path: &str) -> String {
    cfg!(windows)
        .then(|| windows_drive_spelling(path))
        .flatten()
        .map_or_else(String::new, |spelled| {
            format!(". The file tools do not read `bash`'s drive paths: write it `{spelled}`")
        })
}

/// `C:/x` for `/c/x`, `/cygdrive/c/x` or `/proc/cygdrive/c/x`.
fn windows_drive_spelling(path: &str) -> Option<String> {
    let below = ["/proc/cygdrive/", "/cygdrive/", "/"]
        .iter()
        .find_map(|mount| path.strip_prefix(mount))?;
    let (drive, rest) = below.split_once('/').unwrap_or((below, ""));
    let &[letter] = drive.as_bytes() else {
        return None;
    };
    letter
        .is_ascii_alphabetic()
        .then(|| format!("{}:/{rest}", char::from(letter.to_ascii_uppercase())))
}

#[cfg(test)]
mod tests {
    use super::windows_drive_spelling;

    #[test]
    fn a_drive_as_git_bash_spells_it_has_a_windows_spelling() {
        for (path, windows) in [
            ("/c/Users/me/x.rs", Some("C:/Users/me/x.rs")),
            ("/cygdrive/d/data", Some("D:/data")),
            ("/proc/cygdrive/c/x", Some("C:/x")),
            ("/c", Some("C:/")),
            ("/tmp/x", None),
            ("/cc/x", None),
            ("c/x", None),
            ("C:/x", None),
            ("//server/share", None),
        ] {
            assert_eq!(windows_drive_spelling(path).as_deref(), windows, "{path}");
        }
    }
}
