//! The code standard's rules that clippy cannot check (GUIDELINES.md, "Code
//! standard"), as ratchets: every Rust file under `clients/`, `sdk/`,
//! `capabilities/` and `examples/` (without build output, fixture data and
//! `node_modules`) is counted, and the counts must equal `baseline.tsv` beside
//! this file, one `rule<TAB>key<TAB>count` row per key. A count that grows
//! fails, so new code keeps the rules; a count that shrinks fails too, until
//! its row is lowered, so the baseline only goes down and keeps no stale row.
//!
//! | Rule | Key | Count |
//! |---|---|---|
//! | `long-file`: a file over 800 lines, tests included | file | 1 |
//! | `wide-struct`: a struct with more than 20 named fields | `file:Type` | fields |
//! | `foreign-impl`: an inherent `impl` outside the file declaring the type, except in a file that alone in the package declares a part the type holds by value: a struct with named fields, or an enum, in one of its named fields (read through `Option`, `Vec` and `Box` only); a type declared twice in the package has no part | `package::Type` | files |
//! | `duplicate-file-name`: a file name used twice in a package, but [`SHARED_FILE_NAMES`] | `package::name.rs` | files |
//! | `duplicate-type-name`: a struct, enum, union or trait name declared in two files of a package | `package::Name` | files |
//! | `audit-tag`: an audit tag, `C`, `H`, `M` or `L` and a number in brackets, or `Fix`, a space and a capital letter in brackets | file | tags |
//! | `rule-number`: a rule number in a name (`r11_feedback`, `mod r12`, `r11.rs`), or `R` and one or two digits as a word in a comment | file | names |
//! | `ticket-number`: `#` and two to four digits in a comment or a doc comment, the number ending there, not in a code span closed on its line; a file whose comment or string the lexer cannot close fails the scan | file | numbers |
//! | `string-error`: an error written as text, `Result<_, E>` with `E` `String`, `&str` (any lifetime), `Box<str>` or `Cow<str>`, anywhere in production code: a function's signature (any visibility, a trait's and an `impl`'s methods too) and its body (a `let`'s annotation, a closure's result, a turbofish), each once; a field of a struct, a union or a variant; a `type` alias, and an alias of `String` itself | file | places |
//! | `opaque-error`: a variant of a production enum that derives `thiserror::Error` with one field of text (`String`, `&str`, `Box<str>`, `Cow<str>`) and the message that field alone (`{0}`, or `{name}`), and a struct that derives it and is only that | file | variants |
//! | `prose-match`: in production code, a call of `contains`, `starts_with`, `ends_with`, `find`, `strip_prefix`, `strip_suffix` or `eq_ignore_ascii_case` with a string literal, or `==` or `!=` against one, on a value whose last name is `error`, `err`, `message`, `reason`, `refusal`, `failure`, `summary` or `words` (through `&`, `*` and parentheses); not `stderr`, `stdout`, `text` or `line`, nor a macro's body: a net with wide holes | file | places |
//! | `stringified-error`: in production code, a `map_err` whose argument makes the error text: a closure that is only a `to_string()` call or a `format!` (alone or alone in a block), or a path to a `to_string` (`ToString::to_string`); not in a macro's body | file | calls |
//! | `raw-key`: a key matched outside `clients/app/src/keymap.rs` | file | reads |
//! | `mutable-draw`: a function or method of `clients/app` that returns an element (`IntoElement`, `Element`, `AnyElement`, `AnyView`, `Div`, `Stateful`, also in an `Option` or a `Vec`) and takes `&mut` (`&mut self` too) a type the package writes `impl Render for`, or an alias of one; but the `render` of `impl Render` and `impl RenderOnce` | file | functions |
//! | `mutable-draw`, in [`TERMINAL`]: a production function or method with a parameter whose type ends in `Frame` and another taken by `&mut`, or `&mut self` | file | functions |
//! | `poison-recovery`: a poisoned lock taken back by hand | file | sites |
//! | `char-boundary`: an `is_char_boundary` call | file | calls |
//! | `root-type`: a struct, enum, union or `impl` in the production `src/lib.rs` or `src/main.rs` of a package under `clients/`, `sdk/` or `capabilities/`, an inline module's too, but a `#[cfg(test)]` one's | file | items |
//! | `inner-allow`: an inner `#![allow(…)]` | file | attributes |
//! | `inline-tests`: an inline `#[cfg(test)]` module over 80 lines, from `mod` to its closing brace, also one in a function body; a module the scan cannot read fails it, and one in a macro's body is not read | file | modules |
//! | `wide-module`: a module with more than 20 child modules (`mod x;` and `mod x { }` at the top of its file, but a `#[cfg(test)]` one) | file | child modules |
//! | `sibling-names`: two child modules of one module whose names are one word: one is the other with an `s`, or both are in one group of `names::SYNONYMS` | `folder::a+b` | 1 |
//! | `vague-name`: a name that says nothing (`names.rs`): the file's module named in `VAGUE_MODULES` (`utils.rs`), and an inline one; a type ending in a word of `VAGUE_TYPE_ENDS` (`JobInfo`) or named `Base`; a function in `VAGUE_FUNCTIONS`, beginning `handle_`, `do_` or `run_with_`, or ending `_inner`, `_impl`, `_helper` or `_2`; also in a function body, but not in a macro's | file | names |
//! | `short-name`: an identifier that is one of `clippy.toml`'s `disallowed-names` (`ws`, `cap`, `fx`), raw (`r#ws`) too, but after `.` (a field or method) or `::` (a path); tests and macro bodies included | file | uses |
//! | `param-name`: a function's parameter, or a closure's with a written type, whose type, read through `&`, `&mut`, `Option`, `Arc`, `Box`, `impl`, `dyn` and the file's type aliases, is one of `names::PARAM_WORDS` and whose name is not the type's word and does not end in `_<word>`; tests included | file | parameters |
//! | `bool-literals`: a call or method call with two or more arguments that are the bare literal `true` or `false` (a parenthesis after a name that is no keyword, or after its turbofish); tests and macro bodies included, a macro's own arguments not | file | calls |
//! | `word-collision`: an item of a headword's "Also used for:" line in `docs/glossary.md` | headword | items |
//! | `glossary-type`: a production struct, enum, union, trait or type alias named a glossary headword in camel case (`Step`, `OpLoop`), in a file its entry's meaning does not cite | `Name` | declarations |
//! | `expect-<lint>`: a limit silenced with an `expect` or `allow` (also inside `cfg_attr`) | file | lints |
//!
//! `foreign-impl`, `duplicate-*`, `string-error`, `opaque-error`, `prose-match`,
//! `stringified-error`, `raw-key`,
//! `mutable-draw`, `wide-module`, `sibling-names` and `vague-name` read
//! production code only: not a test file and not a
//! `#[cfg(test)]` item (`test` also within a `cfg`'s `all` or `any`);
//! `inline-tests` reads the `#[cfg(test)]` modules of production files. A test file is one the source scans' rule names
//! (`src/source_scan.rs`: `tests.rs`, `*_tests.rs`, under a `tests` or
//! `*_tests` folder), `#![cfg(test)]`, the file of an out-of-line
//! `#[cfg(test)] mod`, or in the folder of one.
//! The other rules count test code too.
//!
//! The glossary is read too (`glossary.rs`): the test fails, with no
//! ratchet, when it cannot be read, cites a path that is gone or an item its
//! file does not declare, has an entry whose meaning cites no path, or lists
//! its headwords out of order.
//!
//! `UPDATE_CODE_STANDARD=1 cargo test -p lulu --test code_standard` rewrites
//! the baseline from the code. A rule with no row left is a limit
//! (`ratchet::LIMITS`): the test fails on any count of it, before a bless
//! writes one, and on a row of it in the baseline. A place (a package, a
//! folder or one key) that has emptied a rule of shape is held at zero for
//! it the same way (`ratchet::HELD`) while the rule has rows elsewhere.

