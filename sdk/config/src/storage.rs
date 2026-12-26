//! Where an agent keeps what it writes outside the workspace: its config
//! file, session transcripts and logs.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The root a client chose for [`StorageDirs::lulu_home`], once.
static LULU_HOME_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// [`StorageDirs::set_lulu_home_override`] was called after a root was already
/// chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeAlreadySet {
    /// The root that stands.
    pub root: PathBuf,
}

impl std::fmt::Display for HomeAlreadySet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the Lulu home is already set to {}",
            self.root.display()
        )
    }
}

impl std::error::Error for HomeAlreadySet {}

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

    /// Lulu's defaults: the root a client chose with
    /// [`StorageDirs::set_lulu_home_override`], else `~/.lulu` (`./.lulu` when
    /// there is no home directory). The one seam every Lulu location goes
    /// through.
    #[must_use]
    pub fn lulu_home() -> Self {
        match LULU_HOME_OVERRIDE.get() {
            Some(root) => Self::at(root.clone()),
            None => Self::at(default_home_root(std::env::home_dir())),
        }
    }

    /// `~/.lulu` whatever the override says: the folder an older (or another)
    /// lulu uses, which a sandboxed run must not read as a project.
    #[must_use]
    pub fn default_lulu_home() -> Self {
        Self::at(default_home_root(std::env::home_dir()))
    }

    /// Make `root` the Lulu home for this process (`--home`, `LULU_HOME`: a
    /// client's choice, the SDK reads neither). Set once, before anything
    /// reads a location: the environment is not mutated (that is racy and
    /// `unsafe`), so a process-wide cell holds it. A second call fails and
    /// leaves the first in place.
    ///
    /// # Errors
    ///
    /// [`HomeAlreadySet`] when a root was already chosen.
    pub fn set_lulu_home_override(root: impl Into<PathBuf>) -> Result<(), HomeAlreadySet> {
        LULU_HOME_OVERRIDE
            .set(root.into())
            .map_err(|_| HomeAlreadySet {
                root: LULU_HOME_OVERRIDE.get().cloned().unwrap_or_default(),
            })
    }

    /// Create the root if it is missing (owner-only, `0700`, like `~/.lulu`) and
    /// tighten one an older build left world-readable.
    ///
    /// # Errors
    ///
    /// The root exists as a file, or cannot be created.
    pub fn create(&self) -> std::io::Result<()> {
        secure_storage::ensure_private_dir(&self.root)
    }

    /// The root every other directory sits under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Lulu's own global skills: `<root>/skills`, read under every profile
    /// and the one global skill folder lulu writes.
    #[must_use]
    pub fn skills_dir(&self) -> PathBuf {
        self.root.join("skills")
    }

    /// The global plugins: `<root>/plugins`, one folder per plugin, beside
    /// [`Self::skills_dir`].
    #[must_use]
    pub fn plugins_dir(&self) -> PathBuf {
        self.root.join("plugins")
    }

    /// The plugin `name`'s own storage, `PLUGIN_DATA`:
    /// `<root>/plugins/data/<name>`. Outside the plugin's folder, so an update
    /// or a reload never empties it. `name` is a validated plugin name.
    #[must_use]
    pub fn plugins_data_dir(&self, name: &str) -> PathBuf {
        self.plugins_dir().join("data").join(name)
    }

    /// lulu's record of each plugin's last `lulu plugin check`:
    /// `<root>/plugin-checks`. Beside the plugins folder, not in it, so no
    /// plugin folder and no plugin's `PLUGIN_DATA` (which its hooks may
    /// write) holds it: only lulu writes what a check found.
    #[must_use]
    pub fn plugin_checks_dir(&self) -> PathBuf {
        self.root.join("plugin-checks")
    }

    /// lulu's record of what each plugin was installed from:
    /// `<root>/plugin-installs`. Beside [`Self::plugin_checks_dir`], for the
    /// same reason: only lulu writes it.
    #[must_use]
    pub fn plugin_installs_dir(&self) -> PathBuf {
        self.root.join("plugin-installs")
    }

    /// lulu's record of what each project plugin held when it was trusted:
    /// `<root>/plugin-trust`. Only lulu writes it.
    #[must_use]
    pub fn plugin_trust_dir(&self) -> PathBuf {
        self.root.join("plugin-trust")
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

/// `<home>/.lulu`, or `./.lulu` without a home directory.
fn default_home_root(home: Option<PathBuf>) -> PathBuf {
    home.unwrap_or_else(|| PathBuf::from(".")).join(".lulu")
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
        assert_eq!(dirs.plugins_dir(), Path::new("/tmp/agent/plugins"));
        assert_eq!(
            dirs.plugins_data_dir("redact"),
            Path::new("/tmp/agent/plugins/data/redact")
        );
        assert_eq!(
            dirs.plugin_checks_dir(),
            Path::new("/tmp/agent/plugin-checks")
        );
        assert_eq!(
            dirs.plugin_installs_dir(),
            Path::new("/tmp/agent/plugin-installs")
        );
        assert_eq!(
            dirs.plugin_trust_dir(),
            Path::new("/tmp/agent/plugin-trust")
        );
    }

    #[test]
    fn lulu_home_is_the_dot_lulu_folder() {
        assert!(StorageDirs::lulu_home().root().ends_with(".lulu"));
    }

    #[test]
    fn the_default_root_is_dot_lulu_under_the_home_directory() {
        assert_eq!(
            default_home_root(Some(PathBuf::from("/home/me"))),
            Path::new("/home/me/.lulu")
        );
        assert_eq!(default_home_root(None), Path::new("./.lulu"));
    }

    #[test]
    fn the_override_error_names_the_root_that_stands() {
        let error = HomeAlreadySet {
            root: PathBuf::from("/tmp/first"),
        };
        assert_eq!(
            error.to_string(),
            "the Lulu home is already set to /tmp/first"
        );
    }
}
