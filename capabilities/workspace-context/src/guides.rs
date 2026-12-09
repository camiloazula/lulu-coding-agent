//! Finding guide files: a folder's root guide when the capability is
//! configured, and the guides between a changed file and its folder's root
//! when the file is changed (`docs/design/projects.md`, "Guide files").
//!
//! Nothing here walks a tree. A folder's root guide is a handful of `stat`s
//! (the names of the profile and its fallback), and the nested ones are the
//! same handful for each folder from the target up to the root, looked at once
//! the model writes there, so the prompt's block never depends on what the
//! tree holds below the root.

use std::path::{Path, PathBuf};

use capabilities_core::guard_paths::resolve_deepest;
use capabilities_core::workspace_fs::{read_to_string_nofollow, resolve_existing};
use config::{GuideScope, Profile};

/// How the guides of a session are looked for: the profile's file names,
/// then, with `fallback`, the other conventions' (`CLAUDE.md` for an
/// `AGENTS.md` profile). The `off` profile names no file, whatever else is set.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rules {
    pub(crate) profile: Profile,
    pub(crate) fallback: bool,
}

impl Rules {
    /// The profile's own names, in order of preference.
    fn own(self) -> &'static [&'static str] {
        self.profile.instruction_files()
    }

    /// Every name looked for in a folder, the profile's first. Empty for `off`.
    fn names(self) -> Vec<&'static str> {
        if self.own().is_empty() {
            return Vec::new();
        }
        let mut names = self.own().to_vec();
        if self.fallback {
            for other in Profile::ALL {
                for name in other.instruction_files() {
                    if !names.contains(name) {
                        names.push(name);
                    }
                }
            }
        }
        names
    }

    /// Whether the profile has no guides (`off`).
    pub(crate) fn is_off(self) -> bool {
        self.own().is_empty()
    }

    /// The name the prompt gives for a subfolder's guide (`AGENTS.md`): the
    /// profile's first. `None` for `off`.
    pub(crate) fn subfolder_name(self) -> Option<&'static str> {
        self.own().first().copied()
    }
}

/// Every name a guide of any convention goes by, for what a `read` of one is
/// told from a read of any other file.
pub(crate) fn is_guide_name(name: &str) -> bool {
    Profile::ALL
        .iter()
        .any(|profile| profile.instruction_files().contains(&name))
}

/// A guide file found in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    /// The real file's name: for a link to another file in the folder
    /// (`CLAUDE.md -> AGENTS.md`), the file it leads to.
    pub(crate) name: String,
    /// The real file, as the file system names it. What a guide is told apart
    /// by: never its name, which a source folder has too.
    pub(crate) path: PathBuf,
    /// Whether the profile has no file here and this is another
    /// convention's, taken by the fallback.
    pub(crate) fallback: bool,
}

/// The guide of `dir` for `rules`: the first of its names that is a file with
/// text in it, or a link to one in the same folder. A candidate that is
/// missing, empty, unreadable or a link to anywhere else is skipped, not
/// fatal: the next name still gets its turn.
pub(crate) fn find_in(dir: &Path, rules: Rules) -> Option<Found> {
    let canonical_dir = std::fs::canonicalize(dir).ok()?;
    rules
        .names()
        .into_iter()
        .find_map(|name| candidate(dir, &canonical_dir, name))
        .map(|(name, path)| Found {
            fallback: !rules.own().contains(&name.as_str()) && !rules.own().is_empty(),
            name,
            path,
        })
}

/// `name` in `dir` as a guide: its real name and path.
fn candidate(dir: &Path, canonical_dir: &Path, name: &str) -> Option<(String, PathBuf)> {
    let meta = std::fs::symlink_metadata(dir.join(name)).ok()?;
    let real = if meta.file_type().is_symlink() {
        // A link to a file in this folder is that file; to anywhere else, or
        // to nothing, it is no guide (a link out of the workspace could name
        // any file the user can read).
        let target = std::fs::canonicalize(dir.join(name)).ok()?;
        if target.parent()? != canonical_dir {
            return None;
        }
        target.file_name()?.to_str()?.to_string()
    } else {
        name.to_string()
    };
    let resolved = resolve_existing(&[dir.to_path_buf()], Some(Path::new(&real))).ok()?;
    let text = read_to_string_nofollow(&resolved.path, "project guide").ok()?;
    if text.trim().is_empty() {
        return None;
    }
    let path = std::fs::canonicalize(&resolved.path).ok()?;
    Some((real, path))
}

