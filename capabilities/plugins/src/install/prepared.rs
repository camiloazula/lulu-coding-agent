//! An install in two steps: [`prepare`] fetches and reads the plugin, running
//! nothing of it, and says what would be installed; [`Prepared::apply`] puts
//! exactly that in place, when the person agreed to it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use capabilities_core::sandbox::Settings;

use crate::discovery::{discover, RootSpec, Roots, DATA_FOLDER};
use crate::manifest::valid_name;
use crate::plugin::{Discovered, Plugin, Rung, Scope};
use crate::probe;
use crate::source::{self, Source, Transport};
use crate::trust::{content_hash, fingerprint, switch_key, trust_key, Fingerprint};

use super::fetch::{fetch, Fetched, Provenance, CLONE_DIR, REGISTRY_DIR};
use super::parts_listing::{
    reaches_outside, shown, shown_version, FileChanges, FileDigests, PartsListing,
};
use super::plan::{
    outside_names, short, Before, Consent, InstallPlan, PlanChanges, PlanKind, PlanRelease,
    PlanSandbox, PlanSubject,
};
use super::semver::is_greater;
use super::staging::{carry, settle_swaps, stages_dir, swap, tidy, InstallLock, Staging};
use super::{make_root, spec_of, AddReport, InstallError, InstallRecord, Installed, Origin};

/// What [`prepare`] is asked to fetch, and where it would go.
#[derive(Debug, Clone, Copy)]
pub struct PrepareRequest<'a> {
    /// Where the plugin comes from.
    pub source: &'a Source,
    /// The registry a plugin named by its name is looked up in.
    pub registry: &'a str,
    /// The plugin roots, and where plugins keep their data and records.
    pub roots: &'a Roots,
    /// The plugin root it goes into.
    pub scope: Scope,
    /// Whether it replaces an installed plugin of the same name whatever the
    /// two versions say.
    pub force: bool,
    /// The sandbox its hooks are probed and run in; `None` is none.
    pub sandbox: Option<&'a Settings>,
    /// The config's trust pins (`plugins_trusted_pins`), to say that an update
    /// makes a trusted project plugin ask again.
    pub pins: &'a HashMap<String, String>,
}

/// How long [`Prepared::apply`] waits for another to let the root's lock go:
/// every [`prepare`] takes it for a moment when a swap did not end, and
/// another agreed install for the time it places and checks its plugin.
const BUSY_WAIT: Duration = Duration::from_secs(2);

/// A plugin fetched, read and waiting for a yes. Dropping it removes the
/// fetched copy.
#[derive(Debug)]
pub struct Prepared {
    plan: InstallPlan,
    /// Holds the folder `staged` is in.
    _staging: Staging,
    staged: PathBuf,
    roots: Roots,
    provenance: Provenance,
    before: TargetSeen,
    sandbox: Option<Settings>,
}

/// What stood where the plugin goes when the plan was made.
#[derive(Debug, PartialEq)]
enum TargetSeen {
    Absent,
    /// A folder, by its hash; by a look at it when it cannot be hashed.
    Hashed(String),
    Unhashed(Fingerprint),
}

impl TargetSeen {
    /// What stands at `target` now.
    fn of(target: &Path) -> Result<Self, InstallError> {
        match std::fs::symlink_metadata(target) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::Absent),
            Err(error) => Err(InstallError::LookAtTarget {
                path: target.to_path_buf(),
                error,
            }),
            Ok(metadata) if !metadata.is_dir() => Err(InstallError::NotPluginFolder {
                path: target.to_path_buf(),
            }),
            Ok(_) => match content_hash(target) {
                Some(hash) => Ok(Self::Hashed(hash)),
                None => fingerprint(target).map(Self::Unhashed).ok_or_else(|| {
                    InstallError::Unhashable {
                        path: target.to_path_buf(),
                    }
                }),
            },
        }
    }
}

