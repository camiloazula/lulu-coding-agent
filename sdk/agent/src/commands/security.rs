//! `/security`: the
//! page that answers "what keeps the agent from hurting this machine", the
//! same in every frontend. It collects, in one place, what was spread over
//! Permissions, Capabilities and `/status`: the sandbox and its switches, the
//! permission mode, the guards and what a finding does in the mode in force,
//! the places the guards protect for lulu itself, and where provider keys are
//! kept.
//!
//! What the page holds is built here, once, as [`Page`]: a frontend draws its
//! rows its own way (the terminal's Security tab, the app's Security section)
//! and saves a change through the writers it already has
//! ([`set_setting`](crate::settings::capability_rows::set_setting) for a sandbox switch,
//! its own `SetPermissionMode` for the mode), and an editor, which has no
//! tabs, prints [`Page::to_markdown`]. The permission mode and the guards come
//! in as [`PermissionFacts`], which the permission capability fills from its
//! own policy: `sdk/` does not depend on it, and the page cannot drift from it.

use std::path::PathBuf;

use capabilities_core::sandbox::{self as keys, Refusal, Settings, PLATFORM_HAS_SANDBOX};
use capabilities_core::{
    mark_hostile, Outcome, PermissionFacts, ProtectedAct, ProtectedFact, Registry,
};
use config::{Config, KeyStore, KeysInForce};

use crate::commands::sandbox::UNAVAILABLE;
use crate::commands::status_report::{keyring_label, keyring_service_label, markdown_cell};
use crate::settings::capability_rows::{self, SettingFieldKind};

/// The usage line, as every frontend shows it on a bad argument.
pub const USAGE: &str = "Usage: /security [keys keyring|env]";

/// What `/security <arg>` asks of a frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityAsk {
    /// Show the page: the Security tab, or [`Page::to_markdown`] where there
    /// is none.
    Open,
    /// `keys keyring|env`: save where provider keys are kept in the user's
    /// own config ([`apply_key_store`]), and say `said`. It applies at the next
    /// start.
    SetKeyStore { store: KeyStore, said: String },
    /// The arguments are not a form of the command: the usage.
    Error(String),
}

/// `/security` with whatever followed it.
#[must_use]
pub fn parse(arg: &str) -> SecurityAsk {
    let words: Vec<String> = arg.split_whitespace().map(str::to_lowercase).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] => SecurityAsk::Open,
        ["keys", name] => KeyStore::parse(name).map_or_else(
            || SecurityAsk::Error(USAGE.to_string()),
            |store| SecurityAsk::SetKeyStore {
                store,
                said: key_store_saved(store),
            },
        ),
        _ => SecurityAsk::Error(USAGE.to_string()),
    }
}

/// What a saved choice of where keys are kept says: it is the user's own
/// config's, and it applies at the next start, because the store is chosen
/// before the agent is built.
#[must_use]
pub fn key_store_saved(store: KeyStore) -> String {
    match store {
        KeyStore::Keyring => {
            "Provider keys will be kept in the OS keyring from the next start.".to_string()
        }
        KeyStore::Env => "Provider keys will come from the environment only (`api_key_env`) \
             from the next start, and so will an MCP server's key (from the variable of its \
             own name; `secret_env` in your config renames it). A plugin's key is read only \
             from a variable you allow (`Use $VAR` on its key row, or `secret_env`). The OS \
             keyring will not be touched. Keys already in it stay there until `lulu keys forget`."
            .to_string(),
    }
}

/// Save `store` as where keys are kept, in `cfg` (the user's own config; the
/// project merge never reads one). Applies at the next start.
pub fn apply_key_store(cfg: &mut Config, store: KeyStore) {
    cfg.set_key_store(store);
}

/// Where this run keeps keys, in a phrase.
#[must_use]
pub fn in_force_words(in_force: KeysInForce) -> &'static str {
    match in_force {
        KeysInForce::Keyring => "the OS keyring",
        KeysInForce::Env { by_variable: false } => "environment variables only (key_store: env)",
        KeysInForce::Env { by_variable: true } => {
            "environment variables only (LULU_KEYRING=unavailable)"
        }
        KeysInForce::Memory => "memory only (LULU_KEYRING=memory)",
    }
}

/// The five sandbox settings of the io capability that Security holds: the
/// ones Settings › Capabilities no longer lists under io.
pub const SANDBOX_KEYS: [&str; 5] = [
    keys::SANDBOX,
    keys::NETWORK,
    keys::SECRETS,
    keys::PROCESSES,
    keys::WRITABLE,
];

