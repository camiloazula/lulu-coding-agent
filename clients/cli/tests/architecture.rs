//! The workspace's folder rules, checked on every `just test`.
//!
//! Every package belongs to a folder by its manifest path. Only
//! `[dependencies]` count: dev- and build-dependencies may reach anywhere, so
//! a test can drive a real capability.
//!
//! | Folder | May depend on | Must not depend on |
//! |---|---|---|
//! | `clients/` | `agent` or `lulu-sdk` (the front doors), `capabilities/` | the rest of `sdk/` (nothing may depend on a client) |
//! | `sdk/` | `sdk/` | `capabilities/`, `clients/` |
//! | `capabilities/` | `sdk/` except `agent`, `providers` and `lulu-sdk`; other capabilities | `agent`, `providers`, `lulu-sdk`, `clients/` |
//!
//! `examples/` hosts follow the `clients/` rules. The one client-to-client
//! edge is pinned in [`CLIENT_EDGES`]; `sessions`, the transcript file
//! backend, is a dependency of [`SESSIONS_OWNER`] alone, whatever the
//! folder. `lulu-sdk` is the umbrella an agent
//! is built on: the one `sdk/` crate that may depend on `capabilities/`
//! (it turns them on with feature flags, and holds the registry every
//! frontend shares), used only by clients. An example agent that uses it uses
//! no other crate of this repository; a frontend (`lulu`, the app) uses it
//! beside `agent`, for the registry.
//!
//! Second rule: nothing in `sdk/` implements `Capability`; SDK-owned settings
//! (the reasoning effort, the profile) are live settings, not capabilities.
//! The scan follows each crate's module tree from its library and binary
//! roots and skips `#[cfg(test)]` items, so test doubles are fine.
//!
//! Third rule: the gates never build the desktop app. Only [`APP`] depends
//! on GPUI, and the `justfile`'s `core` list, which every gate but the app's
//! own recipes runs on, names every other package with `-p`; no recipe says
//! `--workspace` or `--all`, no gate recipe names the app or runs one of its
//! recipes, the `cargo lint` alias leaves the app out, and no other member
//! reaches a GPUI crate anywhere in the resolved graph.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test harness: a failed step (cargo metadata, a missing module file) should fail the test loudly"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// Client-to-client dependencies that are allowed: `(from, to)`. `lulu acp`
/// runs the ACP server from the `lulu` binary, so `lulu` links `acp`.
const CLIENT_EDGES: &[(&str, &str)] = &[("lulu", "acp")];

/// `sdk/` crates a capability must not depend on: capabilities plug into the
/// loop through `capabilities-core`; they don't drive it or pick a model.
const LOOP_CRATES: &[&str] = &["agent", "providers"];

/// The transcript file backend, and the one crate that may depend on it:
/// a session has one owner, the memory capability (`docs/design/sessions.md`).
const SESSIONS: &str = "sessions";
const SESSIONS_OWNER: &str = "capability-memory";

/// The `sdk/` crates a client may depend on. `agent` re-exports what a full
/// frontend needs, the crates beneath it included, so a client never names
/// `config`, `model` or `capabilities-core` in its manifest; [`UMBRELLA`]
/// is the curated surface an agent is built on.
const FRONT_DOORS: &[&str] = &["agent", UMBRELLA];

/// The SDK umbrella: the curated API plus the capabilities behind feature
/// flags and Lulu's registry. An example agent that depends on it depends on
/// nothing else here; a frontend takes it beside `agent`.
const UMBRELLA: &str = "lulu-sdk";

/// The example agent that proves an agent builds on [`UMBRELLA`] alone.
const SDK_EXAMPLE: &str = "sdk-agent";

/// The desktop app: the one package built on GPUI, by its own recipes only.
const APP: &str = "lulu-app";

