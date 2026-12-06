use std::path::{Path, PathBuf};

use super::*;

/// A checkout at `root` with a linked worktree at each of `folders`, laid out
/// as `git worktree add` leaves them (the repository's `.git`, an admin folder
/// for each, and in each folder a `.git` file pointing back). Returns the
/// canonical root.
pub(crate) fn checkout(root: &Path, folders: &[&str]) -> PathBuf {
    let root = root.canonicalize().unwrap();
    let common = root.join(".git");
    std::fs::create_dir_all(common.join("worktrees")).unwrap();
    std::fs::write(common.join("config"), "[core]\n\tbare = false\n").unwrap();
    for (index, folder) in folders.iter().enumerate() {
        let dir = root.join(folder);
        let admin = common.join("worktrees").join(format!("w{index}"));
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::write(admin.join("commondir"), "../..\n").unwrap();
        std::fs::write(
            admin.join("gitdir"),
            format!("{}\n", dir.join(".git").display()),
        )
        .unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        std::fs::write(dir.join("lib.rs"), "fn lib() {}\n").unwrap();
    }
    std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    root
}

pub(crate) const THREE: [&str; 3] = [
    ".claude/worktrees/a",
    ".claude/worktrees/b",
    ".claude/worktrees/c",
];

fn note_of(command: &str, cwd: &Path) -> Option<String> {
    shell_note(command, cwd)
}

#[test]
fn each_program_that_goes_into_folders_is_told_what_it_counted() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &THREE);
    for (command, program, remedy) in [
        (
            "find . -name '*.rs' | wc -l",
            "`find`",
            "-not -path './.claude/worktrees/a/*'",
        ),
        ("find . -type f -name '*.rs'", "`find`", "-not -path"),
        ("grep -rn main .", "`grep -r`", "`text_search`"),
        ("grep -R main", "`grep -r`", "`git grep`"),
        ("egrep -rl 'a|b' .", "`grep -r`", "`text_search`"),
        ("fgrep --recursive main .", "`grep -r`", "`text_search`"),
        ("grep -e main -r .", "`grep -r`", "`text_search`"),
        ("ls -laR", "`ls -R`", "`git ls-files`"),
        ("ls -aR .", "`ls -R`", "`git ls-files`"),
        ("ls --all --recursive", "`ls -R`", "`git ls-files`"),
        ("tree -a", "`tree`", "`git ls-files`"),
        ("tree -a -L 4", "`tree`", "`git ls-files`"),
        ("du -sh .", "`du`", "name the folders"),
        ("du -a", "`du`", "name the folders"),
        ("LANG=C find . -name x", "`find`", "-not -path"),
        ("cd . && find . -name x", "`find`", "-not -path"),
        ("find -name x", "`find`", "-not -path"),
        ("find . -L -name x", "`find`", "-not -path"),
        ("/usr/bin/find . -name x", "`find`", "-not -path"),
    ] {
        let note = note_of(command, &root).unwrap_or_else(|| panic!("no note for `{command}`"));
        assert!(
            note.contains("`.` holds 3 other checkouts of this repository"),
            "{command}: {note}"
        );
        assert!(note.contains(".claude/worktrees/a"), "{command}: {note}");
        assert!(note.contains(program), "{command}: {note}");
        assert!(note.contains(remedy), "{command}: {note}");
        assert!(note.contains("give its folder"), "{command}: {note}");
    }
    let note = note_of("find . -name '*.rs' | wc -l", &root).unwrap();
    assert!(note.contains("any count made from it"), "{note}");
}

#[test]
fn a_line_that_does_not_search_or_does_not_recurse_gets_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &THREE);
    for command in [
        "echo hi",
        "cargo test",
        "grep main main.rs",
        "grep -n main",
        "ls",
        "ls -la",
        "ls -l main.rs",
        "rg main",
        "fd lib",
        "git grep main",
        "git ls-files",
        "find main.rs -name x",
        "find nowhere -name x",
        "find $HOME -name x",
        "find ~ -name x",
        "find *.rs",
        "",
    ] {
        assert_eq!(note_of(command, &root), None, "{command}");
    }
}

