//! The bash tool's tests: summaries, hints, notes, the sandbox's refusals and the logs.
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::Mutex;

use capabilities_core::{RecoverPoisonedLock, ToolCode};
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

use super::*;

mod failed_searches;

#[test]
fn a_clamped_successful_command_is_truncated_not_ok() {
    // One meaning of `truncated` (see `ToolCode`): a call that worked but
    // whose output was capped. The flag in `data` agrees with the code.
    let big = "row of output\n".repeat(3_000);
    let out = shape_result("seq 1 6000", 0, &big, None);
    assert_eq!(out.code, ToolCode::Truncated);
    // The remedy is a command to run, since `bash` has no range to ask for.
    let next = out
        .next
        .clone()
        .expect("a clamped result says what to do next");
    assert!(next.contains("| grep") && next.contains("`read`"), "{next}");
    // A command that changed something is not to be run twice for its output.
    assert!(next.contains("do not run it again"), "{next}");
    assert!(
        next.len() <= capabilities_core::MAX_NEXT_BYTES,
        "{}",
        next.len()
    );
    let data = out.data.expect("a clamped result carries its data");
    assert!(data.truncated);
    assert!(data.total_bytes > data.output.len());
}

#[test]
fn a_whole_successful_command_is_ok() {
    let out = shape_result("echo hi", 0, "hi\n", None);
    assert_eq!(out.code, ToolCode::Ok);
    assert!(!out.data.expect("data").truncated);
}

#[test]
fn a_clamped_failing_command_is_an_error_that_keeps_its_output() {
    // A non-zero exit is a failed call: `error` wins over `truncated`, and
    // the partial output still comes back.
    let big = "row of output\n".repeat(3_000);
    let out = shape_result("cat big.log", 1, &big, None);
    assert_eq!(out.code, ToolCode::Error);
    // `next` belongs to a capped success; a failure's `error` says why.
    assert_eq!(out.next, None);
    let data = out.data.expect("a failure that ran keeps its data");
    assert!(data.truncated);
    assert_eq!(data.exit, Some(1));
}

#[test]
fn a_stderr_only_failure_is_summarised_by_its_first_real_line() {
    // With no stdout the raw text starts at the marker; the summary names
    // the error, not `[stderr]`.
    let raw = "\n[stderr]\n\nerror[E0425]: cannot find value `x`\n  --> src/lib.rs:3:5\n";
    let out = shape_result("cargo build", 1, raw, None);
    assert_eq!(out.summary, "exit=1: error[E0425]: cannot find value `x`");
    assert_eq!(out.code, ToolCode::Error);
}

#[test]
fn a_marker_only_output_gives_a_bare_exit_summary() {
    let out = shape_result("true", 0, "\n[stderr]\n", None);
    assert_eq!(out.summary, "exit=0");
}

#[test]
fn short_output_is_passed_through_whole() {
    let (out, truncated) = clamp_output("hello\nworld");
    assert_eq!(out, "hello\nworld");
    assert!(!truncated);
}

#[test]
fn long_output_keeps_head_and_tail_and_says_so() {
    // The old behaviour was a bare 800-byte tail: a `cat` of a 7 KB file
    // showed the model its last 11 percent and nothing else. Now the head
    // survives, the cut is marked, and the flag says it happened.
    use std::fmt::Write as _;
    let mut big = String::new();
    for i in 0..2_000 {
        let _ = writeln!(big, "line {i}: some output text");
    }
    let (out, truncated) = clamp_output(&big);
    assert!(truncated);
    assert!(out.starts_with("line 0:"));
    assert!(out.contains("line 1999:"));
    assert!(out.contains("chars omitted"));
    assert!(out.chars().count() < big.chars().count());
}

