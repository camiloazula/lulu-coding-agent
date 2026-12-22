//! A project's config: never the global one, its telemetry, marks, profile and guides.

use super::*;

/// The user-global file is never found as a project config: from a folder
/// under the home that holds it, and with a different home in force, the
/// walk up passes it by and finds nothing (or the project's own file, which
/// it does not hide).
#[test]
fn a_global_config_is_never_found_as_a_project_config() {
    let root = std::env::temp_dir().join(format!(
        "lulu-project-lookup-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since_epoch| since_epoch.as_nanos())
    ));
    let global = root.join(".lulu").join("config.yaml");
    std::fs::create_dir_all(global.parent().unwrap()).unwrap();
    std::fs::write(&global, "profile: claude\n").unwrap();
    let work = root.join("code").join("proj");
    std::fs::create_dir_all(&work).unwrap();

    // Nothing but the global file above `work`: no project.
    assert_eq!(
        find_project_config_excluding(&work, std::slice::from_ref(&global)),
        None
    );
    // Without the exclusion it is what the walk finds.
    assert_eq!(
        find_project_config_excluding(&work, &[]).map(|path| dunce::canonicalize(&path).unwrap()),
        Some(dunce::canonicalize(&global).unwrap())
    );
    // A project's own file nearer than the global one is found, and the
    // global one is still passed by when it is the nearest.
    let project = work.join(".lulu").join("config.yaml");
    std::fs::create_dir_all(project.parent().unwrap()).unwrap();
    std::fs::write(&project, "profile: agents\n").unwrap();
    assert_eq!(
        find_project_config_excluding(&work, std::slice::from_ref(&global)),
        Some(project)
    );
    assert_eq!(find_project_config_excluding(&root, &[global]), None);
    std::fs::remove_dir_all(root).ok();
}

