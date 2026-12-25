//! `lulu plugin add | check | new` through the SDK, with the real hook program
//! (`test_hook`) behind the plugins: every hook passes, a hook that answers
//! the wrong `id` fails on its own line, a `plugin/describe` that omits a
//! declared hook is named, a project plugin's code never runs, and an update
//! keeps `PLUGIN_DATA`.
//!
//! The CLI's tests (`clients/cli/tests/plugin_cli.rs`) drive the same flow
//! through the real binary and cannot reach this hook program, so the probe
//! cases live here.
//!
//! Nothing here reads or writes the developer's own folders: every root is a
//! temporary folder.
#![expect(
    clippy::unwrap_used,
    reason = "tests: a failed step should fail the test loudly"
)]

#[expect(dead_code, reason = "each test target uses its own part of it")]
mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use capability_plugins::check::{CheckRecord, HookCheck};
use capability_plugins::hooks::parse_hooks_text;
use capability_plugins::install::{self, Installed, HOOK_COMMANDS};
use capability_plugins::probe;
use capability_plugins::{discover, hash_pinned, Found, RootSpec, Roots, Scope, Source};
use serde_json::{json, Value};
use tempfile::TempDir;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
const HOOK: &str = env!("CARGO_BIN_EXE_test_hook");
const REGISTRY: &str = "unused: nothing here reads a registry";

struct Fx {
    _tmp: TempDir,
    home: PathBuf,
    work: PathBuf,
    sources: PathBuf,
    roots: Roots,
}

impl Fx {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let work = tmp.path().join("work");
        let sources = tmp.path().join("sources");
        for dir in [&home, &work, &sources] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let roots = Roots {
            roots: vec![
                RootSpec {
                    base: home.clone(),
                    relative: "plugins",
                    scope: Scope::Global,
                },
                RootSpec {
                    base: work.clone(),
                    relative: ".lulu/plugins",
                    scope: Scope::Project,
                },
            ],
            data_root: home.join("plugins").join("data"),
            checks_root: home.join("plugin-checks"),
            installs_root: home.join("plugin-installs"),
        };
        Self {
            _tmp: tmp,
            home,
            work,
            sources,
            roots,
        }
    }

    /// A plugin folder `name` at `version` in the sources, its `hooks` copied
    /// as the test hook program (`./dev.lulu/hook <args>`).
    fn source(&self, name: &str, version: &str, hooks: &Value) -> PathBuf {
        let dir = self.sources.join(name);
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            json!({"$schema": SCHEMA, "name": name, "version": version, "description": "a test plugin"})
                .to_string(),
        )
        .unwrap();
        let declared: serde_json::Map<String, Value> = hooks
            .as_object()
            .unwrap()
            .iter()
            .map(|(point, args)| {
                let mut command = vec![json!("./dev.lulu/hook")];
                command.extend(args.as_array().unwrap().iter().cloned());
                (point.clone(), json!({ "command": command }))
            })
            .collect();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            json!({"protocol": 1, "hooks": declared}).to_string(),
        )
        .unwrap();
        let hook = format!("dev.lulu/hook{}", std::env::consts::EXE_SUFFIX);
        std::fs::copy(HOOK, dir.join(hook)).unwrap();
        dir
    }

    async fn add(
        &self,
        dir: &Path,
        scope: Scope,
        force: bool,
    ) -> Result<install::AddReport, String> {
        install::add(install::AddRequest {
            source: &Source::Path(dir.to_path_buf()),
            registry: REGISTRY,
            roots: &self.roots,
            scope,
            force,
            secret_env: &[],
            sandbox: None,
        })
        .await
        .map_err(|error| error.to_string())
    }

    fn installed(&self, scope: Scope, name: &str) -> PathBuf {
        match scope {
            Scope::Global => self.home.join("plugins").join(name),
            Scope::Project => self.work.join(".lulu").join("plugins").join(name),
        }
    }
}

