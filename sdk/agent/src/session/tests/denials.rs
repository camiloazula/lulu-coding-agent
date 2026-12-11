//! What the model reads when an approval question ends without an allow,
//! through the real op loop, the run loop and the real permission capability:
//! the words depend on who could be asked, and a call that was denied never
//! runs, however often the model sends it again.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::atomic::Ordering;

use model::{Part, RiskFinding};

use super::live_settings::{
    answer, approval_id, bash_call, chat, is_approval, is_idle, start_with, stop, text, until,
    write_call, SeenRequests,
};
use super::*;

/// The text of a call nobody could be asked about, whatever it was (no
/// findings): the second of the three texts.
const NOBODY_NO_FINDINGS: &str = "needs the user's approval and this run has nobody to ask, so \
    it did not run. Do not send it again: do the task another way, or say in your answer what \
    you could not do.";

/// The third of the three texts: a person said no.
const PERSON_SAID_NO: &str = "the user said no to this call. It did not run. Do not send it \
    again; do what the user says next.";

/// Every tool result in request `n`, in order, as the model was sent it.
fn results_in(requests: &SeenRequests, n: usize) -> Vec<String> {
    let requests = requests.lock().unwrap_or_else(PoisonError::into_inner);
    requests
        .get(n)
        .unwrap_or_else(|| panic!("no request {n}: {} were sent", requests.len()))
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect()
}

/// The `error` of a result the run loop wrote for a refused call.
fn error_of(result: &str) -> String {
    serde_json::from_str::<serde_json::Value>(result)
        .unwrap_or_else(|e| panic!("a JSON result: {e}: {result}"))["error"]
        .as_str()
        .unwrap_or_else(|| panic!("an error result: {result}"))
        .to_string()
}

/// What a driven session did: the questions it asked (the call and the
/// findings), the results the model was sent for its calls, in call order,
/// and how many times a tool ran.
struct Driven {
    asked: Vec<(String, Vec<RiskFinding>)>,
    results: Vec<String>,
    runs: usize,
}

/// Run one turn of `turns` in the manual mode and answer each question with
/// what `reply` says for its call.
async fn drive(
    turns: Vec<Vec<model::StreamEvent>>,
    reply: impl Fn(&str) -> ApprovalAnswer,
) -> Driven {
    let ((op_tx, mut event_rx, task, runs), _, requests) = start_with("manual", turns, None, None);
    chat(&op_tx, "s-1").await;
    let mut asked = Vec::new();
    loop {
        let (event, _) = until(&mut event_rx, |event| is_approval(event) || is_idle(event)).await;
        let AgentEvent::ApprovalRequest {
            call_id, findings, ..
        } = &event
        else {
            break;
        };
        answer(&op_tx, approval_id(&event), reply(call_id)).await;
        asked.push((call_id.clone(), findings.clone()));
    }
    stop(task).await;
    // Each call came in its own turn, so its result is the newest in the
    // request that follows it: the one request that carries it whole (an
    // older failure is cut to its first 200 bytes, the model having read it).
    let sent = requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .len();
    let results = (1..sent)
        .map(|n| results_in(&requests, n).pop().expect("a result"))
        .collect();
    Driven {
        asked,
        results,
        runs: runs.load(Ordering::SeqCst),
    }
}

fn call_ids(driven: &Driven) -> Vec<&str> {
    driven.asked.iter().map(|(id, _)| id.as_str()).collect()
}

fn is_repeat_refusal(result: &str) -> bool {
    error_of(result).starts_with("repeated call: you already made this exact")
}

/// The shell guard finds a line risky, and the run has nobody to ask: the
/// model reads the guard's own reason and target, that the call did not run,
/// and that sending it again is denied again. Sent at once again it is
/// refused as a repeat, never asked; sent again after another call ran it is
/// asked once more and denied in the same words. Nothing it denied ran.
#[tokio::test]
async fn an_unattended_risky_bash_line_says_why_and_is_denied_again() {
    let line = "rm -rf ~";
    let driven = drive(
        vec![
            bash_call("c1", line),
            bash_call("c2", line),
            write_call("c3"),
            bash_call("c4", line),
            text("I could not."),
        ],
        |call| {
            if call == "c3" {
                ApprovalAnswer::AllowOnce
            } else {
                ApprovalAnswer::Unattended
            }
        },
    )
    .await;

    assert_eq!(call_ids(&driven), ["c1", "c3", "c4"], "c2 was a repeat");
    let findings = &driven.asked[0].1;
    assert!(!findings.is_empty(), "the shell guard finds `{line}` risky");
    assert_eq!(driven.asked[0].1, driven.asked[2].1, "asked the same way");
    let target = findings[0].target.as_deref().expect("it is about `~`");
    let wanted = format!("{} (`{target}`)", findings[0].reason);

    assert_eq!(driven.results.len(), 4, "{:?}", driven.results);
    for denied in [&driven.results[0], &driven.results[3]] {
        let error = error_of(denied);
        let prefix = format!("denied: {NOBODY_NO_FINDINGS} Why it needs approval: ");
        assert!(error.starts_with(&prefix), "{error}");
        assert!(error.contains(&wanted), "the guard's own words: {error}");
        assert!(error.ends_with('.'), "{error}");
        assert!(!error.contains("user denied"), "{error}");
    }
    assert!(
        is_repeat_refusal(&driven.results[1]),
        "{:?}",
        driven.results
    );
    assert!(driven.results[2].contains("\"ok\""), "{:?}", driven.results);
    assert_eq!(driven.runs, 1, "only the allowed `save` ran");
}

