//! The rows of the plugins sheet: every plugin the session finds, each read
//! into its [`Entry`], the plugins the registry offers, and the listing a
//! terminal prints.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use capabilities_core::plugin_wire::HookPoint;
use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::{PluginMcpServer, PluginMcpTransport};
use config::Config;

use crate::check::{CheckRecord, CheckState};
use crate::config_access::PluginsConfigExt as _;
use crate::discovery::{discover, Roots};
use crate::hooks::{is_gate, HookSpec};
use crate::install::{shown_version, InstallRecord};
use crate::ops;
use crate::plugin::{Discovered, Found, Plugin, Scope};
use crate::skill_roots::{session_mcp_servers_in, session_skill_roots_in};
use crate::status::{state_of, PluginState};
use crate::trust::{content_hash, hash_pinned};

use super::{
    one_line, Entry, EntryActions, HookRow, OriginRow, Parts, RefusedRow, ServerRow, NOTE,
};

/// Every plugin the session in `workspace_dirs` finds under `cfg`: global
/// ones, then project ones, each by name. A frontend draws them in this order.
#[must_use]
pub fn entries(cfg: &Config, workspace_dirs: &[PathBuf]) -> Vec<Entry> {
    entries_in(cfg, &Roots::lulu(workspace_dirs))
}

/// [`entries`] over `roots`, for a frontend that serves a home other than
/// Lulu's own.
#[must_use]
pub fn entries_in(cfg: &Config, roots: &Roots) -> Vec<Entry> {
    let off = cfg.plugins_off();
    let pins = cfg.plugins_trusted_pins();
    let mut found = discover(roots);
    hash_pinned(&mut found, &pins);
    let capability_on = cfg.capability_enabled(crate::config_access::CAPABILITY_ID);
    let skill_roots: HashSet<PathBuf> = session_skill_roots_in(cfg, roots)
        .into_iter()
        .map(|root| root.plugin_dir)
        .collect();
    let mut servers: HashMap<String, usize> = HashMap::new();
    for server in session_mcp_servers_in(cfg, roots) {
        *servers.entry(server.plugin).or_default() += 1;
    }
    let session = SessionSwitches {
        off,
        pins,
        skill_roots,
        servers,
    };
    let claims = crate::tool_claims::claims_of(
        &found,
        &session.off,
        &session.pins,
        &capabilities_core::CanonicalTool::switched_off_in(cfg),
    );
    found
        .iter()
        .map(|entry| {
            let state = state_of(entry, &session.off, &session.pins);
            let mut row = row(entry, state, roots, &session);
            row.capability_on = capability_on;
            // A claim another plugin owns: the name it would serve, and who
            // serves it instead.
            let key = entry.switch_key();
            for (_, claim) in claims.iter().filter(|(of, _)| *of == key) {
                if matches!(
                    claim.state,
                    capabilities_core::ClaimState::Shadowed { .. }
                        | capabilities_core::ClaimState::SwitchedOff
                ) {
                    if let Some(words) = claim.state.words() {
                        row.notes.push(format!("{}: {words}", claim.tool.as_str()));
                    }
                }
            }
            row
        })
        .collect()
}

/// One plugin the registry lists that is not installed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableRow {
    pub name: String,
    pub description: String,
    /// The greatest released version, when the registry lists one.
    pub version: Option<String>,
}

/// The plugins `index` lists that none of `installed` carries the name of
/// (in either scope, whatever state), by name. A frontend draws them with an
/// install button and installs through [`crate::install::prepare`].
#[must_use]
pub fn available(installed: &[Entry], index: &crate::registry::Index) -> Vec<AvailableRow> {
    index
        .plugins
        .iter()
        .filter(|(name, _)| !installed.iter().any(|entry| &entry.name == *name))
        .map(|(name, entry)| AvailableRow {
            name: name.clone(),
            description: one_line(&entry.description),
            version: entry.latest().map(str::to_owned),
        })
        .collect()
}

/// The entry named `name`: the one that runs when a global plugin shadows a
/// project one of the same name.
#[must_use]
pub fn find<'a>(entries: &'a [Entry], name: &str) -> Option<&'a Entry> {
    entries
        .iter()
        .filter(|entry| entry.name == name)
        .find(|entry| entry.state != PluginState::Shadowed)
        .or_else(|| entries.iter().find(|entry| entry.name == name))
}

/// What the session switched, read once for every row: the plugins switched
/// off, the pins, and what of each plugin it loads.
struct SessionSwitches {
    off: HashSet<String>,
    pins: HashMap<String, String>,
    /// The folders of the plugins whose skills the session loads.
    skill_roots: HashSet<PathBuf>,
    /// How many servers the session loads of each plugin, by its name.
    servers: HashMap<String, usize>,
}

