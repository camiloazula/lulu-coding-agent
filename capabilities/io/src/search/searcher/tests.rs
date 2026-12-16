//! The structural searcher: patterns, the limit, files skipped, and polyglot searches.

use super::*;
use std::io::Write;
use std::path::PathBuf;
use tempfile::tempdir;

fn write_file(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let mut file = std::fs::File::create(&path).unwrap();
    file.write_all(body.as_bytes()).unwrap();
    path
}

#[test]
fn finds_function_definitions_by_pattern() {
    // ast-grep is strict about visibility: a bare
    // `fn $NAME($$$) { $$$ }` matches non-`pub` functions only.
    // The tool description tells the model to use the `pub` form
    // when it wants those too.
    let tmp = tempdir().unwrap();
    write_file(
        tmp.path(),
        "src/main.rs",
        r"
fn main() {}
fn helper() {}
struct Foo {}
",
    );
    let query = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
    let outcome = search(&query, tmp.path(), &SearchOptions::default());
    let names: Vec<&str> = outcome
        .hits
        .iter()
        .filter_map(|hit| hit.captures.get("NAME").map(String::as_str))
        .collect();
    assert!(names.contains(&"main"), "got {names:?}");
    assert!(names.contains(&"helper"), "got {names:?}");
    assert!(!names.contains(&"Foo"));
}

#[test]
fn matches_method_call_pattern() {
    let tmp = tempdir().unwrap();
    write_file(
        tmp.path(),
        "src/lib.rs",
        "pub fn run() { let x = foo.unwrap(); x.unwrap(); }\n",
    );
    let query = Query::new(Language::Rust, "$X.unwrap()").unwrap();
    let outcome = search(&query, tmp.path(), &SearchOptions::default());
    assert_eq!(outcome.hits.len(), 2);
    assert_eq!(outcome.files_scanned, 1, "one .rs file was parsed");
}

#[test]
#[expect(
    clippy::format_push_string,
    reason = "test fixture data; performance does not matter"
)]
fn respects_limit_option() {
    let tmp = tempdir().unwrap();
    let mut body = String::new();
    for i in 0..50 {
        body.push_str(&format!("fn f{i}() {{}}\n"));
    }
    write_file(tmp.path(), "src/lib.rs", &body);
    let query = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
    let outcome = search(
        &query,
        tmp.path(),
        &SearchOptions {
            text_budget: 256,
            limit: Some(5),
            max_file_bytes: 1024 * 1024,
        },
    );
    assert_eq!(outcome.hits.len(), 5);
}

#[test]
fn oversized_files_are_skipped() {
    let tmp = tempdir().unwrap();
    write_file(tmp.path(), "src/lib.rs", "fn helper() {}\n");
    let query = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
    let outcome = search(
        &query,
        tmp.path(),
        &SearchOptions {
            text_budget: 256,
            limit: Some(500),
            max_file_bytes: 4,
        },
    );
    assert!(
        outcome.hits.is_empty(),
        "file above the byte cap should be skipped"
    );
    assert_eq!(
        outcome.files_scanned, 0,
        "an oversized file is filtered out, not scanned"
    );
}

#[test]
fn unsupported_extensions_are_skipped() {
    let tmp = tempdir().unwrap();
    write_file(tmp.path(), "src/notes.md", "# notes\n");
    let query = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
    let outcome = search(&query, tmp.path(), &SearchOptions::default());
    assert!(outcome.hits.is_empty());
    assert_eq!(
        outcome.files_scanned, 0,
        "a non-Rust file is not a scanned Rust file"
    );
}

#[test]
fn unreadable_file_is_skipped_not_fatal() {
    // Regression: a file the walker/reader chokes on (here a non-UTF-8
    // `.rs`, standing in for a file changing under a concurrent build/git
    // op) must be SKIPPED, not abort the whole scan. Before the fix this
    // returned 0 hits (a silent empty result); now the good file's symbol
    // is still found.
    let tmp = tempdir().unwrap();
    write_file(tmp.path(), "good.rs", "fn good() {}\n");
    std::fs::write(tmp.path().join("bad.rs"), [0xff, 0xfe, 0x00, 0x01]).unwrap();
    let query = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
    let outcome = search(&query, tmp.path(), &SearchOptions::default());
    let names: Vec<&str> = outcome
        .hits
        .iter()
        .filter_map(|hit| hit.captures.get("NAME").map(String::as_str))
        .collect();
    assert!(names.contains(&"good"), "got {names:?}");
    // The unreadable file is filtered out before parsing, so only the
    // good file counts as scanned.
    assert_eq!(outcome.files_scanned, 1, "only the readable .rs is scanned");
}

#[test]
fn polyglot_python_function_definitions() {
    let tmp = tempdir().unwrap();
    write_file(
        tmp.path(),
        "src/app.py",
        r"
def main():
    print('hi')

def helper(x, y):
    return x + y

class Foo:
    pass
",
    );
    let query = Query::new(Language::Python, "def $NAME($$$): $$$").unwrap();
    let outcome = search(&query, tmp.path(), &SearchOptions::default());
    let names: Vec<&str> = outcome
        .hits
        .iter()
        .filter_map(|hit| hit.captures.get("NAME").map(String::as_str))
        .collect();
    assert!(names.contains(&"main"), "got {names:?}");
    assert!(names.contains(&"helper"), "got {names:?}");
    assert!(!names.contains(&"Foo"));
}

#[test]
fn polyglot_typescript_arrow_functions() {
    let tmp = tempdir().unwrap();
    write_file(
        tmp.path(),
        "src/app.ts",
        "const greet = (name: string) => `hi, ${name}`;\nconst add = (a: number, b: number) => a + b;\n",
    );
    let query = Query::new(Language::TypeScript, "const $NAME = ($$$) => $$$").unwrap();
    let outcome = search(&query, tmp.path(), &SearchOptions::default());
    let names: Vec<&str> = outcome
        .hits
        .iter()
        .filter_map(|hit| hit.captures.get("NAME").map(String::as_str))
        .collect();
    assert!(names.contains(&"greet"), "got {names:?}");
    assert!(names.contains(&"add"), "got {names:?}");
}

#[test]
fn search_all_finds_polyglot_symbols_in_one_run() {
    let tmp = tempdir().unwrap();
    write_file(tmp.path(), "src/lib.rs", "pub fn rust_fn() {}\n");
    write_file(tmp.path(), "src/app.py", "def py_fn(): pass\n");

    let q1 = Query::new(Language::Rust, "pub fn $NAME($$$) { $$$ }").unwrap();
    let q2 = Query::new(Language::Python, "def $NAME($$$): $$$").unwrap();

    let outcomes = search_all(&[&q1, &q2], tmp.path(), &SearchOptions::default());
    assert_eq!(outcomes.len(), 2);

    let rust_names: Vec<&str> = outcomes[0]
        .hits
        .iter()
        .filter_map(|hit| hit.captures.get("NAME").map(String::as_str))
        .collect();
    assert!(rust_names.contains(&"rust_fn"), "got {rust_names:?}");

    let py_names: Vec<&str> = outcomes[1]
        .hits
        .iter()
        .filter_map(|hit| hit.captures.get("NAME").map(String::as_str))
        .collect();
    assert!(py_names.contains(&"py_fn"), "got {py_names:?}");
}
