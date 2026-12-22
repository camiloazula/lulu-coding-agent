//! Git's core config, and the nested worktrees a checkout names.

use super::*;

fn config_of(text: &str) -> GitCoreConfig {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config"), text).unwrap();
    git_core_config(dir.path())
}

#[test]
fn the_core_config_says_bare_and_worktree_as_git_reads_them() {
    let bare = GitCoreConfig {
        bare: true,
        worktree: false,
    };
    let none = GitCoreConfig::default();
    for text in [
        "[core]\n\tbare = true\n",
        "[CORE]\nBARE=Yes\n",
        "[core]\nbare = ON\n",
        "[core]\nbare = 1\n",
        "[core]\n\tbare\n",
        "[core] bare = true\n",
        "[core]\nbare = true ; a comment\n",
        "[core]\nbare = \"true\"\n",
        "[remote \"o\"]\nbare = false\n[core]\nbare = true\n",
        "[core]\nbare = false\nbare = true\n",
    ] {
        assert_eq!(config_of(text), bare, "{text:?}");
    }
    for text in [
        "",
        "[core]\n\trepositoryformatversion = 0\n",
        "[core]\nbare = false\n",
        "[core]\nbare = 0\n",
        "[core]\nbare = off\n",
        "[core]\nbare = true\nbare = false\n",
        "[core \"x\"]\nbare = true\n",
        "[remote \"o\"]\nbare = true\n",
        "[core]\n# bare = true\n; bare = true\n",
        "[core]\nbare = false # true\n",
        "bare = true\n[core]\n",
        "[core\nbare = true\n",
    ] {
        assert_eq!(config_of(text), none, "{text:?}");
    }
    assert_eq!(
        config_of("[core]\n\tworktree = ../elsewhere\n"),
        GitCoreConfig {
            bare: false,
            worktree: true
        }
    );
    assert!(!config_of("[other]\nworktree = x\n").worktree);
    assert!(!config_of("[core]\n# worktree = x\n").worktree);

    // No config, a folder where the file should be, and a link are unknown.
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(git_core_config(dir.path()), none);
    std::fs::create_dir(dir.path().join("config")).unwrap();
    assert_eq!(git_core_config(dir.path()), none);
    #[cfg(unix)]
    {
        let real = dir.path().join("real");
        std::fs::write(&real, BARE).unwrap();
        let linked = tempfile::tempdir().unwrap();
        symlink(&real, linked.path().join("config")).unwrap();
        assert_eq!(git_core_config(linked.path()), none);
    }
}

/// The values git moves to `config.worktree` once `extensions.worktreeConfig`
/// is on win over the shared `config`; without the extension that file is not
/// read. A leading byte order mark does not hide the first section.
#[test]
fn the_core_config_reads_the_worktree_config_and_skips_a_bom() {
    let of = |config: &str, own: Option<&str>| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config"), config).unwrap();
        if let Some(own) = own {
            std::fs::write(dir.path().join("config.worktree"), own).unwrap();
        }
        git_core_config(dir.path())
    };
    let on = "[core]\n[extensions]\n\tworktreeConfig = true\n";
    let bare = GitCoreConfig {
        bare: true,
        worktree: false,
    };
    assert_eq!(of(on, Some(BARE)), bare);
    assert_eq!(
        of("[core]\n[Extensions]\nWORKTREECONFIG\n", Some(BARE)),
        bare
    );
    assert_eq!(of("[extensions]\nworktreeConfig = yes\n", Some(BARE)), bare);
    // Its values win over the shared file's.
    assert_eq!(
        of(
            "[core]\n\tbare = true\n[extensions]\n\tworktreeConfig = true\n",
            Some("[core]\n\tbare = false\n")
        ),
        GitCoreConfig::default()
    );
    assert_eq!(
        of(on, Some("[core]\n\tworktree = /elsewhere\n")),
        GitCoreConfig {
            bare: false,
            worktree: true
        }
    );
    // Off, absent, or not in `[extensions]`: `config.worktree` is not read.
    assert_eq!(of("[core]\n", Some(BARE)), GitCoreConfig::default());
    assert_eq!(
        of(
            "[core]\n[extensions]\n\tworktreeConfig = false\n",
            Some(BARE)
        ),
        GitCoreConfig::default()
    );
    assert_eq!(
        of("[core]\n\tworktreeConfig = true\n", Some(BARE)),
        GitCoreConfig::default()
    );
    assert_eq!(of(on, None), GitCoreConfig::default());

    assert_eq!(of("\u{feff}[core]\n\tbare = true\n", None), bare);
    assert_eq!(of(&format!("\u{feff}{on}"), Some(BARE)), bare);
}

fn canon(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap()
}

#[test]
fn nested_worktrees_names_what_the_walk_hides() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let common = repository(&root, WORKING_TREE);
    // Under a hidden folder, as a session's checkout is, and under a plain one.
    add_worktree(&common, &root.join(".claude/worktrees/a"), "a");
    add_worktree(&common, &root.join("copies/b"), "b");
    // A relative pointer and back-link, as `worktree.useRelativePaths` writes.
    add_worktree(&common, &root.join("copies/rel"), "rel");
    std::fs::write(
        root.join("copies/rel/.git"),
        "gitdir: ../../.git/worktrees/rel\n",
    )
    .unwrap();
    std::fs::write(
        common.join("worktrees/rel/gitdir"),
        "../../../copies/rel/.git\n",
    )
    .unwrap();

    let named = nested_worktrees(&root);
    assert_eq!(
        named,
        vec![
            root.join(".claude/worktrees/a"),
            root.join("copies/b"),
            root.join("copies/rel"),
        ]
    );
    // What the walk hides is what is named, whatever else it is told.
    let paths = walked(&root, &wide_open());
    for dir in &named {
        assert!(!reaches(&paths, dir), "{dir:?} in {paths:?}");
    }
}

