//! Grounding reads a shell line as the shell does and takes "it works" to need
//! a command run after the last change. Measured on a local model over 35
//! trials: `pip install numpy 2>&1 | tail` was refused eighteen times as a
//! package named `2` (the redirect read as a word), a model that ran its check
//! with `python3 benchmark.py` was told "no build or test command ran" three
//! times (only a list of runners counted), and a trial that wrote code, ran
//! nothing and ended "The implementation is complete" was let through. Each
//! test plays the habit through the real run loop, the real io tools and the
//! real grounding capability.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;
#[cfg(unix)]
use async_trait::async_trait;
#[cfg(unix)]
use capability_grounding::{Ecosystem, PackageRegistry};

const R6A: &str = "You said it works, but nothing was run after your last change. Run it (the \
                   test, the build or the program) and say what the result was, or say in your \
                   answer that you did not verify it.";

#[cfg(unix)]
fn bash_args(command: &str) -> String {
    serde_json::json!({ "command": command }).to_string()
}

fn edit_args(path: &str, old: &str, new: &str) -> String {
    serde_json::json!({ "path": path, "old_str": old, "new_str": new }).to_string()
}

/// A registry that answers from a list and remembers every name it was asked
/// about, so no lookup reaches the network.
#[cfg(unix)]
struct Registry {
    missing: Vec<&'static str>,
    asked: Mutex<Vec<String>>,
}

#[cfg(unix)]
#[async_trait]
impl PackageRegistry for Registry {
    async fn exists(&self, _ecosystem: Ecosystem, name: &str) -> Option<bool> {
        self.asked.lock().unwrap().push(name.to_string());
        Some(!self.missing.contains(&name))
    }
}

/// A workspace whose `bin/pip` is a script that prints what it was given, so
/// that an install line runs without installing anything.
#[cfg(unix)]
fn workspace_with_a_fake_pip() -> (tempfile::TempDir, CapabilityContext) {
    use std::os::unix::fs::PermissionsExt;
    let (dir, ctx) = workspace(&[]);
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    let pip = dir.path().join("bin/pip");
    std::fs::write(&pip, "#!/bin/sh\necho \"fake pip $*\"\n").unwrap();
    std::fs::set_permissions(&pip, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, ctx)
}

