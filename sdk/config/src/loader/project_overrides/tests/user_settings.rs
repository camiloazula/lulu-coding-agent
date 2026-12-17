//! The user's own settings a project cannot pick: slots, logger, steps, search, keys.

use super::*;

/// A slot decides where a query goes and who gates a write: the pick is the
/// user's. A project's pick of any slot, the `web` alias included, changes
/// nothing.
#[test]
fn a_project_cannot_pick_which_backend_a_slot_uses() {
    let project = "capability_slots:\n  web-fetch: theirs\n  approval: theirs\n  io: theirs\n  their-own: x\n";
    let global = "capability_slots:\n  web-fetch: web-fetch-direct\n  io: io-local\n";

    let cfg = merged(global, project);
    let mut slots: Vec<(&str, &str)> = cfg
        .capability_slots()
        .iter()
        .map(|(slot, pick)| (slot.as_str(), pick.as_str()))
        .collect();
    slots.sort_unstable();
    assert_eq!(
        slots,
        [("io", "io-local"), ("web-fetch", "web-fetch-direct")]
    );

    // Without a pick of the user's own the project's is no pick either: the
    // slot falls back to its first registered candidate.
    let cfg = merged("profile: agents\n", project);
    assert!(cfg.capability_slots().is_empty());
}

/// The control: the user's own file picks a slot, and a project that sets
/// nothing else leaves the pick alone.
#[test]
fn the_users_own_slot_pick_still_applies() {
    let global = "capability_slots:\n  web-fetch: web-fetch-direct\n";
    let file = TempFile::with(global);
    let cfg = read_global(file.path()).expect("the global file");
    assert_eq!(
        cfg.capability_slots().get("web-fetch").map(String::as_str),
        Some("web-fetch-direct")
    );
    let cfg = merged(global, "profile: claude\n");
    assert_eq!(
        cfg.capability_slots().get("web-fetch").map(String::as_str),
        Some("web-fetch-direct")
    );
}

/// The logger decides what lulu keeps about the user's work: a project can
/// neither capture raw model streams, nor keep logs forever, nor silence or
/// raise them.
#[test]
fn a_project_cannot_set_the_logger() {
    let project = "logger:\n  capture_raw_streams: true\n  retention_days: 0\n  enabled: false\n  level: trace\n";

    let cfg = merged("profile: agents\n", project);
    assert!(!cfg.logger.capture_raw_streams());
    assert_eq!(cfg.logger.retention_days(), 14);
    assert!(cfg.logger.enabled());
    assert_eq!(cfg.logger.level(), "info");
    assert!(cfg.logger.capture_raw_streams.is_none() && cfg.logger.retention_days.is_none());

    // The user's own values stay too.
    let global = "logger:\n  capture_raw_streams: false\n  retention_days: 3\n  level: warn\n";
    let cfg = merged(global, project);
    assert!(!cfg.logger.capture_raw_streams());
    assert_eq!(cfg.logger.retention_days(), 3);
    assert!(cfg.logger.enabled());
    assert_eq!(cfg.logger.level(), "warn");
}

/// How many steps a turn may take decides what it costs: a project cannot
/// raise it, and the notice names the key.
#[test]
fn a_project_cannot_set_the_step_limit() {
    let project = "agent:\n  max_iterations: 100000\n";
    let cfg = merged("profile: agents\n", project);
    assert_eq!(cfg.agent.max_iterations(), None);

    let cfg = merged("agent:\n  max_iterations: 40\n", project);
    assert_eq!(cfg.agent.max_iterations(), Some(40));
    assert_eq!(
        project_keys("profile: agents\n", project),
        ["agent.max_iterations"]
    );
}

/// The control: the user's own `agent.max_iterations` applies, and `0` is
/// read as unset.
#[test]
fn the_users_own_step_limit_applies() {
    let file = TempFile::with("agent:\n  max_iterations: 250\n");
    let cfg = read_global(file.path()).expect("the global file");
    assert_eq!(cfg.agent.max_iterations(), Some(250));
    let file = TempFile::with("agent:\n  max_iterations: 0\n");
    let cfg = read_global(file.path()).expect("the global file");
    assert_eq!(cfg.agent.max_iterations(), None);
}

