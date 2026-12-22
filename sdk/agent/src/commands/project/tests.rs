use super::*;

/// Folders on disk, under one temporary root that goes when the test ends.
struct Folders(tempfile::TempDir);

impl Folders {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    /// The folder `name` under the root, made if it is not there.
    fn at(&self, name: &str) -> PathBuf {
        let folder = self.0.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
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

#[test]
fn a_primary_finds_its_project() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let cfg = config(vec![entry("app", &[&app, &lib])]);

    let project = Project::find(&cfg, &app);
    assert_eq!(
        project,
        Project {
            name: "app".to_string(),
            folders: vec![app.clone(), lib],
            defined: true,
            guides: GuideScope::Primary,
        }
    );
    // Spelled as the file system names it (`/private/var/...` on macOS) or
    // with a `.` in it, it is the same folder.
    let canonical = dunce::canonicalize(&app).unwrap();
    assert!(Project::find(&cfg, &canonical).defined);
    assert!(Project::find(&cfg, &app.join(".")).defined);
}

#[test]
fn a_worktree_of_the_primary_finds_its_project() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let tree = dirs.at("app/.lulu/worktrees/3fa2c1d0");
    let cfg = config(vec![entry("app", &[&app, &lib])]);

    let project = Project::find(&cfg, &tree);
    assert!(project.defined);
    assert_eq!(project.name, "app");
    assert_eq!(project.folders, [app, lib]);
}

#[test]
fn a_folder_inside_a_primary_or_its_worktree_finds_nothing() {
    let dirs = Folders::new();
    let app = dirs.at("app");
    let src = dirs.at("app/src");
    let in_tree = dirs.at("app/.lulu/worktrees/3fa2c1d0/src");
    let cfg = config(vec![entry("app", &[&app])]);

    for folder in [src, in_tree] {
        let project = Project::find(&cfg, &folder);
        assert!(!project.defined, "{}", folder.display());
        assert_eq!(project.folders, [folder]);
    }
}

#[test]
fn another_projects_source_finds_nothing() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let cfg = config(vec![entry("app", &[&app, &lib])]);

    let project = Project::find(&cfg, &lib);
    assert_eq!(
        project,
        Project {
            name: "lib".to_string(),
            folders: vec![lib],
            defined: false,
            guides: GuideScope::Primary,
        }
    );
}

#[test]
fn a_folder_with_no_project_is_its_own_implicit_one() {
    let cfg = Config::default();
    let project = Project::find(&cfg, Path::new("/work/lulu-coding-agent"));
    assert_eq!(
        project,
        Project {
            name: "lulu-coding-agent".to_string(),
            folders: vec![PathBuf::from("/work/lulu-coding-agent")],
            defined: false,
            guides: GuideScope::Primary,
        }
    );
    // A folder with no name of its own is named by its whole path.
    assert_eq!(Project::find(&cfg, Path::new("/")).name, "/");
}

#[test]
fn the_sources_start_where_the_session_runs() {
    let dirs = Folders::new();
    let (app, lib, docs) = (dirs.at("app"), dirs.at("lib"), dirs.at("docs"));
    let tree = dirs.at("app/.lulu/worktrees/3fa2c1d0");
    let project = Project::find(&config(vec![entry("app", &[&app, &lib, &docs])]), &app);

    assert_eq!(
        project.sources(&app),
        [app.clone(), lib.clone(), docs.clone()]
    );
    // In a worktree the worktree stands in for the primary, which is left out.
    assert_eq!(project.sources(&tree), [tree, lib.clone(), docs]);
    // An implicit project is its folder alone.
    let alone = Project::find(&Config::default(), &lib);
    assert_eq!(alone.sources(&lib), [lib]);
}

#[test]
fn a_folder_listed_twice_is_a_source_once() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let lib_again = dunce::canonicalize(&lib).unwrap();
    let app_again = app.join(".");
    let cfg = config(vec![entry(
        "app",
        &[&app, &lib, &lib_again, &app_again, &lib],
    )]);
    let project = Project::find(&cfg, &app);

    assert_eq!(project.sources(&app), [app, lib]);
}

