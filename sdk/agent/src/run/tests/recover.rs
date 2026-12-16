use super::*;
use std::collections::HashSet;

fn valid() -> HashSet<String> {
    ["read", "write", "bash"]
        .into_iter()
        .map(String::from)
        .collect()
}

#[test]
fn recovers_tool_call_tag() {
    let text = "Sure, let me look.\n<tool_call>{\"name\": \"read\", \"arguments\": {\"path\": \"src/lib.rs\"}}</tool_call>";
    let (name, args) = recover_tool_call(text, &valid()).expect("recovered");
    assert_eq!(name, "read");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&args).unwrap(),
        serde_json::json!({ "path": "src/lib.rs" })
    );
}

#[test]
fn recovers_fenced_json_block() {
    let text = "Here's the call:\n```json\n{\"name\": \"bash\", \"arguments\": {\"command\": \"ls\"}}\n```";
    let (name, _) = recover_tool_call(text, &valid()).expect("recovered");
    assert_eq!(name, "bash");
}

#[test]
fn recovers_openai_function_shape_with_string_args() {
    // arguments is a JSON STRING (OpenAI tool-call shape)
    let text =
        "{\"function\": {\"name\": \"write\", \"arguments\": \"{\\\"path\\\": \\\"a\\\"}\"}}";
    let (name, args) = recover_tool_call(text, &valid()).expect("recovered");
    assert_eq!(name, "write");
    assert_eq!(args, "{\"path\": \"a\"}");
}

#[test]
fn ignores_unknown_tool_name() {
    // valid JSON naming a NON-tool must not be hijacked into a dispatch
    let text = "{\"name\": \"deploy_to_prod\", \"arguments\": {}}";
    assert!(recover_tool_call(text, &valid()).is_none());
}

#[test]
fn ignores_plain_prose() {
    assert!(recover_tool_call("I will read the file next.", &valid()).is_none());
}

#[test]
fn balanced_object_handles_nested_and_strings() {
    let noisy = "noise {\"a\": {\"b\": \"}\"}} trailing";
    assert_eq!(balanced_object(noisy), Some("{\"a\": {\"b\": \"}\"}}"));
}

#[test]
fn recovers_function_xml_dialect_with_typed_values() {
    // The exact leaked form Nemotron emitted (turn dead-ended on this before).
    let text = "<function=text_search> <parameter=limit> 50 </parameter> \
                    <parameter=path> sdk/capabilities-core/src </parameter> \
                    <parameter=pattern> unwrap </parameter> \
                    <parameter=regex> False </parameter> </function>";
    let valid: HashSet<String> = ["text_search"].into_iter().map(String::from).collect();
    let (name, args) = recover_tool_call(text, &valid).expect("recovered");
    assert_eq!(name, "text_search");
    let value: serde_json::Value = serde_json::from_str(&args).unwrap();
    assert_eq!(value["limit"], serde_json::json!(50)); // typed as number
    assert_eq!(value["regex"], serde_json::json!(false)); // typed as bool
    assert_eq!(value["pattern"], serde_json::json!("unwrap"));
    assert_eq!(
        value["path"],
        serde_json::json!("sdk/capabilities-core/src")
    );
}

#[test]
fn function_xml_ignores_unknown_tool() {
    let valid: HashSet<String> = ["read"].into_iter().map(String::from).collect();
    assert!(recover_tool_call(
        "<function=deploy><parameter=x>1</parameter></function>",
        &valid
    )
    .is_none());
}

#[test]
fn infer_json_value_types() {
    assert_eq!(infer_json_value("50"), serde_json::json!(50));
    assert_eq!(infer_json_value(" False "), serde_json::json!(false));
    assert_eq!(infer_json_value("true"), serde_json::json!(true));
    assert_eq!(infer_json_value("unwrap"), serde_json::json!("unwrap"));
    assert_eq!(infer_json_value("\"quoted\""), serde_json::json!("quoted"));
}

#[test]
fn tool_alias_maps_known_hallucinations() {
    assert_eq!(tool_alias("str_replace_editor"), Some(ToolIdentity::Edit));
    assert_eq!(tool_alias("apply_patch"), Some(ToolIdentity::Edit));
    assert_eq!(tool_alias("grep"), Some(ToolIdentity::TextSearch));
    assert_eq!(tool_alias("view"), Some(ToolIdentity::Read));
    assert_eq!(tool_alias("shell"), Some(ToolIdentity::Bash));
    assert_eq!(tool_alias("edit"), None); // a real tool isn't an alias
    assert_eq!(tool_alias("nonsense"), None);
}

#[test]
fn recovery_aliases_a_hallucinated_tool_name() {
    // A leaked `<function=str_replace_editor>` recovers to the real `edit`.
    let valid: HashSet<String> = ["edit"].into_iter().map(String::from).collect();
    let text = "<function=str_replace_editor><parameter=path>a.rs</parameter>\
                    <parameter=old_str>x</parameter><parameter=new_str>y</parameter></function>";
    let (name, _) = recover_tool_call(text, &valid).expect("recovered+aliased");
    assert_eq!(name, "edit");
}

