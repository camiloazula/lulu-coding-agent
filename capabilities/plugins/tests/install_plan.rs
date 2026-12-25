//! An install in two steps: the plan says what would be installed before
//! anything of it runs, and only the fetched copy and the folder it was made
//! for, unchanged, are installed by the answer to it.
#![expect(
    clippy::unwrap_used,
    reason = "tests: a failed step should fail the test loudly"
)]

#[expect(dead_code, reason = "each test target uses its own part of it")]
mod registry_repo;

use std::collections::HashMap;
use std::path::PathBuf;

use capability_plugins::install::{
    self, InstallError, Installed, PlanLine, PrepareRequest, Prepared,
};
use capability_plugins::{content_hash, trust_key, Scope, Source};
use registry_repo::Registry;
use serde_json::{json, Value};

const PLUGIN: &str = "alpha";

fn source() -> Source {
    Source::Name {
        name: PLUGIN.to_owned(),
        tag: None,
    }
}

async fn prepare_with(
    registry: &Registry,
    scope: Scope,
    force: bool,
    pins: &HashMap<String, String>,
) -> Result<Prepared, InstallError> {
    install::prepare(PrepareRequest {
        source: &source(),
        registry: &registry.address(),
        roots: &registry.roots,
        scope,
        force,
        sandbox: None,
        pins,
    })
    .await
}

async fn prepare(registry: &Registry) -> Prepared {
    prepare_with(registry, Scope::Global, false, &HashMap::new())
        .await
        .unwrap()
}

async fn apply(prepared: Prepared) -> Result<install::AddReport, InstallError> {
    let consent = prepared.plan().agreed_by_answer();
    prepared.apply(consent, &[]).await
}

/// Release `version` of the plugin with `mcp.json` and `hooks.json`, listed
/// and pinned; its commit.
fn release(registry: &Registry, version: &str, mcp: &Value, hooks: &Value) -> String {
    registry.plugin(PLUGIN, version);
    registry.file("alpha/mcp.json", &mcp.to_string());
    registry.file("alpha/dev.lulu/hooks.json", &hooks.to_string());
    registry.index(&json!({PLUGIN: {"versions": [version]}}));
    let commit = registry.commit();
    registry.pins(&json!({PLUGIN: {version: commit}}));
    registry.commit();
    commit
}

fn mcp(args: &[&str]) -> Value {
    json!({
        "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
        "mcpServers": {"chrome": {
            "type": "stdio",
            "command": "npx",
            "args": args,
            "env": {"A": "a value never shown", "B": "2"},
        }}
    })
}

fn hooks() -> Value {
    json!({
        "protocol": 1,
        "hooks": {},
        "outside_sandbox": [{"server": "chrome", "why": "Chrome runs its own · sandbox"}],
        "secrets": [{"server": "chrome", "env": "KEY", "label": "Key"}],
    })
}

fn released() -> (Registry, String) {
    let registry = Registry::new();
    let commit = release(&registry, "0.1.0", &mcp(&["-y", "chrome@1"]), &hooks());
    (registry, commit)
}

fn text(lines: &[PlanLine]) -> String {
    lines
        .iter()
        .map(|line| {
            assert_eq!(line.warns, line.text.starts_with("  warning: "), "{line:?}");
            line.text.as_str()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const SANDBOX_OFF: &str =
    "  warning: the OS sandbox is off: its hooks and servers run with your full access";

fn installed(registry: &Registry) -> PathBuf {
    registry.home.join("plugins").join(PLUGIN)
}

/// The staging folders of the installs shown and not yet applied or dropped.
/// The lock file of the global root, which an install leaves in the home,
/// unlocked.
fn lock_of_the_root(registry: &Registry) -> PathBuf {
    std::fs::read_dir(&registry.roots.installs_root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "lock")
        })
        .unwrap()
}

fn stages(registry: &Registry) -> Vec<PathBuf> {
    std::fs::read_dir(registry.roots.installs_root.join("staging"))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".install-")
        })
        .collect()
}

