//! The plan and the launcher's failure words. What a sandboxed command can and
//! cannot do is `tests/sandbox.rs`, a test binary that is its own launcher.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::{Path, PathBuf};

use super::{failure_mark, launcher_failure, Plan, PlanInput, Settings, FAILURE_EXIT};

struct Dirs {
    _root: tempfile::TempDir,
    source: PathBuf,
    home: PathBuf,
    temp: PathBuf,
    lulu_home: PathBuf,
}

/// The fixture's folders, under the build's `target` (ignored) rather than
/// the system's temp folder: a plan grants every command the temp folder
/// (`/tmp` on Linux), and a home under it would be writable.
fn dirs() -> Dirs {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target).unwrap();
    let root = tempfile::Builder::new()
        .prefix("sandbox-plan-")
        .tempdir_in(&target)
        .unwrap();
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
            account_home: None,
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
    if cfg!(target_os = "linux") {
        // Landlock only grants, so the reads are the disk with the hidden
        // paths left out, one rule per entry beside them.
        assert!(plan.reads(&dirs.source.join("src/main.rs")));
        assert!(plan.reads(Path::new("/usr")));
        assert!(!plan.read_dirs.contains(&PathBuf::from("/")));
    } else {
        assert_eq!(plan.read_dirs, vec![PathBuf::from("/")]);
    }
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
fn a_worktree_added_with_relative_paths_gets_the_same_grants() {
    let dirs = dirs();
    let common = dirs.home.join("repo/.git");
    let gitdir = common.join("worktrees/w1");
    std::fs::create_dir_all(&gitdir).unwrap();
    std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
    let pointer = dirs.source.join(".git");
    std::fs::write(&pointer, format!("gitdir: {}\n", gitdir.display())).unwrap();
    std::fs::write(gitdir.join("gitdir"), format!("{}\n", pointer.display())).unwrap();
    let absolute = plan(&dirs, &Settings::default());
    // What `git worktree add --relative-paths` writes (and
    // `worktree.useRelativePaths`): the pointer relative to the worktree, the
    // back-link relative to the folder that holds it.
    std::fs::write(&pointer, "gitdir: ../home/repo/.git/worktrees/w1\n").unwrap();
    std::fs::write(gitdir.join("gitdir"), "../../../../../project/.git\n").unwrap();
    let relative = plan(&dirs, &Settings::default());
    let common = common.canonicalize().unwrap();
    assert!(relative.writes(&common.join("objects/ab/cdef")));
    assert!(relative.writes(&gitdir.canonicalize().unwrap().join("index")));
    assert!(!relative.writes(&common.join("config")));
    assert!(!relative.writes(&pointer), "the pointer itself");
    assert_eq!(relative.write_dirs, absolute.write_dirs);
    assert_eq!(relative.read_only, absolute.read_only);
}