#![expect(
    clippy::expect_used,
    reason = "test harness: an unreadable file or a broken baseline should fail the test loudly"
)]

mod errors;
mod glossary;
mod items;
mod modules;
mod names;
mod planted;
mod planted_names;
mod ratchet;
#[path = "../../src/source_scan.rs"]
#[expect(
    dead_code,
    reason = "the ratchet reads only the test-file rule from it"
)]
mod source_scan;
mod tokens;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use items::TestModule;
use ratchet::{Files, Rows, BLESS};
use source_scan::is_test_file;

/// The folders scanned, from the repository root.
const ROOTS: &[&str] = &["clients", "sdk", "capabilities", "examples"];

/// Folders never scanned: build output, fixture data and JavaScript
/// packages.
const SKIPPED_FOLDERS: &[&str] = &["target", "fixtures", "node_modules"];

/// The baseline, from the repository root.
const BASELINE: &str = "clients/cli/tests/code_standard/baseline.tsv";

/// A file may have at most this many lines.
const MAX_LINES: usize = 800;

/// File names a package may use more than once: each names its folder's role,
/// not its subject.
const SHARED_FILE_NAMES: &[&str] = &["mod.rs", "lib.rs", "main.rs", "tests.rs", "build.rs"];

/// The one file that may match raw keys.
const KEYMAP: &str = "clients/app/src/keymap.rs";

