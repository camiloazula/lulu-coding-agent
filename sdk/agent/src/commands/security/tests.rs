use std::sync::Arc;

use capabilities_core::{Capability, CapabilityGroup, CapabilityKind, CapabilitySetting};
use capability_permission::{facts, Mode};
use config::{HeldKeys, KeyStore, KeysInForce};

use super::*;

/// The io capability as the page reads it: its name and the settings the real
/// one declares on this platform.
struct FakeIo;

impl Capability for FakeIo {
    fn name(&self) -> &'static str {
        keys::CAPABILITY
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("io")
    }

    fn group(&self) -> CapabilityGroup {
        CapabilityGroup::Core
    }

    fn settings(&self) -> &'static [CapabilitySetting] {
        keys::SETTINGS
    }
}

fn registry() -> Registry {
    let registry = Registry::new();
    registry.register(|_| Arc::new(FakeIo));
    registry
}

fn page_for(cfg: &Config, registry: Option<&Registry>, mode: Mode, dirs: &[PathBuf]) -> Page {
    let permission = facts(mode);
    page(&Place {
        cfg,
        registry,
        permission: &permission,
        workspace_dirs: dirs,
    })
}

fn titles(page: &Page) -> Vec<&'static str> {
    page.groups.iter().map(|group| group.title).collect()
}

#[test]
fn the_page_has_five_groups_in_order() {
    let page = page_for(&Config::default(), Some(&registry()), Mode::Auto, &[]);
    assert_eq!(
        titles(&page),
        [
            SANDBOX_GROUP,
            MODE_GROUP,
            GUARDS_GROUP,
            PROTECTED_GROUP,
            KEYS_GROUP
        ]
    );
}

#[test]
fn the_mode_group_has_a_choice_for_each_mode_and_marks_the_one_in_force() {
    for mode in Mode::ALL {
        let page = page_for(&Config::default(), None, mode, &[]);
        let group = page.group(MODE_GROUP).unwrap();
        let ids: Vec<&str> = group.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["mode:manual", "mode:auto", "mode:bypass"]);
        let chosen: Vec<&str> = group
            .rows
            .iter()
            .filter(|row| row.kind == SecurityRowKind::Choice { chosen: true })
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(chosen, [format!("{MODE_ROW}{}", mode.as_str())]);
        assert_eq!(group.rows[0].label, "Manual");
        assert_eq!(group.rows[0].description, Mode::Manual.blurb());
    }
}

#[test]
fn the_guards_say_what_the_mode_does_and_seven_rules_deny_in_bypass() {
    for mode in Mode::ALL {
        let page = page_for(&Config::default(), None, mode, &[]);
        let group = page.group(GUARDS_GROUP).unwrap();
        assert_eq!(group.note.as_deref(), Some(GUARDS_NOTE));
        for name in ["shell", "file", "secrets", "url"] {
            let row = page.row(&format!("guard:{name}")).unwrap();
            let SecurityRowKind::Fact(value) = &row.kind else {
                panic!("{row:?}");
            };
            let expected = if mode == Mode::Bypass {
                if name == "shell" {
                    "runs without asking, but denies"
                } else {
                    "runs without asking"
                }
            } else {
                "asks before it runs"
            };
            assert!(value.starts_with(expected), "{mode:?} {name}: {value}");
        }
        let denied = page.row("guard:denied").unwrap();
        let SecurityRowKind::Fact(names) = &denied.kind else {
            panic!("{denied:?}");
        };
        assert_eq!(names.split(", ").count(), 7, "{names}");
        assert_eq!(denied.label, "Denied even in Bypass");
    }
}