/// The plugin a source holds, copied into a stage that is a plugin root of
/// its own.
struct StagedCopy {
    /// The name of the folder the source holds the plugin in.
    folder: String,
    /// Where the copy is.
    copy: PathBuf,
    /// The stage's roots: the stage, and the real data and records roots.
    roots: Roots,
    /// The version the plugin must say it is, when a registry's release was
    /// fetched.
    asked: Option<String>,
    /// Where it came from.
    provenance: Provenance,
}

/// Fetch what `request` names and read it, and say what installing it would
/// do. Every refusal of an install comes from here, before any question.
/// Nothing of the plugin runs, and no plugin folder changes.
///
/// # Errors
///
/// The source cannot be fetched, holds no valid plugin, is not the release
/// asked for, or would overwrite a plugin without the right to.
pub async fn prepare(request: PrepareRequest<'_>) -> Result<Prepared, InstallError> {
    let PrepareRequest {
        roots,
        scope,
        force,
        ..
    } = request;
    let root = make_root(roots, scope)?;
    let staging = new_staging(roots)?;
    let staged = stage(request, &staging.dir).await?;
    let (content_hash, plugin) = read_staged(&staged)?;
    let name = plugin.name.clone();
    let version = plugin.manifest.version.clone();
    refuse_other_version(&name, staged.asked.as_deref(), version.as_deref())?;
    if scope == Scope::Project {
        refuse_global_name(roots, &name)?;
    }

    // A swap that did not end is finished or undone before what is installed
    // is looked at.
    let put_back = tidy(&root, &roots.installs_root);
    let target = root.join(&name);
    let (before, installed, kind) =
        Installation::replaced_by(roots, &target, &name, version.as_deref(), force)
            .map_err(|error| saying_put_back(error, &put_back))?;
    let parts = PartsListing::of(&plugin);
    let changes = installed.changes(&parts, &staged.copy);
    // A project plugin whose folder is pinned loads without asking.
    let pin = trust_key(scope, &target, &name).and_then(|key| request.pins.get(&key));
    let trusted_already = pin == Some(&content_hash);
    let trusted_now =
        !trusted_already && matches!(&before, TargetSeen::Hashed(hash) if pin == Some(hash));
    let sandbox = PlanSandbox::of(request.sandbox, capability_io::sandbox::support());
    let mut warnings: Vec<String> = put_back.iter().map(|name| put_back_words(name)).collect();
    warnings.extend(sandbox.warning(&outside_names(&parts)));
    warnings.extend(parts_off(&plugin));
    warnings.extend(reaches_outside(&plugin));
    warnings.extend(source_warnings(&name, &staged.provenance));
    warnings.extend(installed.warnings(version.as_deref(), &staged.provenance));
    if trusted_now {
        warnings.push("it is trusted now: the update makes it ask again".to_owned());
    }
    if trusted_already {
        warnings.push("this content is trusted already, so it loads without asking".to_owned());
    }
    // What a change line shows may be a part that goes.
    let cut_name = changes.files.as_ref().is_some_and(FileChanges::cuts_a_name);
    if parts.cuts_a_line() || installed.parts.cuts_a_line() || cut_name {
        warnings.push("a line of it is too long to show whole".to_owned());
    }
    let provenance = staged.provenance;
    let plan = InstallPlan::new(
        PlanSubject {
            name,
            scope,
            kind,
            from: provenance
                .origin
                .words(provenance.url.as_deref(), provenance.subdir.as_deref()),
            release: provenance.release.clone(),
            version,
            commit: provenance.commit.clone(),
            parts,
            sandbox,
            warnings,
            changes,
            trusted_already,
        },
        content_hash,
    );
    Ok(Prepared {
        plan,
        _staging: staging,
        staged: staged.copy,
        roots: roots.clone(),
        provenance,
        before,
        sandbox: request.sandbox.cloned(),
    })
}

impl Prepared {
    /// What would be installed.
    #[must_use]
    pub fn plan(&self) -> &InstallPlan {
        &self.plan
    }

