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
//! `examples/` hosts follow the `clients/` rules; the example plugin's hook
//! ([`HOOK_EXAMPLE`]) depends on no crate here at all. The one client-to-client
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
//! Third rule: one Rust and one gate. `rust-toolchain.toml` pins the one
//! Rust everything builds with; `rust-version` in `Cargo.toml` (the minimum
//! supported version) and CI's `RUSTUP_TOOLCHAIN` say the same version, and no
//! recipe picks another compiler. `just verify` runs every gate (format,
//! clippy, every test with coverage, the dependency gates, the notices), and
//! clippy, coverage and the `cargo lint` alias cover the whole workspace, the
//! desktop app included. Only [`APP`] reaches a GPUI crate anywhere in the
//! resolved graph, so the SDK and the other clients stay free of it.
//!
//! Fourth rule: the seven crates `capabilities-core` is built on keep the
//! arrows `core_parts` lists, and nothing but the core and the seven names
//! one of them, so callers take what they hold from `capabilities_core`.
//!
//! Fifth rule: only `clients/` and `examples/` depend on `anyhow`
//! (`program_edge`).

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test harness: a failed step (cargo metadata, a missing module file) should fail the test loudly"
)]
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

#[path = "architecture/capability_crates.rs"]
mod capability_crates;
#[path = "architecture/capability_names.rs"]
mod capability_names;
#[path = "architecture/core_parts.rs"]
mod core_parts;
#[path = "architecture/gates.rs"]
mod gates;
#[path = "architecture/program_edge.rs"]
mod program_edge;
#[path = "architecture/rust.rs"]
mod rust;
#[path = "architecture/scans.rs"]
mod scans;

use gates::{gate_violations, members_reaching_gpui};
use scans::{capability_violations, scan_for_removed_names};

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

/// The example plugin's hook program (`examples/plugins/redact-paths`): a
/// tiny binary plugin authors copy, so it is built on no crate of this
/// repository.
const HOOK_EXAMPLE: &str = "redact-paths-hook";

/// The desktop app: the one package built on GPUI.
const APP: &str = "lulu-app";

