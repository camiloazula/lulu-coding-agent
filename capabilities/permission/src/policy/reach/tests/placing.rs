//! Where the disk check places a line's reads: through links, patterns, `..`,
//! the shell's moves, and places not there yet.

use super::*;

/// The ticket's row: a link that leads out reads as inside by spelling.
#[test]
fn a_read_through_a_link_that_leaves_asks() {
    let workspace = plain_workspace();
    link_out(workspace.path(), "link");
    asks(
        workspace.path(),
        &[
            "cat link/hosts",
            "cat ./link/hosts",
            "cat link//hosts",
            "cat \"link\"/hosts",
            "cat src/../link/hosts",
            "cat < link/hosts",
            "head -n 5 link/hosts",
            "wc -l link/hosts",
            "grep x link/hosts",
            "sed -n 1p link/hosts",
            "cat a.rs link/hosts",
            "ls link",
            "ls -la link/",
            "find link -name hosts",
            "rg TODO link",
            "rg TODO link/hosts",
            "git -C link log",
        ],
    );
    // The same lines in a folder with no link run, so the link is what asks.
    let plain = plain_workspace();
    runs(
        plain.path(),
        &[
            "cat docs/hosts",
            "cat src/../docs/hosts",
            "cat < docs/hosts",
            "head -n 5 docs/hosts",
            "ls docs",
            "find docs -name hosts",
            "rg TODO docs",
        ],
    );
}

/// A link that is a file, and a link that leads nowhere.
#[test]
fn a_file_link_out_and_a_dangling_link_ask() {
    let workspace = plain_workspace();
    let root = workspace.path();
    symlink("/etc/hosts", root.join("hosts-link")).expect("a link");
    symlink("/lulu-nowhere/x", root.join("dead")).expect("a link");
    symlink("src/main.rs", root.join("main-link")).expect("a link");
    asks(
        root,
        &[
            "cat hosts-link",
            "cat dead",
            "cat dead/x",
            "cat *",
            "ls dead",
        ],
    );
    runs(root, &["cat main-link", "cat src/main.rs", "cat *.rs"]);
}

/// A real file and the common patterns run in a workspace with no link.
#[test]
fn plain_reads_and_patterns_run() {
    let workspace = plain_workspace();
    runs(
        workspace.path(),
        &[
            "cat src/main.rs",
            "cat *.rs",
            "cat src/*.rs",
            "cat *",
            "cat src/*",
            "cat src/*/x.rs",
            "cat src/**/*.rs",
            "cat **/*.rs",
            "cat src/[lm]*.rs",
            "cat src/ma?n.rs",
            "cat SRC/MAIN.RS",
            "wc -l src/*.rs docs/*",
            "rg TODO src",
            "rg TODO",
            "grep -r TODO src",
            "ls",
            "ls src",
            "ls -R",
            "git status",
        ],
    );
}

/// The shell lines a capped `read` names as its remedy (`capability-io`:
/// a range of a file `read` cannot open, a line found in it, a piece of one
/// long line) run without a question on a file of the workspace, by the
/// absolute path the remedy writes. They are `head`, `tail` and `grep`
/// because `sed` and `cut` are asked about here.
#[test]
fn the_shell_lines_a_capped_read_names_run() {
    let workspace = plain_workspace();
    let file = workspace.path().join("src").join("main.rs");
    let file = file.display();
    let lines = [
        format!("head -n 400 '{file}' | tail -n 200"),
        format!("grep -n main '{file}'"),
        format!("head -n 7 '{file}' | tail -n 1 | head -c 11900 | tail -c 3000"),
    ];
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    runs(workspace.path(), &lines);
}

/// Expanding a pattern crosses a link the pattern's own text does not show.
#[test]
fn a_pattern_that_crosses_a_link_out_asks() {
    let workspace = plain_workspace();
    let root = workspace.path();
    link_out(root, "out");
    symlink("/etc", root.join("src").join("a")).expect("a link");
    asks(
        root,
        &[
            "cat src/*/hosts",
            "cat src/?/hosts",
            "cat src/a*/hosts",
            "cat src/[a]/hosts",
            "cat src/**/hosts",
            "cat **/hosts",
            "cat src/*",
            "cat *",
            "cat o*",
            "cat out/*",
            "cat ou?/hosts",
            "cat [o]ut/hosts",
            "cat src/*.rs docs/* out/hosts",
        ],
    );
    // A link a pattern could not pick is not looked at: `*.rs` never names
    // `out`, and `docs/*` is a folder with no link.
    runs(
        root,
        &["cat *.rs", "cat docs/*", "cat src/m*.rs", "cat b.md"],
    );
}

