//! The input limit learned from a server out of memory (`ROADMAP.md`,
//! PR 3): a refused request leaves a limit a margin under its size, the next
//! requests are kept under it, and a larger request that succeeds forgets it.

use super::*;

/// The size above which the scripted server runs out of memory.
const MEMORY: usize = 15_000;

/// A conversation of `reads` file reads of `words` words each: the older
/// ones can be shed to fit a smaller limit.
fn conversation(reads: usize, words: usize) -> Vec<Message> {
    (0..reads)
        .flat_map(|read| {
            let call_id = format!("c-{read}");
            [
                Message::user(format!("read file {read}")),
                Message::new(
                    Role::Assistant,
                    vec![Part::ToolCall {
                        id: call_id.clone(),
                        name: "read".into(),
                        args: serde_json::json!({"path": format!("{read}.rs")}),
                    }],
                ),
                Message::new(
                    Role::User,
                    vec![Part::ToolResult {
                        call_id,
                        content: format!("contents: {}", "line ".repeat(words)).into(),
                    }],
                ),
                Message::assistant_text(format!("File {read} is long.")),
            ]
        })
        .collect()
}

/// A read-only tool whose result is 2,000 words long.
fn read_big() -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new(
            "read_big",
            "reads a large file",
            serde_json::json!({"type":"object","properties":{"path":{"type":"string"}}}),
        ),
        |_ctx: CapabilityContext, args: serde_json::Value| async move {
            let path = args["path"].as_str().unwrap_or_default().to_string();
            Ok::<String, String>(format!("{path}: {}", format!("{path} ").repeat(2_000)))
        },
    )
    .read_only()
}

fn runner(model: Arc<ScriptedModel>) -> Arc<Runner<CapabilityContext, String>> {
    Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(model)
            .system_prompt("sys")
            .capabilities(Vec::new())
            .tool(read_big())
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    )
}

/// One turn over `carried`: the error it ended with, if any.
async fn turn(
    agent: &Arc<Runner<CapabilityContext, String>>,
    ctx: CapabilityContext,
    carried: Vec<Message>,
) -> Option<String> {
    let (mut rx, handle) = agent.run_stream(ctx, "and now?", carried);
    let mut error = None;
    while let Some(event) = rx.recv().await {
        if let RunEvent::Error(failed) = event {
            error = Some(failed.to_string());
        }
    }
    if let Ok(Err(failed)) = handle.await {
        error = Some(failed.to_string());
    }
    error
}

fn sizes(requests: &Mutex<Vec<CompletionRequest>>) -> Vec<usize> {
    requests
        .lock()
        .unwrap()
        .iter()
        .map(|request| request::post_hook_request_tokens(&request.messages, &request.tools))
        .collect()
}