    /// Install what the plan shows, check it and report. A global plugin is
    /// probed (its hooks run); a project plugin only has its schema half
    /// checked, because nothing of an untrusted plugin runs. `secret_env` is
    /// the variables of lulu's environment its secrets may be read from.
    ///
    /// # Errors
    ///
    /// Nothing was installed: the consent is another plan's, another install
    /// runs, or the fetched copy or the installed plugin changed since the
    /// plan was made. A plugin that installed and fails its check is an
    /// [`AddReport`] that [`failed`](AddReport::failed), not an error.
    pub async fn apply(
        self,
        consent: Consent,
        secret_env: &[String],
    ) -> Result<AddReport, InstallError> {
        if !self.plan.is_agreed_by(&consent) {
            return Err(InstallError::ConsentForAnother);
        }
        let Self {
            plan,
            _staging: staging,
            staged,
            roots,
            provenance,
            before,
            sandbox,
        } = self;
        let (name, scope) = (plan.name.clone(), plan.scope);
        let root = make_root(&roots, scope)?;
        let _lock = InstallLock::take_within(&roots.installs_root, &root, BUSY_WAIT).await?;
        let put_back = settle_swaps(&root);
        if !std::fs::symlink_metadata(&staged).is_ok_and(|metadata| metadata.is_dir()) {
            return Err(InstallError::StageGone);
        }
        if content_hash(&staged).as_deref() != Some(plan.content_hash()) {
            return Err(InstallError::StageChanged);
        }
        let target = root.join(&name);
        if TargetSeen::of(&target)? != before {
            return Err(InstallError::InstalledChanged { name });
        }
        if scope == Scope::Project {
            refuse_global_name(&roots, &name)?;
        }
        place(&roots, &root, &name, &staged, plan.content_hash(), &before)?;
        drop(staging);
        keep_record(
            &roots.installs_root,
            &switch_key(&target),
            provenance,
            plan.version.clone(),
            plan.content_hash().to_owned(),
        );

        let Some(found) = discover(&roots)
            .into_iter()
            .find(|entry| entry.dir == target)
        else {
            return Err(InstallError::Lost { name });
        };
        let run_hooks = scope == Scope::Global;
        let check = probe::check(&found, &roots, run_hooks, secret_env, sandbox.as_ref()).await;
        let Discovered::Loaded(plugin) = &found.discovered else {
            return Err(InstallError::Unloadable { name });
        };
        let installed = match plan.kind {
            PlanKind::New => Installed::New,
            PlanKind::Update { before } => Installed::Updated {
                from: before.version,
                to: plan.version,
            },
            PlanKind::Replace { .. } => Installed::Replaced,
        };
        let mut report = AddReport::of(plugin, name, scope, target, installed, check);
        report.put_back = put_back;
        Ok(report)
    }
}

/// What is said of a plugin lulu put back in its root.
pub(super) fn put_back_words(name: &str) -> String {
    format!("{name} was put back: an update of it that did not end had moved it aside")
}

/// A refusal of an install that had already put plugins back says so too.
fn saying_put_back(error: InstallError, put_back: &[String]) -> InstallError {
    if put_back.is_empty() {
        return error;
    }
    let words: Vec<String> = put_back.iter().map(|name| put_back_words(name)).collect();
    InstallError::AfterPutBack {
        words: words.join("; "),
        error: Box::new(error),
    }
}

/// A fresh staging folder in lulu's home.
pub(super) fn new_staging(roots: &Roots) -> Result<Staging, InstallError> {
    let stages = stages_dir(&roots.installs_root);
    secure_storage::ensure_private_dir(&stages).map_err(|error| InstallError::Staging {
        root: stages.clone(),
        error,
    })?;
    Staging::new(&stages, &roots.installs_root)
}