#[test]
fn every_unusable_entry_is_named_with_why_and_skipped() {
    let dirs = Folders::new();
    let (app, lib, other) = (dirs.at("app"), dirs.at("lib"), dirs.at("other"));
    let cfg = config(vec![
        entry("app", &[&app, &lib]),
        entry("", &[&other]),
        entry("  ", &[&other]),
        entry("empty", &[]),
        entry("relative", &[&other, Path::new("lib")]),
        entry("again", &[&app.join(".")]),
        // A primary that is another project's source is a project of its own.
        entry("lib", &[&lib]),
    ]);
    let app_shown = app.join(".").display().to_string();
    assert_eq!(
        unusable(&cfg),
        [
            "Project number 2 in your config is skipped: it has no name.".to_string(),
            "Project number 3 in your config is skipped: it has no name.".to_string(),
            "Project \"empty\" in your config is skipped: it has no folders.".to_string(),
            "Project \"relative\" in your config is skipped: lib is not an absolute path."
                .to_string(),
            format!(
                "Project \"again\" in your config is skipped: {app_shown} is already the \
                 primary folder of project \"app\"."
            ),
        ]
    );
    assert!(
        !Project::find(&cfg, &other).defined,
        "skipped entries find nothing"
    );
    assert_eq!(
        Project::find(&cfg, &app).name,
        "app",
        "the first entry keeps it"
    );
    assert_eq!(Project::find(&cfg, &lib).name, "lib");
    assert!(unusable(&config(vec![entry("app", &[&app])])).is_empty());
}

/// A record written by hand (or before `set` looked) whose folders overlap is
/// skipped with a notice, as `set` refuses it, so no folder is searched twice.
#[test]
fn an_entry_with_overlapping_folders_is_skipped_and_named() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let nested = dirs.at("lib/vendor");
    let cfg = config(vec![
        entry("nested", &[&app, &lib, &nested]),
        // Listed twice is not nested: it is a source once.
        entry("twice", &[&app, &lib, &lib]),
        entry("fine", &[&lib]),
    ]);
    let notices = unusable(&cfg);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].contains("Project \"nested\" in your config is skipped")
            && notices[0].contains("is inside"),
        "{notices:?}"
    );
    // The nested one finds nothing: the next entry with its primary is the
    // project; the one listing a folder twice is one with it once.
    assert_eq!(Project::find(&cfg, &app).name, "twice");
    assert_eq!(
        Project::find(&cfg, &app).sources(&app),
        [app.clone(), lib.clone()]
    );
    assert_eq!(Project::find(&cfg, &lib).name, "fine");
}

#[test]
fn a_skipped_entry_leaves_its_primary_to_the_next() {
    let dirs = Folders::new();
    let app = dirs.at("app");
    let cfg = config(vec![entry("", &[&app]), entry("app", &[&app])]);

    assert_eq!(unusable(&cfg).len(), 1);
    assert_eq!(Project::find(&cfg, &app).name, "app");
}

#[test]
fn set_adds_or_replaces_the_entry_with_the_same_primary() {
    let dirs = Folders::new();
    let (app, lib, docs) = (dirs.at("app"), dirs.at("lib"), dirs.at("docs"));
    let mut cfg = config(vec![entry("app", &[&app]), entry("docs", &[&docs])]);

    set(&mut cfg, entry(" renamed ", &[&app.join("."), &lib])).unwrap();
    assert_eq!(
        cfg.projects,
        [
            entry("renamed", &[&app.join("."), &lib]),
            entry("docs", &[&docs])
        ],
        "replaced in its place, the name trimmed"
    );

    // A primary another project lists as a source is allowed.
    set(&mut cfg, entry("lib", &[&lib])).unwrap();
    assert_eq!(cfg.projects.len(), 3);
    assert_eq!(cfg.projects[2], entry("lib", &[&lib]));
}

#[test]
fn set_refuses_what_unusable_would_skip_and_changes_nothing() {
    let dirs = Folders::new();
    let app = dirs.at("app");
    let file = dirs.0.path().join("a-file");
    std::fs::write(&file, "").unwrap();
    let gone = dirs.0.path().join("gone");
    let mut cfg = config(vec![entry("app", &[&app])]);
    let before = cfg.projects.clone();

    let refusals = [
        (entry(" ", &[&app]), ProjectError::NoName),
        (entry("x", &[]), ProjectError::NoFolders),
        (
            entry("x", &[&app, Path::new("lib")]),
            ProjectError::RelativeFolder(PathBuf::from("lib")),
        ),
        (
            entry("x", &[&app, &file]),
            ProjectError::NotAFolder(file.clone()),
        ),
        (entry("x", &[&gone]), ProjectError::NotAFolder(gone.clone())),
    ];
    for (project, refusal) in refusals {
        assert_eq!(set(&mut cfg, project), Err(refusal));
        assert_eq!(cfg.projects, before);
    }

    // The same words as the notices at start.
    assert_eq!(
        ProjectError::NoName.to_string(),
        "The project is not saved: it has no name."
    );
    assert_eq!(
        ProjectError::NoFolders.to_string(),
        "The project is not saved: it has no folders."
    );
    assert_eq!(
        ProjectError::RelativeFolder(PathBuf::from("lib")).to_string(),
        "The project is not saved: lib is not an absolute path."
    );
    assert_eq!(
        ProjectError::NotAFolder(PathBuf::from("/work/a-file")).to_string(),
        "The project is not saved: /work/a-file is not a folder. A folder that is not there \
         today can be kept in projects: in your config.yaml."
    );
}