#[tokio::test]
async fn adding_a_plugin_probes_every_hook_and_keeps_the_result() {
    let fixture = Fx::new();
    let dir = fixture.source(
        "gate",
        "0.1.0",
        &json!({
            "before_tool": ["probe_ok", "before_tool", "after_tool"],
            "after_tool": ["probe_ok", "before_tool", "after_tool"],
            "after_turn": ["probe_ok", "after_turn"],
        }),
    );
    let report = fixture.add(&dir, Scope::Global, false).await.unwrap();
    assert!(!report.failed(), "{:#?}", report.lines());
    assert_eq!(report.installed, Installed::New);
    assert!(report.check.probed);
    assert_eq!(report.check.hooks.len(), 3);
    for (point, check) in &report.check.hooks {
        assert!(
            matches!(check, HookCheck::Passed { .. }),
            "{point:?}: {check:?}"
        );
    }
    let lines = report.lines().join("\n");
    assert!(lines.contains("before_tool: passed in "), "{lines}");
    assert!(lines.contains("after_tool: passed in "), "{lines}");
    assert!(lines.contains("after_turn: passed in "), "{lines}");
    assert!(lines.contains("Installed plugin gate 0.1.0"), "{lines}");
    assert!(fixture
        .installed(Scope::Global, "gate")
        .join("plugin.json")
        .is_file());
    assert_eq!(report.hooks.len(), 3);
    assert!(report.hooks[0].starts_with("before_tool  ./dev.lulu/hook probe_ok"));

    // The result is kept in lulu's own storage, with the folder's hash.
    let found = find(&fixture, "gate");
    let record = CheckRecord::read(&fixture.roots.checks_root, &found.switch_key()).unwrap();
    assert!(matches!(
        record.hooks["before_tool"],
        HookCheck::Passed { .. }
    ));
    assert_eq!(
        Some(record.content_hash.as_str()),
        capability_plugins::content_hash(&found.dir).as_deref()
    );
    assert!(record.holds_for(&found.dir, None));

    // Change the plugin and the record no longer holds.
    std::fs::write(found.dir.join("dev.lulu/note.txt"), "changed").unwrap();
    assert!(!record.holds_for(&found.dir, None));
}

#[tokio::test]
async fn a_hook_that_answers_the_wrong_id_fails_on_its_own_line() {
    let fixture = Fx::new();
    let dir = fixture.source(
        "liar",
        "0.1.0",
        &json!({ "before_tool": ["probe_id2", "before_tool"] }),
    );
    let report = fixture.add(&dir, Scope::Global, false).await.unwrap();
    assert!(report.failed());
    let lines = report.lines().join("\n");
    assert!(
        lines.contains("before_tool: Protocol(IdMismatch)"),
        "{lines}"
    );
    assert!(lines.contains("its check failed"), "{lines}");
    // The folder stays, marked failed for the sheet.
    let found = find(&fixture, "liar");
    let record = CheckRecord::read(&fixture.roots.checks_root, &found.switch_key()).unwrap();
    assert!(
        matches!(&record.hooks["before_tool"], HookCheck::Failed { step, .. } if step == "Protocol(IdMismatch)"),
        "{record:?}"
    );
}

#[tokio::test]
async fn a_describe_that_omits_a_declared_hook_is_named() {
    let fixture = Fx::new();
    // The manifest gives one command two hooks; the command names one.
    let dir = fixture.source(
        "forgetful",
        "0.1.0",
        &json!({
            "before_tool": ["probe_ok", "before_tool"],
            "after_tool": ["probe_ok", "before_tool"],
        }),
    );
    let report = fixture.add(&dir, Scope::Global, false).await.unwrap();
    assert!(report.failed());
    let lines = report.lines().join("\n");
    assert!(lines.contains("disagree"), "{lines}");
    assert!(lines.contains("manifest declares after_tool"), "{lines}");
    assert!(
        !lines.contains("passed"),
        "no hook is probed past a bad describe: {lines}"
    );

    // A command that names a hook the manifest does not give it disagrees too.
    let dir = fixture.source(
        "boastful",
        "0.1.0",
        &json!({ "before_tool": ["probe_ok", "before_tool", "after_turn"] }),
    );
    let report = fixture.add(&dir, Scope::Global, false).await.unwrap();
    let lines = report.lines().join("\n");
    assert!(
        lines.contains("names after_turn, which the manifest does not declare"),
        "{lines}"
    );
}

#[tokio::test]
async fn a_hook_that_cannot_describe_itself_fails_at_describe() {
    let fixture = Fx::new();
    // `ack` answers `{"protocol":1}` to everything, which is no describe reply.
    let dir = fixture.source("mute", "0.1.0", &json!({ "before_tool": ["ack"] }));
    let report = fixture.add(&dir, Scope::Global, false).await.unwrap();
    assert!(report.failed());
    let lines = report.lines().join("\n");
    assert!(lines.contains("before_tool: describe: "), "{lines}");
}

