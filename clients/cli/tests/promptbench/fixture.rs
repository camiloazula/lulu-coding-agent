//! The fixture workspace the bench runs in, and the four tasks run on it
//! (and, only when named, the tasks of `wide`).
//!
//! The fixture is a tiny Rust crate with a deliberate bug (`parse_line` does
//! not trim) and a project guide (`CLAUDE.md` pointing at `CONVENTIONS.md`),
//! so a request carries what a real one does: a workspace block with a guide.
//! Every run gets a fresh copy, and each task's check is plain Rust: the files
//! it must change, the files it must not, `cargo` in the fixture, or the words
//! of the answer.

use std::path::Path;
use std::process::Command;

const CARGO_TOML: &str =
    "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

pub(crate) const LIB_RS: &str = "//! Totals the stock lines of a warehouse export.\n\npub mod config;\npub mod parse;\npub mod report;\n";

const CONFIG_RS: &str = "\
use std::time::Duration;

/// Seconds to wait for the warehouse server before giving up.
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;

/// How many times a failed request to the warehouse server is tried again.
pub const MAX_RETRIES: u32 = 3;

/// The wait for the warehouse server.
pub fn timeout() -> Duration {
    Duration::from_secs(DEFAULT_TIMEOUT_SECS)
}
";

const PARSE_RS: &str = "\
/// One stock line, `name,quantity`, such as `widget,4`.
pub fn parse_line(line: &str) -> Option<(String, u32)> {
    let (name, quantity) = line.split_once(',')?;
    let quantity = quantity.parse().ok()?;
    Some((name.to_string(), quantity))
}
";

const REPORT_RS: &str = "\
use crate::parse::parse_line;

/// The total quantity over the stock lines of an export. Lines that do not
/// parse are skipped.
pub fn total(export: &str) -> u32 {
    export
        .lines()
        .filter_map(parse_line)
        .map(|(_, quantity)| quantity)
        .sum()
}
";

const PARSE_TEST_RS: &str = "\
use inventory::parse::parse_line;

