//! Real files in temporary folders: the disk check of a workspace read.
//!
//! A tempdir is under a temporary folder, which counts as inside, so a link
//! that leaves the workspace points at `/etc`, which exists on macOS and
//! Linux and is no temporary place.

#![cfg(unix)]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;
use crate::policy::{judge, stance, Stance};
use crate::Mode;
use capabilities_core::CapabilityContext;
use std::ffi::OsStr;
use std::os::unix::fs::symlink;

/// A workspace with a plain tree and no link.
fn plain_workspace() -> tempfile::TempDir {
    let workspace = tempfile::tempdir().expect("a workspace");
    let root = workspace.path();
    for folder in ["src", "src/sub", "docs"] {
        fs::create_dir_all(root.join(folder)).expect("a folder");
    }
    for file in [
        "a.rs",
        "b.md",
        "src/main.rs",
        "src/lib.rs",
        "src/sub/x.rs",
        "docs/hosts",
    ] {
        fs::write(root.join(file), "x\n").expect("a file");
    }
    workspace
}

/// The stance of `line` in `mode` for a workspace, run from `cwd` when given.
fn stance_in(mode: Mode, workspace: &Path, line: &str, cwd: Option<&Path>) -> Stance {
    let mut ctx = CapabilityContext::detached();
    ctx.workspace_dirs = std::sync::Arc::from(vec![workspace.to_path_buf()]);
    if let Some(cwd) = cwd {
        let started = capabilities_core::shell_cwd(&ctx, workspace);
        *started.lock().expect("the shell folder") = cwd.to_path_buf();
    }
    let judged = judge(
        &ctx,
        mode,
        "bash",
        false,
        &serde_json::json!({ "command": line }),
    );
    stance(mode, judged.as_ref())
}

/// Every line must have the stance `want` in `Manual`.
fn default_stance(workspace: &Path, lines: &[&str], want: &Stance) {
    for line in lines {
        assert_eq!(
            &stance_in(Mode::Manual, workspace, line, None),
            want,
            "{line}"
        );
    }
}

fn runs(workspace: &Path, lines: &[&str]) {
    default_stance(workspace, lines, &Stance::Run);
}

fn asks(workspace: &Path, lines: &[&str]) {
    default_stance(workspace, lines, &Stance::Ask);
}

/// A link inside the workspace that leaves it.
fn link_out(workspace: &Path, name: &str) {
    symlink("/etc", workspace.join(name)).expect("a link");
}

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

/// Auto and Bypass do not read the effect, so the disk check is not theirs.
#[test]
fn auto_and_bypass_still_run_a_read_through_a_link() {
    let workspace = plain_workspace();
    link_out(workspace.path(), "link");
    for line in ["cat link/hosts", "grep -R x .", "cat *"] {
        for mode in [Mode::Auto, Mode::Bypass] {
            assert_eq!(
                stance_in(mode, workspace.path(), line, None),
                Stance::Run,
                "{mode:?} {line}"
            );
        }
    }
}

/// A temporary folder counts as inside, as the guard counts it, through a link
/// too; a lulu folder that is a link out does not make its target inside.
#[test]
fn a_link_to_a_temporary_folder_runs_and_a_lulu_link_out_asks() {
    let workspace = plain_workspace();
    let root = workspace.path();
    let other = tempfile::tempdir().expect("another temporary folder");
    fs::write(other.path().join("note"), "x\n").expect("a file");
    symlink(other.path(), root.join("tmp-link")).expect("a link");
    runs(
        root,
        &["cat tmp-link/note", "cat tmp-link/*", "ls tmp-link"],
    );
    symlink("/etc", root.join(".lulu")).expect("a link");
    asks(root, &["cat .lulu/hosts", "ls .lulu"]);
}

/// A folder the disk will not list cannot be confirmed.
#[test]
fn a_folder_that_cannot_be_listed_asks() {
    use std::os::unix::fs::PermissionsExt;
    let workspace = plain_workspace();
    let root = workspace.path();
    let closed = root.join("closed");
    fs::create_dir(&closed).expect("a folder");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("closed");
    // A process that may list it anyway (root) has nothing to show.
    if fs::read_dir(&closed).is_err() {
        asks(root, &["cat closed/*", "cat closed/x", "cat */x"]);
    }
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).expect("opened");
}

