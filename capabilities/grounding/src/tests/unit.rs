use super::r11::{r11_layout, spill_workspace};
use super::*;
use crate::hooks::extract_target;
use crate::r11::{R11_MAX_SPANS, R11_MIN_SPAN_CHARS};
use serde_json::json;

#[test]
fn verbatim_spans_extracts_code_shapes_only() {
    let long_inline = "an_inline_span_long_enough_to_matter_0123456789";
    let text = format!(
        "Prose only. `short` and `{long_inline}` plus a block:\n\
             ```rust\nlet block_body_is_long_enough_to_be_a_span = 42;\n```\n\
             trailing prose."
    );
    let spans = verbatim_spans(&text);
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert!(spans[0].contains("block_body_is_long_enough"));
    assert_eq!(spans[1], long_inline);
    // Caps at R11_MAX_SPANS.
    let many = format!("`{}` ", "y".repeat(R11_MIN_SPAN_CHARS)).repeat(10);
    assert_eq!(verbatim_spans(&many).len(), R11_MAX_SPANS);
}

#[test]
fn read_excerpt_evidence_keeps_display_and_exact_source_lines() {
    let result = serde_json::json!({
            "code": "truncated",
            "data": {
                "excerpt": "--- first 2 lines ---\n1: alpha\n2: beta: value\n--- (9 lines elided) ---\n12: omega"
            }
        })
        .to_string();
    let evidence = read_excerpt_evidence(&result).unwrap();
    assert_eq!(evidence.len(), 2);
    assert!(evidence[0].contains("--- first 2 lines ---"));
    assert_eq!(evidence[1], "alpha\nbeta: value\nomega");

    let metadata_only = serde_json::json!({
        "code": "truncated",
        "data": { "excerpt": "" }
    })
    .to_string();
    assert!(read_excerpt_evidence(&metadata_only).unwrap().is_empty());
}

#[tokio::test]
async fn manifest_entry_keys_reads_parsed_entries() {
    let (ws, _rel) = spill_workspace(&"x".repeat(500), 100, 50);
    let keys = manifest_entry_keys(ws.path(), &r11_layout()).await;
    assert!(keys.contains("record-r11"));
    let bare = tempfile::TempDir::new().unwrap();
    assert!(manifest_entry_keys(bare.path(), &r11_layout())
        .await
        .is_empty());
}

