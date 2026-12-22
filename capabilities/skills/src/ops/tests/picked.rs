//! A folder picked to add: where it is, through a link, in another folder, in another case.

use capabilities_core::workspace_fs::slash_spelled;

use super::*;

/// The folder `change` is the one change of.
fn folder_change(step: SkillFormNext) -> (Change, String) {
    let SkillFormNext::Save(Saved {
        mut changes, words, ..
    }) = step
    else {
        panic!("expected a save, got {step:?}");
    };
    assert_eq!(changes.len(), 1, "{changes:?}");
    (changes.remove(0), words)
}

/// A folder chosen in a client's chooser: inside the workspace it is a
/// project folder by its path from it, anywhere else a global one, and with
/// no workspace every one is global.
#[test]
fn a_picked_folder_is_added_by_where_it_is() {
    let workspace = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let dirs = [workspace.path().to_path_buf()];
    let cfg = Config::default();

    let inside = workspace.path().join("tools/ai/skills");
    let (change, words) = folder_change(pick(&inside, &place(&cfg, Profile::Agents, &dirs)));
    assert_eq!(
        change,
        Change::Folder {
            path: "tools/ai/skills".to_string(),
            on: true
        }
    );
    assert_eq!(
        words,
        "Reading skills from tools/ai/skills in each project: its skills ask before they load."
    );

    let outside = elsewhere.path().join("skills");
    let spelled = slash_spelled(&outside);
    let (change, words) = folder_change(pick(&outside, &place(&cfg, Profile::Agents, &dirs)));
    assert_eq!(
        change,
        Change::Folder {
            path: spelled.clone(),
            on: true
        }
    );
    assert_eq!(
        words,
        format!("Reading skills from {spelled}: always trusted, in every project.")
    );

    // With no workspace a folder is global, however it is placed.
    let (change, _) = folder_change(pick(&inside, &place(&cfg, Profile::Agents, &[])));
    assert_eq!(
        change,
        Change::Folder {
            path: slash_spelled(&inside),
            on: true
        }
    );

    // Under the home a global folder is spelled from it.
    if let Some(home) = std::env::home_dir() {
        let under = home.join("picked-skills");
        let (change, _) = folder_change(pick(&under, &place(&cfg, Profile::Agents, &dirs)));
        assert_eq!(
            change,
            Change::Folder {
                path: "~/picked-skills".to_string(),
                on: true
            }
        );
    }

    // The workspace itself is no skills folder, and a path that leaves it
    // is no project folder.
    let itself = refused(pick(workspace.path(), &place(&cfg, Profile::Agents, &dirs)));
    assert!(itself.contains("the project itself"), "{itself}");
    let leaving = workspace.path().join("../outside");
    let words = refused(pick(&leaving, &place(&cfg, Profile::Agents, &dirs)));
    assert!(words.contains("`..` is not allowed"), "{words}");
}

/// A workspace spelled through a link is still the workspace: the folder
/// a chooser answers is inside it by its real location.
#[cfg(unix)]
#[test]
fn a_picked_folder_inside_a_linked_workspace_is_a_project_folder() {
    let real = tempfile::tempdir().unwrap();
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("workspace");
    std::os::unix::fs::symlink(real.path(), &link).unwrap();
    std::fs::create_dir_all(real.path().join("docs/skills")).unwrap();
    let dirs = [link];
    let cfg = Config::default();
    let (change, _) = folder_change(pick(
        &real.path().join("docs/skills"),
        &place(&cfg, Profile::Agents, &dirs),
    ));
    assert_eq!(
        change,
        Change::Folder {
            path: "docs/skills".to_string(),
            on: true
        }
    );
}

/// A folder chosen through a link is placed by where it really is: a link
/// outside the workspace to a folder inside it is a project folder, and a
/// link inside the workspace stays a project folder, whatever it points
/// at (discovery never follows it), so no link makes workspace content
/// global.
#[cfg(unix)]
#[test]
fn a_picked_link_never_makes_workspace_content_global() {
    let workspace = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join("docs/skills")).unwrap();
    let outward = elsewhere.path().join("to-workspace");
    std::os::unix::fs::symlink(workspace.path().join("docs/skills"), &outward).unwrap();
    let inward = workspace.path().join("vendored");
    std::os::unix::fs::symlink(elsewhere.path(), &inward).unwrap();
    let to_itself = elsewhere.path().join("the-workspace");
    std::os::unix::fs::symlink(workspace.path(), &to_itself).unwrap();
    let dirs = [workspace.path().to_path_buf()];
    let cfg = Config::default();
    for (chosen, relative) in [(&outward, "docs/skills"), (&inward, "vendored")] {
        let (change, words) = folder_change(pick(chosen, &place(&cfg, Profile::Agents, &dirs)));
        assert_eq!(
            change,
            Change::Folder {
                path: relative.to_string(),
                on: true
            },
            "{}",
            chosen.display()
        );
        assert!(words.contains("ask before they load"), "{words}");
    }
    let words = refused(pick(&to_itself, &place(&cfg, Profile::Agents, &dirs)));
    assert!(words.contains("the project itself"), "{words}");
}

