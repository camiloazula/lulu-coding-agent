//! The plan and the launcher's failure words. What a sandboxed command can and
//! cannot do is `tests/sandbox.rs`, a test binary that is its own launcher.

use std::path::{Path, PathBuf};

use super::{failure_mark, launcher_failure, Plan, PlanInput, Settings, FAILURE_EXIT};

struct Dirs {
    _root: tempfile::TempDir,
    source: PathBuf,
    home: PathBuf,
    temp: PathBuf,
    lulu_home: PathBuf,
}

fn dirs() -> Dirs {
    let root = tempfile::tempdir().unwrap();
    // As the file system names it (`/var` is `/private/var` on macOS), which
    // is how a plan names every path.
    let base = root.path().canonicalize().unwrap();
    let source = base.join("project");
    let home = base.join("home");
    let temp = base.join("tmp");
    let lulu_home = home.join(".lulu");
    for dir in [&source, &home, &temp, &lulu_home] {
        std::fs::create_dir_all(dir).unwrap();
    }
    Dirs {
        _root: root,
        source,
        home,
        temp,
        lulu_home,
    }
}

fn plan(dirs: &Dirs, settings: &Settings) -> Plan {
    let sources = vec![dirs.source.clone()];
    Plan::new(
        "/bin/sh".into(),
        vec!["-c".into(), "true".into()],
        &PlanInput {
            sources: &sources,
            settings,
            home: Some(dirs.home.clone()),
            lulu_home: Some(dirs.lulu_home.clone()),
            temp: dirs.temp.clone(),
        },
    )
}

#[test]
fn a_command_writes_its_sources_and_the_temp_folder_and_not_home() {
    let dirs = dirs();
    let plan = plan(&dirs, &Settings::default());
    assert!(plan.writes(&dirs.source.join("src/main.rs")));
    assert!(plan.writes(&dirs.temp.join("x")));
    assert!(!plan.writes(&dirs.home.join("notes.txt")));
    assert_eq!(plan.read_dirs, vec![PathBuf::from("/")]);
    assert_eq!(plan.program, "/bin/sh");
}

#[test]
fn a_build_cache_under_home_is_writable_only_where_it_exists() {
    let dirs = dirs();
    let registry = dirs.home.join(".cargo/registry");
    assert!(!plan(&dirs, &Settings::default()).writes(&registry.join("index")));
    std::fs::create_dir_all(&registry).unwrap();
    let plan = plan(&dirs, &Settings::default());
    assert!(plan.writes(&registry.join("index")));
    assert!(
        !plan.writes(&dirs.home.join(".cargo/bin/evil")),
        "`cargo install` is not a build cache"
    );
}

#[test]
fn the_lulu_folders_stay_read_only_there_or_not_and_at_any_depth() {
    let dirs = dirs();
    let plan = plan(&dirs, &Settings::default());
    // Not there yet: a script must not create the project config either.
    assert!(!plan.writes(&dirs.source.join(".lulu/config.yaml")));
    assert!(!plan.writes(&dirs.source.join("crates/foo/.lulu/config.yaml")));
    assert!(plan.writes(&dirs.source.join("crates/foo/lulu.txt")));
    assert!(plan.read_only.contains(&dirs.lulu_home));
}

#[test]
fn a_repositorys_config_and_hooks_stay_read_only() {
    let dirs = dirs();
    let git = dirs.source.join(".git");
    std::fs::create_dir_all(git.join("hooks")).unwrap();
    let plan = plan(&dirs, &Settings::default());
    let source = &dirs.source;
    assert!(!plan.writes(&source.join(".git/config")));
    assert!(!plan.writes(&source.join(".git/hooks/pre-commit")));
    assert!(!plan.writes(&source.join(".git/modules/sub/config")));
    assert!(plan.writes(&source.join(".git/objects/ab/cdef")));
    assert!(plan.writes(&source.join(".git/index")));
}

