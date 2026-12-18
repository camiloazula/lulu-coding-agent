//! What a run's errors say, word for word: the sentence a frontend shows
//! when a request does not fit, compared whole through a real run. The
//! refusals after an in-turn pass are compared whole beside the function
//! that writes them (`run/request/request_cycle.rs`), and the run that
//! defers its calls in `op_loop/tests/failed_replies.rs`.

use super::*;

/// The error a run over `carried` ends with, as its text.
async fn ended_with(model: ScriptedModel, system_prompt: &str, carried: Vec<Message>) -> String {
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt(system_prompt)
            .max_iterations(4)
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream((), "go", carried);
    while rx.recv().await.is_some() {}
    match handle.await.expect("the run ends") {
        Ok(_) => panic!("the run was refused"),
        Err(error) => error.to_string(),
    }
}

/// A request that leaves too little of the window for an answer, with no
/// pass run: the window's size and the two ways out.
#[tokio::test]
async fn a_request_too_large_for_the_window_says_so_whole() {
    let model = ScriptedModel::new(vec![text_turn("never read")]).with_context_window(4_096);
    let error = ended_with(model, &"lorem ipsum ".repeat(4_000), Vec::new()).await;
    assert_eq!(
        error,
        "context full: this request needs ~16009 tokens, which leaves too little of the \
         4096-token window for an answer. Run /compact, or raise context_window from \
         /model settings."
    );
}

/// A request over the limit learned when the server ran out of memory, with
/// no pass run: the learned limit, and that setting the window drops it.
#[tokio::test]
async fn a_request_over_the_learned_limit_says_so_whole() {
    let model = ScriptedModel::new(vec![text_turn("never read")]).with_context_window(32_768);
    model.memory_limit(Some(1_000));
    let carried = vec![
        Message::user("word ".repeat(2_000)),
        Message::assistant_text("read"),
    ];
    let error = ended_with(model, "sys", carried).await;
    assert_eq!(
        error,
        "context full: this request needs ~3370 tokens, over the ~1000 lulu keeps requests \
         under since the server ran out of memory. Run /compact, or set context_window from \
         /model settings, which drops that limit."
    );
}
