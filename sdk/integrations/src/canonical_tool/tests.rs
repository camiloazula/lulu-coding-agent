//! The canonical tools' tests: the contract, its goldens, aliases and the claimants.

use std::path::Path;

use serde_json::json;

use super::*;
use tool_types::{check_golden, render_golden};

#[test]
fn a_count_outside_the_range_is_refused_not_corrected() {
    assert_eq!(check_results(1, 20), Ok(1));
    assert_eq!(check_results(20, 20), Ok(20));
    assert_eq!(
        check_results(0, 20).unwrap_err().to_string(),
        "max_results must be between 1 and 20 (got 0)"
    );
    assert_eq!(
        check_results(21, 20).unwrap_err().to_string(),
        "max_results must be between 1 and 20 (got 21)"
    );
}

#[test]
fn the_schema_carries_minimum_maximum_and_default() {
    let mut def = WEB_SEARCH.tool_def();
    let property = &def.parameters["properties"][MAX_RESULTS_ARG];
    assert_eq!(property["minimum"], 1);
    assert_eq!(property["maximum"], 20);
    assert_eq!(property["default"], 10);
    advertise_result_range(&mut def, 50, None);
    let property = &def.parameters["properties"][MAX_RESULTS_ARG];
    assert_eq!(property["maximum"], 50);
    assert!(property.get("default").is_none(), "{property}");

    let mut other = ToolDef::new(
        "lookup",
        "Look up",
        json!({"type": "object", "properties": {"query": {"type": "string"}}}),
    );
    let before = other.parameters.clone();
    advertise_result_range(&mut other, 20, Some(10));
    assert_eq!(other.parameters, before, "a schema without the argument");
}

#[test]
fn the_contract_says_whether_the_tool_only_reads() {
    assert!(CanonicalTool::WebSearch.read_only());
}

#[test]
fn the_closed_list_parses_its_names_only() {
    assert_eq!(
        CanonicalTool::parse("web_search"),
        Some(CanonicalTool::WebSearch)
    );
    assert_eq!(CanonicalTool::parse("web_fetch"), None);
    assert_eq!(
        CanonicalTool::WebSearch.arguments(),
        [
            ("query".to_owned(), true),
            ("max_results".to_owned(), false)
        ]
    );
}

/// The contract as the model sees it: name, description, schema with
/// its range, the flags, and how a call reads to a person. A change to
/// any of it shows in review.
#[test]
fn the_golden_of_the_web_search_contract_matches() {
    let def = WEB_SEARCH.tool_def();
    let tool = WEB_SEARCH.conform(Tool::<()>::from_def(def.clone(), |(), _| async {
        Ok::<_, String>(String::new())
    }));
    let contract = json!({
        "name": def.name,
        "description": def.description,
        "parameters": def.parameters,
        "deferred": def.deferred,
        "read_only": tool.read_only,
        "external_content": tool.external_content,
        "display": def.label(&json!({"query": "rust async"})).text(),
        "result_range": {"minimum": 1, "maximum": WEB_SEARCH_RESULTS.max, "default": WEB_SEARCH_RESULTS.default},
    });
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../capabilities-core/golden/canonical_tools/web_search.json");
    check_golden(&path, &render_golden(contract)).unwrap();
}

/// The words the model reads of `web_search`. The tool is deferred, so its
/// first sentence is also its line of the discovery note (its length is
/// the metadata guard's, in `clients/cli`).
#[test]
fn the_model_facing_text_of_web_search() {
    let def = WEB_SEARCH.tool_def();
    assert_eq!(
        def.description,
        "Search the web for information. Use it for what the workspace cannot tell you."
    );
    assert_eq!(
        def.parameters["properties"]["max_results"]["description"],
        "How many results to return."
    );
}