/// A pattern that starts with a dot can pick `..`; one that does not cannot.
#[test]
fn a_dot_pattern_can_pick_the_parent() {
    // The folder above a tempdir is a temporary folder, which is inside, so
    // the places that count as inside here are the workspace alone.
    let workspace = plain_workspace();
    let root = resolve(workspace.path()).expect("the workspace");
    let inside = Inside(vec![root.clone()]);
    let expands = |folder: &Path, pattern: &str| {
        let segments = segments_of(pattern).expect("a pattern");
        expands_inside(folder, &segments, &inside, &mut 0, 0)
    };
    for pattern in [".*", ".*/x", ".[a]*", "[.]*", "[+-0]*", "\\.*", "\".\"*"] {
        assert!(!expands(&root, pattern), "{pattern} can pick ..");
        assert!(expands(&root.join("src"), pattern), "{pattern} below src");
    }
    for pattern in [
        "*", "?.rs", "[a]*", "[!a]*", "[a-z]*", "a\\*", "src", "*/x.rs",
    ] {
        assert!(expands(&root, pattern), "{pattern} never picks ..");
    }
}

/// A path that goes through a link and then `..` is the place above where the
/// link leads, not the workspace its spelling names: the guard keeps the `..`
/// where the line wrote it, and the disk check goes up from the link's target.
#[test]
fn a_dotdot_after_a_link_asks() {
    let workspace = plain_workspace();
    link_out(workspace.path(), "link");
    asks(
        workspace.path(),
        &[
            "cat link/../etc/hosts",
            "cat link/../../etc/hosts",
            "cat link/../docs/hosts",
            "cat ./link/./../etc/hosts",
            "cat src/../link/../etc/hosts",
        ],
    );
}

/// `pushd` moves to the folder after its options, so a read after it is placed
/// from there: through a link out of the workspace it asks, and inside it runs
/// (camiloazula/milo-guards#130). The workspace is a temporary folder,
/// which counts as inside, so the rows leave it through the link.
#[test]
fn a_read_after_pushd_is_placed_from_its_folder() {
    let workspace = plain_workspace();
    let root = workspace.path();
    link_out(root, "link");
    asks(
        root,
        &[
            "pushd -P /etc && cat hosts",
            "pushd -P ~/.ssh && cat id_rsa",
            "pushd -P link && cat hosts",
            "pushd -L link && cat hosts",
            "pushd -- link && cat hosts",
        ],
    );
    runs(
        root,
        &[
            "pushd -P src && cat main.rs",
            "pushd -P src/sub && cat ../lib.rs",
            "pushd -n link && cat a.rs",
        ],
    );
}

/// A redirect on a `cd` opens from where the line started, not where the `cd`
/// goes (camiloazula/milo-guards#131).
#[test]
fn a_redirect_on_a_cd_is_placed_from_where_the_line_starts() {
    let workspace = plain_workspace();
    let root = workspace.path();
    link_out(root, "link");
    asks(
        root,
        &["cd src/sub < link/hosts", "pushd src/sub < link/hosts"],
    );
    runs(root, &["cd src/sub < a.rs", "cd src < src/main.rs"]);
}

/// A substitution in a `cd`'s folder or redirect cannot be read, so the line
/// asks (camiloazula/milo-guards#140 is the guard's side of it).
#[test]
fn a_substitution_on_a_cd_asks() {
    let workspace = plain_workspace();
    let root = workspace.path();
    link_out(root, "link");
    asks(
        root,
        &[
            "cd src/sub < $(echo link/hosts)",
            "cd \"$(echo src/sub)\" < link/hosts",
            "f() { cd src/sub; }; f < link/hosts",
            "(cd src/sub) < link/hosts",
        ],
    );
}