/// More entries than there is room to look at is a line that cannot be
/// confirmed.
#[test]
fn a_pattern_over_too_many_entries_asks() {
    let workspace = plain_workspace();
    let inside = Inside::new(
        &Paths::new(
            workspace.path(),
            "/home/nobody",
            [workspace.path().to_path_buf()],
        ),
        Path::new("/nowhere/.lulu"),
    );
    let segments = segments_of("*.rs").expect("a pattern");
    let folder = resolve(workspace.path()).expect("the workspace");
    let mut looked_at = 0;
    assert!(expands_inside(
        &folder,
        &segments,
        &inside,
        &mut looked_at,
        0
    ));
    assert!(looked_at > 0, "the entries are counted");
    let mut nearly_full = MAX_ENTRIES - 1;
    assert!(!expands_inside(
        &folder,
        &segments,
        &inside,
        &mut nearly_full,
        0
    ));
}

/// What counts as inside: the workspace folders and the Lulu home as the disk
/// names them, and the temporary folders; the home folder and a folder named
/// like the workspace are not.
#[test]
fn inside_is_the_workspace_the_lulu_home_and_the_temporary_folders() {
    let workspace = plain_workspace();
    let root = resolve(workspace.path()).expect("the workspace");
    let paths = Paths::new(
        workspace.path(),
        "/lulu-home-folder",
        [workspace.path().to_path_buf()],
    );
    let inside = Inside::new(&paths, Path::new("/lulu-settings/.lulu"));
    assert!(inside.holds(&root.join("src/main.rs")));
    assert!(inside.holds(&root));
    assert!(inside.holds(Path::new("/lulu-settings/.lulu/config.yaml")));
    assert!(!inside.holds(Path::new("/lulu-settings/other")));
    assert!(!inside.holds(Path::new("/lulu-home-folder/.ssh/id_rsa")));
    assert!(!inside.holds(Path::new("/etc/hosts")));
    let folder = Inside(vec![PathBuf::from("/lulu-workspace")]);
    assert!(folder.holds(Path::new("/lulu-workspace/x")));
    assert!(
        !folder.holds(Path::new("/lulu-workspace-sibling/x")),
        "a prefix of a name is not a folder"
    );
    if !cfg!(windows) {
        // As the disk names them: `/tmp` is `/private/tmp` on a Mac.
        for folder in ["/tmp", "/var/tmp", "/var/folders"] {
            let place = resolve(&Path::new(folder).join("x")).expect(folder);
            assert!(inside.holds(&place), "{folder}");
        }
    }
}

/// A line the guard has no list of paths for cannot be confirmed.
#[test]
fn a_line_with_no_list_of_paths_is_not_confirmed() {
    let workspace = plain_workspace();
    let paths = Paths::new(
        workspace.path(),
        "/home/nobody",
        [workspace.path().to_path_buf()],
    );
    for line in ["mkdir build", "cat $f", "./script.sh", "cat a > b"] {
        assert!(
            !stays_inside(line, Shell::Posix, &paths, Path::new("/nowhere/.lulu")),
            "{line}"
        );
    }
    assert!(stays_inside(
        "cat src/main.rs",
        Shell::Posix,
        &paths,
        Path::new("/nowhere/.lulu")
    ));
}

/// The parts of a pattern, and which ones this module cannot follow.
#[test]
fn a_pattern_is_cut_into_parts() {
    use Segment::{Any, Deep, Name, Wild};
    let wild = |text: &str| Wild(text.chars().collect());
    assert_eq!(segments_of("*.rs"), Some(vec![wild("*.rs")]));
    assert_eq!(segments_of("*"), Some(vec![wild("*")]));
    assert_eq!(
        segments_of("*/x.rs"),
        Some(vec![wild("*"), Name("x.rs".into())])
    );
    assert_eq!(
        segments_of("**/x.rs"),
        Some(vec![Deep, Name("x.rs".into())])
    );
    assert_eq!(segments_of("A*.RS"), Some(vec![wild("A*.RS")]));
    // A `?` is a character in one locale and a byte in another.
    assert_eq!(segments_of("A?.RS"), Some(vec![Any { dots: false }]));
    assert_eq!(segments_of("?"), Some(vec![Any { dots: false }]));
    assert_eq!(
        segments_of("a//b"),
        Some(vec![Name("a".into()), Name("b".into())])
    );
    assert_eq!(segments_of("[ab]*"), Some(vec![Any { dots: false }]));
    assert_eq!(segments_of("[.]*"), Some(vec![Any { dots: true }]));
    assert_eq!(segments_of("\\.*"), Some(vec![Any { dots: true }]));
    assert_eq!(segments_of("a\\*b"), Some(vec![Any { dots: false }]));
    for pattern in ["***/x", "a/{b,c}", "@(a|b)/x", "a/(b)", "{a/b,c}"] {
        assert_eq!(segments_of(pattern), None, "{pattern}");
    }
}