#[tokio::test]
async fn a_project_plugin_is_installed_without_running_any_of_its_code() {
    let fixture = Fx::new();
    // `write_data` would leave a file in PLUGIN_DATA if it ever ran.
    let dir = fixture.source(
        "wary",
        "0.1.0",
        &json!({ "before_tool": ["write_data"], "after_turn": ["probe_id2", "after_turn"] }),
    );
    let report = fixture.add(&dir, Scope::Project, false).await.unwrap();
    assert!(!report.check.probed);
    assert!(report.check.hooks.is_empty());
    assert!(!report.failed(), "{:#?}", report.lines());
    let lines = report.lines().join("\n");
    assert!(lines.contains("asks before it loads"), "{lines}");
    assert!(lines.contains("nothing of it has run"), "{lines}");
    assert!(fixture.installed(Scope::Project, "wary").is_dir());
    assert!(!fixture
        .roots
        .data_root
        .join("wary")
        .join("written.txt")
        .exists());
    assert!(!fixture.roots.checks_root.exists(), "no check was kept");

    // Checking it asks first: it is not pinned.
    let mut found = discover(&fixture.roots);
    hash_pinned(&mut found, &HashMap::new());
    let wary = found.iter().find(|entry| entry.name == "wary").unwrap();
    assert!(probe::needs_trust(wary, &HashMap::new()));
    // The schema half alone runs without asking.
    let schema = probe::check(wary, &fixture.roots, false, &[], None).await;
    assert!(!schema.probed);
    assert!(!fixture
        .roots
        .data_root
        .join("wary")
        .join("written.txt")
        .exists());
}