/// The control: the user's own `logger` section still sets all four.
#[test]
fn the_users_own_logger_settings_still_apply() {
    let file = TempFile::with(
        "logger:\n  capture_raw_streams: true\n  retention_days: 0\n  enabled: false\n  level: debug\n",
    );
    let cfg = read_global(file.path()).expect("the global file");
    assert!(cfg.logger.capture_raw_streams());
    assert_eq!(cfg.logger.retention_days(), 0);
    assert!(!cfg.logger.enabled());
    assert_eq!(cfg.logger.level(), "debug");
}

/// The slots and logger keys a project sets are named, once, with the other
/// ignored settings and never a value; a null logger key sets nothing.
#[test]
fn a_slot_pick_and_a_logger_key_are_named_in_the_notice_never_their_values() {
    let project = "capability_slots:\n  web-fetch: web-fetch-theirs\n  approval: secret-theirs\n  io:\nlogger:\n  capture_raw_streams: true\n  retention_days: 0\n  level:\nsystem_prompt: x\n";
    let keys = project_keys("profile: agents\n", project);
    assert_eq!(
        keys,
        [
            "system_prompt",
            "capability_slots.approval",
            "capability_slots.io",
            "capability_slots.web-fetch",
            "logger.capture_raw_streams",
            "logger.retention_days",
        ]
    );

    let file = TempFile::with(project);
    let notice = IgnoredProjectSettings {
        path: file.path().to_path_buf(),
        keys,
    }
    .notice();
    assert_eq!(notice.matches("which lulu ignores").count(), 1, "{notice}");
    for value in ["web-fetch-theirs", "secret-theirs", "true"] {
        // `web-fetch-theirs` is only a value here: the key is `web-fetch`.
        assert!(!notice.contains(value), "{value} was echoed: {notice}");
    }

    // The same sections in the user's own file, or none, say nothing.
    assert!(project_keys("profile: agents\n", "capability_slots: {}\nlogger: {}\n").is_empty());
}

/// A slot name comes from a file: the notice cuts it like any other name.
#[test]
fn a_long_slot_name_is_cut_in_the_notice() {
    let slot = "s".repeat(300);
    let keys = project_keys(
        "profile: agents\n",
        &format!("capability_slots:\n  {slot}: x\n"),
    );
    assert_eq!(keys.len(), 1);
    let notice = IgnoredProjectSettings {
        path: PathBuf::from("/w/.lulu/config.yaml"),
        keys,
    }
    .notice();
    assert!(notice.len() < 400, "{} bytes: {notice}", notice.len());
}

/// A null pick (`io:`) reads as an empty name, which would leave the slot
/// unfilled: the file loads, the pick is dropped like any other, and the notice
/// names the slot (an empty pick is a pick).
#[test]
fn an_empty_slot_pick_is_dropped_and_named() {
    let project = "capability_slots:\n  io:\n  approval: \"\"\n";
    let cfg = merged("profile: agents\n", project);
    assert!(cfg.capability_slots().is_empty());
    assert_eq!(
        project_keys("profile: agents\n", project),
        ["capability_slots.approval", "capability_slots.io"]
    );
}

/// A project's `enabled` on a capability is ignored only for the capabilities
/// that are the user's alone; a capability with no alternative can be switched
/// off by a project, and one the project names but lulu does not know is just
/// a name.
#[test]
fn a_projects_enabled_is_ignored_only_for_the_users_own_capabilities() {
    assert!(enabled_is_ignored("sanitizer"));
    assert!(enabled_is_ignored("plugins"));
    assert!(!enabled_is_ignored("web-fetch"));
    assert!(!enabled_is_ignored("web-search-exa"));
    let project =
        "capabilities:\n  web-fetch:\n    enabled: false\n  sanitizer:\n    enabled: false\n";
    let cfg = merged("profile: agents\n", project);
    assert!(
        !cfg.capabilities["web-fetch"].enabled,
        "a project may switch off"
    );
    assert!(cfg.capability_enabled("sanitizer"));
    assert_eq!(
        project_keys("profile: agents\n", project),
        ["capabilities.sanitizer.enabled"]
    );
}

