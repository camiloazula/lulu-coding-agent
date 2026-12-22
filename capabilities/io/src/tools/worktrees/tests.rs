use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs::slash_spelled;

use super::braces::glob_matches;
use super::*;

/// A checkout at `root` with a linked worktree at each of `folders`, laid out
/// as `git worktree add` leaves them (the repository's `.git`, an admin folder
/// for each, and in each folder a `.git` file pointing back). Returns the
/// canonical root.
pub(crate) fn checkout(root: &Path, folders: &[&str]) -> PathBuf {
    let root = dunce::canonicalize(root).unwrap();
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
        std::fs::write(dir.join("lib.rs"), "pub fn lib() {}\n").unwrap();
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
    note_in(command, cwd, &[])
}

/// The note of a session whose folders are `workspace`.
fn note_in(command: &str, cwd: &Path, workspace: &[PathBuf]) -> Option<String> {
    shell_note(&ShellLine::parse(command), command, cwd, workspace)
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
        ("find -L . -name x", "`find`", "-not -path"),
        ("find -H . -name x", "`find`", "-not -path"),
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
        // A line that errors on one platform says nothing.
        "find -name x",
        "find . -L -name x",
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
        // A later command of the pipeline that takes the checkouts out again.
        "find . -name '*.rs' | grep -v .claude/worktrees | wc -l",
        "find . -name '*.rs' | grep -v '/copies/' | wc -l",
        "find . -name '*.rs' | grep -v '\\.claude' | wc -l",
        "find . -name '*.rs' | grep -v \\.claude | wc -l",
        "grep -rn main . | grep -v copies",
        "grep -rn main . | grep -v worktrees | head -5",
        "find . -name '*.rs' | sed '/worktrees/d' | wc -l",
        "find . -name '*.rs' | xargs wc -l",
        "find . -name '*.rs' > files.txt; grep -v worktrees files.txt",
        "find . -name '*.rs' | head -20",
        // A brace list that holds a folder of the checkouts.
        "grep -rn main . --exclude-dir={.git,.claude}",
        "grep -rn main . --exclude-dir={target,worktrees}",
        "grep -rn main --exclude-dir={a,{b,.claude}} .",
        "tree -I {target,worktrees}",
        "find . -name '*.rs' -not -path './{src,.claude}/*'",
        // A test on the path this module does not model.
        "find . -name '*.rs' -not -regex '.*/worktrees/.*'",
        "find . -name '*.rs' -not -ipath '*/WORKTREES/*'",
        "find . -iregex '.*\\.rs' -not -iregex '.*/worktrees/.*'",
        "find . -ipath '*/src/*' -name '*.rs'",
        "find . -iwholename './src/*' -name '*.rs'",
        "find . -iname .CLAUDE -prune -o -name '*.rs' -print",
        "find . -path './src/*' -name '*.rs'",
        "find . -name '*.rs' -wholename './src/*'",
        "find . -path './src/*' -o -path './tests/*'",
        // BSD shapes: a numeric `-depth`, and `ls -d`.
        "find . -depth 1 -name '*.rs'",
        "find . -depth -2 -name '*.rs'",
        "ls -Rd .",
        "ls -R --directory",
        "du -sh -I worktrees .",
        "du -sh -Iworktrees .",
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
    // A `-path` that is a `-prune`'s test, or is negated, still reads; so does
    // a depth, a name and a command after the search that only counts.
    for command in [
        "find . -path './src' -prune -o -name '*.rs' -print",
        "find . ! -path './src/*' -name '*.rs'",
        "find . -name '*.rs' | sort | uniq -c",
        "find . -name '*.rs' | cat -n | wc -l",
        "find . -name '*.rs' -depth",
        "find . -iname '*.RS'",
        "find . -type f -newer main.rs -print | wc -l",
        "grep -rn main . | wc -l",
        "grep -rn main . --exclude-dir={target,src}",
        "du -sh -I src .",
    ] {
        assert!(note_of(command, &root).is_some(), "{command}");
    }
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
fn the_sessions_own_checkout_is_never_named() {
    let dir = tempfile::tempdir().unwrap();
    // A session in `.lulu/worktrees/s`, as lulu makes one, beside another tool's.
    let root = checkout(dir.path(), &[".lulu/worktrees/s", ".claude/worktrees/a"]);
    let own = root.join(".lulu/worktrees/s");
    let session = [own.clone()];

    // From the session's folder, a `cd` up to the main checkout lists what is
    // there but not the folder the session is in.
    let note = note_in("cd ../../.. && find . -name '*.rs' | wc -l", &own, &session).unwrap();
    assert!(
        note.contains("`.` holds 1 other checkout of this"),
        "{note}"
    );
    assert!(note.contains("`.claude/worktrees/a`"), "{note}");
    assert!(!note.contains(".lulu"), "{note}");
    // A root that is the main checkout itself, and from it a plain walk.
    let note = note_in(
        &format!("grep -rn main {}", slash_spelled(&root)),
        &own,
        &session,
    )
    .unwrap();
    assert!(!note.contains(".lulu"), "{note}");
    // Nothing else below: nothing to say.
    let alone = tempfile::tempdir().unwrap();
    let root = checkout(alone.path(), &[".lulu/worktrees/s"]);
    let own = root.join(".lulu/worktrees/s");
    assert_eq!(
        note_in(
            "cd ../../.. && find . -name x",
            &own,
            std::slice::from_ref(&own)
        ),
        None
    );
    // The same line from a session that is not in it is told.
    assert!(note_in("find . -name x", &root, std::slice::from_ref(&root)).is_some());

    // The zero-result hint drops it the same way.
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &[".lulu/worktrees/s", ".claude/worktrees/a"]);
    let own = root.join(".lulu/worktrees/s");
    let said = not_searched(&root, std::slice::from_ref(&own)).unwrap();
    assert!(said.starts_with("1 other checkout of this"), "{said}");
    assert!(!said.contains(".lulu"), "{said}");
    let alone = tempfile::tempdir().unwrap();
    let root = checkout(alone.path(), &[".lulu/worktrees/s"]);
    assert_eq!(not_searched(&root, &[root.join(".lulu/worktrees/s")]), None);
}