#[tokio::test]
async fn the_plan_of_a_new_plugin_says_each_of_its_parts() {
    let (registry, commit) = released();
    let prepared = prepare(&registry).await;
    let plan = prepared.plan();
    let address = registry.address();
    let short = &commit[..12];
    assert_eq!(
        text(&plan.lines()),
        format!(
            "alpha 0.1.0, a new global plugin\n\
             \x20 from: {address}#alpha · commit {short} (pinned by the registry)\n\
             \x20 hooks: none\n\
             \x20 servers: chrome · npx -y chrome@1 · env: A, B\n\
             \x20 outside the OS sandbox: chrome · the plugin says: Chrome runs its own . sandbox\n\
             \x20 skills: none\n\
             \x20 asks for a key: alpha/chrome: KEY (Key)\n\
             {SANDBOX_OFF}"
        )
    );
    assert_eq!(
        plan.question(),
        "Install alpha 0.1.0? Its server chrome runs outside the OS sandbox."
    );
    assert_eq!(plan.outside_servers(), ["chrome"]);
    assert!(!installed(&registry).exists(), "nothing is placed yet");

    // A client hands the prepared install to another task to apply it.
    let report = tokio::spawn(apply(prepared)).await.unwrap().unwrap();
    assert_eq!(report.installed, Installed::New);
    assert!(installed(&registry).join("plugin.json").is_file());
    assert_eq!(stages(&registry), Vec::<PathBuf>::new());
}

#[tokio::test]
async fn the_plan_of_an_update_says_what_changes() {
    let (registry, old) = released();
    apply(prepare(&registry).await).await.unwrap();
    registry.file(
        "alpha/skills/browse/SKILL.md",
        "---\nname: browse\ndescription: d\n---\nx\n",
    );
    let new = release(&registry, "0.2.0", &mcp(&["-y", "chrome@2"]), &hooks());

    let prepared = prepare(&registry).await;
    let address = registry.address();
    let (old, new) = (&old[..12], &new[..12]);
    assert_eq!(
        text(&prepared.plan().lines()),
        format!(
            "alpha 0.1.0 → 0.2.0, an update of the global plugin\n\
             \x20 from: {address}#alpha · commit {old} → {new} (pinned by the registry)\n\
             \x20 changed: new server: chrome · npx -y chrome@2 · env: A, B\n\
             \x20 changed: removed server: chrome · npx -y chrome@1 · env: A, B\n\
             \x20 changed: new skill: browse\n\
             \x20 files: 2 changed, 1 added, 0 removed: mcp.json, plugin.json, \
             skills/browse/SKILL.md\n\
             \x20 hooks: none\n\
             \x20 servers: chrome · npx -y chrome@2 · env: A, B\n\
             \x20 outside the OS sandbox: chrome · the plugin says: Chrome runs its own . sandbox\n\
             \x20 skills: browse\n\
             \x20 asks for a key: alpha/chrome: KEY (Key)\n\
             {SANDBOX_OFF}"
        )
    );
    assert_eq!(
        prepared.plan().question(),
        "Update alpha from 0.1.0 to 0.2.0? Its server chrome runs outside the OS sandbox."
    );
}