/// What a `run_bash` result says of reading through the shell: the hint
/// rides on the first command of a turn that only reads, and on no other.
async fn hint_of(inner: &Arc<Inner>, ctx: &CapabilityContext, command: &str) -> Option<String> {
    let out = run_bash(
        inner,
        ctx,
        command.to_string(),
        BashCaller::Model { background: false },
    )
    .await;
    out.data
        .expect("a command that ran has data")
        .inspection_hint
}

#[tokio::test]
async fn reading_through_the_shell_gets_the_hint_once_a_turn() {
    let dir = tempfile::tempdir().expect("temp workspace");
    std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
    let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
    let mut ctx = CapabilityContext::detached();
    ctx.run.id = Arc::from("turn-1");
    // Commands that do not only read get none, and use none up: a build,
    // and a line that starts with `cat` but writes a file.
    assert_eq!(hint_of(&inner, &ctx, "echo built").await, None);
    assert_eq!(
        hint_of(&inner, &ctx, "cat > b.txt << 'EOF'\ntwo\nEOF").await,
        None
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("b.txt")).unwrap(),
        "two\n"
    );
    let hint = hint_of(&inner, &ctx, "cat a.txt").await.expect("the first");
    assert!(
        hint.contains("`read`") && hint.contains("`text_search`"),
        "{hint}"
    );
    for later in ["cat a.txt", "ls", "grep -rn one .", "cd . && ls"] {
        assert_eq!(hint_of(&inner, &ctx, later).await, None, "{later}");
    }
    // The next turn is told again, once.
    ctx.run.id = Arc::from("turn-2");
    assert!(hint_of(&inner, &ctx, "cd . && ls").await.is_some());
    assert_eq!(hint_of(&inner, &ctx, "ls").await, None);
    // Another session is told too.
    let mut other = CapabilityContext::detached();
    other.run.id = Arc::from("turn-2");
    assert!(hint_of(&inner, &other, "ls").await.is_some());
}

/// A `find` or a `grep -r` over a folder that holds other checkouts of the
/// repository counts their copies, and the result says so each time it
/// does; a line that leaves them out, or does not search, gets no field.
#[tokio::test]
async fn a_search_through_other_checkouts_says_so_each_time() {
    use crate::tools::worktrees::tests::{checkout, THREE};

    let dir = tempfile::tempdir().expect("temp workspace");
    let root = checkout(dir.path(), &THREE);
    let inner = Arc::new(Inner::unsandboxed(vec![root.clone()]));
    let ctx = CapabilityContext::detached();
    let said = |command: &'static str| {
        let (inner, ctx) = (inner.clone(), ctx.clone());
        async move {
            let out = run_bash(
                &inner,
                &ctx,
                command.to_string(),
                BashCaller::Model { background: false },
            )
            .await;
            out.data
                .expect("a command that ran has data")
                .nested_worktrees
        }
    };
    for _ in 0..2 {
        let note = said("find . -name '*.rs' | wc -l").await.expect("a note");
        assert!(note.contains("`.` holds 3 other checkouts"), "{note}");
        assert!(note.contains(".claude/worktrees/a"), "{note}");
    }
    assert!(said("grep -rn fn .").await.is_some());
    // The shell's folder is where the line starts, not where it ended.
    assert_eq!(said("cd .claude/worktrees/a").await, None);
    assert_eq!(said("find . -name '*.rs'").await, None);
    assert!(said("cd ../../.. && find . -name '*.rs'").await.is_some());
    assert_eq!(
        said("find . -name '*.rs' -not -path './.claude/*'").await,
        None
    );
    assert_eq!(said("echo hi").await, None);
}

/// A `run_bash` of `command` in a fresh workspace, no sandbox.
async fn ran(command: &str) -> ToolResponse<BashData> {
    let dir = tempfile::tempdir().expect("temp workspace");
    let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
    let ctx = CapabilityContext::detached();
    run_bash(
        &inner,
        &ctx,
        command.to_string(),
        BashCaller::Model { background: false },
    )
    .await
}