#[test]
fn remove_takes_the_project_of_a_primary_away() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let mut cfg = config(vec![
        entry("app", &[&app, &lib]),
        entry("lib", &[&lib]),
        entry("again", &[&app]),
    ]);

    // Every entry with that primary goes, so no skipped one takes its place.
    remove(&mut cfg, &dunce::canonicalize(&app).unwrap()).unwrap();
    assert_eq!(cfg.projects, [entry("lib", &[&lib])]);
    assert!(!Project::find(&cfg, &app).defined);

    // A folder no entry has as its primary: gone, or only a source.
    let docs = dirs.at("docs");
    set(&mut cfg, entry("lib", &[&lib, &docs])).unwrap();
    for folder in [&app, &docs] {
        let refused = remove(&mut cfg, folder);
        assert_eq!(refused, Err(ProjectError::NotFound(folder.clone())));
        assert_eq!(
            refused.unwrap_err().to_string(),
            format!("No project has {} as its primary folder.", folder.display())
        );
    }
    assert_eq!(cfg.projects, [entry("lib", &[&lib, &docs])]);
}

/// A half-written entry (no `folders`, no `name`, `folders:` with nothing
/// after it) is read as empty and skipped with its notice: the rest of the
/// file, its providers and model, still loads.
#[test]
fn a_half_written_entry_is_skipped_and_the_file_still_loads() {
    let dirs = Folders::new();
    let app = dirs.at("app");
    let file = dirs.0.path().join("config.yaml");
    std::fs::write(
        &file,
        format!(
            "model:\n  provider: local\n  id: m\nproviders:\n  local:\n    protocol: openai-compatible\n    base_url: http://localhost:1234/v1\nprojects:\n  - name: lulu\n  - folders:\n      - {}\n  - name: nulled\n    folders:\n  - name: app\n    folders: [{}]\n",
            app.display(),
            app.display()
        ),
    )
    .unwrap();

    let cfg = config::load_config_files(&file, None).unwrap();
    assert_eq!(cfg.provider_names().len(), 1);
    assert!(cfg.model.is_some());
    assert_eq!(cfg.projects.len(), 4);
    assert_eq!(
        unusable(&cfg),
        [
            "Project \"lulu\" in your config is skipped: it has no folders.",
            "Project number 2 in your config is skipped: it has no name.",
            "Project \"nulled\" in your config is skipped: it has no folders.",
        ]
    );
    assert_eq!(Project::find(&cfg, &app).name, "app");
}

#[test]
fn an_empty_folder_is_said_as_such() {
    let cfg = config(vec![entry("blank", &[Path::new("")])]);
    assert_eq!(
        unusable(&cfg),
        ["Project \"blank\" in your config is skipped: it lists an empty folder."]
    );
}

/// The primary listed again further down is not a source in a worktree of
/// it: a write there would reach the checkout the worktree keeps apart.
#[test]
fn in_a_worktree_the_primary_is_left_out_wherever_it_is_listed() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let tree = dirs.at("app/.lulu/worktrees/3fa2c1d0");
    let again = dunce::canonicalize(&app).unwrap();
    let cfg = config(vec![entry("app", &[&app, &lib, &again, &app])]);

    let project = Project::find(&cfg, &tree);
    assert_eq!(project.sources(&tree), [tree, lib.clone()]);
    assert_eq!(project.sources(&app), [app, lib]);
}

