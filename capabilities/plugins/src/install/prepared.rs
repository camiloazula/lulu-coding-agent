//! An install in two steps: [`prepare`] fetches and reads the plugin, running
//! nothing of it, and says what would be installed; [`Prepared::apply`] puts
//! exactly that in place, when the person agreed to it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use capabilities_core::sandbox::Settings;

use crate::discovery::{discover, RootSpec, Roots, DATA_FOLDER};
use crate::manifest::valid_name;
use crate::plugin::{Discovered, Plugin, Rung, Scope};
use crate::probe;
use crate::sheet::one_line;
use crate::source::{self, Source, Transport};
use crate::trust::{content_hash, fingerprint, switch_key, trust_key, Fingerprint};

use super::fetch::{fetch, Fetched, Provenance};
use super::parts_listing::{FileDigests, PartsListing};
use super::plan::{
    short, Before, Consent, InstallPlan, PlanChanges, PlanKind, PlanRelease, PlanSandbox,
    PlanSubject,
};
use super::semver::is_greater;
use super::staging::{swap, InstallLock, Staging};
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
    let staging = Staging::new(&root, &roots.installs_root)?;
    let staged = stage(request, &staging.dir).await?;
    let (content_hash, plugin) = read_staged(&staged)?;
    let name = plugin.name.clone();
    let version = plugin.manifest.version.clone();
    refuse_other_version(&name, staged.asked.as_deref(), version.as_deref())?;
    if scope == Scope::Project {
        refuse_global_name(roots, &name)?;
    }

    let target = root.join(&name);
    let before = TargetSeen::of(&target)?;
    let installed = Installation::at(roots, &target, &before);
    let kind = installed.kind(&name, version.as_deref(), force)?;
    let parts = PartsListing::of(&plugin);
    let changes = installed.changes(&parts, &staged.copy);
    // A project plugin whose folder is pinned loads without asking.
    let pin = trust_key(scope, &target, &name).and_then(|key| request.pins.get(&key));
    let trusted_already = pin == Some(&content_hash);
    let trusted_now =
        !trusted_already && matches!(&before, TargetSeen::Hashed(hash) if pin == Some(hash));
    let sandbox = PlanSandbox::of(request.sandbox, capability_io::sandbox::support());
    let mut warnings: Vec<String> = sandbox.warning().into_iter().collect();
    warnings.extend(parts_off(&plugin));
    warnings.extend(source_warnings(request.registry, &name, &staged.provenance));
    warnings.extend(installed.moved_commit(version.as_deref(), &staged.provenance));
    if trusted_now {
        warnings.push("it is trusted now: the update makes it ask again".to_owned());
    }
    if trusted_already {
        warnings.push("this content is trusted already, so it loads without asking".to_owned());
    }
    if parts.cuts_a_command() {
        warnings.push("a command of it is too long to show whole".to_owned());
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
        let _lock = InstallLock::take(&roots.installs_root, &root)?;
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
        if before == TargetSeen::Absent {
            std::fs::rename(&staged, &target).map_err(|error| InstallError::Place { error })?;
        } else {
            swap(&root, &name, &staged, &target)?;
        }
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
        Ok(AddReport::of(plugin, name, scope, target, installed, check))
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
            asked: one_line(asked),
            found: found.map_or_else(|| "no version".to_owned(), one_line),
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
}

impl Installation {
    fn at(roots: &Roots, target: &Path, seen: &TargetSeen) -> Self {
        let mut installation = Self {
            dir: None,
            version: None,
            parts: PartsListing::default(),
            record: None,
        };
        if *seen == TargetSeen::Absent {
            return installation;
        }
        installation.dir = Some(target.to_path_buf());
        installation.record = InstallRecord::read(&roots.installs_root, &switch_key(target));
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
                .record
                .as_ref()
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
                installed: installed.map(str::to_owned),
                incoming: incoming.map(str::to_owned),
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

    /// The warning for a registry that now gives this version another commit
    /// than the one it was installed from.
    fn moved_commit(&self, version: Option<&str>, provenance: &Provenance) -> Option<String> {
        if !matches!(provenance.origin, Origin::Registry { .. }) {
            return None;
        }
        let record = self.record.as_ref()?;
        let version = version.filter(|version| record.version.as_deref() == Some(version))?;
        let (old, new) = record.commit.as_deref().zip(provenance.commit.as_deref())?;
        (old != new).then(|| {
            format!(
                "{} is installed from commit {}, and the registry now gives it {}",
                one_line(version),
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
        .map(|finding| format!("part of it is off: {}", one_line(&finding.message)))
}

/// What the plan warns of where the plugin comes from: an address anyone on
/// the way can answer for, and a release nothing holds to its content.
fn source_warnings(registry: &str, name: &str, provenance: &Provenance) -> Vec<String> {
    let listed = matches!(provenance.origin, Origin::Registry { .. });
    let addresses = [provenance.url.as_deref(), listed.then_some(registry)];
    let unchecked = addresses
        .into_iter()
        .flatten()
        .map(Transport::of)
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
                one_line(tag)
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
