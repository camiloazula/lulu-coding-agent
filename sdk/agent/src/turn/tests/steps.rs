use serde_json::Value;

use crate::turn::steps::{fold_verb, meta, Verb, LOCAL_RUN};
use crate::turn::{Block, ToolStatus};

/// The kinds the step rules key on, by canonical tool.
#[test]
fn each_tool_has_its_verb() {
    for (name, verb) in [
        ("read", Some(Verb::Read)),
        ("text_search", Some(Verb::Search)),
        ("ast_search", Some(Verb::Search)),
        ("web_search", Some(Verb::Search)),
        ("edit", Some(Verb::Edit)),
        ("write", Some(Verb::Create)),
        ("bash", Some(Verb::Run)),
        (LOCAL_RUN, Some(Verb::Run)),
        // Every other tool is its label and nothing more.
        ("web_fetch", None),
        ("use_skill", None),
        ("browser_navigate", None),
        ("repo_map", None),
        ("mcp_list_tools", None),
    ] {
        assert_eq!(Verb::of(name), verb, "{name}");
    }
}

/// Only reads and searches fold, and only once they succeeded.
#[test]
fn only_settled_reads_and_searches_fold() {
    let call = |name: &str, status| Block::ToolCall {
        label: capabilities_core::tool_label(name, &Value::Null),
        call_id: String::new(),
        name: name.to_string(),
        args: Value::Null,
        status,
        result: None,
        progress: crate::turn::Progress::default(),
        elapsed_ms: None,
    };
    assert_eq!(fold_verb(&call("read", ToolStatus::Done)), Some(Verb::Read));
    assert_eq!(
        fold_verb(&call("ast_search", ToolStatus::Done)),
        Some(Verb::Search)
    );
    assert_eq!(fold_verb(&call("read", ToolStatus::Error)), None);
    assert_eq!(fold_verb(&call("read", ToolStatus::Running)), None);
    assert_eq!(fold_verb(&call("bash", ToolStatus::Done)), None);
    assert_eq!(fold_verb(&call("repo_map", ToolStatus::Done)), None);
}

/// A step's meta is the size its result's data reports, then its time;
/// one of each is singular.
#[test]
fn the_meta_reads_the_results_data_then_the_time() {
    let done = ToolStatus::Done;
    let meta_of = |name, status, data: Value, elapsed| {
        meta(
            name,
            status,
            Some(&serde_json::json!({ "code": "ok", "data": data }).to_string()),
            elapsed,
        )
    };
    assert_eq!(
        meta_of("read", done, serde_json::json!({ "lines": 1 }), None),
        "1 line"
    );
    assert_eq!(
        meta_of("text_search", done, serde_json::json!({ "count": 1 }), None),
        "1 match"
    );
    assert_eq!(
        meta_of(
            "bash",
            ToolStatus::Error,
            serde_json::json!({ "exit": 2 }),
            None
        ),
        "exit 2"
    );
    assert_eq!(
        meta_of("bash", done, serde_json::json!({ "exit": 0 }), None),
        ""
    );
    assert_eq!(
        meta_of("read", done, serde_json::json!({ "lines": 112 }), Some(12)),
        "112 lines · 12ms"
    );
    assert_eq!(
        meta(
            LOCAL_RUN,
            ToolStatus::Error,
            Some(r#"{"data":{"exit":1}}"#),
            None
        ),
        "exit 1"
    );
    assert_eq!(meta("read", done, Some("not json"), None), "");
    assert_eq!(meta("read", done, None, Some(12)), "12ms");
}
