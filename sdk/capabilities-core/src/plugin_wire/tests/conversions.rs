//! Conversions between the wire types and the in-tree ones.

use std::path::PathBuf;
use std::sync::Arc;

use model::{Message, Part, Role, ToolDef};
use serde_json::json;

use super::parse;
use crate::plugin_wire::*;
use crate::{CapabilityContext, OutputVerdict, RequestEdit, ToolGate};

/// The common fields of a turn hook's input come from the context: its
/// session, its first workspace folder, its model's name and its provider.
#[test]
fn turn_common_is_read_from_the_context() {
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from("s-9");
    ctx.session.workspace_dirs = Arc::from([PathBuf::from("/work/a"), PathBuf::from("/work/b")]);
    ctx.model.name = Arc::from("qwen:4");
    ctx.model.provider = Some("Groq".parse().unwrap());
    let common = TurnCommon::new("lint", "agents", &ctx);
    assert_eq!(
        common,
        TurnCommon {
            protocol: Protocol,
            plugin: "lint".into(),
            session_id: "s-9".into(),
            cwd: "/work/a".into(),
            profile: "agents".into(),
            model: "qwen:4".into(),
            provider: Some("Groq".into()),
        }
    );

    let detached = TurnCommon::new("lint", "agents", &CapabilityContext::detached());
    assert_eq!((detached.cwd.as_str(), detached.provider), ("", None));
}

#[test]
fn replies_convert_to_the_in_tree_verdicts() {
    let abort: BeforeTurnReply = parse(r#"{"protocol":1,"action":"abort","reason":"no"}"#).unwrap();
    assert_eq!(abort.abort_reason(), Some("no".to_owned()));
    let ok: BeforeTurnReply = parse(r#"{"protocol":1,"action":"ok"}"#).unwrap();
    assert_eq!(ok.abort_reason(), None);
    assert_eq!(
        BeforeTurnReply::from_abort_reason(Some("x".to_owned())).abort_reason(),
        Some("x".to_owned())
    );
    assert_eq!(
        BeforeTurnReply::from_abort_reason(None).abort_reason(),
        None
    );

    let retry: BeforeFinishReply =
        parse(r#"{"protocol":1,"action":"retry","feedback":"again"}"#).unwrap();
    assert!(
        matches!(retry.clone().into_verdict(), OutputVerdict::Retry(feedback) if feedback == "again")
    );
    assert_eq!(
        BeforeFinishReply::from(&OutputVerdict::Retry("again".into())),
        retry
    );
    assert!(matches!(
        BeforeFinishReply::from(&OutputVerdict::Accept).into_verdict(),
        OutputVerdict::Accept
    ));

    let mut result = "old".to_owned();
    AfterToolReply {
        protocol: Protocol,
        result: Some("new".into()),
    }
    .apply(&mut result);
    assert_eq!(result, "new");
    AfterToolReply::default().apply(&mut result);
    assert_eq!(result, "new");
    let mut answer = "old".to_owned();
    AfterFinishReply {
        protocol: Protocol,
        answer: Some("new".into()),
    }
    .apply(&mut answer);
    assert_eq!(answer, "new");
}

#[test]
fn in_tree_allow_and_defer_have_no_wire_form() {
    assert_eq!(
        ToolGateReply::try_from(&ToolGate::Allow),
        Err(Unrepresentable("allow"))
    );
    assert_eq!(
        ToolGateReply::try_from(&ToolGate::Defer(vec![])),
        Err(Unrepresentable("defer"))
    );
    assert_eq!(
        EgressGateReply::try_from(&ToolGate::Allow),
        Err(Unrepresentable("allow"))
    );
    assert!(matches!(
        ToolGateReply::try_from(&ToolGate::deny("no")),
        Ok(ToolGateReply::Deny { reason, .. }) if reason == "no"
    ));
    assert!(matches!(
        EgressGateReply::try_from(&ToolGate::Proceed),
        Ok(EgressGateReply::Proceed { .. })
    ));
    assert_eq!(
        Unrepresentable("allow").to_string(),
        "a plugin cannot answer allow"
    );
}

fn tool(name: &str) -> ToolDef {
    ToolDef::new(name, name, json!({ "type": "object" }))
}

#[test]
fn messages_round_trip_through_the_wire_form() {
    let messages = vec![
        Message::system("sys"),
        Message::user("hi"),
        Message::new(
            Role::Assistant,
            vec![
                Part::Thinking {
                    content: "hm".into(),
                    signature: "sig".into(),
                },
                Part::Thinking {
                    content: "unsigned".into(),
                    signature: String::new(),
                },
                Part::ToolCall {
                    id: "c1".into(),
                    name: "bash".into(),
                    args: json!({"command": "ls"}),
                },
            ],
        ),
        Message::new(
            Role::User,
            vec![
                Part::ToolResult {
                    call_id: "c1".into(),
                    content: "out".into(),
                },
                Part::Image {
                    media_type: "image/png".into(),
                    data: "AAAA".into(),
                },
            ],
        )
        .stamped(Some(&Arc::from("run")), Some(&Arc::from("conv"))),
    ];
    for message in &messages {
        let wire = WireMessage::from(message);
        // The wire form is the JSON the model layer saves.
        assert_eq!(
            serde_json::to_value(&wire).unwrap(),
            serde_json::to_value(message).unwrap()
        );
        let back = Message::from(wire);
        assert_eq!(
            serde_json::to_value(&back).unwrap(),
            serde_json::to_value(message).unwrap()
        );
    }
}

#[test]
fn before_request_input_reads_the_edit() {
    let mut messages = vec![Message::system("sys"), Message::user("hi")];
    let mut suffix = "ctx".to_owned();
    let mut tools = vec![tool("read"), tool("bash")];
    let edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tools,
    };
    let input = BeforeRequestIn::from_edit(TurnCommon::fixture(), true, &edit);
    assert!(input.dry_run);
    assert_eq!(input.system_context, "ctx");
    assert_eq!(input.tools, ["read", "bash"]);
    assert_eq!(input.messages.len(), 2);
}

#[test]
fn before_request_reply_edits_through_request_edit() {
    let reply: BeforeRequestReply = parse(
        r#"{"protocol":1,"append_system_context":"sys more","append_tail_context":"tail","drop_tools":["bash","nope"]}"#,
    )
    .unwrap();
    let mut messages = vec![Message::system("sys"), Message::user("hi")];
    let mut suffix = "ctx".to_owned();
    let mut tools = vec![tool("read"), tool("bash")];
    let mut taken_off = Vec::new();
    reply.apply(
        &mut RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut tools,
        },
        &mut taken_off,
    );
    assert_eq!(suffix, "ctx\n\nsys more");
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        ["read"]
    );
    assert_eq!(
        taken_off
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        ["bash"]
    );
    assert!(messages.last().unwrap().text_content().contains("tail"));
}