#[test]
fn a_line_is_read_for_a_bounded_number_of_roots() {
    let dir = tempfile::tempdir().unwrap();
    let root = checkout(dir.path(), &["copies/one"]);
    // Sixteen roots that hold nothing are read; the checkout is in the next.
    let nothing: Vec<String> = (0..MAX_ROOTS).map(|i| format!("empty{i}")).collect();
    for name in &nothing {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let line = format!("find {} copies -name x", nothing.join(" "));
    assert_eq!(note_of(&line, &root), None, "{line}");
    let line = format!(
        "find {} -name x",
        nothing[..MAX_ROOTS - 1].join(" ") + " copies"
    );
    assert!(note_of(&line, &root).is_some(), "{line}");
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
    let absolute = format!("find {} -name x", slash_spelled(&root.join("src")));
    let note = note_of(&absolute, Path::new("/")).unwrap();
    assert!(
        note.contains(&format!("{}/copies/one", slash_spelled(&root.join("src")))),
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
    let said = not_searched(&root, std::slice::from_ref(&root)).unwrap();
    assert_eq!(
        said,
        "3 other checkouts of this repository (git worktrees) under the folder searched were \
         not searched: `.claude/worktrees/a`, `.claude/worktrees/b`, `.claude/worktrees/c`. \
         To search one, set `path` to it."
    );
    // A search of one of them is the opt-in.
    assert_eq!(
        not_searched(&root.join(THREE[0]), std::slice::from_ref(&root)),
        None
    );
    // A folder above them, one with none below it, and no repository.
    assert!(not_searched(&root.join(".claude"), std::slice::from_ref(&root)).is_some());
    let elsewhere = tempfile::tempdir().unwrap();
    assert_eq!(
        not_searched(elsewhere.path(), std::slice::from_ref(&root)),
        None
    );
    assert_eq!(not_searched(&root, &[]), None);

    let one = tempfile::tempdir().unwrap();
    let root = checkout(one.path(), &["copies/one"]);
    let said = not_searched(&root, std::slice::from_ref(&root)).unwrap();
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

/// What each in-process search makes of a folder that holds other checkouts
/// (`copies/a`, `copies/b`, `copies/c`, every one a copy of `lib.rs`).
mod searches {
    use super::*;
    use crate::tools::text_search::{run_text_search_in, TextSearchArgsRef};

    const COPIES: [&str; 3] = ["copies/a", "copies/b", "copies/c"];

    fn text(
        workspace: &[PathBuf],
        pattern: &str,
        path: Option<&str>,
    ) -> crate::tools::text_search::TextSearchData {
        run_text_search_in(
            workspace,
            TextSearchArgsRef {
                pattern,
                regex: false,
                case_insensitive: false,
                whole_word: false,
                context: None,
                include_globs: Vec::new(),
                exclude_globs: Vec::new(),
                path_arg: path,
                limit: None,
            },
        )
        .data
        .expect("a search that ran has data")
    }

    #[test]
    fn text_search_leaves_other_checkouts_out_and_names_them_on_a_zero() {
        let dir = tempfile::tempdir().unwrap();
        let root = checkout(dir.path(), &COPIES);
        let workspace = [root];

        // A match in this checkout: no note, and none of the copies' lines.
        let found = text(&workspace, "fn main", None);
        assert_eq!(found.count, 1, "{}", found.hits);
        assert_eq!(found.worktrees_not_searched, None);
        // A match only the copies hold: nothing, and the zero names them.
        let zero = text(&workspace, "pub fn lib", None);
        assert_eq!(zero.count, 0, "{}", zero.hits);
        let said = zero
            .worktrees_not_searched
            .expect("a zero under the checkouts says so");
        assert!(said.starts_with("3 other checkouts of this repository (git worktrees) under the folder searched were not searched: `copies/a`, `copies/b`, `copies/c`."), "{said}");
        assert!(said.ends_with("To search one, set `path` to it."), "{said}");
        // Naming one is the opt-in: it is searched, and its own zero says nothing.
        let inside = text(&workspace, "pub fn lib", Some("copies/a"));
        assert_eq!(inside.count, 1, "{}", inside.hits);
        assert_eq!(inside.worktrees_not_searched, None);
        let nothing = text(&workspace, "no such text", Some("copies/a"));
        assert_eq!(nothing.count, 0);
        assert_eq!(nothing.worktrees_not_searched, None);
        // A zero beside no checkouts has none to name.
        let beside = text(&workspace, "no such text", Some("main.rs"));
        assert_eq!(beside.worktrees_not_searched, None);
    }

    #[test]
    fn repo_map_leaves_other_checkouts_out_unless_one_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let root = checkout(dir.path(), &COPIES);
        let workspace = [root];

        let whole = crate::tools::repo_map::run_repo_map(&workspace, None, None, None)
            .data
            .unwrap();
        assert_eq!(whole.symbol_count, 0, "{}", whole.map);
        let reason = whole.zero_result_reason.expect("no symbols is a zero");
        let said = reason.worktrees_not_searched.expect("and names the copies");
        assert!(
            said.contains("`copies/a`") && said.contains("were not searched"),
            "{said}"
        );

        let one = crate::tools::repo_map::run_repo_map(&workspace, Some("copies/a"), None, None)
            .data
            .unwrap();
        assert_eq!(one.symbol_count, 1, "{}", one.map);
        assert!(one.zero_result_reason.is_none());
    }

    #[test]
    fn ast_search_leaves_other_checkouts_out_unless_one_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let root = checkout(dir.path(), &COPIES);
        let workspace = [root];

        let whole = crate::tools::ast_search::run_ast_search(
            &workspace,
            "pub fn $N() {}",
            "rust",
            None,
            None,
        )
        .data
        .unwrap();
        assert_eq!(whole.count, 0, "{}", whole.hits);
        let said = whole
            .worktrees_not_searched
            .expect("a zero names the copies");
        assert!(
            said.contains("3 other checkouts") && said.contains("`copies/c`"),
            "{said}"
        );

        let one = crate::tools::ast_search::run_ast_search(
            &workspace,
            "pub fn $N() {}",
            "rust",
            Some("copies/b"),
            None,
        )
        .data
        .unwrap();
        assert_eq!(one.count, 1, "{}", one.hits);
        assert_eq!(one.worktrees_not_searched, None);
    }

    #[test]
    fn detect_languages_does_not_count_other_checkouts() {
        let dir = tempfile::tempdir().unwrap();
        let root = checkout(dir.path(), &COPIES);
        let workspace = [root];

        let whole = crate::tools::detect_languages::run_detect_languages(&workspace, None)
            .data
            .unwrap();
        let rust = whole
            .languages
            .iter()
            .find(|stat| stat.language == "rust")
            .expect("rust");
        // `main.rs` alone: the three copies' `lib.rs` are not counted.
        assert_eq!(rust.files, 1, "{whole:?}");
        let one =
            crate::tools::detect_languages::run_detect_languages(&workspace, Some("copies/a"))
                .data
                .unwrap();
        assert_eq!(
            one.languages.iter().map(|stat| stat.files).sum::<usize>(),
            1,
            "{one:?}"
        );
    }
}