/// What io's row on Capabilities says in place of the sandbox's settings: the
/// pointer to this page.
pub const SANDBOX_POINTER: &str = "The sandbox's settings are on Security.";

/// The prefix of a permission mode row's id (`mode:auto`).
pub const MODE_ROW: &str = "mode:";

/// The prefix of a key store row's id (`keys:keyring`, `keys:env`).
pub const KEYS_ROW: &str = "keys:";

/// What the keys group says under its title.
pub const KEYS_NOTE: &str = "Where provider keys are kept; saved to your own config, it applies \
     at the next start. LULU_KEYRING, when set to keyring, memory or unavailable, wins for \
     that run.";

/// What the sandbox group says under its rows while `sandbox` is off: the
/// settings that need it ([`waits_for_sandbox`]) are saved and kept, and change
/// nothing until it is on ([`SecurityRow::dormant`]).
pub const DORMANT_NOTE: &str = "Applies when Sandbox is on.";

/// What a row that is [dormant](SecurityRow::dormant) says after its value where there
/// is no dimming to say it (an editor's Markdown, `/sandbox network off`'s
/// reply).
pub const DORMANT_SUFFIX: &str = "(applies when Sandbox is on)";

/// Whether the setting `key` changes nothing while `sandbox` is off: every one
/// under the switch but `sandbox_secrets`, which keeps secret variables from a
/// command with a sandbox or without.
pub(crate) fn waits_for_sandbox(key: &str) -> bool {
    !matches!(key, keys::SANDBOX | keys::SECRETS)
}

/// What a frontend says when a dormant row is changed: it is not, because the
/// value would have no effect to see. Turning Sandbox on restores the rows as
/// saved.
pub const TURN_ON_FIRST: &str = "Turn Sandbox on first.";

/// What the sandbox group says when no agent is running to ask.
pub const NO_AGENT: &str = "No agent is running.";

/// The group titles, in the order the page lists them.
pub const SANDBOX_GROUP: &str = "Sandbox";
pub const MODE_GROUP: &str = "Permission mode";
pub const GUARDS_GROUP: &str = "Guards";
pub const PROTECTED_GROUP: &str = "Protected places";
pub const KEYS_GROUP: &str = "Keys";

/// What the guards group says under its title.
pub const GUARDS_NOTE: &str =
    "The guards have no settings: what lulu does with a finding is the mode's.";

/// What the protected places group says under its title: lulu's own folders,
/// and what the mode in force does with a delete or a write there, in the
/// words the permission capability's policy gives
/// ([`PermissionFacts::protected`]); reading is quiet.
#[must_use]
pub fn protected_note(permission: &PermissionFacts) -> String {
    let mode = permission
        .modes
        .iter()
        .find(|mode| mode.id == permission.mode)
        .map_or(permission.mode, |mode| mode.title);
    let outcome_of = |act: ProtectedAct| {
        permission
            .protected
            .iter()
            .find(|fact| fact.act == act)
            .map(|ProtectedFact { outcome, .. }| *outcome)
    };
    let words = |outcome: Outcome| match outcome {
        Outcome::Asks => "asks before it runs",
        Outcome::Runs => "runs without asking",
        Outcome::Refused => "is refused",
    };
    let clause = |label: &str, outcome: Option<Outcome>| {
        outcome.map(|outcome| format!("{label} {}", words(outcome)))
    };
    let delete = outcome_of(ProtectedAct::Delete);
    let by_command = outcome_of(ProtectedAct::WriteByCommand);
    let by_tool = outcome_of(ProtectedAct::WriteByTool);
    let mut clauses = Vec::new();
    if delete == by_command && delete == by_tool {
        clauses.extend(clause("a write or delete", delete));
    } else {
        clauses.extend(clause("a delete", delete));
        if by_command == by_tool {
            clauses.extend(clause("a write", by_command));
        } else {
            clauses.extend(clause("a write by a command", by_command));
            clauses.extend(clause("a write or edit by a tool", by_tool));
        }
    }
    if clauses.is_empty() {
        return "Lulu's own folders; reading is quiet.".to_string();
    }
    format!(
        "Lulu's own folders. In {mode}: {}; reading is quiet.",
        clauses.join(", ")
    )
}

