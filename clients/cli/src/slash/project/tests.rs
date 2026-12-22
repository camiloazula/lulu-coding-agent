use std::sync::Arc;

use super::*;
use crate::turn::TurnBlock;

/// An app that works in `folders` (the first is where it runs), whose config
/// writer is aimed at `file` instead of the user's own.
fn app_in(folders: &[&Path], file: &Path) -> App {
    let mut app = App::new_with_workspace_dirs(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
        folders.iter().map(|folder| folder.to_path_buf()).collect(),
    );
    app.settings.config_writer = agent::config_writer::ConfigWriter::new(file.to_path_buf());
    app
}

/// The notices and errors said so far: `(is_error, text)`.
fn said(app: &App) -> Vec<(bool, String)> {
    app.conversation
        .transcript
        .pending_blocks
        .iter()
        .filter_map(|block| match block {
            TurnBlock::System { text } => Some((false, text.clone())),
            TurnBlock::Error { text } => Some((true, text.clone())),
            _ => None,
        })
        .collect()
}

fn last(app: &App) -> (bool, String) {
    said(app).pop().expect("something was said")
}

/// What the user's config file holds once the writer has written it.
fn saved(app: &App, file: &Path) -> agent::Config {
    app.settings.config_writer.flush().unwrap();
    agent::config::load_config_files(file, None).unwrap()
}

#[test]
fn project_alone_says_an_implicit_project_is_its_folder_alone() {
    let home = tempfile::tempdir().unwrap();
    let app_dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&[app_dir.path()], &home.path().join("config.yaml"));

    project(&mut app, "");

    let (error, text) = last(&app);
    assert!(!error);
    assert!(
        text.contains("this folder alone; nothing is saved for it"),
        "{text}"
    );
    assert!(text.contains("Source folders: none"), "{text}");
}

#[test]
fn add_saves_a_record_to_the_users_config_only_and_says_to_restart() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("config.yaml");
    let (app_dir, lib) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut app = app_in(&[app_dir.path()], &file);

    project(&mut app, &format!("add {}", lib.path().display()));

    let (error, text) = last(&app);
    assert!(!error, "{text}");
    assert!(text.ends_with("Restart lulu to use its folders."), "{text}");
    let projects = saved(&app, &file).projects;
    assert_eq!(projects.len(), 1);
    assert_eq!(
        projects[0].folders,
        [
            app_dir.path().to_path_buf(),
            dunce::canonicalize(lib.path()).unwrap()
        ]
    );
    // The in-memory configs hold it too, and the repository's file is not made.
    assert_eq!(app.settings.global_config.projects, projects);
    assert_eq!(app.settings.config.projects, projects);
    assert!(!app_dir.path().join(".lulu/config.yaml").exists());
    assert!(!lib.path().join(".lulu/config.yaml").exists());

    // `/project` now shows the saved folders and, differing, those in effect.
    project(&mut app, "");
    let (_, shown) = last(&app);
    // Under the home folder, as a temporary folder is on Windows, it shows
    // `~`.
    let source = agent::present::folder(
        &dunce::canonicalize(lib.path()).unwrap(),
        std::env::home_dir().as_deref(),
    );
    assert!(
        shown.contains(&format!("Source folders: {source}")),
        "{shown}"
    );
    assert!(shown.contains("In effect in this session:"), "{shown}");
    assert!(
        shown.contains("Restart lulu to use the saved folders."),
        "{shown}"
    );
}

/// The app (or an edit by hand) may have changed the user's projects since the
/// session read them: a save writes `projects` whole, so it is built on the
/// file's list, never on the one held.
#[test]
fn a_save_keeps_what_another_process_wrote_to_the_projects_meanwhile() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("config.yaml");
    let (app_dir, lib) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let other = tempfile::tempdir().unwrap();
    // The session started with no projects at all.
    let mut app = app_in(&[app_dir.path()], &file);
    assert!(app.settings.global_config.projects.is_empty());
    // Then the app saved a project of another folder to the same file.
    std::fs::write(
        &file,
        format!(
            "projects:\n  - name: elsewhere\n    folders: ['{}']\n",
            other.path().display()
        ),
    )
    .unwrap();

    project(&mut app, &format!("add {}", lib.path().display()));

    let (error, text) = last(&app);
    assert!(!error, "{text}");
    let projects = saved(&app, &file).projects;
    let names: Vec<&str> = projects
        .iter()
        .map(|listed_project| listed_project.name.as_str())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(
        names.contains(&"elsewhere"),
        "the app's edit stays: {names:?}"
    );
    let mine = projects
        .iter()
        .find(|listed_project| listed_project.folders[0] == app_dir.path())
        .expect("this folder's record");
    assert_eq!(mine.folders[1], dunce::canonicalize(lib.path()).unwrap());
}

