//! Finding plugins and loading each by the spec's failure ladder.
//!
//! Discovery only reads the file system: nothing here starts a process or
//! opens a connection, so `configure` stays cheap.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use capabilities_core::skill_md::{self, MAX_SKILLS_PER_ROOT, MAX_SKILL_BODY_BYTES};
use capabilities_core::workspace_fs;
use capabilities_core::{PluginMcpServer, PluginMcpTransport};
use config::StorageDirs;

use crate::hooks::{
    is_gate, parse_hooks, parse_hooks_text, EgressStanza, GateRefusals, PluginHooks, GATES,
};
use crate::manifest::{is_namespace_like, Manifest, LULU_NAMESPACE, MAX_MANIFEST_BYTES};
use crate::mcp;
use crate::plugin::{Component, Discovered, Finding, Found, Plugin, Rejection, Rung, Scope};

mod load_error;
use load_error::{HooksDeclarationError, ManifestReadError};

/// The most plugins read from one root; the rest are ignored.
pub const MAX_PLUGINS: usize = 100;
/// The global plugins folder, relative to the Lulu home.
pub const LULU_GLOBAL_RELATIVE: &str = "plugins";
/// The project plugins folder, relative to the workspace.
pub const LULU_PROJECT_RELATIVE: &str = ".lulu/plugins";
/// The folder under the global root that holds every plugin's `PLUGIN_DATA`.
/// It is not a plugin, and no global plugin may take the name.
pub const DATA_FOLDER: &str = "data";
/// The most a `hooks.json` or an `mcp.json` may hold.
pub(crate) const MAX_COMPONENT_BYTES: u64 = 1024 * 1024;

/// One folder plugins are read from. Roots are a base and a relative path, so
/// the no-follow helpers check every component: handing over the joined path
/// would let a hostile symlink escape the intended root.
#[derive(Debug, Clone)]
pub struct RootSpec {
    pub base: PathBuf,
    pub relative: &'static str,
    pub scope: Scope,
}

/// Where plugins are read from, and where their data goes.
#[derive(Debug, Clone)]
pub struct Roots {
    pub roots: Vec<RootSpec>,
    /// The folder holding every plugin's data: `<home>/plugins/data`.
    pub data_root: PathBuf,
    /// lulu's own record of each plugin's last check:
    /// `<home>/plugin-checks` ([`crate::check::CheckRecord`]), out of every
    /// plugin's reach.
    pub checks_root: PathBuf,
}

impl Roots {
    /// The roots under `dirs` and the first of `workspace_dirs`: the global
    /// folder first, then the project's.
    #[must_use]
    pub fn in_storage(dirs: &StorageDirs, workspace_dirs: &[PathBuf]) -> Self {
        let mut roots = vec![RootSpec {
            base: dirs.root().to_path_buf(),
            relative: LULU_GLOBAL_RELATIVE,
            scope: Scope::Global,
        }];
        if let Some(workspace) = workspace_dirs.first() {
            roots.push(RootSpec {
                base: workspace.clone(),
                relative: LULU_PROJECT_RELATIVE,
                scope: Scope::Project,
            });
        }
        Self {
            roots,
            data_root: dirs.plugins_dir().join(DATA_FOLDER),
            checks_root: dirs.plugin_checks_dir(),
        }
    }

    /// The roots under Lulu's own home.
    #[must_use]
    pub fn lulu(workspace_dirs: &[PathBuf]) -> Self {
        Self::in_storage(&StorageDirs::lulu_home(), workspace_dirs)
    }
}

