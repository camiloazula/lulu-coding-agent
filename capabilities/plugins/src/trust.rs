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

use capabilities_core::RecoverPoisonedLock;
use sha2::{Digest, Sha256};

use crate::plugin::{Discovered, Found, Scope};

mod listing;
pub(crate) use listing::TrustedListing;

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
#[expect(
    clippy::implicit_hasher,
    reason = "the config hands these over as std collections; no caller has another hasher"
)]
pub fn hash_pinned(found: &mut [Found], pins: &HashMap<String, String>) {
    for entry in found {
        let Discovered::Loaded(plugin) = &mut entry.discovered else {
            continue;
        };
        let pinned = trust_key(plugin.scope, &plugin.dir, &plugin.name)
            .is_some_and(|key| pins.contains_key(&key));
        if pinned {
            // The look comes first: a change after it is the next look's to see.
            plugin.pin_seen = fingerprint(&plugin.dir);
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
    let mut hasher = Sha256::new();
    walk(dir, |relative, entry| {
        let relative = relative.as_os_str().as_encoded_bytes();
        match entry {
            Content::Link { target } => {
                hasher.update(b"l");
                field(&mut hasher, relative);
                field(&mut hasher, target.as_os_str().as_encoded_bytes());
            }
            Content::Folder => {
                hasher.update(b"d");
                field(&mut hasher, relative);
            }
            Content::File { bytes } => {
                hasher.update(b"f");
                field(&mut hasher, relative);
                field(&mut hasher, &bytes);
            }
        }
    })?;
    Some(hex(&hasher.finalize()))
}

/// The bytes as lower-case hexadecimal digits.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// What one entry of a hashed folder holds.
pub(crate) enum Content {
    /// A symbolic link, never followed: the path it holds.
    Link {
        target: PathBuf,
    },
    Folder,
    File {
        bytes: Vec<u8>,
    },
}

/// Hand `seen` every entry under `dir`, by its path relative to `dir`, in
/// sorted order. `None` when the folder cannot be read, is larger than the
/// caps, or holds something that is neither a file, a folder nor a link.
pub(crate) fn walk(dir: &Path, mut seen: impl FnMut(&Path, Content)) -> Option<()> {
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
    let mut budget = MAX_HASHED_BYTES;
    for path in &entries {
        let relative = path.strip_prefix(dir).ok()?;
        let metadata = std::fs::symlink_metadata(path).ok()?;
        let kind = metadata.file_type();
        let content = if kind.is_symlink() {
            Content::Link {
                target: std::fs::read_link(path).ok()?,
            }
        } else if kind.is_dir() {
            Content::Folder
        } else if kind.is_file() {
            budget = budget.checked_sub(metadata.len())?;
            // Opened without following a link at any component, and checked
            // to be the file just listed: a swap for a link between the
            // listing and the read cannot make the hash cover another file.
            let file = capabilities_core::workspace_fs::open_file_nofollow(dir, relative, "plugin")
                .ok()?;
            let opened = file.metadata().ok()?;
            if !opened.is_file() || opened.len() != metadata.len() || !same_file(&metadata, &opened)
            {
                return None;
            }
            let mut bytes = Vec::new();
            file.take(metadata.len()).read_to_end(&mut bytes).ok()?;
            Content::File { bytes }
        } else {
            // A socket or a device: not content a plugin can ship.
            return None;
        };
        seen(relative, content);
    }
    Some(())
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

/// What a cheap look at a folder sees: how many entries it holds, how many
/// bytes its files hold, and the newest modification time of any entry.
/// Nothing is read but metadata, so it costs a walk and no more. It is not a
/// proof: [`content_hash`] is, and is taken whenever the look differs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    entries: usize,
    bytes: u64,
    newest: Option<std::time::SystemTime>,
}

/// Look at `dir` (links are not followed). `None` when the folder cannot be
/// read or holds more entries than [`content_hash`] takes: such a folder
/// never matches a look taken earlier.
pub(crate) fn fingerprint(dir: &Path) -> Option<Fingerprint> {
    let mut seen = Fingerprint {
        entries: 0,
        bytes: 0,
        newest: None,
    };
    let mut stack = vec![dir.to_path_buf()];
    while let Some(folder) = stack.pop() {
        for entry in std::fs::read_dir(&folder).ok()? {
            let path = entry.ok()?.path();
            let metadata = std::fs::symlink_metadata(&path).ok()?;
            seen.entries += 1;
            if seen.entries > MAX_HASHED_ENTRIES {
                return None;
            }
            let kind = metadata.file_type();
            if kind.is_file() {
                seen.bytes = seen.bytes.saturating_add(metadata.len());
            }
            if let Ok(modified) = metadata.modified() {
                seen.newest = seen.newest.max(Some(modified));
            }
            if kind.is_dir() {
                stack.push(path);
            }
        }
    }
    Some(seen)
}

/// Keeps a trusted project plugin trusted only while its folder is what the
/// pin says. The pin is checked against the folder when the plugins are
/// scanned (a rebuild, `/plugins reload`); between scans this guards the two
/// moments the plugin's code starts: its hooks and a server spawn. Each look
/// takes a cheap [`Fingerprint`] of the folder and compares it with the one
/// taken just before the pin was checked. Only when it differs is the folder
/// hashed again: a hook file or a server's program changed by a `git
/// checkout`, an editor or the agent's own shell does not keep running as
/// trusted.
///
/// The look costs a walk of the folder, so it is not taken on every hook: the
/// hooks look once a turn, at the plugin's first hook after
/// [`Self::next_turn`], and keep the answer for the rest of the turn. A change
/// made mid-turn counts from the next turn. A hash that is not the pin drops
/// the hooks' trust for good (a rescan with a pin that matches brings it back).
/// A server looks before each spawn, and is not dropped for good: a spawn after
/// the folder is back to what was pinned goes ahead.
#[derive(Debug)]
pub struct PinWatch {
    plugin: String,
    dir: PathBuf,
    pin: String,
    seen: std::sync::Mutex<Option<Fingerprint>>,
    dropped: std::sync::atomic::AtomicBool,
    /// Set when a turn begins: the next [`Self::holds_this_turn`] looks.
    look_due: std::sync::atomic::AtomicBool,
}

impl PinWatch {
    /// The watch for `plugin`, when it is a project plugin that matched its
    /// pin when it was scanned (its hash is taken only then).
    #[must_use]
    pub(crate) fn of(plugin: &crate::plugin::Plugin) -> Option<std::sync::Arc<Self>> {
        if plugin.scope != Scope::Project {
            return None;
        }
        Some(std::sync::Arc::new(Self {
            plugin: plugin.name.clone(),
            dir: plugin.dir.clone(),
            pin: plugin.content_hash.clone()?,
            seen: std::sync::Mutex::new(plugin.pin_seen.clone()),
            dropped: std::sync::atomic::AtomicBool::new(false),
            look_due: std::sync::atomic::AtomicBool::new(true),
        }))
    }

    /// The pin the watch keeps: a server's guard compares by it, so a rescan
    /// with the same pin does not restart the server and a new pin does.
    #[must_use]
    pub fn pin(&self) -> &str {
        &self.pin
    }

    /// A turn (or a session) begins: the next [`Self::holds_this_turn`] looks
    /// at the folder again.
    pub fn next_turn(&self) {
        self.look_due
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether the plugin's hooks may run: the folder is looked at
    /// ([`Self::holds`]) the first time this is asked after
    /// [`Self::next_turn`], and the answer stands until the next turn.
    #[must_use]
    pub fn holds_this_turn(&self) -> bool {
        use std::sync::atomic::Ordering;
        if self.dropped.load(Ordering::SeqCst) {
            return false;
        }
        if self.look_due.swap(false, Ordering::SeqCst) {
            return self.holds();
        }
        true
    }

    /// Whether the folder is still what was pinned, looked at now. The first
    /// time it is not, this says so in the log and every later call (and
    /// [`Self::holds_this_turn`]) is `false`.
    #[must_use]
    pub fn holds(&self) -> bool {
        use std::sync::atomic::Ordering;
        if self.dropped.load(Ordering::SeqCst) {
            return false;
        }
        if self.look() {
            return true;
        }
        tracing::warn!(
            plugin = %self.plugin,
            "a trusted project plugin changed since it was trusted: its trust is dropped until it is trusted again"
        );
        self.dropped.store(true, Ordering::SeqCst);
        false
    }

    /// One look: the folder's fingerprint is the one last seen, or its hash
    /// is the pin (touched, not changed: the look is taken again).
    fn look(&self) -> bool {
        let now = fingerprint(&self.dir);
        let mut seen = self.seen.lock().recover_poisoned();
        if now.is_some() && *seen == now {
            return true;
        }
        if content_hash(&self.dir).as_deref() == Some(self.pin.as_str()) {
            *seen = now;
            return true;
        }
        false
    }

    /// Whether [`Self::holds`] found the plugin changed.
    #[must_use]
    pub fn dropped(&self) -> bool {
        self.dropped.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether a server of the plugin may spawn now, looked at now; why not,
    /// as its status says it, when not. Not kept: a later spawn, once the
    /// folder is back to what was pinned, goes ahead.
    pub(crate) fn spawn_check(&self) -> Result<(), PluginChangedError> {
        if self.look() {
            return Ok(());
        }
        tracing::warn!(
            plugin = %self.plugin,
            "a trusted project plugin changed since it was trusted: its server is not started"
        );
        Err(PluginChangedError {
            plugin: self.plugin.clone(),
        })
    }
}

/// A trusted project plugin's folder is not what was pinned: its server is
/// not started.
#[derive(Debug, thiserror::Error)]
#[error(
    "the {plugin} plugin changed since it was trusted, so its server was not started; \
     /plugins reload, then /plugins trust {plugin} to trust it again"
)]
pub(crate) struct PluginChangedError {
    plugin: String,
}

// Unix: the folder the hash is pinned on holds a link.
#[cfg(all(test, unix))]
mod tests;
