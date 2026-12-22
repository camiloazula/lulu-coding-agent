//! Each search's places read back as written, and test code marked from any root.

use std::sync::Arc;

use capabilities_core::ToolCode;

use super::*;
use crate::changes::ChangeRecord;
use crate::state::Inner;
use crate::tools::ast_search::run_ast_search;
use crate::tools::detect_languages::run_detect_languages;
use crate::tools::read::run_read;
use crate::tools::repo_map::run_repo_map;
use crate::tools::text_search::{run_text_search_in, TextSearchArgsRef};

struct Tree {
    primary: tempfile::TempDir,
    _second: tempfile::TempDir,
    workspace: Vec<PathBuf>,
    second_root: String,
}

fn write(root: &Path, file: &str, body: &str) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

/// The primary root holds `sdk/agent/lib.rs` (the target) and a decoy at
/// `agent/lib.rs`; the second root holds `lib/other.rs`.
fn tree() -> Tree {
    let (primary, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(
        primary.path(),
        "sdk/agent/lib.rs",
        "pub fn marker_one() {}\n",
    );
    write(primary.path(), "sdk/agent/Cargo.toml", "[package]\n");
    write(primary.path(), "agent/lib.rs", "pub fn decoy() {}\n");
    write(second.path(), "lib/other.rs", "pub fn marker_two() {}\n");
    write(second.path(), "lib/Cargo.toml", "[package]\n");
    let workspace = vec![primary.path().to_path_buf(), second.path().to_path_buf()];
    Tree {
        second_root: second.path().to_str().unwrap().to_string(),
        primary,
        _second: second,
        workspace,
    }
}

/// What the real `read` returns for `named`, written as a result wrote it.
async fn read_back(workspace: &[PathBuf], named: &str) -> String {
    let inner = Arc::new(Inner::unsandboxed(workspace.to_vec()));
    let out = run_read(
        &inner,
        &ChangeRecord::default(),
        named.to_string(),
        None,
        None,
    )
    .await;
    assert_eq!(out.code, ToolCode::Ok, "read `{named}`: {}", out.to_json());
    out.data.expect("data").excerpt
}

/// The file of a hit line, `file:line: text`; on Windows an absolute one has
/// a `:` after its drive.
fn file_of(hit: &str) -> &str {
    let drive = if hit.get(1..3) == Some(":/") { 2 } else { 0 };
    let end = hit[drive..].find(':').map_or(hit.len(), |at| drive + at);
    &hit[..end]
}

fn text_search(workspace: &[PathBuf], path: Option<&str>) -> String {
    text_search_for("marker", workspace, path)
}

/// The hit lines of a literal search for `pattern`.
fn text_search_for(pattern: &str, workspace: &[PathBuf], path: Option<&str>) -> String {
    let args = TextSearchArgsRef {
        pattern,
        regex: false,
        case_insensitive: false,
        whole_word: false,
        context: None,
        include_globs: Vec::new(),
        exclude_globs: Vec::new(),
        path_arg: path,
        limit: None,
    };
    run_text_search_in(workspace, args).data.expect("data").hits
}

#[tokio::test]
async fn a_text_search_hit_reads_back_as_written() {
    let tree = tree();
    let hits = text_search(&tree.workspace, Some("sdk"));
    let first = hits.lines().next().expect("a hit");
    assert!(first.starts_with("sdk/agent/lib.rs:1: "), "{hits}");
    let excerpt = read_back(&tree.workspace, file_of(first)).await;
    assert!(excerpt.contains("marker_one"), "{excerpt}");

    // From the second root the path is absolute, and reads as well.
    let hits = text_search(&tree.workspace, Some(&tree.second_root));
    let first = hits.lines().next().expect("a hit");
    assert!(Path::new(file_of(first)).is_absolute(), "{hits}");
    let excerpt = read_back(&tree.workspace, file_of(first)).await;
    assert!(excerpt.contains("marker_two"), "{excerpt}");

    // With no path the primary's lines are as they were, and the second
    // root's follow them, by their absolute paths.
    let hits = text_search(&tree.workspace, None);
    assert!(hits.starts_with("sdk/agent/lib.rs:1: "), "{hits}");
    let other = hits.lines().find(|line| line.contains("other.rs")).unwrap();
    assert!(Path::new(file_of(other)).is_absolute(), "{hits}");
    let excerpt = read_back(&tree.workspace, file_of(other)).await;
    assert!(excerpt.contains("marker_two"), "{excerpt}");
}

#[tokio::test]
async fn context_lines_name_the_file_as_the_hit_does() {
    let tree = tree();
    write(
        tree.primary.path(),
        "sdk/agent/ctx.rs",
        "// above\nfn marker_ctx() {}\n// below\n",
    );
    let args = TextSearchArgsRef {
        pattern: "marker_ctx",
        regex: false,
        case_insensitive: false,
        whole_word: false,
        context: Some(1),
        include_globs: Vec::new(),
        exclude_globs: Vec::new(),
        path_arg: Some("sdk"),
        limit: None,
    };
    let hits = run_text_search_in(&tree.workspace, args)
        .data
        .expect("data")
        .hits;
    assert_eq!(
        hits,
        "sdk/agent/ctx.rs-1- // above\nsdk/agent/ctx.rs:2: fn marker_ctx() {}\n\
         sdk/agent/ctx.rs-3- // below"
    );
}

#[tokio::test]
async fn an_ast_search_hit_reads_back_as_written() {
    let tree = tree();
    let search = |path: Option<&str>| {
        run_ast_search(&tree.workspace, "pub fn $NAME() {}", "rust", path, None)
            .data
            .expect("data")
            .hits
    };
    let hits = search(Some("sdk"));
    let first = hits.lines().next().expect("a hit");
    assert!(first.starts_with("sdk/agent/lib.rs:1: "), "{hits}");
    let excerpt = read_back(&tree.workspace, file_of(first)).await;
    assert!(excerpt.contains("marker_one"), "{excerpt}");

    let hits = search(Some(&tree.second_root));
    let first = hits.lines().next().expect("a hit");
    assert!(Path::new(file_of(first)).is_absolute(), "{hits}");
    let excerpt = read_back(&tree.workspace, file_of(first)).await;
    assert!(excerpt.contains("marker_two"), "{excerpt}");

    let hits = search(None);
    assert!(hits.contains("agent/lib.rs:1: pub fn decoy() {}"), "{hits}");
    assert!(hits.contains("sdk/agent/lib.rs:1: "), "{hits}");
}

#[tokio::test]
async fn a_repo_map_row_reads_back_as_written() {
    let tree = tree();
    let map = |path: Option<&str>| {
        run_repo_map(&tree.workspace, path, None, None)
            .data
            .expect("data")
            .map
    };
    let rows = map(Some("sdk"));
    let first = rows.lines().next().expect("a row");
    assert!(
        first.starts_with("sdk/agent/lib.rs: marker_one:1"),
        "{rows}"
    );
    let file = first.split(": ").next().unwrap();
    let excerpt = read_back(&tree.workspace, file).await;
    assert!(excerpt.contains("marker_one"), "{excerpt}");

    let rows = map(Some(&tree.second_root));
    let file = rows.lines().next().unwrap().split(": ").next().unwrap();
    assert!(Path::new(file).is_absolute(), "{rows}");
    assert!(read_back(&tree.workspace, file)
        .await
        .contains("marker_two"));

    // At the root nothing changes.
    assert_eq!(
        map(None),
        "agent/lib.rs: decoy:1\nsdk/agent/lib.rs: marker_one:1"
    );
}

/// A map folded into directories names each as the `path` to send, and
/// the call it makes lists files that read back.
#[tokio::test]
async fn a_repo_map_directory_row_is_a_path_to_send() {
    let tree = tree();
    let body = (0..250)
        .map(|i| format!("pub fn symbol_{i}() {{}}"))
        .collect::<Vec<_>>()
        .join("\n");
    for file in ["sdk/big/x/one.rs", "sdk/big/x/two.rs", "sdk/big/y/three.rs"] {
        write(tree.primary.path(), file, &body);
    }
    for file in ["sdk/big/z/four.rs", "sdk/big/w/five.rs"] {
        write(tree.primary.path(), file, &body);
    }
    let folded = run_repo_map(&tree.workspace, Some("sdk/big"), None, Some(100_000));
    let data = folded.data.expect("data");
    let directories = data.directories.expect("the map folds");
    let rows: Vec<&str> = directories
        .lines()
        .map(|row| row.split(": ").next().unwrap())
        .collect();
    assert_eq!(
        rows,
        ["sdk/big/w", "sdk/big/x", "sdk/big/y", "sdk/big/z"],
        "{directories}"
    );
    // The summary's example is one of them, as it stands.
    assert!(
        folded.summary.contains("such as `sdk/big/w`"),
        "{}",
        folded.summary
    );

    let listed = run_repo_map(&tree.workspace, Some(rows[1]), None, Some(100_000))
        .data
        .expect("data");
    assert!(listed.directories.is_none());
    let file = listed
        .map
        .lines()
        .next()
        .unwrap()
        .split(": ")
        .next()
        .unwrap();
    assert_eq!(file, "sdk/big/x/one.rs");
    assert!(read_back(&tree.workspace, file).await.contains("symbol_0"));
}

/// The places a capped search names are `path` values as they stand: a
/// search of one finds the lines counted beside it.
#[test]
fn a_capped_search_names_places_that_search_as_written() {
    let tree = tree();
    let body = "marker line\n".repeat(150);
    for place in ["sdk/alpha/lines.txt", "sdk/beta/lines.txt"] {
        write(tree.primary.path(), place, &body);
    }
    for path in [Some("sdk"), None] {
        let args = TextSearchArgsRef {
            pattern: "marker line",
            regex: false,
            case_insensitive: false,
            whole_word: false,
            context: None,
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            path_arg: path,
            limit: None,
        };
        let out = run_text_search_in(&tree.workspace, args);
        let next = out.next.expect("a capped search says what to do next");
        // The first place, with its count: "`sdk/alpha` (150)".
        let (_, places) = next.split_once("matching lines: `").expect("the places");
        let place = places.split('`').next().expect("a place in backticks");
        assert!(place.starts_with("sdk/"), "{next}");
        let narrowed = text_search_for("marker line", &tree.workspace, Some(place));
        assert_eq!(narrowed.matches("lines.txt:").count(), 150, "{place}");
        assert!(narrowed.starts_with(place), "{narrowed}");
    }
}

#[tokio::test]
async fn a_language_location_reads_back_as_written() {
    let tree = tree();
    let location = |path: Option<&str>| {
        let data = run_detect_languages(&tree.workspace, path)
            .data
            .expect("data");
        data.ecosystems[0].location.clone()
    };
    let named = location(Some("sdk"));
    assert_eq!(named, "sdk/agent");
    assert!(read_back(&tree.workspace, &named)
        .await
        .contains("Cargo.toml"));

    let named = location(Some(&tree.second_root));
    assert!(Path::new(&named).is_absolute(), "{named}");
    assert!(read_back(&tree.workspace, &named)
        .await
        .contains("Cargo.toml"));

    // The primary root itself stays `.`, and `.` reads as the root.
    write(tree.primary.path(), "Cargo.toml", "[workspace]\n");
    let named = location(None);
    assert_eq!(named, ".");
    assert!(read_back(&tree.workspace, &named).await.contains("sdk"));
}

/// A hit is marked `[test]` by the path the line shows, so the same file
/// is marked from the folder it is searched in and from the root: a
/// search of `tests` must not lose the `tests` it shows.
#[test]
fn a_hit_is_marked_as_test_code_from_whichever_folder_was_searched() {
    let tree = tree();
    write(
        tree.primary.path(),
        "crates/io/tests/golden/x.rs",
        "// marker_golden\n",
    );
    write(
        tree.primary.path(),
        "crates/io/src/y.rs",
        "// marker_prod\n",
    );
    write(
        tree.primary.path(),
        "crates/io/src/z_test.rs",
        "// marker_named\n",
    );
    let ast = |path: Option<&str>| {
        run_ast_search(&tree.workspace, "pub fn $NAME() {}", "rust", path, None)
            .data
            .expect("data")
            .hits
    };
    for search in [
        Some("crates/io/tests"),
        Some("crates/io"),
        Some("crates"),
        None,
    ] {
        let hits = text_search_for("marker_", &tree.workspace, search);
        let line = |file: &str| {
            hits.lines()
                .find(|line| line.starts_with(file))
                .unwrap_or_else(|| panic!("{file} in {hits}"))
                .to_string()
        };
        if search != Some("crates/io/tests") {
            assert!(line("crates/io/src/y.rs").contains(":1: "), "{hits}");
            assert!(
                line("crates/io/src/z_test.rs").contains(":1 [test]: "),
                "{hits}"
            );
        }
        assert!(
            line("crates/io/tests/golden/x.rs").contains(":1 [test]: "),
            "searched {search:?}: {hits}"
        );
    }
    // The same for `ast_search`, which marks its hits the same way.
    write(
        tree.primary.path(),
        "crates/io/tests/golden/f.rs",
        "pub fn golden() {}\n",
    );
    for search in [Some("crates/io/tests"), None] {
        let hits = ast(search);
        let line = hits
            .lines()
            .find(|line| line.starts_with("crates/io/tests/golden/f.rs"))
            .unwrap_or_else(|| panic!("searched {search:?}: {hits}"));
        assert!(line.contains(":1 [test]: "), "searched {search:?}: {hits}");
    }
}

/// The hit line of `file` in `hits`.
fn hit_of<'a>(hits: &'a str, file: &str) -> &'a str {
    hits.lines()
        .find(|line| line.contains(file))
        .unwrap_or_else(|| panic!("{file} in {hits}"))
}