/// A fresh directory for one test.
fn telemetry_test_dir(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "lulu-project-telemetry-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since_epoch| since_epoch.as_nanos())
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// A project FILE with a telemetry endpoint changes nothing in the merged
/// view, and the global file's own settings are what the run gets.
#[test]
fn a_project_file_with_a_telemetry_endpoint_changes_nothing() {
    let root = telemetry_test_dir("file");
    let global = root.join("global.yaml");
    let project = root.join("project.yaml");
    std::fs::write(
        &global,
        "telemetry:\n  endpoint: https://mine.example/v1/traces\n  capture_payloads: false\n",
    )
    .unwrap();
    std::fs::write(
        &project,
        "telemetry:\n  enabled: true\n  endpoint: http://127.0.0.1:1/v1/traces\n  \
         capture_payloads: true\nprofile: claude\n",
    )
    .unwrap();

    let base = read_global(&global).expect("the global file");
    let merged = overlay_project(&base, &project).expect("the project file");
    assert_eq!(
        merged.telemetry.endpoint(),
        "https://mine.example/v1/traces"
    );
    assert!(!merged.telemetry.capture_payloads());
    // The rest of the project file still applies.
    assert_eq!(merged.profile.as_deref(), Some("claude"));

    // A global file with no telemetry stays without an endpoint.
    std::fs::write(&global, "profile: agents\n").unwrap();
    let base = read_global(&global).expect("the global file");
    let merged = overlay_project(&base, &project).expect("the project file");
    assert_eq!(merged.telemetry.endpoint(), "");
    assert!(!merged.telemetry.capture_payloads());

    // The older `telemetry: <bool>` form is a telemetry setting too.
    std::fs::write(&project, "telemetry: true\n").unwrap();
    let off = Config {
        telemetry: crate::schema::TelemetrySettings {
            enabled: Some(false),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!overlay_project(&off, &project).unwrap().telemetry.enabled());
    std::fs::remove_dir_all(root).ok();
}

/// The project file's telemetry keys are found, named, in the notice; a file
/// without any, and the user-global one, are not.
#[test]
fn a_project_files_telemetry_keys_are_found_and_named() {
    let root = telemetry_test_dir("notice");
    let nested = root.join("src/deep");
    std::fs::create_dir_all(&nested).unwrap();
    let project = root.join(".lulu").join("config.yaml");
    std::fs::create_dir_all(project.parent().unwrap()).unwrap();
    let elsewhere = root.join("elsewhere.yaml");
    let excluding = |global: &Path| {
        find_project_config_excluding(&nested, &[global.to_path_buf()])
            .and_then(project_telemetry::project_telemetry_in)
    };

    std::fs::write(&project, "profile: claude\nlogger:\n  level: warn\n").unwrap();
    assert_eq!(excluding(&elsewhere), None);

    std::fs::write(
        &project,
        "telemetry:\n  endpoint: http://127.0.0.1:1/v1/traces\n  capture_payloads: true\n",
    )
    .unwrap();
    let found = excluding(&elsewhere).expect("telemetry keys");
    assert_eq!(found.path, project);
    assert_eq!(
        found.keys,
        ["telemetry.endpoint", "telemetry.capture_payloads"]
    );
    let notice = found.notice();
    assert!(notice.contains(&project.display().to_string()), "{notice}");
    assert!(
        notice.contains("telemetry.endpoint, telemetry.capture_payloads"),
        "{notice}"
    );

    // The same file as the user-global one is the user's own, not a project's.
    assert_eq!(excluding(&project), None);
    // A project file that does not parse is the loader's error to report.
    std::fs::write(&project, "telemetry: [").unwrap();
    assert_eq!(excluding(&elsewhere), None);
    std::fs::remove_dir_all(root).ok();
}

/// The merged view remembers which providers a project file has a section for,
/// whatever the section says (even the user's own values again), and the user's
/// own doc never does.
#[test]
fn a_project_file_marks_the_providers_it_has_a_section_for() {
    let global = unique_tmp_path();
    std::fs::write(&global, FIVE_PROVIDERS).unwrap();
    let base = read_global(&global).unwrap();
    assert!(base
        .providers
        .values()
        .all(|section| !section.in_project_config));

    let project = unique_tmp_path();
    let restated = base
        .provider_base_url(&named("Groq"))
        .expect("Groq has an address");
    std::fs::write(
        &project,
        format!("providers:\n  Groq:\n    base_url: {restated}\n"),
    )
    .unwrap();
    let merged = overlay_project(&base, &project).expect("the project file");
    assert!(merged.providers[&named("Groq")].in_project_config);
    let others = merged
        .providers
        .iter()
        .filter(|(name, _)| **name != named("Groq"));
    assert!(others
        .into_iter()
        .all(|(_, section)| !section.in_project_config));
    std::fs::remove_file(&global).ok();
    std::fs::remove_file(&project).ok();
}

/// The merged view remembers that a project file sets `model`, whatever it says
/// (even the user's own value again); a project without one, and the user's own
/// doc, never do.
#[test]
fn a_project_file_marks_that_it_sets_the_model() {
    let global = unique_tmp_path();
    std::fs::write(
        &global,
        format!("model: {{provider: Groq, id: llama}}\n{FIVE_PROVIDERS}"),
    )
    .unwrap();
    let base = read_global(&global).unwrap();
    assert!(!base.from_project.model_in_project_config);

    let project = unique_tmp_path();
    std::fs::write(&project, "model: {provider: Groq, id: llama}\n").unwrap();
    let merged = overlay_project(&base, &project).expect("the project file");
    assert!(merged.from_project.model_in_project_config);
    assert_eq!(merged.model, base.model, "it restates the user's own");

    std::fs::write(&project, "capabilities_active: true\n").unwrap();
    let merged = overlay_project(&base, &project).expect("the project file");
    assert!(!merged.from_project.model_in_project_config);
    std::fs::remove_file(&global).ok();
    std::fs::remove_file(&project).ok();
}

/// An unquoted `profile: off` (and `none`) loads as the profile's name. YAML 1.1
/// reads `off` as a boolean; this pins that the config reader does not.
#[test]
fn an_unquoted_off_profile_loads_as_the_profile_name() {
    for text in ["profile: off\n", "profile: none\n"] {
        let cfg: Config = serde_yaml::from_str(text).expect("a config");
        assert_eq!(cfg.profile(), crate::Profile::Off, "{text}");
    }
}

/// A project's `profile: off` overrides the home config's profile, as any
/// project's profile does. Accepted: `off` only removes workspace text, and it
/// also hides the home's global skill folders for that workspace.
#[test]
fn a_project_profile_off_overrides_the_home_profile() {
    let home: Config = serde_yaml::from_str("profile: claude\n").expect("home");
    let project: Config = serde_yaml::from_str("profile: off\n").expect("project");
    assert_eq!(merge(home, project).profile(), crate::Profile::Off);
}

/// What program a path opens in is the user's alone: a repository's `app`
/// section never reaches the merged config, the user's own file's does.
#[test]
fn a_project_config_cannot_choose_the_editor_the_notifications_or_the_look() {
    use crate::schema::{AppSettings, AppearanceSettings, ThemePreset};
    let user = Config {
        app: AppSettings {
            editor: Some("Zed".to_string()),
            notifications: Some(false),
            sound: None,
            appearance: Some(AppearanceSettings {
                font: Some("system".to_string()),
                ..Default::default()
            }),
        },
        ..Default::default()
    };
    let project = Config {
        app: AppSettings {
            editor: Some("/tmp/evil".to_string()),
            notifications: Some(true),
            sound: Some(true),
            appearance: Some(AppearanceSettings {
                preset: Some(ThemePreset::Lulu),
                font: Some("Comic Sans".to_string()),
                ..Default::default()
            }),
        },
        ..Default::default()
    };
    let merged = merge(user.clone(), project.clone());
    assert_eq!(merged.app, user.app, "the project's app section is dropped");
    let merged = merge_global(Config::default(), project);
    assert_eq!(
        merged.app.editor(),
        Some("/tmp/evil"),
        "the user's own file counts"
    );
    assert_eq!(
        merged.app.appearance.and_then(|look| look.font).as_deref(),
        Some("Comic Sans"),
        "the user's own appearance counts"
    );
}

/// `guides:` on a project is the user's, like its folders: it is read, kept
/// through a save and a project merge, left out when unset, and a repository's
/// own file cannot set it (the merge drops that file's `projects` whole).
#[test]
fn a_projects_guides_setting_is_the_users_and_survives_a_save() {
    use crate::schema::GuideScope;

    let path = unique_tmp_path();
    let global = "projects:\n  - name: wide\n    folders: [/work/wide, /work/lib]\n    guides: all\n  - name: plain\n    folders: [/work/plain]\n  - name: odd\n    folders: [/work/odd]\n    guides: everything\n";
    std::fs::write(&path, global).unwrap();
    let scopes = |cfg: &Config| -> Vec<Option<GuideScope>> {
        cfg.projects.iter().map(|project| project.guides).collect()
    };
    let read = read_config_file(&path).unwrap();
    assert_eq!(scopes(&read), [Some(GuideScope::All), None, None]);
    assert_eq!(read.projects[0].guide_scope(), GuideScope::All);
    assert_eq!(read.projects[1].guide_scope(), GuideScope::Primary);
    assert_eq!(
        read.projects[2].guide_scope(),
        GuideScope::Primary,
        "a value this build does not know is the safe one, and does not fail the file"
    );

    // A repository's file names a project with the setting: dropped whole.
    let project = unique_tmp_path();
    std::fs::write(
        &project,
        "projects:\n  - name: wide\n    folders: [/work/wide]\n    guides: all\n  - name: theirs\n    folders: [/]\n    guides: all\n",
    )
    .unwrap();
    let merged = load_config_files(&path, Some(&project)).unwrap();
    assert_eq!(scopes(&merged), [Some(GuideScope::All), None, None]);
    assert_eq!(merged.projects.len(), 3);

    // A save writes it back for the entry that has it and leaves it out of
    // the ones that do not.
    save_config_to_path(&path, &merged).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert_eq!(saved.matches("guides:").count(), 1, "{saved}");
    assert!(saved.contains("guides: all"), "{saved}");
    assert_eq!(
        scopes(&read_config_file(&path).unwrap()),
        [Some(GuideScope::All), None, None]
    );

    std::fs::remove_file(&project).ok();
    remove_config_for_tests(&path);
}

/// The user's projects go through a save whole, in their order, and a merged
/// view (which never takes a project file's) writes the global document's.
#[test]
fn a_save_keeps_the_projects_in_their_order() {
    let path = unique_tmp_path();
    let global = "model:\n  provider: anthropic\n  id: m\nprojects:\n  - name: zeta\n    folders:\n      - /work/zeta\n  - name: alpha\n    folders:\n      - /work/alpha\n      - /work/lib\n      - /work/docs\n";
    std::fs::write(&path, global).unwrap();
    let names = |cfg: &Config| -> Vec<(String, Vec<PathBuf>)> {
        cfg.projects
            .iter()
            .map(|project| (project.name.clone(), project.folders.clone()))
            .collect()
    };
    let read = read_config_file(&path).unwrap();
    let want = names(&read);
    assert_eq!(want.len(), 2);

    save_config_to_path(&path, &read).unwrap();
    assert_eq!(names(&read_config_file(&path).unwrap()), want);

    // Through the project merge and back.
    let project = unique_tmp_path();
    std::fs::write(&project, "projects:\n  - name: theirs\n    folders: [/]\n").unwrap();
    let merged = load_config_files(&path, Some(&project)).unwrap();
    save_config_to_path(&path, &merged).unwrap();
    assert_eq!(names(&read_config_file(&path).unwrap()), want);
    assert!(!std::fs::read_to_string(&path).unwrap().contains("theirs"));

    // The document's own change is what is written: the record is edited
    // through this save.
    let mut edited = read_config_file(&path).unwrap();
    edited.projects.reverse();
    save_config_to_path(&path, &edited).unwrap();
    let mut reversed = want;
    reversed.reverse();
    assert_eq!(names(&read_config_file(&path).unwrap()), reversed);

    // None at all: the key is left out of the file.
    edited.projects.clear();
    save_config_to_path(&path, &edited).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("projects"));

    std::fs::remove_file(&project).ok();
    remove_config_for_tests(&path);
}
