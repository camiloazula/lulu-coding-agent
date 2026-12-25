//! `lulu plugin remove`: what removing a plugin would do, and doing it.

use std::collections::HashSet;
use std::path::Path;

use config::Config;

use crate::config_access::PluginsConfigExt as _;
use crate::discovery::Roots;
use crate::manifest::valid_name;
use crate::ops::{self, Change, Place, PluginFormNext, Removal};

use super::InstallError;

/// What `lulu plugin remove` found to do.
#[derive(Debug)]
pub struct Pending {
    removal: Removal,
}

impl Pending {
    /// Look `name` up and see whether lulu may remove it. Returns the question
    /// to ask.
    ///
    /// # Errors
    ///
    /// No such plugin, or its folder is not a plugin folder of a plugin root:
    /// the /plugins form's refusal, in its words.
    pub fn of(name: &str, place: &Place<'_>) -> Result<Self, InstallError> {
        match ops::run(ops::Command::Remove(name.to_owned()), place) {
            PluginFormNext::Ask(removal) => Ok(Self { removal }),
            PluginFormNext::Refuse(words) => Err(InstallError::Refused(words)),
            PluginFormNext::Open(_) | PluginFormNext::Save(_) | PluginFormNext::AskTrust(_) => {
                Err(InstallError::Refused(ops::unknown(name)))
            }
        }
    }

    /// What to ask, and where the plugin is.
    #[must_use]
    pub fn question(&self, data: bool) -> String {
        let removal = &self.removal;
        if data {
            format!(
                "Remove plugin {}? Its folder ({}) and its data folder are deleted.",
                removal.name, removal.detail
            )
        } else {
            format!("{} ({})", removal.question, removal.detail)
        }
    }

    /// The question was answered yes: remove the folder (and with `data`, the
    /// plugin's data), forget its check record, and say what happened. The
    /// config changes (the plugin's switch and pin) come back for the caller
    /// to write, also when the data could not go.
    ///
    /// # Errors
    ///
    /// The plugin changed since it was asked about, or could not be removed;
    /// nothing was removed then.
    pub fn confirm(
        &self,
        place: &Place<'_>,
        roots: &Roots,
        data: bool,
    ) -> Result<Removed, InstallError> {
        let saved = match self.removal.confirm(place) {
            PluginFormNext::Save(saved) => saved,
            PluginFormNext::Refuse(words) => return Err(InstallError::Refused(words)),
            PluginFormNext::Ask(_) | PluginFormNext::AskTrust(_) | PluginFormNext::Open(_) => {
                return Err(InstallError::Changed);
            }
        };
        let mut removed = Removed {
            words: saved.words,
            changes: saved.changes,
            data_error: None,
        };
        if data {
            match remove_data(&roots.data_root, &self.removal.name) {
                Ok(true) => {
                    removed.words = format!("Removed plugin {} and its data.", self.removal.name);
                }
                Ok(false) => {}
                Err(error) => removed.data_error = Some(error.to_string()),
            }
        }
        Ok(removed)
    }
}

/// What a confirmed removal did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// What to say.
    pub words: String,
    /// The config changes to write: the plugin's switch and pin go.
    pub changes: Vec<Change>,
    /// The folder went but `--data` could not take the data; why.
    pub data_error: Option<String>,
}

/// Delete the data folder of the plugin `name`, `data_root/<name>`, and
/// nothing else: a `data_root` that is a link is not gone through, and a
/// link in the plugin's place is removed itself, never followed. `true` when
/// there was something to delete.
fn remove_data(data_root: &Path, name: &str) -> Result<bool, InstallError> {
    if !valid_name(name) {
        return Err(InstallError::DataName {
            name: name.to_owned(),
        });
    }
    match std::fs::symlink_metadata(data_root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(InstallError::LookAtData {
                path: data_root.to_path_buf(),
                error,
            })
        }
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            return Err(InstallError::DataRootNotFolder {
                path: data_root.to_path_buf(),
            });
        }
        Ok(_) => {}
    }
    let folder = data_root.join(name);
    let removed = match std::fs::symlink_metadata(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => Err(error),
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&folder),
        Ok(_) => std::fs::remove_file(&folder),
    };
    removed
        .map(|()| true)
        .map_err(|error| InstallError::DataRemove {
            path: folder,
            error,
        })
}

/// Write `changes` into the user-global config `global_cfg` (and `save` it) when they would change
/// it (a plugin that was never switched off or pinned leaves the file alone).
///
/// # Errors
///
/// The config cannot be saved: `save`'s error.
pub fn apply_removal_changes<E>(
    changes: &[Change],
    global_cfg: &mut Config,
    save: impl FnOnce(&Config) -> Result<(), E>,
) -> Result<(), E> {
    let off: HashSet<String> = global_cfg.plugins_off();
    let pins = global_cfg.plugins_trusted_pins();
    let needed = changes.iter().any(|change| match change {
        Change::On { key } => off.contains(key),
        Change::Unpin { key } => pins.contains_key(key),
        Change::Pin { .. } | Change::Off { .. } => true,
    });
    if !needed {
        return Ok(());
    }
    for change in changes {
        change.apply(global_cfg);
    }
    save(global_cfg)
}