/// `*` and plain characters of any case, not caring about a leading dot, and
/// never by length: a name is read a character at a time.
#[test]
fn a_wildcard_matches_names() {
    let matches = |pattern: &str, name: &str| {
        let pattern: Vec<char> = pattern.chars().collect();
        wild_matches(&pattern, OsStr::new(name))
    };
    for (pattern, name, want) in [
        ("*", "", true),
        ("*", "a", true),
        ("*", ".hidden", true),
        ("*.rs", "a.rs", true),
        ("*.rs", "a.rs.bak", false),
        ("*.rs", "A.RS", true),
        ("a*b*c", "aXbYbZc", true),
        ("a*b*c", "aXbYbZ", false),
        ("**", "x", true),
        ("a*", "ba", false),
        ("*a", "ab", false),
        (".*", ".git", true),
        (".*", "git", false),
        ("*\u{130}*", "\u{130}", true),
        ("*", "\u{130}", true),
        ("*a*a*a*a*b", &"a".repeat(60), false),
    ] {
        assert_eq!(matches(pattern, name), want, "{pattern} against {name}");
    }
}

/// `**` is `*` in a shell with no `globstar` (bash's default, and `sh` on a
/// Mac): one level, through a link. It asks for a link folder the recursive
/// reading would skip.
#[test]
fn a_double_star_is_also_read_as_a_single_one() {
    let workspace = plain_workspace();
    let root = workspace.path();
    fs::create_dir(root.join("other")).expect("a folder");
    symlink("/etc/hosts", root.join("other").join("hosts")).expect("a link");
    symlink("../other", root.join("src").join("alias")).expect("a link");
    asks(
        root,
        &[
            "cat src/**/hosts",
            "cat **/hosts",
            "cat src/**/*",
            "cat **/*",
        ],
    );
    // `src/**` lists `alias`, a folder inside, and reads no file through it.
    runs(root, &["cat src/**"]);
    // `**` below the root reaches `other`, whose `hosts` leads out.
    asks(root, &["cat **"]);
    // Without that link folder the same lines run.
    let plain = plain_workspace();
    runs(
        plain.path(),
        &["cat src/**/x.rs", "cat **/x.rs", "cat src/**", "cat **"],
    );
}

/// A name whose lower case is longer than itself (`İ` is two characters in
/// lower case) is one character for `?`.
#[test]
fn a_character_that_changes_length_in_case_is_one_character() {
    let workspace = plain_workspace();
    symlink("/etc", workspace.path().join("\u{130}")).expect("a link");
    asks(
        workspace.path(),
        &[
            "cat ?/hosts",
            "cat */hosts",
            "cat \u{130}/hosts",
            "cat *\u{130}*/hosts",
        ],
    );
}

/// A name that is not text is one the matcher cannot read: it may match any
/// pattern, and the real name is the one looked at.
#[test]
fn a_name_that_is_not_text_may_match() {
    use std::os::unix::ffi::OsStrExt;
    let bytes = OsStr::from_bytes(b"a\xffb");
    for pattern in ["*", "*.rs", "a*", "x*y"] {
        let pattern: Vec<char> = pattern.chars().collect();
        assert!(wild_matches(&pattern, bytes), "{pattern:?}");
    }
}

