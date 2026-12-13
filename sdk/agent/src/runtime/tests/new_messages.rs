//! The run result's `new_messages`: exactly the tail the run appended, every
//! message stamped with the run and its conversation, the prefix untouched.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;

fn session_ctx(id: &str) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session_id = Arc::from(id);
    ctx
}

#[tokio::test]
async fn new_messages_are_the_stamped_tail_and_the_prefix_is_untouched() {
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen))
            .capabilities(Vec::new())
            .build()
            .expect("test agent has a model"),
    );
    let prefix = vec![Message::user("earlier"), Message::assistant_text("reply")];

    let result = agent
        .run_request(
            session_ctx("session-7"),
            RunRequest::prompt("go").history(&prefix),
        )
        .await
        .expect("run should succeed");

    // user message, assistant tool call, tool result, final answer
    let roles: Vec<Role> = result.new_messages.iter().map(|m| m.role.clone()).collect();
    assert_eq!(
        roles,
        [Role::User, Role::Assistant, Role::User, Role::Assistant]
    );
    assert_eq!(result.new_messages[0].text_content(), "go");
    assert_eq!(result.new_messages[3].text_content(), "done");
    assert_eq!(
        result.messages.len(),
        prefix.len() + result.new_messages.len()
    );

    let run_id = result.new_messages[0]
        .run_id
        .clone()
        .expect("the tail carries the run id");
    assert!(run_id.starts_with("run-"));
    for message in &result.new_messages {
        assert_eq!(message.run_id.as_deref(), Some(run_id.as_ref()));
        assert_eq!(message.conversation_id.as_deref(), Some("session-7"));
    }
    assert_messages_byte_identical(&result.messages[..prefix.len()], &prefix);
}

/// A caller that may cancel the run names it up front, so the record of a
/// cancelled turn carries the same id as everything the run appended.
#[tokio::test]
async fn a_run_id_set_on_the_context_names_the_run() {
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(vec![text_turn("done")])))
            .system_prompt("sys")
            .capabilities(Vec::new())
            .build()
            .expect("test agent has a model"),
    );
    let mut ctx = session_ctx("session-7");
    ctx.run.id = Arc::from("run-chosen");

    let result = agent
        .run_request(ctx, RunRequest::prompt("go"))
        .await
        .expect("run should succeed");

    assert_eq!(result.new_messages.len(), 2);
    for message in &result.new_messages {
        assert_eq!(message.run_id.as_deref(), Some("run-chosen"));
    }
}

#[tokio::test]
async fn each_run_gets_its_own_run_id() {
    let model = ScriptedModel::new(vec![text_turn("one"), text_turn("two")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(Vec::new())
            .build()
            .expect("test agent has a model"),
    );
    let first = agent
        .run_request(session_ctx("s"), RunRequest::prompt("a"))
        .await
        .unwrap();
    let second = agent
        .run_request(
            session_ctx("s"),
            RunRequest::prompt("b").history(&first.messages),
        )
        .await
        .unwrap();
    assert_ne!(first.new_messages[0].run_id, second.new_messages[0].run_id);
    // The earlier run's messages keep the id they were stamped with.
    assert_eq!(second.messages[0].run_id, first.new_messages[0].run_id);
}

#[tokio::test]
async fn a_run_outside_a_conversation_has_no_conversation_id() {
    let model = ScriptedModel::new(vec![text_turn("ok")]);
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request((), RunRequest::prompt("hi"))
        .await
        .unwrap();
    assert!(!result.new_messages.is_empty());
    for message in &result.new_messages {
        assert!(message.run_id.is_some());
        assert!(message.conversation_id.is_none());
    }
}
