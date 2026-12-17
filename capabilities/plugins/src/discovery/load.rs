//! Loading one plugin by the spec's failure ladder: its manifest, its skills,
//! its servers and its hooks, each checked against the others, read into a
//! [`Plugin`] or a rejection.

use std::path::{Path, PathBuf};

use capabilities_core::{PluginMcpServer, PluginMcpTransport};
use serde_json::Value;

use crate::hooks::{
    is_gate, parse_hooks, parse_hooks_text, EgressStanza, GateRefusals, PluginHooks, GATES,
};
use crate::manifest::{Manifest, LULU_NAMESPACE};
use crate::mcp;
use crate::plugin::{Component, Discovered, Finding, Plugin, Rejection, Rung};

use super::load_error::HooksDeclarationError;
use super::{
    check_skills, foreign_folders, hooks_file, locate, read_component, read_manifest, type_invalid,
    HooksFile, Location, RootSpec,
};

/// Load the plugin in `dir`, a child of `root`.
pub(super) fn load(root: &RootSpec, dir: &Path, name: &str, data_root: &Path) -> Discovered {
    let reject = |reason: String| {
        tracing::warn!(plugin = %name, reason = %reason, "plugin rejected");
        Discovered::Rejected(Rejection { reason })
    };

    // Rung 1: the manifest. Nothing else of the plugin is looked at until it
    // is valid.
    let manifest_path = Path::new(root.relative).join(name).join("plugin.json");
    let bytes = match read_manifest(&root.base, &manifest_path) {
        Ok(bytes) => bytes,
        Err(reason) => return reject(reason.to_string()),
    };
    let manifest = match Manifest::parse(&bytes, dir, data_root.join(name)) {
        Ok(manifest) => manifest,
        Err(error) => return reject(error.to_string()),
    };

    // Rung 2: reported and ignored.
    let mut findings = manifest_findings(&manifest);

    // Every read below goes through the no-follow helpers from the root's
    // base, so a location swapped for a link after it was looked at is not
    // followed either.
    let plugin_relative = Path::new(root.relative).join(name);
    let base = root.base.as_path();

    // Rung 3: one component type.
    let skills_folder = skills_folder(base, &plugin_relative, dir);
    findings.extend(skills_folder.findings);
    let servers_file = servers_file(base, &plugin_relative, dir, name, data_root);
    findings.extend(servers_file.findings);
    let mut mcp_servers = servers_file.servers;

    // Hooks: the extension folder and the inline declaration.
    let file = hooks_file(dir);
    let inline = manifest
        .extensions
        .get(LULU_NAMESPACE)
        .and_then(|data| data.get("hooks"))
        .cloned();
    if !matches!(file, HooksFile::Missing) && inline.is_some() {
        return reject(
            "hooks are declared both in dev.lulu/hooks.json and in plugin.json extensions[\"dev.lulu\"].hooks"
                .to_owned(),
        );
    }
    let parsed = hooks_declaration(&manifest, file, inline, base, &plugin_relative);
    // A secret that names no stdio server of the plugin cannot be told where
    // it goes: the declaration is refused whole, as one lulu cannot read.
    let parsed = parsed.map(|result| {
        result.and_then(|loaded| match secrets_problem(&loaded, &mcp_servers) {
            Some(why) => Err(HooksDeclarationError::SecretsUnplaced { why }),
            None => Ok(loaded),
        })
    });
    let mut hooks = PluginHooks::default();
    let mut gate_refusals = GateRefusals::default();
    match parsed {
        None => {}
        Some(Ok(loaded)) => {
            findings.extend(entry_findings(&loaded, name, &mut gate_refusals));
            hooks = loaded;
            findings.extend(server_findings(&mut hooks, name, &mut mcp_servers));
        }
        Some(Err(why)) => {
            findings.extend(declaration_refused(
                &why,
                name,
                &mut gate_refusals,
                &mut mcp_servers,
            ));
        }
    }

    // Rung 2 again: other clients' namespaces, counted once each.
    let other_namespaces = other_namespaces(&manifest, dir);
    findings.extend(namespace_findings(&other_namespaces));

    // The content hash is taken later, and only for a project plugin the
    // config pins ([`crate::trust::hash_pinned`]): an unpinned plugin is untrusted
    // whatever its hash, so discovery never reads a whole folder for nothing.
    let content_hash = None;
    let pin_seen = None;

    Discovered::Loaded(Box::new(Plugin {
        name: name.to_owned(),
        dir: dir.to_path_buf(),
        scope: root.scope,
        manifest,
        hooks,
        gate_refusals,
        skills_dir: skills_folder.dir,
        skills: skills_folder.skills,
        mcp_file: servers_file.file,
        mcp_servers,
        findings,
        other_namespaces,
        content_hash,
        pin_seen,
    }))
}