/// Put the fetched copy at `staged`, which holds `content_hash`, in place of
/// what `before` says stands there in `root`. It lands in a staging folder of
/// the root first, for the moment it takes: the rename into place must be on
/// one file system.
fn place(
    roots: &Roots,
    root: &Path,
    name: &str,
    staged: &Path,
    plan: &str,
    before: &TargetSeen,
) -> Result<(), InstallError> {
    let landing = Staging::landing(root, &roots.installs_root)?;
    let landed = landing.dir.join(name);
    carry(staged, &landed)?;
    if content_hash(&landed).as_deref() != Some(plan) {
        return Err(InstallError::StageChanged);
    }
    let target = root.join(name);
    if *before == TargetSeen::Absent {
        std::fs::rename(&landed, &target).map_err(|error| InstallError::Place { error })
    } else {
        swap(root, name, &landed, &target)
    }
}

/// Fetch `request`'s source into `staging`, and copy the plugin it holds into
/// a stage of its own.
async fn stage(request: PrepareRequest<'_>, staging: &Path) -> Result<StagedCopy, InstallError> {
    let PrepareRequest {
        source,
        registry,
        roots,
        scope,
        ..
    } = request;
    // Git blocks while it fetches: it runs off the async thread.
    let Fetched {
        folder,
        dir: from,
        asked,
        provenance,
    } = {
        let (source, registry, dir) = (source.clone(), registry.to_owned(), staging.to_path_buf());
        tokio::task::spawn_blocking(move || fetch(&source, &registry, &dir))
            .await
            .map_err(|error| InstallError::FetchStopped { error })??
    };
    if !valid_name(&folder) || (scope == Scope::Global && folder == DATA_FOLDER) {
        return Err(InstallError::NotPluginName { folder });
    }
    let stage_base = staging.join("stage");
    let copy = stage_base.join("plugins").join(&folder);
    std::fs::create_dir_all(stage_base.join("plugins"))
        .map_err(|error| InstallError::StageFolder { error })?;
    source::copy_tree(&from, &copy)?;
    // The plugin is copied out: the clones, whose configuration holds the
    // address they came from, go now and not when the install ends.
    for fetched in [CLONE_DIR, REGISTRY_DIR] {
        let _ = std::fs::remove_dir_all(staging.join(fetched));
    }
    let stage_roots = Roots {
        roots: vec![RootSpec {
            base: stage_base,
            relative: "plugins",
            scope,
        }],
        data_root: roots.data_root.clone(),
        checks_root: roots.checks_root.clone(),
        installs_root: roots.installs_root.clone(),
        trust_root: roots.trust_root.clone(),
    };
    Ok(StagedCopy {
        folder,
        copy,
        roots: stage_roots,
        asked,
        provenance,
    })
}

/// The plugin the stage holds, as the loader reads it, and the hash of what
/// was read: the folder is hashed before and after, so the hash is of the
/// content the plan describes.
fn read_staged(staged: &StagedCopy) -> Result<(String, Box<Plugin>), InstallError> {
    let folder = staged.folder.clone();
    let hash = content_hash(&staged.copy).ok_or_else(|| InstallError::Unhashable {
        path: staged.copy.clone(),
    })?;
    let Some(found) = discover(&staged.roots).into_iter().next() else {
        return Err(InstallError::NothingFound { folder });
    };
    let plugin = match found.discovered {
        Discovered::Loaded(plugin) => plugin,
        Discovered::Rejected(rejection) => {
            return Err(InstallError::Rejected {
                folder,
                reason: rejection.reason,
            });
        }
        Discovered::Shadowed => return Err(InstallError::Shadowed { folder }),
    };
    if content_hash(&staged.copy).as_ref() != Some(&hash) {
        return Err(InstallError::StageChanged);
    }
    Ok((hash, plugin))
}

/// A release the registry lists is installed only when the `plugin.json`
/// fetched says it is that release.
fn refuse_other_version(
    name: &str,
    asked: Option<&str>,
    found: Option<&str>,
) -> Result<(), InstallError> {
    match asked {
        Some(asked) if found != Some(asked) => Err(InstallError::VersionMismatch {
            name: name.to_owned(),
            asked: shown_version(asked),
            found: found.map_or_else(|| "no version".to_owned(), shown_version),
        }),
        _ => Ok(()),
    }
}

