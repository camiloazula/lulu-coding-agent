//! What an install would do, said before it does it: the plan a person agrees
//! to, its lines and its question, and the consent that lets it be applied.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

use capabilities_core::sandbox::{Support, PLATFORM_HAS_SANDBOX};

use super::parts_listing::{bare_version, shown, shown_version, FileChanges, PartsListing};
use crate::plugin::Scope;
use crate::sheet::one_line;

use super::InstallError;

/// What stands where the version of a plugin that declares none would.
const NO_VERSION: &str = "no version";

/// Tells one plan from another, so a consent answers one only.
static PLANS: AtomicU64 = AtomicU64::new(0);

/// What was installed where the plugin goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Before {
    pub version: Option<String>,
    /// The commit its install record holds.
    pub commit: Option<String>,
}

/// What the install does to the plugin root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanKind {
    /// No plugin of that name is there.
    New,
    /// A greater `version` replaces the installed one.
    Update { before: Before },
    /// `--force` replaces what is there.
    Replace { before: Before },
}

/// Which release the fetched copy is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanRelease {
    /// The commit the registry pins.
    Pinned,
    /// The tag the registry's release is.
    Tag(String),
    /// The tag or branch the person named with a repository.
    Ref(String),
    /// The default branch, as it was when fetched.
    DefaultBranch,
    /// A folder of this machine.
    Folder,
}

impl PlanRelease {
    /// What follows the source on the `from:` line; a folder's source says it
    /// is one itself.
    fn words(&self) -> Option<String> {
        match self {
            Self::Pinned => Some("pinned by the registry".to_owned()),
            Self::Tag(tag) => Some(format!("tag {}", shown(tag))),
            Self::Ref(named) => Some(format!("ref {}", shown(named))),
            Self::DefaultBranch => Some("the default branch as it is now".to_owned()),
            Self::Folder => None,
        }
    }
}

/// What the OS sandbox does around the plugin's hooks and servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanSandbox {
    On,
    /// The person turned it off, or the caller gave no settings for it.
    Off,
    Unavailable {
        reason: String,
    },
}

impl PlanSandbox {
    /// The sandbox as `settings` have it on a machine where it stands as
    /// `support`.
    pub(crate) fn of(
        settings: Option<&capabilities_core::sandbox::Settings>,
        support: Support,
    ) -> Self {
        match (settings, support) {
            (Some(settings), Support::Available { .. }) if settings.enabled => Self::On,
            (Some(settings), Support::Unavailable { reason }) if settings.enabled => {
                Self::Unavailable {
                    reason: one_line(&reason),
                }
            }
            _ => Self::Off,
        }
    }

    /// What a plan and a trust warn of, for a plugin whose servers `outside`
    /// run outside the sandbox. A platform that has a sandbox starts nothing
    /// it cannot put in it; one that has none runs everything without.
    pub(crate) fn warning(&self, outside: &[String]) -> Option<String> {
        match self {
            Self::On => None,
            Self::Off => Some(
                "the OS sandbox is off: its hooks and servers run with your full access".to_owned(),
            ),
            Self::Unavailable { reason } if PLATFORM_HAS_SANDBOX => {
                let mut words = format!(
                    "the OS sandbox is unavailable here ({reason}): its hooks and servers will \
                     not start"
                );
                match outside {
                    [] => {}
                    [server] => {
                        let _ = write!(words, ", but {server}, which runs outside it");
                    }
                    servers => {
                        let _ = write!(words, ", but {}, which run outside it", servers.join(", "));
                    }
                }
                Some(words)
            }
            Self::Unavailable { reason } => Some(format!(
                "the OS sandbox is unavailable here ({reason}): its hooks and servers run without \
                 one"
            )),
        }
    }
}

/// What differs from the installed plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanChanges {
    /// The parts that are new or gone, one line each.
    pub parts: Vec<String>,
    /// `None` for a new plugin, and when the installed folder cannot be read.
    pub files: Option<FileChanges>,
}

/// One line of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanLine {
    pub text: String,
    /// The line is a warning: a client draws it as one.
    pub warns: bool,
}

