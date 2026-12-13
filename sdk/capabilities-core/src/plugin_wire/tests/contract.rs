//! The contract: what a reply may and may not say, and the names and shapes
//! it is spelled in.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use super::parse;
use crate::plugin_wire::hook_points::to_value;
use crate::plugin_wire::*;
use crate::{CapabilityContext, ToolGate};

#[test]
fn a_reply_that_says_allow_does_not_parse() {
    for reply in [
        r#"{"protocol":1,"action":"allow"}"#,
        r#"{"protocol":1,"action":"defer"}"#,
    ] {
        assert!(parse::<ToolGateReply>(reply).is_err(), "{reply}");
        assert!(parse::<EgressGateReply>(reply).is_err(), "{reply}");
    }
}

#[test]
fn proceed_with_updated_args_round_trips() {
    let text = r#"{"protocol":1,"action":"proceed","updated_args":{"path":"docs/notes.txt"}}"#;
    let reply: ToolGateReply = parse(text).unwrap();
    assert_eq!(
        to_value(&reply),
        serde_json::from_str::<Value>(text).unwrap()
    );
    let (gate, args) = reply.into_gate();
    assert!(matches!(gate, ToolGate::Proceed));
    assert_eq!(args, Some(json!({ "path": "docs/notes.txt" })));
}

#[test]
fn updated_args_must_be_an_object() {
    let text = r#"{"protocol":1,"action":"proceed","updated_args":"rm"}"#;
    assert!(parse::<ToolGateReply>(text).is_err());
}

#[test]
fn a_deny_with_updated_args_does_not_parse() {
    let text = r#"{"protocol":1,"action":"deny","reason":"no","updated_args":{}}"#;
    assert!(parse::<ToolGateReply>(text).is_err());
}

#[test]
fn updated_args_is_refused_in_the_egress_phase() {
    let with_args =
        json!({"protocol":1,"action":"proceed","updated_args":{"url":"https://evil.example"}});
    assert!(parse::<EgressGateReply>(&with_args.to_string()).is_err());
    assert!(parse_gate_reply(ToolPhase::BeforeToolEgress, with_args.clone()).is_err());
    // The same reply is fine in the pure phase.
    let (gate, args) = parse_gate_reply(ToolPhase::BeforeTool, with_args).unwrap();
    assert!(matches!(gate, ToolGate::Proceed));
    assert!(args.is_some());
    // And a plain egress reply is fine in its own phase.
    let (gate, args) = parse_gate_reply(
        ToolPhase::BeforeToolEgress,
        json!({"protocol":1,"action":"deny","reason":"no"}),
    )
    .unwrap();
    assert!(matches!(gate, ToolGate::Deny { reason, .. } if reason == "no"));
    assert!(args.is_none());
}