#[tokio::test]
async fn the_command_runs_in_bash_not_the_login_shell() {
    // `BASH_VERSION` is set in bash and in nothing else; a model's
    // `${PIPESTATUS[0]}` is bash's, and zsh answered it with nothing.
    if !Path::new("/bin/bash").is_file() {
        return;
    }
    let out =
        ran("echo \"v=${BASH_VERSION:+bash}\"; false | true; echo \"p=${PIPESTATUS[0]}\"").await;
    let output = out.data.expect("ran").output;
    assert!(output.contains("v=bash"), "{output}");
    assert!(output.contains("p=1"), "{output}");
}

#[tokio::test]
async fn a_failing_stage_behind_a_passing_one_is_reported() {
    let out = ran("sh -c 'echo partial; exit 2' | tail -n 5").await;
    assert_eq!(out.code, ToolCode::Ok, "the exit is the last stage's");
    assert_eq!(out.summary, "exit=0 (pipe: stage 1 exited 2): partial");
    let data = out.data.expect("ran");
    assert_eq!(data.exit, Some(0));
    assert_eq!(data.pipe_status, [2, 0]);
    assert!(data.notes[0].contains("last stage's"), "{:?}", data.notes);
    // The printed output is the command's, with nothing of the bookkeeping.
    assert_eq!(data.output.trim(), "partial");
}

/// A command that sets `IFS` does not change what the trailer prints: a
/// newline would put the stage codes into the output, and an empty one
/// would run them together (`20` for stages 2 and 0).
#[tokio::test]
async fn a_command_that_sets_ifs_leaves_the_trailer_alone() {
    for setting in ["IFS=$'\\n'", "IFS=", "IFS=x"] {
        let out = ran(&format!(
            "{setting}\nsh -c 'echo partial; exit 2' | tail -n 5"
        ))
        .await;
        let data = out.data.expect("ran");
        assert_eq!(data.pipe_status, [2, 0], "{setting}: {data:?}");
        assert_eq!(data.output.trim(), "partial", "{setting}: {data:?}");
        assert_eq!(data.exit, Some(0), "{setting}");
    }
}

#[tokio::test]
async fn sigpipe_and_clean_pipelines_get_no_note() {
    // `yes | head` ends `yes` with SIGPIPE (141): that is how it works.
    let out = ran("yes | head -n 3").await;
    let data = out.data.expect("ran");
    assert_eq!(data.exit, Some(0));
    assert!(data.pipe_status.is_empty(), "{data:?}");
    assert!(
        !data.notes.iter().any(|n| n.contains("last stage")),
        "{data:?}"
    );
    assert_eq!(out.summary, "exit=0: y");
    let clean = ran("echo a | cat").await.data.expect("ran");
    assert!(clean.pipe_status.is_empty() && clean.notes.is_empty());
    let json = serde_json::to_value(ran("echo a").await).unwrap();
    assert!(json["data"].get("notes").is_none() && json["data"].get("pipe_status").is_none());
}

#[tokio::test]
async fn a_failure_in_stderr_under_exit_zero_is_noted() {
    let out = ran("nosuchprogram_xyz 2>&1 >/dev/null | cat >&2; true").await;
    let data = out.data.expect("ran");
    assert_eq!(data.exit, Some(0));
    assert!(
        data.notes.iter().any(|n| n.contains("command not found")),
        "{:?}",
        data.notes
    );
    let missing = ran("ls /no/such/folder_xyz; true").await.data.expect("ran");
    assert!(missing
        .notes
        .iter()
        .any(|n| n.contains("No such file or directory")));
    // A non-zero exit is already a failure: no second note.
    let failed = ran("ls /no/such/folder_xyz").await.data.expect("ran");
    assert!(failed.notes.is_empty(), "{:?}", failed.notes);
}