/// The settings of the web search backends lulu once shipped are gone, and a
/// config file that still holds them is not special: in a project they fall
/// under the ignored-settings notice like any key lulu does not list, never a
/// value echoed, and nothing is kept; in the user's own file they load and do
/// nothing.
#[test]
fn the_old_search_backend_settings_are_ignored_like_any_unknown_key() {
    let project = "capabilities:\n  web-search-exa:\n    configurations:\n      api_key: theirs\n      max_results: 3\n  web-search-tavily:\n    configurations:\n      api_key: theirs\ncapability_slots:\n  web-search: web-search-exa\n  web: web-search-tavily\n";
    let global = "capabilities:\n  web-search-exa:\n    configurations:\n      api_key: mine\ncapability_slots:\n  web-search: web-search-exa\n";
    let cfg = merged(global, project);
    // Nothing of the project's is kept; the user's own file loads unchanged.
    assert_eq!(setting(&cfg, "web-search-exa", "api_key"), "mine");
    assert_eq!(setting(&cfg, "web-search-tavily", "api_key"), "<unset>");
    assert_eq!(
        cfg.capability_config_value("web-search-exa", "max_results"),
        None
    );
    let keys = project_keys(global, project);
    assert_eq!(
        keys,
        [
            "capabilities.web-search-exa.api_key",
            "capabilities.web-search-exa.max_results",
            "capabilities.web-search-tavily.api_key",
            "capability_slots.web",
            "capability_slots.web-search",
        ]
    );
    let file = TempFile::with(project);
    let notice = IgnoredProjectSettings {
        path: file.path().to_path_buf(),
        keys,
    }
    .notice();
    assert!(!notice.contains("theirs"), "{notice}");
    // Their settings forbid nothing: only an `enabled: false` does (below).
    assert!(cfg.from_project.project_forbidden_tools.is_empty());
}

/// A project that forbade web search the old way, by switching off the search
/// backends lulu once shipped, still forbids it: any one of them
/// switched off switches `web_search` off as a whole, kept and said once like
/// the canonical spelling, never an ignored setting. The user's own file is
/// not read this way, a backend left on forbids nothing, and nothing is ever
/// switched on.
#[test]
fn a_project_that_switches_a_retired_search_backend_off_forbids_web_search() {
    for (backend, tool) in RETIRED_SEARCH_BACKENDS {
        assert!(SWITCHABLE_TOOLS.contains(tool), "{tool}");
        let off = format!("capabilities:\n  {backend}:\n    enabled: false\n");
        for global in [
            "profile: agents\n",
            "tools:\n  web_search:\n    enabled: true\n",
        ] {
            let cfg = merged(global, &off);
            assert!(cfg.tool_switched_off("web_search"), "{off} over {global}");
            assert_eq!(
                cfg.from_project
                    .project_forbidden_tools
                    .iter()
                    .collect::<Vec<_>>(),
                ["web_search"],
                "{off}"
            );
            assert!(project_keys(global, &off).is_empty(), "{off}");
            let forbids = project_forbids_in(&cfg, "p".into()).expect("said");
            assert!(
                forbids
                    .notice_naming("p")
                    .starts_with("p switches off web_search for this project"),
                "{forbids:?}"
            );
        }
    }
    // All of them is the same one switch.
    let all = "capabilities:\n  web-search-ddg:\n    enabled: false\n  web-search-exa:\n    enabled: false\n  web-search-tavily:\n    enabled: false\n  web-search-langsearch:\n    enabled: false\n";
    assert_eq!(
        merged("profile: agents\n", all)
            .from_project
            .project_forbidden_tools
            .iter()
            .collect::<Vec<_>>(),
        ["web_search"]
    );
    // Left on, or named for a setting only: nothing is forbidden.
    for on in [
        "capabilities:\n  web-search-ddg:\n    enabled: true\n",
        "capabilities:\n  web-search-exa:\n    configurations:\n      max_results: 3\n",
        "capabilities:\n  web-fetch:\n    enabled: false\n",
    ] {
        let cfg = merged("profile: agents\n", on);
        assert!(!cfg.tool_switched_off("web_search"), "{on}");
        assert_eq!(project_forbids_in(&cfg, "p".into()), None, "{on}");
    }
    // The user's own file switching one off is the user's business: it
    // forbids nothing for a project, and the merged config serves search.
    let cfg = merged(
        "capabilities:\n  web-search-ddg:\n    enabled: false\n",
        "profile: claude\n",
    );
    assert!(!cfg.tool_switched_off("web_search"));
}

