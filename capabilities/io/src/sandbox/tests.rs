//! The plan and the launcher's failure words. What a sandboxed command can and
//! cannot do is `tests/sandbox.rs`, a test binary that is its own launcher.

use std::path::{Path, PathBuf};

use super::{launcher_failure, Plan, PlanInput, Settings, FAILURE_EXIT, FAILURE_SENTINEL};

struct Dirs {
    _root: tempfile::TempDir,
    source: PathBuf,
    home: PathBuf,
    temp: PathBuf,
    lulu_home: PathBuf,
}

fn dirs() -> Dirs {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("project");
    let home = root.path().join("home");
    let temp = root.path().join("tmp");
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
            target_dir: None,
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
fn the_lulu_folders_stay_read_only_inside_a_writable_source() {
    let dirs = dirs();
    std::fs::create_dir_all(dirs.source.join(".lulu")).unwrap();
    let plan = plan(&dirs, &Settings::default());
    assert!(!plan.writes(&dirs.source.join(".lulu/config.yaml")));
    assert!(plan.read_only.contains(&dirs.source.join(".lulu")));
    assert!(plan.read_only.contains(&dirs.lulu_home));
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
    let plan = plan(&dirs, &Settings::default());
    let wire = serde_json::to_string(&plan).unwrap();
    assert_eq!(serde_json::from_str::<Plan>(&wire).unwrap(), plan);
}

#[test]
fn only_the_launchers_own_failure_reads_as_one() {
    let failed = format!("{FAILURE_SENTINEL}sandbox_init refused the profile\n");
    assert_eq!(
        launcher_failure(FAILURE_EXIT, &failed).as_deref(),
        Some("sandbox_init refused the profile")
    );
    assert_eq!(launcher_failure(1, &failed), None, "another exit code");
    assert_eq!(
        launcher_failure(FAILURE_EXIT, "lulu-sandbox: something\n"),
        None,
        "a command's own words"
    );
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

#[test]
fn no_source_path_is_the_root() {
    // A plan grants writes only below real folders; `/` is read, never written.
    let dirs = dirs();
    let plan = plan(&dirs, &Settings::default());
    assert!(!plan.write_dirs.iter().any(|dir| dir == Path::new("/")));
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