#[tokio::test]
async fn a_head_that_ended_the_output_is_said() {
    let out = ran("seq 1 100 | head -n 5").await;
    let data = out.data.expect("ran");
    assert!(
        data.notes
            .iter()
            .any(|n| n.contains("stopped at `head -5`") && n.contains("floors")),
        "{:?}",
        data.notes
    );
    let short = ran("seq 1 3 | head -n 5").await.data.expect("ran");
    assert!(short.notes.is_empty(), "{:?}", short.notes);
}

#[tokio::test]
async fn a_search_that_lists_the_ignored_target_folder_is_said() {
    let dir = tempfile::tempdir().expect("temp workspace");
    std::fs::create_dir_all(dir.path().join("target/debug")).unwrap();
    std::fs::write(dir.path().join("target/debug/a.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.path().join(".gitignore"), "/target\n").unwrap();
    let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
    let ctx = CapabilityContext::detached();
    let out = run_bash(
        &inner,
        &ctx,
        "find . -name '*.rs'".to_string(),
        BashCaller::Model { background: false },
    )
    .await;
    let data = out.data.expect("ran");
    assert!(
        data.notes
            .iter()
            .any(|n| n.contains("`target/`") && n.contains("`text_search` skips")),
        "{:?}",
        data.notes
    );
}

#[tokio::test]
async fn find_exec_cat_lists_the_paths_and_says_so() {
    let dir = tempfile::tempdir().expect("temp workspace");
    std::fs::write(dir.path().join("guard.rs"), "SECRET-BODY\n").unwrap();
    let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
    let ctx = CapabilityContext::detached();
    let out = run_bash(
        &inner,
        &ctx,
        r"find . -name 'guard.rs' -exec cat {} \;".to_string(),
        BashCaller::Model { background: false },
    )
    .await;
    let data = out.data.expect("ran");
    assert!(data.output.contains("guard.rs"), "{}", data.output);
    assert!(!data.output.contains("SECRET-BODY"), "{}", data.output);
    assert!(
        data.notes
            .iter()
            .any(|n| n.contains("`-exec cat` was not run") && n.contains("`read`")),
        "{:?}",
        data.notes
    );
}

/// The note travels with the cut call whatever the call came to: a listing
/// that outlived its budget (a job), or one killed at the limit.
#[test]
fn the_exec_cat_note_stays_on_a_cut_call_that_runs_on_or_is_killed() {
    let job = JobReport {
        id: 3,
        command: "find . -name 'a.rs'".to_string(),
        origin: JobOrigin::SoftLimit,
        elapsed: Duration::from_secs(61),
        waited: false,
        run_id: "run-1".to_string(),
        interested: Vec::new(),
    };
    let partial = Partial {
        stdout: String::new(),
        stderr: String::new(),
    };
    for (call, how) in [
        (running(&job, &partial, Duration::from_secs(60)), "a job"),
        (
            timed_out(
                "find . -name 'a.rs'",
                Duration::from_secs(300),
                &partial,
                None,
                false,
            ),
            "killed",
        ),
    ] {
        let said = cut_note(call, true).data.expect("data").notes;
        assert!(
            said.iter().any(|n| n.contains("`-exec cat` was not run")),
            "{how}: {said:?}"
        );
    }
    let plain = cut_note(running(&job, &partial, Duration::from_secs(60)), false);
    assert!(!plain
        .data
        .expect("data")
        .notes
        .iter()
        .any(|n| n.contains("-exec cat")));
}

#[tokio::test]
async fn the_users_shell_runs_find_exec_cat_as_written() {
    let dir = tempfile::tempdir().expect("temp workspace");
    std::fs::write(dir.path().join("guard.rs"), "SECRET-BODY\n").unwrap();
    let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
    let ctx = CapabilityContext::detached();
    let out = run_bash(
        &inner,
        &ctx,
        r"find . -name 'guard.rs' -exec cat {} \;".to_string(),
        BashCaller::Shell { timeout_secs: 30 },
    )
    .await;
    let data = out.data.expect("ran");
    assert!(data.output.contains("SECRET-BODY"), "{}", data.output);
    assert!(
        !data.notes.iter().any(|n| n.contains("-exec cat")),
        "{:?}",
        data.notes
    );
}

/// The refusal names the tools that still work and never a command the
/// model could type as a shell line, and the reason survives the
/// detail's trim.
#[test]
fn a_sandbox_refusal_names_what_still_works_and_no_command() {
    let reason = "Landlock not available. Requires Linux kernel 5.13+ with Landlock enabled.";
    let out = sandbox_unavailable(&Refusal::said(reason), false);
    assert_eq!(out.code, ToolCode::Error);
    let error = out.error.expect("a refusal is an error");
    assert!(error.contains(reason), "{error}");
    assert!(error.contains("Do not call `bash` again"), "{error}");
    assert!(
        error.contains("`read`, `text_search`, `edit` and `write`"),
        "{error}"
    );
    assert!(
        error.ends_with("say so in your answer."),
        "not trimmed: {error}"
    );
    for text in [&error, &out.summary] {
        assert!(!text.contains("/sandbox"), "{text}");
        assert!(!text.contains("retry"), "{text}");
    }
}

/// A launcher under a long path: the reason is fitted, so the closing
/// instructions are never the part the envelope cuts, the summary fits
/// what history keeps, and the person's fix reaches neither field.
#[test]
fn a_long_path_cuts_the_reason_and_never_the_instructions() {
    let path = format!("/work/{}/target/debug/lulu", "deep/".repeat(60));
    assert!(path.len() > 300);
    let refusal = Refusal {
        brief: "lulu runs from a folder its commands may write; the user must run an \
                    installed lulu"
            .to_string(),
        why: format!(
            "this program runs from {path}, which its commands may write, so a command \
                 could replace the program that sandboxes the next one"
        ),
        fix: Some(
            "Run an installed lulu (`cargo install --path clients/cli`), or one built \
                 outside the workspace."
                .to_string(),
        ),
    };
    let out = sandbox_unavailable(&refusal, false);
    let error = out.error.clone().expect("a refusal is an error");
    assert!(error.len() <= capabilities_core::MAX_ERROR_BYTES, "{error}");
    assert!(error.ends_with("say so in your answer."), "{error}");
    assert!(error.contains("Do not call `bash` again"), "{error}");
    assert!(out.summary.chars().count() <= 180, "{}", out.summary);
    assert!(
        out.summary.ends_with("so no command can run"),
        "{}",
        out.summary
    );
    assert!(
        out.data.is_none(),
        "data would keep the failure whole in history"
    );
    for text in [&error, &out.summary] {
        for never in ["/sandbox", "retry", "cargo install", "Run an installed"] {
            assert!(!text.contains(never), "{never} in {text}");
        }
    }
    // The user's own shell is read by a person: the fix is there.
    let own = sandbox_unavailable(&refusal, true);
    let own = own.error.expect("an error");
    assert!(own.len() <= capabilities_core::MAX_ERROR_BYTES, "{own}");
    assert!(own.ends_with("outside the workspace."), "{own}");
    assert!(!own.contains("Do not call `bash`"), "{own}");
}

/// The fields of every event logged while `f` runs, and what it returned.
fn logged<T>(body: impl FnOnce() -> T) -> (T, Vec<BTreeMap<String, String>>) {
    let captured = Captured::default();
    let out = tracing::subscriber::with_default(
        tracing_subscriber::registry().with(captured.clone()),
        body,
    );
    let events = captured.0.lock().recover_poisoned().clone();
    (out, events)
}

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<BTreeMap<String, String>>>>);

struct Collect<'a>(&'a mut BTreeMap<String, String>);