#[tokio::test]
async fn the_plan_of_a_forced_replacement_says_a_release_moved() {
    let (registry, old) = released();
    apply(prepare(&registry).await).await.unwrap();
    registry.file("alpha/note", "other");
    let new = release(&registry, "0.1.0", &mcp(&["-y", "chrome@1"]), &hooks());

    let prepared = prepare_with(&registry, Scope::Global, true, &HashMap::new())
        .await
        .unwrap();
    let address = registry.address();
    let (old, new) = (&old[..12], &new[..12]);
    assert_eq!(
        text(&prepared.plan().lines()),
        format!(
            "alpha 0.1.0 → 0.1.0, replacing the global plugin (--force)\n\
             \x20 from: {address}#alpha · commit {old} → {new} (pinned by the registry)\n\
             \x20 files: 0 changed, 1 added, 0 removed: note\n\
             \x20 hooks: none\n\
             \x20 servers: chrome · npx -y chrome@1 · env: A, B\n\
             \x20 outside the OS sandbox: chrome · the plugin says: Chrome runs its own . sandbox\n\
             \x20 skills: none\n\
             \x20 asks for a key: alpha/chrome: KEY (Key)\n\
             {SANDBOX_OFF}\n\
             \x20 warning: 0.1.0 is installed from commit {old}, and the registry now gives it {new}"
        )
    );
    assert_eq!(
        prepared.plan().question(),
        "Replace alpha 0.1.0 with 0.1.0? Its server chrome runs outside the OS sandbox."
    );
}

/// The project's trusted plugin asks again after an update, and nothing of a
/// project plugin runs until it is trusted.
#[tokio::test]
async fn the_plan_of_a_project_plugins_update_says_it_asks_again() {
    let (registry, _) = released();
    let first = prepare_with(&registry, Scope::Project, false, &HashMap::new())
        .await
        .unwrap();
    let last = first.plan().lines().pop().unwrap();
    assert_eq!(
        last.text,
        "  nothing of it runs until you trust it: /plugins trust alpha"
    );
    apply(first).await.unwrap();
    let dir = registry.work.join(".lulu/plugins/alpha");
    // Only the plugin is in the project's plugin folder: no lock file.
    assert_eq!(std::fs::read_dir(dir.parent().unwrap()).unwrap().count(), 1);
    let pins = HashMap::from([(
        trust_key(Scope::Project, &dir, PLUGIN).unwrap(),
        content_hash(&dir).unwrap(),
    )]);
    release(&registry, "0.2.0", &mcp(&["-y", "chrome@1"]), &hooks());

    let prepared = prepare_with(&registry, Scope::Project, false, &pins)
        .await
        .unwrap();
    let lines = text(&prepared.plan().lines());
    assert!(
        lines.contains("\n  warning: it is trusted now: the update makes it ask again\n"),
        "{lines}"
    );
    assert!(lines.ends_with("/plugins trust alpha"), "{lines}");
}

/// A plugin whose `hooks.json` is refused installs as before, and the plan
/// says which of its parts are off rather than only listing none.
#[tokio::test]
async fn a_plan_says_which_parts_of_a_plugin_are_off() {
    let registry = Registry::new();
    release(
        &registry,
        "0.1.0",
        &mcp(&["chrome"]),
        &json!({"protocol": 1, "secrets": [{"server": "chrome", "env": "A", "label": "Key"}]}),
    );
    let lines = text(&prepare(&registry).await.plan().lines());
    assert!(
        lines.contains("\n  warning: part of it is off: secrets is refused: "),
        "{lines}"
    );
    assert!(
        lines.contains("\n  warning: part of it is off: MCP is off: "),
        "{lines}"
    );
}

/// A hook runs when the install is applied, and not before.
#[cfg(unix)]
#[tokio::test]
async fn no_hook_runs_before_the_answer() {
    let registry = Registry::new();
    let marker = registry.tmp.path().join("ran");
    let command = format!("echo ran > '{}'", marker.display());
    release(
        &registry,
        "0.1.0",
        &mcp(&["chrome"]),
        &json!({"protocol": 1, "hooks": {"before_tool": {"command": ["sh", "-c", command]}}}),
    );
    let prepared = prepare(&registry).await;
    assert!(!marker.exists(), "preparing runs nothing");
    assert_eq!(
        prepared.plan().question(),
        "Install alpha 0.1.0? Its hooks run once now, to check them."
    );
    apply(prepared).await.unwrap();
    assert!(marker.exists(), "applying probes the hook");
}

