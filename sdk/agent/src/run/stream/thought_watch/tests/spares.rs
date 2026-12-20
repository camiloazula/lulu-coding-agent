//! Thoughts that are not loops, and must never be cut: what the engine
//! fixtures hold of real thoughts, and what a model writes that only looks
//! like a loop (a list, a quote, a walk, a trace), in the committed corpus of
//! `run/tests/thoughts/`.

use std::collections::BTreeSet;

use super::corpus::{rows, Kind, FILES};
use super::*;

/// What a thought that is not a loop never reaches, on the run (the bar is
/// 100) and on the tally (the bar is 300): a margin of two fifths on the one,
/// a half on the other.
pub(super) const WORST_RUN: usize = 60;
pub(super) const WORST_TALLY: usize = 150;

/// The row whose tally is inside the line and is held only to not being cut:
/// the same 24-word verdict about 20 files.
const NEAR_THE_LINE: &str = "walk_x20_the_same_24_word_verdict.txt";

/// Every thought the engine fixtures hold (`sdk/providers/tests/fixtures/engines`):
/// text under a `reasoning_content`, `thinking` or `reasoning` key, over 200
/// bytes, each different thought once. The path of the file is returned with it.
pub(super) fn fixture_thoughts() -> Vec<(String, String)> {
    fn walk(value: &serde_json::Value, found: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, inner) in map {
                    if let ("reasoning_content" | "thinking" | "reasoning", Some(text)) =
                        (key.as_str(), inner.as_str())
                    {
                        if text.len() > 200 && !found.iter().any(|seen| seen == text) {
                            found.push(text.to_string());
                        }
                    }
                    walk(inner, found);
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|item| walk(item, found)),
            _ => {}
        }
    }
    fn files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                files(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "json") {
                found.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../providers/tests/fixtures/engines");
    let mut paths = Vec::new();
    files(&root, &mut paths);
    let mut thoughts: Vec<(String, String)> = Vec::new();
    for path in paths {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let mut found = Vec::new();
        walk(&value, &mut found);
        for thought in found {
            if !thoughts.iter().any(|(_, seen)| *seen == thought) {
                let name = path.strip_prefix(&root).unwrap_or(&path).display();
                thoughts.push((name.to_string(), thought));
            }
        }
    }
    thoughts
}

/// Whether `text` is cut by the watch, in every size of piece.
fn is_cut(text: &str) -> bool {
    cut_of(text).is_some()
}

/// The folder, the table and `expected.tsv` hold the same files.
#[test]
fn the_folder_the_table_and_the_rows_hold_the_same_files() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/run/tests/thoughts");
    let on_disk: BTreeSet<String> = std::fs::read_dir(folder)
        .expect("the corpus")
        .flatten()
        .filter(|entry| entry.path().is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != "expected.tsv" && name != "README.md")
        .collect();
    let in_table: BTreeSet<String> = FILES.iter().map(|(name, _)| (*name).to_string()).collect();
    let in_rows: BTreeSet<String> = rows().into_iter().map(|row| row.file).collect();
    assert_eq!(in_table.len(), FILES.len(), "a file listed twice");
    assert_eq!(on_disk, in_table, "the folder and the table");
    assert_eq!(in_rows, in_table, "expected.tsv and the table");
}

/// A thought that is not a loop is never cut, in any size of piece, and
/// stays far under both bars: a trace, a log, a diff, a table, a list, a
/// quote, a walk, a draft said again, text in other scripts.
#[test]
fn a_thought_that_is_not_a_loop_is_never_cut_and_stays_far_from_both_bars() {
    let mut count = 0;
    for row in rows().into_iter().filter(|row| row.kind == Kind::NotALoop) {
        count += 1;
        assert!(!is_cut(row.text), "{}", row.file);
        if row.file == NEAR_THE_LINE {
            continue;
        }
        let peak = peak_of(row.text);
        assert!(
            peak.run <= WORST_RUN && peak.tally <= WORST_TALLY,
            "{}: {peak:?}, the lines are {WORST_RUN} and {WORST_TALLY}",
            row.file
        );
    }
    assert_eq!(count, 65);
}

/// What says a new thing at every line is not read: a loop that is a list of
/// names is not cut, and the corpus says so (`engines.md`, the limits).
#[test]
fn an_endless_list_of_new_things_is_not_read_and_not_cut() {
    for row in rows().into_iter().filter(|row| row.kind == Kind::NotRead) {
        assert!(!is_cut(row.text), "{}", row.file);
        let peak = peak_of(row.text);
        assert!(peak.run < 20 && peak.tally < 20, "{}: {peak:?}", row.file);
    }
}

/// What is not a loop and is cut all the same: where the line is, as the
/// rows measured it. Each is cut by the bar its row names, at the byte it
/// names, in any size of piece.
#[test]
fn a_thought_over_the_line_is_cut_by_its_bar_where_the_row_says() {
    let mut count = 0;
    for row in rows()
        .into_iter()
        .filter(|row| row.kind == Kind::OverTheLine)
    {
        count += 1;
        let (cut, fed) = cut_of(row.text).unwrap_or_else(|| panic!("{}: no cut", row.file));
        assert_eq!(Some(cut.rule), row.cut_by, "{}", row.file);
        assert_eq!(Some(fed), row.cut_at, "{}", row.file);
    }
    assert_eq!(count, 6);
}

/// `expected.tsv` is true: the peaks of both bars in every row are what the
/// meter counts in its file.
#[test]
fn what_expected_tsv_says_the_meter_counts_is_what_it_counts() {
    for row in rows() {
        let peak = peak_of(row.text);
        assert_eq!(
            (peak.run, peak.tally),
            (row.peak_run, row.peak_tally),
            "{}: the run and the tally",
            row.file
        );
    }
}

/// The real thoughts of the engine fixtures (58 when this was written, 73 KB,
/// none over 5 KB) are never cut, and neither bar comes near its line.
#[test]
fn the_engine_fixtures_thoughts_are_never_cut() {
    let thoughts = fixture_thoughts();
    assert!(
        thoughts.len() >= 50,
        "found the fixtures: {}",
        thoughts.len()
    );
    for (name, text) in thoughts {
        assert!(!is_cut(&text), "{name}");
        let peak = peak_of(&text);
        assert!(peak.run <= 20 && peak.tally <= 20, "{name}: {peak:?}");
    }
}