/// Every plugin in `roots`, global before project, each root by name. A
/// project plugin whose folder name a global plugin has is [`Discovered::Shadowed`]
/// and is not read.
#[must_use]
pub fn discover(roots: &Roots) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for root in &roots.roots {
        for dir in list_root(root) {
            let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if name.starts_with('.') || (root.scope == Scope::Global && name == DATA_FOLDER) {
                continue;
            }
            let discovered = if root.scope == Scope::Project
                && found
                    .iter()
                    .any(|other| other.scope == Scope::Global && other.name == name)
            {
                tracing::warn!(plugin = %name, "project plugin shadows a global plugin of the same name; keeping the global one");
                Discovered::Shadowed
            } else if root.scope == Scope::Project
                && found
                    .iter()
                    .any(|other| other.scope == Scope::Project && other.name == name)
            {
                // Two project roots never happen today (one workspace root);
                // keep the first if they ever do.
                continue;
            } else {
                load(root, &dir, &name, &roots.data_root)
            };
            found.push(Found {
                name,
                dir,
                scope: root.scope,
                discovered,
            });
        }
    }
    found
}

fn list_root(root: &RootSpec) -> Vec<PathBuf> {
    let relative = Path::new(root.relative);
    match workspace_fs::existing_dir_nofollow(&root.base, relative, "plugins") {
        Ok(Some(_)) => {}
        Ok(None) => return Vec::new(),
        Err(error) => {
            tracing::warn!(
                base = %root.base.display(),
                relative = root.relative,
                error = %error,
                "plugins folder rejected"
            );
            return Vec::new();
        }
    }
    let mut dirs = match workspace_fs::list_dir_nofollow(&root.base, relative, "plugins") {
        Ok(dirs) => dirs,
        Err(error) => {
            tracing::warn!(
                base = %root.base.display(),
                relative = root.relative,
                error = %error,
                "failed to list plugins folder"
            );
            return Vec::new();
        }
    };
    dirs.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    if dirs.len() > MAX_PLUGINS {
        tracing::warn!(
            count = dirs.len(),
            // The log field stays `cap`: a log label is read outside the code.
            "cap" = MAX_PLUGINS,
            "plugins folder exceeds cap; ignoring the rest"
        );
        dirs.truncate(MAX_PLUGINS);
    }
    dirs
}

/// Load the plugin in `dir`, a child of `root`.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn load(root: &RootSpec, dir: &Path, name: &str, data_root: &Path) -> Discovered {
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

    let mut findings = Vec::new();
    // Rung 2: reported and ignored.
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

    // Every read below goes through the no-follow helpers from the root's
    // base, so a location swapped for a link after it was looked at is not
    // followed either.
    let plugin_relative = Path::new(root.relative).join(name);
    let base = root.base.as_path();

    // Rung 3: one component type.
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
        check_skills(base, &plugin_relative, path, &mut findings)
    });
    let mut mcp_servers = Vec::new();
    let mcp_file = match locate(&dir.join("mcp.json")) {
        Location::Missing => None,
        Location::File(path) => match read_component(base, &plugin_relative.join("mcp.json"))
            .map_err(|error| format!("mcp.json cannot be read: {error}"))
            .and_then(|bytes| {
                mcp::check(&bytes)
                    .map(|()| bytes)
                    .map_err(|error| error.to_string())
            }) {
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
                findings.push(type_invalid(Component::Mcp, &why));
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
    let parsed: Option<Result<PluginHooks, HooksDeclarationError>> =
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
        };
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
            for refused in &loaded.refused {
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
            for note in &loaded.noted {
                findings.push(Finding {
                    rung: Rung::Reported,
                    component: Component::Hooks,
                    message: format!("{}: {}", note.point.as_str(), note.message),
                });
            }
            // A `mode: server` hook loads, is listed and does not run. A gate
            // that does not run must not let calls through: it denies.
            for (point, spec) in &loaded.entries {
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
            hooks = loaded;
            // A name that is no stdio server of the plugin lets nothing out
            // of the sandbox: the server it meant (a typo) starts inside it.
            for declared in &hooks.outside_sandbox {
                if let Some(why) = outside_sandbox_problem(&declared.server, &mcp_servers) {
                    findings.push(Finding {
                        rung: Rung::Skipped,
                        component: Component::Hooks,
                        message: format!("outside_sandbox: {why}"),
                    });
                }
            }
            if let Some(stanza) = &hooks.egress_proxy {
                if let Some(why) = egress_problem(stanza, &mcp_servers) {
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
            hooks.refused_tools.extend(unknown.into_iter().map(|alias| {
                crate::hooks::RefusedTool {
                    name: alias.canonical.as_str().to_owned(),
                    reason: format!(
                        "it names the server {:?}, and mcp.json has no such server that loaded",
                        alias.server
                    ),
                }
            }));
            for refused in &hooks.refused_tools {
                tracing::warn!(plugin = %name, reason = %refused.words(), "plugin tool alias refused");
                findings.push(Finding {
                    rung: Rung::Skipped,
                    component: Component::Hooks,
                    message: refused.words(),
                });
            }
        }
        Some(Err(why)) => {
            findings.push(type_invalid(Component::Hooks, &why.to_string()));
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
        }
    }

    // Rung 2 again: other clients' namespaces, counted once each.
    let mut other_namespaces = manifest.foreign_namespaces();
    for folder in foreign_folders(dir) {
        if !other_namespaces.contains(&folder) {
            other_namespaces.push(folder);
        }
    }
    other_namespaces.sort();
    for namespace in &other_namespaces {
        findings.push(Finding {
            rung: Rung::Reported,
            component: Component::Namespace,
            message: format!("namespace {namespace} belongs to another client: ignored"),
        });
    }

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
        skills_dir,
        skills,
        mcp_file,
        mcp_servers,
        findings,
        other_namespaces,
        content_hash,
        pin_seen,
    }))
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

