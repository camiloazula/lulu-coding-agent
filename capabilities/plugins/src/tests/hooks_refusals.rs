//! What a hooks declaration refuses, field by field: one declaration wrong in
//! one place each, the whole sentence the plugin's row shows for it, and what
//! its gate says when it denies.

use super::*;

/// What plugin `p`, whose `dev.lulu/hooks.json` is `text`, reports about its
/// hooks, and the reason its `before_tool` gate denies with, if it does.
fn hooks_findings(text: &str) -> (Vec<(Rung, String)>, Option<String>) {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "p");
    write(&dir, "dev.lulu/hooks.json", text);
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "p");
    let findings = plugin
        .findings
        .iter()
        .filter(|finding| finding.component == Component::Hooks)
        .map(|finding| (finding.rung, finding.message.clone()))
        .collect();
    let gate = plugin
        .gate_refusals
        .before_tool
        .as_ref()
        .map(|refusal| refusal.reason.clone());
    (findings, gate)
}

/// The sentence a declaration refused whole is reported with, checked
/// against the gate's.
fn refused_whole(text: &str) -> String {
    match hooks_findings(text) {
        (findings, Some(gate)) => match findings.as_slice() {
            [(Rung::TypeInvalid, why)] => {
                assert_eq!(
                    gate,
                    format!(
                        "plugin p: its hooks declaration was refused ({why}), so its gate denies every call in this phase"
                    )
                );
                why.clone()
            }
            other => panic!("{text}: {other:?}"),
        },
        other => panic!("{text}: no gate refusal: {other:?}"),
    }
}

/// The sentence a stanza `key: value` is refused with.
fn stanza_refused(key: &str, value: &Value) -> String {
    refused_whole(&json!({ "protocol": 1, key: value }).to_string())
}

/// The finding of the one entry at `point`, `entry`, and the gate's reason.
fn entry_refused(point: &str, entry: &Value) -> (String, Option<String>) {
    let text = json!({ "protocol": 1, "hooks": { point: entry } }).to_string();
    let (findings, gate) = hooks_findings(&text);
    match findings.as_slice() {
        [(_, message)] => (message.clone(), gate),
        other => panic!("{text}: {other:?}"),
    }
}

#[test]
fn a_declaration_refused_whole_is_reported_in_these_words() {
    let not_json = serde_json::from_str::<Value>("{").unwrap_err();
    let cases = [
        (
            "{".to_owned(),
            format!("hooks.json is not valid JSON: {not_json}"),
        ),
        (
            "[]".to_owned(),
            "the hooks declaration is not a JSON object".to_owned(),
        ),
        (
            json!({"protocol": 1, "x": 1}).to_string(),
            "the hooks declaration has an unknown field \"x\"".to_owned(),
        ),
        (
            json!({}).to_string(),
            "the hooks declaration has no protocol".to_owned(),
        ),
        (
            json!({"protocol": 2}).to_string(),
            "the hooks declaration has protocol 2, and lulu speaks 1".to_owned(),
        ),
        (
            json!({"protocol": "1"}).to_string(),
            "the hooks declaration has protocol \"1\", and lulu speaks 1".to_owned(),
        ),
        (
            json!({"protocol": 1, "hooks": []}).to_string(),
            "the hooks declaration's `hooks` is not an object".to_owned(),
        ),
        (
            json!({"protocol": 1, "hooks": {"nope": {}}}).to_string(),
            "\"nope\" is not a hook point".to_owned(),
        ),
    ];
    for (text, says) in cases {
        assert_eq!(refused_whole(&text), says, "{text}");
    }
}

#[test]
fn an_egress_proxy_stanza_refused_is_reported_in_these_words() {
    let cases = [
        (json!(5), "it is not an object"),
        (json!({"server": "s", "x": 1}), "it has an unknown field \"x\""),
        (
            json!({"server": ""}),
            "server must be the name of a server in mcp.json",
        ),
        (
            json!({"server": 5}),
            "server must be the name of a server in mcp.json",
        ),
        (json!({}), "it has no server"),
        (
            json!({"server": "s", "arg": "{proxy}", "env": "X"}),
            "give arg or env, not both",
        ),
        (
            json!({"server": "s", "arg": "--proxy"}),
            "arg must hold {proxy}, where the address goes",
        ),
        (json!({"server": "s", "arg": "{proxy}\n"}), "arg must be one line"),
        (
            json!({"server": "s", "env": "1X"}),
            "env must be an environment variable name",
        ),
        (
            json!({"server": "s", "env": "PLUGIN_DATA"}),
            "env names PLUGIN_DATA: lulu sets it, and a plugin may not",
        ),
        (
            json!({"server": "s", "env": "LD_PRELOAD"}),
            "env names LD_PRELOAD: a variable that loads code or speaks to lulu, which a plugin may not set",
        ),
        (json!({"server": "s", "arg": 5}), "arg must be a string"),
        (json!({"server": "s", "env": 5}), "env must be a string"),
    ];
    for (value, why) in cases {
        assert_eq!(
            stanza_refused("egress_proxy", &value),
            format!("egress_proxy is refused: {why}"),
            "{value}"
        );
    }
}

