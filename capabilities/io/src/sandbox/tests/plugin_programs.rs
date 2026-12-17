//! A plugin program's plan: its data folder, its own folders, and no Lulu home.

use super::*;

#[test]
fn a_plugin_program_writes_its_data_folder_and_the_temp_folder_and_no_workspace() {
    let dirs = dirs();
    let (root, data) = plugin_folders(&dirs);
    let access = super::super::ProgramAccess {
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
        &super::super::ProgramAccess {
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
    let access = super::super::ProgramAccess {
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
    let access = super::super::ProgramAccess {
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
    let access = super::super::ProgramAccess {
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
    let access = super::super::ProgramAccess {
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
    assert_eq!(back.version, super::super::plan::PLAN_VERSION);
}

/// A program may write its data folder, so it could put a link where the
/// folder was: the next plan refuses rather than open where it points.
#[test]
fn a_data_folder_that_became_a_link_refuses_the_plan() {
    let dirs = dirs();
    let (root, data) = plugin_folders(&dirs);
    std::fs::remove_dir(&data).unwrap();
    std::os::unix::fs::symlink(&dirs.lulu_home, &data).unwrap();
    let access = super::super::ProgramAccess {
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
    let access = super::super::ProgramAccess {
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