#[test]
fn a_relative_back_link_to_another_folder_grants_nothing() {
    let dirs = dirs();
    let before = plan(&dirs, &Settings::default()).write_dirs;
    let gitdir = dirs.home.join("repo/.git/worktrees/w1");
    std::fs::create_dir_all(&gitdir).unwrap();
    std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
    // The repository links back, relative to `w1`, to another worktree: a
    // `.git` file that is there, and is not this source's.
    let other = dirs.home.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join(".git"), "gitdir: ../repo/.git/worktrees/w1\n").unwrap();
    std::fs::write(gitdir.join("gitdir"), "../../../../other/.git\n").unwrap();
    std::fs::write(
        dirs.source.join(".git"),
        "gitdir: ../home/repo/.git/worktrees/w1\n",
    )
    .unwrap();
    let after = plan(&dirs, &Settings::default());
    assert_eq!(after.write_dirs, before, "a pointer granted a folder");
    assert!(!after.writes(&gitdir.canonicalize().unwrap().join("index")));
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
            account_home: None,
            lulu_home: None,
            temp: dirs.temp.clone(),
        },
    );
    let refusal = plan.refusal(Some(&dirs.home), &launcher).unwrap();
    assert!(
        refusal.why.contains("holds your home folder"),
        "{refusal:?}"
    );
    assert_eq!(refusal.fix.as_deref(), Some("Open a project folder."));
    let root = vec![PathBuf::from("/")];
    let plan = Plan::new(
        "/bin/sh".into(),
        Vec::new(),
        &PlanInput {
            sources: &root,
            settings: &Settings::default(),
            home: None,
            account_home: None,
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
    // The whole reason names the path; the brief is a few words the model
    // reads and holds no path, no command and no `/`.
    assert!(
        refusal.why.contains("could replace the program"),
        "{refusal:?}"
    );
    assert!(
        refusal.why.contains(&*inside.display().to_string()),
        "{refusal:?}"
    );
    for model_visible in [&refusal.brief, &refusal.why] {
        assert!(!model_visible.contains("cargo install"), "{refusal:?}");
        assert!(!model_visible.contains('`'), "{refusal:?}");
    }
    assert!(!refusal.brief.contains('/'), "{refusal:?}");
    assert!(refusal.brief.len() < 100, "{refusal:?}");
    let fix = refusal.fix.as_deref().unwrap();
    assert!(fix.contains("cargo install --path clients/cli"), "{fix}");
    assert!(refusal.to_string().ends_with(fix), "{refusal}");
    assert_eq!(
        plan.refusal(Some(&dirs.home), Path::new("/usr/local/bin/lulu")),
        None
    );
}

/// Whether commands would run, asked without running one: the launcher's
/// folder against the sources, as a command's plan would be built.
#[test]
fn the_refusal_is_asked_without_a_command() {
    let dirs = dirs();
    let sources = vec![dirs.source.clone()];
    let settings = Settings::default();
    let input = PlanInput {
        sources: &sources,
        settings: &settings,
        home: Some(dirs.home.clone()),
        account_home: None,
        lulu_home: Some(dirs.lulu_home.clone()),
        temp: dirs.temp.clone(),
    };
    let inside = dirs.source.join("target/debug/lulu");
    std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
    std::fs::write(&inside, "").unwrap();
    let refusal = super::refusal_with(&input, Some(&inside)).unwrap();
    assert!(refusal.fix.is_some(), "{refusal:?}");
    assert_eq!(
        super::refusal_with(&input, Some(Path::new("/usr/local/bin/lulu"))),
        None
    );
    // No launcher to name: that is `blocked`'s to say, not the plan's.
    assert_eq!(super::refusal_with(&input, None), None);
}

#[test]
fn nothing_is_refused_while_the_sandbox_is_off() {
    let dirs = dirs();
    let off = Settings {
        enabled: false,
        ..Settings::default()
    };
    assert_eq!(
        super::refusal_now(std::slice::from_ref(&dirs.source), &off),
        None
    );
}

/// This libtest binary never called `enter`, so it has no launcher (and a
/// kernel without Landlock has no sandbox): on, commands are refused.
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn a_program_without_a_launcher_is_refused_before_any_command() {
    let dirs = dirs();
    let refusal = super::refusal_now(std::slice::from_ref(&dirs.source), &Settings::default());
    assert!(refusal.is_some());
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

#[cfg(all(unix, not(lulu_no_sandbox)))]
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
        let (root, data) = plugin_folders(&dirs);
        let access = super::ProgramAccess {
            reads: vec![root],
            writes: vec![data],
            network: settings.network,
            cache: None,
        };
        super::platform::capability_set(&program_plan(&dirs, &settings, &access)).unwrap();
    }
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn a_read_folder_removed_since_the_plan_is_left_out() {
    let dirs = dirs();
    let gone = dirs.home.join("build-scratch");
    std::fs::create_dir_all(&gone).unwrap();
    let mut plan = plan(&dirs, &Settings::default());
    plan.read_dirs.push(gone.clone());
    std::fs::remove_dir(&gone).unwrap();
    super::platform::capability_set(&plan).unwrap();
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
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

#[cfg(all(unix, not(lulu_no_sandbox)))]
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
            super::FOREGROUND_SECS => CapabilitySettingDefault::PositiveInteger(
                capabilities_core::sandbox::DEFAULT_FOREGROUND_SECS,
            ),
            other => panic!("an unknown sandbox setting {other}"),
        };
        assert_eq!(setting.default(), expected, "{}", setting.key());
    }
    assert_eq!(super::SETTINGS.len(), 6);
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

#[test]
fn credentials_are_hidden_with_the_setting_on_and_readable_with_it_off() {
    let dirs = dirs();
    std::fs::create_dir_all(dirs.home.join(".ssh")).unwrap();
    std::fs::write(dirs.home.join(".ssh/known_hosts"), "host key\n").unwrap();
    let on = plan(&dirs, &Settings::default());
    assert!(on.hidden.contains(&dirs.home.join(".ssh")));
    assert!(on.hidden.contains(&dirs.home.join(".aws")));
    assert!(
        on.hidden.contains(&dirs.lulu_home),
        "lulu's own keys and sessions"
    );
    assert_eq!(on.readable, vec![dirs.home.join(".ssh/known_hosts")]);
    let off = plan(
        &dirs,
        &Settings {
            secrets: false,
            ..Settings::default()
        },
    );
    assert!(off.hidden.is_empty() && off.readable.is_empty());
}