/// The `tools` stanza of `hooks.json`, as a plugin author validates it.
#[test]
fn the_golden_schema_of_the_tools_stanza_matches_the_type() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../capabilities-core/golden/hooks_json/tools.json");
    let mut schema = serde_json::to_value(schemars::schema_for!(ToolsStanza)).unwrap();
    // The keys are the closed list of canonical names.
    let names: Vec<&str> = CanonicalTool::ALL
        .iter()
        .map(|tool| tool.as_str())
        .collect();
    schema["propertyNames"] = json!({ "enum": names });
    check_golden(&path, &render_golden(schema)).unwrap();
}

#[test]
fn a_call_is_read_coerced_and_checked_and_keeps_only_what_was_sent() {
    let read = CanonicalTool::WebSearch
        .read_call(json!({"query": "rust", "max_results": "5"}))
        .unwrap();
    assert_eq!(
        Value::Object(read),
        json!({"query": "rust", "max_results": 5})
    );
    let read = CanonicalTool::WebSearch
        .read_call(json!({"query": "rust", "extra": 1}))
        .unwrap();
    assert_eq!(
        Value::Object(read),
        json!({"query": "rust"}),
        "none added, the unknown dropped"
    );
    assert_eq!(
        CanonicalTool::WebSearch
            .read_call(json!({"query": "rust", "max_results": 21}))
            .unwrap_err()
            .to_string(),
        "max_results must be between 1 and 20 (got 21)"
    );
    assert!(CanonicalTool::WebSearch
        .read_call(json!({"max_results": 2}))
        .unwrap_err()
        .to_string()
        .contains("query"));
}

fn alias(entry: &Value) -> Result<ToolAlias, String> {
    ToolAlias::check("web_search", entry).map_err(|error| error.to_string())
}

#[test]
fn an_alias_renames_by_its_map_and_adds_nothing() {
    let exa = alias(&json!({
        "server": "exa", "tool": "web_search_exa",
        "args": {"query": "query", "max_results": "numResults"}
    }))
    .unwrap();
    assert_eq!(exa.canonical, CanonicalTool::WebSearch);
    let sent: Map<String, Value> =
        serde_json::from_value(json!({"query": "q", "max_results": 3})).unwrap();
    assert_eq!(
        Value::Object(exa.rename(sent)),
        json!({"query": "q", "numResults": 3})
    );
    let only_query: Map<String, Value> = serde_json::from_value(json!({"query": "q"})).unwrap();
    assert_eq!(Value::Object(exa.rename(only_query)), json!({"query": "q"}));

    let no_count = alias(&json!({"server": "s", "tool": "t", "args": {"query": "q"}})).unwrap();
    let sent: Map<String, Value> =
        serde_json::from_value(json!({"query": "x", "max_results": 3})).unwrap();
    assert_eq!(
        Value::Object(no_count.rename(sent)),
        json!({"q": "x"}),
        "an argument the map leaves out is not sent"
    );
}

#[test]
fn each_rule_refuses_the_entry_and_says_why() {
    assert!(ToolAlias::check("web_fetch", &json!({}))
        .unwrap_err()
        .to_string()
        .contains("not a canonical tool"));
    for (bad, says) in [
        (json!("exa"), "invalid type"),
        (json!({"server": "s", "tool": "t"}), "missing field `args`"),
        (
            json!({"server": "s", "tool": "t", "args": {"query": "q"}, "extra": 1}),
            "unknown field",
        ),
        (
            json!({"server": "../s", "tool": "t", "args": {"query": "q"}}),
            "server \"../s\" is not a plain name",
        ),
        (
            json!({"server": "s", "tool": "a b", "args": {"query": "q"}}),
            "tool \"a b\" is not a plain name",
        ),
        (
            json!({"server": "s", "tool": "t", "args": {"query": "{q}"}}),
            "not a plain name",
        ),
        (
            json!({"server": "s", "tool": "t", "args": {"max_results": "n"}}),
            "does not map \"query\"",
        ),
        (
            json!({"server": "s", "tool": "t", "args": {"query": "q", "freshness": "f"}}),
            "does not take",
        ),
        (
            json!({"server": "s", "tool": "t", "args": {"query": "q", "max_results": "q"}}),
            "two arguments",
        ),
        (
            json!({"server": "s", "tool": "t", "args": {"query": 3}}),
            "invalid type",
        ),
    ] {
        match alias(&bad) {
            Err(why) => assert!(why.contains(says), "{bad}: {why}"),
            Ok(found) => panic!("{bad}: {found:?}"),
        }
    }
}

