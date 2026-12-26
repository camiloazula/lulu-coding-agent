//! The Plugins sheet's rows (`capability_plugins::sheet::entries`): three
//! plugins in three states, every hook with its matcher, `async` mark, timeout
//! and last `check` result, the entries the loader refused, the parts by
//! count, and a switch that every reader of the config sees after it.
//!
//! Nothing here reads or writes the developer's own folders: the Lulu home is
//! a temporary folder and every config uses the `off` profile.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use capabilities_core::RecoverPoisonedLock;
use capability_plugins::check::{CheckRecord, CheckState, HookCheck};
use capability_plugins::ops::{self, Place, PluginFormNext};
use capability_plugins::sheet::{self, Entry, Pill, PillTone, ServerRow};
use capability_plugins::{PluginState, Scope};
use config::{Config, Profile, StorageDirs};
use serde_json::json;
use tempfile::TempDir;

#[path = "sheet/entries.rs"]
mod entries;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
const MCP_SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";

/// The Lulu home of this test process: a temporary folder, never the
/// developer's `~/.lulu`. The tests of this file share it and take turns.
fn lulu_home() -> &'static Path {
    static HOME: OnceLock<TempDir> = OnceLock::new();
    HOME.get_or_init(|| {
        let home = TempDir::new().unwrap();
        StorageDirs::set_lulu_home_override(home.path())
            .expect("nothing in this test process picked a Lulu home first");
        home
    })
    .path()
}

static TURN: Mutex<()> = Mutex::new(());

struct Fx {
    _turn: MutexGuard<'static, ()>,
    workspace: TempDir,
    dirs: Vec<PathBuf>,
    /// The Lulu home of the process, as a [`Place`] takes it.
    home: StorageDirs,
}

impl Fx {
    fn new() -> Self {
        let turn = TURN.lock().recover_poisoned();
        for folder in ["skills", "plugins", "plugin-checks"] {
            match std::fs::remove_dir_all(lulu_home().join(folder)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("cannot empty the test's Lulu home: {error}"),
            }
        }
        let workspace = TempDir::new().unwrap();
        Self {
            _turn: turn,
            dirs: vec![workspace.path().to_path_buf()],
            workspace,
            home: StorageDirs::at(lulu_home()),
        }
    }

    fn dir(&self, project: bool, name: &str) -> PathBuf {
        if project {
            // Joined by parts, as lulu spells the folder it lists: a check's
            // record is kept under that spelling.
            self.workspace
                .path()
                .join(".lulu")
                .join("plugins")
                .join(name)
        } else {
            lulu_home().join("plugins").join(name)
        }
    }

    fn config() -> Config {
        let mut cfg = Config::default();
        cfg.set_profile(Profile::Off);
        cfg
    }

    fn entries(&self, cfg: &Config) -> Vec<Entry> {
        sheet::entries(cfg, &self.dirs)
    }

    fn entry(&self, cfg: &Config, name: &str) -> Entry {
        sheet::find(&self.entries(cfg), name).unwrap().clone()
    }

    fn place<'a>(&'a self, cfg: &'a Config) -> Place<'a> {
        Place {
            config: cfg,
            home: self.home.clone(),
            profile: Profile::Off,
            workspace_dirs: &self.dirs,
            skill_names: Some(&capability_skills::skill_names),
        }
    }

    /// Carry out `command` as a client does: write what it changes.
    fn run(&self, command: ops::Command, cfg: &mut Config) -> String {
        let step = match ops::run(command, &self.place(cfg)) {
            PluginFormNext::AskTrust(ask) => ask.confirm(&self.place(cfg)),
            step => step,
        };
        match step {
            PluginFormNext::Save(saved) => {
                for change in &saved.changes {
                    change.apply(cfg);
                }
                saved.words
            }
            other => panic!("expected a saved change, got {other:?}"),
        }
    }
}

fn write(dir: &Path, relative: &str, value: &serde_json::Value) {
    let path = dir.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value.to_string()).unwrap();
}

