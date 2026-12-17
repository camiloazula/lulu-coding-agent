//! Hidden credentials, through links too, and the reads that leave them out.

use super::*;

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
        super::super::read_rules::reads_without(&root, &hidden, std::slice::from_ref(&kept))
            .unwrap();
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
    let (read_dirs, files) =
        super::super::read_rules::reads_without(&dirs.home, &plan.hidden, &[]).unwrap();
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
    let (read_dirs, files) = super::super::read_rules::reads_without(&root, &hidden, &[]).unwrap();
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
fn a_link_back_up_the_tree_is_walked_once() {
    let dirs = dirs();
    let root = dirs.home.join("disk");
    std::fs::create_dir_all(root.join("me/.ssh")).unwrap();
    std::os::unix::fs::symlink(&root, root.join("me/back")).unwrap();
    std::os::unix::fs::symlink(root.join("me"), root.join("again")).unwrap();
    let hidden = vec![root.join("me/.ssh")];
    let (read_dirs, files) = super::super::read_rules::reads_without(&root, &hidden, &[]).unwrap();
    assert!(
        read_dirs.len() + files.len() < 10,
        "{read_dirs:?} {files:?}"
    );
}