#[test]
fn a_line_that_leaves_the_folders_out_gets_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &THREE);
    for command in [
        "find . -name '*.rs' -not -path './.claude/*'",
        "find . -not -path './.claude/*' -name '*.rs'",
        "find . -name '*.rs' ! -path './.claude/worktrees/*'",
        "find . -path './.claude' -prune -o -name '*.rs' -print",
        "find . -name .claude -prune -o -name '*.rs' -print",
        "find . -name '*.rs' -not -path '*/worktrees/*'",
        "find . -name '*.rs' -not -path '*/.claude/*'",
        "find . -name '*.rs' -not -path '*/.claude/worktrees/**'",
        "find . -maxdepth 2 -name '*.rs'",
        "find . -maxdepth 3 -name '*.rs'",
        "grep -rn main --exclude-dir=.claude .",
        "grep -rn main --exclude-dir=worktrees .",
        "grep -rn main --exclude-dir '.claude' .",
        "grep -rn main --exclude-dir='.*' .",
        "tree -I worktrees",
        "tree -a -I '.claude'",
        "tree -L 2",
        "tree -L 3",
        "tree",
        "ls -R",
        "ls -lR",
        "du -sh --exclude=worktrees .",
        "du -sh --exclude=.claude .",
    ] {
        assert_eq!(note_of(command, &root), None, "{command}");
    }
    // One folder left out of three leaves two to name.
    let note = note_of(
        "find . -name '*.rs' -not -path './.claude/worktrees/a/*'",
        &root,
    )
    .unwrap();
    assert!(note.contains("2 other checkouts"), "{note}");
    assert!(!note.contains("`.claude/worktrees/a`"), "{note}");
    // A depth that gets there still counts.
    assert!(note_of("find . -maxdepth 4 -name '*.rs'", &root).is_some());
    assert!(note_of("tree -a -L 4", &root).is_some());
    // And so does `ls -R` where a hidden folder is not hidden by the root.
    assert!(note_of("ls -R .claude", &root).is_some());
}

#[test]
fn a_search_rooted_in_a_checkout_names_the_checkouts_below_it_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &["copies/one", "copies/one/inner"]);
    // The opt-in is the path: a search of a checkout is on purpose.
    assert_eq!(note_of("find copies/one/inner -name x", &root), None);
    assert_eq!(note_of("grep -rn main copies/one/inner", &root), None);
    // Rooted in the outer one, the inner is below it; and from the cwd of the
    // shell, a `cd` into it is the same.
    let note = note_of("find copies/one -name x", &root).unwrap();
    assert!(
        note.contains("`copies/one` holds 1 other checkout of this repository"),
        "{note}"
    );
    assert!(note.contains("`copies/one/inner`"), "{note}");
    assert!(note.contains("went into it"), "{note}");
    assert_eq!(
        note_of("cd copies/one/inner && find . -name x", &root),
        None
    );
    let note = note_of("cd copies && find one -name x", &root).unwrap();
    assert!(
        note.contains("copies/one/inner") || note.contains("one/inner"),
        "{note}"
    );
    // A shell already in a checkout.
    assert_eq!(
        note_of("find . -name x", &root.join("copies/one/inner")),
        None
    );
    assert!(note_of("find . -name x", &root.join("copies/one")).is_some());
}

#[test]
fn a_line_that_moves_the_shell_or_is_not_read_whole_gets_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &THREE);
    std::fs::create_dir_all(root.join("src")).unwrap();
    for command in [
        "find $(pwd) -name x",
        "echo `pwd` && find . -name x",
        "find . -name x | xargs -I{} cp {} $(pwd)",
        "cd src && cd .. && find . -name x",
        "pushd src && find . -name x",
        "find . -name x && cd src",
        "cd src | find . -name x",
        "(cd src && find . -name x)",
        "cd $HOME && find . -name x",
        "cd ~ && find . -name x",
        "cd - && find . -name x",
        "cd -P src && find . -name x",
        "cd && find . -name x",
        "cd src",
        "f() { find . -name x; }",
    ] {
        assert_eq!(note_of(command, &root), None, "{command}");
    }
    // A `cd` into a folder where the same walk finds the checkouts is read.
    let note = note_of("cd src && find .. -name x", &root);
    assert!(note.is_some_and(|note| note.contains("`..` holds 3")));
    assert!(note_of("cd src; find .. -name x", &root).is_some());
}

#[test]
fn a_repository_without_other_checkouts_gets_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &[]);
    assert_eq!(note_of("find . -name x", &root), None);
    let elsewhere = tempfile::tempdir().unwrap();
    assert_eq!(note_of("find . -name x", elsewhere.path()), None);
}

