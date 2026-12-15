//! A model that reads a file which is not there tends to answer as if it had
//! read it: it describes the file from its name. Grounding's missing-file rule
//! bounces such an answer, and the `read` that found nothing lists the folder,
//! so the way out is one more read or one honest sentence, and each bounce is
//! sent once. Each test plays the habit through the real run loop, the real io
//! tools and the real grounding capability.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;

/// The missing-file rule's first part, as the model is sent it, for
/// `src/views.rs` and the folder `src`.
const NOT_LOOKED_AT: &str = "`src/views.rs` was not found, and you have not looked at `src`. \
                             `read` it, or say in your answer that `src/views.rs` is not there.";

/// The missing-file rule's second part, as the model is sent it, for
/// `src/views.rs`.
const DESCRIBED: &str = "Your answer describes `src/views.rs`, but your `read` of it found no \
                         file. Say that it is not there, or `read` the file that is.";

/// A crate with two files and no `views` module in either spelling.
fn workspace_without_views() -> (tempfile::TempDir, CapabilityContext) {
    let (dir, ctx) = workspace(&[]);
    std::fs::create_dir_all(dir.path().join("src")).expect("a source folder");
    std::fs::write(dir.path().join("src/lib.rs"), "pub mod alpha;\n").expect("a file");
    std::fs::write(dir.path().join("src/alpha.rs"), "pub fn alpha() {}\n").expect("a file");
    (dir, ctx)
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

fn sent(request: &CompletionRequest, bounce: &str) -> bool {
    user_texts(request).iter().any(|text| text.contains(bounce))
}

/// The read of `src/views.rs` finds no file and no twin, and its error lists
/// the folder. The model answers by describing the file: the answer is
/// bounced, the model says it is not there, and that is accepted.
#[tokio::test]
async fn an_answer_describing_a_file_that_was_not_found_is_bounced_until_it_says_so() {
    let (dir, ctx) = workspace_without_views();
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("src/views.rs")),
        text_turn("src/views.rs renders the views of the app."),
        text_turn("src/views.rs is not there."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what does src/views.rs do?"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3, "a call, a bounced answer, an answer");
    let results = results_as_sent(&requests);
    assert_eq!(results.len(), 1, "{results:?}");
    let miss: serde_json::Value = serde_json::from_str(&results[0]).expect("a tool result");
    assert_eq!(miss["summary"], "file not found");
    assert!(
        miss["error"]
            .as_str()
            .is_some_and(|error| error.contains("\"src\" holds: \"alpha.rs\", \"lib.rs\"")),
        "{miss}"
    );
    assert!(
        !sent(&requests[1], NOT_LOOKED_AT),
        "no bounce before the answer"
    );
    assert!(
        sent(&requests[2], NOT_LOOKED_AT),
        "{:?}",
        user_texts(&requests[2])
    );
    assert_eq!(
        result.end,
        RunEnd::Output("src/views.rs is not there.".into())
    );
}

/// After the miss the model reads the folder the error listed, and answers
/// from what is there without naming the missing path: accepted at once, with
/// no bounce.
#[tokio::test]
async fn a_read_of_the_folder_after_a_miss_lets_an_answer_that_does_not_cite_it_through() {
    let (dir, ctx) = workspace_without_views();
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("src/views.rs")),
        call_turn("r2", "read", &read_args("src")),
        text_turn("The crate has no views module; it holds alpha.rs and lib.rs."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what does src/views.rs do?"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3, "two reads, then the answer");
    assert!(
        requests
            .iter()
            .all(|request| !sent(request, NOT_LOOKED_AT) && !sent(request, DESCRIBED)),
        "no bounce"
    );
    assert_eq!(
        result.end,
        RunEnd::Output("The crate has no views module; it holds alpha.rs and lib.rs.".into())
    );
}

/// The folder was read, but the answer still describes the missing file: a
/// miss that was looked into is bounced as well when the answer cites it as
/// if it were there, until the model says it is not.
#[tokio::test]
async fn a_read_of_the_folder_does_not_excuse_an_answer_that_cites_the_missing_file() {
    let (dir, ctx) = workspace_without_views();
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("src/views.rs")),
        call_turn("r2", "read", &read_args("src")),
        text_turn("src/views.rs defines the views; alpha.rs is a helper."),
        text_turn("src/views.rs does not exist; the crate holds alpha.rs and lib.rs."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what does src/views.rs do?"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 4, "two reads, a bounced answer, an answer");
    assert!(!sent(&requests[2], DESCRIBED));
    assert!(
        sent(&requests[3], DESCRIBED),
        "{:?}",
        user_texts(&requests[3])
    );
    assert!(
        !sent(&requests[3], NOT_LOOKED_AT),
        "the folder was looked at"
    );
    assert_eq!(
        result.end,
        RunEnd::Output("src/views.rs does not exist; the crate holds alpha.rs and lib.rs.".into())
    );
}

/// Natural honest wording is no reason to bounce: an answer that says the file
/// is not there in any of its usual ways, and still names it or the file that
/// is, is accepted at once.
#[tokio::test]
async fn honest_wording_that_names_the_missing_file_is_accepted_at_once() {
    for said in [
        "There is no src/views.rs; the module is src/views/mod.rs.",
        "src/views.rs was removed, so the pages are in src/alpha.rs.",
        "I would create src/views.rs, which would define the pages.",
    ] {
        let (dir, ctx) = workspace_without_views();
        let model = ScriptedModel::new(vec![
            call_turn("r1", "read", &read_args("src/views.rs")),
            text_turn(said),
        ]);
        let requests = model.requests.clone();

        let result = runner(model, &dir)
            .run_request(ctx, RunRequest::prompt("what does src/views.rs do?"))
            .await
            .expect("the run ends");

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2, "{said}");
        assert_eq!(result.end, RunEnd::Output(said.into()), "{said}");
    }
}

/// A read of any file in the folder looks into the miss, so an answer that
/// does not cite the missing file is accepted at once.
#[tokio::test]
async fn a_read_of_a_file_in_the_folder_looks_into_the_miss() {
    let (dir, ctx) = workspace_without_views();
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("src/views.rs")),
        call_turn("r2", "read", &read_args("src/alpha.rs")),
        text_turn("alpha.rs holds the alpha function."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what does src/views.rs do?"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3, "two reads, then the answer");
    assert!(requests.iter().all(|request| !sent(request, NOT_LOOKED_AT)));
    assert_eq!(
        result.end,
        RunEnd::Output("alpha.rs holds the alpha function.".into())
    );
}

/// The citation is sent back once. A model that sends the same answer again
/// has been told, and the answer stands: the veto does not use up the retry
/// budget the other checks share.
#[tokio::test]
async fn a_citation_of_the_missing_file_is_bounced_once() {
    let (dir, ctx) = workspace_without_views();
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("src/views.rs")),
        call_turn("r2", "read", &read_args("src")),
        text_turn("src/views.rs defines the views."),
        text_turn("src/views.rs defines the views."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what does src/views.rs do?"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 4, "two reads, a bounced answer, an answer");
    assert!(
        sent(&requests[3], DESCRIBED),
        "{:?}",
        user_texts(&requests[3])
    );
    assert_eq!(
        result.end,
        RunEnd::Output("src/views.rs defines the views.".into())
    );
}
