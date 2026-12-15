//! The guard over the model-facing metadata of every built-in tool.
//!
//! The model is sent a tool's argument schema and its description and nothing
//! else about it, and a small model reads every word. The kinds of defect that
//! reviews of that text found by hand, and a test can find, are pinned here
//! (`docs/design/tool-metadata.md`, "What a test pins"):
//!
//! 1. a description over [`MAX_DESCRIPTION_BYTES`];
//! 2. what the discovery note shows of a deferred tool, too long or cut: the
//!    group label of a tool that has a group (at most [`NOTE_LINE_CHARS`]
//!    characters), else the first sentence of its description as
//!    `capability_tool_search::short_desc` reads it;
//! 3. a line break, a tab, two spaces in a row, a space at either end or an odd
//!    number of backticks in a description, an argument's or a group label;
//! 4. a backticked word that names no argument of the tool (or value of its
//!    `enum`s), no tool, no field of the result envelope and no JSON literal,
//!    or a snake_case word outside backticks;
//! 5. more than [`MAX_ARGUMENTS`] arguments, or an argument that is not a
//!    string, a number, a boolean, a list of strings or a string `enum`;
//! 6. an argument with no description, or one over
//!    [`MAX_ARGUMENT_DESCRIPTION_BYTES`].
//!
//! It lives here because this is where every capability `lulu` registers is
//! instantiated with no network, so a tool a new capability adds is read
//! without this file changing. The MCP management tools are read in both
//! states (no server, a server), and `web_search`, which no capability
//! registers (a plugin serves it), from its contract. An MCP server's own
//! tools (`mcp__server__tool`) take their schema from the server and are
//! exempt. The size of the whole advertised set is `tests/request_size.rs`'s.

use std::collections::BTreeSet;

use agent::capabilities_core::{instantiate_all, CanonicalTool, ToolResponse};
use agent::ToolDef;
use serde_json::Value;

use super::capability_registry;

/// Rule 1: the most bytes a tool's description has. The longest today is
/// `ast_search`'s, which carries its three examples.
const MAX_DESCRIPTION_BYTES: usize = 350;

/// Rule 2: the most characters of a tool's line of the discovery note: what
/// `short_desc` keeps of a first sentence, and what a group's label may be.
const NOTE_LINE_CHARS: usize = 100;

/// Rule 4: the JSON literals a text may always write in backticks.
const JSON_LITERALS: [&str; 3] = ["true", "false", "null"];

/// Rule 5: the most arguments a tool has.
const MAX_ARGUMENTS: usize = 5;

/// Rule 6: the most bytes an argument's description has.
const MAX_ARGUMENT_DESCRIPTION_BYTES: usize = 200;

/// A backticked word that is none of an argument, a value of an argument's
/// `enum`, a tool or an envelope field, and why it is fine in that tool's
/// text. An entry no text needs fails the test, so the list cannot outlive the
/// words it excuses.
struct Allowed {
    tool: &'static str,
    word: &'static str,
    reason: &'static str,
}

/// Rule 4's allow-list.
const ALLOWED_WORDS: &[Allowed] = &[
    Allowed {
        tool: "bash",
        word: "cd",
        reason: "a shell command the model may write, not an argument or a tool",
    },
    Allowed {
        tool: "mcp_call_tool",
        word: "mcp__",
        reason: "the prefix of the name of an MCP server's tool, which no tool of lulu is named",
    },
];

/// Rule 5: the free-form objects, `(tool, argument)`: the arguments of a call
/// that an MCP server defines, which lulu cannot describe.
const FREE_FORM_OBJECTS: &[(&str, &str)] = &[
    ("mcp_call_tool", "arguments"),
    ("mcp_get_prompt", "arguments"),
];

/// A tool as an agent sees it, and the state the guard read it in.
struct Seen {
    state: &'static str,
    def: ToolDef,
}