#[test]
fn the_protected_places_are_listed_once_each() {
    let work = tempfile::tempdir().unwrap();
    let dirs = vec![work.path().to_path_buf()];
    let page = page_for(&Config::default(), None, Mode::Auto, &dirs);
    let group = page.group(PROTECTED_GROUP).unwrap();
    // The Lulu home and the workspace's `.lulu`, each once whatever the
    // spellings (a temporary folder is a link on macOS).
    assert_eq!(group.rows.len(), 2, "{:#?}", group.rows);
    let labels: std::collections::HashSet<&str> =
        group.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels.len(), 2);
    assert!(group.rows.iter().any(|row| row.label.contains(".lulu")));
    for row in &group.rows {
        assert_eq!(
            row.kind,
            SecurityRowKind::Fact("lulu's settings".to_string())
        );
    }
}

/// A workspace reached through a symlinked parent has its `.lulu` under two
/// spellings, neither of which exists yet: the page names it once, as the
/// guard's own resolver does (`/var` and `/private/var` on macOS).
#[cfg(unix)]
#[test]
fn a_protected_place_that_does_not_exist_is_listed_once_under_a_symlinked_parent() {
    let base = tempfile::tempdir().unwrap();
    let real = base.path().join("real");
    std::fs::create_dir_all(real.join("ws")).unwrap();
    let link = base.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let dirs = vec![link.join("ws")];
    let page = page_for(&Config::default(), None, Mode::Auto, &dirs);
    let group = page.group(PROTECTED_GROUP).unwrap();
    let here: Vec<&str> = group
        .rows
        .iter()
        .map(|row| row.label.as_str())
        .filter(|label| label.contains("ws"))
        .collect();
    assert_eq!(here.len(), 1, "{:#?}", group.rows);
    assert!(here[0].contains("link"), "shown as given: {here:?}");
}

/// The protected places' sentence is the policy's, for the mode in force: a
/// delete is refused in Bypass, and a write runs there.
#[test]
fn the_protected_note_says_what_the_policy_does_in_each_mode() {
    for mode in [Mode::Manual, Mode::Auto] {
        let page = page_for(&Config::default(), None, mode, &[]);
        let note = page.group(PROTECTED_GROUP).unwrap().note.clone().unwrap();
        assert_eq!(
            note,
            format!(
                "Lulu's own folders. In {}: a write or delete asks before it runs; reading is quiet.",
                mode.title()
            )
        );
    }
    let page = page_for(&Config::default(), None, Mode::Bypass, &[]);
    let note = page.group(PROTECTED_GROUP).unwrap().note.clone().unwrap();
    assert_eq!(
        note,
        "Lulu's own folders. In Bypass: a delete is refused, a write runs without asking; \
         reading is quiet."
    );
}

/// The words follow the facts they are given, not a table of their own.
#[test]
fn the_protected_note_is_built_from_the_facts() {
    let mut permission = facts(Mode::Auto);
    permission.protected = vec![
        ProtectedFact {
            act: ProtectedAct::Delete,
            outcome: Outcome::Refused,
        },
        ProtectedFact {
            act: ProtectedAct::WriteByCommand,
            outcome: Outcome::Asks,
        },
        ProtectedFact {
            act: ProtectedAct::WriteByTool,
            outcome: Outcome::Runs,
        },
    ];
    assert_eq!(
        protected_note(&permission),
        "Lulu's own folders. In Auto: a delete is refused, a write by a command asks before \
         it runs, a write or edit by a tool runs without asking; reading is quiet."
    );
    permission.protected.clear();
    assert_eq!(
        protected_note(&permission),
        "Lulu's own folders; reading is quiet."
    );
}

#[test]
fn the_denied_row_does_not_say_the_rules_refuse_whatever_the_mode() {
    let page = page_for(&Config::default(), None, Mode::Auto, &[]);
    let row = page.row("guard:denied").unwrap();
    assert_eq!(
        row.description,
        "7 shell rules are refused in Bypass too; Manual and Auto ask."
    );
}