#[test]
fn nested_worktrees_from_a_subfolder_and_from_a_worktree() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let common = repository(&root.join("main"), WORKING_TREE);
    let main = root.join("main");
    add_worktree(&common, &main.join("src/copies/one"), "one");
    add_worktree(&common, &root.join("wt"), "wt");
    add_worktree(&common, &root.join("wt/inner"), "inner");

    // A root below the top of the checkout names what is below the root only.
    assert_eq!(
        nested_worktrees(&main.join("src")),
        vec![main.join("src/copies/one")]
    );
    assert_eq!(nested_worktrees(&main.join("src/copies")).len(), 1);
    // A root inside a worktree is the opt-in: it is not named, and the ones
    // below it are.
    assert_eq!(
        nested_worktrees(&root.join("wt")),
        vec![root.join("wt/inner")]
    );
    assert!(nested_worktrees(&root.join("wt/inner")).is_empty());
    assert!(nested_worktrees(&main.join("src/copies/one")).is_empty());
}

#[test]
fn nested_worktrees_names_only_the_outermost() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let common = repository(&root, WORKING_TREE);
    add_worktree(&common, &root.join("outer"), "outer");
    add_worktree(&common, &root.join("outer/inner"), "inner");

    assert_eq!(nested_worktrees(&root), vec![root.join("outer")]);
}

#[test]
fn one_list_of_worktrees_answers_for_every_root_of_its_repository() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let common = repository(&root.join("main"), WORKING_TREE);
    let main = root.join("main");
    add_worktree(&common, &main.join("src/copies/one"), "one");
    add_worktree(&common, &main.join("tests/two"), "two");
    // A folder that is no worktree in the list is not named.
    std::fs::create_dir_all(main.join("docs/plain")).unwrap();

    let list = LinkedWorktrees::of(&main).expect("a repository with a list");
    assert!(list.serves(&main.join("src")));
    assert_eq!(list.below(&main).len(), 2);
    assert_eq!(
        list.below(&main.join("src")),
        nested_worktrees(&main.join("src"))
    );
    assert_eq!(
        list.below(&main.join("src")),
        vec![main.join("src/copies/one")]
    );
    assert!(list.below(&main.join("docs")).is_empty());
    // Another repository is not served, and a folder in none has no list.
    let other = root.join("other");
    repository(&other, WORKING_TREE);
    assert!(!list.serves(&other));
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(!list.serves(elsewhere.path()));
    assert!(LinkedWorktrees::of(elsewhere.path()).is_none());
}

#[test]
fn nested_worktrees_names_nothing_for_another_repository_or_a_bare_one() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let other = repository(&root.join("app"), WORKING_TREE);
    repository(&root.join("code"), WORKING_TREE);
    add_worktree(&other, &root.join("code/hotfix"), "hotfix");
    assert!(nested_worktrees(&root.join("code")).is_empty());

    let bare = root.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    let common = repository(&bare, BARE);
    add_worktree(&common, &bare.join("main"), "main");
    assert!(nested_worktrees(&bare).is_empty());

    // No repository, and a folder that is not there.
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(nested_worktrees(elsewhere.path()).is_empty());
    assert!(nested_worktrees(&root.join("missing")).is_empty());
}

#[test]
fn nested_worktrees_names_nothing_a_pointer_does_not_confirm() {
    let workspace = tempfile::tempdir().unwrap();
    let beside = canon(workspace.path()).join("beside");
    let root = canon(workspace.path()).join("code");
    std::fs::create_dir_all(&root).unwrap();
    let common = repository(&root, WORKING_TREE);
    add_worktree(&common, &root.join("copies/real"), "real");

    // A stale admin folder: its checkout is gone.
    std::fs::create_dir_all(common.join("worktrees/gone")).unwrap();
    std::fs::write(
        common.join("worktrees/gone/gitdir"),
        format!("{}\n", root.join("copies/gone/.git").display()),
    )
    .unwrap();
    // An admin folder whose checkout names another one back.
    add_worktree(&common, &root.join("copies/old"), "moved");
    std::fs::rename(root.join("copies/old"), root.join("copies/new")).unwrap();
    // A forged pointer at a real admin folder.
    std::fs::create_dir_all(root.join("copies/forged")).unwrap();
    std::fs::write(
        root.join("copies/forged/.git"),
        format!("gitdir: {}\n", common.join("worktrees/real").display()),
    )
    .unwrap();
    // A back-link outside the root, and one that is nonsense.
    add_worktree(&common, &beside, "beside");
    std::fs::create_dir_all(common.join("worktrees/junk")).unwrap();
    std::fs::write(common.join("worktrees/junk/gitdir"), "\n").unwrap();

    assert_eq!(nested_worktrees(&root), vec![root.join("copies/real")]);
}
