//! Why a command or a plugin's program could not be started in the sandbox.

use std::path::PathBuf;

use super::read_rules::MAX_READ_RULES;
use super::Refusal;
#[cfg(any(not(unix), lulu_no_sandbox))]
use super::Support;

/// Why the sandbox could not be applied to a program, or a plan not made for
/// it. Every one is fail-safe: the program does not start bare in its place.
/// What a refused command or a plugin server's start error says is its
/// `Display`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LaunchError {
    /// The sandbox cannot run here: the reason without its fix, which the
    /// model reads ([`Refusal::why`]).
    #[error("{}", .refusal.why)]
    Refused { refusal: Refusal },
    #[error("this program has no sandbox launcher")]
    NoLauncher,
    /// The plan does not encode.
    #[error(transparent)]
    Encode(#[from] serde_json::Error),
    #[error("the cache folder {} cannot be made ({error})", .cache.display())]
    Cache {
        cache: PathBuf,
        error: std::io::Error,
    },
    /// A folder on the way to a hidden path cannot be listed, so the reads
    /// around it cannot be named.
    #[error("the sandbox could not list {} ({error})", .dir.display())]
    Unlistable { dir: PathBuf, error: std::io::Error },
    #[error(
        "the folders beside your credentials hold more than {} \
         entries, more than a sandbox lists; turn Hide credentials off, or move \
         them into a folder",
        MAX_READ_RULES
    )]
    TooManyReads,
    /// nono could not build the capability set or apply it.
    #[cfg(all(unix, not(lulu_no_sandbox)))]
    #[error(transparent)]
    Nono(#[from] nono::NonoError),
    /// A path a Seatbelt rule names is not UTF-8.
    #[cfg(all(target_os = "macos", not(lulu_no_sandbox)))]
    #[error("{} is not UTF-8", .path.display())]
    NotUtf8 { path: PathBuf },
    /// A path a Seatbelt rule names holds a control character.
    #[cfg(all(target_os = "macos", not(lulu_no_sandbox)))]
    #[error("{text:?} holds a control character")]
    ControlCharacter { text: String },
    /// This platform has no sandbox backend.
    #[cfg(any(not(unix), lulu_no_sandbox))]
    #[error("{}", Support::WINDOWS)]
    NoBackend,
}
