use crate::schema::{Address, Config, Settlement};
use model::ProviderName;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{check_protocols, parse_text, ConfigError};

/// What a save may take away that the fail-safes otherwise refuse: the user
/// deleting the last provider, or the model in use with its provider. Nothing
/// at runtime but an explicit action of the user asks for either; a plain save
/// never does ([`Removal::NONE`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Removal {
    /// The document may have no provider although the file has some.
    pub every_provider: bool,
    /// The document may have no model although the file has one.
    pub model: bool,
}

impl Removal {
    /// Nothing may be removed: every ordinary save.
    pub const NONE: Self = Self {
        every_provider: false,
        model: false,
    };

    /// Either permission of `self` or `other` (saves coalesced into one write).
    #[must_use]
    pub const fn or(self, other: Self) -> Self {
        Self {
            every_provider: self.every_provider || other.every_provider,
            model: self.model || other.model,
        }
    }
}

/// How long a save waits for another process's save of the same file before it
/// goes ahead without the lock (a stuck holder must not stall a frontend).
const LOCK_WAIT: Duration = Duration::from_secs(1);

/// The lock file beside `path`: held (advisory, per open file) from the read of
/// the file to its replacement, so two saves never interleave.
pub fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    PathBuf::from(name)
}

/// Take the save lock for `path`, held until the returned file is dropped.
/// `None` when it cannot be taken (no directory yet, a platform without file
/// locks, a holder that outlasts `wait`, [`LOCK_WAIT`] in a save): the save then goes ahead as it
/// always did, merging against what it reads, only without the guarantee that
/// nothing writes between its read and its replacement.
fn lock_for_save(path: &Path, wait: Duration) -> Option<File> {
    let file = secure_storage::open_private_lock(&lock_path(path)).ok()?;
    let deadline = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                tracing::warn!(path = %path.display(), "saving config without its lock");
                return None;
            }
        }
    }
}