#[test]
fn the_reads_without_a_hidden_path_cover_everything_else() {
    let dirs = dirs();
    let root = dirs.home.join("disk");
    for dir in ["a", "b/c", "b/secret/deep"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(root.join("f.txt"), "").unwrap();
    std::fs::write(root.join("b/g.txt"), "").unwrap();
    let hidden = vec![root.join("b/secret")];
    let kept = root.join("b/secret/kept");
    std::fs::write(&kept, "").unwrap();
    let (mut read_dirs, mut files) =
        super::reads_without(&root, &hidden, std::slice::from_ref(&kept)).unwrap();
    read_dirs.sort();
    files.sort();
    assert_eq!(read_dirs, vec![root.join("a"), root.join("b/c")]);
    assert_eq!(files, vec![root.join("b/g.txt"), kept, root.join("f.txt")]);
}

#[test]
fn a_secret_variable_is_a_known_token_or_an_api_key() {
    for name in [
        "GITHUB_TOKEN",
        "GH_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
        "GROQ_API_KEY",
    ] {
        assert!(super::is_secret_variable(name), "{name}");
    }
    for name in ["PATH", "HOME", "CARGO_HOME", "API_KEY_FILE", "TOKEN"] {
        assert!(!super::is_secret_variable(name), "{name}");
    }
}

#[test]
fn an_approved_path_is_granted_and_the_home_or_a_protected_one_is_not() {
    let dirs = dirs();
    let out = dirs.home.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("existing.txt"), "").unwrap();
    let mut plan = plan(&dirs, &Settings::default());
    let launcher = dirs.home.join("bin/lulu");
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::write(&launcher, "").unwrap();
    let notes = plan.grant(
        &[
            out.join("existing.txt"),
            out.join("report.txt"),
            dirs.home.join("missing/deep/file"),
            dirs.home.clone(),
            dirs.home.join(".zshrc"),
            dirs.lulu_home.join("config.yaml"),
            PathBuf::from("/"),
            PathBuf::from("relative/file"),
            launcher.clone(),
        ],
        std::slice::from_ref(&dirs.home),
        Some(&launcher),
    );
    assert!(
        plan.write_files.contains(&out.join("existing.txt")),
        "the file itself"
    );
    if cfg!(target_os = "macos") {
        assert!(
            plan.write_new.contains(&out.join("report.txt")),
            "that new file alone"
        );
        assert!(!plan.write_dirs.contains(&out), "not its folder");
    } else {
        assert!(plan.write_dirs.contains(&out), "Landlock grants the folder");
    }
    if cfg!(target_os = "macos") {
        // A new `~/.zshrc` approved is that file alone, not the home.
        assert!(plan.write_new.contains(&dirs.home.join(".zshrc")));
    } else {
        assert!(
            !plan.writes(&dirs.home.join(".zshrc")),
            "its folder is the home"
        );
    }
    assert!(!plan.writes(&dirs.lulu_home.join("config.yaml")));
    assert!(!plan.write_files.contains(&launcher), "never the launcher");
    let expected = if cfg!(target_os = "macos") { 6 } else { 7 };
    assert_eq!(notes.len(), expected, "{notes:?}");
    assert!(
        notes.iter().any(|note| note.contains("is not there")),
        "{notes:?}"
    );
    assert!(
        notes
            .iter()
            .any(|note| note.contains("not an absolute path")),
        "{notes:?}"
    );
}

#[test]
fn an_approval_through_a_link_a_command_could_make_widens_nothing() {
    let dirs = dirs();
    // The temp folder is writable: a command could have made this link.
    let link = dirs.temp.join("notes.txt");
    std::os::unix::fs::symlink(dirs.home.join(".zshrc"), &link).unwrap();
    std::fs::write(dirs.home.join(".zshrc"), "").unwrap();
    let folder_link = dirs.temp.join("agents");
    std::fs::create_dir_all(dirs.home.join("LaunchAgents")).unwrap();
    std::os::unix::fs::symlink(dirs.home.join("LaunchAgents"), &folder_link).unwrap();
    let mut plan = plan(&dirs, &Settings::default());
    let before = (
        plan.write_dirs.clone(),
        plan.write_files.clone(),
        plan.write_new.clone(),
    );
    let notes = plan.grant(
        &[link, folder_link.join("new.plist")],
        std::slice::from_ref(&dirs.home),
        None,
    );
    assert_eq!(
        (
            plan.write_dirs.clone(),
            plan.write_files.clone(),
            plan.write_new.clone()
        ),
        before
    );
    assert!(
        notes
            .iter()
            .all(|note| note.contains("a link a command could have made")),
        "{notes:?}"
    );
}