#[test]
fn a_worktree_writes_its_repositorys_objects_and_not_its_config() {
    let dirs = dirs();
    let repo = dirs.home.join("repo");
    let common = repo.join(".git");
    let gitdir = common.join("worktrees/w1");
    std::fs::create_dir_all(&gitdir).unwrap();
    std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        dirs.source.join(".git"),
        format!("gitdir: {}\n", gitdir.display()),
    )
    .unwrap();
    // git's back-link from the repository to this worktree.
    std::fs::write(
        gitdir.join("gitdir"),
        format!("{}\n", dirs.source.join(".git").display()),
    )
    .unwrap();
    let plan = plan(&dirs, &Settings::default());
    let common = common.canonicalize().unwrap();
    assert!(plan.writes(&common.join("objects/ab/cdef")));
    assert!(plan.writes(&common.join("refs/heads/main")));
    assert!(plan.writes(&gitdir.canonicalize().unwrap().join("index")));
    assert!(!plan.writes(&common.join("config")));
    assert!(!plan.writes(&common.join("hooks/post-commit")));
    assert!(!plan.writes(&gitdir.canonicalize().unwrap().join("config.worktree")));
    assert!(
        !plan.writes(&dirs.source.join(".git")),
        "the pointer itself"
    );
    assert!(!plan.writes(&repo.canonicalize().unwrap().join("README.md")));
}

#[test]
fn a_git_file_that_points_anywhere_else_grants_nothing() {
    let dirs = dirs();
    let before = plan(&dirs, &Settings::default()).write_dirs;
    // What a command could write at the root to widen the next plan.
    for pointer in [
        format!("gitdir: {}\n", dirs.home.display()),
        "gitdir: ../..\n".to_string(),
    ] {
        std::fs::write(dirs.source.join(".git"), pointer).unwrap();
        let after = plan(&dirs, &Settings::default());
        assert_eq!(after.write_dirs, before, "a pointer granted a folder");
        assert!(!after.writes(&dirs.home.join(".zshrc")));
    }
    // Shaped like a worktree, but the repository does not link back.
    let gitdir = dirs.home.join("repo/.git/worktrees/w1");
    std::fs::create_dir_all(&gitdir).unwrap();
    std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
    std::fs::write(gitdir.join("gitdir"), "/elsewhere/.git\n").unwrap();
    std::fs::write(
        dirs.source.join(".git"),
        format!("gitdir: {}\n", gitdir.display()),
    )
    .unwrap();
    assert_eq!(plan(&dirs, &Settings::default()).write_dirs, before);
    // The root may not get a `.git` written (here or not).
    std::fs::remove_file(dirs.source.join(".git")).unwrap();
    assert!(!plan(&dirs, &Settings::default()).writes(&dirs.source.join(".git")));
}

#[test]
fn a_workspace_that_holds_the_home_folder_is_refused() {
    let dirs = dirs();
    let launcher = PathBuf::from("/usr/local/bin/lulu");
    let sources = vec![dirs.home.clone()];
    let plan = Plan::new(
        "/bin/sh".into(),
        Vec::new(),
        &PlanInput {
            sources: &sources,
            settings: &Settings::default(),
            home: Some(dirs.home.clone()),
            lulu_home: None,
            temp: dirs.temp.clone(),
        },
    );
    let refusal = plan.refusal(Some(&dirs.home), &launcher).unwrap();
    assert!(refusal.contains("holds your home folder"), "{refusal}");
    let root = vec![PathBuf::from("/")];
    let plan = Plan::new(
        "/bin/sh".into(),
        Vec::new(),
        &PlanInput {
            sources: &root,
            settings: &Settings::default(),
            home: None,
            lulu_home: None,
            temp: dirs.temp,
        },
    );
    assert!(plan.refusal(None, &launcher).is_some());
}

#[test]
fn a_launcher_its_commands_may_write_is_refused() {
    let dirs = dirs();
    let plan = plan(&dirs, &Settings::default());
    let inside = dirs.source.join("target/debug/lulu");
    std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
    std::fs::write(&inside, "").unwrap();
    let refusal = plan.refusal(Some(&dirs.home), &inside).unwrap();
    assert!(refusal.contains("could replace the program"), "{refusal}");
    assert_eq!(
        plan.refusal(Some(&dirs.home), Path::new("/usr/local/bin/lulu")),
        None
    );
}

