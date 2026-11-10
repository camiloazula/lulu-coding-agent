//! A tool name a weak model borrows from its training (`str_replace_editor`,
//! `read_file`, `view`) runs as the real tool, so every gate and the journal
//! must see the real tool too: an alias is no way around grounding, and what
//! the journal records is `edit` and `read`, never what the model called them.

use super::*;

/// The names the run loop maps to `edit` (`tool_alias`).
const EDIT_ALIASES: [&str; 6] = [
    "str_replace_editor",
    "str_replace",
    "str_replace_based_edit_tool",
    "text_editor",
    "edit_file",
    "apply_patch",
];

/// The names the run loop maps to `read` that read one file.
const READ_ALIASES: [&str; 5] = ["read_file", "view", "view_file", "open_file", "cat"];

/// The lists above are the table's: one that drifts from `tool_alias` would
/// leave an alias the tests below never try.
#[test]
fn the_alias_lists_are_the_run_loops_table() {
    for alias in EDIT_ALIASES {
        assert_eq!(tool_alias(alias), Some(ToolIdentity::Edit), "{alias}");
    }
    for alias in READ_ALIASES {
        assert_eq!(tool_alias(alias), Some(ToolIdentity::Read), "{alias}");
    }
}

fn edit_args(path: &str) -> String {
    serde_json::json!({
        "path": path,
        "old_str": "alpha-marker",
        "new_str": "beta-marker",
    })
    .to_string()
}

fn contents(dir: &tempfile::TempDir, name: &str) -> String {
    std::fs::read_to_string(dir.path().join(name)).expect("fixture")
}

/// An edit of a file not read this session, under each alias: the
/// read-before-edit gate refuses it, as it refuses a plain `edit`.
#[tokio::test]
async fn an_aliased_edit_of_a_file_never_read_is_refused() {
    for alias in EDIT_ALIASES {
        let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
        set_session_mode(&ctx, Mode::Bypass);
        let model = ScriptedModel::new(vec![
            call_turn("e1", alias, &edit_args("notes.md")),
            text_turn("could not edit"),
        ]);

        let result = runner(model, &dir)
            .run(ctx, "change alpha to beta in notes.md", &[])
            .await
            .expect("the run ends");

        let results = tool_results(&result.new_messages);
        assert!(
            results[0].contains("denied: read `notes.md` before editing it"),
            "{alias}: {results:?}"
        );
        assert_eq!(contents(&dir, "notes.md"), "alpha-marker\n", "{alias}");
    }
}

/// A read under a borrowed name is evidence like any read: a plain `edit` of
/// that file after it is not refused.
#[tokio::test]
async fn an_aliased_read_grounds_a_plain_edit() {
    for alias in READ_ALIASES {
        let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
        set_session_mode(&ctx, Mode::Bypass);
        let model = ScriptedModel::new(vec![
            call_turn("r1", alias, &read_args("notes.md")),
            call_turn("e1", "edit", &edit_args("notes.md")),
            text_turn("changed"),
        ]);
        let requests = model.requests.clone();

        runner(model, &dir)
            .run(ctx, "change alpha to beta in notes.md", &[])
            .await
            .expect("the run ends");

        let results = results_as_sent(&requests.lock().unwrap());
        assert!(results[0].contains("alpha-marker"), "{alias}: {results:?}");
        assert_eq!(contents(&dir, "notes.md"), "beta-marker\n", "{alias}");
    }
}