#[test]
fn a_credential_reached_through_a_link_is_hidden_where_it_lands() {
    let dirs = dirs();
    let keys = dirs.home.join("vault/ssh");
    std::fs::create_dir_all(&keys).unwrap();
    std::os::unix::fs::symlink(&keys, dirs.home.join(".ssh")).unwrap();
    std::fs::write(keys.join("id_rsa"), "").unwrap();
    // A `known_hosts` that is a link to the key is not readable.
    std::os::unix::fs::symlink(keys.join("id_rsa"), keys.join("known_hosts")).unwrap();
    let plan = plan(&dirs, &Settings::default());
    assert!(plan.hidden.contains(&keys), "{:?}", plan.hidden);
    assert!(plan.readable.is_empty(), "{:?}", plan.readable);
    let (read_dirs, files) = super::reads_without(&dirs.home, &plan.hidden, &[]).unwrap();
    assert!(
        !read_dirs.iter().any(|dir| keys.starts_with(dir)),
        "{read_dirs:?}"
    );
    assert!(
        !files.iter().any(|file| file.starts_with(&keys)),
        "{files:?}"
    );
}

#[test]
fn a_link_in_the_read_list_is_listed_as_what_it_lands_on() {
    let dirs = dirs();
    let root = dirs.home.join("disk");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::create_dir_all(root.join("home/me/.ssh")).unwrap();
    std::fs::write(root.join("usr/bin/tool"), "").unwrap();
    // Merged /usr: `/bin -> usr/bin`, a link to a folder.
    std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
    std::os::unix::fs::symlink("usr/bin/tool", root.join("tool")).unwrap();
    let hidden = vec![root.join("home/me/.ssh")];
    let (read_dirs, files) = super::reads_without(&root, &hidden, &[]).unwrap();
    assert!(
        read_dirs.contains(&root.join("bin")),
        "a link to a folder: {read_dirs:?}"
    );
    assert!(
        files.contains(&root.join("tool")),
        "a link to a file: {files:?}"
    );
}

#[test]
fn only_a_permission_refusal_or_an_offline_lookup_reads_as_the_sandbox() {
    use super::refused_by_sandbox as refused;
    assert!(refused("touch: x: Operation not permitted\n", true));
    assert!(!refused(
        "git@github.com: Permission denied (publickey).\n",
        true
    ));
    assert!(!refused(
        "curl: (6) Could not resolve host: example.com\n",
        true
    ));
    assert!(refused(
        "curl: (6) Could not resolve host: example.com\n",
        false
    ));
    assert!(!refused("error: test failed\n", false));
}

