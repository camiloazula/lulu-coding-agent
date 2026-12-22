//! The committed corpus of thoughts (`run/tests/thoughts/`, its README says
//! what each is) and what `expected.tsv` says of each: its kind, what the
//! watch does with it, where, and what the meter's four bars counted.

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
    "40_sse_events_anthropic_shape_one_word_deltas.txt",
    "40_sse_events_openai_shape.txt",
    "58_fixtures_listed_with_sizes.txt",
    "60_sse_events_anthropic_shape_one_word_deltas.txt",
    "80_sse_events_openai_shape.txt",
    "8_tool_schemas_alike_but_for_a_number.txt",
    "95_word_output_quoted_2_times.txt",
    "95_word_output_quoted_3_times.txt",
    "95_word_output_quoted_4_times.txt",
    "95_word_output_quoted_6_times.txt",
    "a_130_word_plan_restated_5_times.txt",
    "a_436_word_passage_said_3_times.txt",
    "a_436_word_passage_said_4_times.txt",
    "a_draft_said_again_then_a_final_copy.txt",
    "a_draft_said_twice.txt",
    "a_draft_then_its_revision.txt",
    "a_plan_restated_once.txt",
    "a_plan_restated_twice.txt",
    "a_retry_log_x40_only_the_clock_changes.txt",
    "a_retry_log_x8_only_the_clock_changes.txt",
    "access_log_60_requests_a_health_check_between.txt",
    "an_endless_list_9_fixed_words_and_a_new_name.txt",
    "an_endless_list_one_short_line_a_new_name_in_each.txt",
    "arithmetic_rows_8_windows.txt",
    "bad_model_reasoning_step_weighs_case_x400.txt",
    "capabilities_walk_x30_5_remarks.txt",
    "cargo_lock_50_packages.txt",
    "cargo_test_output_x200.txt",
    "cargo_test_output_x60.txt",
    "cargo_test_workspace_37_crates_half_with_tests.txt",
    "cargo_test_workspace_37_crates_no_tests.txt",
    "case_table_60_rows.txt",
    "checklist_of_20_files.txt",
    "checklist_walk_1_fixed_line_x120.txt",
    "checklist_walk_2_fixed_lines_x60.txt",
    "checklist_walk_3_fixed_lines_x40.txt",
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
    "file_review_x30_3_fixed_lines.txt",
    "full_path_walk_x40_verdict_varies.txt",
    "function_30_lines_redrafted_6_times.txt",
    "git_stat_listing.txt",
    "git_tags_v1_n_0_x30.txt",
    "grep_output_real_39_lines.txt",
    "grep_output_real_60_lines.txt",
    "hex_dump_40_rows.txt",
    "hosts_10_0_0_n_up_x50.txt",
    "japanese_thought_written_by_hand.txt",
    "jest_output_25_files_generic_test_names.txt",
    "jest_output_40_files_generic_test_names.txt",
    "korean_thought_written_by_hand.txt",
    "log_summary_33_requests.txt",
    "long_fenced_code_quote.txt",
    "markdown_table_40_rows.txt",
    "matrix_of_digits_30x12.txt",
    "nightly_log_31_days_only_the_date_changes.txt",
    "number_search_x60_not_zero.txt",
    "numbered_files_x40.txt",
    "question_walk_one_word_answer_x37.txt",
    "question_walk_one_word_answer_x60.txt",
    "real_grep_25_lines_quoted_4_times.txt",
    "real_path_walk_x100_3_rotating_12_word_remarks.txt",
    "real_path_walk_x100_the_same_16_word_remark.txt",
    "real_path_walk_x200_3_rotating_12_word_remarks.txt",
    "rust_fence_20_drafted_tests_4_boilerplate_lines_each.txt",
    "rust_fence_25_drafted_tests_4_boilerplate_lines_each.txt",
    "rustc_60_errors_the_same_help_line.txt",
    "same_3_code_lines_quoted_15_times.txt",
    "same_verdict_walk_x150.txt",
    "same_verdict_walk_x30.txt",
    "same_verdict_walk_x30_files_listed_first.txt",
    "same_verdict_walk_x60.txt",
    "sentence_heading_walk_1_fixed_line_x20.txt",
    "sentence_heading_walk_1_fixed_line_x37.txt",
    "sentence_heading_walk_1_fixed_line_x60.txt",
    "sentence_heading_walk_2_fixed_lines_x37.txt",
    "sentence_heading_walk_2_sentences_1_fixed_line_x37.txt",
    "sentence_heading_walk_4_sentences_1_fixed_line_x37.txt",
    "short_heading_walk_1_fixed_line_x120.txt",
    "short_heading_walk_2_fixed_lines_x37.txt",
    "short_heading_walk_3_fixed_lines_x37.txt",
    "spanish_thought_written_by_hand.txt",
    "template_walk_x40_it_has_y.txt",
    "template_walk_x40_it_has_y_names_first.txt",
    "thought_budget_numbers.txt",
    "thought_grounding_progress.txt",
    "thought_guard_cases.txt",
    "thought_test_review.txt",
    "todo_list_6_items_restated_14_times.txt",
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
    /// The size of the file, which the row states and the file is.
    pub(super) bytes: usize,
    /// The rule that cuts it, when one does.
    pub(super) cut_by: Option<RepeatRule>,
    /// The bytes fed when it is cut, when it is.
    pub(super) cut_at: Option<usize>,
    pub(super) peak_streak: usize,
    pub(super) peak_tally: usize,
    pub(super) peak_chorus: usize,
    pub(super) peak_template: usize,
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
                ("stale streak", RepeatRule::StaleStreak),
                ("stale tally", RepeatRule::StaleTally),
                ("stale chorus", RepeatRule::StaleChorus),
                ("stale template", RepeatRule::StaleTemplate),
            ]
            .into_iter()
            .find(|(words, _)| field[3].contains(words))
            .map(|(_, rule)| rule);
            let cut_at = field[4]
                .strip_prefix("at ")
                .and_then(|bytes| bytes.strip_suffix(" B"))
                .map(|bytes| bytes.parse().expect("bytes"));
            let bytes: usize = field[2].parse().expect("a size");
            assert_eq!(text.len(), bytes, "{}: the size the row states", field[0]);
            // A row says it is cut with a rule and a place, or says neither.
            assert_eq!(
                field[3].starts_with("not cut"),
                cut_by.is_none() && cut_at.is_none(),
                "{}: the verdict, {:?}",
                field[0],
                field[3]
            );
            assert_eq!(
                kind == Kind::OverTheLine,
                cut_by.is_some(),
                "{}: only a row over the line is cut",
                field[0]
            );
            Row {
                file: field[0].to_string(),
                text,
                kind,
                bytes,
                cut_by,
                cut_at,
                peak_streak: field[5].parse().expect("a peak"),
                peak_tally: field[6].parse().expect("a peak"),
                peak_chorus: field[7].parse().expect("a peak"),
                peak_template: field[8].parse().expect("a peak"),
            }
        })
        .collect()
}