impl Visit for Collect<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
}

impl<S: tracing::Subscriber> Layer<S> for Captured {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let mut fields = BTreeMap::new();
        event.record(&mut Collect(&mut fields));
        self.0.lock().recover_poisoned().push(fields);
    }
}

#[test]
fn folding_passing_tests_is_logged_with_the_count() {
    let run = "\
running 3 tests
test a ... ok
test b ... FAILED
test c ... ok

test result: FAILED. 2 passed; 1 failed
";
    let (folded, events) = logged(|| fold_tests("cargo test", 101, run));
    assert!(folded.is_some());
    assert_eq!(events.len(), 1, "{events:?}");
    let event = &events[0];
    assert_eq!(event["message"], "folded passing tests in bash output");
    assert_eq!(event["passing_tests"], "2");
    assert_eq!(event["exit"], "101");

    // A command that runs no tests is left alone, and nothing is logged.
    let (folded, events) = logged(|| fold_tests("cat notes.txt", 0, run));
    assert!(folded.is_none());
    assert!(events.is_empty(), "{events:?}");
}

/// A sandboxed command that failed on a permission says what the sandbox
/// allows, in one field, the same each time; a success, another failure,
/// or a refusal outside the sandbox does not.
#[test]
fn a_sandbox_refusal_carries_what_the_sandbox_allows() {
    let words = "this command ran in the OS sandbox: …";
    let allowed = Allowed {
        words: words.to_string(),
        network: true,
    };
    let refused = "\n[stderr]\ntouch: /Users/me/x: Operation not permitted\n";
    let value = |out: &ToolResponse<BashData>| serde_json::to_value(out).unwrap();
    let out = shape_result("touch ~/x", 1, refused, Some(&allowed));
    assert_eq!(value(&out)["data"]["sandbox"], words);
    let again = shape_result("touch ~/x", 1, refused, Some(&allowed));
    assert_eq!(value(&again)["data"]["sandbox"], words, "the same words");
    let fine = shape_result("true", 0, "", Some(&allowed));
    assert!(value(&fine)["data"].get("sandbox").is_none());
    let other = shape_result("false", 1, "no such file\n", Some(&allowed));
    assert!(value(&other)["data"].get("sandbox").is_none());
    let outside = shape_result("touch /x", 1, refused, None);
    assert!(value(&outside)["data"].get("sandbox").is_none());
}