/// Linux names a file by any bytes (a Mac's disk refuses these names).
#[cfg(target_os = "linux")]
#[test]
fn a_link_with_a_name_that_is_not_text_asks() {
    use std::os::unix::ffi::OsStrExt;
    let workspace = plain_workspace();
    let root = workspace.path();
    symlink("/etc/hosts", root.join(OsStr::from_bytes(b"\xff"))).expect("a link");
    asks(root, &["cat *", "cat *.rs", "cat ?", "cat src/../*"]);
}

/// A name that was listed and is gone cannot be confirmed; a name a pattern
/// spells that is not there is no read.
#[test]
fn an_entry_that_is_gone_is_not_inside() {
    let workspace = plain_workspace();
    let inside = Inside(vec![resolve(workspace.path()).expect("the workspace")]);
    let folder = resolve(workspace.path()).expect("the workspace");
    assert!(checked_entry(&folder, OsStr::new("gone"), &inside, false).is_some());
    assert!(checked_entry(&folder, OsStr::new("gone"), &inside, true).is_none());
    assert!(checked_entry(&folder, OsStr::new("a.rs"), &inside, true).is_some());
}

/// A folder a pattern expands in that is not there has no match: it is judged
/// as a missing path, by its nearest folder that is.
#[test]
fn a_pattern_in_a_folder_that_is_not_there_runs() {
    let workspace = plain_workspace();
    let root = workspace.path();
    runs(
        root,
        &[
            "cat missing/*.rs",
            "cat missing/*/x",
            "cat src/missing/**",
            "cat a.rs/*",
        ],
    );
    link_out(root, "link");
    asks(root, &["cat link/missing/*.rs", "cat link/*.rs"]);
}

/// Each entry looked at is counted once, and the room is the line's, for all
/// its patterns together.
#[test]
fn each_entry_is_counted_once_for_the_whole_line() {
    let workspace = plain_workspace();
    let root = resolve(workspace.path()).expect("the workspace");
    let inside = Inside(vec![root.clone()]);
    let segments = segments_of("*").expect("a pattern");
    let mut looked_at = 0;
    assert!(expands_inside(&root, &segments, &inside, &mut looked_at, 0));
    // The listing, and `a.rs`, `b.md`, `docs` and `src`.
    assert_eq!(looked_at, 5, "the listing and its four entries");
    assert!(expands_inside(&root, &segments, &inside, &mut looked_at, 0));
    assert_eq!(looked_at, 10, "a second pattern spends from the same room");
    // Two patterns of one line: `*` here (a listing and 4 entries) and `docs/*` (a listing and 1).
    let paths = Paths::new(&root, "/home/nobody", [root.clone()]);
    let inside = Inside::new(&paths, Path::new("/nowhere/.lulu"));
    let reads = effect_paths("cat * docs/*", Shell::Posix, &paths).expect("a list");
    assert_eq!(reads.len(), 2);
    let with_room = |room: usize| {
        let mut spent = MAX_ENTRIES - room;
        reads
            .iter()
            .all(|read| read_stays_inside(read, &inside, &mut spent))
    };
    assert!(with_room(7));
    assert!(!with_room(6));
}

/// Only `Manual` reads a line's effect, so only there is the disk looked at:
/// the effect of the same line is `Beyond` there and what the guard said in
/// the other modes.
#[test]
fn the_disk_is_only_looked_at_in_default() {
    let workspace = plain_workspace();
    link_out(workspace.path(), "link");
    let mut ctx = CapabilityContext::detached();
    ctx.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
    let effect_in = |mode: Mode| match judge(
        &ctx,
        mode,
        "bash",
        false,
        &serde_json::json!({ "command": "cat link/hosts" }),
    ) {
        Some(crate::policy::Judged::Shell { effect, .. }) => effect,
        other => panic!("a shell line is judged: {other:?}"),
    };
    use milo_guards::shell::{Effect, Reach};
    assert_eq!(effect_in(Mode::Manual), Effect::ReadsOnly(Reach::Beyond));
    assert_eq!(effect_in(Mode::Auto), Effect::ReadsOnly(Reach::Workspace));
    assert_eq!(effect_in(Mode::Bypass), Effect::ReadsOnly(Reach::Workspace));
}