#[test]
fn every_package_follows_the_folder_rules() {
    let workspace = load_workspace();
    for folder in [Folder::Clients, Folder::Sdk, Folder::Capabilities] {
        assert!(
            workspace.packages.iter().any(|p| p.folder == Some(folder)),
            "cargo metadata listed no package under {}",
            folder.label()
        );
    }
    let violations = dependency_violations(&workspace.packages, CLIENT_EDGES);
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

#[test]
fn the_sdk_example_depends_on_lulu_sdk_alone() {
    let workspace = load_workspace();
    let example = workspace
        .packages
        .iter()
        .find(|p| p.name == SDK_EXAMPLE)
        .expect("the SDK example is a workspace member");
    assert_eq!(example.folder, Some(Folder::Examples), "{}", example.dir);
    assert_eq!(
        example.deps.iter().collect::<Vec<_>>(),
        [UMBRELLA],
        "`{SDK_EXAMPLE}` must depend on `{UMBRELLA}` and no other crate of this repository"
    );
}

#[test]
fn the_gates_never_build_the_app() {
    let workspace = load_workspace();
    let justfile = fs::read_to_string(workspace.root.join("justfile")).expect("read the justfile");
    let mut wanted: Vec<&str> = workspace
        .packages
        .iter()
        .map(|p| p.name.as_str())
        .filter(|name| *name != APP)
        .collect();
    wanted.sort_unstable();
    let mut core = core_packages(&justfile);
    core.sort_unstable();
    assert_eq!(
        core, wanted,
        "the justfile's `core` must name every package but `{APP}` with `-p`"
    );
    let violations = gate_violations(&justfile);
    assert!(violations.is_empty(), "{}", violations.join("\n"));
    let alias = fs::read_to_string(workspace.root.join(".cargo/config.toml")).expect("read config");
    let lint = alias
        .lines()
        .find(|line| line.trim_start().starts_with("lint ="))
        .expect("the `cargo lint` alias");
    let whole = lint.contains("--workspace") || lint.split_whitespace().any(|w| w == "--all");
    assert!(
        !whole || lint.contains(&format!("--exclude {APP}")),
        "`cargo lint` builds the app: {lint}"
    );
    let reaching = members_reaching_gpui();
    assert!(
        reaching.is_empty(),
        "only `{APP}` may reach GPUI, directly or through another crate:\n{}",
        reaching.join("\n")
    );
}

/// The recipes the gates run (`verify` and each gate of CONTRIBUTING.md),
/// which must never build the app.
const GATE_RECIPES: &[&str] = &[
    "verify",
    "format-check",
    "lint",
    "test",
    "msrv",
    "coverage",
    "debt",
];

/// The app's own recipes: the only ones that build it.
const APP_RECIPES: &[&str] = &["clippy-app", "test-app", "run-app", "bundle"];

/// One recipe of a justfile: its name, the recipes it depends on, its body.
struct Recipe<'a> {
    name: &'a str,
    deps: Vec<&'a str>,
    body: Vec<&'a str>,
}

/// The recipes of `justfile`: a header is an unindented `name args: deps`
/// line (not a `name := value` assignment); its body is the indented lines
/// under it.
fn recipes(justfile: &str) -> Vec<Recipe<'_>> {
    let mut out: Vec<Recipe<'_>> = Vec::new();
    for line in justfile.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(recipe) = out.last_mut() {
                recipe.body.push(line.trim());
            }
            continue;
        }
        let code = line.trim();
        if code.is_empty()
            || code.starts_with('#')
            || code.contains(":=")
            || code.starts_with("set ")
        {
            continue;
        }
        let Some((head, deps)) = code.split_once(':') else {
            continue;
        };
        let name = head.split_whitespace().next().unwrap_or_default();
        out.push(Recipe {
            name,
            deps: deps.split_whitespace().collect(),
            body: Vec::new(),
        });
    }
    out
}

/// What in `justfile` would build the app outside its own recipes: a recipe
/// that builds the whole workspace (`--workspace`, `--all`), or a gate
/// recipe that names the app or runs one of its recipes, directly or
/// through the recipes it depends on.
fn gate_violations(justfile: &str) -> Vec<String> {
    let all = recipes(justfile);
    let mut violations = Vec::new();
    for recipe in &all {
        // rustfmt compiles nothing: `cargo fmt --all` formats the app too.
        for line in recipe
            .body
            .iter()
            .filter(|line| !line.starts_with("cargo fmt"))
        {
            if line
                .split_whitespace()
                .any(|w| w == "--workspace" || w == "--all")
            {
                violations.push(format!(
                    "`{}` builds the whole workspace, the app with it: {line}",
                    recipe.name
                ));
            }
        }
    }
    for gate in GATE_RECIPES {
        let mut stack = vec![*gate];
        let mut seen = BTreeSet::new();
        while let Some(name) = stack.pop() {
            if !seen.insert(name) {
                continue;
            }
            if APP_RECIPES.contains(&name) {
                violations.push(format!(
                    "the gate `{gate}` runs `{name}`, which builds the app"
                ));
                continue;
            }
            let Some(recipe) = all.iter().find(|r| r.name == name) else {
                continue;
            };
            for line in &recipe.body {
                if line.contains("{{app}}") || line.contains(APP) {
                    violations.push(format!(
                        "the gate `{gate}` builds the app in `{name}`: {line}"
                    ));
                }
            }
            stack.extend(recipe.deps.iter().copied());
        }
    }
    violations
}

#[test]
fn a_gate_that_would_build_the_app_is_caught() {
    let fine = "core := \"-p a\"\napp := \"-p lulu-app\"\n\n# Test.\nverify: lint test\nlint:\n    cargo clippy {{core}} --all-targets --all-features\ntest:\n    cargo test {{core}}\ntest-app:\n    cargo test {{app}}\n";
    assert!(
        gate_violations(fine).is_empty(),
        "{:?}",
        gate_violations(fine)
    );
    for (planted, why) in [
        (
            fine.replace("verify: lint test", "verify: lint test test-app"),
            "runs `test-app`",
        ),
        (
            fine.replace("cargo test {{core}}", "cargo test {{core}} {{app}}"),
            "builds the app in `test`",
        ),
        (
            fine.replace("cargo test {{core}}", "cargo test --all"),
            "builds the whole workspace",
        ),
        (
            fine.replace("cargo test {{app}}", "cargo test --workspace"),
            "builds the whole workspace",
        ),
    ] {
        let found = gate_violations(&planted);
        assert!(found.iter().any(|v| v.contains(why)), "{why}: {found:?}");
    }
}