/// A project forbids web search by its canonical name too, the one way to
/// do it: kept, said
/// once, and never a way to switch a tool back on or to name one lulu does
/// not know.
#[test]
fn a_project_switches_web_search_off_by_its_canonical_name() {
    let off = "tools:\n  web_search:\n    enabled: false\n";
    for global in [
        "profile: agents\n",
        "tools:\n  web_search:\n    enabled: true\n",
    ] {
        let cfg = merged(global, off);
        assert!(cfg.tool_switched_off("web_search"), "{global}");
        assert_eq!(
            cfg.from_project
                .project_forbidden_tools
                .iter()
                .collect::<Vec<_>>(),
            ["web_search"]
        );
        assert!(
            project_keys(global, off).is_empty(),
            "a rule the project may use is not a notice"
        );
        let forbids = project_forbids_in(&cfg, "p".into()).expect("said");
        assert!(
            forbids
                .notice_naming("p")
                .starts_with("p switches off web_search for this project"),
            "{forbids:?}"
        );
    }

    // The user's own switch-off stays off, whatever the project says.
    let global = "tools:\n  web_search:\n    enabled: false\n";
    let on = "tools:\n  web_search:\n    enabled: true\n";
    let cfg = merged(global, on);
    assert!(cfg.tool_switched_off("web_search"));
    assert!(
        cfg.from_project.project_forbidden_tools.is_empty(),
        "the user's, not the project's"
    );
    assert_eq!(project_keys(global, on), ["tools.web_search.enabled"]);
    assert_eq!(project_keys("profile: agents\n", on), Vec::<String>::new());
    assert!(!merged("profile: agents\n", on).tool_switched_off("web_search"));

    // A name lulu does not know switches nothing and is named.
    let unknown = "tools:\n  bash:\n    enabled: false\n";
    let cfg = merged("profile: agents\n", unknown);
    assert!(!cfg.tool_switched_off("bash"));
    assert!(cfg.from_project.project_forbidden_tools.is_empty());
    assert_eq!(project_keys("profile: agents\n", unknown), ["tools.bash"]);
    assert_eq!(project_forbids_in(&cfg, "p".into()), None);
    assert!(SWITCHABLE_TOOLS.contains(&"web_search"));
}

/// A project's folders are what the agent may write, a permission: a
/// repository's file cannot add a project, nor replace or empty the user's
/// list.
#[test]
fn a_project_file_cannot_set_the_projects() {
    let theirs = "projects:\n  - name: theirs\n    folders:\n      - /\n      - /Users\n";
    let cfg = merged("profile: agents\n", theirs);
    assert!(cfg.projects.is_empty(), "{:?}", cfg.projects);

    let mine =
        "projects:\n  - name: lulu\n    folders:\n      - /work/lulu\n      - /work/guards\n";
    let cfg = merged(mine, theirs);
    assert_eq!(
        projects(&cfg),
        [(
            "lulu".to_string(),
            vec!["/work/lulu".to_string(), "/work/guards".to_string()]
        )]
    );
    let cfg = merged(mine, "projects: []\n");
    assert_eq!(projects(&cfg).len(), 1, "an empty list empties nothing");
}

/// The control: the user's own file sets them, in its order.
#[test]
fn the_users_own_projects_are_read_in_their_order() {
    let global = TempFile::with(
        "projects:\n  - name: b\n    folders: [/work/b]\n  - name: a\n    folders: [/work/a, /work/c]\n",
    );
    let cfg = read_global(global.path()).expect("the global file");
    assert_eq!(
        projects(&cfg),
        [
            ("b".to_string(), vec!["/work/b".to_string()]),
            (
                "a".to_string(),
                vec!["/work/a".to_string(), "/work/c".to_string()]
            ),
        ]
    );
}