/// Where the page is read from: the config in force, the agent's registry
/// (none while no agent runs), what the permission capability says for the
/// session's mode and the session's folders.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub cfg: &'a Config,
    pub registry: Option<&'a Registry>,
    pub permission: &'a PermissionFacts,
    pub workspace_dirs: &'a [PathBuf],
}

/// The page: groups of rows, in the order they are shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub groups: Vec<SecurityGroup>,
}

/// A titled run of rows, with a sentence under the title where it helps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityGroup {
    pub title: &'static str,
    pub note: Option<String>,
    pub rows: Vec<SecurityRow>,
    /// A sentence after the rows, where some of them are
    /// [dormant](SecurityRow::dormant) ([`DORMANT_NOTE`]).
    pub footnote: Option<&'static str>,
}

/// One row. `id` is what a frontend saves through: a setting's is the
/// capability row id (`set:io-local/sandbox`), a mode's is `mode:<mode>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityRow {
    pub id: String,
    pub label: String,
    pub description: String,
    pub kind: SecurityRowKind,
    /// The row's value is saved and kept, and has no effect now: the sandbox's
    /// network, signals and writable settings while `sandbox` is off, on a
    /// platform that has a sandbox. A frontend draws it dimmed and
    /// does not change it ([`TURN_ON_FIRST`]); turning Sandbox on gives its
    /// saved value back. Never set on a platform without a sandbox, where
    /// the rows are not listed.
    pub dormant: bool,
}

/// What a row is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityRowKind {
    /// A sandbox setting: a switch, or the list of more writable folders.
    Setting(SettingFieldKind),
    /// One mode among the permission modes, or one place keys can be kept;
    /// `chosen` for the one in force (a mode) or saved (a key store).
    Choice { chosen: bool },
    /// Something the page states and nothing changes here.
    Fact(String),
}

impl SecurityRow {
    fn fact(id: String, label: &str, value: &str, description: &str) -> Self {
        Self {
            id,
            label: mark_hostile(label).into_owned(),
            description: description.to_string(),
            kind: SecurityRowKind::Fact(mark_hostile(value).into_owned()),
            dormant: false,
        }
    }
}

/// The page for `place`.
#[must_use]
pub fn page(place: &Place<'_>) -> Page {
    let nodes = place
        .registry
        .map(|registry| capability_rows::build_rows(place.cfg, registry));
    page_with(place, nodes.as_deref())
}

/// The page for `place`, with the capability rows (`build_rows` of the
/// config and the registry in `place`) already built: a frontend that keeps
/// them to save a setting by builds them once for both.
#[must_use]
pub fn page_with(place: &Place<'_>, nodes: Option<&[capability_rows::CapabilityRow]>) -> Page {
    Page {
        groups: vec![
            sandbox_group(place, nodes),
            mode_group(place.permission),
            guards_group(place.permission),
            protected_group(place),
            keys_group(place.cfg),
        ],
    }
}

/// The id of the fact that says why commands cannot run.
pub const BLOCKED_ROW: &str = "fact:sandbox-blocked";

fn sandbox_group(
    place: &Place<'_>,
    nodes: Option<&[capability_rows::CapabilityRow]>,
) -> SecurityGroup {
    // Only where there is a sandbox and an agent to ask: with none, the note
    // says so, and a refusal would be a second word on it.
    let refusal = (PLATFORM_HAS_SANDBOX && place.registry.is_some())
        .then(|| keys::blocked(place.workspace_dirs, &Settings::from_config(place.cfg)))
        .flatten();
    sandbox_group_with(place, nodes, refusal.as_ref())
}