/// A project plugin may not take the name of a global one.
fn refuse_global_name(roots: &Roots, name: &str) -> Result<(), InstallError> {
    if let Ok(global) = spec_of(roots, Scope::Global) {
        let taken = global.base.join(global.relative).join(name);
        // Anything of the name, a link included, is the global plugin's.
        if std::fs::symlink_metadata(taken).is_ok() {
            return Err(InstallError::GlobalWins {
                name: name.to_owned(),
            });
        }
    }
    Ok(())
}

/// The plugin installed where the new one goes, when one is.
struct Installation {
    /// Its folder, when there is one.
    dir: Option<PathBuf>,
    version: Option<String>,
    parts: PartsListing,
    record: Option<InstallRecord>,
    /// The folder is no longer what the record says was installed.
    changed: bool,
}

impl Installation {
    /// What stands at `target`, and as what a new plugin `name` at `version`
    /// may take its place.
    fn replaced_by(
        roots: &Roots,
        target: &Path,
        name: &str,
        version: Option<&str>,
        force: bool,
    ) -> Result<(TargetSeen, Self, PlanKind), InstallError> {
        let before = TargetSeen::of(target)?;
        let installed = Self::at(roots, target, &before);
        let kind = installed.kind(name, version, force)?;
        Ok((before, installed, kind))
    }

    fn at(roots: &Roots, target: &Path, seen: &TargetSeen) -> Self {
        let mut installation = Self {
            dir: None,
            version: None,
            parts: PartsListing::default(),
            record: None,
            changed: false,
        };
        if *seen == TargetSeen::Absent {
            return installation;
        }
        installation.dir = Some(target.to_path_buf());
        installation.record = InstallRecord::read(&roots.installs_root, &switch_key(target));
        installation.changed = installation.record.as_ref().is_some_and(
            |record| !matches!(seen, TargetSeen::Hashed(hash) if *hash == record.content_hash),
        );
        let found = discover(roots)
            .into_iter()
            .find(|entry| entry.dir == target);
        if let Some(plugin) = found.as_ref().and_then(|found| found.plugin()) {
            installation.version.clone_from(&plugin.manifest.version);
            installation.parts = PartsListing::of(plugin);
        }
        installation
    }

    /// Whether the new plugin may take this one's place, and as what.
    fn kind(
        &self,
        name: &str,
        incoming: Option<&str>,
        force: bool,
    ) -> Result<PlanKind, InstallError> {
        if self.dir.is_none() {
            return Ok(PlanKind::New);
        }
        let before = Before {
            version: self.version.clone(),
            commit: self
                .unchanged_record()
                .and_then(|record| record.commit.clone()),
        };
        if force {
            return Ok(PlanKind::Replace { before });
        }
        let installed = self.version.as_deref();
        match (installed, incoming) {
            (Some(installed), Some(incoming)) if is_greater(incoming, installed) => {
                Ok(PlanKind::Update { before })
            }
            _ => Err(InstallError::NotGreater {
                name: name.to_owned(),
                installed: installed.map(shown_version),
                incoming: incoming.map(shown_version),
            }),
        }
    }

    /// How the plugin in `staged`, listing `parts`, differs from this one.
    fn changes(&self, parts: &PartsListing, staged: &Path) -> PlanChanges {
        let Some(dir) = &self.dir else {
            return PlanChanges::default();
        };
        PlanChanges {
            parts: parts.changes_from(&self.parts),
            files: FileDigests::of(dir)
                .zip(FileDigests::of(staged))
                .map(|(before, now)| now.changes_from(&before)),
        }
    }

    /// The record, while it still speaks for the folder.
    fn unchanged_record(&self) -> Option<&InstallRecord> {
        self.record.as_ref().filter(|_| !self.changed)
    }