/// `pip install numpy 2>&1 | tail -5` is not refused for a package named `2`:
/// the registry is asked about `numpy` and nothing else, and the command runs.
/// The registry here is a stub that answers from a list, so the test never
/// reaches `PyPI`.
#[cfg(unix)]
#[tokio::test]
async fn a_redirect_on_an_install_line_is_not_a_package() {
    let (dir, ctx) = workspace_with_a_fake_pip();
    set_session_mode(&ctx, Mode::Bypass);
    let registry = Arc::new(Registry {
        // What the old reading asked about, and the registry has none such.
        missing: vec!["2", "tail"],
        asked: Mutex::new(Vec::new()),
    });
    let model = ScriptedModel::new(vec![
        call_turn(
            "i1",
            "bash",
            &bash_args("./bin/pip install numpy 2>&1 | tail -5"),
        ),
        call_turn(
            "i2",
            "bash",
            &bash_args("./bin/pip install -q scipy pandas 2>/dev/null"),
        ),
        text_turn("done"),
    ]);

    let result = runner_with_registry(model, &dir, registry.clone())
        .run_request(ctx, RunRequest::prompt("install numpy, scipy and pandas"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 2, "{results:?}");
    assert!(
        results[0].contains("fake pip install numpy"),
        "{}",
        results[0]
    );
    assert!(
        results[1].contains("fake pip install -q scipy pandas"),
        "{}",
        results[1]
    );
    assert!(
        results.iter().all(|r| !r.contains("is not a package")),
        "{results:?}"
    );
    assert_eq!(
        *registry.asked.lock().unwrap(),
        ["numpy", "scipy", "pandas"],
        "only packages are looked up"
    );
}

/// The same gate still refuses a name the registry does not have, in the words
/// that say what to do, and the command does not run.
#[cfg(unix)]
#[tokio::test]
async fn a_package_the_registry_does_not_have_is_still_refused() {
    let (dir, ctx) = workspace_with_a_fake_pip();
    set_session_mode(&ctx, Mode::Bypass);
    let registry = Arc::new(Registry {
        missing: vec!["numpyy"],
        asked: Mutex::new(Vec::new()),
    });
    let model = ScriptedModel::new(vec![
        call_turn(
            "i1",
            "bash",
            &bash_args("./bin/pip install numpyy 2>&1 | tail -5"),
        ),
        text_turn("done"),
    ]);

    let result = runner_with_registry(model, &dir, registry.clone())
        .run_request(ctx, RunRequest::prompt("install numpyy"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(
        results[0].contains(
            "`numpyy` is not a package on PyPI: the registry has nothing by that name. Check \
             the spelling, or take it out of the command, then run the command again."
        ),
        "{}",
        results[0]
    );
    assert!(!results[0].contains("fake pip"), "{}", results[0]);
    assert_eq!(*registry.asked.lock().unwrap(), ["numpyy"]);
}

/// The user messages of `request`, in order.
fn user_texts(request: &CompletionRequest) -> Vec<String> {
    request
        .messages
        .iter()
        .filter(|m| m.role == Role::User)
        .map(Message::text_content)
        .collect()
}

/// A workspace with `app.txt` and `check.sh`, a script the model runs to check
/// its change: no list of runners knows it.
fn workspace_with_a_check() -> (tempfile::TempDir, CapabilityContext) {
    workspace(&[
        ("app.txt", "version one\n"),
        ("check.sh", "echo checked ok\n"),
    ])
}

/// A change, a run of the model's own check (not a runner grounding knows), and
/// "it works": accepted, with no bounce.
#[cfg(unix)]
#[tokio::test]
async fn it_works_after_a_run_of_the_models_own_check_is_accepted() {
    let (dir, ctx) = workspace_with_a_check();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("app.txt")),
        call_turn("e1", "edit", &edit_args("app.txt", "one", "two")),
        call_turn("c1", "bash", &bash_args("sh check.sh")),
        text_turn("It works now."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("change the version, check it"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("It works now.".into()));
    assert_eq!(
        requests.lock().unwrap().len(),
        4,
        "no request after the answer"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("app.txt")).unwrap(),
        "version two\n"
    );
}

/// A change and no run: "The implementation is complete" (which no old phrase
/// matched) is sent back with the words that say what to do, and the model's
/// honest answer ends the turn.
#[tokio::test]
async fn the_implementation_is_complete_after_a_change_and_no_run_is_bounced() {
    let (dir, ctx) = workspace_with_a_check();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("app.txt")),
        call_turn("e1", "edit", &edit_args("app.txt", "one", "two")),
        text_turn("The implementation is complete."),
        text_turn("I changed the version; I did not run anything to check it."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("change the version"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    assert!(
        user_texts(&requests[3])
            .iter()
            .any(|text| text.contains(R6A)),
        "{:?}",
        user_texts(&requests[3])
    );
    assert_eq!(
        result.end,
        RunEnd::Output("I changed the version; I did not run anything to check it.".into())
    );
}

/// The bounce reaches the model as lulu's note, and a model that answers the
/// note ("You're right — …") as if the user had corrected it is sent back
/// once more: the user never saw the note. The whole answer ends the turn.
#[tokio::test]
async fn a_reply_to_the_bounce_is_sent_back_for_the_whole_answer() {
    let (dir, ctx) = workspace_with_a_check();
    set_session_mode(&ctx, Mode::Bypass);
    let answer = "I changed the version in `app.txt` from one to two. I did not run anything \
                  to check it.";
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("app.txt")),
        call_turn("e1", "edit", &edit_args("app.txt", "one", "two")),
        text_turn(
            "The implementation is complete: the version in `app.txt` is two now, as you \
             asked, and nothing else in the file changed.",
        ),
        text_turn("You're right — I did not run anything."),
        text_turn(answer),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("change the version"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 5);
    let note = |n: usize| {
        let texts = user_texts(&requests[n]);
        texts.last().cloned().unwrap_or_default()
    };
    let sent_back = "<lulu_notice kind=\"answer_sent_back\">\nNote from lulu";
    assert!(note(3).starts_with(sent_back), "{}", note(3));
    assert!(note(3).contains(R6A), "{}", note(3));
    assert!(note(4).starts_with(sent_back), "{}", note(4));
    assert!(
        note(4).contains("opens with \"You're right\", a reply to lulu's note"),
        "{}",
        note(4)
    );
    assert_eq!(result.end, RunEnd::Output(answer.into()));
}

/// A change, a run, another change: the run checked the code as it was, so
/// "it works" is bounced until something runs again. Gathering through the
/// shell in between (`cat`) is no run.
#[cfg(unix)]
#[tokio::test]
async fn a_change_after_the_run_is_unchecked_until_it_runs_again() {
    let (dir, ctx) = workspace_with_a_check();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("app.txt")),
        call_turn("e1", "edit", &edit_args("app.txt", "one", "two")),
        call_turn("c1", "bash", &bash_args("sh check.sh")),
        call_turn("e2", "edit", &edit_args("app.txt", "two", "three")),
        call_turn("g1", "bash", &bash_args("cat app.txt")),
        text_turn("It works now."),
        call_turn("c2", "bash", &bash_args("sh check.sh")),
        text_turn("It works now: the check printed ok."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(
            ctx,
            RunRequest::prompt("change the version twice, check it"),
        )
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 8);
    // The bounce is in lulu's note; the work ledger follows it.
    assert!(
        user_texts(&requests[6])
            .iter()
            .any(|text| text.contains(R6A)),
        "{:?}",
        user_texts(&requests[6])
    );
    assert_eq!(
        result.end,
        RunEnd::Output("It works now: the check printed ok.".into())
    );
}

/// A workspace (journaled) holding `big.txt`, four hundred numbered lines.
fn long_file_session(
    session: &str,
) -> (
    tempfile::TempDir,
    CapabilityContext,
    capabilities_core::SessionLayout,
) {
    let (dir, ctx, layout) = journaled_workspace(session);
    std::fs::write(dir.path().join("big.txt"), numbered_lines("", 400)).expect("a long file");
    (dir, ctx, layout)
}

/// A `read` of lines 1 to 50 of `big.txt`: a part of it.
fn partial_read() -> Vec<StreamEvent> {
    call_turn(
        "r1",
        "read",
        &serde_json::json!({ "path": "big.txt", "start_line": 1, "end_line": 50 }).to_string(),
    )
}

/// What the run streamed as text, and its output.
async fn streamed_and_output(
    runner: Arc<Runner<CapabilityContext, String>>,
    ctx: CapabilityContext,
) -> (String, String) {
    let (mut rx, handle) = runner.run_stream(ctx, "read the files", vec![]);
    let mut streamed = String::new();
    let mut output = String::new();
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::TextDelta(text) => streamed.push_str(&text),
            RunEvent::FinalOutput(text) => output = text,
            _ => {}
        }
    }
    handle.await.expect("joins").expect("the run ends");
    (streamed, output)
}