#[test]
fn the_key_rows_are_the_words_status_uses() {
    let mut cfg = Config {
        held_keys: HeldKeys {
            keyring_service: Some("lulu-test".to_string()),
            ..HeldKeys::default()
        },
        ..Config::default()
    };
    cfg.set_keyring_unavailable(true);
    let page = page_for(&cfg, None, Mode::Auto, &[]);
    let keyring = page.row("fact:keyring").unwrap();
    assert_eq!(
        keyring.kind,
        SecurityRowKind::Fact(keyring_label(&cfg).to_string())
    );
    assert_eq!(keyring.label, "Keyring");
    let service = page.row("fact:keyring-service").unwrap();
    assert_eq!(service.kind, SecurityRowKind::Fact("lulu-test".to_string()));
    assert_eq!(service.label, "Keyring service");
}

/// The Keys group offers each place keys can be kept, marks the saved one, and
/// says nothing of "in force" while this run is what is saved.
#[test]
fn the_keys_group_offers_each_store_and_marks_the_saved_one() {
    let mut cfg = Config::default();
    let ids = |page: &Page| -> Vec<(String, SecurityRowKind)> {
        page.group(KEYS_GROUP)
            .unwrap()
            .rows
            .iter()
            .filter(|row| row.id.starts_with(KEYS_ROW))
            .map(|row| (row.id.clone(), row.kind.clone()))
            .collect()
    };
    let page = page_for(&cfg, None, Mode::Auto, &[]);
    assert_eq!(
        ids(&page),
        [
            (
                "keys:keyring".to_string(),
                SecurityRowKind::Choice { chosen: true }
            ),
            (
                "keys:env".to_string(),
                SecurityRowKind::Choice { chosen: false }
            ),
        ]
    );
    assert!(page.row("fact:keys-in-force").is_none());

    apply_key_store(&mut cfg, KeyStore::Env);
    let page = page_for(&cfg, None, Mode::Auto, &[]);
    assert_eq!(
        ids(&page),
        [
            (
                "keys:keyring".to_string(),
                SecurityRowKind::Choice { chosen: false }
            ),
            (
                "keys:env".to_string(),
                SecurityRowKind::Choice { chosen: true }
            ),
        ]
    );
    // Nothing has stamped what this process does: no claim about it.
    assert!(page.row("fact:keys-in-force").is_none());
}

/// A saved change that has not started, and `LULU_KEYRING`, both show what is in
/// force; a run that is what is saved shows nothing extra.
#[test]
fn the_page_shows_what_is_in_force_when_it_differs_from_the_saved_value() {
    let in_force = |saved: KeyStore, now: KeysInForce| {
        let mut cfg = Config::default();
        cfg.set_key_store(saved);
        cfg.set_keys_in_force(now);
        let page = page_for(&cfg, None, Mode::Auto, &[]);
        page.row("fact:keys-in-force").map(|row| row.kind.clone())
    };
    let words = |now| Some(SecurityRowKind::Fact(in_force_words(now).to_string()));
    let env_now = KeysInForce::Env { by_variable: false };
    // The setting is what runs.
    assert_eq!(in_force(KeyStore::Keyring, KeysInForce::Keyring), None);
    assert_eq!(in_force(KeyStore::Env, env_now), None);
    // Saved, not yet started.
    assert_eq!(
        in_force(KeyStore::Env, KeysInForce::Keyring),
        words(KeysInForce::Keyring)
    );
    assert_eq!(in_force(KeyStore::Keyring, env_now), words(env_now));
    // The variable wins.
    for now in [KeysInForce::Memory, KeysInForce::Env { by_variable: true }] {
        for saved in KeyStore::ALL {
            assert_eq!(in_force(saved, now), words(now), "{saved:?} {now:?}");
        }
    }
}

#[test]
fn the_keyring_row_does_not_say_there_is_none_when_it_is_off_by_choice() {
    let mut cfg = Config::default();
    cfg.set_key_store(KeyStore::Env);
    cfg.set_keys_in_force(KeysInForce::Env { by_variable: false });
    cfg.set_keyring_unavailable(true);
    let words = keyring_label(&cfg);
    assert!(words.starts_with("off (key_store: env"), "{words}");
    assert!(!words.contains("unavailable"), "{words}");
    let page = page_for(&cfg, None, Mode::Auto, &[]);
    let markdown = page.to_markdown();
    assert!(markdown.contains("| Environment (saved) |"), "{markdown}");
    assert!(markdown.contains("| OS keyring |"), "{markdown}");
}

