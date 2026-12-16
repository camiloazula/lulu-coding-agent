use serde_json::json;

use super::*;

fn label(display: &ToolDisplay, args: &Value) -> String {
    display.label(args).text()
}

#[test]
fn a_tool_name_is_made_readable() {
    assert_eq!(humanize("search_issues"), "Search issues");
    assert_eq!(humanize("list-pull-requests"), "List pull requests");
    assert_eq!(humanize("searchIssues"), "Search issues");
    assert_eq!(humanize("get_PR"), "Get pr");
    assert_eq!(humanize("files.read"), "Files read");
    assert_eq!(humanize("__x__"), "X");
    assert_eq!(humanize(""), "");
}

/// The root is `project`, whether it is `.`, `./` or empty; a folder
/// left out is the root too, a file left out shows nothing. Any other path
/// is kept for the frontend to shorten.
#[test]
fn a_path_target_names_the_workspace_root_in_words() {
    let read = ToolDisplay::new("Read", ToolTarget::Path("path"));
    let map = ToolDisplay::new("Map", ToolTarget::Folder("path"));
    for args in [
        json!({ "path": "." }),
        json!({ "path": "./" }),
        json!({ "path": "" }),
    ] {
        assert_eq!(
            read.label(&args).target,
            LabelTarget::Text(WORKSPACE.into())
        );
        assert_eq!(label(&read, &args), "Read project");
        assert_eq!(label(&map, &args), "Map project");
    }
    assert_eq!(label(&map, &json!({})), "Map project");
    assert_eq!(label(&read, &json!({})), "Read");
    for display in [&read, &map] {
        assert_eq!(
            display.label(&json!({ "path": "src/main.rs" })).target,
            LabelTarget::Path("src/main.rs".into())
        );
    }
}

#[test]
fn a_search_quotes_its_pattern_and_says_where() {
    let search = ToolDisplay::new("Search", ToolTarget::Pattern);
    assert_eq!(
        label(&search, &json!({ "pattern": "fn main", "path": "src" })),
        "Search \"fn main\" in src"
    );
    assert_eq!(
        label(&search, &json!({ "pattern": "fn main", "path": "." })),
        "Search \"fn main\""
    );
    assert_eq!(label(&search, &json!({ "query": "x\ny" })), "Search \"x\"");
    assert_eq!(label(&search, &json!({})), "Search");
}

#[test]
fn a_template_fills_its_holes_and_drops_empty_optional_parts() {
    let web = ToolDisplay::new("Search", ToolTarget::Text("web: {query}"));
    assert_eq!(
        label(&web, &json!({ "query": "rust async" })),
        "Search web: rust async"
    );
    assert_eq!(
        label(&web, &json!({})),
        "Search",
        "an empty hole leaves no target"
    );
    let tools = ToolDisplay::new("List", ToolTarget::Text("MCP tools[ on {server}]"));
    assert_eq!(
        label(&tools, &json!({ "server": "github" })),
        "List MCP tools on github"
    );
    assert_eq!(label(&tools, &json!({})), "List MCP tools");
    let fetch = ToolDisplay::new("Fetch", ToolTarget::Text("{url}"));
    assert_eq!(
        label(&fetch, &json!({ "url": "https://docs.rs/ratatui/" })),
        "Fetch docs.rs/ratatui"
    );
    let run = ToolDisplay::new("Run", ToolTarget::Text("{command}"));
    assert_eq!(
        label(&run, &json!({ "command": "cargo test\n--nocapture" })),
        "Run cargo test"
    );
    // A shell command is known by the first line that does something: not a
    // `cd` into the project, a comment or an `echo` banner.
    let shell = ToolDisplay::new("Run", ToolTarget::Command("command"));
    assert_eq!(
        label(&shell, &json!({ "command": "cargo test\n--nocapture" })),
        "Run cargo test"
    );
    assert_eq!(
        label(
            &shell,
            &json!({ "command": "cd /Users/me/proj\necho \"=== a ===\" && grep -rn x src" })
        ),
        "Run grep -rn x src"
    );
    assert_eq!(label(&shell, &json!({})), "Run");
    assert_eq!(shell.argument_keys().ok(), Some(vec!["command"]));
    let fixed = ToolDisplay::new("Detect", ToolTarget::Text("languages"));
    assert_eq!(label(&fixed, &json!({})), "Detect languages");
    assert_eq!(
        label(&ToolDisplay::new("Go", ToolTarget::None), &json!({})),
        "Go"
    );
}

#[test]
fn a_templates_keys_are_its_holes() {
    let keys = |template| ToolDisplay::new("X", ToolTarget::Text(template)).argument_keys();
    assert_eq!(keys("web: {query}").ok(), Some(vec!["query"]));
    assert_eq!(
        keys("{uri}[ on {server}]").ok(),
        Some(vec!["uri", "server"])
    );
    assert_eq!(keys("languages").ok(), Some(vec![]));
    let refused = |template| keys(template).map_err(|error| error.to_string()).err();
    assert_eq!(
        refused("web: {query").as_deref(),
        Some("unclosed `{` in `web: {query`")
    );
    assert_eq!(
        refused("tools[ on {server}").as_deref(),
        Some("unclosed `[` in `tools[ on {server}`")
    );
    assert_eq!(
        refused("tools] on").as_deref(),
        Some("unbalanced `[` or `]` in `tools] on`")
    );
    assert_eq!(
        ToolDisplay::new("Read", ToolTarget::Path("path"))
            .argument_keys()
            .ok(),
        Some(vec!["path"])
    );
}

/// An MCP tool reads as its own name made readable, on its server, with
/// its main argument when one is obvious.
#[test]
fn an_mcp_tool_reads_as_its_name_on_its_server() {
    let dynamic = ToolDisplay::remote("github", "search_issues");
    assert_eq!(dynamic.verb, "Search issues");
    assert_eq!(
        label(&dynamic, &json!({ "query": "is:open", "limit": 5 })),
        "Search issues github: is:open"
    );
    assert_eq!(
        label(&dynamic, &json!({ "owner": "a", "repo": "b" })),
        "Search issues github"
    );
    assert_eq!(
        label(&dynamic, &json!({ "repo": "lulu" })),
        "Search issues github: lulu"
    );

    let call = ToolDisplay::new("Call", ToolTarget::RemoteCall);
    let args = json!({
        "server": "github",
        "tool": "list_issues",
        "arguments": { "repo": "lulu" },
    });
    let called = call.label(&args);
    assert_eq!(called.verb, "List issues");
    assert_eq!(called.target, LabelTarget::Text("github: lulu".into()));
    assert_eq!(
        label(&call, &json!({})),
        "Call",
        "no tool named: the declared verb"
    );
}

#[test]
fn an_undeclared_tool_falls_back_to_its_name_in_words() {
    let fallback = ToolLabel::fallback("frobnicate_widget", &json!({ "name": "w1" }));
    assert_eq!(fallback.text(), "Frobnicate widget w1");
    assert!(!fallback.text().contains('_'));
}

#[test]
fn a_verb_is_one_word_in_sentence_case() {
    for verb in ["Read", "Map", "Detect"] {
        assert!(is_one_word_verb(verb), "{verb}");
    }
    for verb in ["read", "READ", "Repo_map", "Look up", "Re-read", "", "Map2"] {
        assert!(!is_one_word_verb(verb), "{verb}");
    }
}
