//! Tests that a tool span's payload fields are gated by `capture_payloads` and redacted.

use super::*;

/// Tool spans close into the JSON log at `info` and into any OTLP sink, so
/// their payload fields must stay empty unless `capture_payloads` is on, and
/// even then carry only redacted text.
#[test]
fn tool_span_payload_is_gated_and_redacted() {
    let before = providers::trace_payloads_enabled();
    let args = format!(
        r#"{{"command":"export ANTHROPIC_API_KEY={}"}}"#,
        fake_anthropic_key()
    );

    providers::set_trace_payloads(false);
    assert_eq!(
        tools::tool_calls::span_payload(&args),
        None,
        "payloads off: nothing but sizes may reach the span"
    );

    providers::set_trace_payloads(true);
    let recorded = tools::tool_calls::span_payload(&args).expect("payloads on: value recorded");
    assert!(
        recorded.contains("[redacted:api_key]"),
        "recorded payload must be scrubbed: {recorded}"
    );
    assert!(!recorded.contains("sk-ant-"), "raw key leaked: {recorded}");
    assert!(
        recorded.starts_with(r#"{"command":"export ANTHROPIC_API_KEY="#),
        "non-secret text is kept verbatim: {recorded}"
    );

    providers::set_trace_payloads(before);
}

/// The findings of a refused call follow the payload rule (#758): the rule
/// names are always recorded, the findings whole only with payload capture
/// on, and then scrubbed. The switch is an argument here, so this test reads
/// no process-wide flag.
#[test]
fn a_refusals_findings_on_the_span_are_gated_and_redacted() {
    let risks = [
        model::RiskFinding {
            rule: "delete".to_string(),
            reason: "deletes your home directory".to_string(),
            target: Some("~".to_string()),
            instead: None,
        },
        model::RiskFinding {
            rule: "pipe_to_shell".to_string(),
            reason: "runs a download as a script".to_string(),
            target: Some(format!(
                "curl https://x.test/ -H 'x-api-key: {}'",
                fake_anthropic_key()
            )),
            instead: Some("download it and read it first".to_string()),
        },
    ];
    assert_eq!(
        tools::tool_gate::span_findings(&[], true),
        None,
        "no finding, no field"
    );
    assert_eq!(
        tools::tool_gate::span_findings(&risks, false),
        Some(("delete,pipe_to_shell".to_string(), None)),
        "payloads off: the rule names alone"
    );
    let (rules, findings) = tools::tool_gate::span_findings(&risks, true).expect("two findings");
    assert_eq!(rules, "delete,pipe_to_shell");
    let findings = findings.expect("payloads on: the findings whole");
    assert!(
        findings.contains(r#""rule":"delete""#)
            && findings.contains(r#""reason":"deletes your home directory""#)
            && findings.contains(r#""target":"~""#)
            && findings.contains(r#""instead":"download it and read it first""#),
        "{findings}"
    );
    assert!(
        findings.contains("[redacted:api_key]") && !findings.contains("sk-ant-"),
        "the findings must be scrubbed: {findings}"
    );
}
