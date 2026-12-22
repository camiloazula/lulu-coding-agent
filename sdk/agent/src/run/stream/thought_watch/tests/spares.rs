//! Thoughts that are not loops, and must never be cut: what the engine
//! fixtures hold of real thoughts, and what a model writes that only looks
//! like a loop (a list, a quote, a walk, a trace), in the committed corpus of
//! `run/tests/thoughts/`.

use std::collections::BTreeSet;

use super::corpus::{rows, Kind, FILES};
use super::*;

/// What a thought that is not a loop never reaches, on the streak (the bar is
/// 100 words), on the tally (the bar is 300 words), on the chorus (the bar is
/// 35 lines) and on the template bar (the bar is 40 lines): a margin of two
/// fifths on the first, a half on the second, two fifths on the third and a
/// half on the fourth.
pub(super) const WORST_STREAK: usize = 60;
pub(super) const WORST_TALLY: usize = 150;
pub(super) const WORST_CHORUS: usize = 20;
pub(super) const WORST_TEMPLATE: usize = 20;

/// The rows that are not loops and come inside the line, held only to not
/// being cut: the same 24-word verdict about 20 files, the tags of a
/// repository (a count is one word, and a list of tags is a count with
/// something after it), three outputs of a tool that says the same few
/// lines for each of its files (`cargo test` of 37 crates, half of them
/// without tests, `jest` of 25 files, 20 drafted tests in a fence), which
/// the chorus reads at 22, 23 and 25 of its 35, a review of 30 files with
/// three fixed lines for each, which it reads at 28, and six that the
/// template bar reads at 31 to 34 of its 40: server-sent events that differ
/// by one word, a question about each of 37 crates answered `No.`, and a
/// sentence about each of them over one fixed line, two sentences over two,
/// or two or four sentences each over the same one.
const NEAR_THE_LINE: [&str; 12] = [
    "walk_x20_the_same_24_word_verdict.txt",
    "git_tags_v1_n_0_x30.txt",
    "cargo_test_workspace_37_crates_half_with_tests.txt",
    "jest_output_25_files_generic_test_names.txt",
    "rust_fence_20_drafted_tests_4_boilerplate_lines_each.txt",
    "40_sse_events_anthropic_shape_one_word_deltas.txt",
    "question_walk_one_word_answer_x37.txt",
    "sentence_heading_walk_1_fixed_line_x37.txt",
    "sentence_heading_walk_2_fixed_lines_x37.txt",
    "sentence_heading_walk_2_sentences_1_fixed_line_x37.txt",
    "sentence_heading_walk_4_sentences_1_fixed_line_x37.txt",
    "file_review_x30_3_fixed_lines.txt",
];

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
/// stays far under all four bars: a trace, a log, a diff, a table, a list, a
/// quote, a walk, a draft said again, text in other scripts.
#[test]
fn a_thought_that_is_not_a_loop_is_never_cut_and_stays_far_from_all_four_bars() {
    let mut count = 0;
    for row in rows().into_iter().filter(|row| row.kind == Kind::NotALoop) {
        count += 1;
        assert!(!is_cut(row.text), "{}", row.file);
        if NEAR_THE_LINE.contains(&row.file.as_str()) {
            continue;
        }
        let peak = peak_of(row.text);
        assert!(
            peak.streak <= WORST_STREAK
                && peak.tally <= WORST_TALLY
                && peak.chorus <= WORST_CHORUS
                && peak.template <= WORST_TEMPLATE,
            "{}: {peak:?}, the lines are {WORST_STREAK}, {WORST_TALLY}, {WORST_CHORUS} and \
             {WORST_TEMPLATE}",
            row.file
        );
    }
    assert_eq!(count, 80);
}

/// What says a new thing at every line is not read: a loop that is a list of
/// names is not cut, and the corpus says so.
#[test]
fn an_endless_list_of_new_things_is_not_read_and_not_cut() {
    for row in rows().into_iter().filter(|row| row.kind == Kind::NotRead) {
        assert!(!is_cut(row.text), "{}", row.file);
        let peak = peak_of(row.text);
        assert!(
            peak.streak < 20 && peak.tally < 20 && peak.chorus < 20 && peak.template < 20,
            "{}: {peak:?}",
            row.file
        );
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
        assert!(fed <= row.bytes, "{}: cut inside the file", row.file);
    }
    assert_eq!(count, 28);
}

/// `expected.tsv` is true: the peaks of the four bars in every row are what
/// the meter counts in its file.
#[test]
fn what_expected_tsv_says_the_meter_counts_is_what_it_counts() {
    for row in rows() {
        let peak = peak_of(row.text);
        assert_eq!(
            (peak.streak, peak.tally, peak.chorus, peak.template),
            (
                row.peak_streak,
                row.peak_tally,
                row.peak_chorus,
                row.peak_template
            ),
            "{}: the streak, the tally, the chorus and the template bar",
            row.file
        );
    }
}

/// The real thoughts of the engine fixtures (58 when this was written, 73 KB,
/// none over 5 KB) are never cut, and no bar comes near its line.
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
        assert!(
            peak.streak <= 20 && peak.tally <= 20 && peak.chorus <= 20 && peak.template <= 20,
            "{name}: {peak:?}"
        );
    }
}

/// The four leads (about 225 words of prose each, the beginning of every loop
/// of the tests) are thoughts, and are never cut.
#[test]
fn the_leads_are_never_cut() {
    use super::shapes::{LEAD_CONFIG, LEAD_GROUNDING, LEAD_WATCH, LEAD_ZH};
    for (name, lead) in [
        ("lead_grounding", LEAD_GROUNDING),
        ("lead_watch", LEAD_WATCH),
        ("lead_config", LEAD_CONFIG),
        ("lead_zh", LEAD_ZH),
    ] {
        assert!(!is_cut(lead), "{name}");
        let peak = peak_of(lead);
        assert!(
            peak.streak <= 4 && peak.tally <= 4 && peak.chorus <= 4 && peak.template <= 4,
            "{name}: {peak:?}"
        );
    }
}