/// Inline code the guard cannot read whole, with nobody to ask: the model
/// reads the guard's finding and, first, the way through (write the code to a
/// file with `write`, run the file), not "do the task another way". A person
/// who says no to the same line is told they said no, and nothing ran.
#[tokio::test]
async fn unattended_inline_code_is_told_to_use_a_script_file() {
    let line = "python3 -c \"import requests; requests.get('x')\"";
    for (answer, person) in [
        (ApprovalAnswer::Unattended, false),
        (ApprovalAnswer::Deny, true),
    ] {
        let driven = drive(
            vec![bash_call("c1", line), text("I could not.")],
            move |_| answer,
        )
        .await;

        assert_eq!(driven.results.len(), 1, "{:?}", driven.results);
        let findings = &driven.asked[0].1;
        assert_eq!(findings[0].rule, "unknown", "{findings:?}");
        let error = error_of(&driven.results[0]);
        if person {
            assert_eq!(error, format!("denied: {PERSON_SAID_NO}"));
        } else {
            let hint = "Do not send code inline: write it to a file with the write tool, then \
                run the file (`python3 solve.py`).";
            assert!(error.starts_with("denied: needs the user's approval and this run has nobody"));
            assert!(error.contains(hint), "{error}");
            assert!(
                error.contains("Why it needs approval: runs code the guard does not read (`requests.get('x')`)."),
                "the finding: {error}"
            );
            assert!(!error.contains("user denied"), "{error}");
        }
        assert_eq!(driven.runs, 0, "nothing ran");
    }
}

/// A writable call in the manual mode that no guard found anything in is
/// asked all the same; with nobody to ask the model reads the second text,
/// which has no findings to name, and the same call after another ran is
/// asked and denied the same way.
#[tokio::test]
async fn an_unattended_write_with_no_finding_reads_the_text_without_findings() {
    let driven = drive(
        vec![
            write_call("c1"),
            write_call("c2"),
            bash_call("c3", "cargo test"),
            write_call("c4"),
            text("I could not."),
        ],
        |call| {
            if call == "c3" {
                ApprovalAnswer::AllowOnce
            } else {
                ApprovalAnswer::Unattended
            }
        },
    )
    .await;

    assert_eq!(call_ids(&driven), ["c1", "c3", "c4"]);
    assert!(driven.asked.iter().all(|(_, findings)| findings.is_empty()));
    for denied in [&driven.results[0], &driven.results[3]] {
        assert_eq!(error_of(denied), format!("denied: {NOBODY_NO_FINDINGS}"));
    }
    assert!(
        is_repeat_refusal(&driven.results[1]),
        "{:?}",
        driven.results
    );
    assert_eq!(driven.runs, 1, "only the allowed `cargo test` ran");
}

/// A person's no is not "nobody to ask": the model reads that the user said
/// no, whatever the guard found. The deny is never kept: after another call
/// ran, the same call is asked about again and denied the same way.
#[tokio::test]
async fn a_persons_deny_reads_as_the_user_saying_no() {
    for call in [
        (|id: &str| write_call(id)) as fn(&str) -> Vec<model::StreamEvent>,
        |id: &str| bash_call(id, "rm -rf ~"),
    ] {
        let driven = drive(
            vec![
                call("c1"),
                bash_call("c2", "cargo test"),
                call("c3"),
                text("Understood."),
            ],
            |call| {
                if call == "c2" {
                    ApprovalAnswer::AllowOnce
                } else {
                    ApprovalAnswer::Deny
                }
            },
        )
        .await;

        assert_eq!(call_ids(&driven), ["c1", "c2", "c3"]);
        for denied in [&driven.results[0], &driven.results[2]] {
            assert_eq!(error_of(denied), format!("denied: {PERSON_SAID_NO}"));
        }
        assert_eq!(driven.runs, 1, "only the allowed `cargo test` ran");
    }
}

/// The answers are about one question each: the same session, a nobody-to-ask
/// answer, a person's no and an allow in turn read three different ways, and
/// only the allowed call runs.
#[tokio::test]
async fn each_question_is_answered_on_its_own() {
    let driven = drive(
        vec![
            bash_call("c1", "cargo build"),
            bash_call("c2", "cargo test"),
            bash_call("c3", "cargo fmt"),
            text("done"),
        ],
        |call| match call {
            "c1" => ApprovalAnswer::Unattended,
            "c2" => ApprovalAnswer::Deny,
            _ => ApprovalAnswer::AllowOnce,
        },
    )
    .await;

    assert_eq!(driven.runs, 1, "only the allowed call ran");
    assert_eq!(driven.results.len(), 3, "{:?}", driven.results);
    assert_eq!(
        error_of(&driven.results[0]),
        format!("denied: {NOBODY_NO_FINDINGS}")
    );
    assert_eq!(
        error_of(&driven.results[1]),
        format!("denied: {PERSON_SAID_NO}")
    );
    assert!(driven.results[2].contains("\"ok\""), "{:?}", driven.results);
}