/// One folder whose guides are named and required: the folder, as the file
/// system names it, and whether it is the primary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Folder {
    pub(crate) dir: PathBuf,
    pub(crate) primary: bool,
}

/// The folders of `workspace_dirs` whose guides count under `scope`: the
/// first, and with [`GuideScope::All`] the rest. A folder that is not there
/// now (a disk not mounted) is left out.
pub(crate) fn enabled_folders(workspace_dirs: &[PathBuf], scope: GuideScope) -> Vec<Folder> {
    let take = match scope {
        GuideScope::Primary => 1,
        GuideScope::All => workspace_dirs.len(),
    };
    let mut folders: Vec<Folder> = Vec::new();
    for (index, dir) in workspace_dirs.iter().take(take).enumerate() {
        let Ok(dir) = std::fs::canonicalize(dir) else {
            continue;
        };
        if folders.iter().any(|known| known.dir == dir) {
            continue;
        }
        folders.push(Folder {
            dir,
            primary: index == 0,
        });
    }
    folders
}

/// The root guide of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RootGuide {
    pub(crate) folder: Folder,
    pub(crate) found: Found,
}

/// The root guide of each folder that has one, the primary's first.
pub(crate) fn root_guides(
    workspace_dirs: &[PathBuf],
    scope: GuideScope,
    rules: Rules,
) -> Vec<RootGuide> {
    enabled_folders(workspace_dirs, scope)
        .into_iter()
        .filter_map(|folder| find_in(&folder.dir, rules).map(|found| RootGuide { folder, found }))
        .collect()
}

/// `path` as the file system names it where it can, with what does not exist
/// yet appended as written.
pub(crate) fn real_place(path: &Path) -> PathBuf {
    resolve_deepest(path).unwrap_or_else(|| path.to_path_buf())
}

/// The guides between a file and the root of its folder, nearest first, for a
/// change of `target` (a real place, [`real_place`]) in `folder`: those in
/// the target's own folder and each one above it, never the root's (that is
/// the folder's [`RootGuide`]).
///
/// A repository nested in the folder (a `.git` below the root) is another
/// author's, as a source folder is: its guides count only when
/// `nested_repositories` does, which is when the scope is [`GuideScope::All`].
pub(crate) fn nested_guides(
    folder: &Path,
    target: &Path,
    rules: Rules,
    nested_repositories: bool,
) -> Vec<Found> {
    // The folders from the target's own up to the one below the root.
    let dirs: Vec<&Path> = target
        .ancestors()
        .skip(1)
        .take_while(|dir| *dir != folder && dir.starts_with(folder))
        .collect();
    // Whether each is inside a repository nested in the folder: it has a
    // `.git`, or an ancestor below the root has.
    let mut inside = false;
    let mut nested: Vec<bool> = Vec::with_capacity(dirs.len());
    for dir in dirs.iter().rev() {
        inside |= std::fs::symlink_metadata(dir.join(".git")).is_ok();
        nested.push(inside);
    }
    nested.reverse();
    dirs.iter()
        .zip(nested)
        .filter(|(_, nested)| nested_repositories || !nested)
        .filter_map(|(dir, _)| find_in(dir, rules))
        .collect()
}

/// `path` for display: the path the file tools take (`ToolSpelling` of the
/// primary: relative to it when under it, absolute otherwise).
pub(crate) fn spelled(primary: &Path, place: &Path) -> String {
    capabilities_core::workspace_fs::ToolSpelling::new(primary).of(place)
}