fn manifest(dir: &Path, name: &str, description: &str) {
    write(
        dir,
        "plugin.json",
        &json!({ "$schema": SCHEMA, "name": name, "description": description }),
    );
}

fn skill(dir: &Path, name: &str) {
    let folder = dir.join("skills").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: from the plugin\n---\nbody\n"),
    )
    .unwrap();
}

/// A plugin with two skills, one server, a gate for `bash|write`, an `async`
/// `after_turn` and a slow `before_request` with a status message.
fn full(fixture: &Fx, project: bool, name: &str) -> PathBuf {
    let dir = fixture.dir(project, name);
    manifest(&dir, name, "Keeps paths out of answers");
    skill(&dir, "one");
    skill(&dir, "two");
    write(
        &dir,
        "mcp.json",
        &json!({
            "$schema": MCP_SCHEMA,
            "mcpServers": { "local": { "type": "stdio", "command": "./bin/server" } }
        }),
    );
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({
            "protocol": 1,
            "hooks": {
                "before_tool": { "command": ["./dev.lulu/gate"], "matcher": "bash|write", "timeout_ms": 250 },
                "before_request": { "command": ["./dev.lulu/edit"], "status_message": "Trimming the request" },
                "after_turn": { "command": ["./dev.lulu/log"], "async": true }
            }
        }),
    );
    dir
}

fn lines(entry: &Entry) -> Vec<String> {
    entry.hook_lines()
}

/// Three plugins in three states: a global one that is trusted and on, a
/// project one that asks, and a project one trusted and turned off.
#[test]
fn three_plugins_in_three_states_read_in_the_skills_sheets_words() {
    let fixture = Fx::new();
    full(&fixture, false, "alpha");
    full(&fixture, true, "beta");
    full(&fixture, true, "gamma");
    let mut cfg = Fx::config();
    fixture.run(
        ops::Command::Trust {
            name: "gamma".into(),
            trust: true,
        },
        &mut cfg,
    );
    fixture.run(
        ops::Command::Switch {
            name: "gamma".into(),
            on: false,
        },
        &mut cfg,
    );

    let alpha = fixture.entry(&cfg, "alpha");
    assert_eq!(alpha.state, PluginState::On);
    assert_eq!(alpha.scope, Scope::Global);
    assert_eq!(alpha.description, "Keeps paths out of answers");
    assert_eq!(alpha.detail, format!("Always trusted · {}", global_label()));
    assert_eq!(alpha.folder, format!("{}/alpha", global_label()));
    assert!(
        alpha.on && alpha.actions.can_switch && !alpha.actions.can_trust && alpha.actions.removable
    );
    assert_eq!(alpha.group(), "Global");

    let beta = fixture.entry(&cfg, "beta");
    assert_eq!(beta.state, PluginState::Untrusted);
    assert_eq!(beta.detail, "Asks before it loads · .lulu/plugins");
    assert_eq!(beta.folder, ".lulu/plugins/beta");
    assert!(beta.on, "the switch is on; trust is apart from it");
    assert!(beta.actions.can_trust && !beta.pinned);
    assert_eq!(beta.group(), "Project");
    assert!(!beta.skills.loaded && !beta.servers.loaded);

    let gamma = fixture.entry(&cfg, "gamma");
    assert_eq!(gamma.state, PluginState::Off);
    assert_eq!(gamma.detail, "Off · .lulu/plugins");
    assert!(!gamma.on && gamma.pinned);

    // The pill says what the switch cannot: nothing for a plugin that is
    // simply on or off, the question for one that asks (before its key, which
    // is of no use until it loads), and a missing key, quietly while the
    // plugin is off.
    let pill = |text, tone| Some(Pill { text, tone });
    assert_eq!(alpha.pill(false), None);
    assert_eq!(gamma.pill(false), None, "the switch says off");
    assert_eq!(
        beta.pill(false),
        pill("Asks before it loads", PillTone::Attention)
    );
    assert_eq!(alpha.pill(true), pill("Needs key", PillTone::Attention));
    assert_eq!(
        beta.pill(true),
        pill("Asks before it loads", PillTone::Attention)
    );
    assert_eq!(gamma.pill(true), pill("Needs key", PillTone::Quiet));

    // How a project plugin loads follows its pin, whatever its switch says.
    assert_eq!(beta.trust_words(), "Asks before it loads");
    assert_eq!(gamma.trust_words(), "Loads without asking");
    assert_eq!(
        gamma.parts_words(),
        "2 skills · 1 server · loads when switched on"
    );

    // Global before project, each by name.
    let all = fixture.entries(&cfg);
    let order: Vec<&str> = all.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(order, ["alpha", "beta", "gamma"]);
}