#[test]
fn instructions_state_each_rule_once_in_its_step() {
    use capabilities_core::{Instruction, WorkflowStep};

    let steps = GroundingCapability::new().instructions();
    let text = |step: WorkflowStep| -> String {
        steps
            .iter()
            .filter(|i: &&Instruction| i.step == step)
            .map(|i| i.text.as_str())
            .collect()
    };
    assert!(text(WorkflowStep::Inspect).contains("I did not find X"));
    assert!(text(WorkflowStep::Modify).contains("before you edit it"));
    let report = text(WorkflowStep::Report);
    assert!(report.contains("file:line") && report.contains("tool result from this turn"));
    assert!(text(WorkflowStep::Test).is_empty());
    let all = steps
        .iter()
        .map(|i| i.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(all.matches("before you edit it").count(), 1, "{all}");
}

#[test]
fn extract_target_picks_the_right_field() {
    assert_eq!(
        extract_target(ToolIdentity::parse("read"), &json!({"path": "src/lib.rs"})).as_deref(),
        Some("src/lib.rs")
    );
    assert_eq!(
        extract_target(
            ToolIdentity::parse("bash"),
            &json!({"command": "cargo test"})
        )
        .as_deref(),
        Some("cargo test")
    );
    assert_eq!(extract_target(None, &json!({"query": "x"})), None);
    assert_eq!(
        extract_target(ToolIdentity::parse("read"), &json!({})),
        None
    );
}

#[test]
fn envelope_ok_reads_the_code() {
    assert!(envelope_ok(r#"{"code":"ok"}"#));
    assert!(envelope_ok(r#"{"code":"truncated"}"#));
    assert!(!envelope_ok(r#"{"code":"error","error":"no such file"}"#));
    // Agent-level failure shape: `{"error": ...}` with NO `code` field
    // (a gate denial or dispatch failure) must read as NOT ok.
    assert!(!envelope_ok(
        r#"{"error":"denied: read `x` before editing it"}"#
    ));
    assert!(!envelope_ok(r#"{"error":"some dispatch failure"}"#));
    // unparseable / plain-text → never invent a failure
    assert!(envelope_ok("not json"));
}

#[test]
fn parse_bash_extracts_exit_and_diagnostic() {
    let (exit, diag) = parse_bash(
        r#"{"code":"error","data":{"exit":1,"output":"Compiling a\nerror[E0382]: borrow\nnote: x"}}"#,
    );
    assert_eq!(exit, Some(1));
    assert_eq!(
        diag.as_deref(),
        Some("Compiling a\nerror[E0382]: borrow\nnote: x")
    );
    // A long output keeps its end, where the failure and the summary are.
    let long = format!("{}test result: FAILED", "Compiling a\n".repeat(400));
    let result = serde_json::json!({"code": "error", "data": {"exit": 101, "output": long}});
    let (_, diag) = parse_bash(&result.to_string());
    let diag = diag.expect("a diagnostic");
    assert!(
        diag.starts_with('…') && diag.ends_with("test result: FAILED"),
        "{diag}"
    );
    assert!(diag.len() <= MAX_DIAGNOSTIC_LEN + '…'.len_utf8());
    // No output, no diagnostic.
    let (_, none) = parse_bash(r#"{"code":"ok","data":{"exit":0,"output":""}}"#);
    assert_eq!(none, None);
}

/// Build a `Ledger` the same way `after_tool` does — through `record`, the
/// single writer that maintains the incremental fields `read_paths`/
/// `saw_failing_verify`/`last_verify` depend on — rather than a struct
/// literal that would bypass it.
fn ledger_of(obs: Vec<Observation>) -> Ledger {
    let mut ledger = Ledger::default();
    for o in obs {
        ledger.record(o);
    }
    ledger
}

#[test]
fn ledger_read_paths_dedupes_skips_errors_and_non_reads() {
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        read_obs("a.rs", true),
        read_obs("missing.rs", false),
        write_obs("b.rs", true),
        read_obs("c.rs", true),
    ]);
    assert_eq!(ledger.unchanged_reads(), vec!["a.rs", "c.rs"]);
    assert!(ledger.wrote_anything());
}

fn edit_obs(path: &str, ok: bool) -> Observation {
    Observation {
        tool: "edit".into(),
        target: Some(path.into()),
        ok,
        unchanged: false,
        exit: None,
        diagnostic: None,
        hits: None,
    }
}

#[test]
fn a_read_file_changed_after_the_read_is_not_unchanged() {
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        read_obs("b.rs", true),
        edit_obs("a.rs", true),
    ]);
    assert_eq!(ledger.unchanged_reads(), vec!["b.rs"]);
    // The R4 gate is not touched by it: a changed file still counts as read.
    assert!(ledger.is_read("a.rs"));
    assert!(ledger.wrote_path("a.rs"));
}

#[test]
fn a_file_read_again_after_a_change_is_listed_again() {
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        edit_obs("a.rs", true),
        read_obs("a.rs", true),
    ]);
    assert_eq!(ledger.unchanged_reads(), vec!["a.rs"]);
    // And a later change takes it out again.
    let changed_again = ledger_of(vec![
        read_obs("a.rs", true),
        edit_obs("a.rs", true),
        read_obs("a.rs", true),
        write_obs("a.rs", true),
    ]);
    assert!(changed_again.unchanged_reads().is_empty());
}

#[test]
fn a_failed_change_leaves_the_read_unchanged() {
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        edit_obs("a.rs", false),
        write_obs("a.rs", false),
    ]);
    assert_eq!(ledger.unchanged_reads(), vec!["a.rs"]);
}

/// A write that found the file as it would leave it is no write this turn:
/// R5 still bounces "I changed X" after it, and the read of the file stands.
#[test]
fn an_unchanged_write_is_no_write_and_leaves_the_read_unchanged() {
    let ledger = ledger_of(vec![read_obs("a.rs", true), unchanged_write_obs("a.rs")]);
    assert_eq!(ledger.unchanged_reads(), vec!["a.rs"]);
    assert!(!ledger.wrote_anything());
    assert!(!ledger.wrote_path(&ledger.normalize("a.rs")));
    // A real write after it is one.
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        unchanged_write_obs("a.rs"),
        write_obs("a.rs", true),
    ]);
    assert!(ledger.wrote_anything());
    assert!(ledger.unchanged_reads().is_empty());
}

#[test]
fn a_write_of_a_file_never_read_is_not_listed() {
    let ledger = ledger_of(vec![write_obs("new.rs", true), read_obs("a.rs", true)]);
    assert_eq!(ledger.unchanged_reads(), vec!["a.rs"]);
}

#[test]
fn a_change_is_matched_to_the_read_by_the_path_it_names() {
    let mut ledger = Ledger::default();
    ledger.workspace = std::path::PathBuf::from("/w");
    ledger.record(read_obs("src/a.rs", true));
    ledger.record(edit_obs("./src/../src/a.rs", true));
    assert!(ledger.unchanged_reads().is_empty());
}