/// What a plan is made of, but for what ties a consent to it.
#[derive(Debug)]
pub(crate) struct PlanSubject {
    pub(crate) name: String,
    pub(crate) scope: Scope,
    pub(crate) kind: PlanKind,
    pub(crate) from: String,
    pub(crate) release: PlanRelease,
    pub(crate) version: Option<String>,
    pub(crate) commit: Option<String>,
    pub(crate) parts: PartsListing,
    pub(crate) sandbox: PlanSandbox,
    pub(crate) warnings: Vec<String>,
    pub(crate) changes: PlanChanges,
    /// The plugin is a project one that will load without being trusted anew:
    /// this very content is pinned.
    pub(crate) trusted_already: bool,
}

/// What an install would do.
#[derive(Debug)]
pub struct InstallPlan {
    pub name: String,
    pub scope: Scope,
    pub kind: PlanKind,
    /// The registry's plugin, the repository or the folder, as it is shown.
    pub from: String,
    pub release: PlanRelease,
    /// The fetched `plugin.json`'s `version`.
    pub version: Option<String>,
    /// The commit fetched; `None` for a folder.
    pub commit: Option<String>,
    pub parts: PartsListing,
    pub sandbox: PlanSandbox,
    pub warnings: Vec<String>,
    pub changes: PlanChanges,
    trusted_already: bool,
    content_hash: String,
    serial: u64,
}

/// A yes to one [`InstallPlan`]: only its own methods make one, and
/// `apply` takes no other plan's.
#[derive(Debug)]
pub struct Consent {
    content_hash: String,
    serial: u64,
}

/// What the person said on the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConsentFlags {
    /// `--yes`: install without being asked.
    pub yes: bool,
    /// `--allow-outside-sandbox`: a server may run outside the OS sandbox.
    pub outside_sandbox: bool,
}

