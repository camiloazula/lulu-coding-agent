use config::GuideScope;

use super::*;

/// Folders on disk, under one temporary root that goes when the test ends.
struct Folders(tempfile::TempDir);

impl Folders {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn at(&self, name: &str) -> PathBuf {
        let folder = self.0.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        // As the file system names it: a typed path is placed that way.
        dunce::canonicalize(&folder).unwrap()
    }
}

fn entry(name: &str, folders: &[&Path]) -> ProjectConfig {
    ProjectConfig {
        name: name.to_string(),
        folders: folders.iter().map(|folder| folder.to_path_buf()).collect(),
        guides: None,
    }
}

fn config(projects: Vec<ProjectConfig>) -> Config {
    Config {
        projects,
        ..Config::default()
    }
}

fn show(cfg: &mut Config, cwd: &Path, in_effect: &[PathBuf]) -> String {
    match run(cfg, cwd, in_effect, None, ProjectRequest::Show) {
        ProjectAnswer::Show(words) => words,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_forms_are_parsed_and_anything_else_says_the_usage() {
    assert_eq!(ProjectRequest::parse(""), Ok(ProjectRequest::Show));
    assert_eq!(ProjectRequest::parse("  show "), Ok(ProjectRequest::Show));
    assert_eq!(
        ProjectRequest::parse("add /work/my lib"),
        Ok(ProjectRequest::Add("/work/my lib".to_string()))
    );
    assert_eq!(
        ProjectRequest::parse("REMOVE   /work/lib"),
        Ok(ProjectRequest::Remove("/work/lib".to_string()))
    );
    assert_eq!(
        ProjectRequest::parse("new My project"),
        Ok(ProjectRequest::New("My project".to_string()))
    );
    for bad in ["add", "remove", "new", "frob x", "show x"] {
        assert_eq!(
            ProjectRequest::parse(bad).unwrap_err().to_string(),
            present::PROJECT_USAGE,
            "{bad}"
        );
    }
}

#[test]
fn an_implicit_project_is_shown_as_its_folder_alone() {
    let dirs = Folders::new();
    let app = dirs.at("app");
    let mut cfg = config(Vec::new());
    let words = show(&mut cfg, &app, std::slice::from_ref(&app));
    assert!(words.starts_with("Project: app (this folder alone; nothing is saved for it)\n"));
    assert!(words.contains(&format!("Primary folder: {}", app.display())));
    assert!(words.contains("Source folders: none"));
    assert!(words.contains("/project new <name>"));
    assert!(!words.contains("In effect"), "{words}");
}

#[test]
fn a_defined_project_is_shown_with_its_sources_and_what_is_in_effect_when_that_differs() {
    let dirs = Folders::new();
    let (app, lib, docs) = (dirs.at("app"), dirs.at("lib"), dirs.at("docs"));
    let mut cfg = config(vec![entry("lulu", &[&app, &lib, &docs])]);

    let same = show(&mut cfg, &app, &[app.clone(), docs.clone(), lib.clone()]);
    assert_eq!(
        same,
        format!(
            "Project: lulu\nPrimary folder: {}\nSource folders: {}, {}",
            app.display(),
            lib.display(),
            docs.display()
        )
    );

    // The session started before the folders were saved.
    let stale = show(&mut cfg, &app, std::slice::from_ref(&app));
    assert!(stale.contains(&format!("In effect in this session: {}", app.display())));
    assert!(
        stale.ends_with("Restart lulu to use the saved folders."),
        "{stale}"
    );
}

#[test]
fn in_a_worktree_the_project_is_the_primarys_and_the_worktree_is_not_a_difference() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let tree = dirs.at("app/.lulu/worktrees/3fa2c1d0");
    let mut cfg = config(vec![entry("lulu", &[&app, &lib])]);

    let words = show(&mut cfg, &tree, &[tree.clone(), lib]);
    assert!(words.starts_with("Project: lulu\n"), "{words}");
    assert!(!words.contains("In effect"), "{words}");
}

#[test]
fn add_makes_a_record_of_an_implicit_project_and_adds_to_a_defined_one() {
    let dirs = Folders::new();
    let (app, lib, docs) = (dirs.at("app"), dirs.at("lib"), dirs.at("docs"));
    let mut cfg = config(Vec::new());

    let first = run(
        &mut cfg,
        &app,
        std::slice::from_ref(&app),
        None,
        ProjectRequest::Add(lib.display().to_string()),
    );
    assert_eq!(
        first,
        ProjectAnswer::Saved {
            words: "Saved project \"app\". Restart lulu to use its folders.".to_string()
        }
    );
    assert_eq!(cfg.projects, [entry("app", &[&app, &lib])]);

    run(
        &mut cfg,
        &app,
        &[],
        None,
        ProjectRequest::Add(docs.display().to_string()),
    );
    assert_eq!(cfg.projects, [entry("app", &[&app, &lib, &docs])]);
}

#[test]
fn add_is_refused_in_the_sdks_words_and_changes_nothing() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let inner = dirs.at("lib/src");
    let mut cfg = config(vec![entry("lulu", &[&app, &lib])]);
    let before = cfg.projects.clone();
    let gone = dirs.0.path().join("gone");

    let refusal = |cfg: &mut Config, path: &str| match run(
        cfg,
        &app,
        &[],
        None,
        ProjectRequest::Add(path.to_string()),
    ) {
        ProjectAnswer::Refused(words) => words,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        refusal(&mut cfg, "lib"),
        "The project is not saved: lib is not an absolute path."
    );
    assert!(refusal(&mut cfg, &gone.display().to_string()).contains("is not a folder"));
    assert_eq!(
        refusal(&mut cfg, &app.display().to_string()),
        format!(
            "The project is not saved: {} is the primary folder, which is not a source as well.",
            app.display()
        )
    );
    assert_eq!(
        refusal(&mut cfg, &lib.display().to_string()),
        format!(
            "The project is not saved: {} is listed twice.",
            lib.display()
        )
    );
    assert_eq!(
        refusal(&mut cfg, &inner.display().to_string()),
        format!(
            "The project is not saved: {} is inside {}, which the project lists too.",
            inner.display(),
            lib.display()
        )
    );
    assert_eq!(cfg.projects, before);
}

