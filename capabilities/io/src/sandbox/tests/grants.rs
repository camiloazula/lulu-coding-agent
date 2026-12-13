//! What a path granted for a run adds to its plan: never the home, nothing through a link.

use super::*;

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