/// The folders whose packages' root files `root-type` reads; an example is
/// one file to read from the top.
const ROOT_TYPE_ROOTS: &[&str] = &["clients/", "sdk/", "capabilities/"];

/// The package whose drawing functions `mutable-draw` reads.
const APP: &str = "clients/app";

/// The package whose terminal drawing functions `mutable-draw` reads.
const TERMINAL: &str = "clients/cli";

/// A Rust file, its path and package folder relative to the repository root,
/// with `/` between folders.
pub(crate) struct SourceFile {
    pub(crate) path: String,
    pub(crate) package: String,
    pub(crate) text: String,
}

/// The rules that read production files only, each a row per file.
const PRODUCTION_RULES: &[&str] = &[
    "string-error",
    "opaque-error",
    "prose-match",
    "stringified-error",
    "raw-key",
    "inline-tests",
    "wide-module",
    "sibling-names",
    "vague-name",
];

/// What one file counts: its own rows, and what the package-wide rules and
/// the test-file marking need from it.
#[derive(Default)]
struct FileReport {
    rows: Vec<(String, String, usize)>,
    production: bool,
    test_only: bool,
    test_modules: Vec<TestModule>,
    declared: Vec<String>,
    parts: Vec<String>,
    inherent_impls: Vec<String>,
    held: Vec<(String, Vec<String>)>,
    renders: Vec<String>,
    mutable_draws: Vec<Vec<String>>,
    frame_draws: usize,
    aliases: Vec<(String, String)>,
    types: Vec<String>,
}

/// What the scan found: the rows, and the files behind each package-wide row.
pub(crate) struct Observed {
    pub(crate) rows: Rows,
    pub(crate) files: Files,
    /// `(file, type)` for each struct, enum, union, trait and type alias of
    /// production code.
    pub(crate) types: Vec<(String, String)>,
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
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(SourceFile {
                path: relative(&path),
                package: package.clone(),
                text: fs::read_to_string(&path).expect("a source file"),
            });
        }
    }
}

