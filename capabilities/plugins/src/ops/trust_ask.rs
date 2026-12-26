//! Trusting a project plugin, in two steps: [`ask`] lists what would be
//! pinned and makes the question, and [`TrustAsk::confirm`] pins exactly
//! that. Taking a pin away ([`untrust`]) asks nothing.

use std::path::PathBuf;

use super::{
    find, folder_label, skills_words, Change, Place, PluginFormNext, PluginOpError, Saved,
};
use crate::config_access::PluginsConfigExt as _;
use crate::install::{
    outside_names, outside_sentence, parts_off, reaches_outside, shown_version, FileDigests,
    PartsListing, PlanLine, PlanSandbox,
};
use crate::plugin::{Discovered, Found, Plugin, Scope};
use crate::trust::{content_hash, TrustedListing};

/// A trust waiting on its question. Only `/plugins trust` makes one, and only
/// its [`Self::confirm`] pins a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustAsk {
    pub name: String,
    /// The plugin's folder.
    pub dir: PathBuf,
    /// What a client asks, after [`Self::lines`].
    pub question: String,
    /// What would be trusted, listed before the question.
    pub lines: Vec<PlanLine>,
    listing: Box<TrustedListing>,
}

impl TrustAsk {
    /// The question was answered yes: pin the content that was listed, if the
    /// folder `place` lists by that name still holds it.
    #[must_use]
    pub fn confirm(&self, place: &Place<'_>) -> PluginFormNext {
        match self.pin(place) {
            Ok(saved) => PluginFormNext::Save(saved),
            Err(error) => PluginFormNext::Refuse(error.to_string()),
        }
    }

    fn pin(&self, place: &Place<'_>) -> Result<Saved, PluginOpError> {
        let TrustedListing {
            plugin: key,
            content_hash: listed,
            ..
        } = self.listing.as_ref();
        let found = place.found();
        let same_plugin = project_plugin(&found, &self.name, true)
            .is_ok_and(|project| project.entry.dir == self.dir && project.key == *key);
        if !same_plugin || content_hash(&self.dir).as_ref() != Some(listed) {
            return Err(PluginOpError::ChangedWhileAsked {
                name: self.name.clone(),
            });
        }
        let skills_before = place.skill_names(place.config);
        let changes = vec![Change::Pin {
            key: key.clone(),
            hash: listed.clone(),
        }];
        let skills = skills_words(place, skills_before, &changes);
        let trust_root = place.roots().trust_root;
        if let Err(error) = self.listing.write(&trust_root) {
            // The pin stands without it: the next change is then not listed.
            tracing::warn!(%error, "could not keep what a trusted plugin held");
            TrustedListing::forget(&trust_root, key);
        }
        let name = &self.name;
        let words = format!(
            "Trusted plugin {name}: its hooks, skills and servers run without asking.{skills}"
        );
        Ok(Saved { changes, words })
    }
}

/// A loaded project plugin, the only kind that is trusted or untrusted.
struct ProjectPlugin<'a> {
    entry: &'a Found,
    plugin: &'a Plugin,
    /// Its trust key.
    key: String,
}

/// The project plugin `name` of `found`, to be trusted (or, `trust` being
/// false, untrusted).
fn project_plugin<'a>(
    found: &'a [Found],
    name: &str,
    trust: bool,
) -> Result<ProjectPlugin<'a>, PluginOpError> {
    let entry = find(found, name).ok_or_else(|| PluginOpError::Unknown {
        name: name.to_owned(),
    })?;
    let plugin = match &entry.discovered {
        Discovered::Shadowed => {
            return Err(PluginOpError::Shadowed {
                name: name.to_owned(),
            })
        }
        Discovered::Rejected(rejection) => {
            return Err(PluginOpError::TrustRejected {
                name: name.to_owned(),
                reason: rejection.reason.clone(),
            });
        }
        Discovered::Loaded(plugin) => plugin,
    };
    match entry.trust_key() {
        Some(key) if entry.scope == Scope::Project => Ok(ProjectPlugin { entry, plugin, key }),
        _ => {
            let name = name.to_owned();
            Err(if trust {
                PluginOpError::GlobalTrusted { name }
            } else {
                PluginOpError::GlobalUntrusted { name }
            })
        }
    }
}