#[test]
fn keys_keyring_and_env_are_the_forms_that_save_the_store() {
    for (arg, store) in [
        ("keys keyring", KeyStore::Keyring),
        ("keys env", KeyStore::Env),
        ("  KEYS   Env ", KeyStore::Env),
    ] {
        match parse(arg) {
            SecurityAsk::SetKeyStore { store: got, said } => {
                assert_eq!(got, store, "{arg}");
                assert!(said.contains("next start"), "{said}");
            }
            other => panic!("{arg}: {other:?}"),
        }
    }
    for bad in ["keys", "keys memory", "keys env now", "env", "keyring"] {
        assert_eq!(parse(bad), SecurityAsk::Error(USAGE.to_string()), "{bad}");
    }
    let mut cfg = Config::default();
    apply_key_store(&mut cfg, KeyStore::Env);
    assert_eq!(cfg.key_store(), KeyStore::Env);
    apply_key_store(&mut cfg, KeyStore::Keyring);
    assert_eq!(cfg.key_store, None, "the default leaves the file");
}

#[test]
fn a_fact_carries_no_terminal_control() {
    let work = tempfile::tempdir().unwrap();
    let dirs = vec![work.path().join("a\u{1b}b")];
    let page = page_for(&Config::default(), None, Mode::Auto, &dirs);
    for row in &page.group(PROTECTED_GROUP).unwrap().rows {
        assert!(!row.label.contains('\u{1b}'), "{}", row.label);
    }
}

#[test]
fn the_bare_command_opens_the_page() {
    assert_eq!(parse(""), SecurityAsk::Open);
    assert_eq!(parse("  "), SecurityAsk::Open);
    assert_eq!(parse("on"), SecurityAsk::Error(USAGE.to_string()));
}

#[test]
fn the_markdown_has_a_heading_for_each_group() {
    let page = page_for(&Config::default(), Some(&registry()), Mode::Manual, &[]);
    let markdown = page.to_markdown();
    assert!(markdown.starts_with("# Security\n"), "{markdown}");
    let headings: Vec<&str> = markdown
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .collect();
    assert_eq!(headings, titles(&page));
    assert!(markdown.contains("| Manual (in force) |"), "{markdown}");
    assert!(markdown.contains("| shell | asks before it runs |"));
}

#[test]
fn no_agent_says_so_and_has_no_sandbox_rows() {
    let page = page_for(&Config::default(), None, Mode::Auto, &[]);
    let group = page.group(SANDBOX_GROUP).unwrap();
    assert!(group.rows.is_empty());
    let expected = if PLATFORM_HAS_SANDBOX {
        NO_AGENT
    } else {
        UNAVAILABLE
    };
    assert_eq!(group.note.as_deref(), Some(expected));
}