#[test]
fn a_root_is_written_as_the_command_wrote_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &["src/copies/one"]);
    let note = note_of("find src -name x", &root).unwrap();
    assert!(note.contains("`src` holds 1 other checkout"), "{note}");
    assert!(note.contains("`src/copies/one`"), "{note}");
    assert!(note.contains("-not -path 'src/copies/one/*'"), "{note}");
    let note = note_of("find ./src/ -name x", &root).unwrap();
    assert!(note.contains("-not -path './src/copies/one/*'"), "{note}");
    let absolute = format!("find {} -name x", root.join("src").display());
    let note = note_of(&absolute, Path::new("/")).unwrap();
    assert!(
        note.contains(&format!("{}/copies/one", root.join("src").display())),
        "{note}"
    );
}

#[test]
fn a_note_names_three_and_counts_the_rest_and_never_cuts_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let many = ["w/a", "w/b", "w/c", "w/d", "w/e"];
    let root = checkout(dir.path(), &many);
    let note = note_of("find . -name x", &root).unwrap();
    assert!(note.contains("5 other checkouts"), "{note}");
    assert!(note.contains("`w/a`, `w/b`, `w/c` and 2 more"), "{note}");
    assert!(note.len() <= NOTE_BYTES, "{}", note.len());

    // Long names: fewer are named, each whole, and the count stays true.
    let long = "x".repeat(110);
    let folders: Vec<String> = ["a", "b", "c"]
        .iter()
        .map(|name| format!("{long}/{name}"))
        .collect();
    let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &folders);
    let note = note_of("find . -name x", &root).unwrap();
    assert!(note.len() <= NOTE_BYTES, "{}: {note}", note.len());
    assert!(note.contains("3 other checkouts"), "{note}");
    assert!(
        note.contains(&format!("`{long}/a`")) || !note.contains(&long),
        "{note}"
    );

    // Names too long for even one: none are named.
    let huge = "y".repeat(240);
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(
        dir.path(),
        &[&format!("{huge}/one"), &format!("{huge}/two")],
    );
    let note = note_of("grep -r x .", &root).unwrap();
    assert!(note.len() <= NOTE_BYTES, "{}: {note}", note.len());
    assert!(note.contains("2 other checkouts"), "{note}");
    assert!(!note.contains("yyy"), "{note}");
}

#[test]
fn a_name_that_cannot_be_quoted_gives_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &["it's/here"]);
    assert_eq!(note_of("find . -name x", &root), None);
}

#[test]
fn a_zero_result_names_what_was_not_searched() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &THREE);
    let said = not_searched(&root, &[root.clone()]).unwrap();
    assert_eq!(
        said,
        "3 other checkouts of this repository (git worktrees) under the folder searched were \
         not searched: `.claude/worktrees/a`, `.claude/worktrees/b`, `.claude/worktrees/c`. \
         To search one, set `path` to it."
    );
    // A search of one of them is the opt-in.
    assert_eq!(not_searched(&root.join(THREE[0]), &[root.clone()]), None);
    // A folder above them, one with none below it, and no repository.
    assert!(not_searched(&root.join(".claude"), &[root.clone()]).is_some());
    let elsewhere = tempfile::tempdir().unwrap();
    assert_eq!(not_searched(elsewhere.path(), &[root.clone()]), None);
    assert_eq!(not_searched(&root, &[]), None);

    let one = tempfile::tempdir().unwrap();
    let root = checkout(one.path(), &["copies/one"]);
    let said = not_searched(&root, &[root.clone()]).unwrap();
    assert!(said.starts_with("1 other checkout of this repository (git worktrees) under the folder searched was not searched: `copies/one`."), "{said}");
}

#[test]
fn a_glob_matches_whole_names() {
    assert!(glob_matches("worktrees", "worktrees"));
    assert!(glob_matches("*", "anything"));
    assert!(glob_matches("*.rs", "lib.rs"));
    assert!(glob_matches(".*", ".claude"));
    assert!(glob_matches("w?rk*", "worktrees"));
    assert!(!glob_matches("work", "worktrees"));
    assert!(!glob_matches("*.rs", "lib.rss"));
    assert!(!glob_matches("a?", "a"));
}