/// A worktree made from a worktree session belongs to the primary the first
/// was made from: it finds that project, and the primary is not a source.
#[test]
fn a_worktree_of_a_worktree_finds_the_primarys_project() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let inner = dirs.at("app/.lulu/worktrees/3fa2c1d0/.lulu/worktrees/9b0e44aa");
    let cfg = config(vec![entry("app", &[&app, &lib])]);

    let project = Project::find(&cfg, &inner);
    assert!(project.defined);
    assert_eq!(project.name, "app");
    assert_eq!(project.sources(&inner), [inner.clone(), lib]);
    // A folder inside it is still nothing.
    let below = dirs.at("app/.lulu/worktrees/3fa2c1d0/.lulu/worktrees/9b0e44aa/src");
    assert!(!Project::find(&cfg, &below).defined);
}

/// An entry whose primary is relative is never matched through the process's
/// working directory, and a relative folder finds no project.
#[test]
fn a_relative_primary_never_matches_through_the_working_directory() {
    // The tests run in the crate's folder, which has `src`.
    let relative = Path::new("src");
    let absolute = std::env::current_dir().unwrap().join("src");
    assert!(same_folder(relative, &absolute), "the premise of this test");
    let mut cfg = config(vec![entry("relative", &[relative])]);

    assert!(!Project::find(&cfg, &absolute).defined);
    assert_eq!(
        remove(&mut cfg, &absolute),
        Err(ProjectError::NotFound(absolute.clone()))
    );
    set(&mut cfg, entry("src", &[&absolute])).unwrap();
    assert_eq!(
        cfg.projects,
        [entry("relative", &[relative]), entry("src", &[&absolute])],
        "added, not put in the relative entry's place"
    );

    let cfg = config(vec![entry("src", &[&absolute])]);
    assert!(!Project::find(&cfg, relative).defined);
    let mut cfg = cfg;
    assert_eq!(
        remove(&mut cfg, relative),
        Err(ProjectError::NotFound(relative.to_path_buf()))
    );
    assert_eq!(cfg.projects.len(), 1);
}

/// Defining a project again takes the later duplicates of its primary away,
/// so none is said to be skipped at every start.
#[test]
fn set_drops_the_later_entries_with_the_same_primary() {
    let dirs = Folders::new();
    let (app, lib, docs) = (dirs.at("app"), dirs.at("lib"), dirs.at("docs"));
    let mut cfg = config(vec![
        entry("app", &[&app]),
        entry("docs", &[&docs]),
        entry("again", &[&app.join("."), &lib]),
        entry("", &[&app]),
    ]);
    assert_eq!(unusable(&cfg).len(), 2);

    set(&mut cfg, entry("app", &[&app, &lib])).unwrap();
    assert_eq!(
        cfg.projects,
        [entry("app", &[&app, &lib]), entry("docs", &[&docs])]
    );
    assert!(unusable(&cfg).is_empty());
}

#[test]
fn a_project_carries_its_guide_scope_and_an_implicit_one_has_the_primarys() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let mut wide = entry("app", &[&app, &lib]);
    wide.guides = Some(GuideScope::All);
    let cfg = config(vec![wide]);

    assert_eq!(Project::find(&cfg, &app).guides, GuideScope::All);
    // A worktree of the primary is the same project.
    let tree = dirs.at("app/.lulu/worktrees/3fa2c1d0");
    assert_eq!(Project::find(&cfg, &tree).guides, GuideScope::All);
    assert_eq!(Project::find(&cfg, &lib).guides, GuideScope::Primary);
    assert_eq!(
        Project::find(&Config::default(), &app).guides,
        GuideScope::Primary
    );
    // An entry that does not set it has the primary's.
    let plain = config(vec![entry("app", &[&app])]);
    assert_eq!(Project::find(&plain, &app).guides, GuideScope::Primary);
}

/// A save from the dialog or a command hands over a name and folders; the
/// `guides:` the file has is not theirs to drop.
#[test]
fn set_keeps_the_guide_scope_the_entry_had_and_takes_one_it_is_given() {
    let dirs = Folders::new();
    let (app, lib) = (dirs.at("app"), dirs.at("lib"));
    let mut wide = entry("app", &[&app]);
    wide.guides = Some(GuideScope::All);
    let mut cfg = config(vec![wide]);

    set(&mut cfg, entry("renamed", &[&app, &lib])).unwrap();
    assert_eq!(cfg.projects.len(), 1);
    assert_eq!(cfg.projects[0].name, "renamed");
    assert_eq!(cfg.projects[0].folders, [app.clone(), lib.clone()]);
    assert_eq!(cfg.projects[0].guides, Some(GuideScope::All), "kept");

    // One that is given its own: taken.
    let mut narrow = entry("renamed", &[&app, &lib]);
    narrow.guides = Some(GuideScope::Primary);
    set(&mut cfg, narrow).unwrap();
    assert_eq!(cfg.projects[0].guides, Some(GuideScope::Primary));

    // A new entry has what it carries.
    let mut fresh = entry("lib", &[&lib]);
    fresh.guides = Some(GuideScope::All);
    set(&mut cfg, fresh).unwrap();
    assert_eq!(cfg.projects[1].guides, Some(GuideScope::All));
}