/// Why commands cannot run, as the io capability gives it.
#[cfg(all(unix, not(lulu_no_sandbox)))]
fn launcher_refusal() -> Refusal {
    Refusal {
        brief: "lulu runs from a folder its commands may write; the user must run an installed \
                lulu"
            .to_string(),
        why: "this program runs from /work/lulu/target/debug/lulu-app, which its commands may \
              write, so a command could replace the program that sandboxes the next one"
            .to_string(),
        fix: Some(
            "Run an installed lulu (`cargo install --path clients/cli`), or one built outside \
             the workspace."
                .to_string(),
        ),
    }
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
fn group_for(refusal: Option<&Refusal>) -> SecurityGroup {
    let permission = facts(Mode::Auto);
    let registry = registry();
    let cfg = Config::default();
    let place = Place {
        cfg: &cfg,
        registry: Some(&registry),
        permission: &permission,
        workspace_dirs: &[],
    };
    let nodes = capability_rows::build_rows(&cfg, &registry);
    sandbox_group_with(&place, Some(&nodes), refusal)
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
mod with_a_sandbox {
    use super::*;
    use crate::settings::capability_rows::{setting_id, setting_of};
    use capabilities_core::sandbox::{NETWORK, PROCESSES, SANDBOX, SECRETS, WRITABLE};

    #[test]
    fn the_sandbox_rows_are_the_five_settings_and_save_as_capability_settings() {
        let page = page_for(&Config::default(), Some(&registry()), Mode::Auto, &[]);
        let group = page.group(SANDBOX_GROUP).unwrap();
        let ids: Vec<String> = group.rows.iter().map(|row| row.id.clone()).collect();
        let expected: Vec<String> = [SANDBOX, NETWORK, SECRETS, PROCESSES, WRITABLE]
            .iter()
            .map(|key| setting_id(keys::CAPABILITY, key))
            .collect();
        assert_eq!(ids, expected);
        assert_eq!(ids[0], "set:io-local/sandbox");
        for row in &group.rows {
            let (capability, key) = setting_of(&row.id).unwrap();
            assert_eq!(capability, keys::CAPABILITY);
            assert!(SANDBOX_KEYS.contains(&key));
            assert_eq!(row.description, keys::description(key));
            assert!(!row.description.is_empty());
        }
        assert_eq!(group.rows[0].label, "Sandbox");
        assert_eq!(
            group.rows[0].kind,
            SecurityRowKind::Setting(SettingFieldKind::Boolean { on: true })
        );
        // The foreground budget is io's own row on Capabilities.
        assert!(!ids.iter().any(|id| id.ends_with(keys::FOREGROUND_SECS)));
        let note = group.note.as_deref().unwrap();
        assert!(note.starts_with("In force: "), "{note}");
    }

    /// A sandbox that is on and cannot be applied says so first, with the
    /// reason and the fix; the Markdown an editor reads carries them too.
    #[test]
    fn a_refusal_is_the_note_and_the_first_row_with_its_fix() {
        let refusal = launcher_refusal();
        let group = group_for(Some(&refusal));
        let note = group.note.as_deref().unwrap();
        assert!(
            note.starts_with("In force: on (") && note.contains("), but commands cannot run: "),
            "{note}"
        );
        assert!(note.ends_with(&refusal.brief), "{note}");
        let first = &group.rows[0];
        assert_eq!(first.id, BLOCKED_ROW);
        assert_eq!(first.label, "Commands cannot run");
        assert_eq!(first.kind, SecurityRowKind::Fact(refusal.why.clone()));
        assert_eq!(Some(first.description.as_str()), refusal.fix.as_deref());
        // The five settings follow, unchanged.
        assert_eq!(group.rows.len(), group_for(None).rows.len() + 1);
        let page = Page {
            groups: vec![group],
        };
        let markdown = page.to_markdown();
        assert!(
            markdown.contains(&format!(
                "| Commands cannot run | {}. {} |",
                refusal.why,
                refusal.fix.as_deref().unwrap()
            )),
            "{markdown}"
        );
    }

    #[test]
    fn without_a_refusal_the_group_is_what_it_was() {
        let group = group_for(None);
        assert!(group.rows.iter().all(|row| row.id != BLOCKED_ROW));
        let note = group.note.as_deref().unwrap();
        assert!(note.starts_with("In force: ") && !note.contains("cannot run"));
    }

    #[test]
    fn a_switch_off_shows_in_the_row_and_the_words() {
        let mut cfg = Config::default();
        crate::commands::sandbox::apply(&mut cfg, NETWORK, false);
        let page = page_for(&cfg, Some(&registry()), Mode::Auto, &[]);
        let group = page.group(SANDBOX_GROUP).unwrap();
        let network = page.row("set:io-local/sandbox_network").unwrap();
        assert_eq!(
            network.kind,
            SecurityRowKind::Setting(SettingFieldKind::Boolean { on: false })
        );
        assert!(group.note.as_deref().unwrap().contains("network off"));
    }

    fn off() -> Config {
        let mut cfg = Config::default();
        crate::commands::sandbox::apply(&mut cfg, SANDBOX, false);
        cfg
    }

    /// With the switch on every row applies, and the page has no footnote.
    #[test]
    fn with_the_sandbox_on_no_row_is_dormant() {
        let page = page_for(&Config::default(), Some(&registry()), Mode::Auto, &[]);
        let group = page.group(SANDBOX_GROUP).unwrap();
        assert!(group.rows.iter().all(|row| !row.dormant));
        assert_eq!(group.footnote, None);
        assert!(!page.to_markdown().contains(DORMANT_SUFFIX));
    }

    /// With the switch off the settings that need a sandbox are saved and
    /// change nothing: they are marked, the switch itself and Hide credentials
    /// (which still keeps secret variables back) are not, and the group says
    /// so once.
    #[test]
    fn with_the_sandbox_off_the_settings_that_need_it_are_dormant() {
        let page = page_for(&off(), Some(&registry()), Mode::Auto, &[]);
        let group = page.group(SANDBOX_GROUP).unwrap();
        let dormant: Vec<&str> = group
            .rows
            .iter()
            .filter(|row| row.dormant)
            .map(|row| setting_of(&row.id).unwrap().1)
            .collect();
        assert_eq!(dormant, [NETWORK, PROCESSES, WRITABLE]);
        let switch = page.row("set:io-local/sandbox").unwrap();
        assert!(!switch.dormant);
        assert!(!page.row("set:io-local/sandbox_secrets").unwrap().dormant);
        assert_eq!(group.footnote, Some(DORMANT_NOTE));
        assert_eq!(DORMANT_NOTE, "Applies when Sandbox is on.");
        // The other groups have none.
        assert!(page
            .groups
            .iter()
            .filter(|group| group.title != SANDBOX_GROUP)
            .all(|group| group.footnote.is_none() && group.rows.iter().all(|row| !row.dormant)));
    }

    /// The saved value stays in the row, and turning the switch on gives the
    /// rows back as saved.
    #[test]
    fn a_dormant_row_keeps_its_saved_value_and_wakes_with_the_switch() {
        let mut cfg = off();
        crate::commands::sandbox::apply(&mut cfg, NETWORK, false);
        let page = page_for(&cfg, Some(&registry()), Mode::Auto, &[]);
        let network = page.row("set:io-local/sandbox_network").unwrap();
        assert!(network.dormant);
        assert_eq!(
            network.kind,
            SecurityRowKind::Setting(SettingFieldKind::Boolean { on: false })
        );
        crate::commands::sandbox::apply(&mut cfg, SANDBOX, true);
        let page = page_for(&cfg, Some(&registry()), Mode::Auto, &[]);
        let network = page.row("set:io-local/sandbox_network").unwrap();
        assert!(!network.dormant);
        assert_eq!(
            network.kind,
            SecurityRowKind::Setting(SettingFieldKind::Boolean { on: false })
        );
        assert_eq!(page.group(SANDBOX_GROUP).unwrap().footnote, None);
    }

    /// An editor's table says it after each value that waits for the sandbox.
    #[test]
    fn the_markdown_says_each_dormant_value_applies_when_sandbox_is_on() {
        let markdown = page_for(&off(), Some(&registry()), Mode::Auto, &[]).to_markdown();
        assert!(markdown.contains("| Sandbox | off |"), "{markdown}");
        assert!(markdown.contains("| Hide credentials | on |"), "{markdown}");
        for label in ["Network", "Signal other processes"] {
            assert!(
                markdown.contains(&format!("| {label} | on (applies when Sandbox is on) |")),
                "{label}: {markdown}"
            );
        }
        assert!(
            markdown.contains("| Also writable | none (applies when Sandbox is on) |"),
            "{markdown}"
        );
        assert_eq!(markdown.matches(DORMANT_SUFFIX).count(), 3, "{markdown}");
    }

    #[test]
    fn an_entry_the_sandbox_leaves_out_is_a_fact_with_its_reason() {
        let mut cfg = Config::default();
        cfg.set_capability_config_value(
            keys::CAPABILITY,
            WRITABLE,
            serde_json::Value::String("relative/path".to_string()),
        );
        let page = page_for(&cfg, Some(&registry()), Mode::Auto, &[]);
        let skips = page.row("fact:sandbox-skips").unwrap();
        let SecurityRowKind::Fact(why) = &skips.kind else {
            panic!("{skips:?}");
        };
        assert!(why.contains("not an absolute path"), "{why}");
        assert!(page.to_markdown().contains("not an absolute path"));
    }

    /// A saved path can hold a terminal control or a right-to-left override;
    /// the Markdown an editor renders shows a mark in its place.
    #[test]
    fn a_stored_writable_path_carries_no_terminal_control_into_the_markdown() {
        let mut cfg = Config::default();
        cfg.set_capability_config_value(
            keys::CAPABILITY,
            WRITABLE,
            serde_json::Value::String("/tmp/a\u{1b}[2Jb\n/tmp/c\u{202e}d".to_string()),
        );
        let page = page_for(&cfg, Some(&registry()), Mode::Auto, &[]);
        let markdown = page.to_markdown();
        assert!(!markdown.contains('\u{1b}'), "{markdown}");
        assert!(!markdown.contains('\u{202e}'), "{markdown}");
        assert!(
            markdown.contains("| Also writable | /tmp/a\u{fffd}[2Jb, /tmp/c\u{fffd}d |"),
            "{markdown}"
        );
    }

    #[test]
    fn the_capabilities_page_lists_the_foreground_budget_and_points_here() {
        let rows = capability_rows::build_rows(&Config::default(), &registry());
        let io = capability_rows::find_capability(&rows, keys::CAPABILITY).unwrap();
        let (fields, pointer) = capability_rows::capability_page_fields(io);
        let keys: Vec<&str> = fields.iter().map(|field| field.key).collect();
        assert_eq!(keys, [capabilities_core::sandbox::FOREGROUND_SECS]);
        assert_eq!(pointer, Some(SANDBOX_POINTER));
    }
}

#[cfg(any(not(unix), lulu_no_sandbox))]
mod without_a_sandbox {
    use super::*;

    /// Where there is no sandbox its settings are not listed, so a saved
    /// `sandbox: false` marks nothing.
    #[test]
    fn a_saved_switch_off_marks_nothing_where_there_is_no_sandbox() {
        let mut cfg = Config::default();
        crate::commands::sandbox::apply(&mut cfg, capabilities_core::sandbox::SANDBOX, false);
        let page = page_for(&cfg, Some(&registry()), Mode::Auto, &[]);
        let group = page.group(SANDBOX_GROUP).unwrap();
        assert!(group.rows.iter().all(|row| !row.dormant));
        assert_eq!(group.footnote, None);
    }

    #[test]
    fn the_sandbox_group_says_it_is_unavailable_and_has_no_rows() {
        let page = page_for(&Config::default(), Some(&registry()), Mode::Auto, &[]);
        let group = page.group(SANDBOX_GROUP).unwrap();
        assert!(group.rows.is_empty());
        assert_eq!(group.note.as_deref(), Some(UNAVAILABLE));
    }

    #[test]
    fn the_capabilities_page_has_no_pointer_to_settings_that_are_not_there() {
        let rows = capability_rows::build_rows(&Config::default(), &registry());
        let io = capability_rows::find_capability(&rows, keys::CAPABILITY).unwrap();
        let (fields, pointer) = capability_rows::capability_page_fields(io);
        assert_eq!(fields.len(), 1);
        assert_eq!(pointer, None);
    }
}