/// A folder in another of the project's workspace folders is refused, by
/// where it really is: lulu reads project skills only in the first, and
/// as a global folder that content would be always trusted.
#[cfg(unix)]
#[test]
fn a_picked_folder_in_another_workspace_folder_is_refused() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let links = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(second.path().join("docs/skills")).unwrap();
    let through = links.path().join("second");
    std::os::unix::fs::symlink(second.path(), &through).unwrap();
    let dirs = [first.path().to_path_buf(), second.path().to_path_buf()];
    let cfg = Config::default();
    for chosen in [
        second.path().join("docs/skills"),
        through.join("docs/skills"),
        second.path().to_path_buf(),
    ] {
        let words = refused(pick(&chosen, &place(&cfg, Profile::Agents, &dirs)));
        assert_eq!(
            words,
            format!(
                "{} is in {}, another folder of this project; lulu reads project skills only in {}.",
                chosen.display(),
                second.path().display(),
                first.path().display()
            )
        );
        assert!(!words.contains("/skills folder"), "{words}");
    }
    // Inside the first it is still a project folder.
    let (change, _) = folder_change(pick(
        &first.path().join("docs/skills"),
        &place(&cfg, Profile::Agents, &dirs),
    ));
    assert_eq!(
        change,
        Change::Folder {
            path: "docs/skills".to_string(),
            on: true
        }
    );
}

/// A workspace folder whose name the config cannot hold as that project
/// folder is refused, never kept as another folder: one named `~` would
/// read back as the home's, global and always trusted, and a name with
/// space around it as the trimmed one.
#[test]
fn a_picked_folder_whose_spelling_names_another_folder_is_refused() {
    let workspace = tempfile::tempdir().unwrap();
    let dirs = [workspace.path().to_path_buf()];
    let cfg = Config::default();
    for relative in ["~/skills", " skills", "skills "] {
        let chosen = workspace.path().join(relative);
        let step = pick(&chosen, &place(&cfg, Profile::Agents, &dirs));
        assert!(
            matches!(step, SkillFormNext::Refuse(_)),
            "{relative:?} is no project folder it can be kept as: {step:?}"
        );
    }
    let words = refused(pick(
        &workspace.path().join("~/skills"),
        &place(&cfg, Profile::Agents, &dirs),
    ));
    assert!(words.contains("choose another folder"), "{words}");
}

/// On a file system that ignores case, a folder inside the workspace
/// spelled in another case is still inside it: a project folder, never a
/// global one.
#[cfg(target_os = "macos")]
#[test]
fn a_picked_folder_in_another_case_is_still_inside_the_workspace() {
    let parent = tempfile::tempdir().unwrap();
    let workspace = parent.path().join("Workspace");
    std::fs::create_dir_all(workspace.join("Docs/skills")).unwrap();
    let shouted = parent.path().join("WORKSPACE/Docs/skills");
    if !shouted.exists() {
        return; // a volume that keeps case apart
    }
    let dirs = [workspace];
    let cfg = Config::default();
    let (change, _) = folder_change(pick(&shouted, &place(&cfg, Profile::Agents, &dirs)));
    assert_eq!(
        change,
        Change::Folder {
            path: "Docs/skills".to_string(),
            on: true
        }
    );
}

/// A folder already listed is never added twice: an off one that has a
/// switch is turned on, and the rest are refused in words that name the
/// row and send nobody to a command.
#[test]
fn a_picked_folder_already_listed_is_switched_on_or_refused() {
    let workspace = tempfile::tempdir().unwrap();
    let dirs = [workspace.path().to_path_buf()];
    let plugin = PluginSkillRoot {
        plugin: "notes".to_string(),
        plugin_dir: crate::tests::scratch_home().join("plugins/ops-notes"),
    };
    let roots = std::slice::from_ref(&plugin);
    let mut cfg = Config::default();
    let inside = |relative: &str| workspace.path().join(relative);

    // A convention's folder, off: turned on, in the words of `folder on`.
    let (change, words) = folder_change(pick(
        &inside(".claude/skills"),
        &place_with(&cfg, &dirs, roots),
    ));
    assert_eq!(
        change,
        Change::Folder {
            path: ".claude/skills".to_string(),
            on: true
        }
    );
    assert_eq!(words, "Skills folder .claude/skills is on.");
    change.apply(&mut cfg);

    // The same folder, now on, and one the profile reads.
    for relative in [".claude/skills", ".agents/skills/"] {
        let words = refused(pick(&inside(relative), &place_with(&cfg, &dirs, roots)));
        assert_eq!(
            words,
            format!("{} is listed already.", relative.trim_end_matches('/')),
            "{relative}"
        );
        assert!(!words.contains("/skills folder"), "{words}");
    }

    // A folder the user added: on is refused, off is turned on.
    let added = tempfile::tempdir().unwrap();
    let spelled = slash_spelled(added.path());
    let (change, _) = folder_change(pick(added.path(), &place_with(&cfg, &dirs, roots)));
    change.apply(&mut cfg);
    let words = refused(pick(added.path(), &place_with(&cfg, &dirs, roots)));
    assert_eq!(words, format!("{spelled} is listed already."));
    Change::Folder {
        path: spelled.clone(),
        on: false,
    }
    .apply(&mut cfg);
    let (change, words) = folder_change(pick(added.path(), &place_with(&cfg, &dirs, roots)));
    assert_eq!(
        change,
        Change::Folder {
            path: spelled.clone(),
            on: true
        }
    );
    assert_eq!(words, format!("Skills folder {spelled} is on."));

    // Lulu's own folders and a plugin's: whose they are, and no switch.
    let own_global = crate::tests::scratch_home().join(LULU_GLOBAL_RELATIVE);
    for own in [inside(".lulu/skills"), own_global] {
        let words = refused(pick(&own, &place_with(&cfg, &dirs, roots)));
        assert!(words.contains("lulu's own folder"), "{words}");
        assert!(!words.contains("/skills folder"), "{words}");
    }
    let words = refused(pick(
        &plugin
            .plugin_dir
            .join(crate::discovery::PLUGIN_SKILLS_RELATIVE),
        &place_with(&cfg, &dirs, roots),
    ));
    assert!(
        words.contains("a plugin's folder") && !words.contains("manages"),
        "{words}"
    );
}