fn global_label() -> String {
    ops::folder_label(&lulu_home().join("plugins/x"), Scope::Global)
}

/// A hook's line says its point, matcher, timeout or `async` mark and the
/// result of its last check, which reads "not checked" until a record says.
#[test]
fn a_hook_line_says_matcher_async_timeout_and_the_last_check() {
    let fixture = Fx::new();
    full(&fixture, false, "alpha");
    let cfg = Fx::config();

    let alpha = fixture.entry(&cfg, "alpha");
    assert_eq!(
        lines(&alpha),
        [
            "before_request · 2 s · not checked",
            "before_tool · bash|write · 250 ms · not checked",
            "after_turn · async · not checked",
        ]
    );

    let mut hooks = BTreeMap::new();
    hooks.insert("before_tool".to_owned(), HookCheck::Passed { millis: 4 });
    hooks.insert(
        "before_request".to_owned(),
        HookCheck::Failed {
            step: "Protocol(IdMismatch)".to_owned(),
            message: "id was 2".to_owned(),
        },
    );
    CheckRecord {
        plugin: capability_plugins::switch_key(&fixture.dir(false, "alpha")),
        checked_at: 1,
        hooks,
        content_hash: capability_plugins::content_hash(&fixture.dir(false, "alpha")).unwrap(),
    }
    .write(&checks_root())
    .unwrap();
    let alpha = fixture.entry(&cfg, "alpha");
    assert_eq!(
        lines(&alpha),
        [
            "before_request · 2 s · failed: Protocol(IdMismatch) · id was 2",
            "before_tool · bash|write · 250 ms · passed in 4 ms",
            "after_turn · async · not checked",
        ]
    );
    // A plugin changed after its check reads as not checked, and as checked
    // again once it is back as it was.
    let note = fixture.dir(false, "alpha").join("NOTES.md");
    std::fs::write(&note, "edited after the check\n").unwrap();
    assert!(fixture
        .entry(&cfg, "alpha")
        .hooks
        .iter()
        .all(|hook| hook.check == CheckState::NotChecked));
    std::fs::remove_file(&note).unwrap();
    assert_eq!(
        lines(&fixture.entry(&cfg, "alpha"))[1],
        "before_tool · bash|write · 250 ms · passed in 4 ms"
    );
    assert_eq!(
        alpha.hooks[0].status_message.as_deref(),
        Some("Trimming the request")
    );
    assert_eq!(
        alpha.hooks[0].check,
        CheckState::Failed {
            step: "Protocol(IdMismatch)".to_owned(),
            message: "id was 2".to_owned(),
        }
    );

    // A record that is not one reads as not checked, never as passed.
    std::fs::write(
        CheckRecord::path(
            &checks_root(),
            &capability_plugins::switch_key(&fixture.dir(false, "alpha")),
        ),
        "not json",
    )
    .unwrap();
    assert!(fixture
        .entry(&cfg, "alpha")
        .hooks
        .iter()
        .all(|hook| hook.check == CheckState::NotChecked));
}