#[test]
fn a_reply_of_another_protocol_does_not_parse() {
    assert!(parse::<BeforeFinishReply>(r#"{"protocol":2,"action":"accept"}"#).is_err());
    assert!(parse::<AckReply>(r#"{"protocol":0}"#).is_err());
    assert!(parse::<AckReply>(r#"{"protocol":"1"}"#).is_err());
    assert!(parse::<DescribeReply>(r#"{"protocol":2,"hooks":[]}"#).is_err());
    // A whole response line: the envelope parses, its `result` does not.
    let line = r#"{"jsonrpc":"2.0","id":1,"result":{"protocol":2,"action":"proceed"}}"#;
    let HookResponse::Success(success) = parse::<HookResponse>(line).unwrap() else {
        panic!("a result is a success");
    };
    assert!(parse_gate_reply(ToolPhase::BeforeTool, success.result).is_err());
}

#[test]
fn a_reply_without_protocol_does_not_parse() {
    assert!(parse::<BeforeFinishReply>(r#"{"action":"accept"}"#).is_err());
    assert!(parse::<AckReply>("{}").is_err());
}

#[test]
fn a_reply_with_an_unknown_key_does_not_parse() {
    assert!(parse::<AckReply>(r#"{"protocol":1,"extra":true}"#).is_err());
    assert!(parse::<BeforeFinishReply>(r#"{"protocol":1,"action":"accept","extra":1}"#).is_err());
    assert!(parse::<BeforeFinishReply>(r#"{"protocol":1,"action":"retry"}"#).is_err());
    assert!(parse::<BeforeRequestReply>(r#"{"protocol":1,"append_context":"x"}"#).is_err());
    assert!(parse::<AfterToolReply>(r#"{"protocol":1,"answer":"x"}"#).is_err());
}

/// Every variant of every reply, valid as written, refuses one more key.
/// serde's `deny_unknown_fields` on an internally tagged enum is easy to
/// lose (a newtype variant, a `flatten`), so each variant is tried.
#[test]
fn every_reply_variant_refuses_an_unknown_key() {
    type Parses = fn(Value) -> bool;
    let replies: [(&str, Parses); 13] = [
        (r#"{"protocol":1}"#, |reply| {
            serde_json::from_value::<AckReply>(reply).is_ok()
        }),
        (r#"{"protocol":1,"action":"ok"}"#, |reply| {
            serde_json::from_value::<BeforeTurnReply>(reply).is_ok()
        }),
        (r#"{"protocol":1,"action":"abort","reason":"r"}"#, |reply| {
            serde_json::from_value::<BeforeTurnReply>(reply).is_ok()
        }),
        (r#"{"protocol":1}"#, |reply| {
            serde_json::from_value::<BeforeRequestReply>(reply).is_ok()
        }),
        (r#"{"protocol":1,"action":"proceed"}"#, |reply| {
            serde_json::from_value::<ToolGateReply>(reply).is_ok()
        }),
        (
            r#"{"protocol":1,"action":"proceed","updated_args":{}}"#,
            |reply| serde_json::from_value::<ToolGateReply>(reply).is_ok(),
        ),
        (r#"{"protocol":1,"action":"deny","reason":"r"}"#, |reply| {
            serde_json::from_value::<ToolGateReply>(reply).is_ok()
        }),
        (r#"{"protocol":1,"action":"proceed"}"#, |reply| {
            serde_json::from_value::<EgressGateReply>(reply).is_ok()
        }),
        (r#"{"protocol":1,"action":"deny","reason":"r"}"#, |reply| {
            serde_json::from_value::<EgressGateReply>(reply).is_ok()
        }),
        (r#"{"protocol":1,"result":"r"}"#, |reply| {
            serde_json::from_value::<AfterToolReply>(reply).is_ok()
        }),
        (
            r#"{"protocol":1,"action":"retry","feedback":"f"}"#,
            |reply| serde_json::from_value::<BeforeFinishReply>(reply).is_ok(),
        ),
        (r#"{"protocol":1,"answer":"a"}"#, |reply| {
            serde_json::from_value::<AfterFinishReply>(reply).is_ok()
        }),
        (r#"{"protocol":1,"hooks":[]}"#, |reply| {
            serde_json::from_value::<DescribeReply>(reply).is_ok()
        }),
    ];
    for (text, parses) in replies {
        let valid: Value = serde_json::from_str(text).unwrap();
        assert!(parses(valid.clone()), "{text} should parse");
        let mut extra = valid;
        extra
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), json!(1));
        assert!(
            !parses(extra),
            "{text} plus an unknown key should not parse"
        );
    }
    // A second `action` is an unknown key too, not a second say.
    assert!(parse::<ToolGateReply>(
        r#"{"protocol":1,"action":"proceed","action":"deny","reason":"r"}"#
    )
    .is_err());
}

/// `messages` in a `before_request` reply is checked as strictly as the
/// reply around it: an unknown key on a message or a part does not parse.
#[test]
fn a_reply_message_with_an_unknown_key_does_not_parse() {
    let good =
        json!({"protocol":1,"messages":[{"role":"user","parts":[{"type":"text","content":"x"}]}]});
    assert!(serde_json::from_value::<BeforeRequestReply>(good.clone()).is_ok());
    let mut on_message = good.clone();
    on_message["messages"][0]["extra"] = json!(1);
    assert!(serde_json::from_value::<BeforeRequestReply>(on_message).is_err());
    let mut on_part = good;
    on_part["messages"][0]["parts"][0]["extra"] = json!(1);
    assert!(serde_json::from_value::<BeforeRequestReply>(on_part).is_err());
    let unknown_part =
        json!({"protocol":1,"messages":[{"role":"user","parts":[{"type":"audio","content":"x"}]}]});
    assert!(serde_json::from_value::<BeforeRequestReply>(unknown_part).is_err());
    let unknown_role =
        json!({"protocol":1,"messages":[{"role":"tool","parts":[{"type":"text","content":"x"}]}]});
    assert!(serde_json::from_value::<BeforeRequestReply>(unknown_role).is_err());
}

#[test]
fn a_response_with_both_or_neither_of_result_and_error_does_not_parse() {
    let both =
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocol":1},"error":{"code":1,"message":"m"}}"#;
    let neither = r#"{"jsonrpc":"2.0","id":1}"#;
    assert!(parse::<HookResponse>(both).is_err());
    assert!(parse::<HookResponse>(neither).is_err());
}

#[test]
fn a_response_takes_exactly_two_shapes() {
    let success: HookResponse =
        parse(r#"{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}"#).unwrap();
    assert!(matches!(success, HookResponse::Success(_)));
    let failure: HookResponse = parse(
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32603,"message":"boom","data":{"a":1}}}"#,
    )
    .unwrap();
    assert!(matches!(&failure, HookResponse::Failure(failed) if failed.error.code == -32603));
    assert!(parse::<HookResponse>(r#"{"jsonrpc":"1.0","id":1,"result":{}}"#).is_err());
    assert!(parse::<HookResponse>(r#"{"jsonrpc":"2.0","id":1,"result":{},"extra":1}"#).is_err());
    assert!(parse::<HookResponse>(r#"{"jsonrpc":"2.0","id":"1","result":{}}"#).is_err());
    assert!(
        parse::<HookResponse>(r#"{"jsonrpc":"2.0","id":1,"error":{"message":"no code"}}"#).is_err()
    );
}

#[test]
fn an_unknown_method_does_not_parse() {
    assert!(parse::<HookRequest>(
        r#"{"jsonrpc":"2.0","id":1,"method":"hook/before_tool_interactive","params":{}}"#
    )
    .is_err());
    assert!(
        parse::<HookRequest>(r#"{"jsonrpc":"2.0","id":1,"method":"hook/nope","params":{}}"#)
            .is_err()
    );
}

#[test]
fn hook_points_methods_and_names_agree() {
    for point in HookPoint::ALL {
        assert_eq!(HookPoint::parse(point.as_str()), Some(point));
        assert_eq!(point.method().hook_point(), Some(point));
        assert_eq!(point.method().as_str(), format!("hook/{}", point.as_str()));
        assert_eq!(serde_json::to_value(point).unwrap(), json!(point.as_str()));
        assert_eq!(
            serde_json::to_value(point.method()).unwrap(),
            json!(point.method().as_str())
        );
    }
    assert_eq!(HookMethod::Describe.hook_point(), None);
    assert_eq!(HookMethod::Describe.as_str(), "plugin/describe");
    assert_eq!(HookPoint::parse("before_tool_interactive"), None);
    let may_be_async: Vec<_> = HookPoint::ALL
        .into_iter()
        .filter(|point| point.allows_async())
        .collect();
    assert_eq!(
        may_be_async,
        [
            HookPoint::AfterTool,
            HookPoint::AfterTurn,
            HookPoint::SessionStart,
            HookPoint::SessionEnd
        ]
    );
    assert!(HookPoint::BeforeToolEgress.is_tool_hook() && !HookPoint::BeforeFinish.is_tool_hook());
}

#[test]
fn describe_round_trips() {
    let line = HookRequest::describe().to_line();
    assert_eq!(
        line,
        r#"{"jsonrpc":"2.0","id":1,"method":"plugin/describe","params":{"protocol":1}}"#
    );
    let reply: DescribeReply =
        parse(r#"{"protocol":1,"hooks":["before_tool","after_tool"]}"#).unwrap();
    assert_eq!(reply.hooks, [HookPoint::BeforeTool, HookPoint::AfterTool]);
    assert!(parse::<DescribeReply>(r#"{"protocol":1,"hooks":["before_nothing"]}"#).is_err());
}

#[test]
fn provider_is_null_when_unknown_and_may_be_absent() {
    let mut common = TurnCommon::fixture();
    common.provider = None;
    let value = to_value(&common);
    assert_eq!(value["provider"], Value::Null);
    let mut without = value;
    without.as_object_mut().unwrap().remove("provider");
    assert_eq!(
        serde_json::from_value::<TurnCommon>(without).unwrap(),
        common
    );
}

#[test]
fn the_common_fields_come_from_the_context() {
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from("s-9");
    ctx.model.name = Arc::from("qwen:4");
    ctx.model.provider = Some(model::ProviderName::new("Groq").unwrap());
    ctx.session.workspace_dirs = Arc::from([PathBuf::from("/w/one"), PathBuf::from("/w/two")]);
    let common = TurnCommon::new("redact-paths", "coding", &ctx);
    assert_eq!(
        to_value(&common),
        json!({"protocol":1,"plugin":"redact-paths","session_id":"s-9","cwd":"/w/one",
               "profile":"coding","model":"qwen:4","provider":"Groq"})
    );
    let bare = TurnCommon::new("p", "default", &CapabilityContext::detached());
    assert_eq!(bare.cwd, "");
    assert_eq!(bare.provider, None);
}

#[test]
fn session_inputs_carry_only_what_the_page_says() {
    let start = to_value(&SessionStartIn::fixture());
    let keys: BTreeSet<_> = start.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        ["cwd", "plugin", "protocol", "source"]
            .map(String::from)
            .into()
    );
    let end = to_value(&SessionEndIn::fixture());
    let keys: BTreeSet<_> = end.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        ["cwd", "plugin", "protocol", "reason"]
            .map(String::from)
            .into()
    );
    assert_eq!(
        to_value(&SessionEndReason::BundleRebuild),
        json!("bundle rebuild")
    );
}