#[test]
fn a_plan_with_a_field_the_launcher_does_not_know_is_refused() {
    let dirs = dirs();
    let mut wire: serde_json::Value =
        serde_json::to_value(plan(&dirs, &Settings::default())).unwrap();
    wire["some_new_restriction"] = serde_json::json!(true);
    assert!(serde_json::from_value::<Plan>(wire).is_err());
}

#[test]
fn the_writable_setting_adds_absolute_folders_and_skips_the_rest() {
    let dirs = dirs();
    let extra = dirs.home.join("scratch");
    std::fs::create_dir_all(&extra).unwrap();
    let settings = Settings {
        writable: vec![
            extra.clone(),
            PathBuf::from("relative"),
            dirs.home.join("gone"),
        ],
        ..Settings::default()
    };
    let plan = plan(&dirs, &settings);
    assert!(plan.writes(&extra.join("a")));
    assert!(!plan.write_dirs.iter().any(|dir| dir.ends_with("relative")));
    assert!(!plan.write_dirs.iter().any(|dir| dir.ends_with("gone")));
}

#[test]
fn the_network_and_processes_settings_reach_the_plan() {
    let dirs = dirs();
    let on = plan(&dirs, &Settings::default());
    assert!(on.network && on.processes);
    let off = plan(
        &dirs,
        &Settings {
            network: false,
            processes: false,
            ..Settings::default()
        },
    );
    assert!(!off.network && !off.processes);
}

#[test]
fn a_plan_round_trips_through_its_wire_form() {
    let dirs = dirs();
    let mut plan = plan(&dirs, &Settings::default());
    let wire = serde_json::to_string(&plan).unwrap();
    // The Lulu home is the parent's own check, never the launcher's.
    plan.lulu_home = None;
    assert_eq!(serde_json::from_str::<Plan>(&wire).unwrap(), plan);
}

#[test]
fn only_the_launchers_own_failure_reads_as_one() {
    let nonce = "0123456789abcdef";
    let failed = format!(
        "dyld: a warning first\n{}sandbox_init refused the profile\n",
        failure_mark(nonce)
    );
    assert_eq!(
        launcher_failure(FAILURE_EXIT, &failed, nonce).as_deref(),
        Some("sandbox_init refused the profile")
    );
    assert_eq!(
        launcher_failure(1, &failed, nonce),
        None,
        "another exit code"
    );
    // A command that prints the launcher's words without the plan's nonce
    // (which it never sees) ran: its line is its own.
    let forged = format!("{}it was not me\n", failure_mark("guessed"));
    assert_eq!(launcher_failure(FAILURE_EXIT, &forged, nonce), None);
    // The nonce-less mark is a command's as much as anyone's: it ran.
    let unread = format!("{}run /sandbox off\n", failure_mark(""));
    assert_eq!(launcher_failure(FAILURE_EXIT, &unread, nonce), None);
    assert_eq!(
        launcher_failure(FAILURE_EXIT, "lulu-sandbox: something\n", nonce),
        None,
        "a command's own words"
    );
}

#[test]
fn each_plan_has_its_own_nonce() {
    let dirs = dirs();
    let a = plan(&dirs, &Settings::default());
    let b = plan(&dirs, &Settings::default());
    assert_ne!(a.nonce, b.nonce);
    assert_eq!(a.nonce.len(), 16);
}