/// Skills and servers by count, said not loaded where the agent does not read
/// them: the rule is the one `session_skill_roots` and `session_mcp_servers`
/// give the agent.
#[test]
fn parts_are_counted_and_said_not_loaded_where_the_agent_does_not_read_them() {
    let fixture = Fx::new();
    full(&fixture, false, "alpha");
    full(&fixture, true, "beta");
    let cfg = Fx::config();

    let alpha = fixture.entry(&cfg, "alpha");
    assert_eq!(alpha.parts_words(), "2 skills · 1 server");
    let beta = fixture.entry(&cfg, "beta");
    // An untrusted plugin: the agent reads none of its parts, said once,
    // with what would load them.
    assert_eq!(
        beta.parts_words(),
        "2 skills · 1 server · loads once trusted"
    );

    // The plugins capability off: the agent loads no plugin at all.
    let mut off = cfg;
    off.capabilities
        .entry("plugins".to_owned())
        .or_default()
        .enabled = false;
    assert_eq!(
        fixture.entry(&off, "alpha").parts_words(),
        "2 skills · 1 server · not loaded"
    );
    // Trust would not load beta's parts then, so the row does not say it
    // would.
    assert_eq!(
        fixture.entry(&off, "beta").parts_words(),
        "2 skills · 1 server · not loaded"
    );
}

/// A switch written by one frontend is what another reads after it: both go
/// through the config, and the sheet follows `state_of`.
#[test]
fn a_switch_is_visible_to_the_other_reader_after_the_config_changes() {
    let fixture = Fx::new();
    full(&fixture, false, "alpha");
    let mut cfg = Fx::config();
    let before = fixture.entry(&cfg, "alpha");
    assert!(before.on);
    assert!(before.skills.loaded);

    let words = fixture.run(before.switch_command(false), &mut cfg);
    assert!(words.starts_with("Plugin alpha is off"), "{words}");
    // A second reader of the same (saved) config.
    let reread: Config = serde_json::from_value(serde_json::to_value(&cfg).unwrap()).unwrap();
    let after = fixture.entry(&reread, "alpha");
    assert_eq!(after.state, PluginState::Off);
    assert!(!after.on);
    assert!(!after.skills.loaded && !after.servers.loaded);

    fixture.run(after.switch_command(true), &mut cfg);
    assert_eq!(fixture.entry(&cfg, "alpha").state, PluginState::On);
}

/// A refused gate reads as denying every call in its phase, a refused other
/// hook as skipped; a plugin the loader rejected and a shadowed one say why
/// and offer no switch.
#[test]
fn refused_entries_rejected_and_shadowed_plugins_say_why() {
    let fixture = Fx::new();
    let dir = fixture.dir(false, "strict");
    manifest(&dir, "strict", "Has two bad entries");
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({
            "protocol": 1,
            "hooks": {
                "before_tool": { "command": ["./dev.lulu/gate"], "async": true },
                "before_request": { "command": ["./dev.lulu/edit"], "unknown": 1 },
                "after_turn": { "command": ["./dev.lulu/log"] }
            }
        }),
    );
    let broken = fixture.dir(false, "broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("plugin.json"), "{}").unwrap();
    manifest(&fixture.dir(false, "twin"), "twin", "global");
    manifest(&fixture.dir(true, "twin"), "twin", "project");
    let cfg = Fx::config();

    let strict = fixture.entry(&cfg, "strict");
    let refused: Vec<String> = strict
        .refused
        .iter()
        .map(sheet::RefusedRow::words)
        .collect();
    assert_eq!(refused.len(), 2, "{refused:?}");
    assert!(
        refused
            .iter()
            .any(|line| line.starts_with("before_tool refused: ")
                && line.ends_with("· denies every call in its phase")),
        "{refused:?}"
    );
    assert!(
        refused
            .iter()
            .any(|line| line.starts_with("before_request refused: ") && line.ends_with("· skipped")),
        "{refused:?}"
    );
    assert_eq!(lines(&strict).len(), 3, "one hook and two refused entries");

    let broken = fixture.entry(&cfg, "broken");
    assert_eq!(broken.state, PluginState::Unsupported);
    assert!(
        broken.detail.starts_with("Not supported: "),
        "{}",
        broken.detail
    );
    assert!(!broken.actions.can_switch && !broken.on && broken.hooks.is_empty());

    let all = fixture.entries(&cfg);
    let twins: Vec<&Entry> = all.iter().filter(|entry| entry.name == "twin").collect();
    assert_eq!(twins.len(), 2);
    let shadowed = twins
        .iter()
        .find(|entry| entry.state == PluginState::Shadowed)
        .unwrap();
    assert_eq!(shadowed.scope, Scope::Project);
    assert!(shadowed.detail.starts_with("Shadowed by a global plugin"));
    assert!(!shadowed.actions.can_switch);
    // `find` names the one that runs.
    assert_eq!(fixture.entry(&cfg, "twin").scope, Scope::Global);
}