#[test]
fn add_tools_restores_only_what_an_earlier_plugin_dropped() {
    // An in-tree capability took `edit` off; an earlier plugin dropped `bash`.
    let mut messages = vec![Message::user("hi")];
    let mut suffix = String::new();
    let mut tools = vec![tool("read")];
    let mut taken_off = vec![tool("bash")];
    let reply = BeforeRequestReply {
        add_tools: vec!["bash".into(), "edit".into(), "invented".into()],
        ..BeforeRequestReply::default()
    };
    reply.apply(
        &mut RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut tools,
        },
        &mut taken_off,
    );
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        ["read", "bash"]
    );
    assert!(taken_off.is_empty());
    // A plugin cannot bring back its own drop from the same reply.
    let both = BeforeRequestReply {
        add_tools: vec!["read".into()],
        drop_tools: vec!["read".into()],
        ..BeforeRequestReply::default()
    };
    both.apply(
        &mut RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut tools,
        },
        &mut taken_off,
    );
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        ["bash"]
    );
}

#[test]
fn reply_messages_lose_the_stamps_a_plugin_sent() {
    let reply: BeforeRequestReply = parse(
        r#"{"protocol":1,"messages":[{"role":"user","parts":[{"type":"text","content":"x"}],"run_id":"forged","conversation_id":"other"}]}"#,
    )
    .unwrap();
    let mut messages =
        vec![Message::user("hi").stamped(Some(&Arc::from("run")), Some(&Arc::from("conv")))];
    reply.apply(
        &mut RequestEdit {
            messages: &mut messages,
            system_suffix: &mut String::new(),
            tool_defs: &mut Vec::new(),
        },
        &mut Vec::new(),
    );
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text_content(), "x");
    assert_eq!(messages[0].run_id, None);
    assert_eq!(messages[0].conversation_id, None);
}

#[test]
fn before_request_messages_replace_then_tail_context_joins_them() {
    let reply = BeforeRequestReply {
        messages: Some(vec![
            WireMessage::text(WireRole::System, "s"),
            WireMessage::text(WireRole::User, "redacted"),
        ]),
        append_tail_context: Some("tail".into()),
        ..BeforeRequestReply::default()
    };
    let mut messages = vec![
        Message::system("sys"),
        Message::user("secret"),
        Message::assistant_text("x"),
    ];
    let mut suffix = String::new();
    let mut tools = Vec::new();
    reply.apply(
        &mut RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut tools,
        },
        &mut Vec::new(),
    );
    assert_eq!(messages.len(), 2);
    assert!(messages[1].text_content().starts_with("redacted"));
    assert!(messages[1]
        .text_content()
        .contains(crate::TAIL_CONTEXT_OPEN));
    assert!(!messages
        .iter()
        .any(|message| message.text_content().contains("secret")));
}
