//! The code standard's rules that clippy cannot check (GUIDELINES.md, "Code
//! standard"), as ratchets: every Rust file of the workspace (`clients/`,
//! `sdk/`, `capabilities/`, `examples/`, without `target/` and fixture data)
//! is counted, and the counts must equal `code_standard/baseline.tsv`, one
//! `rule<TAB>key<TAB>count` row per key. A count that grows fails, so new code
//! keeps the rules; a count that shrinks fails too, until its row is lowered,
//! so the baseline only goes down and keeps no stale row.
//!
//! | Rule | Key | Count |
//! |---|---|---|
//! | `T5-lines`: a file over 800 lines, tests included | file | 1 |
//! | `T2-fields`: a struct with more than 20 named fields | `file:Type` | fields |
//! | `T1-foreign-impl`: an inherent `impl` outside the file declaring the type | `package::Type` | files |
//! | `N2-file`: a file name used twice in a package, but [`SHARED_FILE_NAMES`] | `package::name.rs` | files |
//! | `N2-type`: a struct, enum, union or trait name declared twice in a package | `package::Name` | declarations |
//! | `N3-audit-tag`: an audit tag, `C`, `H`, `M` or `L` and a number in brackets | file | tags |
//! | `N3-rule-number`: a rule number in a name (`r11_feedback`, `mod r12`, `r11.rs`) | file | names |
//! | `E1-string-error`: a `pub fn` returning `Result<_, String>` | file | functions |
//! | `E5-raw-key`: a key matched outside `clients/app/src/keymap.rs` | file | reads |
//! | `E3-poison`: a poisoned lock taken back by hand | file | sites |
//! | `E3-char-boundary`: an `is_char_boundary` call | file | calls |
//! | `inner-allow`: an inner `#![allow(…)]` | file | attributes |
//! | `expect-<lint>`: a limit silenced with `#[expect(clippy::<lint>)]` | file | lints |
//!
//! T1, N2, E1 and E5 read production code only: not a test file (`tests.rs`,
//! `*_tests.rs`, or under a `tests` or `*_tests` folder) and not a
//! `#[cfg(test)]` item. The other rules count test code too.
//!
//! `UPDATE_GOLDEN=1 cargo test -p lulu --test code_standard` rewrites the
//! baseline from the code.

#![expect(
    clippy::expect_used,
    reason = "test harness: an unreadable file or a broken baseline should fail the test loudly"
)]

#[path = "code_standard/items.rs"]
mod items;
#[path = "code_standard/planted.rs"]
mod planted;
#[path = "code_standard/ratchet.rs"]
mod ratchet;
#[path = "code_standard/tokens.rs"]
mod tokens;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use ratchet::Rows;

/// The folders scanned, from the repository root.
const ROOTS: &[&str] = &["clients", "sdk", "capabilities", "examples"];

/// Folders never scanned: build output and fixture data.
const SKIPPED_FOLDERS: &[&str] = &["target", "fixtures"];

/// The baseline, from the repository root.
const BASELINE: &str = "clients/cli/tests/code_standard/baseline.tsv";

/// A file may have at most this many lines (T5).
const MAX_LINES: usize = 800;

/// File names a package may use more than once (N2): each names its folder's
/// role, not its subject.
const SHARED_FILE_NAMES: &[&str] = &["mod.rs", "lib.rs", "main.rs", "tests.rs", "build.rs"];

/// The one file that may match raw keys (E5).
const KEYMAP: &str = "clients/app/src/keymap.rs";

/// A Rust file, its path and package folder relative to the repository root,
/// with `/` between folders.
pub(crate) struct SourceFile {
    pub(crate) path: String,
    pub(crate) package: String,
    pub(crate) text: String,
}

/// What one file counts: its own rows, and what the package-wide rules (T1,
/// N2) need from it.
#[derive(Default)]
struct FileReport {
    rows: Vec<(String, String, usize)>,
    production: bool,
    declared: Vec<String>,
    inherent_impls: Vec<String>,
}