    /// What the plan warns of the installed copy: that it was changed since,
    /// that the new one comes from elsewhere, or that a registry now gives the
    /// installed version another commit.
    fn warnings(&self, version: Option<&str>, provenance: &Provenance) -> Vec<String> {
        let mut warnings = Vec::new();
        if self.changed {
            warnings.push("the installed copy was changed since it was installed".to_owned());
        }
        if let Some(record) = &self.record {
            let was = (&record.origin, &record.url, &record.subdir);
            if was != (&provenance.origin, &provenance.url, &provenance.subdir) {
                warnings.push(format!(
                    "it was installed from {}, and this one comes from {}",
                    record
                        .origin
                        .words(record.url.as_deref(), record.subdir.as_deref()),
                    provenance
                        .origin
                        .words(provenance.url.as_deref(), provenance.subdir.as_deref())
                ));
            }
        }
        warnings.extend(self.moved_commit(version, provenance));
        warnings
    }

    /// The warning for a registry that now gives this version another commit
    /// than the one it was installed from.
    fn moved_commit(&self, version: Option<&str>, provenance: &Provenance) -> Option<String> {
        if !matches!(provenance.origin, Origin::Registry { .. }) {
            return None;
        }
        let record = self.unchanged_record()?;
        let version = version.filter(|version| record.version.as_deref() == Some(version))?;
        let (old, new) = record.commit.as_deref().zip(provenance.commit.as_deref())?;
        (old != new).then(|| {
            format!(
                "{} is installed from commit {}, and the registry now gives it {}",
                shown_version(version),
                short(old),
                short(new)
            )
        })
    }
}

/// The parts of `plugin` that are off, or a gate that denies every call: the
/// listing leaves them out, and a person should know they were there.
pub(crate) fn parts_off(plugin: &Plugin) -> impl Iterator<Item = String> + '_ {
    plugin
        .findings
        .iter()
        .filter(|finding| matches!(finding.rung, Rung::TypeInvalid | Rung::GateClosed))
        .map(|finding| format!("part of it is off: {}", shown(&finding.message)))
}

/// What the plan warns of where the plugin comes from: an address anyone on
/// the way can answer for, and a release nothing holds to its content.
fn source_warnings(name: &str, provenance: &Provenance) -> Vec<String> {
    let listed = matches!(provenance.origin, Origin::Registry { .. });
    let unchecked = provenance
        .over
        .iter()
        .find(|transport| matches!(transport, Transport::Git | Transport::Http));
    let mut warnings: Vec<String> = unchecked
        .map(|transport| {
            format!(
                "fetched over {}, which checks nothing: anyone between you and the host can \
                 change what arrives",
                transport.as_str()
            )
        })
        .into_iter()
        .collect();
    if listed {
        match &provenance.release {
            PlanRelease::DefaultBranch => warnings.push(format!(
                "the registry lists no release of {name}: this is its default branch as it is now"
            )),
            PlanRelease::Tag(tag) => warnings.push(format!(
                "this registry pins no commits: whoever owns the repository can move the tag {}",
                shown(tag)
            )),
            PlanRelease::Pinned | PlanRelease::Ref(_) | PlanRelease::Folder => {}
        }
    }
    warnings
}

/// Keep what the plugin at `plugin` was installed from. The plugin is in place
/// whatever happens here: a record that cannot be written is left out, and no
/// older one stays to speak for the new folder.
fn keep_record(
    installs_root: &Path,
    plugin: &str,
    provenance: Provenance,
    version: Option<String>,
    content_hash: String,
) {
    let Provenance {
        origin,
        url,
        subdir,
        requested,
        commit,
        release: _,
        over: _,
    } = provenance;
    let record = InstallRecord {
        plugin: plugin.to_owned(),
        installed_at: InstallRecord::now(),
        origin,
        url,
        subdir,
        requested,
        commit,
        version,
        content_hash,
    };
    if let Err(error) = record.write(installs_root) {
        InstallRecord::forget(installs_root, plugin);
        tracing::warn!(plugin, %error, "could not keep what a plugin was installed from");
    }
}

#[cfg(test)]
mod tests;