/// A redirect on a group or a loop opens before its body runs a `cd`, so it is
/// placed from where the line was (camiloazula/milo-guards#141).
#[test]
fn a_redirect_on_a_group_that_runs_a_cd_asks() {
    let workspace = plain_workspace();
    let root = workspace.path();
    link_out(root, "link");
    asks(
        root,
        &[
            "{ cd src/sub; } < link/hosts",
            "for d in 1; do cd src/sub; done < link/hosts",
        ],
    );
    runs(
        root,
        &["{ cd src/sub; } < a.rs", "{ cd src; cd sub; } < b.md"],
    );
}

/// A script a redirected group, branch or loop writes is run from a folder a
/// `cd` in it may or may not have moved to, so running it is unknown and Auto
/// asks rather than running it unasked (camiloazula/milo-guards#153).
#[test]
fn a_script_written_by_a_compound_that_may_cd_asks_in_auto() {
    let workspace = plain_workspace();
    let root = workspace.path();
    for line in [
        "if test -d sub; then cd sub; else echo x; fi > x.sh; bash x.sh",
        "{ echo x; [ -d sub ] && cd sub; } > x.sh; bash x.sh",
        "echo x > x.sh; bash x.sh",
    ] {
        assert_eq!(
            stance_in(Mode::Auto, root, line, None),
            Stance::Ask,
            "{line}"
        );
    }
}

/// A `cd` that may not have run between writing a script and running it
/// leaves the line in either folder, so a run of a file with the written name
/// is unknown (camiloazula/milo-guards#157). A run of another name, and
/// an everyday line that moves and reads, still run.
#[test]
fn a_script_run_after_a_cd_that_may_not_have_run_asks_in_auto() {
    let workspace = plain_workspace();
    let root = workspace.path();
    for line in [
        "echo x > x.sh; false && cd s; bash x.sh",
        "echo x > x.sh; [ -d s ] && cd s; bash x.sh",
        "echo x > x.sh; [[ -d s ]] && cd s; bash x.sh",
        "echo x > x.sh; if [ -d s ]; then cd s; fi; bash x.sh",
        "echo x > x.sh; case $D in a) cd s;; esac; bash x.sh",
        "echo x > x.sh; for d in s; do cd $d; done; bash x.sh",
        "echo x > x.sh; builtin cd s || true; bash x.sh",
        "echo x > x.sh; cd s & bash x.sh",
    ] {
        assert_eq!(
            stance_in(Mode::Auto, root, line, None),
            Stance::Ask,
            "{line}"
        );
    }
    for line in [
        "echo x > x.sh; [ -d s ] && cd s; bash y.sh",
        "echo x > x.sh; [ -d s ] && cd s; cat a.rs",
        "[ -d src ] && cd src; ls",
        "cd src && cat main.rs > out.log && cd ..",
    ] {
        assert_eq!(
            stance_in(Mode::Auto, root, line, None),
            Stance::Run,
            "{line}"
        );
    }
}

/// A plain `cd` that fails leaves the line where it was, so the run after it
/// may be of the file the line just wrote (camiloazula/milo-guards#165). A run
/// of another name, a read, and a line with no earlier write still run.
#[test]
fn a_script_run_after_a_plain_cd_asks_in_auto() {
    let workspace = plain_workspace();
    let root = workspace.path();
    for line in [
        "echo x > x.sh; cd s; bash x.sh",
        "echo x > x.sh; pushd s; bash x.sh",
        "echo x > x.sh; chdir s; bash x.sh",
    ] {
        assert_eq!(
            stance_in(Mode::Auto, root, line, None),
            Stance::Ask,
            "{line}"
        );
    }
    for line in [
        "echo x > x.sh; cd s; bash y.sh",
        "echo x > x.sh; cd src; cat main.rs",
        "cd s && bash x.sh",
        "cd src; cd ..; ls",
        "cd src; cat main.rs > out.log; cd ..",
    ] {
        assert_eq!(
            stance_in(Mode::Auto, root, line, None),
            Stance::Run,
            "{line}"
        );
    }
}