/// A plugin's `skills/` folder when it is one, the skills in it that load,
/// and what was found reading them.
struct SkillsFolder {
    dir: Option<PathBuf>,
    skills: Vec<String>,
    findings: Vec<Finding>,
}

/// A plugin's `mcp.json` when it is a file that reads, the servers it
/// declares that load, and what was found reading it.
struct ServersFile {
    file: Option<PathBuf>,
    servers: Vec<PluginMcpServer>,
    findings: Vec<Finding>,
}

/// What the manifest reports and ignores: its unknown fields, and an
/// `extensions` that is not an object of objects.
fn manifest_findings(manifest: &Manifest) -> Vec<Finding> {
    let mut findings = Vec::new();
    for field in &manifest.unknown_fields {
        findings.push(Finding {
            rung: Rung::Reported,
            component: Component::Manifest,
            message: format!("unknown field {field:?} ignored"),
        });
    }
    if manifest.extensions_ignored {
        findings.push(Finding {
            rung: Rung::Reported,
            component: Component::Manifest,
            message: "extensions is not an object of objects: ignored".to_owned(),
        });
    }
    findings
}

/// The plugin's `skills/` folder in `dir` and the skills in it that load,
/// read from `base` by `plugin_relative`.
fn skills_folder(base: &Path, plugin_relative: &Path, dir: &Path) -> SkillsFolder {
    let mut findings = Vec::new();
    let skills_dir = match locate(&dir.join("skills")) {
        Location::Missing => None,
        Location::Dir(path) => Some(path),
        Location::File(_) => {
            findings.push(type_invalid(Component::Skills, "skills is not a folder"));
            None
        }
        Location::Invalid(why) => {
            findings.push(type_invalid(Component::Skills, &format!("skills {why}")));
            None
        }
    };
    let skills = skills_dir.as_ref().map_or_else(Vec::new, |path| {
        check_skills(base, plugin_relative, path, &mut findings)
    });
    SkillsFolder {
        dir: skills_dir,
        skills,
        findings,
    }
}

/// The plugin's `mcp.json` in `dir` and the servers it declares that load,
/// read from `base` by `plugin_relative`; each server's data folder is under
/// `data_root`.
fn servers_file(
    base: &Path,
    plugin_relative: &Path,
    dir: &Path,
    name: &str,
    data_root: &Path,
) -> ServersFile {
    let mut findings = Vec::new();
    let mut mcp_servers = Vec::new();
    let mcp_file = match locate(&dir.join("mcp.json")) {
        Location::Missing => None,
        Location::File(path) => match read_component(base, &plugin_relative.join("mcp.json"))
            .map_err(|error| mcp::McpFileError::Unreadable { error })
            .and_then(|bytes| mcp::check(&bytes).map(|()| bytes))
        {
            Ok(bytes) => {
                let loaded = mcp::servers(&bytes, name, dir, &data_root.join(name));
                for why in loaded.skipped {
                    tracing::warn!(plugin = %name, reason = %why, "plugin MCP server skipped");
                    findings.push(Finding {
                        rung: Rung::Skipped,
                        component: Component::Mcp,
                        message: why,
                    });
                }
                mcp_servers = loaded.accepted;
                Some(path)
            }
            Err(why) => {
                findings.push(type_invalid(Component::Mcp, &why.to_string()));
                None
            }
        },
        Location::Dir(_) => {
            findings.push(type_invalid(Component::Mcp, "mcp.json is not a file"));
            None
        }
        Location::Invalid(why) => {
            findings.push(type_invalid(Component::Mcp, &format!("mcp.json {why}")));
            None
        }
    };
    ServersFile {
        file: mcp_file,
        servers: mcp_servers,
        findings,
    }
}