/// The rows of every rule over `files`, or the files `syn` cannot parse.
pub(crate) fn observe(files: &[SourceFile]) -> Result<Observed, Vec<String>> {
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
    let (reports, failures): (Vec<_>, Vec<_>) = reports.into_iter().partition(Result::is_ok);
    if !failures.is_empty() {
        return Err(failures.into_iter().filter_map(Result::err).collect());
    }
    let mut reports: Vec<FileReport> = reports.into_iter().filter_map(Result::ok).collect();
    mark_test_files(files, &mut reports);
    let parsed: Vec<(&SourceFile, FileReport)> = files.iter().zip(reports).collect();
    let mut observed = Observed {
        rows: Rows::new(),
        files: Files::new(),
        types: Vec::new(),
    };
    for (file, report) in parsed.iter().filter(|(_, report)| report.production) {
        for name in &report.types {
            observed.types.push((file.path.clone(), name.clone()));
        }
    }
    for (_, report) in &parsed {
        for (rule, key, count) in &report.rows {
            observed.rows.insert((rule.clone(), key.clone()), *count);
        }
    }
    for (key, count) in mutable_draws(&parsed)
        .into_iter()
        .chain(frame_draws(&parsed))
    {
        observed
            .rows
            .insert(("mutable-draw".to_string(), key), count);
    }
    for (rule, key, involved) in package_rows(&parsed) {
        observed
            .rows
            .insert((rule.clone(), key.clone()), involved.len());
        observed.files.insert((rule, key), involved);
    }
    Ok(observed)
}

/// Marks as test code the files only their code names so: a `#![cfg(test)]`
/// file, the file of an out-of-line test module, and every file in the folder
/// of a test file's modules. Their production-only rows are dropped.
fn mark_test_files(files: &[SourceFile], reports: &mut [FileReport]) {
    let mut test_paths: BTreeSet<String> = BTreeSet::new();
    let mut test_folders: BTreeSet<String> = BTreeSet::new();
    loop {
        let mut changed = false;
        for (file, report) in files.iter().zip(reports.iter_mut()) {
            for module in &report.test_modules {
                let Some((paths, folder)) = module_files(&file.path, module) else {
                    continue;
                };
                for path in paths {
                    changed |= test_paths.insert(path);
                }
                changed |= test_folders.insert(folder);
            }
            let test = !report.production
                || report.test_only
                || test_paths.contains(&file.path)
                || test_folders
                    .iter()
                    .any(|folder| file.path.starts_with(folder.as_str()));
            if !test {
                continue;
            }
            if report.production {
                report.production = false;
                report
                    .rows
                    .retain(|(rule, _, _)| !PRODUCTION_RULES.contains(&rule.as_str()));
                changed = true;
            }
            changed |= test_folders.insert(format!("{}/", module_folder(&file.path)));
        }
        if !changed {
            break;
        }
    }
}

/// The folder a file's out-of-line modules live in: its own folder for
/// `mod.rs`, `lib.rs` and `main.rs`, else a folder named after it.
pub(crate) fn module_folder(path: &str) -> String {
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    match name {
        "mod.rs" | "lib.rs" | "main.rs" => parent.to_string(),
        _ => format!("{parent}/{}", name.trim_end_matches(".rs")),
    }
}

/// The files a module declared in `path` may be (`name.rs`, `name/mod.rs`, or
/// its `#[path]`), and its folder, ending in `/`. A `#[path]` that climbs out
/// with `..` names a file that belongs to another module tree: `None`.
fn module_files(path: &str, module: &TestModule) -> Option<(Vec<String>, String)> {
    let mut folder = module_folder(path);
    for inline in &module.within {
        folder = format!("{folder}/{inline}");
    }
    if let Some(written) = &module.path {
        if written.split('/').any(|part| part == "..") {
            return None;
        }
        let base = if module.within.is_empty() {
            path.rsplit_once('/')
                .map_or("", |(parent, _)| parent)
                .to_string()
        } else {
            folder
        };
        let file = format!("{base}/{written}");
        let tree = format!("{}/", module_folder(&file));
        return Some((vec![file], tree));
    }
    let named = format!("{folder}/{}", module.name);
    Some((
        vec![format!("{named}.rs"), format!("{named}/mod.rs")],
        format!("{named}/"),
    ))
}

