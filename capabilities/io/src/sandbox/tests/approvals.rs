//! The settings and status words, hidden credentials, and paths approved through links.

use super::*;

#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn the_declared_defaults_are_the_settings_defaults() {
    use capabilities_core::CapabilitySettingDefault;
    let defaults = Settings::default();
    for setting in super::super::SETTINGS {
        let expected = match setting.key() {
            super::super::SANDBOX => CapabilitySettingDefault::Boolean(defaults.enabled),
            super::super::NETWORK => CapabilitySettingDefault::Boolean(defaults.network),
            super::super::SECRETS => CapabilitySettingDefault::Boolean(defaults.secrets),
            super::super::PROCESSES => CapabilitySettingDefault::Boolean(defaults.processes),
            super::super::WRITABLE => CapabilitySettingDefault::Text(""),
            super::super::FOREGROUND_SECS => CapabilitySettingDefault::PositiveInteger(
                capabilities_core::sandbox::DEFAULT_FOREGROUND_SECS,
            ),
            other => panic!("an unknown sandbox setting {other}"),
        };
        assert_eq!(setting.default(), expected, "{}", setting.key());
    }
    assert_eq!(super::super::SETTINGS.len(), 6);
}

#[test]
fn the_settings_are_read_from_the_config_as_booleans_or_words() {
    let mut cfg = config::Config::default();
    assert_eq!(Settings::from_config(&cfg), Settings::default());
    cfg.set_capability_config_value(
        super::super::CAPABILITY,
        super::super::SANDBOX,
        serde_json::json!(false),
    );
    cfg.set_capability_config_str(super::super::CAPABILITY, super::super::NETWORK, "false");
    cfg.set_capability_config_str(super::super::CAPABILITY, super::super::SECRETS, "maybe");
    cfg.set_capability_config_str(
        super::super::CAPABILITY,
        super::super::WRITABLE,
        "/a\n/b, ,relative",
    );
    let settings = Settings::from_config(&cfg);
    assert!(!settings.enabled);
    assert!(!settings.network);
    assert!(
        settings.secrets,
        "a word that is no boolean keeps the default"
    );
    assert_eq!(
        settings.writable,
        vec![
            PathBuf::from("/a"),
            PathBuf::from("/b"),
            PathBuf::from("relative")
        ]
    );
}

#[test]
fn the_status_words_say_what_the_sandbox_does() {
    use super::super::Support;
    let seatbelt = Support::Available {
        mechanism: "Seatbelt",
    };
    assert_eq!(
        Settings::default().status_words(&seatbelt, true),
        "on (Seatbelt) · network on · credentials hidden · signals any process"
    );
    let dirs = dirs();
    let tight = Settings {
        network: false,
        secrets: false,
        processes: false,
        writable: vec![dirs.home, PathBuf::from("relative")],
        ..Settings::default()
    };
    assert_eq!(
        tight.status_words(&seatbelt, true),
        "on (Seatbelt) · network off · credentials readable · signals own processes only · also writable: 1 folder"
    );
    assert_eq!(
        tight.skipped_writable(),
        ["relative is not an absolute path"]
    );
    let off = Settings {
        enabled: false,
        ..Settings::default()
    };
    assert_eq!(off.status_words(&seatbelt, true), "off");
    let windows = Support::Unavailable {
        reason: Support::WINDOWS.to_string(),
    };
    assert_eq!(
        Settings::default().status_words(&windows, true),
        "unavailable on Windows"
    );
}

#[test]
fn a_writable_entry_that_holds_the_home_is_not_granted() {
    let dirs = dirs();
    let settings = Settings {
        writable: [Some(PathBuf::from("/")), std::env::home_dir()]
            .into_iter()
            .flatten()
            .collect(),
        ..Settings::default()
    };
    let plan = plan(&dirs, &settings);
    assert!(!plan.write_dirs.iter().any(|dir| dir.parent().is_none()));
    if let Some(home) = std::env::home_dir().and_then(|home| home.canonicalize().ok()) {
        assert!(!plan.write_dirs.contains(&home));
    }
}

#[test]
fn credentials_are_hidden_with_the_setting_on_and_readable_with_it_off() {
    let dirs = dirs();
    std::fs::create_dir_all(dirs.home.join(".ssh")).unwrap();
    std::fs::write(dirs.home.join(".ssh/known_hosts"), "host key\n").unwrap();
    let on = plan(&dirs, &Settings::default());
    assert!(on.hidden.contains(&dirs.home.join(".ssh")));
    assert!(on.hidden.contains(&dirs.home.join(".aws")));
    assert!(
        on.hidden.contains(&dirs.lulu_home),
        "lulu's own keys and sessions"
    );
    assert_eq!(on.readable, vec![dirs.home.join(".ssh/known_hosts")]);
    let off = plan(
        &dirs,
        &Settings {
            secrets: false,
            ..Settings::default()
        },
    );
    assert!(off.hidden.is_empty() && off.readable.is_empty());
}

