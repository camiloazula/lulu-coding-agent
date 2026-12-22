use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use capabilities_core::plugin_wire::HookPoint;
use capabilities_core::{Capability, CapabilityContext, CapabilityResources, Lifecycle};
use config::StorageDirs;
use serde_json::{json, Value};
use tempfile::TempDir;

use crate::hooks::{parse_hooks, HookMode, MAX_TIMEOUT};
use crate::manifest::{
    is_namespace_like, valid_name, AUTHOR_FIELDS, KNOWN_FIELDS, LULU_NAMESPACE, MAX_NAME_LEN,
    MCP_SCHEMA_ID, REQUIRED_FIELDS, SCHEMA_ID,
};
use crate::{
    content_hash, discover, state_of, status_rows, Component, Discovered, Found, Manifest,
    ManifestError, Matcher, Plugin, PluginState, PluginsCapability, PluginsConfigExt as _, Roots,
    Rung, Scope,
};

mod capability;
mod config_and_trust;
mod discovery;
mod failure_ladder;
mod hooks;
mod hooks_refusals;
mod manifest;
mod mcp;
mod mcp_refusals;
mod skill_roots;
mod watch;

// ---------------------------------------------------------------------------
// Fixtures: a Lulu home and a workspace in temp dirs, built from Rust.
// ---------------------------------------------------------------------------

struct Fx {
    home: TempDir,
    workspace: TempDir,
}

impl Fx {
    fn new() -> Self {
        Self {
            home: TempDir::new().unwrap(),
            workspace: TempDir::new().unwrap(),
        }
    }

    fn dirs(&self) -> StorageDirs {
        StorageDirs::at(self.home.path())
    }

    fn roots(&self) -> Roots {
        Roots::in_storage(&self.dirs(), &[self.workspace.path().to_path_buf()])
    }

    fn discover(&self) -> Vec<Found> {
        discover(&self.roots())
    }

    fn dir(&self, scope: Scope, name: &str) -> PathBuf {
        match scope {
            Scope::Global => self.home.path().join("plugins").join(name),
            Scope::Project => self.workspace.path().join(".lulu/plugins").join(name),
        }
    }

    /// A plugin folder holding only a valid manifest.
    fn plugin(&self, scope: Scope, name: &str) -> PathBuf {
        let dir = self.dir(scope, name);
        write(&dir, "plugin.json", &manifest_text(name));
        dir
    }

    /// A plugin with a skills folder, an `mcp.json` and two hooks: a gate and
    /// an `async` `after_turn`.
    fn full_plugin(&self, scope: Scope, name: &str) -> PathBuf {
        let dir = self.plugin(scope, name);
        std::fs::create_dir_all(dir.join("skills/one")).unwrap();
        write(
            &dir,
            "skills/one/SKILL.md",
            "---\nname: one\ndescription: one\n---\nbody\n",
        );
        write(&dir, "mcp.json", &mcp_text());
        write_hooks(&dir, GATE, LOG);
        dir
    }

    fn capability(&self) -> PluginsCapability {
        let capability = PluginsCapability::with_storage(self.dirs()).without_sandbox();
        capability.bind_resources(
            &CapabilityResources::new(None)
                .with_workspace_dirs(vec![self.workspace.path().to_path_buf()]),
        );
        capability
    }
}

const GATE: &str = r#"{"command":["./dev.lulu/gate"],"matcher":"bash|write"}"#;
const LOG: &str = r#"{"command":["./dev.lulu/log"],"async":true}"#;

fn manifest_text(name: &str) -> String {
    json!({ "$schema": SCHEMA_ID, "name": name }).to_string()
}

fn mcp_text() -> String {
    json!({ "$schema": MCP_SCHEMA_ID, "mcpServers": {} }).to_string()
}

fn write(dir: &Path, relative: &str, text: &str) {
    let path = dir.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// `dev.lulu/hooks.json` with a `before_tool` and an `after_turn` entry.
fn write_hooks(dir: &Path, before_tool: &str, after_turn: &str) {
    write(
        dir,
        "dev.lulu/hooks.json",
        &format!(
            r#"{{"protocol":1,"hooks":{{"before_tool":{before_tool},"after_turn":{after_turn}}}}}"#
        ),
    );
}

fn get<'a>(found: &'a [Found], scope: Scope, name: &str) -> &'a Found {
    found
        .iter()
        .find(|entry| entry.scope == scope && entry.name == name)
        .unwrap_or_else(|| panic!("no {scope:?} plugin {name}: {:?}", names(found)))
}

fn names(found: &[Found]) -> Vec<(Scope, &str)> {
    found
        .iter()
        .map(|entry| (entry.scope, entry.name.as_str()))
        .collect()
}

fn loaded<'a>(found: &'a [Found], scope: Scope, name: &str) -> &'a Plugin {
    let entry = get(found, scope, name);
    match &entry.discovered {
        Discovered::Loaded(plugin) => plugin,
        other => panic!("{name} did not load: {other:?}"),
    }
}

fn rejection<'a>(found: &'a [Found], scope: Scope, name: &str) -> &'a str {
    match &get(found, scope, name).discovered {
        Discovered::Rejected(rejection) => &rejection.reason,
        other => panic!("{name} was not rejected: {other:?}"),
    }
}

fn plugin_state(found: &Found) -> PluginState {
    state_of(found, &HashSet::new(), &HashMap::new())
}

/// Which of a full plugin's parts must still be there.
#[derive(Clone, Copy)]
struct Keeps {
    skills: bool,
    mcp: bool,
    gate: bool,
    log: bool,
}

const ALL: Keeps = Keeps {
    skills: true,
    mcp: true,
    gate: true,
    log: true,
};

fn replace_manifest(dir: &Path, value: &Value) {
    write(dir, "plugin.json", &value.to_string());
}

/// A link at `link` to `target`. Unix links either kind. Windows gives a file
/// link only to the privileged, so there the link is a junction, to `target`
/// or, for a file, to its folder: a name that is a link either way.
fn symlink(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let folder = if target.is_file() {
            target.parent().unwrap()
        } else {
            target
        };
        // `mklink` reads a `/` as the start of a switch.
        let spelled = |path: &Path| path.components().collect::<PathBuf>();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([spelled(link), spelled(folder)])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}
