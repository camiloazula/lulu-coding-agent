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

mod rule_cases;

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
fn is_bare_identifier(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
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
fn has_stray_whitespace(text: &str) -> bool {
    text.chars().any(|ch| matches!(ch, '\n' | '\r' | '\t'))
        || text.contains("  ")
        || text.trim() != text
}

/// The words of `text` outside backticks that are written as an identifier
/// with an underscore (`start_line`): an argument or a tool named outside
/// backticks is not found by a rename.
fn snake_case_outside_backticks(text: &str) -> Vec<&str> {
    text.split('`')
        .step_by(2)
        .flat_map(|outside| outside.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_')))
        .filter(|word| word.contains('_') && word.chars().any(|ch| ch.is_ascii_alphabetic()))
        .collect()
}

/// Rules 3 and 4 over one text (a description, an argument's, a group's
/// label): `(rule, detail)` for each problem. `knows` says whether a backticked
/// word names something that exists here; an allow-list entry for `tool`
/// excuses the rest, and is noted in `used`.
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
        if let Some(entry) = allowed
            .iter()
            .find(|allowed_word| allowed_word.tool == tool && allowed_word.word == word)
        {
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

/// What a backticked word may name in a text that is not an argument's own:
/// a tool, a field of the result, a JSON literal.
struct Known<'a> {
    tool_names: BTreeSet<&'a str>,
    envelope: BTreeSet<String>,
}

impl Known<'_> {
    /// Whether `word` names a tool, a field of the result or a JSON literal.
    fn anywhere(&self, word: &str) -> bool {
        self.tool_names.contains(word)
            || self.envelope.contains(word)
            || JSON_LITERALS.contains(&word)
    }
}

/// Every rule over `seen`, one line a problem naming the tool, the rule and the
/// text. `allowed` is rule 4's allow-list; an entry that no text uses is a
/// problem too.
fn problems(seen: &[Seen], allowed: &[Allowed]) -> Vec<String> {
    let mut found = Vec::new();
    let known = Known {
        tool_names: seen.iter().map(|seen| seen.def.name.as_str()).collect(),
        envelope: envelope_fields(),
    };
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

        let note = note_problems(def, seen, &known, allowed, &mut used);
        let text = text_rule_problems(def, &known, allowed, &mut used);
        for (rule, detail) in note.into_iter().chain(text).chain(argument_problems(def)) {
            problem(rule, detail);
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

/// Rule 2: what the discovery note shows of the tool. A tool with a group is
/// shown as the group's label, and the label is held to the rules a text is;
/// any other tool deferred in any state (in `seen`), as the first sentence of
/// its description. `(rule, detail)` for each problem.
fn note_problems(
    def: &ToolDef,
    seen: &[Seen],
    known: &Known<'_>,
    allowed: &[Allowed],
    used: &mut BTreeSet<(&'static str, &'static str)>,
) -> Vec<(&'static str, String)> {
    let name = def.name.as_str();
    let mut found = Vec::new();
    let mut problem = |rule: &'static str, detail: String| found.push((rule, detail));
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
                &|word| known.anywhere(word),
                name,
                allowed,
                used,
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
    found
}

/// Rules 3 and 4, over the description and each argument's. An argument's
/// description may also name the arguments of the tool and the values of
/// their `enum`s (an array's `items` too). `(rule, detail)` for each problem.
fn text_rule_problems(
    def: &ToolDef,
    known: &Known<'_>,
    allowed: &[Allowed],
    used: &mut BTreeSet<(&'static str, &'static str)>,
) -> Vec<(&'static str, String)> {
    let name = def.name.as_str();
    let mut found = Vec::new();
    let mut problem = |rule: &'static str, detail: String| found.push((rule, detail));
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
    let knows_here = |word: &str| known_here.contains(word) || known.anywhere(word);
    for (place, text) in texts(def) {
        for (rule, detail) in text_problems(&place, text, &knows_here, name, allowed, used) {
            problem(rule, detail);
        }
    }
    found
}

/// Rules 5 and 6: the arguments' number and shape, and each one's
/// description. `(rule, detail)` for each problem.
fn argument_problems(def: &ToolDef) -> Vec<(&'static str, String)> {
    let name = def.name.as_str();
    let mut found = Vec::new();
    let mut problem = |rule: &'static str, detail: String| found.push((rule, detail));
    let own_arguments = arguments(def);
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