fn row(found: &Found, state: PluginState, roots: &Roots, session: &SessionSwitches) -> Entry {
    let SessionSwitches {
        off,
        pins,
        skill_roots,
        servers,
    } = session;
    let skills_loaded = skill_roots.contains(&found.dir);
    let servers_loaded =
        servers.get(&found.name).copied().unwrap_or(0) > 0 && state == PluginState::On;
    let root_label = ops::folder_label(&found.dir, found.scope);
    let mut entry = Entry {
        name: found.name.clone(),
        description: String::new(),
        scope: found.scope,
        state,
        dir: found.dir.clone(),
        folder: format!("{root_label}/{}", found.name),
        detail: String::new(),
        on: false,
        actions: EntryActions {
            can_switch: false,
            can_trust: false,
            removable: ops::Removal::of(found, roots).is_ok(),
        },
        pinned: false,
        capability_on: false,
        hooks: Vec::new(),
        refused: Vec::new(),
        skills: Parts::default(),
        servers: Parts::default(),
        server_rows: Vec::new(),
        secrets: Vec::new(),
        other_clients: 0,
        notes: Vec::new(),
        origin: None,
    };
    // The folder's hash, taken once for what was recorded of it.
    let record = InstallRecord::read(&roots.installs_root, &found.switch_key());
    let hash_now = found
        .plugin()
        .and_then(|plugin| plugin.content_hash.clone())
        .or_else(|| record.as_ref().and_then(|_| content_hash(&found.dir)));
    entry.origin = record.map(|record| origin_row(&record, hash_now.as_deref()));
    match &found.discovered {
        Discovered::Rejected(rejection) => entry.description.clone_from(&rejection.reason),
        Discovered::Shadowed => {}
        Discovered::Loaded(plugin) => {
            fill(&mut entry, found, plugin, roots, hash_now.as_deref());
            entry.on = !off.contains(&found.switch_key());
            entry.actions.can_switch = true;
            entry.actions.can_trust = found.scope == Scope::Project && found.trust_key().is_some();
            entry.pinned = found.trust_key().is_some_and(|key| {
                plugin.content_hash.is_some() && pins.get(&key) == plugin.content_hash.as_ref()
            });
            entry.skills = Parts {
                count: plugin.skills.len(),
                loaded: skills_loaded,
            };
            entry.servers = Parts {
                count: plugin.mcp_servers.len(),
                loaded: servers_loaded,
            };
        }
    }
    entry.detail = format!("{} · {root_label}", entry.state_words());
    entry
}

/// A plugin's words as a row shows them: what a reader would obey or would
/// not see is marked, so that one command cannot read as another.
fn marked(text: &str) -> String {
    capabilities_core::mark_hostile(text).into_owned()
}

/// What `record` says the plugin was installed from, its folder hashing to
/// `hash_now`. A folder that cannot be hashed counts as changed.
pub(super) fn origin_row(record: &InstallRecord, hash_now: Option<&str>) -> OriginRow {
    let folder = record.commit.is_none();
    OriginRow {
        from: record
            .origin
            .words(record.url.as_deref(), record.subdir.as_deref()),
        version: record
            .version
            .as_deref()
            .filter(|_| !folder)
            .map(shown_version),
        commit: record
            .commit
            .as_deref()
            .map(|commit| commit.chars().take(12).collect()),
        changed: hash_now != Some(record.content_hash.as_str()),
    }
}

/// The parts of a row only a loaded plugin has.
fn fill(entry: &mut Entry, found: &Found, plugin: &Plugin, roots: &Roots, hash_now: Option<&str>) {
    entry.description = one_line(plugin.manifest.description.as_deref().unwrap_or_default());
    // A plugin changed since its check reads as not checked.
    let record = CheckRecord::read(&roots.checks_root, &found.switch_key())
        .filter(|record| record.holds_for(&found.dir, hash_now));
    entry.hooks = plugin
        .hooks
        .entries
        .iter()
        .map(|(point, spec)| hook_row(*point, spec, plugin, record.as_ref()))
        .collect();
    for refused in &plugin.hooks.refused {
        entry.refused.push(RefusedRow {
            point: refused.point.as_str().to_owned(),
            reason: marked(&refused.reason),
            denies: is_gate(refused.point),
        });
    }
    // A gate refused without an entry to blame (the whole declaration was
    // invalid) still denies: say so once per phase.
    for phase in crate::hooks::GATES {
        if let Some(refusal) = plugin.gate_refusal(phase) {
            if !entry.refused.iter().any(|row| row.point == phase.as_str()) {
                entry.refused.push(RefusedRow {
                    point: phase.as_str().to_owned(),
                    reason: marked(refusal),
                    denies: true,
                });
            }
        }
    }
    let guarded = plugin
        .hooks
        .egress_proxy
        .as_ref()
        .map(|stanza| stanza.server.as_str());
    entry.server_rows = plugin
        .mcp_servers
        .iter()
        .map(|server| {
            let outside = plugin
                .hooks
                .outside_sandbox
                .iter()
                .find(|declared| declared.server == server.name)
                .map(|declared| declared.why.as_str());
            server_row(server, guarded == Some(server.name.as_str()), outside)
        })
        .collect();
    entry.secrets = plugin.server_secrets();
    // A key's label is the plugin's words too.
    for secret in entry
        .secrets
        .iter_mut()
        .flat_map(|server| &mut server.secrets)
    {
        secret.label = marked(&secret.label);
    }
    entry.other_clients = plugin.other_namespaces.len();
    entry.notes = plugin
        .findings
        .iter()
        .filter(|finding| {
            !matches!(
                finding.component,
                crate::plugin::Component::Hooks | crate::plugin::Component::Namespace
            )
        })
        .map(|finding| marked(&format!("{}: {}", finding.rung.as_str(), finding.message)))
        .collect();
    // A `tools` entry the loader refused is skipped alone, and says why.
    entry
        .notes
        .extend(plugin.hooks.refused_tools.iter().map(|refused| {
            marked(&format!(
                "{}: {}",
                crate::plugin::Rung::Skipped.as_str(),
                refused.words()
            ))
        }));
}