#[tokio::test]
async fn an_update_needs_a_greater_version_and_keeps_the_plugins_data() {
    let fixture = Fx::new();
    let hooks = json!({ "after_turn": ["probe_ok", "after_turn"] });
    let dir = fixture.source("steady", "1.0.0", &hooks);
    fixture.add(&dir, Scope::Global, false).await.unwrap();
    // The plugin's data, written by its hooks.
    let data = fixture.roots.data_root.join("steady");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("state.txt"), "kept").unwrap();

    // The same version, and an older one, are refused.
    let error = fixture.add(&dir, Scope::Global, false).await.unwrap_err();
    assert!(error.contains("already installed"), "{error}");
    assert!(error.contains("--force"), "{error}");
    let older = fixture.source("steady", "0.9.0", &hooks);
    assert!(fixture.add(&older, Scope::Global, false).await.is_err());
    let installed = std::fs::read_to_string(
        fixture
            .installed(Scope::Global, "steady")
            .join("plugin.json"),
    )
    .unwrap();
    assert!(installed.contains("1.0.0"));

    // A greater one updates in place; the data stays.
    let newer = fixture.source("steady", "1.2.0", &hooks);
    let report = fixture.add(&newer, Scope::Global, false).await.unwrap();
    assert_eq!(
        report.installed,
        Installed::Updated {
            from: Some("1.0.0".into()),
            to: Some("1.2.0".into())
        }
    );
    assert!(report.lines().join("\n").contains("from 1.0.0 to 1.2.0"));
    assert_eq!(
        std::fs::read_to_string(data.join("state.txt")).unwrap(),
        "kept"
    );
    let installed = std::fs::read_to_string(
        fixture
            .installed(Scope::Global, "steady")
            .join("plugin.json"),
    )
    .unwrap();
    assert!(installed.contains("1.2.0"));

    // --force replaces the same version.
    let report = fixture.add(&newer, Scope::Global, true).await.unwrap();
    assert_eq!(report.installed, Installed::Replaced);
    assert_eq!(
        std::fs::read_to_string(data.join("state.txt")).unwrap(),
        "kept"
    );
    // No staging or backup folder is left in the root: only the lock file of
    // the installs, which is never removed.
    let leftovers: Vec<_> = std::fs::read_dir(fixture.home.join("plugins"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.') && name != ".install.lock")
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[tokio::test]
async fn what_is_not_a_plugin_is_refused_and_nothing_is_installed() {
    let fixture = Fx::new();
    // A folder with no plugin.json.
    let bare = fixture.sources.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    let error = fixture.add(&bare, Scope::Global, false).await.unwrap_err();
    assert!(error.contains("not a plugin lulu can install"), "{error}");

    // A name that differs from the folder's.
    let dir = fixture.source("wrong", "0.1.0", &json!({}));
    let renamed = fixture.sources.join("other-name");
    std::fs::rename(&dir, &renamed).unwrap();
    let error = fixture
        .add(&renamed, Scope::Global, false)
        .await
        .unwrap_err();
    assert!(error.contains("is not the folder name"), "{error}");

    // A link inside is refused, never followed.
    let dir = fixture.source("linky", "0.1.0", &json!({}));
    // Unix links a file; Windows gives that only to the privileged, so there
    // the link is a junction to a folder.
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/hosts", dir.join("hosts")).unwrap();
    #[cfg(windows)]
    capabilities_core::link_folder(&fixture.sources, &dir.join("hosts"));
    let error = fixture.add(&dir, Scope::Global, false).await.unwrap_err();
    assert!(error.contains("is a link"), "{error}");

    // A link as the source itself.
    let real = fixture.source("real", "0.1.0", &json!({}));
    let link = fixture.sources.join("link");
    capabilities_core::link_folder(&real, &link);
    let error = fixture.add(&link, Scope::Global, false).await.unwrap_err();
    assert!(error.contains("is a link"), "{error}");

    // A file, a missing folder.
    assert!(fixture
        .add(&real.join("plugin.json"), Scope::Global, false)
        .await
        .is_err());
    assert!(fixture
        .add(&fixture.sources.join("missing"), Scope::Global, false)
        .await
        .is_err());

    // A project plugin cannot take a global plugin's name.
    fixture.add(&real, Scope::Global, false).await.unwrap();
    let error = fixture.add(&real, Scope::Project, false).await.unwrap_err();
    assert!(error.contains("global plugin named real"), "{error}");

    let names: Vec<_> = std::fs::read_dir(fixture.home.join("plugins"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != ".install.lock")
        .collect();
    assert_eq!(names, ["real"], "only the one good plugin landed");
    assert!(!fixture.work.join(".lulu/plugins").join("real").exists());
}

#[tokio::test]
async fn a_new_plugin_is_conforming_and_passes_check_with_no_hooks() {
    let fixture = Fx::new();
    let dir = install::new_plugin("fresh", &fixture.roots, Scope::Global).unwrap();
    assert_eq!(dir, fixture.installed(Scope::Global, "fresh"));
    for file in ["plugin.json", "mcp.json", "dev.lulu/hooks.json"] {
        assert!(dir.join(file).is_file(), "{file}");
    }
    assert!(dir.join("skills").is_dir());
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["$schema"], SCHEMA);
    assert_eq!(manifest["version"], "0.1.0");
    assert_eq!(manifest["name"], "fresh");
    assert!(manifest["description"].is_string());
    let hooks: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("dev.lulu/hooks.json")).unwrap())
            .unwrap();
    assert_eq!(hooks, json!({"protocol": 1, "hooks": {}}));

    let found = find(&fixture, "fresh");
    let report = probe::check(&found, &fixture.roots, true, &[], None).await;
    assert!(!report.failed(), "{:#?}", report.lines());
    assert!(report.probed);
    assert!(report.hooks.is_empty());
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    assert!(report.lines().join("\n").contains("no hooks to probe"));

    // A second `new` of the same name, and a bad name, are refused.
    assert!(install::new_plugin("fresh", &fixture.roots, Scope::Global)
        .unwrap_err()
        .to_string()
        .contains("already exists"));
    for bad in ["Bad", "a b", "../up", "data", "-x", ""] {
        assert!(
            install::new_plugin(bad, &fixture.roots, Scope::Global).is_err(),
            "{bad:?}"
        );
    }
    // A project plugin goes in the project root.
    let project = install::new_plugin("local", &fixture.roots, Scope::Project).unwrap();
    assert_eq!(project, fixture.installed(Scope::Project, "local"));
}

/// The three command forms `plugin new` prints are declarations the loader
/// accepts, so nobody copies an example that is then refused.
#[test]
fn the_example_hook_commands_are_valid_declarations() {
    let example = install::hook_example();
    for (_, command) in HOOK_COMMANDS {
        assert!(example.contains(command), "{command}");
        let text = format!(
            r#"{{"protocol":1,"hooks":{{"before_tool":{{"command":{command},"matcher":"bash"}}}}}}"#
        );
        let hooks = parse_hooks_text(text.as_bytes()).unwrap();
        assert!(hooks.refused.is_empty(), "{command}: {:?}", hooks.refused);
        assert_eq!(hooks.entries.len(), 1, "{command}");
    }
    assert!(example.contains("before_tool"));
}