/// A file of a second workspace root is judged by its path from that root,
/// as a file of the primary root is: the same file is marked from its
/// root's top, from its `tests` folder and from a folder above both roots,
/// and a folder named `tests` above the root marks nothing of it.
#[test]
fn a_second_roots_files_are_marked_by_their_path_from_that_root() {
    let holder = tempfile::tempdir().unwrap();
    let primary = holder.path().join("project");
    let second = holder.path().join("tests").join("second");
    write(&primary, "src/a.rs", "// marker_a\n");
    write(&second, "lib/b.rs", "// marker_b\n");
    write(&second, "tests/c.rs", "// marker_c\n");
    let at = |path: &Path| path.to_str().unwrap().to_string();
    let searches = [at(&second), at(&second.join("tests")), at(holder.path())];
    let workspace = vec![primary, second.clone()];
    for search in &searches {
        let hits = text_search_for("marker_", &workspace, Some(search));
        // Under the root that holds it, `c.rs` is in `tests`, from any
        // search root; `b.rs` is not, whatever lies above the root.
        if search != &at(&second.join("tests")) {
            let hit_b = hit_of(&hits, "lib/b.rs");
            assert!(Path::new(file_of(hit_b)).is_absolute(), "{search}: {hits}");
            assert!(!hit_b.contains("[test]"), "{search}: {hits}");
        }
        let hit_c = hit_of(&hits, "tests/c.rs");
        assert!(Path::new(file_of(hit_c)).is_absolute(), "{search}: {hits}");
        assert!(hit_c.contains(":1 [test]: "), "{search}: {hits}");
        if search == &at(holder.path()) {
            assert!(!hit_of(&hits, "src/a.rs").contains("[test]"), "{hits}");
        }
    }
}

/// A file under no workspace root has only the path from the search root
/// to be judged by, never an absolute one.
#[test]
fn a_file_under_no_root_is_judged_by_its_path_from_the_search_root() {
    let holder = tempfile::tempdir().unwrap();
    let primary = holder.path().join("project");
    let outside = holder.path().join("tests").join("outside");
    write(&primary, "src/a.rs", "// marker_a\n");
    write(&outside, "lib/d.rs", "// marker_d\n");
    write(&outside, "tests/e.rs", "// marker_e\n");
    let search = outside.to_str().unwrap().to_string();
    let hits = text_search_for("marker_", &[primary], Some(&search));
    assert!(!hit_of(&hits, "lib/d.rs").contains("[test]"), "{hits}");
    assert!(
        hit_of(&hits, "tests/e.rs").contains(":1 [test]: "),
        "{hits}"
    );
}
