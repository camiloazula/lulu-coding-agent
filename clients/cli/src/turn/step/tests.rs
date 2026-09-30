use super::*;

/// Every tool the agent ships reads as one of §9.6's verbs, or as its own
/// name when none fits.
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
        ("web_fetch", Some(Verb::Fetch)),
        ("browser_navigate", Some(Verb::Browse)),
        ("browser_click", Some(Verb::Browse)),
        ("repo_map", None),
        ("mcp_list_tools", None),
    ] {
        assert_eq!(Verb::of(name), verb, "{name}");
    }
    let args = serde_json::json!({ "server": "github", "tool": "list_issues" });
    assert_eq!(label("mcp_call_tool", &args), "list_issues");
    assert_eq!(label("repo_map", &Value::Null), "repo_map");
    assert_eq!(label("bash", &Value::Null), "Run");
}

/// Only reads and searches fold, and only once they succeeded.
#[test]
fn only_settled_reads_and_searches_fold() {
    let call = |name: &str, status| TurnBlock::ToolCall {
        call_id: String::new(),
        name: name.to_string(),
        args: Value::Null,
        status,
        result: None,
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

/// A step's size comes from its result's data; one of each is singular.
#[test]
fn the_size_reads_the_results_data() {
    let done = ToolStatus::Done;
    let size_of = |name, status, data: Value| {
        size(
            name,
            status,
            Some(&serde_json::json!({ "code": "ok", "data": data }).to_string()),
        )
    };
    assert_eq!(
        size_of("read", &done, serde_json::json!({ "lines": 1 })).as_deref(),
        Some("1 line")
    );
    assert_eq!(
        size_of("text_search", &done, serde_json::json!({ "count": 1 })).as_deref(),
        Some("1 match")
    );
    assert_eq!(
        size_of("bash", &ToolStatus::Error, serde_json::json!({ "exit": 2 })).as_deref(),
        Some("exit 2")
    );
    assert_eq!(
        size_of("bash", &done, serde_json::json!({ "exit": 0 })),
        None
    );
    assert_eq!(size("read", &done, Some("not json")), None);
    assert_eq!(size("read", &done, None), None);
}

/// Targets: a search names its pattern and where; a command its first line;
/// an unknown tool its first string argument; all cut to the room given.
#[test]
fn each_target_says_what_the_step_acted_on() {
    let args = serde_json::json!({ "command": "cargo test\n--nocapture" });
    assert_eq!(target("bash", &args, 40, WidthTier::Full), "cargo test");
    let args = serde_json::json!({ "query": "ratatui inline viewport" });
    assert_eq!(
        target("web_search", &args, 40, WidthTier::Full),
        "\"ratatui inline viewport\""
    );
    let args = serde_json::json!({ "depth": 2, "focus": "clients" });
    assert_eq!(target("repo_map", &args, 40, WidthTier::Full), "clients");
    let args = serde_json::json!({ "command": "a very long command that goes on" });
    let cut = target("bash", &args, 12, WidthTier::Full);
    assert_eq!(crate::ui_text::display_width(&cut), 12);
    assert!(cut.ends_with('…'), "{cut}");
}

/// §7's tiers: a full-width row shows a path whole where it fits; a compact
/// or minimal one shortens it from the left to its folder and name (the
/// narrow mockup's `…/slash/status.rs`), and further when the room asks.
#[test]
fn a_narrower_tier_shortens_a_steps_path_to_its_folder_and_name() {
    let args = serde_json::json!({ "path": "clients/cli/src/slash/status.rs" });
    for (tier, shown) in [
        (WidthTier::Full, "clients/cli/src/slash/status.rs"),
        (WidthTier::Compact, "…/slash/status.rs"),
        (WidthTier::Minimal, "…/slash/status.rs"),
    ] {
        assert_eq!(target("read", &args, 60, tier), shown, "{tier:?}");
        assert_eq!(target("edit", &args, 60, tier), shown, "{tier:?}");
    }
    assert_eq!(target("read", &args, 12, WidthTier::Compact), "…/status.rs");
    // Two components or fewer stay whole.
    let args = serde_json::json!({ "path": "src/main.rs" });
    assert_eq!(target("read", &args, 60, WidthTier::Minimal), "src/main.rs");
}
