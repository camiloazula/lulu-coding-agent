//! Keys, pins and the content hash a project plugin is trusted by.
//!
//! A global plugin is trusted (the user put it there). A project plugin is
//! trusted while `capabilities.plugins.trusted` holds a pin for its trust key
//! equal to the hash of everything under its folder. The keys are the ones
//! `capability-skills` uses: a project item is pinned by `<workspace>:<name>`,
//! and every item is switched by its own folder.

use std::collections::{BTreeSet, HashMap};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::plugin::{Found, Outcome, Scope};

/// The most entries a folder may hold and still be hashed.
pub(crate) const MAX_HASHED_ENTRIES: usize = 20_000;
/// The most bytes of file content a folder may hold and still be hashed.
pub(crate) const MAX_HASHED_BYTES: u64 = 64 * 1024 * 1024;

/// The key a plugin's switch is stored under (`capabilities.plugins.off`): its
/// own folder, as a skill's is. A global and a project plugin, or two
/// workspaces' plugins of one name, are switched apart.
#[must_use]
pub fn switch_key(dir: &Path) -> String {
    dir.display().to_string()
}

/// The key a project plugin's pin is stored under
/// (`capabilities.plugins.trusted`): `<workspace>:<name>`, as a project
/// skill's is, the workspace read off the folder
/// (`<workspace>/.lulu/plugins/<name>`). `None` for a global plugin, which is
/// trusted and never pinned.
#[must_use]
pub fn trust_key(scope: Scope, dir: &Path, name: &str) -> Option<String> {
    if scope != Scope::Project {
        return None;
    }
    let workspace = dir.parent()?.parent()?.parent()?;
    Some(format!("{}:{name}", workspace.display()))
}

/// Take the content hash of every loaded project plugin the config pins, so
/// its state can be told. An unpinned plugin is untrusted whatever its hash,
/// so its folder is not read: a scan stays cheap however large a project's
/// plugins are.
#[allow(
    clippy::implicit_hasher,
    reason = "the config hands these over as std collections; no caller has another hasher"
)]
pub fn hash_pinned(found: &mut [Found], pins: &HashMap<String, String>) {
    for entry in found {
        let Outcome::Loaded(plugin) = &mut entry.outcome else {
            continue;
        };
        let pinned = trust_key(plugin.scope, &plugin.dir, &plugin.name)
            .is_some_and(|key| pins.contains_key(&key));
        if pinned {
            plugin.content_hash = content_hash(&plugin.dir);
        }
    }
}

/// The hash of every entry under `dir`, each by its path relative to `dir`, in
/// sorted order, with its content; a symbolic link is hashed as the path it
/// holds and never followed. Paths are hashed as their bytes, so two names
/// that print alike never hash alike. `None` when the folder cannot be read or
/// is larger than the caps: such a plugin can never be pinned, so it stays
/// untrusted.
#[must_use]
pub fn content_hash(dir: &Path) -> Option<String> {
    let mut entries: BTreeSet<PathBuf> = BTreeSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(folder) = stack.pop() {
        for entry in std::fs::read_dir(&folder).ok()? {
            let path = entry.ok()?.path();
            let is_dir = std::fs::symlink_metadata(&path).ok()?.file_type().is_dir();
            entries.insert(path.clone());
            if entries.len() > MAX_HASHED_ENTRIES {
                return None;
            }
            if is_dir {
                stack.push(path);
            }
        }
    }
    let mut hasher = Sha256::new();
    let mut budget = MAX_HASHED_BYTES;
    for path in &entries {
        let relative = path.strip_prefix(dir).ok()?.as_os_str().as_encoded_bytes();
        let metadata = std::fs::symlink_metadata(path).ok()?;
        let kind = metadata.file_type();
        if kind.is_symlink() {
            let target = std::fs::read_link(path).ok()?;
            hasher.update(b"l");
            field(&mut hasher, relative);
            field(&mut hasher, target.as_os_str().as_encoded_bytes());
        } else if kind.is_dir() {
            hasher.update(b"d");
            field(&mut hasher, relative);
        } else if kind.is_file() {
            budget = budget.checked_sub(metadata.len())?;
            // Opened without following a link at any component, and checked
            // to be the file just listed: a swap for a link between the
            // listing and the read cannot make the hash cover another file.
            let file = capabilities_core::workspace_fs::open_file_nofollow(
                dir,
                path.strip_prefix(dir).ok()?,
                "plugin",
            )
            .ok()?;
            let opened = file.metadata().ok()?;
            if !opened.is_file() || opened.len() != metadata.len() || !same_file(&metadata, &opened)
            {
                return None;
            }
            let mut content = Vec::new();
            file.take(metadata.len()).read_to_end(&mut content).ok()?;
            hasher.update(b"f");
            field(&mut hasher, relative);
            field(&mut hasher, &content);
        } else {
            // A socket or a device: not content a plugin can ship.
            return None;
        }
    }
    Some(
        hasher
            .finalize()
            .iter()
            .fold(String::with_capacity(64), |mut hex, byte| {
                use std::fmt::Write as _;
                let _ = write!(hex, "{byte:02x}");
                hex
            }),
    )
}

/// One length-prefixed field, so no two entries' bytes can run together.
fn field(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

/// Whether the file opened is the very file the listing saw (same device and
/// inode): a folder on the way swapped for a link after the listing would
/// open another file, and the hash must never cover one it did not list.
#[cfg(unix)]
fn same_file(listed: &std::fs::Metadata, opened: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    listed.dev() == opened.dev() && listed.ino() == opened.ino()
}

/// No stable file identity to compare here; the nofollow open is the guard.
#[cfg(not(unix))]
fn same_file(_listed: &std::fs::Metadata, _opened: &std::fs::Metadata) -> bool {
    true
}
