//! lulu's own records about a plugin: one private JSON file per plugin in a
//! folder of lulu's storage, out of every plugin's reach.
//!
//! The file is named by a hash of the plugin's folder key
//! ([`crate::switch_key`]) and holds that key, so a record read for another
//! plugin is no record.

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;
use sha2::{Digest as _, Sha256};

/// A record's file name for the plugin whose folder key is `plugin`: a hash of
/// the key, so any key makes one plain file name.
pub(crate) fn file_name(plugin: &str) -> String {
    hashed_name(plugin.as_bytes(), "json")
}

/// One plain file name for any `key`: its hash, then `.extension`.
pub(crate) fn hashed_name(key: &[u8], extension: &str) -> String {
    let digest = Sha256::digest(key);
    let mut name = String::with_capacity(digest.len() * 2 + 1 + extension.len());
    for byte in digest {
        let _ = write!(name, "{byte:02x}");
    }
    name.push('.');
    name.push_str(extension);
    name
}

/// What the file of `plugin` in `root` holds, or `None` when there is none, it
/// is larger than `max_bytes`, a link, or not a `T`. The caller checks that the
/// record names `plugin`.
pub(crate) fn read<T: DeserializeOwned>(root: &Path, plugin: &str, max_bytes: u64) -> Option<T> {
    let relative = PathBuf::from(file_name(plugin));
    let file =
        capabilities_core::workspace_fs::open_file_nofollow(root, &relative, "plugins").ok()?;
    let mut text = String::new();
    file.take(max_bytes + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > max_bytes {
        return None;
    }
    serde_json::from_str(&text).ok()
}

/// Keep `record` as the file of `plugin` in `root` (created private when it is
/// missing). Written whole to a private sibling and renamed over the old one,
/// so a link left in its place is replaced, never written through.
pub(crate) fn write<T: Serialize>(root: &Path, plugin: &str, record: &T) -> std::io::Result<()> {
    secure_storage::ensure_private_dir(root)?;
    let text = serde_json::to_string_pretty(record).map_err(std::io::Error::other)?;
    secure_storage::write_private_atomic(&root.join(file_name(plugin)), text.as_bytes())
}

/// Drop the file of `plugin` from `root`. One that is not there is fine.
pub(crate) fn forget(root: &Path, plugin: &str) {
    let path = root.join(file_name(plugin));
    if let Err(error) = std::fs::remove_file(&path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(path = %path.display(), %error, "could not remove a plugin's record");
        }
    }
}