#[test]
fn remove_keeps_the_project_and_its_other_folders() {
    let dirs = Folders::new();
    let (app, lib, docs) = (dirs.at("app"), dirs.at("lib"), dirs.at("docs"));
    let mut cfg = config(vec![entry("lulu", &[&app, &lib, &docs])]);

    let outcome = run(
        &mut cfg,
        &app,
        &[],
        None,
        ProjectRequest::Remove(dunce::canonicalize(&lib).unwrap().display().to_string()),
    );
    assert!(
        matches!(outcome, ProjectAnswer::Saved { .. }),
        "{outcome:?}"
    );
    assert_eq!(cfg.projects, [entry("lulu", &[&app, &docs])]);

    run(
        &mut cfg,
        &app,
        &[],
        None,
        ProjectRequest::Remove(docs.display().to_string()),
    );
    assert_eq!(
        cfg.projects,
        [entry("lulu", &[&app])],
        "the project stays with its primary alone"
    );
}

#[test]
fn remove_refuses_the_primary_a_folder_that_is_no_source_and_a_relative_path() {
    let dirs = Folders::new();
    let (app, lib, other) = (dirs.at("app"), dirs.at("lib"), dirs.at("other"));
    let mut cfg = config(vec![entry("lulu", &[&app, &lib])]);
    let before = cfg.projects.clone();

    let refusal = |cfg: &mut Config, path: &str| match run(
        cfg,
        &app,
        &[],
        None,
        ProjectRequest::Remove(path.to_string()),
    ) {
        ProjectAnswer::Refused(words) => words,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        refusal(&mut cfg, &app.display().to_string()),
        format!(
            "The project is not saved: {} is the primary folder, which stays with the project.",
            app.display()
        )
    );
    assert_eq!(
        refusal(&mut cfg, &other.display().to_string()),
        format!(
            "The project is not saved: {} is not a source folder of this project.",
            other.display()
        )
    );
    assert_eq!(
        refusal(&mut cfg, "lib"),
        "The project is not saved: lib is not an absolute path."
    );
    assert_eq!(cfg.projects, before);

    // An implicit project has no source to remove.
    let mut none = config(Vec::new());
    let outcome = run(
        &mut none,
        &app,
        &[],
        None,
        ProjectRequest::Remove(lib.display().to_string()),
    );
    assert!(matches!(outcome, ProjectAnswer::Refused(_)), "{outcome:?}");
    assert!(none.projects.is_empty());
}