/// Path-explicit core used by [`crate::save_user_config`], split out so the
/// "persist only the global doc" behavior is testable without touching
/// the real `~/.lulu/config.yaml`.
///
/// # Another process's writes
///
/// The file is rewritten whole, from `cfg`, which this process loaded some time
/// ago; another lulu process may have saved since. Under a lock on the file
/// (`<file>.lock`) the save reads what is there and takes from it what
/// `cfg.changed_this_session` ([`crate::schema::SessionChanges`]) does not
/// claim:
///
/// - a provider the file has and `cfg` lacks stays, unless this process deleted
///   or renamed it away (another process added it: it is not lost);
/// - a provider `cfg` has and the file lacks is left out when another process
///   deleted or renamed it away: `cfg` had it when it was read from the file or
///   last saved to it ([`Config::providers_in_file`], the base of a three-way
///   merge by name), the file lacks it now, and this process has not changed it
///   since. Only a CLAIM counts as a change (created, renamed onto, re-pointed
///   or keyed; every key change is one): an edit of a section that claims
///   nothing (the strict-tools toggle, a model's settings, an engine pick that
///   leaves the address alone) gives way to the deletion. A provider that is not
///   in the base was added by this process and is written. The base is the
///   document's own record, so an addition needs none of its own, and a path
///   that adds a section without claiming it still keeps it. A provider the
///   file has again after it was left out (made anew elsewhere) is the file's,
///   whole, in this save and in every later one, until this process claims it
///   or the document is reloaded (the document keeps its old section and any
///   key held for it meanwhile; its mark is not paired with the file's). A
///   deletion never empties the file or leaves its model without a provider
///   (the deletions are then not applied, and the providers stay, as before). A
///   file that kept changing in place while it was read (an editor saving) is
///   not written over: the save fails, as a failed flush, and the next one
///   works. A selection (`model`) in a provider left out gives way to the
///   file's, when that provider will exist; a provider that resolves without a
///   section (`anthropic`, `openai`) keeps this process's pick;
/// - a provider's `has_keyring_secret` follows the table below.
///
/// A key belongs to the address it was entered for (`base_url` spelled as
/// `key_route` compares it, and the protocol as it resolves), and a key sent to
/// a server it was not entered for cannot be taken back, while a dropped mark
/// costs entering the key again. The keyring entry itself records that address
/// ([`crate::credentials`], `BoundKey`): hydration uses a key only where the
/// entry says it was entered, whatever this writer did to the mark, so the mark
/// is no longer what keeps a key from the wrong server. The rule below is kept
/// as the second line of defence: it keeps a mark from pointing at an entry for
/// another address, which would cost entering the key again. A mark is written
/// only where the file confirms it, or this process entered the key itself:
///
/// | the provider is | the mark written |
/// |---|---|
/// | untouched here, and the file has it | the file's, while this document has the file's address |
/// | untouched here, and the file lacks it | the provider is left out (it was deleted elsewhere, with its key) |
/// | re-pointed here (address or protocol) | this document's own, while the file has it marked at this document's address or one this process gave it (taken before each re-pointing) |
/// | given a key here, or created or renamed onto here | this document's own, unless the file has it marked at an address that is neither this document's nor one this process gave it |
///
/// A claim covers what this process changed since its last save: the clients
/// settle their live documents ([`Config::settle`], with what
/// [`save_config_to_path_settling`] returns) after each SUCCESSFUL flush that
/// wrote something, which ends the claims it acted on and takes the marks as
/// written; once, so a later flush that wrote nothing settles nothing. A failed
/// or timed-out flush clears the claims instead, and a reload from disk starts
/// over too. Without that, a mark dropped here would be written again by the
/// next save. (A write that timed out may still land later, acting on the claims
/// it was started with: see the residuals below.)
///
/// Guaranteed by this writer: apart from the residuals below, what a save writes
/// never marks a provider at an address other than the one its key was entered
/// for. The price is a dropped mark (the key stays in the keyring; entering it
/// again fixes it) when two processes re-point or re-key one provider. What the
/// residuals below can cost is the same, a key that is not used until it is
/// entered again, never a key sent to another address: the binding refuses it.
///
/// Not guaranteed:
///
/// - Every other setting is `cfg`'s, so the later save wins it (a model or a
///   mode another process changed meanwhile is overwritten), as does a
///   provider's address or section this process changed over a later change by
///   another process, until a reload. [`Settlement::merged_over`] is the stamp
///   (time and inode) of the file version the save read, and
///   [`Settlement::written`] of the one it wrote, taken from the temporary
///   before the rename: a client that last saw another stamp knows an edit went
///   by, and reloads (the TUI keeps its watcher's baseline then).
/// - The `projects` list is `cfg`'s too, taken whole: a process holding an
///   older list that saves any setting writes that list over the file's, so of
///   two processes editing it at once the later save wins.
/// - A provider another process deleted or renamed away comes back (with this
///   document's section, and no mark unless this process entered the key) when
///   this process changed it since it last read or saved the file (a deletion
///   is not weighed against an edit: the change is the process's own), when the
///   document was not read from a file (no base), and when the file has no
///   provider at all (an emptied file is lost state, not a deletion; a file
///   torn into fewer providers but not none, by a writer that changes it in
///   place, is guarded only by the repeated read: it can still be read as a
///   deletion). Until the document is reloaded it keeps holding the provider,
///   only the file stays free of it.
/// - The keyring write and the config save are two steps, and a config save
///   that fails after the keyring write is not rolled back by this writer (the
///   form takes a creation's key out again, and puts a re-pointing's old address
///   back). With the address in the entry these leave a mark and an entry that
///   disagree at worst: the key is not used, and the start says to enter it
///   again.
/// - A re-pointing of a provider that has a saved key (the form's base URL,
///   protocol or engine pick) moves the entry's recorded address before it
///   saves the file. Quitting between the two, or a save that times out in the
///   client, leaves the entry at the new address and the file at the old (or
///   the other way round): the next start refuses the key, says so once, and
///   nothing is sent; entering the key again fixes it.
/// - A write that times out in the client (the flush waits 2 s) may still land
///   later, acting on the claims it was started with against a newer file. Its
///   outcome is reported to nobody (it travels with the flush's own answer, and
///   the flush gave up), so it settles no document and moves no baseline. It can
///   mark a provider at an address other than the one the keyring's key was
///   entered for; the key is then refused, not sent. The documents' record of
///   the file ([`Config::providers_in_file`]) stays what it was before that
///   write (a failed or timed-out flush ends the claims and settles nothing, and
///   widening the record to cover a write that may not have landed could hide a
///   provider the file still has): a provider this process added in it, deleted
///   by another process afterwards, is written back by the next save.
/// - The lock is advisory, taken only here, and a save that cannot get it within
///   [`LOCK_WAIT`] goes ahead without it, so two saves in the same instant can
///   lose one's mark or mark a provider at the wrong address (a stalled write
///   computed against the old file overwrites the other's entry); the entry's
///   recorded address decides whether the key is used.
///
/// A provider the file has that cannot resolve its protocol (a hand-added
/// section with no `protocol`) is carried into the output as it is, so the
/// protocol check refuses every save until it is fixed; before this it was
/// silently dropped from the file.
pub fn save_config_to_path(path: &Path, cfg: &Config) -> Result<(), ConfigError> {
    save_config_to_path_removing(path, cfg, Removal::NONE)
}