/// A turn reads one large file after another until the server refuses a
/// request over 15k for memory: the turn fails and a limit a margin under the
/// refused size is learned. The next turn reads on, and its old reads are
/// shed to keep every request under the limit, so it finishes.
#[tokio::test]
async fn a_refusal_for_memory_keeps_the_next_requests_under_a_learned_limit() {
    let mut script: Vec<Vec<StreamEvent>> = (0..12)
        .map(|call| {
            call_turn(
                &format!("c{call}"),
                "read_big",
                &format!(r#"{{"path":"{call}.rs"}}"#),
            )
        })
        .collect();
    script.push(text_turn("done"));
    let model = Arc::new(
        ScriptedModel::new(script)
            .with_context_window(32_768)
            .out_of_memory_above(MEMORY),
    );
    let (requests, learned) = (model.requests.clone(), model.memory_limit.clone());
    let agent = runner(model);

    let error = turn(&agent, CapabilityContext::detached(), Vec::new()).await;
    assert!(error.is_some_and(|error| error.contains("out of memory")));
    let first = sizes(&requests);
    let refused = *first.last().expect("a request was sent");
    assert!(refused > MEMORY, "the last request is refused: {refused}");
    let limit = learned.lock().unwrap().expect("a limit is learned");
    assert!(limit < refused, "a margin under the refused size");

    let error = turn(&agent, CapabilityContext::detached(), Vec::new()).await;
    assert_eq!(error, None, "the next turn goes on");
    let next = &sizes(&requests)[first.len()..];
    assert!(next.len() > first.len(), "it read on: {next:?}");
    assert!(
        next.iter().all(|sent| *sent <= limit),
        "every request under the learned {limit}: {next:?}"
    );
}

/// A request larger than the learned limit that succeeds (the server counts
/// more than lulu thought, and held it): the machine had room after all, so
/// the limit goes.
#[tokio::test]
async fn a_larger_request_that_succeeds_forgets_the_learned_limit() {
    let model = Arc::new(
        ScriptedModel::new(vec![text_turn("done")])
            .with_context_window(32_768)
            .reporting(&[(0, 3.0)]),
    );
    model.memory_limit(Some(4_000));
    let learned = model.memory_limit.clone();
    let agent = runner(model);

    let error = turn(
        &agent,
        CapabilityContext::detached(),
        conversation(1, 1_000),
    )
    .await;
    assert_eq!(error, None);
    assert_eq!(*learned.lock().unwrap(), None, "forgotten");
}

/// A second refusal under a learned limit lowers it.
#[tokio::test]
async fn a_second_refusal_lowers_the_limit() {
    let model = Arc::new(
        ScriptedModel::new(Vec::new())
            .with_context_window(32_768)
            .out_of_memory_above(1_000),
    );
    model.memory_limit(Some(2_000));
    let learned = model.memory_limit.clone();
    let agent = runner(model);

    let error = turn(
        &agent,
        CapabilityContext::detached(),
        conversation(1, 1_000),
    )
    .await;
    assert!(error.is_some_and(|error| error.contains("out of memory")));
    let limit = learned.lock().unwrap().expect("still learned");
    assert!(limit < 2_000, "lowered: {limit}");
}

/// A success that does not prove the machine had room keeps the limit: a
/// silent cut (the server read far less than was sent), and a size above
/// the limit but within its margin of the refused one.
#[tokio::test]
async fn a_cut_or_a_size_within_the_margin_keeps_the_learned_limit() {
    for (factor, why) in [(0.2, "a cut"), (2.3, "within the margin")] {
        let model = Arc::new(
            ScriptedModel::new(vec![text_turn("done")])
                .with_context_window(32_768)
                .reporting(&[(0, factor)]),
        );
        model.memory_limit(Some(4_000));
        let learned = model.memory_limit.clone();
        let requests = model.requests.clone();
        let agent = runner(model);

        let error = turn(
            &agent,
            CapabilityContext::detached(),
            conversation(1, 1_000),
        )
        .await;
        assert_eq!(error, None, "{why}");
        let sent = sizes(&requests)[0];
        let reported = (sent as f64 * factor).ceil() as usize;
        if why == "within the margin" {
            assert!(
                (4_001..=4_444).contains(&reported),
                "above the limit, within its margin: {reported}"
            );
        }
        assert!(sent < 2_000, "{why}: the request is small enough: {sent}");
        assert_eq!(*learned.lock().unwrap(), Some(4_000), "{why}: kept");
    }
}

/// A request the learned limit refuses says so, and how to drop the limit:
/// raising the window would not help.
#[tokio::test]
async fn context_full_names_the_learned_limit() {
    let model = Arc::new(ScriptedModel::new(vec![text_turn("done")]).with_context_window(32_768));
    model.memory_limit(Some(1_000));
    let agent = runner(model);

    let error = turn(
        &agent,
        CapabilityContext::detached(),
        conversation(1, 2_000),
    )
    .await
    .expect("refused");
    assert!(
        error.contains(
            "over the ~1000 lulu keeps requests under since the server ran out of memory"
        ),
        "{error}"
    );
    assert!(error.contains("which drops that limit"), "{error}");
}
