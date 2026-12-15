//! The config of a folder, for a frontend with several workspaces: the user's
//! config with the nearest project config at or above the folder, and the
//! notices the TUI gives at its start for what that file may not set
//! (`tui.md` §9.9). The loader reads the working directory's; this reads the
//! folder it is given, so a second workspace runs on its own project config
//! and says the same words.

use std::path::Path;

use capabilities_core::sanitize_text;
use config::{Config, ProjectFile};

use crate::bundle::boot_keys::{ignored_key_notices, withheld_key_notices};
use crate::present::text::path_text;

/// What a folder's project config made of the user's config.
#[derive(Debug, Clone)]
pub struct FolderProject {
    /// The project file, parsed; `None` when the folder has none, or it could
    /// not be read (the folder then runs on the user's config alone).
    pub file: Option<ProjectFile>,
    /// The config the folder runs on: `global` with the file over it.
    pub config: Config,
    /// What the file tried to set and lulu does not honour, said once, in the
    /// TUI's words and through its sanitiser.
    pub notices: Vec<String>,
}

/// Read the project config of `folder` over `global_cfg` (the user's own config,
/// keys included). Reads files: call it off a window's thread.
///
/// A file that cannot be read or parsed is logged and ignored, as the
/// loader's lenient pass does: the folder runs on `global_cfg`.
#[must_use]
pub fn read_folder(folder: &Path, global_cfg: &Config) -> FolderProject {
    let file = match ProjectFile::find(folder) {
        Ok(file) => file,
        Err(error) => {
            tracing::error!(%error, folder = %folder.display(), "failed to read the project config; ignoring it");
            None
        }
    };
    let Some(file) = file else {
        return FolderProject {
            file: None,
            config: global_cfg.clone(),
            notices: Vec::new(),
        };
    };
    let config = match file.over(global_cfg) {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(%error, path = %file.path().display(), "failed to merge the project config; ignoring it");
            return FolderProject {
                file: None,
                config: global_cfg.clone(),
                notices: Vec::new(),
            };
        }
    };
    let notices = notices(&file, global_cfg, &config);
    FolderProject {
        file: Some(file),
        config,
        notices,
    }
}

/// The notices of `file`, in the order the TUI gives them: the `api_key` line,
/// a key the file took away, then what it set that only the user's config may,
/// each naming the file and never a value.
fn notices(file: &ProjectFile, global_cfg: &Config, merged_cfg: &Config) -> Vec<String> {
    let ignored = file.ignored(global_cfg, merged_cfg);
    let mut notices = ignored_key_notices(&ignored.api_keys.into_iter().collect::<Vec<_>>());
    // The config before the file had its say is the one already known, so
    // only what this file did is new.
    notices.extend(withheld_key_notices(
        merged_cfg,
        global_cfg,
        Some(global_cfg),
    ));
    let path = path_text(file.path());
    notices.extend(ignored.telemetry.map(|found| found.notice_naming(&path)));
    notices.extend(ignored.settings.map(|found| found.notice_naming(&path)));
    notices.extend(ignored.forbids.map(|found| found.notice_naming(&path)));
    notices
        .into_iter()
        .map(|notice| sanitize_text(&notice).into_owned())
        .collect()
}

#[cfg(test)]
mod tests;