/// PowerShell writes with a redirect written against the file name too: such
/// a line is no read (camiloazula/milo-guards#142).
#[test]
fn a_powershell_write_with_no_space_is_no_read() {
    let workspace = plain_workspace();
    let root = workspace.path();
    let paths = Paths::new(root, "/home/nobody", [root.to_path_buf()]);
    let stays =
        |line: &str| stays_inside(line, Shell::PowerShell, &paths, Path::new("/nowhere/.lulu"));
    for line in [
        "Get-Content a.rs >/etc/x",
        "Get-Content a.rs 1>/etc/x",
        "Get-Content a.rs *>/etc/x",
        "Get-Content a.rs > /etc/x",
    ] {
        assert!(!stays(line), "{line}");
    }
    assert!(stays("Get-Content a.rs"));
}

/// A `..` with no link before it, or after a link that stays in the workspace,
/// stays in the workspace.
#[test]
fn a_dotdot_that_stays_inside_runs() {
    let workspace = plain_workspace();
    let root = workspace.path();
    symlink(root.join("src/sub"), root.join("inner")).expect("a link");
    runs(
        root,
        &[
            "cat src/../a.rs",
            "cat src/sub/../../b.md",
            "cat src/missing/../main.rs",
            "cat inner/../main.rs",
        ],
    );
}

/// A walk that does not open links stays at its root; one that does asks.
#[test]
fn a_walk_asks_when_it_follows_links() {
    let workspace = plain_workspace();
    let root = workspace.path();
    link_out(root, "out");
    runs(
        root,
        &[
            "rg TODO src",
            "rg TODO",
            "grep -r TODO src",
            "find src -name x",
            "ls -R src",
            "git status",
        ],
    );
    asks(
        root,
        &[
            "grep -R TODO src",
            "grep -R TODO",
            "rg -L TODO src",
            "rg --follow TODO src",
            "find -L src",
            "ls src | xargs cat",
            "ls | xargs cat",
            "find src -name '*.rs' | xargs cat",
            "find src -exec cat {} +",
            "diff -r src docs",
        ],
    );
}

/// A link inside that leads inside is no leak.
#[test]
fn a_link_that_stays_inside_runs() {
    let workspace = plain_workspace();
    let root = workspace.path();
    symlink("src", root.join("alias")).expect("a link");
    symlink("../docs", root.join("src").join("up")).expect("a link");
    runs(
        root,
        &[
            "cat alias/main.rs",
            "cat alias/*.rs",
            "cat alias/*/x.rs",
            "cat src/up/hosts",
            "cat src/*/hosts",
            "cat *",
            "ls alias",
            "rg TODO alias",
        ],
    );
    // A loop of links inside the workspace is bounded, not followed forever.
    symlink(".", root.join("src").join("self")).expect("a link");
    runs(root, &["cat src/self/main.rs", "cat src/*/main.rs"]);
}

/// A place that is not there yet is judged by its nearest ancestor.
#[test]
fn a_path_that_is_not_there_is_judged_by_its_ancestor() {
    let workspace = plain_workspace();
    let root = workspace.path();
    runs(
        root,
        &[
            "cat missing",
            "cat missing/x",
            "cat src/missing/x",
            "cat a.rs/x",
        ],
    );
    link_out(root, "link");
    asks(
        root,
        &[
            "cat link/missing",
            "cat link/missing/deeper",
            "cat link/a/b/c",
        ],
    );
}

/// The shell's folder moved into a link: `ls` and `rg TODO` read it.
#[test]
fn a_shell_folder_inside_a_link_that_leaves_asks() {
    let workspace = plain_workspace();
    let root = workspace.path();
    link_out(root, "link");
    symlink("src", root.join("alias")).expect("a link");
    for line in [
        "ls",
        "ls -la",
        "rg TODO",
        "cat hosts",
        "git status",
        "cat *",
    ] {
        assert_eq!(
            stance_in(Mode::Manual, root, line, Some(&root.join("link"))),
            Stance::Ask,
            "{line}"
        );
    }
    for line in ["ls", "cat main.rs", "cat *.rs", "rg TODO"] {
        assert_eq!(
            stance_in(Mode::Manual, root, line, Some(&root.join("alias"))),
            Stance::Run,
            "{line}"
        );
    }
}