/// A pattern with thousands of parts must not recurse its way off the stack
/// (it once ended the whole process): it is a line that cannot be confirmed.
/// The lines are built here, with no shell, and run on a thread with a small
/// stack. A stack that overflows aborts the whole test process, so that abort is
/// the failure signal: nothing here can catch it.
#[test]
fn a_pattern_with_too_many_parts_asks_without_overflowing() {
    let workspace = plain_workspace();
    fs::create_dir(workspace.path().join("empty")).expect("a folder");
    let root = workspace.path().to_path_buf();
    let deep_stars = format!("cat empty/{}x", "**/".repeat(6000));
    let dots = format!("cat *{}/x", "/.".repeat(20_000));
    let just_under = format!("cat src/{}x.rs", "*/".repeat(MAX_PARTS - 2));
    assert_eq!(
        segments_of(&"*/".repeat(MAX_PARTS)).map(|s| s.len()),
        Some(MAX_PARTS)
    );
    assert_eq!(segments_of(&"*/".repeat(MAX_PARTS + 1)), None);
    let stances = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            [deep_stars, dots, just_under].map(|line| stance_in(Mode::Manual, &root, &line, None))
        })
        .expect("a thread")
        .join()
        .expect("the thread panicked");
    assert_eq!(stances, [Stance::Ask, Stance::Ask, Stance::Run]);
}

/// Every visit is a look, an empty folder and `.` and `..` too, so a pattern of
/// `**` parts over a hundred empty folders ends when the room is spent, fast,
/// and asks (it once took seconds). The line is 63 parts and 100 folders.
#[test]
fn an_empty_listing_is_a_look_too() {
    let workspace = plain_workspace();
    let root = workspace.path();
    for at in 0..100 {
        fs::create_dir_all(root.join("e").join(format!("d{at}"))).expect("a folder");
    }
    let line = format!("cat e/{}x", "**/".repeat(MAX_PARTS - 2));
    let started = std::time::Instant::now();
    assert_eq!(stance_in(Mode::Manual, root, &line, None), Stance::Ask);
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(1), "took {took:?}");
    // The same over `.` parts: each `.` and `..` it names is a look.
    let dots = format!("cat e/*{}x", "/.*".repeat(MAX_PARTS - 2));
    let started = std::time::Instant::now();
    assert_eq!(stance_in(Mode::Manual, root, &dots, None), Stance::Ask);
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(1), "took {took:?}");
}

/// A walk below a `**` nests once for each folder level, and a disk's folders
/// go deeper than a stack: past 256 levels the line cannot be confirmed.
#[test]
fn a_walk_past_256_levels_asks() {
    let chain = |levels: usize| {
        let workspace = plain_workspace();
        let deep = "a/".repeat(levels);
        fs::create_dir_all(workspace.path().join("t").join(&deep)).expect("a chain of folders");
        workspace
    };
    // The sizes are fixed, never the cap's own: a chain of 300 is a small disk.
    const { assert!(MAX_DEPTH < 300 && 128 < MAX_DEPTH) };
    let short = chain(10);
    runs(short.path(), &["cat t/**/x", "cat t/**"]);
    let long = chain(300);
    asks(long.path(), &["cat t/**/x", "cat t/**"]);
    // Just under the cap, with room to spare, still runs.
    let near = chain(128);
    runs(near.path(), &["cat t/**/x"]);
}

/// The disk answer for a path: links followed, the rest put back, and a link
/// that leads nowhere is not an answer.
#[test]
fn a_path_resolves_by_its_deepest_part_that_is_there() {
    let workspace = plain_workspace();
    let root = resolve(workspace.path()).expect("the workspace");
    symlink("src", workspace.path().join("alias")).expect("a link");
    symlink("/lulu-nowhere", workspace.path().join("dead")).expect("a link");
    assert_eq!(
        resolve(&root.join("src/main.rs")),
        Some(root.join("src/main.rs"))
    );
    assert_eq!(
        resolve(&root.join("alias/main.rs")),
        Some(root.join("src/main.rs"))
    );
    assert_eq!(
        resolve(&root.join("alias/gone/x")),
        Some(root.join("src/gone/x"))
    );
    assert_eq!(resolve(&root.join("a.rs/x")), Some(root.join("a.rs/x")));
    assert_eq!(resolve(&root.join("src/../docs")), Some(root.join("docs")));
    assert_eq!(resolve(&root.join("dead")), None);
    assert_eq!(resolve(&root.join("dead/x")), None);
}