/// Every tool the guard reads, once for each state it has.
fn seen_tools() -> Vec<Seen> {
    let registry = capability_registry(capability_memory::register(), capability_mcp::register());
    let mut seen: Vec<Seen> = instantiate_all(&agent::Config::default(), &registry)
        .iter()
        .flat_map(|capability| capability.tools())
        .map(|tool| Seen {
            state: "as registered",
            def: tool.def,
        })
        .collect();
    // Registered with no server configured the management tools are all
    // deferred and unlisted; with one, two are advertised.
    seen.extend(
        capability_mcp::McpCapability::shared()
            .management_tools(true)
            .into_iter()
            .map(|tool| Seen {
                state: "with an MCP server configured",
                def: tool.def,
            }),
    );
    // No capability registers `web_search` (a plugin serves it), so it is read
    // from the contract every plugin's alias is built from.
    seen.extend(CanonicalTool::ALL.iter().map(|tool| Seen {
        state: "canonical contract",
        def: tool.tool_def(),
    }));
    seen.retain(|seen| !seen.def.name.starts_with("mcp__"));
    seen
}

/// The arguments of a tool's schema, with each one's schema.
fn arguments(def: &ToolDef) -> Vec<(&str, &Value)> {
    def.parameters
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(name, schema)| (name.as_str(), schema))
        .collect()
}

/// The strings of a schema node's `enum`.
fn enum_values(node: &Value) -> Vec<&str> {
    node.get("enum")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The fields of the result envelope, read from the envelope itself: a capped
/// result and a failed one together hold all of them.
fn envelope_fields() -> BTreeSet<String> {
    let capped = ToolResponse::truncated("summary", (), "next");
    let failed: ToolResponse<()> = ToolResponse::error("summary", "error");
    [capped, failed]
        .iter()
        .filter_map(|response| serde_json::to_value(response).ok())
        .filter_map(|value| value.as_object().cloned())
        .flat_map(|map| map.into_iter().map(|(key, _)| key))
        .collect()
}

/// The spans of `text` between backticks.
fn code_spans(text: &str) -> impl Iterator<Item = &str> {
    text.split('`').skip(1).step_by(2)
}

/// Whether `word` is a bare lowercase identifier: `[a-z][a-z0-9_]*`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_bare_identifier(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Every piece of model-facing text of a tool, with where it is: the
/// description, and the description of each argument.
fn texts(def: &ToolDef) -> Vec<(String, &str)> {
    let mut texts = vec![("the description".to_string(), def.description.as_str())];
    for (name, schema) in arguments(def) {
        if let Some(text) = schema.get("description").and_then(Value::as_str) {
            texts.push((format!("the description of argument `{name}`"), text));
        }
    }
    texts
}

/// Whether `text` has a line break, a tab, two spaces in a row, or a space at
/// either end.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn has_stray_whitespace(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\n' | '\r' | '\t'))
        || text.contains("  ")
        || text.trim() != text
}

/// The words of `text` outside backticks that are written as an identifier
/// with an underscore (`start_line`): an argument or a tool named outside
/// backticks is not found by a rename.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn snake_case_outside_backticks(text: &str) -> Vec<&str> {
    text.split('`')
        .step_by(2)
        .flat_map(|outside| outside.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')))
        .filter(|word| word.contains('_') && word.chars().any(|c| c.is_ascii_alphabetic()))
        .collect()
}