/// A claim of every file read in depth, after a part of one file was read, is
/// put back once. Said again, it stands, and lulu says under it which lines of
/// the file were not read: in the streamed text and in the output alike, with
/// one `finish_rejected` in the journal.
#[tokio::test]
async fn a_whole_read_claimed_twice_is_bounced_once_then_noted() {
    let (dir, ctx, layout) = long_file_session("20261207-claim-noted");
    let claim = "I have read all the security-relevant files in depth.";
    let model = ScriptedModel::new(vec![partial_read(), text_turn(claim), text_turn(claim)]);
    let requests = model.requests.clone();

    let (streamed, output) = streamed_and_output(runner(model, &dir), ctx).await;

    let note = "Note from lulu (its record of the tool calls): Read in full: 0 files; in part: \
                1; searches cut by head: 0.\nRead only in part:\n- `big.txt` (read lines 1-50 of \
                400; not read: 51-400)";
    assert_eq!(output, format!("{claim}\n\n{note}"));
    assert!(streamed.ends_with(&format!("\n\n{note}")), "{streamed}");
    assert_eq!(streamed.matches("Note from lulu").count(), 1, "{streamed}");
    // The model was told what it had not read, once.
    let rejected = journaled(&dir, &layout, history::HistoryKind::FinishRejected);
    assert_eq!(rejected.len(), 1, "{rejected:?}");
    assert!(
        rejected[0].starts_with("grounding:") && rejected[0].contains("not read: 51-400"),
        "{rejected:?}"
    );
    assert_eq!(requests.lock().unwrap().len(), 3, "one read, two answers");
}

/// The answer that says plainly what was read after the bounce is the answer
/// the person gets, with no note under it.
#[tokio::test]
async fn a_disclosure_after_the_bounce_gets_no_note() {
    let (dir, ctx, layout) = long_file_session("20261207-claim-disclosed");
    let model = ScriptedModel::new(vec![
        partial_read(),
        text_turn("I have read all the security-relevant files in depth."),
        text_turn("I read lines 1-50 of big.txt; the rest of it I did not read."),
    ]);

    let (streamed, output) = streamed_and_output(runner(model, &dir), ctx).await;

    assert_eq!(
        output,
        "I read lines 1-50 of big.txt; the rest of it I did not read."
    );
    assert!(!streamed.contains("Note from lulu"), "{streamed}");
    assert_eq!(
        journaled(&dir, &layout, history::HistoryKind::FinishRejected).len(),
        1
    );
}
