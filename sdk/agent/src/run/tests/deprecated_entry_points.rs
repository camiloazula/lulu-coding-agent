//! The deprecated entry points of a run, each pinned until it is removed:
//! each still runs what the `RunRequest` that replaces it asks for.

use model::CallDecision;

use super::*;

/// A runner whose model gives `turns` in order.
fn runner(turns: Vec<Vec<StreamEvent>>) -> Arc<Runner<CapabilityContext, String>> {
    Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(turns)))
            .system_prompt("sys")
            .capabilities(Vec::new())
            .build()
            .expect("test agent has a model"),
    )
}

/// A conversation that ends on a call nothing answered, as a deferred run's
/// does, and the caller's approval of it.
fn deferred() -> (Vec<Message>, Vec<CallDecision>) {
    let history = vec![
        Message::user("look"),
        Message::new(
            Role::Assistant,
            vec![Part::ToolCall {
                id: "c1".into(),
                name: "look".into(),
                args: serde_json::json!({}),
            }],
        ),
    ];
    let decisions = vec![CallDecision {
        call_id: "c1".into(),
        decision: ResumeDecision::Approve,
    }];
    (history, decisions)
}

/// What the run sent to `events`: whether its `Done` arrived.
fn saw_done(events: &[RunEvent<String>]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, RunEvent::Done { .. }))
}

#[tokio::test]
#[expect(deprecated, reason = "pins the deprecated entry point")]
async fn run_answers_the_prompt_over_the_history() {
    let history = vec![Message::user("earlier"), Message::assistant_text("reply")];

    let result = runner(vec![text_turn("done")])
        .run(CapabilityContext::detached(), "go", &history)
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("done".into()));
    assert_eq!(result.messages.len(), history.len() + 2);
    assert_eq!(result.new_messages[0].text_content(), "go");
}

#[tokio::test]
#[expect(deprecated, reason = "pins the deprecated entry point")]
async fn run_with_events_forwards_the_events() {
    let (events_tx, mut rx) = mpsc::channel(64);

    let (result, events) = reading_events(
        runner(vec![text_turn("done")]).run_with_events(
            CapabilityContext::detached(),
            "go",
            &[],
            Some(events_tx),
        ),
        &mut rx,
    )
    .await;
    let result = result.expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("done".into()));
    assert!(saw_done(&events));
}

#[tokio::test]
#[expect(deprecated, reason = "pins the deprecated entry point")]
async fn run_with_events_images_sends_the_images_with_the_prompt() {
    let image = Part::Image {
        media_type: "image/png".into(),
        data: Arc::from("iVBORw0KGgo="),
    };
    let (events_tx, mut rx) = mpsc::channel(64);

    let (result, events) = reading_events(
        runner(vec![text_turn("done")]).run_with_events_images(
            CapabilityContext::detached(),
            "what is this?",
            vec![image],
            &[],
            Some(events_tx),
        ),
        &mut rx,
    )
    .await;
    let result = result.expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("done".into()));
    let sent = result.new_messages[0]
        .parts
        .iter()
        .any(|part| matches!(part, Part::Image { media_type, .. } if media_type == "image/png"));
    assert!(sent, "the prompt carries the image");
    assert!(saw_done(&events));
}

#[tokio::test]
#[expect(deprecated, reason = "pins the deprecated entry point")]
async fn resume_runs_the_deferred_call_and_goes_on() {
    let (history, decisions) = deferred();

    let result = runner(vec![text_turn("done")])
        .resume(CapabilityContext::detached(), decisions, &history)
        .await
        .expect("the resume ends");

    assert_eq!(result.end, RunEnd::Output("done".into()));
    assert_eq!(result.messages.len(), history.len() + 2);
}

#[tokio::test]
#[expect(deprecated, reason = "pins the deprecated entry point")]
async fn resume_with_events_forwards_the_events() {
    let (history, decisions) = deferred();
    let (events_tx, mut rx) = mpsc::channel(64);

    let (result, events) = reading_events(
        runner(vec![text_turn("done")]).resume_with_events(
            CapabilityContext::detached(),
            decisions,
            &history,
            Some(events_tx),
        ),
        &mut rx,
    )
    .await;
    let result = result.expect("the resume ends");

    assert_eq!(result.end, RunEnd::Output("done".into()));
    assert!(saw_done(&events));
}