/// The packages the justfile's `core := "-p a -p b"` names.
fn core_packages(justfile: &str) -> Vec<&str> {
    let line = justfile
        .lines()
        .find(|line| line.starts_with("core :="))
        .expect("the justfile defines `core`");
    let list = line
        .split_once('"')
        .and_then(|(_, rest)| rest.rsplit_once('"'))
        .map_or("", |(list, _)| list);
    let words: Vec<&str> = list.split_whitespace().collect();
    words
        .chunks(2)
        .map(|pair| {
            assert_eq!(pair[0], "-p", "`core` is `-p <package>` pairs: {list}");
            pair[1]
        })
        .collect()
}

/// Every workspace member but [`APP`] that reaches a GPUI crate (a package
/// named `gpui` or `gpui-*`) in the resolved graph, through any kind of
/// dependency on any platform, with the path it takes.
fn members_reaching_gpui() -> Vec<String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value =
        serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");
    let name_of: BTreeMap<&str, &str> = metadata["packages"]
        .as_array()
        .expect("metadata has packages")
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?, p["name"].as_str()?)))
        .collect();
    let deps_of: BTreeMap<&str, Vec<&str>> = metadata["resolve"]["nodes"]
        .as_array()
        .expect("metadata has a resolve graph")
        .iter()
        .filter_map(|node| {
            let deps = node["deps"]
                .as_array()?
                .iter()
                .filter_map(|dep| dep["pkg"].as_str())
                .collect();
            Some((node["id"].as_str()?, deps))
        })
        .collect();
    let is_gpui = |id: &str| {
        name_of
            .get(id)
            .is_some_and(|name| *name == "gpui" || name.starts_with("gpui-"))
    };
    let mut reaching = Vec::new();
    for member in metadata["workspace_members"]
        .as_array()
        .expect("metadata has workspace_members")
        .iter()
        .filter_map(Value::as_str)
    {
        if name_of.get(member) == Some(&APP) {
            continue;
        }
        // Breadth first, remembering how each crate was reached.
        let mut came_from: BTreeMap<&str, &str> = BTreeMap::new();
        let mut queue = std::collections::VecDeque::from([member]);
        while let Some(id) = queue.pop_front() {
            if is_gpui(id) {
                let mut path = vec![name_of[id]];
                let mut at = id;
                while let Some(from) = came_from.get(at) {
                    path.push(name_of[from]);
                    at = from;
                }
                path.reverse();
                reaching.push(path.join(" -> "));
                break;
            }
            for dep in deps_of.get(id).into_iter().flatten() {
                if *dep != member && !came_from.contains_key(dep) {
                    came_from.insert(dep, id);
                    queue.push_back(dep);
                }
            }
        }
    }
    reaching
}

#[test]
fn nothing_in_sdk_implements_capability() {
    let workspace = load_workspace();
    let violations = capability_violations(&workspace);
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

// ---------------------------------------------------------------------------
// The workspace, from `cargo metadata`.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Folder {
    Clients,
    Sdk,
    Capabilities,
    Examples,
}

impl Folder {
    /// The folder a package belongs to, from its directory relative to the
    /// workspace root.
    fn of(relative_dir: &str) -> Option<Self> {
        match relative_dir.split('/').next()? {
            "clients" => Some(Self::Clients),
            "sdk" => Some(Self::Sdk),
            "capabilities" => Some(Self::Capabilities),
            "examples" => Some(Self::Examples),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Clients => "clients/",
            Self::Sdk => "sdk/",
            Self::Capabilities => "capabilities/",
            Self::Examples => "examples/",
        }
    }

    fn is_client(self) -> bool {
        matches!(self, Self::Clients | Self::Examples)
    }
}

#[derive(Debug)]
struct Package {
    name: String,
    folder: Option<Folder>,
    /// The package directory relative to the workspace root, `/`-separated.
    dir: String,
    /// Workspace packages this one names under `[dependencies]`.
    deps: BTreeSet<String>,
    /// Source roots of the library and binary targets.
    roots: Vec<PathBuf>,
}

struct Workspace {
    root: PathBuf,
    packages: Vec<Package>,
}

fn load_workspace() -> Workspace {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value =
        serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");
    parse_workspace(&metadata)
}