/// How a bundled server starts, as a row: its name, then its command line as
/// `mcp.json` wrote it (the plugin's folders as `${PLUGIN_ROOT}` and
/// `${PLUGIN_DATA}`), that lulu guards it when `guarded` (the plugin's
/// `egress_proxy` names it), and that it runs outside the OS sandbox, and why,
/// when `outside` (the plugin's `outside_sandbox` names it).
/// Environment values are not shown. A remote server shows its address, and
/// starts nothing here to guard.
#[must_use]
pub fn server_row(server: &PluginMcpServer, guarded: bool, outside: Option<&str>) -> ServerRow {
    match &server.transport {
        PluginMcpTransport::Stdio {
            command,
            args,
            root,
            data,
            ..
        } => {
            let (root, data) = (root.to_string_lossy(), data.to_string_lossy());
            // The data folder may sit inside the root's text, so it goes first.
            let shorten = |text: &str| {
                text.replace(data.as_ref(), "${PLUGIN_DATA}")
                    .replace(root.as_ref(), "${PLUGIN_ROOT}")
            };
            // lulu joined a program of the plugin's to its folder: `./bin/x`
            // reads back with `/`, as written.
            let mut starts = Path::new(command).strip_prefix(root.as_ref()).map_or_else(
                |_| shorten(command),
                |rest| format!("${{PLUGIN_ROOT}}/{}", slash_spelled(rest)),
            );
            for arg in args {
                starts.push(' ');
                starts.push_str(&shorten(arg));
            }
            ServerRow {
                name: marked(&server.name),
                starts: marked(&starts),
                guarded,
                outside: outside.map(marked),
            }
        }
        PluginMcpTransport::Http { url, .. } => ServerRow {
            name: marked(&server.name),
            starts: marked(url),
            guarded: false,
            outside: None,
        },
    }
}

fn hook_row(
    point: HookPoint,
    spec: &HookSpec,
    plugin: &Plugin,
    record: Option<&CheckRecord>,
) -> HookRow {
    let matcher = point.is_tool_hook().then(|| {
        match spec.matcher.as_ref().map(|matcher| matcher.source().trim()) {
            None | Some("" | "*") => "every tool".to_owned(),
            Some(source) => marked(source),
        }
    });
    HookRow {
        point: point.as_str().to_owned(),
        matcher,
        is_async: spec.is_async,
        timeout: spec.timeout,
        runs: spec.runs(),
        status_message: spec.status_message.as_deref().map(marked),
        check: record.map_or(CheckState::NotChecked, |record| {
            record.state_of(point.as_str())
        }),
        notes: plugin
            .hooks
            .noted
            .iter()
            .filter(|note| note.point == point)
            .map(|note| marked(&note.message))
            .collect(),
    }
}

/// The rows as text, for a frontend with no sheet to draw (an editor over ACP):
/// the same words the sheets use, one block per plugin. `filter` keeps the
/// plugins whose name holds the text.
#[must_use]
pub fn listing(entries: &[Entry], filter: &str) -> String {
    let filter = filter.trim().to_lowercase();
    let shown: Vec<&Entry> = entries
        .iter()
        .filter(|entry| filter.is_empty() || entry.name.to_lowercase().contains(&filter))
        .collect();
    if shown.is_empty() {
        return if entries.is_empty() {
            "No plugins found.".to_owned()
        } else {
            format!("No plugin has {filter:?} in its name.")
        };
    }
    let mut out = String::new();
    for entry in shown {
        let _ = writeln!(out, "### {}\n", entry.name);
        if !entry.description.is_empty() && entry.state != PluginState::Unsupported {
            let _ = writeln!(out, "{}\n", entry.description);
        }
        let _ = writeln!(out, "{} · {}", entry.state_words(), entry.folder);
        let _ = writeln!(out, "\nfrom: {}", entry.from_words());
        let parts = entry.parts_words();
        if !parts.is_empty() {
            let _ = writeln!(out, "\n{parts}");
        }
        let lines = entry.hook_lines();
        if !lines.is_empty() {
            out.push('\n');
            for line in lines {
                let _ = writeln!(out, "- {line}");
            }
        }
        if !entry.server_rows.is_empty() {
            out.push('\n');
            for server in &entry.server_rows {
                let _ = writeln!(out, "- runs {}", server.words());
            }
        }
        for note in &entry.notes {
            let _ = writeln!(out, "\n{note}");
        }
        out.push('\n');
    }
    out.push_str(NOTE);
    out.push('\n');
    out
}