#[test]
fn every_package_follows_the_folder_rules() {
    let workspace = load_workspace();
    for folder in [Folder::Clients, Folder::Sdk, Folder::Capabilities] {
        assert!(
            workspace
                .packages
                .iter()
                .any(|package| package.folder == Some(folder)),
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
        .find(|package| package.name == SDK_EXAMPLE)
        .expect("the SDK example is a workspace member");
    assert_eq!(example.folder, Some(Folder::Examples), "{}", example.dir);
    assert_eq!(
        example.deps.iter().collect::<Vec<_>>(),
        [UMBRELLA],
        "`{SDK_EXAMPLE}` must depend on `{UMBRELLA}` and no other crate of this repository"
    );
}

#[test]
fn the_example_plugins_hook_depends_on_no_crate_of_this_repository() {
    let workspace = load_workspace();
    let hook = workspace
        .packages
        .iter()
        .find(|package| package.name == HOOK_EXAMPLE)
        .expect("the example plugin's hook is a workspace member");
    assert_eq!(hook.folder, Some(Folder::Examples), "{}", hook.dir);
    assert!(
        hook.deps.is_empty(),
        "`{HOOK_EXAMPLE}` depends on {:?}: a hook speaks JSON and needs no crate of this \
         repository, as a plugin outside it cannot have one (its tests may)",
        hook.deps
    );
}

#[test]
fn just_verify_runs_every_gate_on_the_whole_workspace() {
    let workspace = load_workspace();
    let read = |path: &str| fs::read_to_string(workspace.root.join(path)).expect(path);
    let violations = gate_violations(&read("justfile"), &read(".cargo/config.toml"));
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

#[test]
fn only_the_app_reaches_gpui() {
    let reaching = members_reaching_gpui();
    assert!(
        reaching.is_empty(),
        "only `{APP}` may reach GPUI, directly or through another crate:\n{}",
        reaching.join("\n")
    );
}

#[test]
fn one_rust_everywhere() {
    let workspace = load_workspace();
    let read = |path: &str| fs::read_to_string(workspace.root.join(path)).expect(path);
    let quoted = |file: &str, key: &str| -> Vec<String> {
        read(file)
            .lines()
            .filter(|line| line.trim_start().starts_with(key))
            .filter_map(|line| line.split('"').nth(1).map(str::to_string))
            .collect()
    };
    let channel = quoted("rust-toolchain.toml", "channel");
    assert_eq!(channel.len(), 1, "one `channel` in rust-toolchain.toml");
    let pinned = &channel[0];
    let minor = pinned
        .rsplit_once('.')
        .map_or(pinned.as_str(), |(minor, _)| minor);
    assert_eq!(
        quoted("Cargo.toml", "rust-version"),
        [minor],
        "`rust-version` is the pinned Rust ({pinned})"
    );
    let workflows = fs::read_dir(workspace.root.join(".github/workflows")).expect("workflows");
    for workflow in workflows.filter_map(Result::ok) {
        let path = format!(
            ".github/workflows/{}",
            workflow.file_name().to_string_lossy()
        );
        let versions = quoted(&path, "RUSTUP_TOOLCHAIN:")
            .into_iter()
            .chain(quoted(&path, "toolchain:"));
        for version in versions {
            assert_eq!(&version, pinned, "{path} runs Rust {version}, not {pinned}");
        }
    }
}

#[test]
fn a_gate_that_leaves_something_out_is_caught() {
    let fine = "verify: format-check lint coverage no-sandbox deny notices-check\nlint:\n    cargo clippy --workspace --all-targets\ncoverage:\n    cargo llvm-cov clean --profraw-only\n    cargo llvm-cov --no-clean --workspace --fail-under-lines 70\n";
    let alias = "lint = \"clippy --workspace --all-targets\"\n";
    assert!(
        gate_violations(fine, alias).is_empty(),
        "{:?}",
        gate_violations(fine, alias)
    );
    for (planted, config, why) in [
        (
            fine.replace(" coverage no-sandbox", " no-sandbox"),
            alias.to_string(),
            "not every gate",
        ),
        (
            fine.replace("clippy --workspace", "clippy -p lulu"),
            alias.to_string(),
            "`lint` must cover",
        ),
        (
            fine.replace(
                "--no-clean --workspace",
                "--no-clean --workspace --exclude lulu-app",
            ),
            alias.to_string(),
            "`coverage` must cover",
        ),
        (
            fine.to_string(),
            alias.replace("--workspace", "--workspace --exclude lulu-app"),
            "the `cargo lint` alias",
        ),
        (
            format!("{fine}msrv:\n    rustup run 1.95 cargo check --workspace\n"),
            alias.to_string(),
            "picks another compiler",
        ),
    ] {
        let found = gate_violations(&planted, &config);
        assert!(
            found.iter().any(|violation| violation.contains(why)),
            "{why}: {found:?}"
        );
    }
}

/// What the in-tree browser capability was called, and its surfaces: the
/// browser is the `lulu-chrome` and `lulu-playwright` plugins now, and nothing
/// in `sdk/`, `clients/` or `capabilities/` may name the crate, its client, its
/// settings page, its command or its tools again. The words
/// "web browser" and the app's open-in-browser helper do not match any of
/// these.
const REMOVED_BROWSER_NAMES: &[&str] = &[
    "capability_browser",
    "capability-browser",
    "chromiumoxide",
    "browser_navigate",
    "settings_fields::browser",
    "/browser",
];

/// The files that may spell a removed name, and why. The live check drives
/// Playwright's real vendor server, whose tool is called `browser_navigate`:
/// that is its name, not lulu's.
const REMOVED_BROWSER_NAMES_ALLOWED: &[&str] = &["capabilities/plugins/tests/live_browsers.rs"];

#[test]
fn the_in_tree_browser_is_gone_from_the_workspace() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(
        !root.join("capabilities/browser").exists(),
        "the browser capability's folder came back"
    );
    let this = Path::new(file!());
    let mut found = Vec::new();
    for folder in ["sdk", "clients", "capabilities"] {
        scan_for_removed_names(&root, &root.join(folder), this, &mut found);
    }
    assert!(
        found.is_empty(),
        "the browser is a plugin (lulu-chrome, lulu-playwright), not part of lulu:\n{}",
        found.join("\n")
    );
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
    /// Every crate this one names under `[dependencies]`, from crates.io too.
    crates: BTreeSet<String>,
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
        .map(|listed| {
            (
                dir_of(listed),
                listed["name"].as_str().expect("package has name"),
            )
        })
        .collect();
    let packages = raw
        .iter()
        .map(|package| {
            let dir = dir_of(package);
            let relative = dir
                .strip_prefix(&root)
                .expect("a workspace member sits under the workspace root")
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let normal = || {
                package["dependencies"]
                    .as_array()
                    .expect("package has dependencies")
                    .iter()
                    .filter(|dep| dep["kind"].is_null())
            };
            let crates = normal()
                .filter_map(|dep| dep["name"].as_str())
                .map(str::to_owned)
                .collect();
            let deps = normal()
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
                crates,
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
        .map(|listed| (listed.name.as_str(), listed.folder))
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
            .any(|listed| listed.name == *from && listed.deps.contains(*to));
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
// The checks catch what they claim to: each rule broken on purpose.
// ---------------------------------------------------------------------------

fn package(name: &str, dir: &str, deps: &[&str]) -> Package {
    Package {
        name: name.to_owned(),
        folder: Folder::of(dir),
        dir: dir.to_owned(),
        deps: deps.iter().map(|dep| (*dep).to_owned()).collect(),
        crates: deps.iter().map(|dep| (*dep).to_owned()).collect(),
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
        package("sessions", "sdk/sessions", &["capabilities-core"]),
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
            "`capability-web` (capabilities/) depends on `sessions` (sdk/): `sessions` is `capability-memory`'s transcript backend: nothing else may use it",
        ),
        (
            package("zed", "clients/zed", &["agent", "sessions"]),
            "`zed` (clients/) depends on `sessions` (sdk/): `sessions` is `capability-memory`'s transcript backend: nothing else may use it",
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