#[test]
fn a_refusal_is_said_in_the_sdks_words_and_nothing_is_written() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("config.yaml");
    let (app_dir, lib) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let nested = lib.path().join("src");
    std::fs::create_dir(&nested).unwrap();
    let mut app = app_in(&[app_dir.path()], &file);
    project(&mut app, &format!("add {}", lib.path().display()));
    let before = app.settings.global_config.projects.clone();
    let writes = app.settings.config_writer.saves();

    for (typed, expected) in [
        ("add lib".to_string(), "lib is not an absolute path"),
        (
            format!("add {}/missing", home.path().display()),
            "is not a folder",
        ),
        (
            format!("add {}", app_dir.path().display()),
            "is the primary folder, which is not a source as well",
        ),
        (format!("add {}", lib.path().display()), "is listed twice"),
        (
            format!("add {}", nested.display()),
            "which the project lists too",
        ),
        (
            format!("remove {}", home.path().display()),
            "is not a source folder of this project",
        ),
        (
            format!("remove {}", app_dir.path().display()),
            "which stays with the project",
        ),
        ("frobnicate".to_string(), "Usage: /project"),
        ("add".to_string(), "Usage: /project"),
    ] {
        project(&mut app, &typed);
        let (error, text) = last(&app);
        assert!(error, "{typed}: {text}");
        assert!(text.contains(expected), "{typed}: {text}");
    }
    assert_eq!(app.settings.global_config.projects, before);
    assert_eq!(app.settings.config_writer.saves(), writes);
}

#[test]
fn remove_keeps_the_project_and_its_other_folders() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("config.yaml");
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut app = app_in(&[dirs[0].path()], &file);
    for dir in &dirs[1..] {
        project(&mut app, &format!("add {}", dir.path().display()));
    }

    project(&mut app, &format!("remove {}", dirs[1].path().display()));

    let (error, text) = last(&app);
    assert!(!error, "{text}");
    let projects = saved(&app, &file).projects;
    assert_eq!(projects.len(), 1, "the project stays");
    assert_eq!(
        projects[0].folders,
        [
            dirs[0].path().to_path_buf(),
            dunce::canonicalize(dirs[2].path()).unwrap()
        ]
    );
}

#[test]
fn new_in_a_worktree_makes_the_owning_primary_the_projects_primary() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("config.yaml");
    let primary = tempfile::tempdir().unwrap();
    let tree = primary.path().join(".lulu/worktrees/3fa2c1d0");
    std::fs::create_dir_all(&tree).unwrap();
    let mut app = app_in(&[&tree], &file);

    project(&mut app, "new My project");

    let (error, text) = last(&app);
    assert!(!error, "{text}");
    assert!(text.starts_with("Saved project \"My project\"."), "{text}");
    let projects = saved(&app, &file).projects;
    assert_eq!(projects[0].name, "My project");
    assert_eq!(projects[0].folders, [primary.path().to_path_buf()]);

    project(&mut app, "new Again");
    let (error, text) = last(&app);
    assert!(error, "{text}");
    assert!(
        text.contains("is already the primary folder of project"),
        "{text}"
    );
}

#[test]
fn a_leading_tilde_is_the_home_folder() {
    let home = Path::new(if cfg!(windows) {
        r"C:\Users\me"
    } else {
        "/home/me"
    });
    let lib = home.join("lib").display().to_string();
    assert_eq!(
        with_home(ProjectRequest::Add("~/lib".to_string()), Some(home)),
        ProjectRequest::Add(lib.clone())
    );
    // More separators after the `~` are the same folder, not one at the top.
    assert_eq!(
        with_home(ProjectRequest::Add("~//lib".to_string()), Some(home)),
        ProjectRequest::Add(lib.clone())
    );
    // A `\` after the `~` separates on Windows and is a name's character
    // elsewhere.
    let typed = r"~\lib".to_string();
    assert_eq!(
        with_home(ProjectRequest::Add(typed.clone()), Some(home)),
        ProjectRequest::Add(if cfg!(windows) { lib } else { typed })
    );
    assert_eq!(
        with_home(ProjectRequest::Remove("~".to_string()), Some(home)),
        ProjectRequest::Remove(home.display().to_string())
    );
    for untouched in ["~lib", "lib/~", "/a/~/b"] {
        assert_eq!(
            with_home(ProjectRequest::Add(untouched.to_string()), Some(home)),
            ProjectRequest::Add(untouched.to_string())
        );
    }
    assert_eq!(
        with_home(ProjectRequest::Add("~/lib".to_string()), None),
        ProjectRequest::Add("~/lib".to_string())
    );
    assert_eq!(
        with_home(ProjectRequest::New("~/x".to_string()), Some(home)),
        ProjectRequest::New("~/x".to_string())
    );
}