/// The rows one file has on its own.
fn file_report(file: &SourceFile) -> Result<FileReport, String> {
    let stream: proc_macro2::TokenStream = file
        .text
        .parse()
        .map_err(|error| format!("{}: {error}", file.path))?;
    let syntax: syn::File =
        syn::parse2(stream.clone()).map_err(|error| format!("{}: {error}", file.path))?;
    // By its path, as the source scans judge one; `mark_test_files` adds the
    // files only their code names as test code.
    let test_file = is_test_file(Path::new(&file.path));
    let facts = items::facts(&syntax, test_file);
    let app_production = file.package == APP && !test_file && file.path != KEYMAP;
    let counts = tokens::count(&stream, app_production);
    let mut report = FileReport {
        production: !test_file,
        test_only: facts.test_only,
        test_modules: facts.test_modules,
        declared: facts.declared,
        parts: facts.parts,
        inherent_impls: facts.inherent_impls,
        held: facts.held,
        renders: facts.renders,
        mutable_draws: facts.mutable_draws,
        frame_draws: facts.frame_draws,
        aliases: facts.aliases,
        ..FileReport::default()
    };
    let comments =
        modules::comments(&file.text).map_err(|error| format!("{}: {error}", file.path))?;
    let names = names::report(&file.path, &syntax, &stream, &comments, test_file);
    report.rows.extend(names.rows);
    report.types = names.types;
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
    row("long-file", usize::from(lines > MAX_LINES));
    row("audit-tag", audit_tags(&file.text));
    let name = file.path.rsplit('/').next().unwrap_or_default();
    let named_by_number = name.strip_suffix(".rs").is_some_and(tokens::is_rule_number);
    let commented: usize = comments
        .iter()
        .map(|comment| names::comment_rule_numbers(comment))
        .sum();
    row(
        "rule-number",
        counts.rule_numbers + commented + usize::from(named_by_number),
    );
    row("string-error", facts.string_errors);
    row("opaque-error", facts.opaque_errors);
    row("prose-match", facts.prose_matches);
    row("stringified-error", facts.stringified_errors);
    if !test_file {
        let long = modules::long_test_modules(&file.text, &facts.inline_modules)
            .map_err(|error| format!("{}: {error}", file.path))?;
        row("inline-tests", long);
    }
    row("raw-key", counts.raw_keys);
    row("poison-recovery", counts.poison_recoveries);
    row("char-boundary", counts.char_boundaries);
    if !test_file && is_root_file(file) {
        row("root-type", facts.type_items);
    }
    row("inner-allow", counts.inner_allows);
    for (lint, count) in counts.expects {
        row(&format!("expect-{lint}"), count);
    }
    // A struct declared twice in one file (one per `cfg`) is one row.
    let mut wide: BTreeMap<String, usize> = BTreeMap::new();
    for (name, fields) in facts.wide_structs {
        *wide.entry(format!("{}:{name}", file.path)).or_default() += fields;
    }
    for (key, fields) in wide {
        report.rows.push(("wide-struct".into(), key, fields));
    }
    Ok(report)
}

/// Whether `file` is the `src/lib.rs` or `src/main.rs` of a package under
/// [`ROOT_TYPE_ROOTS`]: a map of the crate, which declares no type.
fn is_root_file(file: &SourceFile) -> bool {
    ROOT_TYPE_ROOTS
        .iter()
        .any(|top| file.package.starts_with(top))
        && ["src/lib.rs", "src/main.rs"]
            .iter()
            .any(|root| file.path == format!("{}/{root}", file.package))
}

