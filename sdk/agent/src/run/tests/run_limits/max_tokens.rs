//! Run-limit tests of the reply's `max_tokens` near the end of the window.

use super::*;

/// One request with a question of `bytes` bytes to a scripted model with a
/// 32k window: what it was sent, or `None` when the run refused it, and
/// whether the run ended "context full".
async fn ask_with_a_32k_window(bytes: usize) -> (Option<CompletionRequest>, bool) {
    let model = ScriptedModel::new(vec![]).with_context_window(32_768);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(4)
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream((), &"q".repeat(bytes), vec![]);
    let mut full = false;
    while let Some(event) = rx.recv().await {
        if let RunEvent::Error(error) = event {
            full |= error.to_string().contains("context full");
        }
    }
    let _ = handle.await;
    let first = requests.lock().unwrap().first().cloned();
    (first, full)
}

/// A request holds back room for the reply: the whole reply while the prompt
/// leaves room, what the window has left near its end, and no request at all
/// once even a minimal answer would not fit ("context full").
#[tokio::test]
async fn max_tokens_hold_the_reply_and_shrink_near_the_end_of_the_window() {
    let plan = capabilities_core::budget::WindowPlan::new(32_768);

    let (request, full) = ask_with_a_32k_window(30_000).await;
    let request = request.expect("a prompt that fits is sent");
    assert!(!full);
    assert_eq!(request.max_tokens, Some(8_192), "the whole reply");

    // About 28k tokens at 3 bytes a token: past the input budget, inside
    // the hard limit.
    let (request, full) = ask_with_a_32k_window(84_000).await;
    let request = request.expect("a prompt that leaves a minimal answer is sent");
    assert!(!full);
    let prompt = request::post_hook_request_tokens(&request.messages, &request.tools);
    assert!(
        prompt > plan.usable_input && prompt <= plan.hard_input,
        "{prompt}"
    );
    let max_tokens = request.max_tokens.expect("always named") as usize;
    assert_eq!(max_tokens, 32_768 - prompt, "what the window has left");
    assert!((1_024..8_192).contains(&max_tokens), "{max_tokens}");

    // About 32k tokens: no room for a minimal answer.
    let (request, full) = ask_with_a_32k_window(96_000).await;
    assert!(request.is_none(), "never sent");
    assert!(full, "the turn ends context full");
}

/// One request with a question sized `fill` times the 32k window's refusal
/// limit (`hard_input`), to a model that counts `factor` times lulu's
/// estimate: whether it was sent, whether the run ended "context full", and
/// how many counts were asked for.
async fn ask_near_the_limit(fill: f64, factor: f64) -> (bool, bool, u32) {
    let plan = capabilities_core::budget::WindowPlan::new(32_768);
    let model = ScriptedModel::new(vec![])
        .with_context_window(32_768)
        .counting(factor);
    let requests = model.requests.clone();
    let counts = model.counts.clone();
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(4)
            .build()
            .expect("test agent has a model"),
    );
    // About 3 bytes a token.
    let bytes = (plan.hard_input as f64 * fill * 3.0) as usize;
    let (mut rx, handle) = agent.run_stream((), &"q".repeat(bytes), vec![]);
    let mut full = false;
    while let Some(event) = rx.recv().await {
        if let RunEvent::Error(error) = event {
            full |= error.to_string().contains("context full");
        }
    }
    let _ = handle.await;
    let sent = !requests.lock().unwrap().is_empty();
    (sent, full, counts.load(std::sync::atomic::Ordering::SeqCst))
}

/// Near the refusal limit the engine's own count decides: a request the
/// estimate puts over it that the engine counts under it is sent, and the
/// reverse is refused. Far from any threshold, no count is asked for.
#[tokio::test]
async fn near_the_limit_the_exact_count_decides() {
    let (sent, full, counts) = ask_near_the_limit(1.04, 0.9).await;
    assert!(sent && !full, "over by the estimate, under by the count");
    // Before and after the capabilities' edits, then again for the nudge
    // that follows the scripted model's empty turn.
    assert!(counts >= 2, "{counts}");

    let (sent, full, counts) = ask_near_the_limit(0.96, 1.1).await;
    assert!(!sent && full, "under by the estimate, over by the count");
    assert_eq!(counts, 1);

    let (sent, full, counts) = ask_near_the_limit(0.1, 1.1).await;
    assert!(sent && !full);
    assert_eq!(counts, 0, "no count far from a threshold");
}
