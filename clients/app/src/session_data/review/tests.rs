//! The Changes tab: its rows, the commit and its steps, and what a revert discards.

use super::*;

fn file(kind: ChangeKind, added: usize, removed: usize) -> ChangedFile {
    ChangedFile {
        path: "src/keys.rs".to_string(),
        kind,
        added,
        removed,
        writes: 1,
    }
}

#[test]
fn a_row_has_its_letter_its_path_and_its_counts() {
    let row = ChangeRow::of(&file(ChangeKind::Modified, 1, 1));
    assert_eq!((row.letter, row.counts().as_str()), ('M', "+1 −1"));
    let row = ChangeRow::of(&file(ChangeKind::Added, 12, 0));
    assert_eq!((row.letter, row.counts().as_str()), ('A', "+12"));
    let row = ChangeRow::of(&file(ChangeKind::Deleted, 0, 9));
    assert_eq!((row.letter, row.counts().as_str()), ('D', "+0 −9"));
}

#[test]
fn a_created_file_has_no_before_and_a_deleted_one_nothing_after() {
    let sides = |base: Option<&str>, current: Option<&str>| FileSides {
        path: "a.rs".to_string(),
        base: base.map(|text| text.as_bytes().to_vec()),
        current: current.map(|text| text.as_bytes().to_vec()),
        outside: Outside::default(),
    };
    let created = change_of(&sides(None, Some("fn a() {}\n")));
    assert_eq!(
        (created.before, created.after.as_str()),
        (None, "fn a() {}\n")
    );
    let deleted = change_of(&sides(Some("fn a() {}\n"), None));
    assert_eq!(deleted.before.as_deref(), Some("fn a() {}\n"));
    assert_eq!(deleted.after, "");
    assert_eq!(deleted.line_changes(), (0, 1));
}

#[test]
fn a_quote_in_a_word_cannot_end_it() {
    assert_eq!(quote("plain"), "'plain'");
    assert_eq!(quote("it's"), r"'it'\''s'");
    assert_eq!(quote("$(rm -rf ~)"), "'$(rm -rf ~)'");
}

#[test]
fn the_commit_names_its_root_and_its_files_twice_so_nothing_else_goes_in() {
    let command = commit_command(
        Path::new("/work/my repo"),
        " Say skip\n\nin the card's keys row ",
        &["a b.rs".to_string(), "src/x.rs".to_string()],
    );
    let git = "git -C '/work/my repo' --literal-pathspecs";
    assert_eq!(
        command,
        format!(
            "{git} add -A -- 'a b.rs' 'src/x.rs' && \
             {git} commit -m 'Say skip\n\nin the card'\\''s keys row' -- 'a b.rs' 'src/x.rs'"
        )
    );
}

/// Run `command` as the shell backend does, in `cwd`, with an identity.
fn run_in(cwd: &Path, command: &str) -> String {
    let shell = agent::capabilities_core::shell_program().expect("lulu has a shell");
    let output = std::process::Command::new(shell)
        .arg("-c")
        .arg(command)
        .current_dir(cwd)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@lulu.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@lulu.invalid")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("the shell runs");
    assert!(
        output.status.success(),
        "{command}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// A repository with `sub/[id].tsx`, `sub/i.tsx`, `sub/d.tsx` and a file at
/// the root with the same name as one under `sub`, all changed.
fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    run_in(root, "git init -q && git config commit.gpgsign false");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    for file in ["sub/[id].tsx", "sub/i.tsx", "sub/d.tsx", "sub/x.rs", "x.rs"] {
        std::fs::write(root.join(file), "one\n").unwrap();
    }
    run_in(root, "git add -A && git commit -q -m start");
    for file in ["sub/[id].tsx", "sub/i.tsx", "sub/d.tsx", "sub/x.rs", "x.rs"] {
        std::fs::write(root.join(file), "two\n").unwrap();
    }
    dir
}

#[test]
fn a_path_is_a_file_never_a_pattern() {
    let dir = repository();
    let command = commit_command(dir.path(), "Say two", &["sub/[id].tsx".to_string()]);
    run_in(dir.path(), &command);
    assert_eq!(
        run_in(dir.path(), "git show --name-only --format= HEAD"),
        "sub/[id].tsx",
        "the siblings the brackets would match stay out"
    );
    let left = run_in(dir.path(), "git status --porcelain");
    assert!(
        left.contains("sub/i.tsx") && left.contains("sub/d.tsx"),
        "{left}"
    );
}

#[test]
fn the_commit_works_from_wherever_the_shell_was_left() {
    let dir = repository();
    let canonical = dunce::canonicalize(dir.path()).unwrap();
    // The model ran `cd sub`: the shell's directory is no longer the root.
    let command = commit_command(&canonical, "Say two", &["x.rs".to_string()]);
    run_in(&canonical.join("sub"), &command);
    assert_eq!(
        run_in(&canonical, "git show --name-only --format= HEAD"),
        "x.rs",
        "the root's x.rs, not sub/x.rs"
    );
}

#[test]
fn a_commit_step_names_the_first_line_of_its_message() {
    assert_eq!(
        commit_target("Say skip\nbecause one verb", 2),
        "git commit · 2 files · Say skip"
    );
    assert_eq!(commit_target("x", 1), "git commit · 1 file · x");
}

#[test]
fn the_question_says_what_a_revert_discards_that_is_not_the_sessions() {
    assert_eq!(discards(Outside::default()), None);
    let before = discards(Outside {
        before_first_write: true,
        since_last_write: false,
    })
    .unwrap();
    let since = discards(Outside {
        before_first_write: false,
        since_last_write: true,
    })
    .unwrap();
    let both = discards(Outside {
        before_first_write: true,
        since_last_write: true,
    })
    .unwrap();
    assert!(before.contains("first write") && !before.contains("last write"));
    assert!(since.contains("last write") && !since.contains("first write"));
    assert!(both.contains("first write") && both.contains("last write"));
}

#[test]
fn a_revert_is_a_step_that_ends_restored_removed_or_refused() {
    let ended = |kind, outcome: Result<(), RevertError>| {
        let AgentEvent::ToolEnd { result, .. } = revert_ended("revert-1", kind, &outcome) else {
            panic!("an end");
        };
        serde_json::from_str::<serde_json::Value>(&result).unwrap()
    };
    assert_eq!(ended(ChangeKind::Modified, Ok(()))["summary"], "restored");
    assert_eq!(ended(ChangeKind::Added, Ok(()))["summary"], "removed");
    let refused = ended(
        ChangeKind::Modified,
        Err(RevertError::Denied("cancelled".to_string())),
    );
    assert_eq!(refused["code"], "error");
    assert_eq!(refused["error"], "revert not allowed: cancelled");
}

#[test]
fn a_run_that_was_not_allowed_ends_as_an_error_step() {
    let AgentEvent::ToolEnd { result, .. } =
        shell_ended("shell-1", Err(ShellError::Denied("no".to_string())))
    else {
        panic!("an end");
    };
    assert!(result.contains("\"error\""), "{result}");
    let AgentEvent::ToolEnd { result, .. } = shell_ended("shell-1", Ok("{}".to_string())) else {
        panic!("an end");
    };
    assert_eq!(result, "{}");
}