/// The remove form asks first, and the sheet offers it only for a folder lulu
/// may remove.
#[test]
fn remove_is_offered_and_asks_first() {
    let fixture = Fx::new();
    full(&fixture, true, "beta");
    let cfg = Fx::config();
    let beta = fixture.entry(&cfg, "beta");
    let command = beta.remove_command().expect("a plugin folder is removable");
    match ops::run(command, &fixture.place(&cfg)) {
        PluginFormNext::Ask(removal) => {
            assert_eq!(removal.question, ops::remove_question("beta"));
            assert!(beta.dir.exists(), "asking removes nothing");
        }
        other => panic!("expected a question, got {other:?}"),
    }
}

/// lulu's own folder of check records, out of every plugin's reach.
fn checks_root() -> PathBuf {
    StorageDirs::lulu_home().plugin_checks_dir()
}

/// A record that says every hook of `plugin` passed, taken over the folder
/// `dir` as it is now.
fn passing(plugin: String, dir: &Path) -> CheckRecord {
    let mut hooks = BTreeMap::new();
    hooks.insert("before_tool".to_owned(), HookCheck::Passed { millis: 9 });
    CheckRecord {
        plugin,
        checked_at: 7,
        hooks,
        content_hash: capability_plugins::content_hash(dir).unwrap(),
    }
}