#[test]
fn last_verify_finds_recent_test_command() {
    let ledger = ledger_of(vec![
        bash_obs("ls", 0, ""),
        bash_obs("cargo test", 1, "FAILED"),
        bash_obs("git status", 0, ""),
    ]);
    let v = ledger.last_verify().unwrap();
    assert_eq!(v.target.as_deref(), Some("cargo test"));
    assert_eq!(v.exit, Some(1));
    // a turn with no build/test command
    let empty = ledger_of(vec![bash_obs("ls -la", 0, "")]);
    assert!(empty.last_verify().is_none());
    // a passing test must NOT be shadowed by a later incidental grep that
    // merely contains the word "test"
    let shadowed = ledger_of(vec![
        bash_obs("cargo test", 0, ""),
        bash_obs("grep -rn test src/", 1, "no matches"),
    ]);
    assert_eq!(shadowed.last_verify().map(|o| o.exit), Some(Some(0)));
}

#[test]
fn claim_detectors_are_tight() {
    assert!(claims_code_change("i edited the file"));
    assert!(claims_code_change(
        "Made the change to runtime.rs".to_lowercase().as_str()
    ));
    assert!(!claims_code_change("you should edit the file"));
    // bare "i created"/"i wrote" must NOT fire on innocent prose
    assert!(!claims_code_change("i created a plan to refactor x"));
    assert!(!claims_code_change("i wrote a brief explanation above"));
    assert!(claims_success("all tests pass now"));
    assert!(!claims_success("this might affect passing arguments"));
    assert!(!claims_success(
        "the function works as expected per the docs"
    ));
}

#[test]
fn a_zero_claim_needs_a_bare_zero() {
    assert!(claims_zero("found 0 matches"));
    assert!(claims_zero("0 hits for needle"));
    assert!(!claims_zero("found 10 matches"));
    assert!(!claims_zero("version 1.0 is out"));
}

#[test]
fn claimed_counts_reads_counts_not_positions() {
    assert_eq!(claimed_counts("found 12 matches of needle", "needle"), [12]);
    assert_eq!(claimed_counts("needle appears 4 times", "needle"), [4]);
    assert_eq!(
        claimed_counts("there are 5 `unwrap(` calls", "unwrap("),
        [5]
    );
    assert!(claimed_counts("line 12 matches needle", "needle").is_empty());
    assert!(claimed_counts("the first 3 hits for needle", "needle").is_empty());
    assert!(claimed_counts("needle is in 2 files", "needle").is_empty());
    assert!(claimed_counts("needle2 matches", "needle").is_empty());
    assert!(claimed_counts("v1.5 matches needle", "needle").is_empty());
}

#[test]
fn is_verify_command_ignores_incidental_test_mentions() {
    assert!(is_verify_command("cargo test --workspace"));
    assert!(is_verify_command("pytest -q"));
    assert!(is_verify_command("npm run test"));
    assert!(!is_verify_command("grep -rn test src/"));
    assert!(!is_verify_command("ls test/"));
    assert!(!is_verify_command("cat tests/it.rs"));
}

#[test]
fn shell_output_evidence_strips_line_numbers_and_respects_the_budget() {
    let envelope =
        |output: &str| json!({"code": "ok", "data": {"exit": 0, "output": output}}).to_string();
    let shown = spill_evidence::shell_output_evidence(
        &envelope("12:grep line\n13-context line\n    14\tcat -n line\nplain"),
        usize::MAX,
    )
    .expect("output present");
    assert_eq!(
        shown,
        vec![
            "12:grep line\n13-context line\n    14\tcat -n line\nplain".to_string(),
            "grep line\ncontext line\ncat -n line\nplain".to_string(),
        ]
    );
    // Nothing to number: the output alone.
    assert_eq!(
        spill_evidence::shell_output_evidence(&envelope("plain"), usize::MAX),
        Some(vec!["plain".to_string()])
    );
    // Over the budget the result was offloaded, so it is not credited.
    let big = envelope(&"x".repeat(50));
    assert!(spill_evidence::shell_output_evidence(&big, 10).is_none());
    // No output, or not an envelope: nothing to credit.
    assert!(spill_evidence::shell_output_evidence(&envelope(""), usize::MAX).is_none());
    assert!(spill_evidence::shell_output_evidence("not json", usize::MAX).is_none());
}

/// The budget is a count of characters, as the spill that sets it counts:
/// an output of exactly the budget in multi-byte characters is under it.
#[test]
fn shell_output_evidence_budget_counts_characters_not_bytes() {
    let output = "é".repeat(100);
    let envelope = json!({"code": "ok", "data": {"exit": 0, "output": output}}).to_string();
    let chars = envelope.chars().count();
    assert!(envelope.len() > chars);
    assert!(spill_evidence::shell_output_evidence(&envelope, chars).is_some());
    assert!(spill_evidence::shell_output_evidence(&envelope, chars - 1).is_none());
}