/// Audit tags, a severity (`C`, `H`, `M` or `L`) and one or two digits
/// in round brackets, or `Fix`, a space and a capital letter in round
/// brackets, anywhere in the text: a finding's number means nothing to a
/// reader without the audit. (This file writes no tag of its own.)
pub(crate) fn audit_tags(text: &str) -> usize {
    let bytes = text.as_bytes();
    let fixes = (0..bytes.len())
        .filter(|&at| {
            bytes[at..].starts_with(b"(Fix ")
                && bytes.get(at + 5).is_some_and(u8::is_ascii_uppercase)
                && bytes.get(at + 6) == Some(&b')')
        })
        .count();
    fixes
        + (0..bytes.len())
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

/// The `mutable-draw` rows, `(file, functions)`, over the production files of
/// [`APP`]: a function or method that draws takes no view by `&mut`, so that
/// drawing reads what an update wrote. A `type` alias the package declares is
/// read as the type it names.
fn mutable_draws(parsed: &[(&SourceFile, FileReport)]) -> Vec<(String, usize)> {
    let app: Vec<(&SourceFile, &FileReport)> = parsed
        .iter()
        .filter(|(file, report)| file.package == APP && report.production)
        .map(|(file, report)| (*file, report))
        .collect();
    let aliases: BTreeMap<&str, &str> = app
        .iter()
        .flat_map(|(_, report)| &report.aliases)
        .map(|(alias, aliased)| (alias.as_str(), aliased.as_str()))
        .collect();
    let views: BTreeSet<&str> = app
        .iter()
        .flat_map(|(_, report)| &report.renders)
        .map(|name| resolve(&aliases, name))
        .collect();
    app.iter()
        .map(|(file, report)| {
            let count = report
                .mutable_draws
                .iter()
                .filter(|taken| {
                    taken
                        .iter()
                        .any(|name| views.contains(resolve(&aliases, name)))
                })
                .count();
            (file.path.clone(), count)
        })
        .filter(|(_, count)| *count > 0)
        .collect()
}

/// The terminal's `mutable-draw` rows, `(file, functions)`, over the
/// production files of [`TERMINAL`]: a function that draws a frame takes
/// nothing else by `&mut`, so that drawing reads what an update wrote.
fn frame_draws(parsed: &[(&SourceFile, FileReport)]) -> Vec<(String, usize)> {
    parsed
        .iter()
        .filter(|(file, report)| {
            file.package == TERMINAL && report.production && report.frame_draws > 0
        })
        .map(|(file, report)| (file.path.clone(), report.frame_draws))
        .collect()
}

/// The type `name` stands for, through `aliases`; bounded, so that an alias
/// cycle ends.
fn resolve<'a>(aliases: &BTreeMap<&'a str, &'a str>, mut name: &'a str) -> &'a str {
    for _ in 0..=aliases.len() {
        match aliases.get(name) {
            Some(aliased) => name = aliased,
            None => break,
        }
    }
    name
}

/// The package-wide rows over production files, each `(rule, key, files)`:
/// `foreign-impl`, `duplicate-file-name` and `duplicate-type-name`.
fn package_rows(parsed: &[(&SourceFile, FileReport)]) -> Vec<(String, String, Vec<String>)> {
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
        let mut names: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut homes: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (file, report) in &files {
            let name = file.path.rsplit('/').next().unwrap_or_default();
            if !SHARED_FILE_NAMES.contains(&name) {
                names.entry(name).or_default().insert(&file.path);
            }
            for declared in &report.declared {
                homes.entry(declared).or_default().insert(&file.path);
            }
        }
        let mut held: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut parts: BTreeSet<&str> = BTreeSet::new();
        for (_, report) in &files {
            for (whole, fields) in &report.held {
                held.entry(whole)
                    .or_default()
                    .extend(fields.iter().map(String::as_str));
            }
            parts.extend(report.parts.iter().map(String::as_str));
        }
        // One declaration of a name, in `path`.
        let alone_in = |name: &str, path: &str| {
            homes
                .get(name)
                .is_some_and(|home| home.len() == 1 && home.contains(path))
        };
        // A file that alone declares a struct with named fields, or an enum,
        // that the target holds in a field holds one of its parts, and may
        // tie the part to the whole. A target declared twice in the package
        // exempts nothing: which of the two holds the part is not known.
        let holds_a_part = |target: &str, path: &str| {
            homes.get(target).is_some_and(|home| home.len() == 1)
                && held.get(target).is_some_and(|fields| {
                    fields
                        .iter()
                        .any(|field| parts.contains(field) && alone_in(field, path))
                })
        };
        let mut foreign: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (file, report) in &files {
            for target in &report.inherent_impls {
                if homes
                    .get(target.as_str())
                    .is_some_and(|home| !home.contains(file.path.as_str()))
                    && !holds_a_part(target, &file.path)
                {
                    foreign.entry(target).or_default().insert(&file.path);
                }
            }
        }
        let mut push = |rule: &str, name: &str, involved: &BTreeSet<&str>| {
            let involved = involved.iter().map(ToString::to_string).collect();
            rows.push((rule.to_string(), format!("{package}::{name}"), involved));
        };
        for (name, involved) in names.iter().filter(|(_, involved)| involved.len() > 1) {
            push("duplicate-file-name", name, involved);
        }
        for (name, involved) in homes.iter().filter(|(_, involved)| involved.len() > 1) {
            push("duplicate-type-name", name, involved);
        }
        for (name, involved) in &foreign {
            push("foreign-impl", name, involved);
        }
    }
    rows
}