/// [`save_config_to_path`] for a save the user asked for that may leave no
/// provider (deleting the last one) or no model (deleting its provider): the
/// fail-safes below that `removal` allows are not applied.
pub fn save_config_to_path_removing(
    path: &Path,
    cfg: &Config,
    removal: Removal,
) -> Result<(), ConfigError> {
    save_config_to_path_settling(path, cfg, removal).map(|_| ())
}

/// [`save_config_to_path_removing`] that says what it wrote: the caller's live
/// document takes it with [`Config::settle`] once the save is done, which ends
/// the claims the save has acted on and brings the marks it dropped into the
/// document, so the next save does not put them back.
pub fn save_config_to_path_settling(
    path: &Path,
    cfg: &Config,
    removal: Removal,
) -> Result<Settlement, ConfigError> {
    save_waiting_for_the_lock(path, cfg, removal, LOCK_WAIT)
}

/// The save, with its lock wait a parameter (a test makes it long or short).
pub(super) fn save_waiting_for_the_lock(
    path: &Path,
    cfg: &Config,
    removal: Removal,
    lock_wait: Duration,
) -> Result<Settlement, ConfigError> {
    save_reading(path, cfg, removal, lock_wait, secure_storage::read_stamped)
}

/// The text of a file with its stamp (`None`: it changed while it was read).
type Read = std::io::Result<(String, Option<secure_storage::FileStamp>)>;