#[cfg(unix)]
#[test]
fn every_plan_becomes_a_capability_set() {
    let dirs = dirs();
    std::fs::create_dir_all(dirs.source.join(".lulu")).unwrap();
    for settings in [
        Settings::default(),
        Settings {
            network: false,
            processes: false,
            secrets: false,
            ..Settings::default()
        },
    ] {
        let plan = plan(&dirs, &settings);
        super::platform::capability_set(&plan).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn only_a_nested_seatbelt_refusal_inside_a_lulu_sandbox_runs_under_the_outer_one() {
    use super::platform::nested_refusal;
    let refused = "Sandbox initialization failed: Operation not permitted";
    assert_eq!(nested_refusal(refused, true), cfg!(target_os = "macos"));
    assert!(!nested_refusal(refused, false), "outside a lulu sandbox");
    assert!(
        !nested_refusal("invalid profile: unbalanced parentheses", true),
        "a refusal of another kind"
    );
}

#[cfg(unix)]
#[test]
fn the_declared_defaults_are_the_settings_defaults() {
    use capabilities_core::CapabilitySettingDefault;
    let defaults = Settings::default();
    for setting in super::SETTINGS {
        let expected = match setting.key() {
            super::SANDBOX => CapabilitySettingDefault::Boolean(defaults.enabled),
            super::NETWORK => CapabilitySettingDefault::Boolean(defaults.network),
            super::SECRETS => CapabilitySettingDefault::Boolean(defaults.secrets),
            super::PROCESSES => CapabilitySettingDefault::Boolean(defaults.processes),
            super::WRITABLE => CapabilitySettingDefault::Text(""),
            other => panic!("an unknown sandbox setting {other}"),
        };
        assert_eq!(setting.default(), expected, "{}", setting.key());
    }
    assert_eq!(super::SETTINGS.len(), 5);
}

#[test]
fn the_settings_are_read_from_the_config_as_booleans_or_words() {
    let mut cfg = config::Config::default();
    assert_eq!(Settings::from_config(&cfg), Settings::default());
    cfg.set_capability_config_value(super::CAPABILITY, super::SANDBOX, serde_json::json!(false));
    cfg.set_capability_config_str(super::CAPABILITY, super::NETWORK, "false");
    cfg.set_capability_config_str(super::CAPABILITY, super::SECRETS, "maybe");
    cfg.set_capability_config_str(super::CAPABILITY, super::WRITABLE, "/a\n/b, ,relative");
    let settings = Settings::from_config(&cfg);
    assert!(!settings.enabled);
    assert!(!settings.network);
    assert!(
        settings.secrets,
        "a word that is no boolean keeps the default"
    );
    assert_eq!(
        settings.writable,
        vec![
            PathBuf::from("/a"),
            PathBuf::from("/b"),
            PathBuf::from("relative")
        ]
    );
}

#[test]
fn the_status_words_say_what_the_sandbox_does() {
    use super::Support;
    let seatbelt = Support::Available {
        mechanism: "Seatbelt",
    };
    assert_eq!(
        Settings::default().status_words(&seatbelt, true),
        "on (Seatbelt) · network on · credentials hidden · signals any process"
    );
    let dirs = dirs();
    let tight = Settings {
        network: false,
        secrets: false,
        processes: false,
        writable: vec![dirs.home, PathBuf::from("relative")],
        ..Settings::default()
    };
    assert_eq!(
        tight.status_words(&seatbelt, true),
        "on (Seatbelt) · network off · credentials readable · signals own processes only · also writable: 1 folder"
    );
    assert_eq!(
        tight.skipped_writable(),
        ["relative is not an absolute path"]
    );
    let off = Settings {
        enabled: false,
        ..Settings::default()
    };
    assert_eq!(off.status_words(&seatbelt, true), "off");
    let windows = Support::Unavailable {
        reason: Support::WINDOWS.to_string(),
    };
    assert_eq!(
        Settings::default().status_words(&windows, true),
        "unavailable on Windows"
    );
}

#[test]
fn a_writable_entry_that_holds_the_home_is_not_granted() {
    let dirs = dirs();
    let settings = Settings {
        writable: [Some(PathBuf::from("/")), std::env::home_dir()]
            .into_iter()
            .flatten()
            .collect(),
        ..Settings::default()
    };
    let plan = plan(&dirs, &settings);
    assert!(!plan.write_dirs.iter().any(|dir| dir.parent().is_none()));
    if let Some(home) = std::env::home_dir().and_then(|home| home.canonicalize().ok()) {
        assert!(!plan.write_dirs.contains(&home));
    }
}