#[test]
fn a_secrets_stanza_refused_is_reported_in_these_words() {
    let not_a_list =
        serde_json::from_value::<Vec<capabilities_core::SecretDeclaration>>(json!(5)).unwrap_err();
    let cases = [
        (json!(5), not_a_list.to_string()),
        (
            json!([{"server": "", "env": "KEY", "label": "Key"}]),
            "server must be the name of a server in mcp.json".to_owned(),
        ),
        (
            json!([{"server": "s", "env": "key", "label": "Key"}]),
            "key of server \"s\": env must be a variable name of capital letters, digits and _ (TAVILY_API_KEY)"
                .to_owned(),
        ),
        (
            json!([{"server": "s", "env": "KEY", "label": ""}]),
            "KEY of server \"s\": label is empty".to_owned(),
        ),
        (
            json!([{"server": "s", "env": "LULU_KEY", "label": "Key"}]),
            "LULU_KEY of server \"s\": a variable that loads code or speaks to lulu, which a plugin may not name"
                .to_owned(),
        ),
        (
            json!([{"server": "s", "env": "KEY", "label": "Key"},
                   {"server": "s", "env": "KEY", "label": "Again"}]),
            "KEY is declared twice for server \"s\"".to_owned(),
        ),
    ];
    for (value, why) in cases {
        assert_eq!(
            stanza_refused("secrets", &value),
            format!("secrets is refused: {why}"),
            "{value}"
        );
    }
}

#[test]
fn an_outside_sandbox_stanza_refused_is_reported_in_these_words() {
    let cases = [
        (json!({}), "it is not a list"),
        (json!([1]), "an entry is not an object"),
        (
            json!([{"server": "s", "why": "w", "x": 1}]),
            "an entry has an unknown field \"x\"",
        ),
        (
            json!([{"server": "", "why": "w"}]),
            "server must be the name of a server in mcp.json",
        ),
        (json!([{"why": "w"}]), "an entry has no server"),
        (
            json!([{"server": "s"}]),
            "the server \"s\" has no why: say why it runs outside",
        ),
        (
            json!([{"server": "s", "why": " "}]),
            "the server \"s\" has no why: say why it runs outside",
        ),
        (json!([{"server": "s", "why": 5}]), "why must be a string"),
        (
            json!([{"server": "s", "why": "a\u{7}b"}]),
            "why must be one line",
        ),
        (
            json!([{"server": "s", "why": "w".repeat(121)}]),
            "why is longer than 120 characters",
        ),
        (
            json!([{"server": "s", "why": "w"}, {"server": "s", "why": "v"}]),
            "the server \"s\" is named twice",
        ),
    ];
    for (value, why) in cases {
        assert_eq!(
            stanza_refused("outside_sandbox", &value),
            format!("outside_sandbox is refused: {why}"),
            "{value}"
        );
    }
}

#[test]
fn a_hook_entry_refused_is_reported_in_these_words() {
    // Built from a `String`, so the lint that reads a literal pattern does not.
    let source = String::from("(");
    let pattern = regex::Regex::new(&source).unwrap_err();
    let cases = [
        (json!(5), "the entry is not an object".to_owned()),
        (
            json!({"command": "x"}),
            "command must be a list, never a shell string".to_owned(),
        ),
        (
            json!({"command": ["x"], "y": 1}),
            "unknown field `y`, expected one of `command`, `timeout_ms`, `matcher`, `async`, `status_message`, `mode`"
                .to_owned(),
        ),
        (json!({"command": []}), "command is empty".to_owned()),
        (json!({"command": [""]}), "command[0] is empty".to_owned()),
        (
            json!({"command": ["a b"]}),
            "command[0] holds a space: a command is a list of arguments, never a shell string"
                .to_owned(),
        ),
        (json!({"command": ["./"]}), "command[0] names no program".to_owned()),
        (
            json!({"command": ["/bin/x"]}),
            "command[0] \"/bin/x\" is neither a bare name nor a ./-relative path".to_owned(),
        ),
        (
            json!({"command": ["x"], "timeout_ms": 0}),
            "timeout_ms must be above zero".to_owned(),
        ),
        (
            json!({"command": ["x"], "matcher": "("}),
            format!("matcher \"(\" is not a pattern: {pattern}"),
        ),
        (
            json!({"command": ["x"], "async": true}),
            "async is not allowed on before_tool".to_owned(),
        ),
        (
            json!({"command": ["x"], "status_message": "m".repeat(61)}),
            "status_message is longer than 60 characters".to_owned(),
        ),
        (
            json!({"command": ["x"], "status_message": "a\nb"}),
            "status_message must be one line".to_owned(),
        ),
    ];
    for (entry, why) in cases {
        let (finding, gate) = entry_refused("before_tool", &entry);
        assert_eq!(finding, format!("before_tool: {why}"), "{entry}");
        assert_eq!(
            gate.as_deref(),
            Some(
                format!(
                    "plugin p: its before_tool hook was refused ({why}), so its gate denies every call in this phase"
                )
                .as_str()
            ),
            "{entry}"
        );
    }
    let (finding, gate) = entry_refused("after_turn", &json!({"command": ["x"], "matcher": "x"}));
    assert_eq!(
        finding,
        "after_turn: matcher is for tool hooks, not after_turn"
    );
    assert_eq!(gate, None);
}