#[test]
fn an_approval_through_any_link_a_user_could_make_widens_nothing() {
    let dirs = dirs();
    // A link in a folder no plan grants, as an earlier approved run could
    // have left it (`~/.config/new.txt -> ~/.zshrc`).
    std::fs::create_dir_all(dirs.home.join(".config")).unwrap();
    std::fs::write(dirs.home.join(".zshrc"), "").unwrap();
    let link = dirs.home.join(".config/new.txt");
    std::os::unix::fs::symlink(dirs.home.join(".zshrc"), &link).unwrap();
    let mut plan = plan(&dirs, &Settings::default());
    let notes = plan.grant(&[link], std::slice::from_ref(&dirs.home), None);
    assert!(
        !plan.write_files.contains(&dirs.home.join(".zshrc")),
        "{notes:?}"
    );
    assert_eq!(notes.len(), 1, "{notes:?}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_new_file_beside_a_hidden_folder_is_granted_alone() {
    let dirs = dirs();
    std::fs::create_dir_all(dirs.home.join(".config/gh")).unwrap();
    let mut plan = plan(&dirs, &Settings::default());
    let new = dirs.home.join(".config/new.txt");
    let notes = plan.grant(std::slice::from_ref(&new), &[], None);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(plan.write_new, vec![new]);
    let hidden = dirs.home.join(".config/gh/hosts.yml");
    let notes = plan.grant(std::slice::from_ref(&hidden), &[], None);
    assert_eq!(notes.len(), 1, "a file inside a hidden folder: {notes:?}");
}

#[test]
fn a_link_back_up_the_tree_is_walked_once() {
    let dirs = dirs();
    let root = dirs.home.join("disk");
    std::fs::create_dir_all(root.join("me/.ssh")).unwrap();
    std::os::unix::fs::symlink(&root, root.join("me/back")).unwrap();
    std::os::unix::fs::symlink(root.join("me"), root.join("again")).unwrap();
    let hidden = vec![root.join("me/.ssh")];
    let (read_dirs, files) = super::reads_without(&root, &hidden, &[]).unwrap();
    assert!(
        read_dirs.len() + files.len() < 10,
        "{read_dirs:?} {files:?}"
    );
}

/// A plugin's two folders under the Lulu home, made.
fn plugin_folders(dirs: &Dirs) -> (PathBuf, PathBuf) {
    let root = dirs.lulu_home.join("plugins/demo");
    let data = dirs.lulu_home.join("plugins/data/demo");
    for dir in [&root, &data] {
        std::fs::create_dir_all(dir).unwrap();
    }
    (root, data)
}

fn program_plan(dirs: &Dirs, settings: &Settings, access: &super::ProgramAccess) -> Plan {
    Plan::for_program(
        "npx".into(),
        vec!["-y".into(), "server".into()],
        &PlanInput {
            sources: &[],
            settings,
            home: Some(dirs.home.clone()),
            account_home: None,
            lulu_home: Some(dirs.lulu_home.clone()),
            temp: dirs.temp.clone(),
        },
        access,
    )
}

#[test]
fn a_plugin_program_writes_its_data_folder_and_the_temp_folder_and_no_workspace() {
    let dirs = dirs();
    let (root, data) = plugin_folders(&dirs);
    let access = super::ProgramAccess {
        reads: vec![root.clone()],
        writes: vec![data.clone()],
        network: true,
        cache: None,
    };
    let plan = program_plan(&dirs, &Settings::default(), &access);
    assert!(plan.writes(&data.join("profile/Cookies")));
    assert!(plan.writes(&dirs.temp.join("x")));
    assert!(!plan.writes(&root.join("dev.lulu/gate")), "its own folder");
    assert!(
        !plan.writes(&dirs.source.join("src/main.rs")),
        "a workspace"
    );
    assert!(!plan.writes(&dirs.home.join(".zshrc")));
    assert!(!plan.writes(&dirs.lulu_home.join("config.yaml")));
    assert!(plan.network, "a server's network is what access says");
    assert!(!plan.processes, "it signals its own processes only");
    assert_eq!(plan.program, "npx");
    let hook = program_plan(
        &dirs,
        &Settings::default(),
        &super::ProgramAccess {
            network: false,
            ..access
        },
    );
    assert!(!hook.network);
}

#[test]
fn a_plugin_program_reads_its_own_folders_and_nothing_else_of_the_lulu_home() {
    let dirs = dirs();
    let (root, data) = plugin_folders(&dirs);
    std::fs::create_dir_all(dirs.home.join(".ssh")).unwrap();
    let access = super::ProgramAccess {
        reads: vec![root.clone()],
        writes: vec![data.clone()],
        network: false,
        cache: None,
    };
    for secrets in [true, false] {
        let settings = Settings {
            secrets,
            ..Settings::default()
        };
        let plan = program_plan(&dirs, &settings, &access);
        assert!(plan.reads(&root.join("dev.lulu/gate")), "secrets {secrets}");
        assert!(plan.reads(&data.join("token")), "secrets {secrets}");
        // Another plugin's data, lulu's sessions and config: hidden whatever
        // the credentials setting says.
        for other in [
            dirs.lulu_home.join("plugins/data/other/token"),
            dirs.lulu_home.join("plugins/other/dev.lulu/gate"),
            dirs.lulu_home.join("sessions/s.jsonl"),
            dirs.lulu_home.join("config.yaml"),
        ] {
            assert!(
                !plan.reads(&other),
                "{} with secrets {secrets}",
                other.display()
            );
        }
        assert_eq!(
            plan.reads(&dirs.home.join(".ssh/id_ed25519")),
            !secrets,
            "the credentials follow sandbox_secrets"
        );
    }
}

#[test]
fn a_folder_opened_again_never_holds_the_home_lulus_or_a_credential() {
    let dirs = dirs();
    let (root, data) = plugin_folders(&dirs);
    std::fs::create_dir_all(dirs.home.join(".ssh/keys")).unwrap();
    let access = super::ProgramAccess {
        reads: vec![
            PathBuf::from("/"),
            dirs.home.clone(),
            dirs.home.join(".ssh/keys"),
            dirs.lulu_home.clone(),
            root.clone(),
        ],
        writes: vec![dirs.home.join(".ssh"), dirs.home.join("gone"), data.clone()],
        network: false,
        cache: None,
    };
    let plan = program_plan(&dirs, &Settings::default(), &access);
    assert_eq!(plan.reopen_read, vec![root]);
    assert_eq!(plan.reopen_write, vec![data]);
}

#[test]
fn a_launcher_inside_a_plugins_data_folder_is_refused() {
    let dirs = dirs();
    let (root, data) = plugin_folders(&dirs);
    let access = super::ProgramAccess {
        reads: vec![root],
        writes: vec![data.clone()],
        network: false,
        cache: None,
    };
    let plan = program_plan(&dirs, &Settings::default(), &access);
    assert!(plan
        .refusal(Some(&dirs.home), Path::new("/usr/local/bin/lulu"))
        .is_none());
    let refusal = plan.refusal(Some(&dirs.home), &data.join("lulu")).unwrap();
    assert!(
        refusal.why.contains("could replace the program"),
        "{refusal:?}"
    );
}

#[test]
fn a_plugin_programs_plan_crosses_to_the_launcher_whole() {
    let dirs = dirs();
    let (root, data) = plugin_folders(&dirs);
    let access = super::ProgramAccess {
        reads: vec![root],
        writes: vec![data],
        network: true,
        cache: None,
    };
    let plan = program_plan(&dirs, &Settings::default(), &access);
    let json = serde_json::to_string(&plan).unwrap();
    let back: Plan = serde_json::from_str(&json).unwrap();
    assert_eq!(back.reopen_read, plan.reopen_read);
    assert_eq!(back.reopen_write, plan.reopen_write);
    assert_eq!(back.version, super::PLAN_VERSION);
}

/// A program may write its data folder, so it could put a link where the
/// folder was: the next plan refuses rather than open where it points.
#[test]
fn a_data_folder_that_became_a_link_refuses_the_plan() {
    let dirs = dirs();
    let (root, data) = plugin_folders(&dirs);
    std::fs::remove_dir(&data).unwrap();
    std::os::unix::fs::symlink(&dirs.lulu_home, &data).unwrap();
    let access = super::ProgramAccess {
        reads: vec![root],
        writes: vec![data],
        network: false,
        cache: None,
    };
    let plan = program_plan(&dirs, &Settings::default(), &access);
    assert!(plan.reopen_write.is_empty(), "{:?}", plan.reopen_write);
    let refusal = plan
        .refusal(Some(&dirs.home), Path::new("/usr/local/bin/lulu"))
        .unwrap();
    assert!(
        refusal.why.contains("not a folder of its own"),
        "{refusal:?}"
    );
}

/// The build caches a command shares are not a plugin program's: one that
/// could write `~/.npm` could change what `npx` later starts for another.
/// And `~/.lulu` stays hidden when another Lulu home is in use.
#[test]
fn a_plugin_program_writes_no_shared_cache_and_reads_no_lulu_home() {
    let dirs = dirs();
    let (root, data) = plugin_folders(&dirs);
    let npm = dirs.home.join(".npm");
    std::fs::create_dir_all(&npm).unwrap();
    let elsewhere = dirs.home.join("other-home");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let access = super::ProgramAccess {
        reads: vec![root],
        writes: vec![data],
        network: true,
        cache: None,
    };
    let plan = Plan::for_program(
        "npx".into(),
        Vec::new(),
        &PlanInput {
            sources: &[],
            settings: &Settings::default(),
            home: Some(dirs.home.clone()),
            account_home: None,
            lulu_home: Some(elsewhere.clone()),
            temp: dirs.temp.clone(),
        },
        &access,
    );
    assert!(!plan.writes(&npm.join("_npx/x")), "a shared cache");
    assert!(
        !plan.reads(&dirs.home.join(".lulu/sessions/s.jsonl")),
        "~/.lulu"
    );
    assert!(
        !plan.reads(&elsewhere.join("config.yaml")),
        "the Lulu home in use"
    );
}
