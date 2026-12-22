//! What a command's plan grants and refuses: its folders, git, launchers and wire form.

use super::*;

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
    let common = dunce::canonicalize(&common).unwrap();
    assert!(plan.writes(&common.join("objects/ab/cdef")));
    assert!(plan.writes(&common.join("refs/heads/main")));
    assert!(plan.writes(&dunce::canonicalize(&gitdir).unwrap().join("index")));
    assert!(!plan.writes(&common.join("config")));
    assert!(!plan.writes(&common.join("hooks/post-commit")));
    assert!(!plan.writes(
        &dunce::canonicalize(&gitdir)
            .unwrap()
            .join("config.worktree")
    ));
    assert!(
        !plan.writes(&dirs.source.join(".git")),
        "the pointer itself"
    );
    assert!(!plan.writes(&dunce::canonicalize(&repo).unwrap().join("README.md")));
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
    let common = dunce::canonicalize(&common).unwrap();
    assert!(relative.writes(&common.join("objects/ab/cdef")));
    assert!(relative.writes(&dunce::canonicalize(&gitdir).unwrap().join("index")));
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
    assert!(!after.writes(&dunce::canonicalize(&gitdir).unwrap().join("index")));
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
    let refusal = super::super::refusal::refusal_with(&input, Some(&inside)).unwrap();
    assert!(refusal.fix.is_some(), "{refusal:?}");
    assert_eq!(
        super::super::refusal::refusal_with(&input, Some(Path::new("/usr/local/bin/lulu"))),
        None
    );
    // No launcher to name: that is `blocked`'s to say, not the plan's.
    assert_eq!(super::super::refusal::refusal_with(&input, None), None);
}

#[test]
fn nothing_is_refused_while_the_sandbox_is_off() {
    let dirs = dirs();
    let off = Settings {
        enabled: false,
        ..Settings::default()
    };
    assert_eq!(
        super::super::refusal_now(std::slice::from_ref(&dirs.source), &off),
        None
    );
}

/// This libtest binary never called `enter`, so it has no launcher (and a
/// kernel without Landlock has no sandbox): on, commands are refused.
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn a_program_without_a_launcher_is_refused_before_any_command() {
    let dirs = dirs();
    let refusal =
        super::super::refusal_now(std::slice::from_ref(&dirs.source), &Settings::default());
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
    let first = plan(&dirs, &Settings::default());
    let second = plan(&dirs, &Settings::default());
    assert_ne!(first.nonce, second.nonce);
    assert_eq!(first.nonce.len(), 16);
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
        super::super::platform::capability_set(&plan).unwrap();
        let (root, data) = plugin_folders(&dirs);
        let access = super::super::ProgramAccess {
            reads: vec![root],
            writes: vec![data],
            network: settings.network,
            cache: None,
        };
        super::super::platform::capability_set(&program_plan(&dirs, &settings, &access)).unwrap();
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
    super::super::platform::capability_set(&plan).unwrap();
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn only_a_nested_seatbelt_refusal_inside_a_lulu_sandbox_runs_under_the_outer_one() {
    use super::super::platform::nested_refusal;
    use super::super::LaunchError;
    let init = |words: &str| LaunchError::Nono(nono::NonoError::SandboxInit(words.to_string()));
    let refused = init("Operation not permitted");
    assert_eq!(
        refused.to_string(),
        "Sandbox initialization failed: Operation not permitted"
    );
    assert_eq!(nested_refusal(&refused, true), cfg!(target_os = "macos"));
    assert!(!nested_refusal(&refused, false), "outside a lulu sandbox");
    assert!(
        !nested_refusal(&init("invalid profile: unbalanced parentheses"), true),
        "a refusal of another kind"
    );
    assert!(
        !nested_refusal(
            &LaunchError::Nono(nono::NonoError::UnsupportedPlatform(
                "Operation not permitted".to_string()
            )),
            true
        ),
        "another of nono's errors, whatever its words"
    );
}