fn parse_workspace(metadata: &Value) -> Workspace {
    let root = PathBuf::from(
        metadata["workspace_root"]
            .as_str()
            .expect("metadata has workspace_root"),
    );
    let raw = metadata["packages"]
        .as_array()
        .expect("metadata has packages");
    let dir_of = |package: &Value| -> PathBuf {
        let manifest = package["manifest_path"]
            .as_str()
            .expect("package has manifest_path");
        Path::new(manifest)
            .parent()
            .expect("a manifest sits in a directory")
            .to_path_buf()
    };
    // Workspace dependencies are path dependencies; matching on the path
    // (not the name) keeps a crates.io crate that shares a member's name out.
    let name_at: BTreeMap<PathBuf, &str> = raw
        .iter()
        .map(|p| (dir_of(p), p["name"].as_str().expect("package has name")))
        .collect();
    let packages = raw
        .iter()
        .map(|package| {
            let dir = dir_of(package);
            let relative = dir
                .strip_prefix(&root)
                .expect("a workspace member sits under the workspace root")
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let deps = package["dependencies"]
                .as_array()
                .expect("package has dependencies")
                .iter()
                .filter(|dep| dep["kind"].is_null())
                .filter_map(|dep| dep["path"].as_str())
                .filter_map(|path| name_at.get(Path::new(path)))
                .map(|name| (*name).to_owned())
                .collect();
            let roots = package["targets"]
                .as_array()
                .expect("package has targets")
                .iter()
                .filter(|target| {
                    target["kind"].as_array().is_some_and(|kinds| {
                        kinds.iter().all(|kind| {
                            !matches!(
                                kind.as_str(),
                                Some("test" | "bench" | "example" | "custom-build")
                            )
                        })
                    })
                })
                .filter_map(|target| target["src_path"].as_str())
                .map(PathBuf::from)
                .collect();
            Package {
                name: package["name"]
                    .as_str()
                    .expect("package has name")
                    .to_owned(),
                folder: Folder::of(&relative),
                dir: relative,
                deps,
                roots,
            }
        })
        .collect();
    Workspace { root, packages }
}

// ---------------------------------------------------------------------------
// Rule 1: which folder may depend on which.
// ---------------------------------------------------------------------------

fn dependency_violations(packages: &[Package], client_edges: &[(&str, &str)]) -> Vec<String> {
    let folder_of: BTreeMap<&str, Option<Folder>> = packages
        .iter()
        .map(|p| (p.name.as_str(), p.folder))
        .collect();
    let mut violations = Vec::new();
    for package in packages {
        let Some(from) = package.folder else {
            violations.push(format!(
                "`{}` ({}) is outside clients/, sdk/, capabilities/ and examples/: \
                 every package belongs to one of those folders",
                package.name, package.dir
            ));
            continue;
        };
        let on_umbrella = package.deps.contains(UMBRELLA) && from == Folder::Examples;
        for dep in &package.deps {
            let Some(Some(to)) = folder_of.get(dep.as_str()).copied() else {
                continue; // a dependency outside the folders is reported on its own
            };
            let rule = if on_umbrella && dep != UMBRELLA {
                Some("an agent on `lulu-sdk` depends on no other crate of this repository")
            } else {
                broken_rule(from, to, &package.name, dep, client_edges)
            };
            if let Some(rule) = rule {
                violations.push(format!(
                    "`{}` ({}) depends on `{dep}` ({}): {rule}",
                    package.name,
                    from.label(),
                    to.label()
                ));
            }
        }
    }
    for (from, to) in client_edges {
        let exists = packages
            .iter()
            .any(|p| p.name == *from && p.deps.contains(*to));
        if !exists {
            violations.push(format!(
                "the pinned client edge `{from}` -> `{to}` no longer exists: \
                 remove it from CLIENT_EDGES"
            ));
        }
    }
    violations
}