/// Check each immediate child of a plugin's `skills/` by the skill file's
/// rules (the ones `capability-skills` reads it by) and say which pass. A child
/// that is a link, whose `SKILL.md` is not a regular file inside the plugin,
/// or whose `SKILL.md` is not valid (bad frontmatter, a name that is not the
/// folder's) is skipped and reported, and its siblings load. A folder with no
/// `SKILL.md` is not a skill (a skill nested deeper is not looked for); a file
/// is not one either. Only the first [`MAX_SKILLS_PER_ROOT`] folders by name
/// are read, as `capability-skills` reads a root.
fn check_skills(
    base: &Path,
    plugin_relative: &Path,
    skills_dir: &Path,
    findings: &mut Vec<Finding>,
) -> Vec<String> {
    let skip = |findings: &mut Vec<Finding>, name: &str, why: &str| {
        let message = format!("skills/{name}: {why}");
        tracing::warn!(skill = %name, reason = %why, "plugin skill skipped");
        findings.push(Finding {
            rung: Rung::Skipped,
            component: Component::Skills,
            message,
        });
    };
    let mut names: Vec<(String, bool)> = match std::fs::read_dir(skills_dir) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let kind = entry.file_type().ok()?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if kind.is_symlink() {
                    Some((name, true))
                } else {
                    kind.is_dir().then_some((name, false))
                }
            })
            .collect(),
        Err(error) => {
            findings.push(type_invalid(
                Component::Skills,
                &format!("skills cannot be read: {error}"),
            ));
            return Vec::new();
        }
    };
    names.sort();
    // A link is reported and never counts toward the cap: `capability-skills`
    // lists a root's folders without its links, then keeps the first ones, so
    // the folders checked here are the ones it reads.
    names.retain(|(name, is_link)| {
        if *is_link {
            skip(
                findings,
                name,
                "is a symbolic link, and lulu follows no link in a plugin",
            );
        }
        !is_link
    });
    if names.len() > MAX_SKILLS_PER_ROOT {
        findings.push(Finding {
            rung: Rung::Skipped,
            component: Component::Skills,
            message: format!(
                "skills holds {} folders; only the first {MAX_SKILLS_PER_ROOT} by name are read",
                names.len()
            ),
        });
        names.truncate(MAX_SKILLS_PER_ROOT);
    }
    let mut valid = Vec::new();
    for (name, _) in names {
        let relative = plugin_relative.join("skills").join(&name).join("SKILL.md");
        let file = match workspace_fs::open_file_nofollow(base, &relative, "plugins") {
            Ok(file) => file,
            // Not a skill: nothing says it should be.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                skip(
                    findings,
                    &name,
                    &format!("SKILL.md cannot be read: {error}"),
                );
                continue;
            }
        };
        let mut bytes = Vec::new();
        if let Err(error) = file
            .take(MAX_SKILL_BODY_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
        {
            skip(
                findings,
                &name,
                &format!("SKILL.md cannot be read: {error}"),
            );
            continue;
        }
        match skill_md::parse(&bytes, Some(&name)) {
            Ok(_) => valid.push(name),
            Err(error) => skip(findings, &name, &error.to_string()),
        }
    }
    valid
}

