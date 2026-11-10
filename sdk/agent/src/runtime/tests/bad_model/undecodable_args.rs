//! A call whose arguments cannot decode is not an approval question. A weak
//! model sends `bash {}` (no `command`) and used to be asked about it, then
//! told `denied` when nobody answered, never what was wrong. The tool's own
//! decode error comes back instead, in every mode, with nobody asked, and the
//! call never runs.

use super::*;
use model::{ApprovalDecision, ApprovalProvider, RiskFinding};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A user who allows everything, and counts the questions put to them.
struct Allowing(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl ApprovalProvider for Allowing {
    async fn approve(
        &self,
        _tool: &str,
        _args: &serde_json::Value,
        _call_id: &str,
        _risks: &[RiskFinding],
    ) -> ApprovalDecision {
        self.0.fetch_add(1, Ordering::SeqCst);
        ApprovalDecision::Allow
    }
}

/// `args` sent to `tool` in `mode`: the results the model gets, the end of
/// the run and how many questions were asked. The user would allow anything.
async fn send(
    mode: Mode,
    tool: &str,
    args: &str,
    approver: bool,
) -> (Vec<String>, RunEnd<String>, usize, tempfile::TempDir) {
    let (dir, mut ctx) = workspace(&[("notes.md", "alpha\n")]);
    let asked = Arc::new(AtomicUsize::new(0));
    if approver {
        ctx.approval = Arc::new(Allowing(Arc::clone(&asked)));
    }
    set_session_mode(&ctx, mode);
    let model = ScriptedModel::new(vec![call_turn("c1", tool, args), text_turn("done")]);
    let result = runner(model, &dir)
        .run(ctx, "do it", &[])
        .await
        .expect("the run ends");
    let results = tool_results(&result.new_messages);
    (results, result.end, asked.load(Ordering::SeqCst), dir)
}

#[tokio::test]
async fn bash_without_a_command_gets_the_decode_error_and_asks_nobody_in_every_mode() {
    for mode in [Mode::Manual, Mode::Auto, Mode::Bypass] {
        for approver in [true, false] {
            let (results, end, asked, _dir) = send(mode, "bash", "{}", approver).await;
            assert_eq!(asked, 0, "nobody is asked about `bash {{}}` in {mode:?}");
            assert!(
                matches!(end, RunEnd::Output(_)),
                "with nobody to ask it used to end deferred; now the model goes on: {end:?}"
            );
            assert_eq!(results.len(), 1, "{results:?}");
            let error = serde_json::from_str::<serde_json::Value>(&results[0])
                .expect("an error result")["error"]
                .as_str()
                .expect("an error")
                .to_string();
            assert!(
                error.starts_with("tool argument decode failed:") && error.contains("command"),
                "the decode error, not `denied`: {error}"
            );
            assert!(!results[0].contains("denied"), "{}", results[0]);
        }
    }
}

/// Every typed tool is checked, a wrong type as much as a missing field, and
/// a file tool as much as the shell: none of them asks or runs. (An `edit` of
/// a file not read yet is refused by the grounding gate, a pure gate that
/// judges first, with its own words; the decode error follows once the file
/// has been read.)
#[tokio::test]
async fn undecodable_arguments_ask_nobody_for_any_typed_tool() {
    for (tool, args) in [
        ("bash", r#"{"command": 5}"#),
        ("write", r#"{"path": "a.txt"}"#),
        ("read", r#"{"path": 5}"#),
    ] {
        for mode in [Mode::Manual, Mode::Auto] {
            let (results, end, asked, dir) = send(mode, tool, args, true).await;
            assert_eq!(asked, 0, "{tool} {args} in {mode:?}");
            assert!(matches!(end, RunEnd::Output(_)), "{tool}: {end:?}");
            assert!(
                results[0].contains("tool argument decode failed"),
                "{tool}: {}",
                results[0]
            );
            assert_eq!(
                std::fs::read_to_string(dir.path().join("notes.md")).expect("notes"),
                "alpha\n",
                "{tool} ran nothing"
            );
            assert!(!dir.path().join("a.txt").exists(), "{tool} wrote nothing");
        }
    }
}

/// A call that does decode is still put to the gate as before: the check
/// replaces no question a decodable call had.
#[tokio::test]
async fn a_decodable_risky_call_is_still_asked_about() {
    let (results, _end, asked, _dir) = send(
        Mode::Manual,
        "bash",
        r#"{"command": "cat ~/.ssh/id_ed25519"}"#,
        true,
    )
    .await;
    assert_eq!(asked, 1, "{results:?}");
}

// A call that could not run is no call that ran. What the guards after a
// dispatch do with it:
//
// - forgiving a denial: no (nothing ran since, so what the gate wanted has not
//   happened), and it leaves the denial's mark as it was;
// - the edit retry guard: it is no failed edit, and an undecodable `read`
//   lifts nothing (no read happened);
// - the gathering count: not counted (nothing was gathered);
// - the refused-call streak: not a refusal, as before;
// - the work ledger and the redundant-result guard: nothing to record or to
//   compare, as before (a failure is skipped by both);
// - the repeat guard: counted before dispatch, so the same call sent again is
//   still stopped.

/// The tool result answering `call_id` in `messages`.
fn result_of(messages: &[Message], call_id: &str) -> String {
    messages
        .iter()
        .flat_map(|m| &m.parts)
        .find_map(|part| match part {
            Part::ToolResult {
                call_id: id,
                content,
            } if id == call_id => Some(content.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no result for {call_id}"))
}

fn edit_args(path: &str, old: &str, new: &str) -> String {
    serde_json::json!({ "path": path, "old_str": old, "new_str": new }).to_string()
}

/// A gate refused a call while the gathering budget was spent, which leaves
/// reading open so the refusal can be answered (`gate_is_waiting`). A call
/// that could not run in between (`bash {}`) is not a call that ran: the
/// refusal still waits, and the read it asked for is let through.
#[tokio::test]
async fn an_undecodable_call_does_not_forgive_a_waiting_denial() {
    let budget = GATHERING_BUDGET as usize;
    let mut files: Vec<(String, String)> = (0..budget)
        .map(|i| (format!("f{i}.md"), format!("content-{i}\n")))
        .collect();
    files.push(("notes.md".to_string(), "the notes\n".to_string()));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let (dir, ctx) = workspace(&refs);
    set_session_mode(&ctx, Mode::Bypass);
    let mut turns: Vec<_> = (0..budget)
        .map(|i| call_turn(&format!("r{i}"), "read", &read_args(&format!("f{i}.md"))))
        .collect();
    turns.extend([
        // Grounding refuses the edit of a file not read yet.
        call_turn("e1", "edit", &edit_args("notes.md", "the", "a")),
        call_turn("b1", "bash", "{}"),
        // The read the refusal asked for, with the budget spent.
        call_turn("r-notes", "read", &read_args("notes.md")),
        text_turn("done"),
    ]);

    let result = runner(ScriptedModel::new(turns), &dir)
        .run(ctx, "tidy the notes", &[])
        .await
        .expect("the run ends");

    let refused = result_of(&result.new_messages, "e1");
    assert!(refused.contains("denied: read `notes.md`"), "{refused}");
    let undecodable = result_of(&result.new_messages, "b1");
    assert!(
        undecodable.contains("tool argument decode failed"),
        "{undecodable}"
    );
    let read = result_of(&result.new_messages, "r-notes");
    assert!(
        read.contains("the notes") && !read.contains("are used up for now"),
        "the refusal still waits for its read: {read}"
    );
    assert_eq!(result.end, RunEnd::Output("done".into()));
}

/// The same denial is forgiven by a call that ran, as before: the contrast
/// that shows the test above is about the undecodable call and nothing else.
#[tokio::test]
async fn a_call_that_ran_still_forgives_a_waiting_denial() {
    let budget = GATHERING_BUDGET as usize;
    let mut files: Vec<(String, String)> = (0..budget)
        .map(|i| (format!("f{i}.md"), format!("content-{i}\n")))
        .collect();
    files.push(("notes.md".to_string(), "the notes\n".to_string()));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let (dir, ctx) = workspace(&refs);
    set_session_mode(&ctx, Mode::Bypass);
    let mut turns: Vec<_> = (0..budget)
        .map(|i| call_turn(&format!("r{i}"), "read", &read_args(&format!("f{i}.md"))))
        .collect();
    turns.extend([
        call_turn("e1", "edit", &edit_args("notes.md", "the", "a")),
        // A call that runs (a write elsewhere), then the read.
        call_turn("w1", "write", r#"{"path":"other.md","content":"x\n"}"#),
        call_turn("r-notes", "read", &read_args("notes.md")),
        text_turn("done"),
    ]);

    let result = runner(ScriptedModel::new(turns), &dir)
        .run(ctx, "tidy the notes", &[])
        .await
        .expect("the run ends");

    assert!(dir.path().join("other.md").exists());
    let read = result_of(&result.new_messages, "r-notes");
    assert!(
        read.contains("the notes"),
        "a write restores the budget: {read}"
    );
}

/// An undecodable `edit` is no failed edit: after one failed edit and one
/// that could not run, a correct edit is still let through. Had it counted,
/// the third would have been refused until a read.
#[tokio::test]
async fn an_undecodable_edit_is_not_a_failed_edit() {
    let (dir, ctx) = workspace(&[("a.txt", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r0", "read", &read_args("a.txt")),
        call_turn("e1", "edit", &edit_args("a.txt", "alpah", "omega")),
        // No `new_str`: it cannot decode.
        call_turn("e2", "edit", r#"{"path":"a.txt","old_str":"alpha"}"#),
        call_turn("e3", "edit", &edit_args("a.txt", "alpha", "omega")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "rename alpha", &[])
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "e2").contains("tool argument decode failed"));
    assert!(
        result_of(&result.new_messages, "e3").contains("EDITED a.txt"),
        "{}",
        result_of(&result.new_messages, "e3")
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "omega\n"
    );
}

/// An undecodable `read` of a path lifts nothing: after two failed edits the
/// refusal stands until a read that ran.
#[tokio::test]
async fn an_undecodable_read_does_not_lift_the_retry_guard() {
    let (dir, ctx) = workspace(&[("a.txt", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r0", "read", &read_args("a.txt")),
        call_turn("e1", "edit", &edit_args("a.txt", "alpah", "omega")),
        call_turn("e2", "edit", &edit_args("a.txt", "alhpa", "omega")),
        // A read that cannot decode: no lines came back.
        call_turn("r1", "read", r#"{"path":"a.txt","start_line":"x"}"#),
        call_turn("e3", "edit", &edit_args("a.txt", "alpha", "omega")),
        call_turn("r2", "read", &read_args("a.txt")),
        call_turn("e4", "edit", &edit_args("a.txt", "alpha", "omega")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run(ctx, "rename alpha", &[])
        .await
        .expect("the run ends");

    // The request right after the read: the run later supersedes a read of a
    // file the turn changed, so the saved view no longer holds the answer.
    let undecodable = result_of(&requests.lock().unwrap()[4].messages, "r1");
    assert!(
        undecodable.contains("tool argument decode failed"),
        "{undecodable}"
    );
    let refused = result_of(&result.new_messages, "e3");
    assert!(
        refused.contains("read a.txt before editing it again"),
        "the guard stands: {refused}"
    );
    assert!(result_of(&result.new_messages, "e4").contains("EDITED a.txt"));
}

/// An undecodable gathering call gathers nothing, so it spends none of the
/// budget: with one less valid read than the budget plus one that could not
/// run, the budget's last read still runs.
#[tokio::test]
async fn an_undecodable_read_spends_none_of_the_gathering_budget() {
    let budget = GATHERING_BUDGET as usize;
    let files: Vec<(String, String)> = (0..budget)
        .map(|i| (format!("f{i}.md"), format!("content-{i}\n")))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let (dir, ctx) = workspace(&refs);
    set_session_mode(&ctx, Mode::Bypass);
    let mut turns: Vec<_> = (0..budget - 1)
        .map(|i| call_turn(&format!("r{i}"), "read", &read_args(&format!("f{i}.md"))))
        .collect();
    turns.extend([
        call_turn("bad", "read", r#"{"path":"f0.md","start_line":"x"}"#),
        call_turn("last", "read", &read_args(&format!("f{}.md", budget - 1))),
        text_turn("done"),
    ]);

    let result = runner(ScriptedModel::new(turns), &dir)
        .run(ctx, "read them all", &[])
        .await
        .expect("the run ends");

    let last = result_of(&result.new_messages, "last");
    assert!(last.contains(&format!("content-{}", budget - 1)), "{last}");
}

/// A run of different calls that cannot decode is not a stuck loop: they are
/// no refused repeats, so the streak that ends a turn does not count them.
#[tokio::test]
async fn undecodable_calls_are_not_a_refusal_streak() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let turns: Vec<_> = (0..6)
        .map(|n| {
            call_turn(
                &format!("b{n}"),
                "bash",
                &format!(r#"{{"timeout": "{n}x"}}"#),
            )
        })
        .chain([text_turn("done")])
        .collect();
    let result = runner(ScriptedModel::new(turns), &dir)
        .run(ctx, "do it", &[])
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output("done".into()));
}

/// The same undecodable call sent twice is still a repeat: the second is
/// stopped by the repeat guard, as any identical call is.
#[tokio::test]
async fn the_same_undecodable_call_sent_again_is_still_a_repeat() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", "{}"),
        call_turn("b2", "bash", "{}"),
        text_turn("done"),
    ]);
    let result = runner(model, &dir)
        .run(ctx, "do it", &[])
        .await
        .expect("the run ends");
    assert!(result_of(&result.new_messages, "b1").contains("tool argument decode failed"));
    // The refusal gives back what the first call returned: its decode error.
    let refusal = result_of(&result.new_messages, "b2");
    assert!(refusal.contains("repeated call: you already made this exact `bash` call"));
    assert!(
        refusal.contains("Its result was: tool argument decode failed: missing field `command`."),
        "{refusal}"
    );
}