fn broken_rule(
    from: Folder,
    to: Folder,
    name: &str,
    dep: &str,
    client_edges: &[(&str, &str)],
) -> Option<&'static str> {
    if to.is_client() && !client_edges.contains(&(name, dep)) {
        return Some("nothing may depend on a client");
    }
    if dep == SESSIONS && name != SESSIONS_OWNER {
        return Some(
            "`sessions` is `capability-memory`'s transcript backend: nothing else may use it",
        );
    }
    match (from, to) {
        (Folder::Sdk | Folder::Capabilities, Folder::Sdk) if dep == UMBRELLA => {
            Some("only a client may depend on `lulu-sdk`")
        }
        (Folder::Sdk, Folder::Capabilities) if name != UMBRELLA => {
            Some("sdk/ may depend only on sdk/")
        }
        (Folder::Clients | Folder::Examples, Folder::Sdk) if !FRONT_DOORS.contains(&dep) => {
            Some("a client may depend only on `agent` or `lulu-sdk` from sdk/")
        }
        (Folder::Capabilities, Folder::Sdk) if LOOP_CRATES.contains(&dep) => {
            Some("capabilities/ may not depend on `agent` or `providers`")
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Rule 2: nothing in `sdk/` implements `Capability`.
// ---------------------------------------------------------------------------

fn capability_violations(workspace: &Workspace) -> Vec<String> {
    let sdk: Vec<&Package> = workspace
        .packages
        .iter()
        .filter(|p| p.folder == Some(Folder::Sdk))
        .collect();
    let mut violations = Vec::new();
    for package in &sdk {
        let impls = capability_impls(&package.roots);
        if !impls.is_empty() {
            let at = impls
                .iter()
                .map(|(file, line)| {
                    let file = file.strip_prefix(&workspace.root).unwrap_or(file);
                    format!("{}:{line}", file.display())
                })
                .collect::<Vec<_>>()
                .join(", ");
            violations.push(format!(
                "`{}` (sdk/) implements `Capability` at {at}: nothing in sdk/ may \
                 implement `Capability`; a feature belongs in capabilities/",
                package.name
            ));
        }
    }
    violations
}

/// Every `impl ... Capability for` outside test code in the module trees
/// under `roots`, as `(file, line)`.
fn capability_impls(roots: &[PathBuf]) -> Vec<(PathBuf, usize)> {
    let mut found = Vec::new();
    let mut queue: Vec<(PathBuf, PathBuf)> = roots
        .iter()
        .map(|root| {
            let dir = root.parent().expect("a source root sits in a directory");
            (root.clone(), dir.to_path_buf())
        })
        .collect();
    let mut seen = BTreeSet::new();
    while let Some((file, module_dir)) = queue.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        let source =
            fs::read_to_string(&file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        let mut code = blank_comments_and_literals(&source);
        blank_test_items(&mut code);
        for offset in capability_impl_offsets(&code) {
            let line = source[..offset].matches('\n').count() + 1;
            found.push((file.clone(), line));
        }
        queue.extend(file_modules(&code, &source, &file, &module_dir));
    }
    found.sort();
    found
}

/// The `mod name;` declarations in `code`, resolved to `(file, module dir)`.
fn file_modules(
    code: &[u8],
    source: &str,
    file: &Path,
    module_dir: &Path,
) -> Vec<(PathBuf, PathBuf)> {
    // Inline modules, for the directory their file modules live in.
    let mut inline: Vec<(usize, usize, String)> = Vec::new();
    let mut declared: Vec<(usize, String)> = Vec::new();
    for start in word_offsets(code, b"mod") {
        let mut at = skip_whitespace(code, start + 3);
        let name_start = at;
        while at < code.len() && is_ident(code[at]) {
            at += 1;
        }
        if at == name_start || code[name_start].is_ascii_digit() {
            continue; // `mod` inside a macro body, such as `mod $name;`
        }
        let name = String::from_utf8_lossy(&code[name_start..at]).into_owned();
        at = skip_whitespace(code, at);
        match code.get(at) {
            Some(b';') => declared.push((start, name)),
            Some(b'{') => inline.push((at, matching_close(code, at), name)),
            _ => {}
        }
    }
    declared
        .into_iter()
        .map(|(offset, name)| {
            if let Some(path) = path_attribute(code, source, offset) {
                let target = file
                    .parent()
                    .expect("a source file sits in a directory")
                    .join(path);
                let dir = target
                    .parent()
                    .expect("a module file sits in a directory")
                    .to_path_buf();
                return (target, dir);
            }
            let mut dir = module_dir.to_path_buf();
            let mut enclosing: Vec<&(usize, usize, String)> = inline
                .iter()
                .filter(|(open, close, _)| *open < offset && offset < *close)
                .collect();
            enclosing.sort_by_key(|(open, _, _)| *open);
            for (_, _, inline_name) in enclosing {
                dir.push(inline_name);
            }
            let flat = dir.join(format!("{name}.rs"));
            let nested = dir.join(&name).join("mod.rs");
            let target = if flat.is_file() {
                flat
            } else if nested.is_file() {
                nested
            } else {
                panic!(
                    "{}: `mod {name};` resolves to neither {} nor {}",
                    file.display(),
                    flat.display(),
                    nested.display()
                )
            };
            (target, dir.join(name))
        })
        .collect()
}

/// The value of a `#[path = "..."]` attribute on the item that starts at
/// `offset`, read from the attributes since the previous item.
fn path_attribute(code: &[u8], source: &str, offset: usize) -> Option<String> {
    let head = code[..offset]
        .iter()
        .rposition(|b| matches!(b, b';' | b'{' | b'}'))
        .map_or(0, |i| i + 1);
    let mut at = head;
    while at < offset {
        if let Some(after) = match_tokens(code, at, &["#", "[", "path", "=", "\""]) {
            let close = after + code[after..].iter().position(|b| *b == b'"')?;
            return Some(source[after..close].to_owned());
        }
        at += 1;
    }
    None
}

/// Offsets of each `impl` whose trait path ends in `Capability`.
fn capability_impl_offsets(code: &[u8]) -> Vec<usize> {
    word_offsets(code, b"impl")
        .into_iter()
        .filter(|start| {
            let mut at = skip_whitespace(code, start + 4);
            if code.get(at) == Some(&b'<') {
                at = skip_generics(code, at);
            }
            at = skip_whitespace(code, at);
            let path_start = at;
            while at < code.len() && (is_ident(code[at]) || code[at] == b':') {
                at += 1;
            }
            let path = &code[path_start..at];
            let last = path.rsplit(|b| *b == b':').next().unwrap_or(path);
            last == b"Capability" && starts_word(code, skip_whitespace(code, at), b"for")
        })
        .collect()
}

// ---------------------------------------------------------------------------
// A small Rust scanner: enough to find items, never a parser.
// ---------------------------------------------------------------------------

/// `source` with the contents of comments and string and char literals
/// replaced by spaces (newlines kept), so offsets and lines still match.
fn blank_comments_and_literals(source: &str) -> Vec<u8> {
    let bytes = source.as_bytes();
    let mut code = bytes.to_vec();
    let blank = |code: &mut Vec<u8>, from: usize, to: usize| {
        for byte in &mut code[from..to.min(bytes.len())] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    let mut i = 0;
    while i < bytes.len() {
        let prev_is_ident = i > 0 && is_ident(bytes[i - 1]);
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let end = bytes[i..]
                    .iter()
                    .position(|b| *b == b'\n')
                    .map_or(bytes.len(), |n| i + n);
                blank(&mut code, i, end);
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let mut depth = 0usize;
                let mut j = i;
                while j < bytes.len() {
                    if bytes[j..].starts_with(b"/*") {
                        depth += 1;
                        j += 2;
                    } else if bytes[j..].starts_with(b"*/") {
                        depth -= 1;
                        j += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        j += 1;
                    }
                }
                blank(&mut code, i, j);
                i = j;
            }
            b'"' => {
                let end = string_end(bytes, i + 1);
                blank(&mut code, i + 1, end - 1);
                i = end;
            }
            b'\'' => match char_literal_end(bytes, i) {
                Some(end) => {
                    blank(&mut code, i + 1, end - 1);
                    i = end;
                }
                None => i += 1, // a lifetime or a label
            },
            b'r' | b'b' | b'c' if !prev_is_ident => {
                let mut j = i;
                if matches!(bytes[j], b'b' | b'c') {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'r') {
                    j += 1;
                    let hashes = bytes[j..].iter().take_while(|b| **b == b'#').count();
                    j += hashes;
                    if bytes.get(j) == Some(&b'"') {
                        let mut terminator = vec![b'"'];
                        terminator.extend(std::iter::repeat_n(b'#', hashes));
                        let end = bytes[j + 1..]
                            .windows(terminator.len())
                            .position(|w| w == terminator.as_slice())
                            .map_or(bytes.len(), |n| j + 1 + n);
                        blank(&mut code, j + 1, end);
                        i = end + terminator.len();
                        continue;
                    }
                } else if j > i && matches!(bytes.get(j), Some(b'"' | b'\'')) {
                    i = j; // `b"..."`, `c"..."`, `b'x'`: scan the literal itself
                    continue;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    code
}

/// The offset just past the `"` closing a string whose contents start at `from`.
fn string_end(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// The offset just past a char literal opening at `open`, or `None` for a
/// lifetime.
fn char_literal_end(bytes: &[u8], open: usize) -> Option<usize> {
    if bytes.get(open + 1) == Some(&b'\\') {
        let close = bytes[open + 3..].iter().position(|b| *b == b'\'')?;
        return Some(open + 3 + close + 1);
    }
    let first = *bytes.get(open + 1)?;
    let width = match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    };
    (bytes.get(open + 1 + width) == Some(&b'\'')).then_some(open + 2 + width)
}

/// Blank every item marked `#[cfg(test)]`: a module, function, impl, `use`,
/// statement, field or variant.
fn blank_test_items(code: &mut [u8]) {
    let mut i = 0;
    while i < code.len() {
        let Some(after) = match_tokens(code, i, &["#", "[", "cfg", "(", "test", ")", "]"]) else {
            i += 1;
            continue;
        };
        let end = item_end(code, after);
        for byte in &mut code[i..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        i = end;
    }
}

/// Where the item after its attributes (from `from`) ends: after its body's
/// closing `}`, after its `;`, or at the `,` or `}` that ends a field,
/// variant or arm.
fn item_end(code: &[u8], from: usize) -> usize {
    let mut depth = 0usize;
    let mut i = from;
    while i < code.len() {
        match code[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return i + 1,
            b',' if depth == 0 => return i,
            b'}' if depth == 0 => return i,
            b'{' if depth == 0 => return matching_close(code, i) + 1,
            _ => {}
        }
        i += 1;
    }
    code.len()
}

/// The offset of the `}` matching the `{` at `open`.
fn matching_close(code: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, byte) in code.iter().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    code.len().saturating_sub(1)
}

/// The offset just past a balanced `<...>` opening at `open`; `->` inside
/// (as in `F: Fn() -> T`) doesn't close it.
fn skip_generics(code: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    let mut i = open;
    while i < code.len() {
        match code[i] {
            b'-' if code.get(i + 1) == Some(&b'>') => i += 1,
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    code.len()
}

/// Matches `tokens` at `at`, allowing whitespace before each; returns the
/// offset just past the last one.
fn match_tokens(code: &[u8], at: usize, tokens: &[&str]) -> Option<usize> {
    let mut i = at;
    for (n, token) in tokens.iter().enumerate() {
        if n > 0 {
            i = skip_whitespace(code, i);
        }
        if !code[i..].starts_with(token.as_bytes()) {
            return None;
        }
        i += token.len();
    }
    Some(i)
}

/// Offsets where `word` stands as a whole identifier.
fn word_offsets(code: &[u8], word: &[u8]) -> Vec<usize> {
    (0..code.len())
        .filter(|i| (*i == 0 || !is_ident(code[i - 1])) && starts_word(code, *i, word))
        .collect()
}

fn starts_word(code: &[u8], at: usize, word: &[u8]) -> bool {
    code[at.min(code.len())..].starts_with(word)
        && code.get(at + word.len()).is_none_or(|b| !is_ident(*b))
}

fn skip_whitespace(code: &[u8], mut at: usize) -> usize {
    while at < code.len() && code[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

// ---------------------------------------------------------------------------
// The checks catch what they claim to: each rule broken on purpose.
// ---------------------------------------------------------------------------

fn package(name: &str, dir: &str, deps: &[&str]) -> Package {
    Package {
        name: name.to_owned(),
        folder: Folder::of(dir),
        dir: dir.to_owned(),
        deps: deps.iter().map(|d| (*d).to_owned()).collect(),
        roots: Vec::new(),
    }
}

/// A workspace that follows every rule, with `extra` added.
fn packages_with(extra: Package) -> Vec<Package> {
    vec![
        package("lulu", "clients/cli", &["acp", "agent", "capability-io"]),
        package("acp", "clients/acp", &["agent", "capability-io"]),
        package(
            "http-host",
            "examples/http-host",
            &["agent", "capability-io"],
        ),
        package("model", "sdk/model", &[]),
        package("capabilities-core", "sdk/capabilities-core", &["model"]),
        package("agent", "sdk/agent", &["capabilities-core", "providers"]),
        package("providers", "sdk/providers", &["model"]),
        package("lulu-sdk", "sdk/lulu-sdk", &["agent", "capability-io"]),
        package("sdk-agent", "examples/sdk-agent", &["lulu-sdk"]),
        package("sessions", "capabilities/sessions", &["capabilities-core"]),
        package(
            "capability-memory",
            "capabilities/memory",
            &["capabilities-core", "sessions"],
        ),
        package("capability-io", "capabilities/io", &["capabilities-core"]),
        extra,
    ]
}

fn only_violation(packages: &[Package]) -> String {
    let violations = dependency_violations(packages, CLIENT_EDGES);
    assert_eq!(violations.len(), 1, "{violations:#?}");
    violations[0].clone()
}

#[test]
fn a_workspace_that_follows_the_rules_passes() {
    let packages = packages_with(package("tool-macro", "sdk/tool-macro", &[]));
    assert_eq!(
        dependency_violations(&packages, CLIENT_EDGES),
        Vec::<String>::new()
    );
}

#[test]
fn breaking_a_folder_rule_names_the_crate_and_the_rule() {
    let cases = [
        (
            package("config", "sdk/config", &["capability-io"]),
            "`config` (sdk/) depends on `capability-io` (capabilities/): sdk/ may depend only on sdk/",
        ),
        (
            package("capability-web", "capabilities/web", &["agent"]),
            "`capability-web` (capabilities/) depends on `agent` (sdk/): capabilities/ may not depend on `agent` or `providers`",
        ),
        (
            package("capability-web", "capabilities/web", &["providers"]),
            "`capability-web` (capabilities/) depends on `providers` (sdk/): capabilities/ may not depend on `agent` or `providers`",
        ),
        (
            package("capability-web", "capabilities/web", &["acp"]),
            "`capability-web` (capabilities/) depends on `acp` (clients/): nothing may depend on a client",
        ),
        (
            package("config", "sdk/config", &["lulu"]),
            "`config` (sdk/) depends on `lulu` (clients/): nothing may depend on a client",
        ),
        (
            package("zed", "clients/zed", &["agent", "providers"]),
            "`zed` (clients/) depends on `providers` (sdk/): a client may depend only on `agent` or `lulu-sdk` from sdk/",
        ),
        (
            package("zed", "clients/zed", &["capabilities-core"]),
            "`zed` (clients/) depends on `capabilities-core` (sdk/): a client may depend only on `agent` or `lulu-sdk` from sdk/",
        ),
        (
            package("host", "examples/host", &["agent", "model"]),
            "`host` (examples/) depends on `model` (sdk/): a client may depend only on `agent` or `lulu-sdk` from sdk/",
        ),
        (
            package("bot", "examples/bot", &["lulu-sdk", "capability-io"]),
            "`bot` (examples/) depends on `capability-io` (capabilities/): an agent on `lulu-sdk` depends on no other crate of this repository",
        ),
        (
            package("bot", "examples/bot", &["agent", "lulu-sdk"]),
            "`bot` (examples/) depends on `agent` (sdk/): an agent on `lulu-sdk` depends on no other crate of this repository",
        ),
        (
            package("capability-web", "capabilities/web", &["lulu-sdk"]),
            "`capability-web` (capabilities/) depends on `lulu-sdk` (sdk/): only a client may depend on `lulu-sdk`",
        ),
        (
            package("config", "sdk/config", &["lulu-sdk"]),
            "`config` (sdk/) depends on `lulu-sdk` (sdk/): only a client may depend on `lulu-sdk`",
        ),
        (
            package("zed", "clients/zed", &["acp"]),
            "`zed` (clients/) depends on `acp` (clients/): nothing may depend on a client",
        ),
        (
            package("config", "sdk/config", &["http-host"]),
            "`config` (sdk/) depends on `http-host` (examples/): nothing may depend on a client",
        ),
        (
            package("xtask", "tools/xtask", &[]),
            "`xtask` (tools/xtask) is outside clients/, sdk/, capabilities/ and examples/: every package belongs to one of those folders",
        ),
        (
            package(
                "capability-web",
                "capabilities/web",
                &["capabilities-core", "sessions"],
            ),
            "`capability-web` (capabilities/) depends on `sessions` (capabilities/): `sessions` is `capability-memory`'s transcript backend: nothing else may use it",
        ),
        (
            package("zed", "clients/zed", &["agent", "sessions"]),
            "`zed` (clients/) depends on `sessions` (capabilities/): `sessions` is `capability-memory`'s transcript backend: nothing else may use it",
        ),
    ];
    for (extra, expected) in cases {
        assert_eq!(only_violation(&packages_with(extra)), expected);
    }
}

#[test]
fn a_pinned_client_edge_that_is_gone_fails() {
    let mut packages = packages_with(package("tool-macro", "sdk/tool-macro", &[]));
    packages[0].deps.remove("acp");
    assert_eq!(
        only_violation(&packages),
        "the pinned client edge `lulu` -> `acp` no longer exists: remove it from CLIENT_EDGES"
    );
}

/// A throwaway `sdk/` crate: `files` are `(path under the crate, contents)`,
/// with the library root at `src/lib.rs`.
fn sdk_crate(root: &Path, name: &str, files: &[(&str, &str)]) -> Package {
    let dir = format!("sdk/{name}");
    for (path, contents) in files {
        let path = root.join(&dir).join(path);
        fs::create_dir_all(path.parent().expect("a file sits in a directory"))
            .expect("create the crate's directories");
        fs::write(&path, contents).expect("write a crate file");
    }
    Package {
        roots: vec![root.join(&dir).join("src/lib.rs")],
        ..package(name, &dir, &[])
    }
}

fn scan(root: &Path, packages: Vec<Package>) -> Vec<String> {
    let workspace = Workspace {
        root: root.to_path_buf(),
        packages,
    };
    capability_violations(&workspace)
}

#[test]
fn a_capability_impl_under_sdk_fails_and_names_the_crate() {
    let root = tempfile::TempDir::new().expect("temp workspace");
    let root = root.path();
    let feature = sdk_crate(
        root,
        "feature",
        &[
            ("src/lib.rs", "pub mod outer {\n    pub mod inner;\n}\n"),
            (
                "src/outer/inner.rs",
                "use capabilities_core::Capability;\n\n\
                 pub struct Feature;\n\
                 impl<T: Fn() -> u8> capabilities_core::Capability for Feature {}\n",
            ),
        ],
    );
    assert_eq!(
        scan(root, vec![feature]),
        [
            "`feature` (sdk/) implements `Capability` at sdk/feature/src/outer/inner.rs:4: \
          nothing in sdk/ may implement `Capability`; a feature belongs in capabilities/"
        ]
    );
}

#[test]
fn test_code_comments_and_strings_are_not_capability_impls() {
    let root = tempfile::TempDir::new().expect("temp workspace");
    let root = root.path();
    let lib = r##"
//! impl Capability for Docs {}
/* impl Capability for Block /* nested */ {} */
pub const TEXT: &str = "impl Capability for Text {}";
pub const RAW: &str = r#"impl Capability for "Raw" {}"#;
pub const QUOTE: char = '"';
pub fn object(cap: &dyn Capability) -> &dyn Capability { cap }
impl dyn Capability {}
pub struct Holder<'a>(&'a str);

#[cfg(test)]
mod tests;

#[cfg(test)]
mod inline {
    impl Capability for Double {}
}

#[cfg( test )]
impl Capability for Spaced {}

pub mod real;
"##;
    let quiet = sdk_crate(
        root,
        "quiet",
        &[
            ("src/lib.rs", lib),
            ("src/tests.rs", "impl Capability for TestDouble {}\n"),
            ("src/real/mod.rs", "pub struct Real;\n"),
        ],
    );
    assert_eq!(scan(root, vec![quiet]), Vec::<String>::new());
}