/// Folders that overlap are refused in the SDK's words, with nothing
/// changed: the same folder twice (the primary again named as such), and a
/// folder inside another, either way round, however the file system spells
/// them.
#[test]
fn set_refuses_a_folder_twice_the_primary_as_a_source_and_nested_folders() {
    let dirs = Folders::new();
    let (app, lib, inner) = (dirs.at("app"), dirs.at("lib"), dirs.at("lib/vendor/deep"));
    let mut cfg = config(vec![entry("app", &[&app])]);
    let before = cfg.projects.clone();
    let spelled = dunce::canonicalize(&lib).unwrap();

    let refusals = [
        (
            entry("x", &[&app, &app.join(".")]),
            ProjectError::PrimaryAsSource(app.join(".")),
        ),
        (
            entry("x", &[&app, &lib, &spelled]),
            ProjectError::DuplicateFolder(spelled.clone()),
        ),
        (
            entry("x", &[&app, &lib, &inner]),
            ProjectError::NestedFolder {
                inner: inner.clone(),
                outer: lib.clone(),
            },
        ),
        (
            entry("x", &[&inner, &app, &lib]),
            ProjectError::NestedFolder {
                inner: inner.clone(),
                outer: lib.clone(),
            },
        ),
        (
            entry("x", &[&lib, &inner]),
            ProjectError::NestedFolder {
                inner: inner.clone(),
                outer: lib.clone(),
            },
        ),
    ];
    for (project, refusal) in refusals {
        assert_eq!(set(&mut cfg, project), Err(refusal));
        assert_eq!(cfg.projects, before);
    }

    // A folder whose name only starts like another's is no folder inside it.
    let libs = dirs.at("lib-extra");
    set(&mut cfg, entry("y", &[&app, &lib, &libs])).unwrap();

    assert_eq!(
        ProjectError::PrimaryAsSource(PathBuf::from("/w/app")).to_string(),
        "The project is not saved: /w/app is the primary folder, which is not a source as well."
    );
    assert_eq!(
        ProjectError::DuplicateFolder(PathBuf::from("/w/lib")).to_string(),
        "The project is not saved: /w/lib is listed twice."
    );
    assert_eq!(
        ProjectError::NestedFolder {
            inner: PathBuf::from("/w/lib/src"),
            outer: PathBuf::from("/w/lib"),
        }
        .to_string(),
        "The project is not saved: /w/lib/src is inside /w/lib, which the project lists too."
    );
}

/// A worktree finds the primary its project is found by, however deep the
/// worktrees go; any other folder is its own.
#[test]
fn the_owning_primary_of_a_worktree_is_the_folder_it_was_made_from() {
    let dirs = Folders::new();
    let app = dirs.at("app");
    let tree = dirs.at("app/.lulu/worktrees/3fa2c1d0");
    let inner = dirs.at("app/.lulu/worktrees/3fa2c1d0/.lulu/worktrees/9b0e44aa");
    assert_eq!(owning_primary(&tree), app);
    assert_eq!(owning_primary(&inner), app);
    assert_eq!(owning_primary(&app), app);
    let src = dirs.at("app/src");
    assert_eq!(owning_primary(&src), src);
}

/// A skill or plugin command named `project`, or aliased so, is hidden by the
/// builtin: one notice says so, and none when no command takes the name.
#[test]
fn a_command_that_takes_the_name_project_is_said_to_be_hidden() {
    use capabilities_core::SlashCommandSpec;
    assert_eq!(hidden_command_notice(&[]), None);
    assert_eq!(
        hidden_command_notice(&[SlashCommandSpec::new("deploy", "A skill")]),
        None
    );
    let notice = "A skill or plugin command named /project is hidden: /project is lulu's own.";
    assert_eq!(
        hidden_command_notice(&[SlashCommandSpec::new("Project", "A skill")]).as_deref(),
        Some(notice)
    );
    assert_eq!(
        hidden_command_notice(&[SlashCommandSpec::new("deploy", "A skill").aliases(["project"])])
            .as_deref(),
        Some(notice)
    );
}