/// The hooks declaration the plugin makes, read from `base` by
/// `plugin_relative`: the one in `file` or the one `inline` in its
/// manifest, or `None` when it makes none.
fn hooks_declaration(
    manifest: &Manifest,
    file: HooksFile,
    inline: Option<Value>,
    base: &Path,
    plugin_relative: &Path,
) -> Option<Result<PluginHooks, HooksDeclarationError>> {
    if manifest.lulu_extension_ignored {
        // `extensions` was ignored whole, and it held lulu's own namespace: a
        // declaration nobody can read may have held gates.
        Some(Err(HooksDeclarationError::ExtensionsIgnored))
    } else {
        match (file, inline) {
            (HooksFile::Missing, None) => None,
            (HooksFile::Missing, Some(value)) => {
                Some(parse_hooks(&value).map_err(HooksDeclarationError::Parse))
            }
            (HooksFile::File, _) => Some(
                match read_component(
                    base,
                    &plugin_relative.join(LULU_NAMESPACE).join("hooks.json"),
                ) {
                    Ok(text) => parse_hooks_text(&text).map_err(HooksDeclarationError::Parse),
                    Err(error) => Err(HooksDeclarationError::Unreadable { error }),
                },
            ),
            (HooksFile::Invalid(why), _) => Some(Err(why)),
        }
    }
}

/// What the entries of `hooks`, a declaration of the plugin `name` that
/// loaded, say: an entry refused, an entry noted, an entry that does not
/// run. A gate among the refused and the ones that do not run is closed in
/// `gate_refusals`.
fn entry_findings(
    hooks: &PluginHooks,
    name: &str,
    gate_refusals: &mut GateRefusals,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for refused in &hooks.refused {
        let point = refused.point;
        let message = format!("{}: {}", point.as_str(), refused.reason);
        if is_gate(point) {
            gate_refusals.refuse(
                point,
                format!(
                    "plugin {name}: its {} hook was refused ({}), so its gate denies every call in this phase",
                    point.as_str(),
                    refused.reason
                ),
            );
            findings.push(Finding {
                rung: Rung::GateClosed,
                component: Component::Hooks,
                message,
            });
        } else {
            findings.push(Finding {
                rung: Rung::Skipped,
                component: Component::Hooks,
                message,
            });
        }
    }
    // What the loader noted about an entry that loads: a clamped
    // timeout, a command that leaves the folder.
    for note in &hooks.noted {
        findings.push(Finding {
            rung: Rung::Reported,
            component: Component::Hooks,
            message: format!("{}: {}", note.point.as_str(), note.message),
        });
    }
    // A `mode: server` hook loads, is listed and does not run. A gate
    // that does not run must not let calls through: it denies.
    for (point, spec) in &hooks.entries {
        if spec.runs() {
            continue;
        }
        let message = format!(
            "{}: mode server is not supported yet, so the hook does not run",
            point.as_str()
        );
        if is_gate(*point) {
            gate_refusals.refuse(
                *point,
                format!(
                    "plugin {name}: its {} hook uses mode server, which is not supported yet, so its gate denies every call in this phase",
                    point.as_str()
                ),
            );
            findings.push(Finding {
                rung: Rung::GateClosed,
                component: Component::Hooks,
                message,
            });
        } else {
            findings.push(Finding {
                rung: Rung::Skipped,
                component: Component::Hooks,
                message,
            });
        }
    }
    findings
}