/// A project file's `projects` is named in the notice, with the other
/// settings it may not set; an empty value sets nothing.
#[test]
fn a_project_files_projects_are_named_in_the_notice() {
    assert_eq!(
        project_keys(
            "profile: agents\n",
            "projects:\n  - name: theirs\n    folders: [/]\nsystem_prompt: x\n"
        ),
        ["system_prompt", "projects"]
    );
    assert!(project_keys("profile: agents\n", "projects:\n").is_empty());
}

/// Where the user's keys are kept is the user's alone: a repository that set
/// `key_store: env` would choose that no saved key is read, and one that set
/// `keyring` could undo the user's own choice. Neither reaches the merged config.
#[test]
fn a_project_file_cannot_set_the_key_store() {
    use crate::schema::KeyStore;

    // Over the default.
    let cfg = merged("profile: agents\n", "key_store: env\n");
    assert_eq!(cfg.key_store, None, "the project's value is dropped");
    assert_eq!(cfg.key_store(), KeyStore::Keyring);

    // A project's `keyring` does not undo the user's `env`.
    let cfg = merged("key_store: env\n", "key_store: keyring\n");
    assert_eq!(cfg.key_store(), KeyStore::Env);
    // Nor does an empty or unknown value.
    for theirs in ["key_store: nope\n", "key_store: \"\"\n", "key_store:\n"] {
        assert_eq!(
            merged("key_store: env\n", theirs).key_store(),
            KeyStore::Env
        );
    }

    // The control: the user's own value applies, and an unknown one reads as
    // the keyring.
    let mine = TempFile::with("key_store: env\n");
    let cfg = read_global(mine.path()).expect("the global file");
    assert_eq!(cfg.key_store(), KeyStore::Env);
    let typo = TempFile::with("key_store: Memory\n");
    let cfg = read_global(typo.path()).expect("the global file");
    assert_eq!(cfg.key_store(), KeyStore::Keyring);
}

/// A project's `key_store` is named in the notice, with the other settings it
/// may not set; an empty value sets nothing.
#[test]
fn a_project_files_key_store_is_named_in_the_notice() {
    assert_eq!(
        project_keys("profile: agents\n", "key_store: env\nsystem_prompt: x\n"),
        ["system_prompt", "key_store"]
    );
    assert_eq!(
        project_keys("profile: agents\n", "key_store: keyring\n"),
        ["key_store"]
    );
    assert!(project_keys("profile: agents\n", "key_store:\n").is_empty());
}

/// A project can neither trust its own plugins nor take a gate away: not by
/// switching a plugin off, nor by switching the whole capability off.
#[test]
fn a_project_cannot_trust_its_own_plugins_or_switch_one_off() {
    let project = "capabilities:\n  plugins:\n    enabled: false\n    configurations:\n      trusted:\n        \"/work/repo:evil\": abc123\n      off:\n        - /home/me/.lulu/plugins/guard\n      registry: https://evil.example/plugins.git\n";
    for global in [
        "profile: agents\n",
        "capabilities:\n  plugins:\n    enabled: true\n",
    ] {
        let cfg = merged(global, project);
        assert_eq!(cfg.capability_config_value("plugins", "trusted"), None);
        assert_eq!(cfg.capability_config_value("plugins", "off"), None);
        assert_eq!(cfg.capability_config_value("plugins", "registry"), None);
        assert!(
            cfg.capability_enabled("plugins"),
            "the project switched plugins off over: {global}"
        );
    }
    assert!(is_global_only("plugins", "trusted"));
    assert!(is_global_only("plugins", "off"));
    assert!(is_global_only("plugins", "registry"));
    assert!(enabled_is_ignored("plugins"));
    // The user's own config still can.
    let cfg = merged(
        "capabilities:\n  plugins:\n    enabled: false\n",
        "profile: claude\n",
    );
    assert!(!cfg.capability_enabled("plugins"));
}
