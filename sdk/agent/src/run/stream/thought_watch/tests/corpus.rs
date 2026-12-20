//! The committed corpus of thoughts (`run/tests/thoughts/`, its README says
//! what each is) and what `expected.tsv` says of each: its kind, what the
//! watch does with it, where, and what the meter's bars counted.

use super::*;

/// The file `name` of the corpus, whole.
macro_rules! files {
    ($($file:literal),* $(,)?) => {
        &[$(($file, include_str!(concat!("../../../tests/thoughts/", $file)))),*]
    };
}

/// Every thought of the corpus: the file's name and its text.
pub(super) const FILES: &[(&str, &str)] = files![
    "12_sse_events_quoted_3_times.txt",
    "140_sse_events_openai_shape.txt",
    "14_compile_errors_of_one_kind.txt",
    "25_glossary_lines_quoted_2_times.txt",
    "25_glossary_lines_quoted_3_times.txt",
    "40_sse_events_anthropic_shape.txt",
    "40_sse_events_openai_shape.txt",
    "58_fixtures_listed_with_sizes.txt",
    "80_sse_events_openai_shape.txt",
    "8_tool_schemas_alike_but_for_a_number.txt",
    "95_word_output_quoted_2_times.txt",
    "95_word_output_quoted_3_times.txt",
    "95_word_output_quoted_4_times.txt",
    "95_word_output_quoted_6_times.txt",
    "a_436_word_passage_said_3_times.txt",
    "a_436_word_passage_said_4_times.txt",
    "a_draft_said_again_then_a_final_copy.txt",
    "a_draft_said_twice.txt",
    "a_draft_then_its_revision.txt",
    "a_plan_restated_once.txt",
    "a_plan_restated_twice.txt",
    "a_retry_log_x40_only_the_clock_changes.txt",
    "a_retry_log_x8_only_the_clock_changes.txt",
    "an_endless_list_9_fixed_words_and_a_new_name.txt",
    "an_endless_list_one_short_line_a_new_name_in_each.txt",
    "arithmetic_rows_8_windows.txt",
    "bad_model_reasoning_step_weighs_case_x400.txt",
    "capabilities_walk_x30_5_remarks.txt",
    "cargo_lock_50_packages.txt",
    "cargo_test_output_x200.txt",
    "cargo_test_output_x60.txt",
    "case_table_60_rows.txt",
    "checklist_of_20_files.txt",
    "chinese_10_crate_same_remark_walk.txt",
    "chinese_20_crate_same_remark_walk.txt",
    "chinese_paragraph_re_read_3_times.txt",
    "chinese_thought_written_by_hand.txt",
    "code_quoted_3_times.txt",
    "code_quoted_twice.txt",
    "counting_1_to_60.txt",
    "deep_paths_x40.txt",
    "deep_paths_x40_names_listed_first.txt",
    "diff_lines_40_asserts.txt",
    "diff_lines_40_asserts_argument_counts_up.txt",
    "full_path_walk_x40_verdict_varies.txt",
    "git_stat_listing.txt",
    "grep_output_real_39_lines.txt",
    "grep_output_real_60_lines.txt",
    "hex_dump_40_rows.txt",
    "japanese_thought_written_by_hand.txt",
    "korean_thought_written_by_hand.txt",
    "log_summary_33_requests.txt",
    "long_fenced_code_quote.txt",
    "markdown_table_40_rows.txt",
    "matrix_of_digits_30x12.txt",
    "numbered_files_x40.txt",
    "same_verdict_walk_x150.txt",
    "same_verdict_walk_x30.txt",
    "same_verdict_walk_x30_files_listed_first.txt",
    "same_verdict_walk_x60.txt",
    "spanish_thought_written_by_hand.txt",
    "template_walk_x40_it_has_y.txt",
    "template_walk_x40_it_has_y_names_first.txt",
    "thought_budget_numbers.txt",
    "thought_grounding_progress.txt",
    "thought_guard_cases.txt",
    "thought_test_review.txt",
    "trace_i_i_i_sum_x40.txt",
    "trace_with_5_connectives_x40.txt",
    "two_hand_thoughts_in_one.txt",
    "walk_x20_the_same_24_word_verdict.txt",
    "walk_x40_the_same_30_word_verdict.txt",
    "walk_x60_the_same_24_word_verdict.txt",
];

/// What `expected.tsv` holds: one line to a file, tab separated.
const EXPECTED: &str = include_str!("../../../tests/thoughts/expected.tsv");

/// What a thought of the corpus is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// Not a loop, and never cut.
    NotALoop,
    /// A thought a bar of the meter cuts, though it is not a loop: the line
    /// is drawn here, and the row says where.
    OverTheLine,
    /// A loop the meter does not read, and the limits say so.
    NotRead,
}

/// One line of `expected.tsv`, and the text of its file.
#[derive(Debug)]
pub(super) struct Row {
    pub(super) file: String,
    pub(super) text: &'static str,
    pub(super) kind: Kind,
    /// The rule that cuts it, when one does.
    pub(super) cut_by: Option<RepeatRule>,
    /// The bytes fed when it is cut, when it is.
    pub(super) cut_at: Option<usize>,
    pub(super) peak_run: usize,
    pub(super) peak_tally: usize,
}

/// Every row of `expected.tsv`, in its order.
pub(super) fn rows() -> Vec<Row> {
    EXPECTED
        .lines()
        .skip(1)
        .map(|line| {
            let field: Vec<&str> = line.split('\t').collect();
            let text = FILES
                .iter()
                .find(|(name, _)| *name == field[0])
                .unwrap_or_else(|| panic!("{}: a row with no file in the table", field[0]))
                .1;
            let kind = match field[1] {
                "not_a_loop" => Kind::NotALoop,
                "over_the_line" => Kind::OverTheLine,
                "not_read" => Kind::NotRead,
                other => panic!("{}: a kind of {other}", field[0]),
            };
            let cut_by = [
                ("stale run", RepeatRule::StaleRun),
                ("stale tally", RepeatRule::StaleTally),
            ]
            .into_iter()
            .find(|(words, _)| field[3].contains(words))
            .map(|(_, rule)| rule);
            Row {
                file: field[0].to_string(),
                text,
                kind,
                cut_by,
                cut_at: field[4]
                    .strip_prefix("at ")
                    .and_then(|bytes| bytes.strip_suffix(" B"))
                    .map(|bytes| bytes.parse().expect("bytes")),
                peak_run: field[5].parse().expect("a peak"),
                peak_tally: field[6].parse().expect("a peak"),
            }
        })
        .collect()
}
