use super::*;
use serde_json::Value;

/// The kinds the step rules key on, by canonical tool; and every tool's
/// row starts with the verb its tool declares, never its id.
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
    let verb = |name, args| crate::registration::label_of(name, &args).verb;
    let args = serde_json::json!({ "server": "github", "tool": "list_issues" });
    assert_eq!(verb("mcp_call_tool", args), "List issues");
    assert_eq!(verb("repo_map", Value::Null), "Map");
    assert_eq!(verb("detect_languages", Value::Null), "Detect");
    assert_eq!(verb("bash", Value::Null), "Run");
    assert_eq!(verb(LOCAL_RUN, Value::Null), "Run");
}

/// Only reads and searches fold, and only once they succeeded.
#[test]
fn only_settled_reads_and_searches_fold() {
    let call = |name: &str, status| TurnBlock::ToolCall {
        label: crate::registration::label_of(name, &Value::Null),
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
        meta_of("read", &done, serde_json::json!({ "lines": 1 }), None),
        "1 line"
    );
    assert_eq!(
        meta_of(
            "text_search",
            &done,
            serde_json::json!({ "count": 1 }),
            None
        ),
        "1 match"
    );
    assert_eq!(
        meta_of(
            "bash",
            &ToolStatus::Error,
            serde_json::json!({ "exit": 2 }),
            None
        ),
        "exit 2"
    );
    assert_eq!(
        meta_of("bash", &done, serde_json::json!({ "exit": 0 }), None),
        ""
    );
    assert_eq!(
        meta_of("read", &done, serde_json::json!({ "lines": 112 }), Some(12)),
        "112 lines · 12ms"
    );
    assert_eq!(
        meta(
            LOCAL_RUN,
            &ToolStatus::Error,
            Some(r#"{"data":{"exit":1}}"#),
            None
        ),
        "exit 1"
    );
    assert_eq!(meta("read", &done, Some("not json"), None), "");
    assert_eq!(meta("read", &done, None, Some(12)), "12ms");
}

/// A call's target, labelled as the agent labels it.
fn target_of(name: &str, args: &Value, width: usize, tier: WidthTier) -> String {
    target(&crate::registration::label_of(name, args), width, tier)
}

/// Targets: a search names its pattern and where; a command its first line;
/// a web search its query; the workspace root reads `workspace`; all cut to
/// the room given.
#[test]
fn each_target_says_what_the_step_acted_on() {
    let args = serde_json::json!({ "command": "cargo test\n--nocapture" });
    assert_eq!(target_of("bash", &args, 40, WidthTier::Full), "cargo test");
    let args = serde_json::json!({ "query": "ratatui inline viewport" });
    assert_eq!(
        target_of("web_search", &args, 40, WidthTier::Full),
        "web: ratatui inline viewport"
    );
    let args = serde_json::json!({ "path": "." });
    assert_eq!(target_of("read", &args, 40, WidthTier::Full), "workspace");
    assert_eq!(
        target_of("repo_map", &Value::Null, 40, WidthTier::Full),
        "workspace"
    );
    let cwd = std::env::current_dir().unwrap();
    let args = serde_json::json!({ "path": cwd.to_string_lossy() });
    assert_eq!(
        target_of("read", &args, 40, WidthTier::Full),
        "workspace",
        "the workspace by its absolute path too"
    );
    let args = serde_json::json!({ "depth": 2, "path": "clients" });
    assert_eq!(target_of("repo_map", &args, 40, WidthTier::Full), "clients");
    let args = serde_json::json!({ "command": "a very long command that goes on" });
    let cut = target_of("bash", &args, 12, WidthTier::Full);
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
        assert_eq!(target_of("read", &args, 60, tier), shown, "{tier:?}");
        assert_eq!(target_of("edit", &args, 60, tier), shown, "{tier:?}");
    }
    assert_eq!(
        target_of("read", &args, 12, WidthTier::Compact),
        "…/status.rs"
    );
    // Two components or fewer stay whole.
    let args = serde_json::json!({ "path": "src/main.rs" });
    assert_eq!(
        target_of("read", &args, 60, WidthTier::Minimal),
        "src/main.rs"
    );
}

/// The string literals in a line of code (no escapes needed: a tool name
/// has none).
fn string_literals(code: &str) -> Vec<&str> {
    code.split('"').skip(1).step_by(2).collect()
}

/// Labels come from the SDK (design spec §9.6): no production code in this
/// client keys a word on a tool's name. A canonical tool is parsed into its
/// `ToolIdentity`; any other tool is its `ToolStart` label. So no tool name
/// is written as a literal here, and nothing tests a `browser_` prefix.
#[test]
fn no_tool_name_is_a_literal_outside_tool_identity() {
    use crate::glyph::tests::{production_lines, rust_files, source_root};
    use std::path::Path;

    let mut names: Vec<&str> = ToolIdentity::ALL.iter().map(|tool| tool.as_str()).collect();
    names.push(LOCAL_RUN);
    let flags = |literal: &str| names.contains(&literal) || literal.starts_with("browser_");
    // The same words in another sense: the keymap's `edit` and `run` actions
    // (`ctrl+e edit`, `enter run`) and the highlighter's `bash` fence
    // language, never a tool.
    let other_senses = [
        ("keymap.rs", "edit", "Self::Edit => \"edit\""),
        ("keymap.rs", "run", "Self::Run => \"run\""),
        ("markdown/highlighter.rs", "bash", "=> Some(Lang::Bash)"),
    ];
    let other_sense = |file: &str, literal: &str, code: &str| {
        other_senses
            .iter()
            .any(|(at, word, shape)| *at == file && *word == literal && code.contains(shape))
    };
    let root = source_root();
    let exempt = |path: &Path| {
        // The screenshot module is test-only.
        path.starts_with(root.join("tui/screenshots"))
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "tests.rs" || name.ends_with("_tests.rs"))
    };
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.iter().any(|path| path.ends_with("app/question.rs")));
    let mut offenders = Vec::new();
    for path in files.iter().filter(|path| !exempt(path)) {
        let source = std::fs::read_to_string(path).unwrap();
        let file = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        for (at, code) in production_lines(&source) {
            for literal in string_literals(code).into_iter().filter(|l| flags(l)) {
                let defines_local_run = file == "turn/step.rs" && code.contains("LOCAL_RUN: &str");
                if !defines_local_run && !other_sense(&file, literal, code) {
                    offenders.push(format!("{file}:{at}: \"{literal}\" in {}", code.trim()));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "parse the name into a ToolIdentity or use the ToolStart label:\n{}",
        offenders.join("\n")
    );
}

/// The scan catches the shapes the review found: a name compared, a prefix
/// tested, a name kept in a constant.
#[test]
fn the_tool_name_scan_sees_each_shape() {
    for (code, literal) in [
        ("None if name == \"use_skill\" => {", "use_skill"),
        ("None if name.starts_with(\"browser_\") => x,", "browser_"),
        ("const SKILL_TOOL: &str = \"use_skill\";", "use_skill"),
    ] {
        assert_eq!(string_literals(code), [literal], "{code}");
    }
}
