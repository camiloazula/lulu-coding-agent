//! Real files in temporary folders: the disk check of a workspace read.
//!
//! A tempdir is under a temporary folder, which counts as inside, so a link
//! that leaves the workspace points at `/etc`, which exists on macOS and
//! Linux and is no temporary place.

#![cfg(unix)]

use super::*;
use crate::policy::{judge, stance, Stance};
use crate::Mode;
use capabilities_core::CapabilityContext;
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
    let judged = judge(&ctx, "bash", &serde_json::json!({ "command": line }));
    stance(mode, judged.as_ref())
}

/// Every line must have the stance `want` in `Default`.
fn default_stance(workspace: &Path, lines: &[&str], want: &Stance) {
    for line in lines {
        assert_eq!(
            &stance_in(Mode::Default, workspace, line, None),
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
        expands_inside(folder, &segments, &inside, &mut 0)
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
/// link leads, and the guard gives it folded by its spelling (`link/..` is the
/// workspace). Waiting for the guard to say where a `..` came after: milo's
/// `effect_paths` has to keep it (see docs/design/approvals.md).
#[test]
#[ignore = "the guard folds `link/..` by spelling; needs milo to keep the `..`"]
fn a_dotdot_after_a_link_asks() {
    let workspace = plain_workspace();
    link_out(workspace.path(), "link");
    asks(
        workspace.path(),
        &["cat link/../etc/hosts", "cat link/../../etc/hosts"],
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
            stance_in(Mode::Default, root, line, Some(&root.join("link"))),
            Stance::Ask,
            "{line}"
        );
    }
    for line in ["ls", "cat main.rs", "cat *.rs", "rg TODO"] {
        assert_eq!(
            stance_in(Mode::Default, root, line, Some(&root.join("alias"))),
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
    assert!(expands_inside(&folder, &segments, &inside, &mut looked_at));
    assert!(looked_at > 0, "the entries are counted");
    let mut nearly_full = MAX_ENTRIES - 1;
    assert!(!expands_inside(
        &folder,
        &segments,
        &inside,
        &mut nearly_full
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
    assert_eq!(segments_of("A?.RS"), Some(vec![wild("a?.rs")]));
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

/// `*` and `?`, without regard to case, and not caring about a leading dot.
#[test]
fn a_wildcard_matches_names() {
    let matches = |pattern: &str, name: &str| {
        let pattern: Vec<char> = pattern.chars().collect();
        let name: Vec<char> = name.to_lowercase().chars().collect();
        wild_matches(&pattern, &name)
    };
    for (pattern, name, want) in [
        ("*", "", true),
        ("*", "a", true),
        ("*", ".hidden", true),
        ("*.rs", "a.rs", true),
        ("*.rs", "a.rs.bak", false),
        ("*.rs", "A.RS", true),
        ("a?c", "abc", true),
        ("a?c", "ac", false),
        ("a*b*c", "aXbYbZc", true),
        ("a*b*c", "aXbYbZ", false),
        ("**", "x", true),
        ("a*", "ba", false),
        ("*a", "ab", false),
        ("?", "", false),
        (".*", ".git", true),
        (".*", "git", false),
        (
            "*a*a*a*a*b",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            false,
        ),
    ] {
        assert_eq!(matches(pattern, name), want, "{pattern} against {name}");
    }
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