/// Rules 3 and 4 over one text (a description, an argument's, a group's
/// label): `(rule, detail)` for each problem. `knows` says whether a backticked
/// word names something that exists here; an allow-list entry for `tool`
/// excuses the rest, and is noted in `used`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn text_problems(
    place: &str,
    text: &str,
    knows: &dyn Fn(&str) -> bool,
    tool: &str,
    allowed: &[Allowed],
    used: &mut BTreeSet<(&'static str, &'static str)>,
) -> Vec<(&'static str, String)> {
    const RULE_3: &str = "rule 3, stray whitespace and backticks";
    const RULE_4: &str = "rule 4, named arguments exist";
    let mut found = Vec::new();
    if has_stray_whitespace(text) {
        found.push((
            RULE_3,
            format!("{place} has a line break, a tab, two spaces or a space at an end: {text:?}"),
        ));
    }
    if text.matches('`').count() % 2 == 1 {
        found.push((
            RULE_3,
            format!(
                "{place} has an odd number of backticks, so after the stray one code reads as \
                 text and text as code: {text:?}"
            ),
        ));
    }
    for word in code_spans(text).filter(|span| is_bare_identifier(span)) {
        if knows(word) {
            continue;
        }
        if let Some(entry) = allowed.iter().find(|a| a.tool == tool && a.word == word) {
            used.insert((entry.tool, entry.word));
            continue;
        }
        found.push((
            RULE_4,
            format!(
                "{place} names `{word}`, which is no argument or value of an argument of the \
                 tool, no tool and no field of the result: {text}"
            ),
        ));
    }
    for word in snake_case_outside_backticks(text) {
        found.push((
            "rule 4, snake_case outside backticks",
            format!(
                "{place} writes `{word}` outside backticks, where a rename would miss it: {text}"
            ),
        ));
    }
    found
}

/// Rule 5 for one argument's schema: what is wrong with it, if anything.
fn shape_problem(tool: &str, argument: &str, schema: &Value) -> Option<String> {
    let nested = ["$ref", "oneOf", "anyOf", "allOf", "properties", "$defs"];
    if let Some(keyword) = nested
        .iter()
        .find(|keyword| schema.get(**keyword).is_some())
    {
        return Some(format!("it uses `{keyword}`"));
    }
    let values = schema.get("enum");
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => {
            let values = values?;
            let strings = values
                .as_array()
                .is_some_and(|list| !list.is_empty() && list.iter().all(Value::is_string));
            (!strings).then(|| format!("its `enum` is not a list of strings: {values}"))
        }
        Some(kind @ ("integer" | "number" | "boolean")) => {
            values.map(|values| format!("a {kind} has an `enum`: {values}"))
        }
        Some("array") => {
            let Some(items) = schema.get("items") else {
                return Some("it is a list with no `items`".to_string());
            };
            if items.get("type").and_then(Value::as_str) != Some("string") {
                return Some(format!("it is a list of {items}, not of strings"));
            }
            nested
                .iter()
                .find(|keyword| items.get(**keyword).is_some())
                .map(|keyword| format!("its items use `{keyword}`"))
        }
        Some("object") => {
            (!FREE_FORM_OBJECTS.contains(&(tool, argument))).then(|| "it is an object".to_string())
        }
        Some(other) => Some(format!("its type is `{other}`")),
        None => Some("it has no `type`".to_string()),
    }
}