impl InstallPlan {
    pub(crate) fn new(subject: PlanSubject, content_hash: String) -> Self {
        let PlanSubject {
            name,
            scope,
            kind,
            from,
            release,
            version,
            commit,
            parts,
            sandbox,
            warnings,
            changes,
            trusted_already,
        } = subject;
        Self {
            name,
            scope,
            kind,
            from,
            release,
            version,
            commit,
            parts,
            sandbox,
            warnings,
            changes,
            trusted_already,
            content_hash,
            serial: PLANS.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// The hash the fetched copy must still have when it is applied.
    pub(crate) fn content_hash(&self) -> &str {
        &self.content_hash
    }

    pub(crate) fn is_agreed_by(&self, consent: &Consent) -> bool {
        consent.serial == self.serial && consent.content_hash == self.content_hash
    }

    /// The servers that would run outside the OS sandbox, by name.
    #[must_use]
    pub fn outside_servers(&self) -> Vec<String> {
        outside_names(&self.parts)
    }

    /// The consent of a person who was asked [`Self::question`], which names
    /// every server that runs outside the OS sandbox, and said yes.
    #[must_use]
    pub fn agreed_by_answer(&self) -> Consent {
        Consent {
            content_hash: self.content_hash.clone(),
            serial: self.serial,
        }
    }

    /// The consent the command line gave.
    ///
    /// # Errors
    ///
    /// It did not say yes, or a server runs outside the OS sandbox and it did
    /// not allow that.
    pub fn agreed_by_flags(&self, flags: ConsentFlags) -> Result<Consent, InstallError> {
        if !flags.yes {
            return Err(InstallError::NotAgreed);
        }
        let outside = self.outside_servers();
        if !outside.is_empty() && !flags.outside_sandbox {
            return Err(InstallError::OutsideSandboxNotAgreed {
                servers: outside.join(", "),
            });
        }
        Ok(self.agreed_by_answer())
    }

    /// The question a person answers, after [`Self::lines`]. It holds no
    /// version that could pass for words of its own.
    #[must_use]
    pub fn question(&self) -> String {
        let name = &self.name;
        let new = self.version.as_deref();
        // What the question says of a version: bare, or nothing at all.
        let asked = |version: Option<&str>| {
            version
                .map_or(Some(NO_VERSION), bare_version)
                .map(str::to_owned)
        };
        let mut question = match &self.kind {
            PlanKind::New => match new.and_then(bare_version) {
                Some(version) => format!("Install {name} {version}?"),
                None => format!("Install {name}?"),
            },
            PlanKind::Update { before } => match asked(before.version.as_deref()).zip(asked(new)) {
                Some((old, new)) => format!("Update {name} from {old} to {new}?"),
                None => format!("Update {name}?"),
            },
            PlanKind::Replace { before } => {
                match asked(before.version.as_deref()).zip(asked(new)) {
                    Some((old, new)) => format!("Replace {name} {old} with {new}?"),
                    None => format!("Replace {name}?"),
                }
            }
        };
        question.push_str(&outside_sentence(&self.outside_servers()));
        if self.scope == Scope::Global && !self.parts.hooks.is_empty() {
            question.push_str(" Its hooks run once now, to check them.");
        }
        question
    }

    /// The first line: the plugin, its version and what is done with it.
    fn heading(&self) -> String {
        let name = &self.name;
        let scope = self.scope.as_str();
        let new = self.version.as_deref().map(shown_version);
        let change = |before: &Before| {
            let old = before.version.as_deref().map(shown_version);
            format!(
                "{name} {} → {}",
                old.as_deref().unwrap_or(NO_VERSION),
                new.as_deref().unwrap_or(NO_VERSION)
            )
        };
        match &self.kind {
            PlanKind::New => match &new {
                Some(version) => format!("{name} {version}, a new {scope} plugin"),
                None => format!("{name}, a new {scope} plugin"),
            },
            PlanKind::Update { before } => {
                format!("{}, an update of the {scope} plugin", change(before))
            }
            PlanKind::Replace { before } => {
                format!("{}, replacing the {scope} plugin (--force)", change(before))
            }
        }
    }

    /// Where it comes from: the source, the commit (and the one installed,
    /// when it is another) and which release that is.
    fn source_line(&self) -> String {
        let mut line = format!("  from: {}", self.from);
        let old = match &self.kind {
            PlanKind::New => None,
            PlanKind::Update { before } | PlanKind::Replace { before } => before.commit.as_deref(),
        };
        if let Some(commit) = &self.commit {
            line.push_str(" · commit ");
            if let Some(old) = old.filter(|old| old != commit) {
                let _ = write!(line, "{} → ", short(old));
            }
            line.push_str(&short(commit));
        }
        if let Some(words) = self.release.words() {
            let _ = write!(line, " ({words})");
        }
        line
    }

    /// The plan, line by line, as every client shows it.
    #[must_use]
    pub fn lines(&self) -> Vec<PlanLine> {
        let mut lines = vec![self.heading(), self.source_line()];
        lines.extend(
            self.changes
                .parts
                .iter()
                .map(|change| format!("  changed: {change}")),
        );
        if let Some(files) = &self.changes.files {
            lines.push(format!("  files: {}", files.words()));
        }
        lines.extend(self.parts.lines());
        let mut lines: Vec<PlanLine> = lines
            .into_iter()
            .map(|text| PlanLine { text, warns: false })
            .collect();
        lines.extend(self.warnings.iter().map(|warning| PlanLine {
            text: format!("  warning: {warning}"),
            warns: true,
        }));
        if self.scope == Scope::Project && !self.trusted_already {
            lines.push(PlanLine {
                text: format!(
                    "  nothing of it runs until you trust it: /plugins trust {}",
                    self.name
                ),
                warns: false,
            });
        }
        lines
    }
}

/// The servers of `parts` that run outside the OS sandbox, by name.
pub(crate) fn outside_names(parts: &PartsListing) -> Vec<String> {
    parts
        .outside_sandbox
        .iter()
        .map(|outside| shown(&outside.server))
        .collect()
}

/// What a question says of the servers that run outside the OS sandbox, after
/// its first sentence; nothing when there is none.
pub(crate) fn outside_sentence(servers: &[String]) -> String {
    match servers {
        [] => String::new(),
        [server] => format!(" Its server {server} runs outside the OS sandbox."),
        servers => format!(
            " Its servers {} run outside the OS sandbox.",
            servers.join(", ")
        ),
    }
}

/// A commit's first twelve digits.
pub(crate) fn short(commit: &str) -> String {
    commit.chars().take(12).collect()
}

#[cfg(test)]
mod tests;