/// The sandbox group, given why commands cannot run (`None` when they can):
/// the seam [`sandbox_group`] asks the io capability through.
fn sandbox_group_with(
    place: &Place<'_>,
    nodes: Option<&[capability_rows::CapabilityRow]>,
    refusal: Option<&Refusal>,
) -> SecurityGroup {
    let settings = Settings::from_config(place.cfg);
    let (support, signals_scoped) = keys::kernel();
    let note = if !PLATFORM_HAS_SANDBOX {
        UNAVAILABLE.to_string()
    } else if place.registry.is_none() {
        NO_AGENT.to_string()
    } else if let Some(refusal) = refusal {
        format!(
            "In force: {}",
            Settings::blocked_words(&support, &refusal.brief)
        )
    } else {
        format!(
            "In force: {}",
            settings.status_words(&support, signals_scoped)
        )
    };
    // With the switch off no sandbox is applied, so the settings that need
    // one change nothing; their saved values are kept for when it is on again.
    let off = PLATFORM_HAS_SANDBOX && !settings.enabled;
    let mut rows: Vec<SecurityRow> = nodes
        .and_then(|nodes| capability_rows::find_capability(nodes, keys::CAPABILITY))
        .map(capability_rows::setting_fields)
        .unwrap_or_default()
        .into_iter()
        .filter(|field| SANDBOX_KEYS.contains(&field.key))
        .map(|field| SecurityRow {
            description: keys::description(field.key).to_string(),
            dormant: off && waits_for_sandbox(field.key),
            id: field.id,
            label: field.label,
            kind: SecurityRowKind::Setting(field.kind),
        })
        .collect();
    let footnote = rows.iter().any(|row| row.dormant).then_some(DORMANT_NOTE);
    // First: the settings below cannot help while this holds.
    if let Some(refusal) = refusal.filter(|_| PLATFORM_HAS_SANDBOX) {
        rows.insert(
            0,
            SecurityRow::fact(
                BLOCKED_ROW.to_string(),
                "Commands cannot run",
                &refusal.why,
                refusal.fix.as_deref().unwrap_or_default(),
            ),
        );
    }
    if PLATFORM_HAS_SANDBOX {
        let skipped = settings.skipped_writable();
        if !skipped.is_empty() {
            rows.push(SecurityRow::fact(
                "fact:sandbox-skips".to_string(),
                "Sandbox skips",
                &skipped.join("; "),
                "Entries of Also writable the sandbox leaves out, and why.",
            ));
        }
    }
    SecurityGroup {
        title: SANDBOX_GROUP,
        note: Some(note),
        rows,
        footnote,
    }
}

fn mode_group(permission: &PermissionFacts) -> SecurityGroup {
    SecurityGroup {
        title: MODE_GROUP,
        note: None,
        footnote: None,
        rows: permission
            .modes
            .iter()
            .map(|mode| SecurityRow {
                id: format!("{MODE_ROW}{}", mode.id),
                label: mode.title.to_string(),
                description: mode.blurb.to_string(),
                kind: SecurityRowKind::Choice {
                    chosen: mode.id == permission.mode,
                },
                dormant: false,
            })
            .collect(),
    }
}

fn guards_group(permission: &PermissionFacts) -> SecurityGroup {
    let mut rows: Vec<SecurityRow> = permission
        .guards
        .iter()
        .map(|guard| {
            SecurityRow::fact(
                format!("guard:{}", guard.name),
                guard.name,
                &guard.on_finding,
                &format!("Reads {}.", guard.reads),
            )
        })
        .collect();
    if !permission.denied_in_bypass.is_empty() {
        rows.push(SecurityRow::fact(
            "guard:denied".to_string(),
            "Denied even in Bypass",
            &permission.denied_in_bypass.join(", "),
            &format!(
                "{} shell rules are refused in Bypass too; Manual and Auto ask.",
                permission.denied_in_bypass.len()
            ),
        ));
    }
    SecurityGroup {
        title: GUARDS_GROUP,
        note: Some(GUARDS_NOTE.to_string()),
        rows,
        footnote: None,
    }
}

fn protected_group(place: &Place<'_>) -> SecurityGroup {
    let home = std::env::home_dir();
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut rows = Vec::new();
    for protected in
        capabilities_core::guard_paths::workspace_guard_paths(place.workspace_dirs).protected
    {
        // One place, two spellings (as given and as the disk names it): shown
        // once, as given. A folder that is not there yet (a `.lulu` never
        // made) is named by the guard's own resolver, through the symlinks
        // of its deepest existing part (`/var` and `/private/var`).
        let place_on_disk = capabilities_core::guard_paths::resolve_deepest(&protected.path)
            .unwrap_or_else(|| protected.path.clone());
        if seen.contains(&place_on_disk) {
            continue;
        }
        seen.push(place_on_disk);
        rows.push(SecurityRow::fact(
            format!("protected:{}", rows.len()),
            &crate::present::folder(&protected.path, home.as_deref()),
            &protected.words,
            "",
        ));
    }
    SecurityGroup {
        title: PROTECTED_GROUP,
        note: Some(protected_note(place.permission)),
        rows,
        footnote: None,
    }
}