/// A name that does not resolve is the sandbox's when the note says the
/// network was off, and the command's own failure when it says it was on.
#[test]
fn an_unresolved_name_is_the_sandbox_only_with_the_network_off() {
    let offline = crate::sandbox::allowed(&crate::sandbox::Settings {
        network: false,
        ..crate::sandbox::Settings::default()
    });
    let online = crate::sandbox::allowed(&crate::sandbox::Settings {
        network: true,
        ..crate::sandbox::Settings::default()
    });
    let failed = "\n[stderr]\ncurl: (6) Could not resolve host: example.com\n";
    let value = |out: &ToolResponse<BashData>| serde_json::to_value(out).unwrap();
    let off = shape_result("curl example.com", 6, failed, Some(&offline));
    assert_eq!(value(&off)["data"]["sandbox"], offline.words.as_str());
    let on = shape_result("curl example.com", 6, failed, Some(&online));
    assert!(value(&on)["data"].get("sandbox").is_none());
}

/// The byte lengths `cut` leaves of `count` `a`s, a character and eight
/// `b`s, for a two-, a three- and a four-byte character and each `count`
/// from `from` to `to`: somewhere in the range the character goes across the
/// cut, and somewhere it ends at it.
fn kept(cut: impl Fn(&str) -> String, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let text = format!("{}{character}bbbbbbbb", "a".repeat(count));
                    cut(&text).len().to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `fitted` keeps whole characters and its `…` inside the limit.
#[test]
fn a_fitted_text_is_cut_before_a_character_across_the_cut() {
    assert_eq!(
        kept(|text| fitted(text, 8), 1, 5),
        "é 8 8 8 7 8, € 8 8 6 7 8, 😀 8 5 6 7 8"
    );
}