/// The save, with the way it reads the file a parameter (a test gives it a file
/// that changes under the read).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn save_reading(
    path: &Path,
    cfg: &Config,
    removal: Removal,
    lock_wait: Duration,
    read: impl FnOnce(&Path) -> Read,
) -> Result<Settlement, ConfigError> {
    // Held until the function returns: from the read of the file to its
    // replacement.
    let _lock = lock_for_save(path, lock_wait);
    // The stamp is the one of the version read, taken from the handle it was
    // read through: a file another process replaces meanwhile is not the one
    // this save merged over. A file that kept changing in place while it was
    // read (an editor saving) has no such version, and the text may be torn: the
    // save is refused (the client reports a failed flush) rather than written
    // over a file somebody is editing.
    let (disk, merged_over, disk_exists) = match read(path) {
        Ok((_, None)) => {
            tracing::warn!(path = %path.display(), "refusing to save over a config file that is changing");
            return Err(ConfigError::io(
                path,
                std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "the file kept changing while it was read; try again",
                ),
            ));
        }
        Ok((text, stamp)) => match parse_text(path, &text) {
            Ok(disk) => (disk, stamp, true),
            Err(e) => {
                tracing::error!(
                    path = %path.display(),
                    error = %e,
                    "refusing to overwrite unparseable config; fix or remove it first"
                );
                return Err(e);
            }
        },
        Err(e) if path.exists() => return Err(ConfigError::io(path, e)),
        Err(_) => (Config::default(), None, false),
    };

    // Fail-safe: no runtime save may take the file from "has providers" to
    // "no providers". Every legitimate writer starts from a config loaded off
    // this same file (boot materialization, `persist_config`'s global clone),
    // so a providers-empty document here means the caller lost state - the
    // 2026-07-03 incident was a stray writer flushing a default-constructed
    // config over the user's keys. Deliberately removing the last provider is
    // still possible by editing the file directly.
    if !removal.every_provider && !disk.providers.is_empty() && cfg.providers.is_empty() {
        tracing::error!(
            path = %path.display(),
            "refusing config write that would remove every configured provider"
        );
        return Err(ConfigError::ProviderWipe {
            path: path.to_path_buf(),
        });
    }

    // Same fail-safe for the model selection, and for the same reason: nothing
    // in the runtime legitimately clears it. A save that would take the file
    // from "has a model" to "none" means the caller is holding a config that
    // failed to load, and the loss is IRREVERSIBLE — the next boot has no
    // selection to recover. Removing it deliberately still works by editing the
    // file. (`model` is `skip_serializing_if`, so an unset one is omitted rather
    // than written as `model: null`.)
    if !removal.model && disk.model.is_some() && cfg.model.is_none() {
        tracing::error!(
            path = %path.display(),
            "refusing config write that would clear the configured model"
        );
        return Err(ConfigError::ModelWipe {
            path: path.to_path_buf(),
        });
    }

    // Keep the global file's own prompt text; never persist prompt overrides
    // that arrived through a merged runtime view.
    let mut out = cfg.clone();
    out.instructions.clone_from(&disk.instructions);
    out.system_prompt.clone_from(&disk.system_prompt);
    // `projects` is not taken from the file: the merge never takes a project
    // file's, so even a merged view holds the global document's own list, and the
    // app's dialog changes the record through this save. Like every other
    // setting, the later save wins it.
    let merged = keep_other_writers_changes(&mut out, &disk, disk_exists, removal);

    // A file that would not load back is never written.
    check_protocols(path, &out)?;

    // A config cannot hold a key, so serializing `out` writes none: no code
    // path writes a key to a file. (A line the schema does not know, such as an
    // old `api_key:`, is not carried over either; see `ignored_api_keys`.)
    let yaml = serde_yaml::to_string(&out).map_err(|e| ConfigError::yaml(path, e))?;
    // The stamp of what was written comes from the file before it is renamed
    // into place, not from a look at `path` after it: a save by a process that
    // does not take the lock, an instant later, would be taken for this one.
    let written = secure_storage::write_private_atomic_stamped(path, yaml.as_bytes())
        .map_err(|error| ConfigError::io(path, error))?;
    Ok(Settlement::of(&out, merged, merged_over, written))
}