/// What trusting the project plugin `name` would pin, and the question.
/// Nothing is pinned here.
///
/// # Errors
///
/// No listed plugin has the name, it is a global plugin, shadowed or
/// rejected, its folder cannot be hashed, or it changed while it was read.
pub(super) fn ask(name: &str, place: &Place<'_>) -> Result<TrustAsk, PluginOpError> {
    let unhashable = || PluginOpError::Unhashable {
        name: name.to_owned(),
    };
    let found = place.found();
    let dir = project_plugin(&found, name, true)?.entry.dir.clone();
    let hash = content_hash(&dir).ok_or_else(unhashable)?;
    // Loaded after the folder is hashed, and hashed again after the load:
    // what is listed is what a yes pins.
    let found = place.found();
    let project = project_plugin(&found, name, true)?;
    let parts = PartsListing::of(project.plugin);
    let files = FileDigests::of(&dir).ok_or_else(unhashable)?;
    if project.entry.dir != dir || content_hash(&dir).as_ref() != Some(&hash) {
        return Err(PluginOpError::ChangedWhileRead {
            name: name.to_owned(),
        });
    }
    let listing = TrustedListing {
        plugin: project.key,
        content_hash: hash,
        parts,
        files,
    };
    let outside = outside_names(&listing.parts);
    let question = format!(
        "Trust plugin {name}? Its hooks, skills and servers run without asking.{}",
        outside_sentence(&outside)
    );
    let sandbox = PlanSandbox::of(
        Some(&capabilities_core::sandbox::Settings::from_config(
            place.config,
        )),
        capability_io::sandbox::support(),
    );
    let changed = changed_since(&listing, place);
    let mut lines = listed_lines(project.plugin, &dir, &listing.parts);
    lines.extend(
        sandbox
            .warning(&outside)
            .into_iter()
            .chain(parts_off(project.plugin))
            .chain(reaches_outside(project.plugin))
            .chain(
                (changed.cut || listing.parts.cuts_a_line())
                    .then(|| "a line of it is too long to show whole".to_owned()),
            )
            .map(|warning| warned(format!("  warning: {warning}"))),
    );
    lines.extend(changed.lines);
    Ok(TrustAsk {
        name: name.to_owned(),
        dir,
        question,
        lines,
        listing: Box::new(listing),
    })
}

fn said(text: String) -> PlanLine {
    PlanLine { text, warns: false }
}

fn warned(text: String) -> PlanLine {
    PlanLine { text, warns: true }
}

/// The plugin and every part of it that runs or is asked for.
fn listed_lines(plugin: &Plugin, dir: &std::path::Path, parts: &PartsListing) -> Vec<PlanLine> {
    let name = &plugin.name;
    let version = plugin
        .manifest
        .version
        .as_deref()
        .map_or_else(String::new, |version| {
            format!(" {}", shown_version(version))
        });
    let folder = folder_label(dir, Scope::Project);
    let mut lines = vec![said(format!(
        "{name}{version}, a project plugin in {folder}/{name}"
    ))];
    lines.extend(parts.lines().into_iter().map(said));
    lines
}

/// What differs from what was trusted before.
#[derive(Default)]
struct ChangedLines {
    lines: Vec<PlanLine>,
    /// One of them is cut.
    cut: bool,
}

/// What differs from what was trusted before, when the config's pin is of
/// another content.
fn changed_since(listing: &TrustedListing, place: &Place<'_>) -> ChangedLines {
    let pins = place.config.plugins_trusted_pins();
    let Some(pin) = pins.get(&listing.plugin) else {
        return ChangedLines::default();
    };
    if *pin == listing.content_hash {
        return ChangedLines::default();
    }
    let kept = TrustedListing::read(&place.roots().trust_root, &listing.plugin)
        .filter(|earlier| earlier.content_hash == *pin);
    let Some(earlier) = kept else {
        return ChangedLines {
            lines: vec![warned(
                "It changed since you trusted it; lulu kept no list of what it was then."
                    .to_owned(),
            )],
            cut: false,
        };
    };
    let mut lines = vec![warned("Changed since you trusted it:".to_owned())];
    lines.extend(
        listing
            .parts
            .changes_from(&earlier.parts)
            .into_iter()
            .map(|change| said(format!("  {change}"))),
    );
    let files = listing.files.changes_from(&earlier.files);
    lines.push(said(format!("  files: {}", files.words())));
    // A change line may show a part that is gone.
    let cut = files.cuts_a_name() || earlier.parts.cuts_a_line();
    ChangedLines { lines, cut }
}

/// Take the pin of the project plugin `name` away.
///
/// # Errors
///
/// No listed plugin has the name, or it is a global plugin, shadowed or
/// rejected.
pub(super) fn untrust(name: &str, place: &Place<'_>) -> Result<Saved, PluginOpError> {
    let found = place.found();
    let key = project_plugin(&found, name, false)?.key;
    let skills_before = place.skill_names(place.config);
    TrustedListing::forget(&place.roots().trust_root, &key);
    let changes = vec![Change::Unpin { key }];
    let skills = skills_words(place, skills_before, &changes);
    let words = format!("Plugin {name} asks before it loads again: nothing of it runs.{skills}");
    Ok(Saved { changes, words })
}