#[test]
fn new_makes_the_folder_the_primary_of_a_named_project_once() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let mut cfg = config(vec![entry("lib project", &[&lib])]);

    let outcome = run(
        &mut cfg,
        &app,
        &[],
        None,
        ProjectRequest::New("  My app ".to_string()),
    );
    assert_eq!(
        outcome,
        ProjectAnswer::Saved {
            words: "Saved project \"My app\". Restart lulu to use its folders.".to_string()
        }
    );
    assert_eq!(
        cfg.projects,
        [entry("lib project", &[&lib]), entry("My app", &[&app])]
    );

    // The folder already has a project: nothing is made.
    let again = run(
        &mut cfg,
        &app,
        &[],
        None,
        ProjectRequest::New("Other".to_string()),
    );
    assert_eq!(
        again,
        ProjectAnswer::Refused(format!(
            "The project is not saved: {} is already the primary folder of project \"My app\".",
            app.display()
        ))
    );
    assert_eq!(cfg.projects.len(), 2);

    // A name with nothing in it is no name.
    let blank = run(
        &mut config(Vec::new()),
        &app,
        &[],
        None,
        ProjectRequest::New(" ".to_string()),
    );
    assert_eq!(
        blank,
        ProjectAnswer::Refused("The project is not saved: it has no name.".to_string())
    );
}

/// In a worktree of the primary, `new` makes the project of the owning
/// primary, not of the worktree's folder, and `add` extends it.
#[test]
fn in_a_worktree_new_and_add_use_the_owning_primary() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let tree = dirs.at("app/.lulu/worktrees/3fa2c1d0");
    let mut cfg = config(Vec::new());

    run(
        &mut cfg,
        &tree,
        &[],
        None,
        ProjectRequest::New("lulu".to_string()),
    );
    assert_eq!(cfg.projects, [entry("lulu", &[&app])]);

    run(
        &mut cfg,
        &tree,
        &[],
        None,
        ProjectRequest::Add(lib.display().to_string()),
    );
    assert_eq!(cfg.projects, [entry("lulu", &[&app, &lib])]);

    // The same, for a project that is only implicit so far.
    let mut cfg = config(Vec::new());
    run(
        &mut cfg,
        &tree,
        &[],
        None,
        ProjectRequest::Add(lib.display().to_string()),
    );
    assert_eq!(cfg.projects, [entry("app", &[&app, &lib])]);
}

/// `/project add` and `remove` carry a name and folders: the `guides:` scope
/// the file has for the project is not theirs to drop.
#[test]
fn add_and_remove_keep_the_guide_scope_of_the_record() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let mut wide = entry("app", &[&app]);
    wide.guides = Some(GuideScope::All);
    let mut cfg = config(vec![wide]);

    run(
        &mut cfg,
        &app,
        &[],
        None,
        ProjectRequest::Add(lib.display().to_string()),
    );
    assert_eq!(cfg.projects[0].folders, [app.clone(), lib.clone()]);
    assert_eq!(cfg.projects[0].guides, Some(GuideScope::All));

    run(
        &mut cfg,
        &app,
        &[],
        None,
        ProjectRequest::Remove(lib.display().to_string()),
    );
    assert_eq!(cfg.projects[0].folders, [app]);
    assert_eq!(cfg.projects[0].guides, Some(GuideScope::All));
}

/// A path as a person types or pastes it: quoted, with a trailing `/`, or with
/// `..` in it, is the folder, and the record holds the folder.
#[test]
fn a_typed_path_is_tidied_to_the_folder_it_names() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let _ = dirs.at("lib/src");
    for typed in [
        format!("\"{}\"", lib.display()),
        format!("'{}'", lib.display()),
        format!("{}/", lib.display()),
        format!("{}/src/..", lib.display()),
        format!("{}/../lib/.", app.display()),
    ] {
        let mut cfg = config(Vec::new());
        let outcome = run(
            &mut cfg,
            &app,
            &[],
            None,
            ProjectRequest::Add(typed.clone()),
        );
        assert!(
            matches!(outcome, ProjectAnswer::Saved { .. }),
            "{typed}: {outcome:?}"
        );
        assert_eq!(cfg.projects, [entry("app", &[&app, &lib])], "{typed}");
        // And it is removed by any of the spellings.
        let gone = run(
            &mut cfg,
            &app,
            &[],
            None,
            ProjectRequest::Remove(typed.clone()),
        );
        assert!(
            matches!(gone, ProjectAnswer::Saved { .. }),
            "{typed}: {gone:?}"
        );
        assert_eq!(cfg.projects, [entry("app", &[&app])], "{typed}");
    }
    // A relative path is still refused, not placed.
    let mut cfg = config(Vec::new());
    let outcome = run(
        &mut cfg,
        &app,
        &[],
        None,
        ProjectRequest::Add("lib/".to_string()),
    );
    assert!(matches!(outcome, ProjectAnswer::Refused(_)), "{outcome:?}");
}