/// The check record is written once and read back; a file too large for a
/// record, a link, a stranger's JSON and another plugin's record read as no
/// record.
#[test]
fn the_check_record_round_trips_and_odd_files_read_as_not_checked() {
    let fixture = Fx::new();
    full(&fixture, false, "alpha");
    let key = capability_plugins::switch_key(&fixture.dir(false, "alpha"));
    let record = passing(key.clone(), &fixture.dir(false, "alpha"));
    record.write(&checks_root()).unwrap();
    assert_eq!(
        CheckRecord::read(&checks_root(), &key),
        Some(record.clone())
    );
    assert_eq!(CheckRecord::read(&checks_root(), "nobody"), None);
    assert_eq!(
        record.state_of("after_turn"),
        CheckState::NotChecked,
        "a hook with no entry was not checked"
    );

    let file = CheckRecord::path(&checks_root(), &key);
    std::fs::write(
        &file,
        " ".repeat(70_000) + &serde_json::to_string(&record).unwrap(),
    )
    .unwrap();
    assert_eq!(CheckRecord::read(&checks_root(), &key), None, "too large");
    std::fs::write(&file, r#"{"checked_at":"yesterday"}"#).unwrap();
    assert_eq!(
        CheckRecord::read(&checks_root(), &key),
        None,
        "not a record"
    );
    // A record with no hash of the folder it was taken over is no record.
    let mut unhashed = serde_json::to_value(&record).unwrap();
    unhashed.as_object_mut().unwrap().remove("content_hash");
    std::fs::write(&file, unhashed.to_string()).unwrap();
    assert_eq!(
        CheckRecord::read(&checks_root(), &key),
        None,
        "a record without a hash"
    );
    // An empty hash holds for no folder.
    let empty = CheckRecord {
        content_hash: String::new(),
        ..record.clone()
    };
    assert!(!empty.holds_for(&fixture.dir(false, "alpha"), None));
    assert!(!empty.holds_for(&fixture.dir(false, "alpha"), Some("")));
    assert!(record.holds_for(&fixture.dir(false, "alpha"), None));
    // Another plugin's record put under this one's name says nothing of it.
    std::fs::write(
        &file,
        serde_json::to_string(&passing(
            "/elsewhere/alpha".to_owned(),
            &fixture.dir(false, "alpha"),
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        CheckRecord::read(&checks_root(), &key),
        None,
        "another plugin's"
    );
    // Links are made on Unix only, as in the other symbolic-link tests.
    #[cfg(unix)]
    {
        std::fs::remove_file(&file).unwrap();
        let elsewhere = lulu_home().join("forged.json");
        std::fs::write(&elsewhere, serde_json::to_string(&record).unwrap()).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        assert_eq!(
            CheckRecord::read(&checks_root(), &key),
            None,
            "a link is not followed"
        );
        // A write replaces the link; it never writes through it.
        record.write(&checks_root()).unwrap();
        assert!(!std::fs::symlink_metadata(&file)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(CheckRecord::read(&checks_root(), &key), Some(record));
        std::fs::remove_file(&elsewhere).unwrap();
    }
}

/// A plugin cannot say it passed: a record its hooks write where they may
/// write (its own `${PLUGIN_DATA}`, its folder) is not read, only lulu's own.
#[test]
fn a_record_a_plugin_writes_itself_is_not_read() {
    let fixture = Fx::new();
    let dir = fixture.dir(false, "alpha");
    full(&fixture, false, "alpha");
    let key = capability_plugins::switch_key(&dir);
    let file_name = CheckRecord::file_name(&key);
    let data = StorageDirs::lulu_home().plugins_data_dir("alpha");
    let cfg = Fx::config();
    let gate = |entry: &Entry| {
        entry
            .hooks
            .iter()
            .find(|hook| hook.point == "before_tool")
            .unwrap()
            .check
            .clone()
    };
    // In PLUGIN_DATA, a forged record with the folder's own hash: only where
    // it lies keeps it from being read.
    let forged = serde_json::to_string(&passing(key.clone(), &dir)).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join(&file_name), &forged).unwrap();
    std::fs::write(data.join(".lulu-check.json"), &forged).unwrap();
    assert_eq!(gate(&fixture.entry(&cfg, "alpha")), CheckState::NotChecked);
    // In the plugin's own folder.
    std::fs::write(dir.join(&file_name), &forged).unwrap();
    std::fs::write(dir.join(".lulu-check.json"), &forged).unwrap();
    assert_eq!(gate(&fixture.entry(&cfg, "alpha")), CheckState::NotChecked);

    passing(key, &dir).write(&checks_root()).unwrap();
    assert_eq!(
        gate(&fixture.entry(&cfg, "alpha")),
        CheckState::Passed { millis: 9 },
        "lulu's own record is read"
    );
}

/// A removed plugin's record goes with its folder: a plugin put in the same
/// folder later was never checked.
#[test]
fn removing_a_plugin_forgets_its_check() {
    let fixture = Fx::new();
    let dir = fixture.dir(true, "beta");
    full(&fixture, true, "beta");
    let key = capability_plugins::switch_key(&dir);
    passing(key.clone(), &dir).write(&checks_root()).unwrap();
    let mut cfg = Fx::config();
    let beta = fixture.entry(&cfg, "beta");
    let PluginFormNext::Ask(removal) =
        ops::run(beta.remove_command().unwrap(), &fixture.place(&cfg))
    else {
        panic!("a removal asks first");
    };
    match removal.confirm(&fixture.place(&cfg)) {
        PluginFormNext::Save(saved) => {
            for change in &saved.changes {
                change.apply(&mut cfg);
            }
        }
        other => panic!("expected a saved removal, got {other:?}"),
    }
    assert!(!dir.exists());
    assert_eq!(CheckRecord::read(&checks_root(), &key), None);
}

/// The text a frontend with no sheet gets: a block per plugin in the same
/// words, the filter, and the empty answers.
#[test]
fn the_listing_says_the_rows_as_text() {
    let fixture = Fx::new();
    full(&fixture, true, "beta");
    full(&fixture, false, "alpha");
    let cfg = Fx::config();
    let all = fixture.entries(&cfg);

    let text = sheet::listing(&all, "");
    assert!(text.contains("### alpha\n"), "{text}");
    assert!(text.contains("### beta\n"), "{text}");
    assert!(
        text.contains("Asks before it loads · .lulu/plugins/beta"),
        "{text}"
    );
    assert!(
        text.contains("- before_tool · bash|write · 250 ms · not checked"),
        "{text}"
    );
    assert!(
        text.contains("2 skills · 1 server · loads once trusted"),
        "{text}"
    );
    assert!(text.trim_end().ends_with(sheet::NOTE), "{text}");

    let only = sheet::listing(&all, " BETA ");
    assert!(
        only.contains("### beta") && !only.contains("### alpha"),
        "{only}"
    );
    assert_eq!(
        sheet::listing(&all, "zzz"),
        "No plugin has \"zzz\" in its name."
    );
    assert_eq!(sheet::listing(&[], ""), "No plugins found.");
}

/// A bundled server's command line is one read-only line under the plugin, in
/// the words `mcp.json` wrote it: the plugin's folders as placeholders, no
/// environment values, and a note when lulu guards it.
#[test]
fn a_bundled_servers_command_line_is_one_read_only_line() {
    let fixture = Fx::new();
    let dir = fixture.dir(false, "browse");
    manifest(&dir, "browse", "Opens pages");
    write(
        &dir,
        "mcp.json",
        &json!({
            "$schema": MCP_SCHEMA,
            "mcpServers": {
                "chrome": {
                    "type": "stdio",
                    "command": "npx",
                    "args": ["-y", "chrome-devtools-mcp@1.12.0", "--user-data-dir=${PLUGIN_DATA}/profile"],
                    "env": { "TOKEN": "never shown" }
                },
                "remote": { "type": "streamable-http", "url": "https://example.com/mcp" }
            }
        }),
    );
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({
            "protocol": 1,
            "hooks": {},
            "egress_proxy": { "server": "chrome", "arg": "--proxy-server={proxy}" }
        }),
    );
    let cfg = Fx::config();
    let entry = fixture.entry(&cfg, "browse");
    let lines: Vec<String> = entry.server_rows.iter().map(ServerRow::words).collect();
    assert_eq!(
        lines,
        vec![
            "chrome · npx -y chrome-devtools-mcp@1.12.0 --user-data-dir=${PLUGIN_DATA}/profile \
                 · through lulu's egress proxy"
                .to_owned(),
            "remote · https://example.com/mcp".to_owned(),
        ],
        "{:?}",
        entry.server_rows
    );
    // The row keeps the parts a page sets apart: the name, the command line
    // alone, and the guard.
    let chrome = &entry.server_rows[0];
    assert_eq!(chrome.name, "chrome");
    assert_eq!(
        chrome.starts,
        "npx -y chrome-devtools-mcp@1.12.0 --user-data-dir=${PLUGIN_DATA}/profile"
    );
    assert!(chrome.guarded && chrome.outside.is_none(), "{chrome:?}");
    assert!(
        !entry.server_rows[1].guarded,
        "a remote server starts nothing"
    );
    let text = sheet::listing(&fixture.entries(&cfg), "browse");
    assert!(
        text.contains("- runs chrome · npx -y chrome-devtools-mcp@1.12.0"),
        "{text}"
    );
    assert!(!text.contains("never shown"), "{text}");

    // A plugin with no server has no such line.
    let bare = fixture.dir(false, "bare");
    manifest(&bare, "bare", "Nothing");
    assert!(fixture.entry(&cfg, "bare").server_rows.is_empty());
}