/// Every rule over `seen`, one line a problem naming the tool, the rule and the
/// text. `allowed` is rule 4's allow-list; an entry that no text uses is a
/// problem too.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn problems(seen: &[Seen], allowed: &[Allowed]) -> Vec<String> {
    let mut found = Vec::new();
    let tool_names: BTreeSet<&str> = seen.iter().map(|seen| seen.def.name.as_str()).collect();
    let envelope = envelope_fields();
    let mut used: BTreeSet<(&str, &str)> = BTreeSet::new();
    for Seen { state, def } in seen {
        let name = def.name.as_str();
        let mut problem = |rule: &str, detail: String| {
            found.push(format!("tool `{name}` ({state}), {rule}: {detail}"));
        };

        // Rule 1.
        if def.description.len() > MAX_DESCRIPTION_BYTES {
            problem(
                "rule 1, description size",
                format!(
                    "{} bytes, over {MAX_DESCRIPTION_BYTES}: {}",
                    def.description.len(),
                    def.description
                ),
            );
        }

        // What a backticked word may name in a text that is not an argument's
        // own: a tool, a field of the result, a JSON literal.
        let knows_anywhere = |word: &str| {
            tool_names.contains(word) || envelope.contains(word) || JSON_LITERALS.contains(&word)
        };

        // Rule 2: what the discovery note shows of the tool. A tool with a
        // group is shown as the group's label, and the label is held to the
        // rules a text is; any other tool deferred in any state, as the first
        // sentence of its description.
        let deferred = seen
            .iter()
            .any(|other| other.def.name == def.name && other.def.deferred);
        match def.group {
            Some(label) => {
                let characters = label.chars().count();
                if characters > NOTE_LINE_CHARS {
                    problem(
                        "rule 2, group label",
                        format!(
                            "the discovery note shows the group label, {characters} characters, \
                             over {NOTE_LINE_CHARS}: {label}"
                        ),
                    );
                }
                for (rule, detail) in text_problems(
                    "the group label",
                    label,
                    &knows_anywhere,
                    name,
                    allowed,
                    &mut used,
                ) {
                    problem(rule, detail);
                }
            }
            None if deferred => {
                let shown = capability_tool_search::short_desc(&def.description);
                if shown.ends_with('…') {
                    problem(
                        "rule 2, first sentence",
                        format!(
                            "the discovery note shows it cut, as `{shown}`: {}",
                            def.description
                        ),
                    );
                }
            }
            None => {}
        }

        // Rules 3 and 4, over the description and each argument's. An
        // argument's description may also name the arguments of the tool and
        // the values of their `enum`s (an array's `items` too).
        let own_arguments = arguments(def);
        let known_here: BTreeSet<&str> = own_arguments
            .iter()
            .flat_map(|(argument, schema)| {
                let mut words = enum_values(schema);
                if let Some(items) = schema.get("items") {
                    words.extend(enum_values(items));
                }
                words.push(argument);
                words
            })
            .collect();
        let knows_here = |word: &str| known_here.contains(word) || knows_anywhere(word);
        for (place, text) in texts(def) {
            for (rule, detail) in text_problems(&place, text, &knows_here, name, allowed, &mut used)
            {
                problem(rule, detail);
            }
        }

        // Rule 5.
        if own_arguments.len() > MAX_ARGUMENTS {
            problem(
                "rule 5, argument shape",
                format!("{} arguments, over {MAX_ARGUMENTS}", own_arguments.len()),
            );
        }
        for keyword in ["$ref", "oneOf", "anyOf", "allOf", "$defs", "definitions"] {
            if def.parameters.get(keyword).is_some() {
                problem(
                    "rule 5, argument shape",
                    format!("the schema has `{keyword}` at its root: {}", def.parameters),
                );
            }
        }
        for (argument, schema) in &own_arguments {
            if let Some(why) = shape_problem(name, argument, schema) {
                problem(
                    "rule 5, argument shape",
                    format!("argument `{argument}`: {why}: {schema}"),
                );
            }
            // Rule 6.
            match schema.get("description").and_then(Value::as_str) {
                None | Some("") => problem(
                    "rule 6, argument description",
                    format!("argument `{argument}` has no description: {schema}"),
                ),
                Some(text) if text.len() > MAX_ARGUMENT_DESCRIPTION_BYTES => problem(
                    "rule 6, argument description",
                    format!(
                        "argument `{argument}` has {} bytes, over \
                         {MAX_ARGUMENT_DESCRIPTION_BYTES}: {text}",
                        text.len()
                    ),
                ),
                Some(_) => {}
            }
        }
    }
    for entry in allowed {
        if !used.contains(&(entry.tool, entry.word)) {
            found.push(format!(
                "the allow-list excuses `{}` in `{}` ({}), and no text of that tool needs it",
                entry.word, entry.tool, entry.reason
            ));
        }
    }
    found
}