/// The providers `out_cfg` (a copy of the caller's document) holds that another
/// process deleted or renamed away: the file lacks them now, the document had
/// them when it was read from the file or last saved to it
/// ([`Config::providers_in_file`]), and this process has not changed them since
/// (created, renamed onto, re-pointed or keyed: a claim in
/// [`crate::schema::SessionChanges`]). The three-way merge of the providers: the
/// base is the document's own record of the file, so an addition needs no
/// record of its own (a provider that is not in the base was added here).
///
/// Nothing is deleted when the document has no base (it was built in code), when
/// there is no file, or when the file has no provider at all: an emptied file is
/// lost state, not a deletion (a save restores the providers, as the fail-safes
/// above do for a wipe), and an unknown base never costs a section.
fn deleted_elsewhere(out_cfg: &Config, disk_cfg: &Config, disk_exists: bool) -> Vec<ProviderName> {
    let Some(read) = &out_cfg.providers_in_file else {
        return Vec::new();
    };
    if !disk_exists || disk_cfg.providers.is_empty() {
        return Vec::new();
    }
    let changes = &out_cfg.changed_this_session;
    out_cfg
        .providers
        .keys()
        .filter(|name| {
            read.contains(*name)
                && !disk_cfg.providers.contains_key(*name)
                && !changes.key_marks.contains_key(*name)
                && !changes.entered.contains(*name)
                // Deleted here and back again: created here, whatever the way.
                && !changes.removed_providers.contains(*name)
        })
        .cloned()
        .collect()
}

/// What a merge did with the providers of other processes' deletions.
pub(crate) struct Merged {
    /// Left out of the file: another process deleted them.
    pub deleted: Vec<ProviderName>,
    /// Among those, taken back whole from the file (made anew elsewhere).
    pub recreated: Vec<ProviderName>,
}

/// A provider that a save of this process kept out of the file (another
/// process had deleted it) and that the file has again was created anew
/// elsewhere: its section is the file's, whole, unless this process has changed
/// it since (a claim). The document's own is the old one, and the mark rules
/// below would otherwise write it over the new one. The name stays one of those
/// until this process claims it or the document is reloaded: [`Merged`] says
/// which were taken, for the document to remember.
fn take_recreated(
    out_cfg: &mut Config,
    disk_cfg: &Config,
    changes: &crate::schema::SessionChanges,
) -> Vec<ProviderName> {
    let mut taken = Vec::new();
    for name in &out_cfg.providers_deleted_elsewhere.clone() {
        if let (Some(section), true) = (
            disk_cfg.providers.get(name),
            out_cfg.providers.contains_key(name)
                && !changes.key_marks.contains_key(name)
                && !changes.entered.contains(name)
                && !changes.removed_providers.contains(name),
        ) {
            out_cfg.providers.insert(name.clone(), section.clone());
            taken.push(name.clone());
        }
    }
    taken
}

/// Take from `disk_cfg` what another process wrote that `out_cfg` (a copy of the
/// caller's document) does not say this process changed; see
/// [`save_config_to_path`], "Another process's writes". Says which providers it
/// left out because another process deleted them, and which of those it took
/// back, whole, from the file.
fn keep_other_writers_changes(
    out_cfg: &mut Config,
    disk_cfg: &Config,
    disk_exists: bool,
    removal: Removal,
) -> Merged {
    let mut merged = out_cfg.clone();
    let result = merge_over(&mut merged, disk_cfg, disk_exists, true);
    // The fail-safes above looked at the document BEFORE the merge. A deletion
    // by another process is not the user's leave to empty the file: where it
    // (with this process's own deletions) would, none of them is applied, and
    // the providers come back as they did before the merge knew deletions.
    if !removal.every_provider && !disk_cfg.providers.is_empty() && merged.providers.is_empty() {
        return merge_over(out_cfg, disk_cfg, disk_exists, false);
    }
    *out_cfg = merged;
    result
}

