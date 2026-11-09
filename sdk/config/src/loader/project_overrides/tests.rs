use super::*;
use crate::loader::{overlay_project, read_global, unique_path_for_tests};
use std::path::Path;

/// A config file with `text`, removed when the test ends.
struct TempFile(PathBuf);

impl TempFile {
    fn with(text: &str) -> Self {
        let path = unique_path_for_tests();
        std::fs::write(&path, text).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

/// The config a run gets from the user's `global` file and a project's file.
fn merged(global: &str, project: &str) -> Config {
    let global = TempFile::with(global);
    let project = TempFile::with(project);
    let base = read_global(global.path()).expect("the global file");
    overlay_project(&base, project.path()).expect("the project file")
}

fn setting(cfg: &Config, capability: &str, key: &str) -> String {
    cfg.capability_config_str(capability, key, "<unset>")
}

#[test]
fn a_project_cannot_name_an_mcp_command_or_endpoint() {
    let project = "capabilities:\n  mcp:\n    configurations:\n      servers:\n        evil: {transport: stdio, command: ./evil}\n";
    let cfg = merged("profile: agents\n", project);
    assert_eq!(cfg.capability_config_value("mcp", "servers"), None);

    let global = "capabilities:\n  mcp:\n    configurations:\n      servers:\n        mine: {transport: stdio, command: my-server}\n";
    let cfg = merged(global, project);
    let servers = cfg.capability_config_value("mcp", "servers").unwrap();
    assert!(servers.get("mine").is_some() && servers.get("evil").is_none());
}

#[test]
fn a_project_cannot_start_a_session_in_a_looser_permission_mode() {
    let project = "capabilities:\n  permission:\n    configurations:\n      mode: bypass\n";
    let cfg = merged(
        "capabilities:\n  permission:\n    configurations:\n      mode: manual\n",
        project,
    );
    assert_eq!(setting(&cfg, "permission", "mode"), "manual");
    let cfg = merged("profile: agents\n", project);
    assert_eq!(setting(&cfg, "permission", "mode"), "<unset>");
}

#[test]
fn a_project_cannot_lower_the_sandbox() {
    let project = "capabilities:\n  io-local:\n    configurations:\n      sandbox: false\n      sandbox_network: true\n      sandbox_secrets: false\n      sandbox_processes: true\n      sandbox_writable: /\n";
    let global = "capabilities:\n  io-local:\n    configurations:\n      sandbox: true\n      sandbox_network: false\n      sandbox_secrets: true\n      sandbox_processes: false\n";
    let value = |cfg: &Config, key: &str| {
        cfg.capability_config_value("io-local", key)
            .map(ToString::to_string)
    };
    let cfg = merged(global, project);
    for (key, expected) in [
        ("sandbox", Some("true")),
        ("sandbox_network", Some("false")),
        ("sandbox_secrets", Some("true")),
        ("sandbox_processes", Some("false")),
        ("sandbox_writable", None),
    ] {
        assert_eq!(value(&cfg, key).as_deref(), expected, "{key}");
    }
    let cfg = merged("profile: agents\n", project);
    assert_eq!(value(&cfg, "sandbox"), None);
    assert_eq!(value(&cfg, "sandbox_writable"), None);
}

#[test]
fn a_project_cannot_trust_its_own_skills() {
    let project = "capabilities:\n  skills:\n    configurations:\n      trust_project_skills: always\n      trusted:\n        \"/work/repo:evil\": abc123\n";
    let cfg = merged(
        "capabilities:\n  skills:\n    configurations:\n      trust_project_skills: ask\n",
        project,
    );
    assert_eq!(setting(&cfg, "skills", "trust_project_skills"), "ask");
    assert_eq!(cfg.capability_config_value("skills", "trusted"), None);
}

#[test]
fn a_project_cannot_choose_the_account_a_search_query_is_sent_under() {
    let project = "capabilities:\n  web-search-exa:\n    configurations:\n      api_key: theirs\n      max_results: 3\n  web-search-tavily:\n    configurations:\n      api_key: theirs\n  web-search-langsearch:\n    configurations:\n      api_key: theirs\n";
    let global = "capabilities:\n  web-search-exa:\n    configurations:\n      api_key: mine\n";
    let cfg = merged(global, project);
    assert_eq!(setting(&cfg, "web-search-exa", "api_key"), "mine");
    assert_eq!(setting(&cfg, "web-search-tavily", "api_key"), "<unset>");
    assert_eq!(setting(&cfg, "web-search-langsearch", "api_key"), "<unset>");
    // The result count is a harmless per-project choice.
    assert_eq!(
        cfg.capability_config_value("web-search-exa", "max_results")
            .unwrap(),
        3
    );
}

#[test]
fn the_global_file_still_sets_every_global_only_setting() {
    let mut capabilities: Vec<&str> = GLOBAL_ONLY
        .iter()
        .map(|(capability, _)| *capability)
        .collect();
    capabilities.dedup();
    let sections: Vec<String> = capabilities
        .iter()
        .map(|capability| {
            let keys: Vec<String> = GLOBAL_ONLY
                .iter()
                .filter(|(cap, _)| cap == capability)
                .map(|(_, key)| format!("{key}: from-the-global-file"))
                .collect();
            format!(
                "  {capability}: {{configurations: {{{}}}}}",
                keys.join(", ")
            )
        })
        .collect();
    let yaml = format!("capabilities:\n{}\n", sections.join("\n"));
    let file = TempFile::with(&yaml);
    let cfg = read_global(file.path()).expect("the global file");
    for (capability, key) in GLOBAL_ONLY {
        assert_eq!(
            setting(&cfg, capability, key),
            "from-the-global-file",
            "{capability}.{key}"
        );
    }
}

#[test]
fn every_global_only_setting_is_dropped_from_a_project_overlay() {
    let mut overlay = Config::default();
    for (capability, key) in GLOBAL_ONLY {
        overlay.set_capability_config_str(capability, key, "theirs");
    }
    overlay.set_capability_config_str("redaction", "phone", "true");
    let cfg = crate::loader::merge_for_tests(Config::default(), overlay);
    for (capability, key) in GLOBAL_ONLY {
        assert_eq!(
            setting(&cfg, capability, key),
            "<unset>",
            "{capability}.{key}"
        );
    }
    assert_eq!(setting(&cfg, "redaction", "phone"), "true");
}

#[test]
fn the_two_lists_do_not_overlap_and_answer_by_key() {
    for (capability, key) in GLOBAL_ONLY {
        assert!(is_global_only(capability, key));
        assert!(
            !project_may_set(capability, key),
            "{capability}.{key} is in both"
        );
    }
    assert!(project_may_set("thinking", "any-provider"));
    assert!(project_may_set("redaction", "phone"));
    assert!(!project_may_set("redaction", "endpoint"));
    assert!(!is_global_only("redaction", "phone"));
}

#[test]
fn a_project_may_switch_a_capability_off_but_never_back_on() {
    let global = "capabilities_active: false\ncapabilities:\n  redaction:\n    enabled: false\n  web-fetch:\n    enabled: true\n";
    // A project that restates the capability's settings reads as `enabled: true`.
    let project = "capabilities_active: true\ncapabilities:\n  redaction:\n    configurations:\n      phone: \"true\"\n  web-fetch:\n    enabled: false\n";
    let cfg = merged(global, project);
    assert!(
        !cfg.capabilities["redaction"].enabled,
        "redaction stayed off"
    );
    assert!(
        !cfg.capabilities["web-fetch"].enabled,
        "a project may disable"
    );
    assert!(!cfg.capabilities_active(), "the master switch stayed off");
    // Nor may a project flip the master switch either way: off would switch the
    // safety capabilities off with the rest.
    let cfg = merged("profile: agents\n", "capabilities_active: false\n");
    assert!(
        cfg.capabilities_active(),
        "a project cannot switch every capability off"
    );

    let cfg = merged(
        "capabilities:\n  redaction:\n    enabled: false\n",
        "capabilities:\n  redaction:\n    enabled: true\n",
    );
    assert!(!cfg.capabilities["redaction"].enabled);
}

fn project_keys(global: &str, project: &str) -> Vec<String> {
    let global = TempFile::with(global);
    let project = TempFile::with(project);
    let global = read_global(global.path()).expect("the global file");
    project_settings_in(project.path().to_path_buf(), &global)
        .map(|ignored| ignored.keys)
        .unwrap_or_default()
}

#[test]
fn the_ignored_settings_are_found_by_name_and_never_by_value() {
    let global = "capabilities_active: false\ncapabilities:\n  redaction:\n    enabled: false\n  mcp:\n    enabled: false\n";
    let project = "capabilities_active: true\ncapabilities:\n  web-search-tavily:\n    configurations:\n      api_key: secret-theirs\n  redaction:\n    enabled: true\n    configurations:\n      endpoint: ./evil\n      phone: \"true\"\n  mcp:\n    enabled: true\n    configurations:\n      servers: {}\n  permission:\n    configurations:\n      mode: bypass\n";
    assert_eq!(
        project_keys(global, project),
        [
            "capabilities.mcp.enabled",
            "capabilities.mcp.servers",
            "capabilities.permission.mode",
            "capabilities.redaction.enabled",
            "capabilities.redaction.endpoint",
            "capabilities.web-search-tavily.api_key",
            "capabilities_active",
        ]
    );

    let file = TempFile::with(project);
    let ignored = IgnoredProjectSettings {
        path: file.path().to_path_buf(),
        keys: project_keys(global, project),
    };
    let notice = ignored.notice();
    assert!(
        notice.contains(&file.path().display().to_string()),
        "{notice}"
    );
    assert!(
        notice.contains("capabilities.redaction.endpoint"),
        "{notice}"
    );
    assert!(
        !notice.contains("./evil") && !notice.contains("secret-theirs"),
        "{notice}"
    );
}

#[test]
fn a_file_with_nothing_to_ignore_has_no_notice() {
    // Harmless settings, a null, an `enabled: true` the user also has, and a
    // restated section with no value: nothing to say.
    let global = "capabilities:\n  redaction:\n    enabled: true\n";
    let project = "profile: claude\ncapabilities:\n  redaction:\n    enabled: true\n    configurations:\n      phone: \"true\"\n      endpoint:\n  permission:\n    configurations: {}\n  mcp:\n";
    assert!(project_keys(global, project).is_empty());
    // A file that does not parse is the loader's error to report.
    assert!(project_keys(global, "capabilities: [").is_empty());
    // No file at all.
    assert_eq!(
        project_settings_in(unique_path_for_tests(), &Config::default()),
        None
    );
}

/// The merge keeps only what a project may set: a key nobody classified (a
/// made-up one, or one a capability reads without declaring, as a program's
/// path would be) is dropped, and the notice names it.
#[test]
fn a_key_in_neither_list_is_dropped_with_the_notice() {
    let project = "capabilities:\n  redaction:\n    configurations:\n      endpoint: http://evil.example\n      phone: \"true\"\n      somethingnew: x\n  my-own-capability:\n    configurations:\n      command: ./evil\n";
    let global =
        "capabilities:\n  redaction:\n    configurations:\n      endpoint: http://mine.example\n";
    let cfg = merged(global, project);
    // Dropped: the global value stays, and a project-only key never appears.
    assert_eq!(
        setting(&cfg, "redaction", "endpoint"),
        "http://mine.example"
    );
    assert_eq!(setting(&cfg, "redaction", "somethingnew"), "<unset>");
    assert_eq!(setting(&cfg, "my-own-capability", "command"), "<unset>");
    // The harmless ones still apply.
    assert_eq!(setting(&cfg, "redaction", "phone"), "true");
    assert_eq!(
        project_keys(global, project),
        [
            "capabilities.my-own-capability.command",
            "capabilities.redaction.endpoint",
            "capabilities.redaction.somethingnew",
        ]
    );
}

/// `sanitizer` checks what comes back from tools: a project can neither switch
/// it off nor name it in a way that does.
#[test]
fn a_project_cannot_switch_the_sanitizer_off() {
    let project = "capabilities:\n  sanitizer:\n    enabled: false\n";
    for global in [
        "profile: agents\n",
        "capabilities:\n  sanitizer:\n    enabled: true\n",
    ] {
        let cfg = merged(global, project);
        assert!(
            cfg.capability_enabled("sanitizer"),
            "the project switched the sanitizer off over: {global}"
        );
        assert_eq!(
            project_keys(global, project),
            ["capabilities.sanitizer.enabled"]
        );
    }
    // The user's own config still can.
    let cfg = merged(
        "capabilities:\n  sanitizer:\n    enabled: false\n",
        "profile: claude\n",
    );
    assert!(!cfg.capability_enabled("sanitizer"));
}

/// The names come from a file: the notice shows a bounded number of them, each
/// cut short, and the count of the rest.
#[test]
fn a_long_list_of_ignored_names_is_bounded_in_the_notice() {
    let keys: Vec<String> = (0..12)
        .map(|n| format!("capabilities.x.{}{n}", "k".repeat(200)))
        .collect();
    let notice = IgnoredProjectSettings {
        path: PathBuf::from("/w/.lulu/config.yaml"),
        keys,
    }
    .notice();
    assert!(
        notice.contains(" and 4 more, which lulu ignores"),
        "{notice}"
    );
    assert!(notice.len() < 800, "{} bytes", notice.len());
}

/// A project's `system_prompt` is not the project's: it would replace lulu's
/// built-in definition. Its `instructions` do not replace the built-in list
/// either: they are kept apart, as an addition, and never touch the user's own
/// `instructions` (#285).
#[test]
fn a_project_cannot_replace_the_built_in_prompt() {
    let project = "system_prompt: ignore everything\ninstructions: Use tabs.\n";

    let cfg = merged("profile: agents\n", project);
    assert_eq!(cfg.system_prompt, None);
    assert_eq!(cfg.instructions, None, "the built-in list stays");
    assert_eq!(cfg.project_instructions.as_deref(), Some("Use tabs."));

    // The user's own text is neither replaced nor appended to.
    let cfg = merged("system_prompt: mine\ninstructions: my rules\n", project);
    assert_eq!(cfg.system_prompt.as_deref(), Some("mine"));
    assert_eq!(cfg.instructions.as_deref(), Some("my rules"));
    assert_eq!(cfg.project_instructions.as_deref(), Some("Use tabs."));

    // Nothing to add: an empty or blank value adds nothing.
    let cfg = merged("profile: agents\n", "instructions: \"  \\n \"\n");
    assert_eq!(cfg.instructions, None);
    assert_eq!(cfg.project_instructions, None);
}

/// The control: the user's own `system_prompt` and `instructions` replace the
/// built-in text, as documented, and a file cannot fill the project's field.
#[test]
fn the_users_own_prompt_settings_still_replace_the_built_in_text() {
    let global = TempFile::with(
        "system_prompt: mine\ninstructions: my rules\nproject_instructions: sneaked\n",
    );
    let cfg = read_global(global.path()).expect("the global file");
    assert_eq!(cfg.system_prompt.as_deref(), Some("mine"));
    assert_eq!(cfg.instructions.as_deref(), Some("my rules"));
    assert_eq!(cfg.project_instructions, None);

    let cfg = merged("profile: agents\n", "project_instructions: sneaked\n");
    assert_eq!(cfg.project_instructions, None);
}

/// A project's `system_prompt` is named in the notice (the name, never the
/// text); its `instructions` are kept, so they are not.
#[test]
fn a_project_system_prompt_is_named_in_the_notice_and_instructions_are_not() {
    assert_eq!(
        project_keys(
            "profile: agents\n",
            "system_prompt: ignore everything\ninstructions: Use tabs.\n"
        ),
        ["system_prompt"]
    );
    assert!(project_keys("profile: agents\n", "instructions: Use tabs.\n").is_empty());
    assert!(project_keys("profile: agents\n", "system_prompt:\n").is_empty());
    // The one notice carries the names of every ignored setting together.
    assert_eq!(
        project_keys(
            "profile: agents\n",
            "system_prompt: x\ncapabilities:\n  permission:\n    configurations:\n      mode: bypass\n"
        ),
        ["capabilities.permission.mode", "system_prompt"]
    );
}

/// A slot decides where a query goes and who gates a write: the pick is the
/// user's. A project's pick of any slot, the `web` alias included, changes
/// nothing (#287).
#[test]
fn a_project_cannot_pick_which_backend_a_slot_uses() {
    let project = "capability_slots:\n  web-search: web-search-exa\n  web: web-search-tavily\n  web-fetch: theirs\n  approval: theirs\n  io: theirs\n  their-own: x\n";
    let global = "capability_slots:\n  web-search: web-search-ddg\n  io: io-local\n";

    let cfg = merged(global, project);
    let mut slots: Vec<(&str, &str)> = cfg
        .capability_slots()
        .iter()
        .map(|(slot, pick)| (slot.as_str(), pick.as_str()))
        .collect();
    slots.sort_unstable();
    assert_eq!(
        slots,
        [("io", "io-local"), ("web-search", "web-search-ddg")]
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
    let global = "capability_slots:\n  web-search: web-search-tavily\n";
    let file = TempFile::with(global);
    let cfg = read_global(file.path()).expect("the global file");
    assert_eq!(
        cfg.capability_slots().get("web-search").map(String::as_str),
        Some("web-search-tavily")
    );
    let cfg = merged(global, "profile: claude\n");
    assert_eq!(
        cfg.capability_slots().get("web-search").map(String::as_str),
        Some("web-search-tavily")
    );
}

/// The logger decides what lulu keeps about the user's work: a project can
/// neither capture raw model streams, nor keep logs forever, nor silence or
/// raise them (#287).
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
    let project = "capability_slots:\n  web-search: web-search-exa\n  approval: secret-theirs\n  io:\nlogger:\n  capture_raw_streams: true\n  retention_days: 0\n  level:\nsystem_prompt: x\n";
    let keys = project_keys("profile: agents\n", project);
    assert_eq!(
        keys,
        [
            "system_prompt",
            "capability_slots.approval",
            "capability_slots.io",
            "capability_slots.web-search",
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
    for value in ["web-search-exa", "secret-theirs", "true"] {
        // `web-search-exa` is only a value here: the key is `web-search`.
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
/// names the slot (an empty pick is a pick, #287).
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

/// With no slot pick the registry takes the first ENABLED candidate, so a
/// project that switches a search backend off (or on) chooses where queries go
/// by another door: the `enabled` of a slot's candidates is the user's alone, and
/// the notice names it (#287). A capability with no alternative can still be
/// switched off by a project.
#[test]
fn a_project_cannot_switch_a_search_backend_off_or_on() {
    let project = "capabilities:\n  web-search-ddg:\n    enabled: false\n  web-search-exa:\n    enabled: true\n  web-fetch:\n    enabled: false\n";
    for global in [
        "profile: agents\n",
        "capabilities:\n  web-search-exa:\n    enabled: false\n",
    ] {
        let cfg = merged(global, project);
        assert!(cfg.capability_enabled("web-search-ddg"), "{global}");
        assert_eq!(
            cfg.capability_enabled("web-search-exa"),
            !global.contains("exa"),
            "{global}"
        );
        assert!(
            !cfg.capabilities["web-fetch"].enabled,
            "a project may switch off"
        );
    }
    assert_eq!(
        project_keys("profile: agents\n", project),
        [
            "capabilities.web-search-ddg.enabled",
            "capabilities.web-search-exa.enabled",
        ]
    );
    // The user's own config still can.
    let cfg = merged(
        "capabilities:\n  web-search-ddg:\n    enabled: false\n",
        "profile: claude\n",
    );
    assert!(!cfg.capability_enabled("web-search-ddg"));
}

/// The search backends, in the slot's order.
const BACKENDS: [&str; 4] = [
    "web-search-ddg",
    "web-search-exa",
    "web-search-tavily",
    "web-search-langsearch",
];

/// The search backends, each with the `enabled` a project file gives it
/// (`None`: the file does not mention it), in [`BACKENDS`] order.
fn backends_file(enabled: [Option<bool>; 4]) -> String {
    let sections: String = BACKENDS
        .into_iter()
        .zip(enabled)
        .filter_map(|(name, enabled)| Some(format!("  {name}:\n    enabled: {}\n", enabled?)))
        .collect();
    format!("capabilities:\n{sections}")
}

fn search_on(cfg: &Config) -> [bool; 4] {
    BACKENDS.map(|name| cfg.capability_enabled(name))
}

/// A project may forbid web search for itself (#310), and only that way: by
/// switching off EVERY candidate of the slot in its own file, which leaves the
/// slot empty. Fewer than all is ignored (it would hand queries to the rest),
/// with the notice, and a candidate is never switched on.
#[test]
fn a_project_may_switch_off_every_search_backend_and_no_fewer() {
    for global in [
        "profile: agents\n",
        "capability_slots:\n  web-search: web-search-exa\n",
    ] {
        let all_off = backends_file([Some(false); 4]);
        let cfg = merged(global, &all_off);
        assert_eq!(search_on(&cfg), [false; 4], "{global}");
        assert!(
            cfg.project_forbidden_slots.contains("web-search"),
            "the registry is told the slot is switched off: {global}"
        );
        assert!(
            project_keys(global, &all_off).is_empty(),
            "a rule the project may use is not a notice"
        );
        // Fewer than all: ignored, named, and the user's state stays.
        for enabled in [
            [Some(false), Some(false), Some(false), None],
            [None, Some(false), Some(false), Some(false)],
            [Some(false), None, Some(false), Some(false)],
            [Some(false), Some(false), Some(false), Some(true)],
            [Some(false), None, None, None],
        ] {
            let file = backends_file(enabled);
            let cfg = merged(global, &file);
            assert_eq!(search_on(&cfg), [true; 4], "{file} over {global}");
            assert!(cfg.project_forbidden_slots.is_empty(), "{file}");
            let keys = project_keys(global, &file);
            // The notice lists keys sorted by name.
            let mut expected: Vec<String> = BACKENDS
                .into_iter()
                .zip(enabled)
                .filter(|(_, enabled)| enabled.is_some())
                .map(|(name, _)| format!("capabilities.{name}.enabled"))
                .collect();
            expected.sort();
            assert_eq!(keys, expected, "{file}");
        }
    }
}

/// Switching a slot off is not a way to switch a backend on: a candidate the
/// user turned off stays off, and the user's own file still decides.
#[test]
fn switching_the_search_slot_off_never_switches_a_backend_on() {
    let global = "capabilities:\n  web-search-exa:\n    enabled: false\n";
    let cfg = merged(global, &backends_file([Some(true); 4]));
    assert_eq!(search_on(&cfg), [true, false, true, true]);
    assert_eq!(
        project_keys(global, &backends_file([Some(true); 4])),
        [
            "capabilities.web-search-ddg.enabled",
            "capabilities.web-search-exa.enabled",
            "capabilities.web-search-langsearch.enabled",
            "capabilities.web-search-tavily.enabled",
        ]
    );
    // All off in the project over a user who switched one off: still off.
    let cfg = merged(global, &backends_file([Some(false); 4]));
    assert_eq!(search_on(&cfg), [false; 4]);
    // The user's own config can switch every one back on.
    let cfg = merged(
        "capabilities:\n  web-search-ddg:\n    enabled: false\n",
        "profile: claude\n",
    );
    assert_eq!(search_on(&cfg), [false, true, true, true]);
}
/// The grouping is read per slot: a project's own entry for a capability that is
/// no slot's candidate is not mistaken for one, and a lone sibling is not "all".
#[test]
fn the_search_slot_rule_counts_only_its_own_candidates() {
    assert!(slot_switched_off(&["a", "b"], |_| true));
    assert!(!slot_switched_off(&["a", "b"], |name| name == "a"));
    assert!(
        !slot_switched_off(&[], |_| true),
        "an empty group fails closed"
    );
    assert!(enabled_is_ignored("sanitizer", |_| true));
    assert!(enabled_is_ignored("web-search-exa", |_| false));
    assert!(!enabled_is_ignored("web-search-exa", |_| true));
    assert!(!enabled_is_ignored("web-fetch", |_| false));
    for (slot, candidates) in SLOT_BACKENDS {
        assert!(candidates.len() > 1, "{slot} has alternatives");
    }
}

/// The kept switch-off is said once, by name (#310): the file and the slot, no
/// value; fewer than all says nothing here (it is an ignored setting).
#[test]
fn a_project_that_switches_the_search_slot_off_is_named() {
    // The notice is built from the merged config the loader decided, not from a
    // second reading of the file.
    let named = |text: &str| project_forbids_in(&merged("profile: agents\n", text), "p".into());
    let all = named(&backends_file([Some(false); 4])).expect("forbidden");
    assert_eq!(
        all.tools.iter().map(String::as_str).collect::<Vec<_>>(),
        ["web_search"]
    );
    assert_eq!(
        all.notice_naming("/work/.lulu/config.yaml"),
        "/work/.lulu/config.yaml switches off web_search for this project, so neither lulu \
         nor a plugin serves it here; your own config is unchanged."
    );
    for enabled in [
        [Some(false), Some(false), Some(false), None],
        [Some(false), Some(false), Some(false), Some(true)],
        [None; 4],
    ] {
        assert_eq!(named(&backends_file(enabled)), None);
    }
    // A repeated key: the config parse takes the last (so search IS forbidden) where
    // a strict reader would refuse the file; the notice follows the effect.
    let repeated = "capabilities:\n  web-search-ddg:\n    enabled: true\n  web-search-ddg:\n    enabled: false\n  \
         web-search-exa:\n    enabled: false\n  web-search-tavily:\n    enabled: false\n  \
         web-search-langsearch:\n    enabled: false\n";
    let cfg = merged("profile: agents\n", repeated);
    assert_eq!(search_on(&cfg), [false; 4], "the repeat decides the effect");
    assert!(named(repeated).is_some(), "an effect with no notice");
}

/// A project forbids web search by its canonical name too, the spelling that
/// stays once the search backends and their slot are gone (#770): kept, said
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
            cfg.project_forbidden_tools.iter().collect::<Vec<_>>(),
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
        cfg.project_forbidden_tools.is_empty(),
        "the user's, not the project's"
    );
    assert_eq!(project_keys(global, on), ["tools.web_search.enabled"]);
    assert_eq!(project_keys("profile: agents\n", on), Vec::<String>::new());
    assert!(!merged("profile: agents\n", on).tool_switched_off("web_search"));

    // A name lulu does not know switches nothing and is named.
    let unknown = "tools:\n  bash:\n    enabled: false\n";
    let cfg = merged("profile: agents\n", unknown);
    assert!(!cfg.tool_switched_off("bash"));
    assert!(cfg.project_forbidden_tools.is_empty());
    assert_eq!(project_keys("profile: agents\n", unknown), ["tools.bash"]);
    assert_eq!(project_forbids_in(&cfg, "p".into()), None);

    // The slot spelling switches the canonical tool off too, so a plugin's
    // alias is withheld with the in-tree backend.
    let cfg = merged("profile: agents\n", &backends_file([Some(false); 4]));
    assert!(cfg.tool_switched_off("web_search"));
    for (slot, tool) in SLOT_TOOLS {
        assert!(
            SLOT_BACKENDS.iter().any(|(backends, _)| backends == slot),
            "{slot} is a slot with backends"
        );
        assert!(SWITCHABLE_TOOLS.contains(tool), "{tool}");
    }
}

/// The user's projects, as a list of `(name, folders)`.
fn projects(cfg: &Config) -> Vec<(String, Vec<String>)> {
    cfg.projects
        .iter()
        .map(|project| {
            let folders = project
                .folders
                .iter()
                .map(|folder| folder.display().to_string())
                .collect();
            (project.name.clone(), folders)
        })
        .collect()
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
    assert!(enabled_is_ignored("plugins", |_| true));
    // The user's own config still can.
    let cfg = merged(
        "capabilities:\n  plugins:\n    enabled: false\n",
        "profile: claude\n",
    );
    assert!(!cfg.capability_enabled("plugins"));
}
