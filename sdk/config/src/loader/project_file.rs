//! The project config of a folder, read on its own: what a host with several
//! workspaces needs, since [`super::load_config`] reads the working directory's.
//!
//! A [`ProjectFile`] is the nearest `.lulu/config.yaml` at or above a folder,
//! parsed once. It is laid over the user's config ([`ProjectFile::over`]) with
//! the same merge and the same refusals as the loader's, whenever that config
//! changes, with no file read; and it says what it tried to set that only the
//! user's own file may ([`ProjectFile::ignored`]), for the notices every
//! frontend gives once.

use std::path::{Path, PathBuf};

use super::{
    find_project_config, key_route, merge, parse_file, project_overrides, project_telemetry,
    ConfigError, IgnoredApiKeys, IgnoredProjectSettings, IgnoredProjectTelemetry, ProjectForbids,
};
use crate::schema::Config;

/// A project's config file, parsed.
#[derive(Debug, Clone)]
pub struct ProjectFile {
    path: PathBuf,
    doc: Config,
}

/// What a project file tried to set and lulu does not honour, each as the data
/// its notice is made from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ignored {
    pub api_keys: Option<IgnoredApiKeys>,
    pub telemetry: Option<IgnoredProjectTelemetry>,
    pub settings: Option<IgnoredProjectSettings>,
    pub forbids: Option<ProjectForbids>,
}

impl Ignored {
    /// What the project config at or above `folder` sets that lulu ignores,
    /// nothing when there is none. `global_cfg` is the user's own config;
    /// `merged_cfg` is the config the folder runs on.
    ///
    /// Each part is read as [`ProjectFile::ignored`] reads it, but from the
    /// file as it stands, not through [`ProjectFile::find`]: a file that is
    /// YAML but not a valid config still names the settings it ignores.
    #[must_use]
    pub fn in_folder(folder: &Path, global_cfg: &Config, merged_cfg: &Config) -> Self {
        let Some(path) = find_project_config(folder) else {
            return Self::default();
        };
        Self {
            api_keys: super::api_keys_in_file(&path, false),
            telemetry: project_telemetry::project_telemetry_in(path.clone()),
            settings: project_overrides::project_settings_in(path.clone(), global_cfg),
            forbids: project_overrides::project_forbids_in(merged_cfg, path),
        }
    }
}

impl ProjectFile {
    /// The project config at or above `folder`: `Ok(None)` when there is none
    /// (or the only one found is a user-global file, which is never a
    /// project's), an error when the file cannot be read or parsed.
    pub fn find(folder: &Path) -> Result<Option<Self>, ConfigError> {
        find_project_config(folder)
            .map(|path| Self::read(&path))
            .transpose()
    }

    /// The project config file at `path`, parsed.
    pub fn read(path: &Path) -> Result<Self, ConfigError> {
        Ok(Self {
            path: path.to_path_buf(),
            doc: parse_file(path)?,
        })
    }

    /// The file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `global_cfg` with this file merged over it, as the loader merges the
    /// working directory's (the loader calls this): refused when the result has a provider with no
    /// protocol, and a provider whose route the file moves loses its key.
    pub fn over(&self, global_cfg: &Config) -> Result<Config, ConfigError> {
        let mut merged = merge(global_cfg.clone(), self.doc.clone());
        super::check_protocols(&self.path, &merged)?;
        // A project that moves where a provider sends its key does not get the key.
        key_route::withhold_keys(global_cfg, &mut merged, &self.path);
        Ok(merged)
    }

    /// What this file sets on `model`'s settings that lulu honours when it is
    /// merged over the user's config: the sampling knobs a project may set. A
    /// context window, reply room, thinking budget or stop sequences it sets are
    /// the user's own file's alone (`project_providers`), so they are not here.
    #[must_use]
    pub fn model_settings(&self, model: &model::ModelRef) -> model::ModelSettings {
        let mut kept = self.doc.clone();
        super::project_providers::keep_project_providers(&mut kept);
        kept.model_settings(model)
    }

    /// What this file set that lulu ignores. `global_cfg` is the user's own
    /// config; `merged_cfg` is the config [`Self::over`] made of it.
    #[must_use]
    pub fn ignored(&self, global_cfg: &Config, merged_cfg: &Config) -> Ignored {
        Ignored {
            api_keys: super::api_keys_in_file(&self.path, false),
            telemetry: project_telemetry::project_telemetry_in(self.path.clone()),
            settings: project_overrides::project_settings_in(self.path.clone(), global_cfg),
            forbids: project_overrides::project_forbids_in(merged_cfg, self.path.clone()),
        }
    }
}