/// Every built-in tool, in every state it has, keeps to the six rules.
#[test]
fn every_built_in_tool_keeps_to_the_metadata_rules() {
    let found = problems(&seen_tools(), ALLOWED_WORDS);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The guard reads what it is meant to: the deferred tools, the management
/// tools in both states and `web_search`. A capability that stopped
/// registering would otherwise take its tools out of the guard unseen.
#[test]
fn the_guard_reads_the_deferred_tools_and_both_mcp_states() {
    let seen = seen_tools();
    let state_of = |name: &str| -> Vec<(&str, bool)> {
        seen.iter()
            .filter(|seen| seen.def.name == name)
            .map(|seen| (seen.state, seen.def.deferred))
            .collect()
    };
    for name in [
        "web_fetch",
        "ast_search",
        "detect_languages",
        "describe_image",
        "use_skill",
        "history_lookup",
        "web_search",
    ] {
        assert!(
            state_of(name).iter().any(|(_, deferred)| *deferred),
            "`{name}` is not read as a deferred tool: {:?}",
            state_of(name)
        );
    }
    // `mcp_list_tools` is deferred with no server and advertised with one.
    assert_eq!(
        state_of("mcp_list_tools"),
        [
            ("as registered", true),
            ("with an MCP server configured", false)
        ]
    );
    for name in ["read", "bash", "search_tools"] {
        assert_eq!(state_of(name), [("as registered", false)], "{name}");
    }
    // A tool with a group is shown in the note as the group's label, so the
    // label is what rule 2 reads of it: the code tools, and the management
    // tools beside a configured server.
    let labelled: Vec<(&str, &str)> = seen
        .iter()
        .filter_map(|seen| seen.def.group.map(|group| (seen.def.name.as_str(), group)))
        .collect();
    for name in [
        "ast_search",
        "detect_languages",
        "mcp_list_servers",
        "mcp_list_resources",
        "mcp_read_resource",
        "mcp_list_prompts",
        "mcp_get_prompt",
    ] {
        assert!(
            labelled.iter().any(|(tool, _)| *tool == name),
            "`{name}` has no group label to read: {labelled:?}"
        );
    }
}

/// The envelope fields rule 4 excuses are the real envelope's.
#[test]
fn the_envelope_fields_are_the_envelopes() {
    let fields: Vec<String> = envelope_fields().into_iter().collect();
    assert_eq!(fields, ["code", "data", "error", "next", "summary"]);
}

/// A tool with nothing wrong, for the tests of each rule to spoil.
fn sound(name: &str) -> Seen {
    Seen {
        state: "as registered",
        def: ToolDef::new(
            name,
            "Do a thing with `target`. Then more.",
            serde_json::json!({
                "type": "object",
                "required": ["target"],
                "properties": {
                    "target": {"type": "string", "description": "What to do it with."},
                    "mode": {"type": "string", "enum": ["fast", "slow"], "description": "How."},
                },
            }),
        ),
    }
}

fn with_description(mut seen: Seen, description: &str) -> Seen {
    seen.def.description = description.to_string();
    seen
}

fn with_property(mut seen: Seen, name: &str, schema: Value) -> Seen {
    seen.def.parameters["properties"][name] = schema;
    seen
}

fn problems_of(seen: Seen) -> String {
    problems(&[seen], &[]).join("\n")
}

/// Each rule fails on a tool that breaks it, with a message that names the
/// tool, the rule and the text.
#[test]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn each_rule_fails_with_a_message_that_names_the_tool_and_the_text() {
    assert_eq!(problems_of(sound("probe")), "");

    // 1: a description over the ceiling.
    let long = format!("Do a thing. {}", "x".repeat(MAX_DESCRIPTION_BYTES));
    let message = problems_of(with_description(sound("probe"), &long));
    assert!(message.contains("tool `probe`"), "{message}");
    assert!(message.contains("rule 1, description size"), "{message}");
    assert!(message.contains(&long), "{message}");

    // 2: a deferred tool whose first sentence the note cuts.
    let run_on = format!(
        "Do a thing {} and stop. Then more.",
        ["with care"; 12].join(" ")
    );
    let mut deferred = with_description(sound("probe"), &run_on);
    deferred.def.deferred = true;
    let message = problems_of(deferred);
    assert!(message.contains("rule 2, first sentence"), "{message}");
    assert!(message.contains("with care"), "{message}");
    // The same text on a tool that is never deferred is not the note's.
    assert_eq!(problems_of(with_description(sound("probe"), &run_on)), "");

    // 2, for a tool with a group: the note shows the label and not the first
    // sentence, so the label is held to the length and the text rules, and the
    // first sentence is not read.
    let mut grouped = sound("probe");
    grouped.def.deferred = true;
    grouped.def.group = Some("Probe things");
    assert_eq!(problems_of(grouped), "");
    let label_of = |label: &'static str| {
        let mut grouped = with_description(sound("probe"), &run_on);
        grouped.def.deferred = true;
        grouped.def.group = Some(label);
        problems_of(grouped)
    };
    assert_eq!(label_of("Probe things"), "", "the first sentence is unread");
    let long_label: &'static str = "Probe the things that are probed, and the things beside them that are probed too, and every thing else";
    let message = label_of(long_label);
    assert!(message.contains("tool `probe`"), "{message}");
    assert!(message.contains("rule 2, group label"), "{message}");
    assert!(message.contains(long_label), "{message}");
    let message = label_of("Probe  things");
    assert!(
        message.contains("the group label has a line break"),
        "{message}"
    );
    let message = label_of("Probe with `nothing`");
    assert!(
        message.contains("the group label names `nothing`"),
        "{message}"
    );
    assert_eq!(label_of("Probe with `probe`"), "", "a tool is a name");
    let message = label_of("Probe `things");
    assert!(message.contains("odd number of backticks"), "{message}");

    // 3: whitespace, in a description and in an argument's.
    for text in [
        "Do a\nthing.",
        "Do a\tthing.",
        "Do a  thing.",
        " Do a thing.",
        "Do a thing. ",
    ] {
        let message = problems_of(with_description(sound("probe"), text));
        assert!(
            message.contains("rule 3, stray whitespace"),
            "{text:?}: {message}"
        );
        assert!(message.contains(&format!("{text:?}")), "{message}");
    }
    let message = problems_of(with_property(
        sound("probe"),
        "mode",
        serde_json::json!({"type": "string", "description": "How.\nOr not."}),
    ));
    assert!(message.contains("rule 3, stray whitespace"), "{message}");
    assert!(message.contains("argument `mode`"), "{message}");

    // 4: a backticked word that is not an argument.
    let message = problems_of(with_description(sound("probe"), "Do a thing with `targt`."));
    assert!(
        message.contains("rule 4, named arguments exist"),
        "{message}"
    );
    assert!(message.contains("`targt`"), "{message}");
    // A value of the tool's own `enum` is known; the same word on a tool with
    // no such value is not.
    assert_eq!(
        problems_of(with_description(sound("probe"), "Do it `fast`.")),
        ""
    );
    let message = problems_of(with_description(sound("probe"), "Do it `quick`."));
    assert!(message.contains("`quick`"), "{message}");
    // An unbalanced backtick turns the rest of the text inside out, so it is
    // a problem of its own.
    let message = problems_of(with_description(sound("probe"), "Do it with `target."));
    assert!(message.contains("odd number of backticks"), "{message}");
    // An argument written in plain text is not found when it is renamed.
    let message = problems_of(with_description(
        sound("probe"),
        "Do it with the old_name argument.",
    ));
    assert!(
        message.contains("rule 4, snake_case outside backticks"),
        "{message}"
    );
    assert!(message.contains("`old_name`"), "{message}");
    assert!(
        !problems_of(with_description(sound("probe"), "Do it with `old_name`."))
            .contains("outside"),
    );
    // The JSON literals are always known, and so are the values of an
    // array's `items` enum.
    assert_eq!(
        problems_of(with_description(
            sound("probe"),
            "Say `true`, `false` or `null`."
        )),
        "",
    );
    let colours = with_property(
        sound("probe"),
        "colours",
        serde_json::json!({"type": "array", "items": {"type": "string", "enum": ["red", "blue"]}, "description": "Which `red` ones."}),
    );
    assert_eq!(problems_of(colours), "");
    // Code that is not a bare identifier is not a name.
    assert_eq!(
        problems_of(with_description(
            sound("probe"),
            "Match `$NAME` and `fn x()`."
        )),
        ""
    );
    // An allow-list entry is used, and fails when no text needs it.
    let spoiled = with_description(sound("probe"), "Do it `quick`.");
    let allowed = [Allowed {
        tool: "probe",
        word: "quick",
        reason: "a test",
    }];
    assert_eq!(problems(&[spoiled], &allowed), Vec::<String>::new());
    let unused = problems(&[sound("probe")], &allowed).join("\n");
    assert!(unused.contains("allow-list excuses `quick`"), "{unused}");

    // 5: too many arguments, and a shape the model cannot fill.
    let mut crowded = sound("probe");
    for index in 0..MAX_ARGUMENTS {
        crowded = with_property(
            crowded,
            &format!("extra_{index}"),
            serde_json::json!({"type": "string", "description": "More."}),
        );
    }
    let message = problems_of(crowded);
    assert!(message.contains("rule 5, argument shape"), "{message}");
    assert!(message.contains("arguments, over 5"), "{message}");
    for (schema, why) in [
        (
            serde_json::json!({"$ref": "#/$defs/X", "description": "d"}),
            "$ref",
        ),
        (
            serde_json::json!({"anyOf": [{"type": "string"}], "description": "d"}),
            "anyOf",
        ),
        (
            serde_json::json!({"type": "object", "description": "d"}),
            "is an object",
        ),
        (
            serde_json::json!({"type": "object", "properties": {"a": {"type": "string"}}, "description": "d"}),
            "properties",
        ),
        (
            serde_json::json!({"type": "array", "items": {"type": "object"}, "description": "d"}),
            "not of strings",
        ),
        (
            serde_json::json!({"type": "integer", "enum": [1, 2], "description": "d"}),
            "has an `enum`",
        ),
        (serde_json::json!({"description": "d"}), "no `type`"),
    ] {
        let message = problems_of(with_property(sound("probe"), "odd", schema));
        assert!(message.contains("tool `probe`"), "{message}");
        assert!(
            message.contains("rule 5, argument shape"),
            "{why}: {message}"
        );
        assert!(message.contains(why), "{why}: {message}");
    }
    // A free-form object is for the two allow-listed arguments only.
    let free =
        serde_json::json!({"type": "object", "additionalProperties": true, "description": "d"});
    assert_eq!(
        problems_of(with_property(
            sound("mcp_call_tool"),
            "arguments",
            free.clone()
        )),
        ""
    );
    assert!(problems_of(with_property(sound("probe"), "arguments", free)).contains("is an object"));

    // 6: an argument with no description, and one over the ceiling.
    let message = problems_of(with_property(
        sound("probe"),
        "bare",
        serde_json::json!({"type": "string"}),
    ));
    assert!(
        message.contains("rule 6, argument description"),
        "{message}"
    );
    assert!(
        message.contains("argument `bare` has no description"),
        "{message}"
    );
    let wordy = "x".repeat(MAX_ARGUMENT_DESCRIPTION_BYTES + 1);
    let message = problems_of(with_property(
        sound("probe"),
        "wordy",
        serde_json::json!({"type": "string", "description": wordy}),
    ));
    assert!(
        message.contains("rule 6, argument description"),
        "{message}"
    );
    assert!(message.contains(&wordy), "{message}");
}