fn type_invalid(component: Component, message: &str) -> Finding {
    Finding {
        rung: Rung::TypeInvalid,
        component,
        message: message.to_owned(),
    }
}

/// Read `plugin.json` without following a link at any component. A manifest
/// that is a link, or whose folder is, is a manifest resolving outside the
/// plugin as far as lulu can tell: the plugin is rejected.
fn read_manifest(base: &Path, relative: &Path) -> Result<Vec<u8>, ManifestReadError> {
    let file = match workspace_fs::open_file_nofollow(base, relative, "plugins") {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ManifestReadError::Missing);
        }
        Err(error) => return Err(ManifestReadError::Open { error }),
    };
    let mut bytes = Vec::new();
    file.take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ManifestReadError::Read { error })?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(ManifestReadError::TooLarge);
    }
    Ok(bytes)
}

/// Read the component file at `relative` under `base` (`plugins/<name>/...`)
/// without following a link at any component, at most
/// [`MAX_COMPONENT_BYTES`].
fn read_component(base: &Path, relative: &Path) -> std::io::Result<Vec<u8>> {
    let file = workspace_fs::open_file_nofollow(base, relative, "plugins")?;
    let mut bytes = Vec::new();
    file.take(MAX_COMPONENT_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_COMPONENT_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("larger than {MAX_COMPONENT_BYTES} bytes"),
        ));
    }
    Ok(bytes)
}

/// What a fixed location holds.
enum Location {
    Missing,
    File(PathBuf),
    Dir(PathBuf),
    /// Present and not usable: a link, unreadable, or neither a file nor a
    /// folder. The text finishes the sentence "<location> ...".
    Invalid(String),
}

/// Look at `path`, a fixed location inside a plugin. A link is never
/// followed, even one that stays inside the plugin: lulu is stricter than
/// §4.1 here, as discovery is for the plugin folder and the manifest, and a
/// link is that component type's failure, not the plugin's.
fn locate(path: &Path) -> Location {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Location::Missing,
        Err(error) => Location::Invalid(format!("cannot be read: {error}")),
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Location::Invalid("is a symbolic link, and lulu follows no link in a plugin".to_owned())
        }
        Ok(metadata) if metadata.is_dir() => Location::Dir(path.to_path_buf()),
        Ok(metadata) if metadata.is_file() => Location::File(path.to_path_buf()),
        Ok(_) => Location::Invalid("is neither a file nor a folder".to_owned()),
    }
}

enum HooksFile {
    Missing,
    File,
    Invalid(HooksDeclarationError),
}

/// Where `dev.lulu/hooks.json` stands.
fn hooks_file(dir: &Path) -> HooksFile {
    match locate(&dir.join(LULU_NAMESPACE)) {
        Location::Missing => HooksFile::Missing,
        Location::Dir(folder) => match locate(&folder.join("hooks.json")) {
            Location::Missing => HooksFile::Missing,
            Location::File(_) => HooksFile::File,
            Location::Dir(_) => HooksFile::Invalid(HooksDeclarationError::FileNotFile),
            Location::Invalid(why) => {
                HooksFile::Invalid(HooksDeclarationError::FileInvalid { why })
            }
        },
        Location::File(_) => HooksFile::Invalid(HooksDeclarationError::FolderNotFolder),
        Location::Invalid(why) => HooksFile::Invalid(HooksDeclarationError::FolderInvalid { why }),
    }
}

/// The top-level reverse-domain folders of `dir` other than lulu's.
fn foreign_folders(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name != LULU_NAMESPACE && is_namespace_like(name))
        .collect()
}