/// What `hooks`, the loaded declaration of the plugin `name`, asks of
/// `mcp_servers`, the plugin's servers that loaded: its `outside_sandbox`
/// entries, its `egress_proxy` stanza and its tool aliases, each checked
/// against them. A stanza that guards none of them turns them all off, and
/// an alias of a server that is not among them is refused.
fn server_findings(
    hooks: &mut PluginHooks,
    name: &str,
    mcp_servers: &mut Vec<PluginMcpServer>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    // A name that is no stdio server of the plugin lets nothing out
    // of the sandbox: the server it meant (a typo) starts inside it.
    for declared in &hooks.outside_sandbox {
        if let Some(why) = outside_sandbox_problem(&declared.server, mcp_servers) {
            findings.push(Finding {
                rung: Rung::Skipped,
                component: Component::Hooks,
                message: format!("outside_sandbox: {why}"),
            });
        }
    }
    if let Some(stanza) = &hooks.egress_proxy {
        if let Some(why) = egress_problem(stanza, mcp_servers) {
            findings.push(Finding {
                rung: Rung::Skipped,
                component: Component::Hooks,
                message: format!("egress_proxy: {why}"),
            });
            // The plugin asked for lulu's proxy and the stanza guards
            // nothing (a typo, a remote server): the server it meant
            // cannot be told apart, so none of its servers starts
            // unguarded.
            if !mcp_servers.is_empty() {
                mcp_servers.clear();
                findings.push(type_invalid(
                    Component::Mcp,
                    "MCP is off: the egress_proxy stanza guards none of the plugin's local servers",
                ));
            }
        }
    }
    // An alias of a server the plugin does not have serves nothing:
    // that entry is refused, and the plugin's other parts load.
    let (kept, unknown): (Vec<_>, Vec<_>) = std::mem::take(&mut hooks.tools)
        .into_iter()
        .partition(|alias| mcp_servers.iter().any(|server| server.name == alias.server));
    hooks.tools = kept;
    hooks
        .refused_tools
        .extend(unknown.into_iter().map(|alias| crate::hooks::RefusedTool {
            name: alias.canonical.as_str().to_owned(),
            reason: format!(
                "it names the server {:?}, and mcp.json has no such server that loaded",
                alias.server
            ),
        }));
    for refused in &hooks.refused_tools {
        tracing::warn!(plugin = %name, reason = %refused.words(), "plugin tool alias refused");
        findings.push(Finding {
            rung: Rung::Skipped,
            component: Component::Hooks,
            message: refused.words(),
        });
    }
    findings
}

/// What follows from the hooks declaration of the plugin `name` being
/// refused for `why`: every gate is closed in `gate_refusals`, and
/// `mcp_servers` are turned off.
fn declaration_refused(
    why: &HooksDeclarationError,
    name: &str,
    gate_refusals: &mut GateRefusals,
    mcp_servers: &mut Vec<PluginMcpServer>,
) -> Vec<Finding> {
    let mut findings = vec![type_invalid(Component::Hooks, &why.to_string())];
    // A refused declaration may have held gates nobody can read.
    for phase in GATES {
        gate_refusals.refuse(
            phase,
            format!(
                "plugin {name}: its hooks declaration was refused ({why}), so its gate denies every call in this phase"
            ),
        );
    }
    // It may also have asked for lulu's egress proxy for a server
    // nobody can read: no server of the plugin starts unguarded.
    if !mcp_servers.is_empty() {
        mcp_servers.clear();
        findings.push(type_invalid(
            Component::Mcp,
            "MCP is off: the hooks declaration was refused, and it may have asked for lulu's egress proxy",
        ));
    }
    findings
}