#[test]
fn looks_like_tool_call_detects_attempts_not_prose() {
    assert!(looks_like_tool_call(
        "<function=read><parameter=path>x</parameter></function>"
    ));
    assert!(looks_like_tool_call(
        "<tool_call>{\"name\":\"read\"}</tool_call>"
    ));
    assert!(looks_like_tool_call(
        "{\"name\": \"read\", \"arguments\": {\"path\": \"x\"}}"
    ));
    // Plain prose — even if it mentions tools — is not an attempted call.
    assert!(!looks_like_tool_call("I will use the read tool next."));
    assert!(!looks_like_tool_call(
        "The repo has 24 crates and a clear structure."
    ));
}

#[test]
fn recovers_mistral_name_then_object_shape() {
    let (name, args) =
        recover_tool_call(r#"read{"path": "src/lib.rs"}"#, &valid()).expect("recovered");
    assert_eq!(name, "read");
    assert_eq!(args, r#"{"path": "src/lib.rs"}"#);
    let (name, _) =
        recover_tool_call("\n bash{\"command\": \"cargo test\"}\n", &valid()).expect("recovered");
    assert_eq!(name, "bash");
    // Prose with a brace in it, or an unknown name, is left alone.
    assert!(recover_tool_call("Use read{...} to open the file, then edit it.", &valid()).is_none());
    assert!(recover_tool_call(r#"frobnicate{"path": "x"}"#, &valid()).is_none());
    assert!(looks_like_tool_call(r#"read{"path": "src/lib.rs"}"#));
    assert!(!looks_like_tool_call("The struct {a, b} holds two fields."));
}

#[test]
fn recovers_a_bare_mistral_call_array() {
    let text = r#"[{"name":"bash","arguments":{"command":"cargo test"}}]"#;
    let (name, args) = recover_tool_call(text, &valid()).expect("recovered");
    assert_eq!(name, "bash");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&args).unwrap(),
        serde_json::json!({ "command": "cargo test" })
    );
    assert!(looks_like_tool_call(text));
    // An array of unknown tools, or prose, is left alone.
    assert!(recover_tool_call(r#"[{"name":"nope","arguments":{}}]"#, &valid()).is_none());
    assert!(!looks_like_tool_call("[1, 2, 3] are the first three."));
}

#[test]
fn a_reply_ending_in_a_colon_announces_an_action() {
    assert_eq!(
        announces_action("I'll look at the remaining crates to examine:\n\n"),
        Some(StallSignal::EndsWithColon)
    );
    // A colon that introduces a list is followed by the list.
    assert_eq!(
        announces_action("Here are the options:\n\n1. keep it\n2. drop it"),
        None
    );
    assert_eq!(announces_action("Ratio 3:2 holds."), None);
}

#[test]
fn a_short_intent_line_announces_an_action() {
    for line in [
        "Let me check the tests.",
        "I'll read the config next.",
        "I\u{2019}ll read the config next.",
        "I will open lib.rs.",
        "Now I'll run the build.",
        "The parser is wrong.\n\nLet me fix it.",
    ] {
        assert_eq!(
            announces_action(line),
            Some(StallSignal::IntentLine),
            "{line}"
        );
    }
    for line in [
        "Let me know if you want more.",
        "If you want, I'll add tests. Let me know.",
        "I'll leave it here; let me know if the fix works.",
        "Let me explain.\n\nThe parser is wrong because it skips the colon.",
        "Illustrative only.",
        "Letting it run is fine.",
    ] {
        assert_eq!(announces_action(line), None, "{line}");
    }
    let long = format!(
        "Let me {}",
        "explain the whole design in one line ".repeat(6)
    );
    assert_eq!(announces_action(&long), None, "a long last line is prose");
}

#[test]
fn a_run_of_blank_lines_inside_a_reply_announces_an_action() {
    let gap = "\n".repeat(STALL_BLANK_RUN + 1);
    assert_eq!(
        announces_action(&format!("Reading the crates now.{gap}Done reading.")),
        Some(StallSignal::BlankRun)
    );
    // One short of the run, or blank lines only at the edges, is not a gap.
    let short = "\n".repeat(STALL_BLANK_RUN);
    assert_eq!(
        announces_action(&format!("First part.{short}Second part.")),
        None
    );
    assert_eq!(announces_action(&format!("{gap}The answer.{gap}")), None);
    assert_eq!(announces_action(""), None);
    assert_eq!(announces_action(&gap), None);
}

#[test]
fn the_incident_reply_announces_an_action() {
    // The recorded reply: two announcements with 37 newlines between them.
    let reply = format!(
        "Let me read the remaining crates I need to understand the full picture:{}\
         Let me read the remaining key crates to understand the full dependency structure:",
        "\n".repeat(37)
    );
    assert!(announces_action(&reply).is_some());
}

#[test]
fn every_stall_signal_has_its_own_name_and_a_nudge() {
    let signals = [
        StallSignal::EndsWithColon,
        StallSignal::IntentLine,
        StallSignal::BlankRun,
        StallSignal::ToolUseWithoutCall,
    ];
    let names: HashSet<_> = signals
        .iter()
        .map(|sent_signal| sent_signal.as_str())
        .collect();
    assert_eq!(names.len(), signals.len());
    for signal in signals {
        assert!(signal.nudge().contains("tool call"), "{signal:?}");
    }
}