fn keys_group(cfg: &Config) -> SecurityGroup {
    let saved = cfg.key_store();
    let mut rows: Vec<SecurityRow> = KeyStore::ALL
        .into_iter()
        .map(|store| SecurityRow {
            id: format!("{KEYS_ROW}{}", store.as_str()),
            label: store.title().to_string(),
            description: store.blurb().to_string(),
            kind: SecurityRowKind::Choice {
                chosen: store == saved,
            },
            dormant: false,
        })
        .collect();
    // What this run does, when it is not what is saved: a change not yet
    // started, or the variable, which wins.
    if let Some(in_force) = cfg
        .keys_in_force()
        .filter(|in_force| in_force.saved_value() != Some(saved))
    {
        rows.push(SecurityRow::fact(
            "fact:keys-in-force".to_string(),
            "In force now",
            in_force_words(in_force),
            "This run differs from the saved choice: a change applies at the next start, and \
             LULU_KEYRING wins over it.",
        ));
    }
    rows.extend([
        SecurityRow::fact(
            "fact:keyring".to_string(),
            "Keyring",
            &keyring_label(cfg),
            "Whether provider keys can be kept in the OS keyring.",
        ),
        SecurityRow::fact(
            "fact:keyring-service".to_string(),
            "Keyring service",
            &keyring_service_label(cfg),
            "Where provider keys are kept: every Lulu home has a service of its own.",
        ),
    ]);
    SecurityGroup {
        title: KEYS_GROUP,
        note: Some(KEYS_NOTE.to_string()),
        rows,
        footnote: None,
    }
}

impl Page {
    /// The page as Markdown, for a frontend with no tabs (an editor): a
    /// heading for each group, its note, and a table of its rows.
    #[must_use]
    pub fn to_markdown(&self) -> String {
        let mut lines = vec!["# Security".to_string()];
        for group in &self.groups {
            lines.extend([String::new(), format!("## {}", group.title)]);
            if let Some(note) = &group.note {
                lines.extend([String::new(), note.clone()]);
            }
            if group.rows.is_empty() {
                continue;
            }
            lines.extend([
                String::new(),
                "| Field | Value |".to_string(),
                "| --- | --- |".to_string(),
            ]);
            for row in &group.rows {
                let (label, value) = match &row.kind {
                    SecurityRowKind::Setting(field) if row.dormant => (
                        row.label.clone(),
                        format!("{} {DORMANT_SUFFIX}", setting_words(field)),
                    ),
                    SecurityRowKind::Setting(field) => (row.label.clone(), setting_words(field)),
                    SecurityRowKind::Choice { chosen } => (
                        match (*chosen, row.id.starts_with(KEYS_ROW)) {
                            (true, true) => format!("{} (saved)", row.label),
                            (true, false) => format!("{} (in force)", row.label),
                            (false, _) => row.label.clone(),
                        },
                        row.description.clone(),
                    ),
                    // The fix is this row's description, which a table has no
                    // column for.
                    SecurityRowKind::Fact(value)
                        if row.id == BLOCKED_ROW && !row.description.is_empty() =>
                    {
                        (row.label.clone(), format!("{value}. {}", row.description))
                    }
                    SecurityRowKind::Fact(value) => (row.label.clone(), value.clone()),
                };
                lines.push(format!(
                    "| {} | {} |",
                    markdown_cell(&label),
                    markdown_cell(&value)
                ));
            }
        }
        lines.push(String::new());
        lines.join("\n")
    }
}

/// A setting's value in a line: `on`, `off`, the stored text or `none`.
fn setting_words(field: &SettingFieldKind) -> String {
    match field {
        SettingFieldKind::Boolean { on } => if *on { "on" } else { "off" }.to_string(),
        SettingFieldKind::Secret { set } => if *set { "set" } else { "not set" }.to_string(),
        // What a person saved in a path list is not the page's own words: a
        // path can carry a terminal control, and an editor renders Markdown.
        SettingFieldKind::Text { stored, .. } => stored.as_deref().map_or_else(
            || "none".to_string(),
            |text| mark_hostile(&text.replace('\n', ", ")).into_owned(),
        ),
    }
}

impl Page {
    /// The group titled `title`.
    #[must_use]
    pub fn group(&self, title: &str) -> Option<&SecurityGroup> {
        self.groups.iter().find(|group| group.title == title)
    }

    /// The row with `id`, in whichever group.
    #[must_use]
    pub fn row(&self, id: &str) -> Option<&SecurityRow> {
        self.groups
            .iter()
            .flat_map(|group| &group.rows)
            .find(|row| row.id == id)
    }
}

#[cfg(test)]
mod tests;