/// The namespaces of other clients the plugin in `dir` holds, in its
/// manifest and as folders, each once and in order.
fn other_namespaces(manifest: &Manifest, dir: &Path) -> Vec<String> {
    let mut other_namespaces = manifest.foreign_namespaces();
    for folder in foreign_folders(dir) {
        if !other_namespaces.contains(&folder) {
            other_namespaces.push(folder);
        }
    }
    other_namespaces.sort();
    other_namespaces
}

/// A report of each of `other_namespaces`, which lulu ignores.
fn namespace_findings(other_namespaces: &[String]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for namespace in other_namespaces {
        findings.push(Finding {
            rung: Rung::Reported,
            component: Component::Namespace,
            message: format!("namespace {namespace} belongs to another client: ignored"),
        });
    }
    findings
}

/// Why the `secrets` of `hooks` cannot be used with `servers`, the plugin's
/// accepted `mcp.json` entries: a secret names a server that did not load, or
/// a remote one (lulu sets a secret in the environment of a program it
/// spawns), or a variable that server's `env` already sets, or the one its
/// `egress_proxy` sets.
fn secrets_problem(hooks: &PluginHooks, servers: &[PluginMcpServer]) -> Option<String> {
    hooks.secrets.iter().find_map(|declared| {
        let name = &declared.server;
        match servers.iter().find(|server| &server.name == name) {
            None => Some(format!(
                "it names the server {name:?}, and mcp.json has no such server that loaded"
            )),
            Some(PluginMcpServer {
                transport: PluginMcpTransport::Http { .. },
                ..
            }) => Some(format!(
                "the server {name:?} is remote, and lulu sets a secret only in a server it spawns"
            )),
            Some(PluginMcpServer {
                transport: PluginMcpTransport::Stdio { env, .. },
                ..
            }) if env.contains_key(&declared.env) => Some(format!(
                "{} is set by mcp.json's env for the server {name:?}, so it cannot come from the credential store",
                declared.env
            )),
            Some(_) => hooks.egress_proxy.as_ref().and_then(|stanza| {
                (stanza.server == *name
                    && stanza.how == capabilities_core::EgressHow::Env(declared.env.clone()))
                .then(|| {
                    format!(
                        "{} is the variable egress_proxy sets for the server {name:?}",
                        declared.env
                    )
                })
            }),
        }
    })
}

/// Why an `outside_sandbox` entry for `server` lets nothing out, when it does
/// not: the plugin's `mcp.json` has no such server, or it is remote (lulu
/// sandboxes only a program it starts).
fn outside_sandbox_problem(server: &str, servers: &[PluginMcpServer]) -> Option<String> {
    match servers.iter().find(|found| found.name == server) {
        None => Some(format!(
            "it names the server {server:?}, and mcp.json has no such server that loaded"
        )),
        Some(PluginMcpServer {
            transport: PluginMcpTransport::Http { .. },
            ..
        }) => Some(format!(
            "the server {server:?} is remote, and lulu sandboxes only a server it starts"
        )),
        Some(_) => None,
    }
}

/// Why `stanza` guards nothing, when it does not: it names a server the
/// plugin's `mcp.json` lacks, or one that is not a program lulu spawns (lulu
/// adds an argument or a variable to a spawn, and a remote server has none).
fn egress_problem(stanza: &EgressStanza, servers: &[PluginMcpServer]) -> Option<String> {
    match servers.iter().find(|server| server.name == stanza.server) {
        None => Some(format!(
            "it names the server {:?}, and mcp.json has no such server that loaded",
            stanza.server
        )),
        Some(PluginMcpServer {
            transport: PluginMcpTransport::Http { .. },
            ..
        }) => Some(format!(
            "the server {:?} is remote, and lulu can only proxy a server it spawns",
            stanza.server
        )),
        Some(_) => None,
    }
}
