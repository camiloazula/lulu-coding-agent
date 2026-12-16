//! The window's config saver: a change in both documents and the file, and projects.

use super::*;

fn saver(path: &std::path::Path) -> Saver {
    Saver::new(
        Config::default(),
        Config::default(),
        ConfigWriter::new(path.to_path_buf()),
    )
}

#[test]
fn a_change_reaches_both_documents_and_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    let saver = saver(&path);
    let changed = saver.change(|cfg| cfg.model = Some("openai:nemotron".parse().unwrap()));
    assert_eq!(
        changed.model.as_ref().map(ToString::to_string).as_deref(),
        Some("openai:nemotron")
    );
    assert_eq!(saver.config().model, changed.model);
    saver.flush().unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("nemotron"), "{written}");
}

#[test]
fn a_project_is_saved_to_the_file_and_a_refused_one_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    let saver = saver(&path).reading(path.clone());
    let refused = saver.save_project(&agent::config::ProjectConfig {
        name: "  ".to_string(),
        folders: vec![dir.path().to_path_buf()],
        guides: None,
    });
    assert_eq!(
        refused.map(|_| ()),
        Err(ProjectSave::Refused(agent::project::ProjectError::NoName))
    );
    assert!(saver.global().projects.is_empty(), "nothing changed");
    let project = agent::config::ProjectConfig {
        name: "lulu".to_string(),
        folders: vec![dir.path().to_path_buf()],
        guides: None,
    };
    let global = saver.save_project(&project).unwrap();
    assert_eq!(global.projects, std::slice::from_ref(&project));
    assert_eq!(saver.global().projects, std::slice::from_ref(&project));
    assert_eq!(saver.config().projects, [project]);
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        written.contains("projects:") && written.contains("lulu"),
        "written by the save itself: {written}"
    );
}

/// The window holds the list it read; a project taken out of the file by
/// hand meanwhile stays out after the next save, and both documents take
/// the file's list.
#[test]
fn a_save_reads_the_files_projects_so_one_removed_by_hand_stays_removed() {
    let dir = tempfile::tempdir().unwrap();
    let (folder_a, folder_b) = (dir.path().join("a"), dir.path().join("b"));
    std::fs::create_dir_all(&folder_a).unwrap();
    std::fs::create_dir_all(&folder_b).unwrap();
    let path = dir.path().join("config.yaml");
    let saver = saver(&path).reading(path.clone());
    let project = |name: &str, folder: &std::path::Path| agent::config::ProjectConfig {
        name: name.to_string(),
        folders: vec![folder.to_path_buf()],
        guides: None,
    };
    saver.save_project(&project("first", &folder_a)).unwrap();
    // The person takes it out of the file by hand while the app runs.
    std::fs::write(&path, "projects: []\n").unwrap();
    assert_eq!(
        saver.global().projects.len(),
        1,
        "the window still holds it"
    );
    let global = saver.save_project(&project("second", &folder_b)).unwrap();
    assert_eq!(
        global.projects,
        [project("second", &folder_b)],
        "not brought back"
    );
    assert_eq!(saver.config().projects, [project("second", &folder_b)]);
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(!written.contains("first"), "{written}");
    assert!(written.contains("second"), "{written}");
}

#[test]
fn a_second_change_builds_on_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    let saver = saver(&path);
    saver.change(|cfg| cfg.model = Some("openai:a".parse().unwrap()));
    let second = saver.change(|cfg| cfg.set_profile(agent::config::Profile::Off));
    assert_eq!(second.model.as_ref().unwrap().id, "a");
    assert_eq!(second.profile(), agent::config::Profile::Off);
    saver.flush().unwrap();
}