/// A test file: `tests.rs`, `*_tests.rs`, or under a `tests` or `*_tests`
/// folder.
pub(crate) fn is_test_file(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let name = parts.pop().unwrap_or_default();
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || parts
            .iter()
            .any(|folder| *folder == "tests" || folder.ends_with("_tests"))
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root")
        .to_path_buf()
}

/// Every Rust file under [`ROOTS`].
fn workspace_sources(root: &Path) -> Vec<SourceFile> {
    let mut found = Vec::new();
    for top in ROOTS {
        collect(root, &root.join(top), "", &mut found);
    }
    found
}

fn collect(root: &Path, dir: &Path, package: &str, found: &mut Vec<SourceFile>) {
    let relative = |path: &Path| {
        let relative = path.strip_prefix(root).expect("under the root");
        relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    };
    let package = if dir.join("Cargo.toml").is_file() {
        relative(dir)
    } else {
        package.to_string()
    };
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("a source folder")
        .map(|entry| entry.expect("a folder entry").path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let name = name.unwrap_or_default();
        if path.is_dir() {
            if !name.starts_with('.') && !SKIPPED_FOLDERS.contains(&name.as_str()) {
                collect(root, &path, &package, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(SourceFile {
                path: relative(&path),
                package: package.clone(),
                text: fs::read_to_string(&path).expect("a source file"),
            });
        }
    }
}

/// The rows of every rule over `files`, or the files `syn` cannot parse.
pub(crate) fn observe(files: &[SourceFile]) -> Result<Rows, Vec<String>> {
    let workers = thread::available_parallelism().map_or(4, usize::from);
    let chunk = files.len().div_ceil(workers).max(1);
    let reports: Vec<Result<FileReport, String>> = thread::scope(|scope| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| scope.spawn(move || part.iter().map(file_report).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("a scanning thread"))
            .collect()
    });
    let mut failures = Vec::new();
    let mut parsed = Vec::new();
    for (file, report) in files.iter().zip(reports) {
        match report {
            Ok(report) => parsed.push((file, report)),
            Err(why) => failures.push(why),
        }
    }
    if !failures.is_empty() {
        return Err(failures);
    }
    let mut rows = Rows::new();
    for (_, report) in &parsed {
        for (rule, key, count) in &report.rows {
            rows.insert((rule.clone(), key.clone()), *count);
        }
    }
    for (rule, key, count) in package_rows(&parsed) {
        rows.insert((rule, key), count);
    }
    Ok(rows)
}

/// The rows one file has on its own.
fn file_report(file: &SourceFile) -> Result<FileReport, String> {
    let stream: proc_macro2::TokenStream = file
        .text
        .parse()
        .map_err(|error| format!("{}: {error}", file.path))?;
    let syntax: syn::File =
        syn::parse2(stream.clone()).map_err(|error| format!("{}: {error}", file.path))?;
    let test_file = is_test_file(&file.path);
    let facts = items::facts(&syntax, test_file);
    let app_production = file.package == "clients/app" && !test_file && file.path != KEYMAP;
    let counts = tokens::count(&stream, app_production);
    let mut report = FileReport {
        production: !test_file,
        declared: facts.declared,
        inherent_impls: facts.inherent_impls,
        ..FileReport::default()
    };
    let mut row = |rule: &str, count: usize| {
        if count > 0 {
            report
                .rows
                .push((rule.to_string(), file.path.clone(), count));
        }
    };
    let lines = file.text.lines().count();
    // Whether a file is over, not by how much: an edit to a long file that
    // keeps it long changes no row.
    row("T5-lines", usize::from(lines > MAX_LINES));
    row("N3-audit-tag", audit_tags(&file.text));
    let name = file.path.rsplit('/').next().unwrap_or_default();
    let named_by_number = name.strip_suffix(".rs").is_some_and(tokens::is_rule_number);
    row(
        "N3-rule-number",
        counts.rule_numbers + usize::from(named_by_number),
    );
    row("E1-string-error", facts.string_errors);
    row("E5-raw-key", counts.raw_keys);
    row("E3-poison", counts.poison_recoveries);
    row("E3-char-boundary", counts.char_boundaries);
    row("inner-allow", counts.inner_allows);
    for (lint, count) in counts.expects {
        row(&format!("expect-{lint}"), count);
    }
    for (name, fields) in facts.big_structs {
        report
            .rows
            .push(("T2-fields".into(), format!("{}:{name}", file.path), fields));
    }
    Ok(report)
}

/// N3: audit tags, a severity (`C`, `H`, `M` or `L`) and one or two digits
/// in round brackets, anywhere in the text: a finding's number means nothing
/// to a reader without the audit.
pub(crate) fn audit_tags(text: &str) -> usize {
    let bytes = text.as_bytes();
    (0..bytes.len())
        .filter(|&at| {
            bytes[at] == b'('
                && bytes
                    .get(at + 1)
                    .is_some_and(|level| b"CHML".contains(level))
                && {
                    let digits = bytes[at + 2..]
                        .iter()
                        .take_while(|byte| byte.is_ascii_digit())
                        .count();
                    (1..=2).contains(&digits) && bytes.get(at + 2 + digits) == Some(&b')')
                }
        })
        .count()
}

/// The package-wide rows: T1 and N2, over production files.
fn package_rows(parsed: &[(&SourceFile, FileReport)]) -> Vec<(String, String, usize)> {
    let mut by_package: BTreeMap<&str, Vec<(&SourceFile, &FileReport)>> = BTreeMap::new();
    for (file, report) in parsed {
        if report.production {
            by_package
                .entry(&file.package)
                .or_default()
                .push((file, report));
        }
    }
    let mut rows = Vec::new();
    for (package, files) in by_package {
        let mut names: BTreeMap<&str, usize> = BTreeMap::new();
        let mut types: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut declarations: BTreeMap<&str, usize> = BTreeMap::new();
        for (file, report) in &files {
            let name = file.path.rsplit('/').next().unwrap_or_default();
            if !SHARED_FILE_NAMES.contains(&name) {
                *names.entry(name).or_default() += 1;
            }
            for declared in &report.declared {
                types.entry(declared).or_default().insert(&file.path);
                *declarations.entry(declared).or_default() += 1;
            }
        }
        let mut foreign: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (file, report) in &files {
            for target in &report.inherent_impls {
                if types
                    .get(target.as_str())
                    .is_some_and(|homes| !homes.contains(file.path.as_str()))
                {
                    foreign.entry(target).or_default().insert(&file.path);
                }
            }
        }
        let key = |name: &str| format!("{package}::{name}");
        for (name, count) in names.into_iter().filter(|(_, count)| *count > 1) {
            rows.push(("N2-file".into(), key(name), count));
        }
        for (name, count) in declarations.into_iter().filter(|(_, count)| *count > 1) {
            rows.push(("N2-type".into(), key(name), count));
        }
        for (name, files) in foreign {
            rows.push(("T1-foreign-impl".into(), key(name), files.len()));
        }
    }
    rows
}

#[test]
fn the_code_keeps_to_its_ratchet() {
    let root = repository_root();
    let files = workspace_sources(&root);
    assert!(
        files.iter().any(|file| file.path == KEYMAP) && files.len() > 500,
        "the scan finds the workspace's files ({} found)",
        files.len()
    );
    let observed = observe(&files)
        .unwrap_or_else(|failures| panic!("syn cannot parse:\n{}", failures.join("\n")));
    let path = root.join(BASELINE);
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|value| value == "1") {
        fs::write(&path, ratchet::render(&observed)).expect("the baseline is written");
        return;
    }
    let text = fs::read_to_string(&path).expect("the baseline");
    let baseline = ratchet::parse(&text).unwrap_or_else(|why| panic!("{BASELINE}: {why}"));
    assert_eq!(
        ratchet::render(&baseline),
        text,
        "{BASELINE} is sorted, one row per key, each line ending in a newline"
    );
    if let Some(message) = ratchet::mismatch(&baseline, &observed) {
        panic!(
            "the code no longer matches {BASELINE} (GUIDELINES.md, \"Code standard\"):\n{message}\
             UPDATE_GOLDEN=1 cargo test -p lulu --test code_standard writes today's counts."
        );
    }
}