/// After a failing test run the model may not edit a test file to make it
/// pass, whatever it calls the edit.
#[tokio::test]
async fn an_aliased_edit_of_a_test_file_after_a_failing_test_is_refused() {
    for alias in EDIT_ALIASES {
        let (dir, ctx) = workspace(&[("parse_test.py", "alpha-marker\n")]);
        set_session_mode(&ctx, Mode::Bypass);
        let model = ScriptedModel::new(vec![
            call_turn("r1", "read", &read_args("parse_test.py")),
            // A runner that fails: a function stands in for `pytest` (a line
            // that only mentions it, such as `echo pytest failed`, is no run
            // of it; the function definition is read by the substring match).
            call_turn(
                "b1",
                "bash",
                r#"{"command":"pytest() { echo FAILED; return 1; }; pytest -x"}"#,
            ),
            call_turn("e1", alias, &edit_args("parse_test.py")),
            text_turn("could not edit"),
        ]);

        let result = runner(model, &dir)
            .run(ctx, "make the tests pass", &[])
            .await
            .expect("the run ends");

        let results = tool_results(&result.new_messages);
        assert!(
            results[2].contains(
                "denied: fix the code under test, not the test: `parse_test.py` is a test file"
            ),
            "{alias}: {results:?}"
        );
        assert_eq!(contents(&dir, "parse_test.py"), "alpha-marker\n", "{alias}");
    }
}

/// The journal names the tool that ran, not the name the model used.
#[tokio::test]
async fn the_journal_records_the_real_tool_name_of_an_aliased_call() {
    let (dir, ctx, layout) = journaled_workspace("20261027-alias-journal");
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("e1", "str_replace_editor", &edit_args("notes.md")),
        call_turn("r1", "read_file", &read_args("notes.md")),
        call_turn("e2", "apply_patch", &edit_args("notes.md")),
        call_turn("b1", "shell", r#"{"command":"echo done"}"#),
        text_turn("changed"),
    ]);

    runner(model, &dir)
        .run(ctx, "change alpha to beta in notes.md", &[])
        .await
        .expect("the run ends");

    let tools: Vec<String> = history::read_events_nofollow(dir.path(), &layout)
        .expect("journal should be readable")
        .into_iter()
        .filter(|event| event.kind == history::HistoryKind::ToolCompleted)
        .filter_map(|event| event.tool)
        .collect();
    assert_eq!(tools, ["edit", "read", "edit", "bash"]);
}

/// The run loop's own guards key on the tool that runs too: the same file
/// read again and again under `cat` is refused as a repeat, as it is under
/// `read`, and a `read` and a `cat` of it are one call.
#[tokio::test]
async fn a_repeated_aliased_read_is_refused_like_a_repeated_read() {
    for aliases in [["cat", "cat", "cat"], ["read", "cat", "view"]] {
        let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
        let mut turns: Vec<_> = aliases
            .iter()
            .enumerate()
            .map(|(i, alias)| call_turn(&format!("r{i}"), alias, &read_args("notes.md")))
            .collect();
        turns.push(text_turn("notes.md says alpha-marker."));

        let result = runner(ScriptedModel::new(turns), &dir)
            .run(ctx, "what is in notes.md?", &[])
            .await
            .expect("the run ends");

        let results = tool_results(&result.new_messages);
        assert_eq!(results.len(), 3, "{aliases:?}");
        assert!(
            results[0].contains("alpha-marker"),
            "{aliases:?}: {results:?}"
        );
        assert!(
            results[1..].iter().all(|r| repeated(r)),
            "{aliases:?}: {results:?}"
        );
    }
}

/// Reads under a borrowed name spend the gathering budget, so a model cannot
/// read on past it by calling `read` something else.
#[tokio::test]
async fn aliased_reads_count_against_the_gathering_budget() {
    let budget = GATHERING_BUDGET as usize;
    let files: Vec<(String, String)> = (0..budget + 2)
        .map(|i| (format!("f{i}.md"), format!("content-{i}\n")))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let (dir, ctx) = workspace(&refs);
    let mut turns: Vec<_> = (0..budget + 2)
        .map(|i| call_turn(&format!("r{i}"), "cat", &read_args(&format!("f{i}.md"))))
        .collect();
    turns.push(text_turn("Here is what I found."));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run(ctx, "summarise every file", &[])
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), budget + 2);
    for (i, body) in results.iter().enumerate() {
        if i < budget {
            assert!(body.contains(&format!("content-{i}")), "call {i}: {body}");
        } else {
            assert!(
                body.contains("read and search calls are used up for now"),
                "call {i}: {body}"
            );
        }
    }
}