/// The glossary's entries, or why it cannot be read, or what it states that
/// is not so ([`glossary::faults`]).
fn read_glossary(root: &Path) -> Result<Vec<glossary::Entry>, String> {
    let text = fs::read_to_string(root.join(glossary::GLOSSARY)).expect("the glossary");
    let entries = glossary::parse(&text).map_err(|why| format!("cannot be read: {why}"))?;
    let exists = |path: &str| root.join(path).exists();
    let declared = |path: &str| {
        let text = fs::read_to_string(root.join(path)).map_err(|error| error.to_string())?;
        let file = syn::parse_file(&text).map_err(|error| error.to_string())?;
        Ok(glossary::declared_names(&file))
    };
    let faults = glossary::faults(&entries, &exists, &declared);
    if faults.is_empty() {
        Ok(entries)
    } else {
        Err(format!(
            "states what is not so (fix the glossary's text):\n{}",
            faults.join("\n")
        ))
    }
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
    let mut observed = observe(&files).unwrap_or_else(|failures| {
        panic!(
            "syn cannot parse these files (the scan reads every .rs file on disk, \
             untracked ones too):\n{}",
            failures.join("\n")
        )
    });
    let entries =
        read_glossary(&root).unwrap_or_else(|why| panic!("{}: {why}", glossary::GLOSSARY));
    observed
        .rows
        .extend(glossary::rows(&entries, &observed.types));
    let path = root.join(BASELINE);
    if let Some(message) = ratchet::over_limits(&observed.rows) {
        panic!(
            "the code breaks a rule held at zero (GUIDELINES.md, \"Code standard\"):\n{message}"
        );
    }
    if let Some(message) = ratchet::over_held(&observed.rows) {
        panic!(
            "the code breaks a rule a place has emptied (GUIDELINES.md, \"Code standard\"):\n{message}"
        );
    }
    if std::env::var(BLESS).is_ok_and(|value| value == "1") {
        fs::write(&path, ratchet::render(&observed.rows)).expect("the baseline is written");
        return;
    }
    let text = fs::read_to_string(&path).expect("the baseline");
    let baseline = ratchet::parse(&text).unwrap_or_else(|why| panic!("{BASELINE}: {why}"));
    if let Some(message) = ratchet::over_limits(&baseline) {
        panic!("{BASELINE} holds a row of a rule held at zero:\n{message}");
    }
    if let Some(message) = ratchet::over_held(&baseline) {
        panic!("{BASELINE} holds a row of a rule a place has emptied:\n{message}");
    }
    assert_eq!(
        ratchet::render(&baseline),
        text,
        "{BASELINE} is sorted, one row per key, each line ending in a newline"
    );
    if let Some(message) = ratchet::mismatch(&baseline, &observed.rows, &observed.files) {
        panic!(
            "the code no longer matches {BASELINE} (GUIDELINES.md, \"Code standard\"):\n{message}"
        );
    }
}

#[test]
fn every_held_place_exists() {
    let root = repository_root();
    let gone: Vec<&str> = ratchet::HELD
        .iter()
        .map(|(prefix, _)| *prefix)
        .filter(|prefix| match prefix.split_once("::") {
            Some((package, _)) => !root.join(package).join("Cargo.toml").is_file(),
            None => !root.join(prefix).exists(),
        })
        .collect();
    assert!(
        gone.is_empty(),
        "`ratchet::HELD` names a place that is gone (rename or remove the entry): {gone:?}"
    );
}
