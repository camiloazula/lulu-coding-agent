//! Where an agent keeps what it writes outside the workspace: its config
//! file, session transcripts and logs.

use std::path::{Path, PathBuf};

/// The directories an agent stores into, all under one root. Nothing picks a
/// root on its own: a client names one with [`StorageDirs::at`], or asks for
/// Lulu's defaults with [`StorageDirs::lulu_home`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageDirs {
    root: PathBuf,
}

impl StorageDirs {
    /// Everything under `root`.
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Lulu's defaults: `~/.lulu` (`./.lulu` when there is no home
    /// directory).
    #[must_use]
    pub fn lulu_home() -> Self {
        Self::at(
            std::env::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".lulu"),
        )
    }

    /// The root every other directory sits under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The user-global config file: `<root>/config.yaml`.
    #[must_use]
    pub fn config_file(&self) -> PathBuf {
        self.root.join("config.yaml")
    }

    /// Session transcripts: `<root>/sessions`.
    #[must_use]
    pub fn sessions(&self) -> PathBuf {
        self.root.join("sessions")
    }

    /// Daily logs and raw model streams: `<root>/logs`.
    #[must_use]
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_directory_sits_under_the_root() {
        let dirs = StorageDirs::at("/tmp/agent");
        assert_eq!(dirs.root(), Path::new("/tmp/agent"));
        assert_eq!(dirs.config_file(), Path::new("/tmp/agent/config.yaml"));
        assert_eq!(dirs.sessions(), Path::new("/tmp/agent/sessions"));
        assert_eq!(dirs.logs(), Path::new("/tmp/agent/logs"));
    }

    #[test]
    fn lulu_home_is_the_dot_lulu_folder() {
        assert!(StorageDirs::lulu_home().root().ends_with(".lulu"));
    }
}