#[test]
fn the_reads_without_a_hidden_path_cover_everything_else() {
    let dirs = dirs();
    let root = dirs.home.join("disk");
    for dir in ["a", "b/c", "b/secret/deep"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(root.join("f.txt"), "").unwrap();
    std::fs::write(root.join("b/g.txt"), "").unwrap();
    let hidden = vec![root.join("b/secret")];
    let kept = root.join("b/secret/kept");
    std::fs::write(&kept, "").unwrap();
    let (mut read_dirs, mut files) =
        super::super::reads_without(&root, &hidden, std::slice::from_ref(&kept)).unwrap();
    read_dirs.sort();
    files.sort();
    assert_eq!(read_dirs, vec![root.join("a"), root.join("b/c")]);
    assert_eq!(files, vec![root.join("b/g.txt"), kept, root.join("f.txt")]);
}

#[test]
fn a_secret_variable_is_a_known_token_or_an_api_key() {
    for name in [
        "GITHUB_TOKEN",
        "GH_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
        "GROQ_API_KEY",
    ] {
        assert!(super::super::is_secret_variable(name), "{name}");
    }
    for name in ["PATH", "HOME", "CARGO_HOME", "API_KEY_FILE", "TOKEN"] {
        assert!(!super::super::is_secret_variable(name), "{name}");
    }
}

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
fn a_credential_reached_through_a_link_is_hidden_where_it_lands() {
    let dirs = dirs();
    let keys = dirs.home.join("vault/ssh");
    std::fs::create_dir_all(&keys).unwrap();
    std::os::unix::fs::symlink(&keys, dirs.home.join(".ssh")).unwrap();
    std::fs::write(keys.join("id_rsa"), "").unwrap();
    // A `known_hosts` that is a link to the key is not readable.
    std::os::unix::fs::symlink(keys.join("id_rsa"), keys.join("known_hosts")).unwrap();
    let plan = plan(&dirs, &Settings::default());
    assert!(plan.hidden.contains(&keys), "{:?}", plan.hidden);
    assert!(plan.readable.is_empty(), "{:?}", plan.readable);
    let (read_dirs, files) = super::super::reads_without(&dirs.home, &plan.hidden, &[]).unwrap();
    assert!(
        !read_dirs.iter().any(|dir| keys.starts_with(dir)),
        "{read_dirs:?}"
    );
    assert!(
        !files.iter().any(|file| file.starts_with(&keys)),
        "{files:?}"
    );
}

#[test]
fn a_link_in_the_read_list_is_listed_as_what_it_lands_on() {
    let dirs = dirs();
    let root = dirs.home.join("disk");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::create_dir_all(root.join("home/me/.ssh")).unwrap();
    std::fs::write(root.join("usr/bin/tool"), "").unwrap();
    // Merged /usr: `/bin -> usr/bin`, a link to a folder.
    std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
    std::os::unix::fs::symlink("usr/bin/tool", root.join("tool")).unwrap();
    let hidden = vec![root.join("home/me/.ssh")];
    let (read_dirs, files) = super::super::reads_without(&root, &hidden, &[]).unwrap();
    assert!(
        read_dirs.contains(&root.join("bin")),
        "a link to a folder: {read_dirs:?}"
    );
    assert!(
        files.contains(&root.join("tool")),
        "a link to a file: {files:?}"
    );
}

#[test]
fn only_a_permission_refusal_or_an_offline_lookup_reads_as_the_sandbox() {
    use super::super::refused_by_sandbox as refused;
    assert!(refused("touch: x: Operation not permitted\n", true));
    assert!(!refused(
        "git@github.com: Permission denied (publickey).\n",
        true
    ));
    assert!(!refused(
        "curl: (6) Could not resolve host: example.com\n",
        true
    ));
    assert!(refused(
        "curl: (6) Could not resolve host: example.com\n",
        false
    ));
    assert!(!refused("error: test failed\n", false));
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

#[test]
fn a_link_back_up_the_tree_is_walked_once() {
    let dirs = dirs();
    let root = dirs.home.join("disk");
    std::fs::create_dir_all(root.join("me/.ssh")).unwrap();
    std::os::unix::fs::symlink(&root, root.join("me/back")).unwrap();
    std::os::unix::fs::symlink(root.join("me"), root.join("again")).unwrap();
    let hidden = vec![root.join("me/.ssh")];
    let (read_dirs, files) = super::super::reads_without(&root, &hidden, &[]).unwrap();
    assert!(
        read_dirs.len() + files.len() < 10,
        "{read_dirs:?} {files:?}"
    );
}