/// [`keep_other_writers_changes`] with the deletions by other processes applied
/// or not (`apply_deletions`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn merge_over(
    out_cfg: &mut Config,
    disk_cfg: &Config,
    disk_exists: bool,
    apply_deletions: bool,
) -> Merged {
    let changes = out_cfg.changed_this_session.clone();
    let mut deleted = if apply_deletions {
        deleted_elsewhere(out_cfg, disk_cfg, disk_exists)
    } else {
        Vec::new()
    };
    // A selection in a provider that is left out: the file's stands (the
    // process that deleted the provider took its model with it), when the
    // file's provider will exist. A provider that resolves without a section
    // (`anthropic`, `openai`) keeps the selection. Otherwise the selection is
    // this process's own change and the provider stays.
    if let Some(model) = out_cfg.model.clone() {
        if deleted.contains(&model.provider) && model.provider.legacy_protocol().is_none() {
            let exists_after = |provider: &ProviderName| {
                provider.legacy_protocol().is_some()
                    || (out_cfg.providers.contains_key(provider) && !deleted.contains(provider))
                    || (disk_cfg.providers.contains_key(provider)
                        && !changes.removed_providers.contains(provider))
            };
            if disk_cfg
                .model
                .as_ref()
                .is_some_and(|m| exists_after(&m.provider))
            {
                out_cfg.model.clone_from(&disk_cfg.model);
            } else {
                deleted.retain(|provider| *provider != model.provider);
            }
        }
    }
    for provider in &deleted {
        out_cfg.providers.remove(provider);
    }
    let recreated = if apply_deletions {
        take_recreated(out_cfg, disk_cfg, &changes)
    } else {
        Vec::new()
    };
    // Where keys are kept is the file's unless this process chose it: another
    // process may have saved `env` since this document was read, and a later
    // save of an unrelated setting must not turn that choice back into the OS
    // keyring. (A file that does not exist yet has no choice to keep.)
    if disk_exists && !changes.key_store {
        out_cfg.key_store.clone_from(&disk_cfg.key_store);
    }
    let names: Vec<_> = out_cfg.providers.keys().cloned().collect();
    for provider in names {
        let entered = changes.entered.contains(&provider);
        let given = changes.key_marks.get(&provider);
        let (ours, theirs) = (
            Address::of(out_cfg, &provider),
            Address::of(disk_cfg, &provider),
        );
        let Some(section) = out_cfg.providers.get_mut(&provider) else {
            continue;
        };
        // A key belongs to the address it was entered for: a key sent to a
        // server it was not entered for cannot be taken back, a dropped mark
        // costs entering the key again. So no mark is written that the file's
        // state does not confirm, except for a key this process entered itself.
        let Some(on_disk) = disk_cfg.providers.get(&provider) else {
            // The file lacks the section (another process deleted or renamed it
            // away, taking its key): what sits under the name in the keyring is
            // not this document's unless it entered the key just now.
            if disk_exists && !entered {
                section.has_keyring_secret = false;
            }
            continue;
        };
        let given_here = |address: &Address| given.is_some_and(|given| given.contains(address));
        if entered {
            // This process entered the key. Its mark stands, unless the file
            // has the provider marked at an address that is neither this
            // document's nor one this process gave it: another process
            // re-pointed it and entered its key there. (A file that is
            // unmarked proves nothing against the key just entered here.)
            if on_disk.has_keyring_secret && theirs != ours && !given_here(&theirs) {
                section.has_keyring_secret = false;
            }
        } else if given.is_some() {
            // This process only re-pointed it. Its mark stands only while the
            // file confirms the key it believed in: marked, at the address the
            // key was entered for (the file's, or one this process gave it).
            section.has_keyring_secret = section.has_keyring_secret
                && on_disk.has_keyring_secret
                && (theirs == ours || given_here(&theirs));
        } else {
            // Not touched here: the file's mark, while the address is the
            // file's too (another process moved it, or this document is older
            // than its creation: no mark).
            section.has_keyring_secret = on_disk.has_keyring_secret && theirs == ours;
        }
    }
    for (provider, section) in &disk_cfg.providers {
        if !out_cfg.providers.contains_key(provider)
            && !changes.removed_providers.contains(provider)
        {
            out_cfg.providers.insert(provider.clone(), section.clone());
        }
    }
    Merged { deleted, recreated }
}