#[tokio::test]
async fn dropping_a_prepared_install_removes_what_it_fetched() {
    let (registry, _) = released();
    let prepared = prepare(&registry).await;
    assert_eq!(stages(&registry).len(), 1);
    drop(prepared);
    assert_eq!(stages(&registry), Vec::<PathBuf>::new());
    assert!(!installed(&registry).exists());
}

#[tokio::test]
async fn an_answer_to_one_plan_installs_no_other() {
    let (registry, _) = released();
    let first = prepare(&registry).await;
    let second = prepare(&registry).await;
    let consent = first.plan().agreed_by_answer();
    let error = second.apply(consent, &[]).await.unwrap_err();
    assert_eq!(error.to_string(), "that answer was for another install");
    assert!(!installed(&registry).exists());
}

#[tokio::test]
async fn a_fetched_copy_that_changed_or_went_is_not_installed() {
    let (registry, _) = released();
    let prepared = prepare(&registry).await;
    let staged = stages(&registry)[0].join("stage/plugins/alpha");
    std::fs::write(staged.join("mcp.json"), mcp(&["other"]).to_string()).unwrap();
    let error = apply(prepared).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "the fetched copy changed after it was read, so nothing was installed"
    );
    assert!(!installed(&registry).exists());

    let prepared = prepare(&registry).await;
    std::fs::remove_dir_all(&stages(&registry)[0]).unwrap();
    let error = apply(prepared).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "the fetched copy is gone, so nothing was installed: fetch it again"
    );
    assert!(!installed(&registry).exists());
}

#[tokio::test]
async fn an_installed_plugin_that_changed_meanwhile_is_left_alone() {
    const CHANGED: &str = "plugin alpha changed since the install was shown, so nothing was \
                           installed: fetch it again";
    let (registry, _) = released();
    // Two installs of one name, both shown a plugin root without it.
    let first = prepare(&registry).await;
    let second = prepare(&registry).await;
    apply(first).await.unwrap();
    let error = apply(second).await.unwrap_err();
    assert_eq!(error.to_string(), CHANGED);

    release(&registry, "0.2.0", &mcp(&["chrome"]), &hooks());
    let update = prepare(&registry).await;
    std::fs::write(installed(&registry).join("mine"), "edited").unwrap();
    let error = apply(update).await.unwrap_err();
    assert_eq!(error.to_string(), CHANGED);
    assert!(installed(&registry).join("mine").is_file());

    let update = prepare(&registry).await;
    std::fs::remove_dir_all(installed(&registry)).unwrap();
    let error = apply(update).await.unwrap_err();
    assert_eq!(error.to_string(), CHANGED);
    assert!(!installed(&registry).exists());
}

#[tokio::test]
async fn an_install_waits_a_moment_for_another_and_then_says_one_runs() {
    let (registry, _) = released();
    // An install leaves the root's lock file in the home, unlocked.
    apply(prepare(&registry).await).await.unwrap();
    let lock = lock_of_the_root(&registry);
    std::fs::remove_dir_all(installed(&registry)).unwrap();
    let prepared = prepare(&registry).await;
    let held = std::fs::File::open(&lock).unwrap();
    held.try_lock().unwrap();
    let error = apply(prepared).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "another install is running in {}: try again when it ends",
            registry.home.join("plugins").display()
        )
    );
    assert!(!installed(&registry).exists());
}

/// Every `prepare` may hold the root's lock for a moment: an agreed install
/// waits for it instead of being refused.
#[tokio::test]
async fn an_agreed_install_waits_for_a_lock_that_is_let_go() {
    let (registry, _) = released();
    apply(prepare(&registry).await).await.unwrap();
    let lock = lock_of_the_root(&registry);
    std::fs::remove_dir_all(installed(&registry)).unwrap();
    let prepared = prepare(&registry).await;
    let held = std::fs::File::open(&lock).unwrap();
    held.try_lock().unwrap();
    // The install is polled first, finds the lock held and waits.
    let (report, ()) = tokio::join!(apply(prepared), async { drop(held) });
    report.unwrap();
    assert!(installed(&registry).is_dir());
}