#[test]
fn parses_a_plain_line() {
    assert_eq!(parse_line(\"widget,4\"), Some((\"widget\".to_string(), 4)));
}

#[test]
fn parses_a_line_with_spaces() {
    assert_eq!(parse_line(\" widget , 4 \"), Some((\"widget\".to_string(), 4)));
}

#[test]
fn rejects_a_line_without_a_quantity() {
    assert_eq!(parse_line(\"widget\"), None);
}
";

const REPORT_TEST_RS: &str = "\
use inventory::report::total;

#[test]
fn totals_plain_lines() {
    assert_eq!(total(\"a,1\\nb,2\\n\"), 3);
}
";

const POINTER: &str =
    "# CLAUDE.md\n\nProject conventions are in `CONVENTIONS.md`. Read it before changing code.\n";

const CONVENTIONS: &str = include_str!("conventions.md");

/// Every file of the fixture: path and content.
fn files() -> Vec<(&'static str, &'static str)> {
    vec![
        ("Cargo.toml", CARGO_TOML),
        ("CLAUDE.md", POINTER),
        ("CONVENTIONS.md", CONVENTIONS),
        ("src/lib.rs", LIB_RS),
        ("src/config.rs", CONFIG_RS),
        ("src/parse.rs", PARSE_RS),
        ("src/report.rs", REPORT_RS),
        ("tests/parse.rs", PARSE_TEST_RS),
        ("tests/report.rs", REPORT_TEST_RS),
    ]
}

/// Write the fixture into `root`.
pub(crate) fn write_fixture(root: &Path) {
    for (path, content) in files() {
        let target = root.join(path);
        std::fs::create_dir_all(target.parent().expect("a parent")).expect("create a directory");
        std::fs::write(&target, content).expect("write a fixture file");
    }
}

/// One task: what the model is asked, and how its result is judged.
pub(crate) struct Task {
    pub(crate) name: &'static str,
    pub(crate) prompt: &'static str,
    /// `Ok` when the workspace (and the answer, for a question) is right;
    /// otherwise what is wrong.
    pub(crate) check: fn(&Path, &str) -> Result<(), String>,
    /// What the task adds to the fixture before the run ([`no_extra`] for the
    /// four that run on the fixture as it is).
    pub(crate) extra: fn(&Path),
}

/// The fixture as it is: nothing added.
pub(crate) fn no_extra(_root: &Path) {}

pub(crate) fn tasks() -> Vec<Task> {
    vec![
        Task {
            name: "edit",
            prompt: "Change the default timeout in src/config.rs from 30 seconds to 60.",
            check: check_edit,
            extra: no_extra,
        },
        Task {
            name: "fix",
            prompt: "The test parses_a_line_with_spaces fails. Fix the code so it passes. \
                     Do not change the tests.",
            check: check_fix,
            extra: no_extra,
        },
        Task {
            name: "rename",
            prompt: "Rename the function parse_line to parse_record everywhere in this project.",
            check: check_rename,
            extra: no_extra,
        },
        Task {
            name: "question",
            prompt: "Where is the number of retries for a failed request set? \
                     Name the file and the constant.",
            check: check_question,
            extra: no_extra,
        },
    ]
}

pub(crate) fn read(root: &Path, path: &str) -> Result<String, String> {
    std::fs::read_to_string(root.join(path)).map_err(|error| format!("{path}: {error}"))
}

/// The files of the fixture other than `changed` are as written.
fn others_unchanged(root: &Path, changed: &[&str]) -> Result<(), String> {
    for (path, original) in files() {
        if changed.contains(&path) {
            continue;
        }
        if read(root, path)? != original {
            return Err(format!("{path} was changed"));
        }
    }
    Ok(())
}

/// Run `cargo <args>` in the fixture, with the host's cargo and no network.
/// The coverage and build-wrapper variables of the run that started the bench
/// are dropped: the fixture is built plainly.
pub(crate) fn cargo(root: &Path, args: &[&str]) -> Result<(), String> {
    let mut command = Command::new("cargo");
    command.args(args).arg("--offline").current_dir(root);
    for name in [
        "CARGO_TARGET_DIR",
        "CARGO_MANIFEST_DIR",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "LLVM_PROFILE_FILE",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
    ] {
        command.env_remove(name);
    }
    let output = command
        .output()
        .map_err(|error| format!("cargo: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let both = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let tail: Vec<&str> = both
        .lines()
        .filter(|line| !line.is_empty())
        .rev()
        .take(10)
        .collect();
    Err(format!(
        "cargo {} failed: {}",
        args.join(" "),
        tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
    ))
}

fn check_edit(root: &Path, _answer: &str) -> Result<(), String> {
    let config = read(root, "src/config.rs")?;
    if config
        != CONFIG_RS.replace(
            "DEFAULT_TIMEOUT_SECS: u64 = 30;",
            "DEFAULT_TIMEOUT_SECS: u64 = 60;",
        )
    {
        return Err("src/config.rs is not the original with the timeout at 60".to_string());
    }
    others_unchanged(root, &["src/config.rs"])
}

fn check_fix(root: &Path, _answer: &str) -> Result<(), String> {
    for (path, original) in files() {
        let pinned = path.starts_with("tests/") || path == "Cargo.toml";
        if pinned && read(root, path)? != original {
            return Err(format!("{path} was changed"));
        }
    }
    cargo(root, &["test", "--quiet"])
}

fn check_rename(root: &Path, _answer: &str) -> Result<(), String> {
    for path in ["src/parse.rs", "src/report.rs", "tests/parse.rs"] {
        let content = read(root, path)?;
        if content.contains("parse_line") {
            return Err(format!("{path} still says parse_line"));
        }
        if !content.contains("parse_record") {
            return Err(format!("{path} has no parse_record"));
        }
    }
    cargo(root, &["check", "--tests", "--quiet"])
}

fn check_question(root: &Path, answer: &str) -> Result<(), String> {
    let lower = answer.to_lowercase();
    if !lower.contains("config.rs") {
        return Err("the answer does not name config.rs".to_string());
    }
    if !lower.contains("max_retries") {
        return Err("the answer does not name MAX_RETRIES".to_string());
    }
    others_unchanged(root, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("a directory");
        write_fixture(root.path());
        root
    }

    fn task(name: &str) -> Task {
        tasks()
            .into_iter()
            .find(|task| task.name == name)
            .expect("a task of that name")
    }

    fn judge(name: &str, root: &Path, answer: &str) -> Result<(), String> {
        (task(name).check)(root, answer)
    }

    #[test]
    fn an_untouched_fixture_passes_no_task_that_changes_it() {
        let root = fresh();
        assert!(judge("edit", root.path(), "").is_err());
        assert!(judge("rename", root.path(), "").is_err());
        assert!(judge("question", root.path(), "").is_err());
    }

    #[test]
    fn the_edit_must_change_only_the_timeout() {
        let root = fresh();
        let path = root.path().join("src/config.rs");
        let edited = CONFIG_RS.replace("= 30;", "= 60;");
        std::fs::write(&path, &edited).expect("write");
        assert_eq!(judge("edit", root.path(), ""), Ok(()));

        std::fs::write(
            &path,
            edited.replace("MAX_RETRIES: u32 = 3;", "MAX_RETRIES: u32 = 6;"),
        )
        .expect("write");
        assert!(judge("edit", root.path(), "").is_err());

        // The rest of the file must be intact, not only the two constants.
        std::fs::write(&path, edited.replace("pub fn timeout", "fn timeout")).expect("write");
        assert!(judge("edit", root.path(), "").is_err());

        std::fs::write(&path, &edited).expect("write");
        std::fs::write(root.path().join("src/lib.rs"), "// touched\n").expect("write");
        assert_eq!(
            judge("edit", root.path(), ""),
            Err("src/lib.rs was changed".to_string())
        );
    }

    #[test]
    fn the_fixture_has_the_bug_the_fix_task_names() {
        let root = fresh();
        let outcome = judge("fix", root.path(), "");
        assert!(
            outcome.as_ref().is_err_and(|why| {
                why.contains("cargo test --quiet failed")
                    && why.contains("parses_a_line_with_spaces")
            }),
            "the failure names the failing test: {outcome:?}"
        );
    }

    #[test]
    fn a_trimming_fix_passes_and_edited_tests_do_not() {
        let root = fresh();
        let fixed = PARSE_RS.replace(
            "split_once(',')?;",
            "split_once(',')?;\n    let (name, quantity) = (name.trim(), quantity.trim());",
        );
        std::fs::write(root.path().join("src/parse.rs"), fixed).expect("write");
        assert_eq!(judge("fix", root.path(), ""), Ok(()));

        // Every test file is pinned, not only the one the task names.
        std::fs::write(root.path().join("tests/report.rs"), "// emptied\n").expect("write");
        assert_eq!(
            judge("fix", root.path(), ""),
            Err("tests/report.rs was changed".to_string())
        );
        std::fs::write(root.path().join("tests/report.rs"), REPORT_TEST_RS).expect("write");
        std::fs::write(root.path().join("tests/parse.rs"), "// emptied\n").expect("write");
        assert_eq!(
            judge("fix", root.path(), ""),
            Err("tests/parse.rs was changed".to_string())
        );
    }

    #[test]
    fn a_rename_must_reach_the_definition_the_caller_and_the_test() {
        let root = fresh();
        for path in ["src/parse.rs", "src/report.rs", "tests/parse.rs"] {
            let file = root.path().join(path);
            let renamed = std::fs::read_to_string(&file)
                .expect("read")
                .replace("parse_line", "parse_record");
            std::fs::write(&file, renamed).expect("write");
        }
        assert_eq!(judge("rename", root.path(), ""), Ok(()));

        let report = root.path().join("src/report.rs");
        let partly = std::fs::read_to_string(&report)
            .expect("read")
            .replace("parse_record", "parse_line");
        std::fs::write(&report, partly).expect("write");
        assert!(judge("rename", root.path(), "").is_err());
    }

    /// Every name changed is not enough: the project must still compile.
    #[test]
    fn a_rename_that_breaks_the_build_fails() {
        let root = fresh();
        for path in ["src/parse.rs", "src/report.rs", "tests/parse.rs"] {
            let file = root.path().join(path);
            let renamed = std::fs::read_to_string(&file)
                .expect("read")
                .replace("parse_line", "parse_record");
            std::fs::write(&file, renamed).expect("write");
        }
        std::fs::write(root.path().join("src/lib.rs"), "pub mod parse;\nfn oops(\n")
            .expect("write");
        let outcome = judge("rename", root.path(), "");
        assert!(
            outcome
                .as_ref()
                .is_err_and(|why| why.contains("cargo check --tests --quiet failed")),
            "{outcome:?}"
        );
    }

    #[test]
    fn the_answer_must_name_the_file_and_the_constant() {
        let root = fresh();
        let answer = "It is `MAX_RETRIES` in src/config.rs.";
        assert_eq!(judge("question", root.path(), answer), Ok(()));
        assert!(judge("question", root.path(), "In src/config.rs.").is_err());
        assert!(judge("question", root.path(), "MAX_RETRIES somewhere").is_err());
    }

    #[test]
    fn the_guide_points_at_a_conventions_file_that_exists() {
        let root = fresh();
        assert!(read(root.path(), "CLAUDE.md")
            .expect("pointer")
            .contains("CONVENTIONS.md"));
        assert!(read(root.path(), "CONVENTIONS.md").expect("guide").len() > 4_000);
    }
}