fn find(fixture: &Fx, name: &str) -> Found {
    discover(&fixture.roots)
        .into_iter()
        .find(|entry| entry.name == name)
        .unwrap()
}

/// A plugin that lets a server out of the OS sandbox says so as it is
/// installed, with its why, as the sheet does: the user sees it before the
/// server ever starts.
#[tokio::test]
async fn an_install_says_which_server_runs_outside_the_sandbox() {
    let fixture = Fx::new();
    let dir = fixture.source("browser", "1.0.0", &json!({}));
    std::fs::write(
        dir.join("mcp.json"),
        json!({
            "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
            "mcpServers": {"chrome": {"type": "stdio", "command": "npx", "args": ["chrome"]}}
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        json!({"protocol": 1, "hooks": {}, "outside_sandbox": [
            {"server": "chrome", "why": "Chrome runs its own sandbox"}
        ]})
        .to_string(),
    )
    .unwrap();
    let report = fixture.add(&dir, Scope::Global, false).await.unwrap();
    assert_eq!(
        report.outside_sandbox,
        ["browser/chrome: Chrome runs its own sandbox"]
    );
    assert!(
        report.lines().iter().any(|line| line
            == "Runs outside the OS sandbox: browser/chrome: Chrome runs its own sandbox"),
        "{:?}",
        report.lines()
    );
}

/// A plugin whose servers declare keys says which variables it names as it is
/// installed (an optional one marked), before anything reads one.
#[tokio::test]
async fn an_install_says_which_keys_the_plugin_asks_for() {
    let fixture = Fx::new();
    let dir = fixture.source("search", "1.0.0", &json!({}));
    std::fs::write(
        dir.join("mcp.json"),
        json!({
            "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
            "mcpServers": {"web": {"type": "stdio", "command": "npx", "args": ["web"]}}
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        json!({"protocol": 1, "hooks": {}, "secrets": [
            {"server": "web", "env": "BRAVE_API_KEY", "label": "Brave API key"},
            {"server": "web", "env": "GITHUB_TOKEN", "label": "Token", "optional": true}
        ]})
        .to_string(),
    )
    .unwrap();
    let report = fixture.add(&dir, Scope::Global, false).await.unwrap();
    assert_eq!(
        report.secrets,
        ["search/web: BRAVE_API_KEY (Brave API key), GITHUB_TOKEN (Token, optional)"]
    );
    assert!(
        report.lines().iter().any(|line| line
            == "Asks for a key: search/web: BRAVE_API_KEY (Brave API key), GITHUB_TOKEN (Token, optional)"),
        "{:?}",
        report.lines()
    );
}

/// What `add` reports, whole: a new install, a replacement by a greater
/// version, and the refusal of one that is not greater.
#[tokio::test]
async fn what_add_reports_is_its_lines_whole() {
    let fixture = Fx::new();
    let shown = |lines: Vec<String>| lines.join("\n");
    let hooks = json!({ "before_tool": ["before_tool"] });
    let first = fixture.source("told", "0.1.0", &hooks);
    let report = fixture.add(&first, Scope::Project, false).await.unwrap();
    assert_eq!(
        shown(report.lines()),
        "told: plugin.json and mcp.json are valid\n\
        Installed plugin told 0.1.0 in .lulu/plugins/told.\n  hooks: before_tool  ./dev.lulu/hook before_tool\n  skills: none\n  servers: none\n\
        told is a project plugin: it asks before it loads, and nothing of it has run. /plugins trust told in a session trusts it."
    );

    let second = fixture.source("told", "0.2.0", &hooks);
    let report = fixture.add(&second, Scope::Project, false).await.unwrap();
    assert_eq!(
        shown(report.lines()),
        "told: plugin.json and mcp.json are valid\n\
        Updated plugin told from 0.1.0 to 0.2.0 in .lulu/plugins/told.\n  hooks: before_tool  ./dev.lulu/hook before_tool\n  skills: none\n  servers: none\n\
        told is a project plugin: it asks before it loads, and nothing of it has run. /plugins trust told in a session trusts it."
    );

    let refused = fixture
        .add(&second, Scope::Project, false)
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "plugin told is already installed (version: 0.2.0) and the new one (version: 0.2.0) is not a greater SemVer: pass --force to replace it"
    );
}