/// Whether a claimant's plugin is switched on, and trusted.
enum Standing {
    On,
    Off,
    Untrusted,
}

fn claimant(plugin: &str, standing: Standing, refused: Option<String>) -> Claimant {
    let (on, trusted) = match standing {
        Standing::On => (true, true),
        Standing::Off => (false, true),
        Standing::Untrusted => (true, false),
    };
    Claimant {
        tool: CanonicalTool::WebSearch,
        plugin: plugin.to_owned(),
        description: String::new(),
        on,
        trusted,
        refused,
        keys: None,
    }
}

#[test]
fn the_first_on_valid_claimant_owns_and_the_next_is_shadowed() {
    let claims = decide_claims([
        claimant("refused", Standing::On, Some("bad".to_owned())),
        claimant("off", Standing::Off, None),
        claimant("first", Standing::On, None),
        claimant("second", Standing::On, None),
        claimant("project", Standing::Untrusted, None),
    ]);
    let states: Vec<&ClaimState> = claims.iter().map(|claim| &claim.state).collect();
    assert_eq!(
        states,
        [
            &ClaimState::Refused("bad".to_owned()),
            &ClaimState::Off,
            &ClaimState::Owns,
            &ClaimState::Shadowed {
                by: "first".to_owned()
            },
            &ClaimState::Untrusted,
        ]
    );
    assert_eq!(owner_of(&claims, CanonicalTool::WebSearch), Some("first"));
    assert_eq!(
        claims[3].state.words().as_deref(),
        Some("shadowed by first")
    );
    assert_eq!(owner_of(&[], CanonicalTool::WebSearch), None);

    // Switched off by the config: the owner and the one it shadows serve
    // nothing; the others keep their state.
    let off = switch_off_claims(claims, &BTreeSet::from([CanonicalTool::WebSearch]));
    let states: Vec<&ClaimState> = off.iter().map(|claim| &claim.state).collect();
    assert_eq!(
        states,
        [
            &ClaimState::Refused("bad".to_owned()),
            &ClaimState::Off,
            &ClaimState::SwitchedOff,
            &ClaimState::SwitchedOff,
            &ClaimState::Untrusted,
        ]
    );
    assert_eq!(owner_of(&off, CanonicalTool::WebSearch), None);
    assert_eq!(
        off[2].state.words().as_deref(),
        Some("switched off by the config")
    );
}

/// The config's list of names a `tools:` entry may switch off is this
/// closed list: config cannot name this crate, so the two are kept equal here.
#[test]
fn the_config_switches_off_exactly_the_canonical_names() {
    let names: Vec<&str> = CanonicalTool::ALL
        .iter()
        .map(|tool| tool.as_str())
        .collect();
    assert_eq!(config::SWITCHABLE_TOOLS, names.as_slice());
    let mut cfg = config::Config::default();
    assert!(CanonicalTool::switched_off_in(&cfg).is_empty());
    cfg.tools.insert(
        "web_search".to_owned(),
        config::ToolSwitch { enabled: false },
    );
    assert!(CanonicalTool::WebSearch.switched_off(&cfg));
    let mut cfg = config::Config::default();
    cfg.from_project
        .project_forbidden_tools
        .insert("web_search".to_owned());
    assert_eq!(
        CanonicalTool::switched_off_in(&cfg),
        BTreeSet::from([CanonicalTool::WebSearch])
    );
}
