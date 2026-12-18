//! The guard's own tests: a tool with nothing wrong, spoiled one rule at a
//! time.

use super::*;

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

/// Rule 1 fails on a tool that breaks it, with a message that names the
/// tool, the rule and the text.
#[test]
fn a_description_over_the_ceiling_fails() {
    assert_eq!(problems_of(sound("probe")), "");

    // 1: a description over the ceiling.
    let long = format!("Do a thing. {}", "x".repeat(MAX_DESCRIPTION_BYTES));
    let message = problems_of(with_description(sound("probe"), &long));
    assert!(message.contains("tool `probe`"), "{message}");
    assert!(message.contains("rule 1, description size"), "{message}");
    assert!(message.contains(&long), "{message}");
}

/// Rule 2 fails on a tool that breaks it, with a message that names the
/// tool, the rule and the text.
#[test]
fn what_the_note_shows_is_held_to_its_line() {
    assert_eq!(problems_of(sound("probe")), "");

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
}

/// Rule 3 fails on a tool that breaks it, with a message that names the
/// tool, the rule and the text.
#[test]
fn stray_whitespace_fails() {
    assert_eq!(problems_of(sound("probe")), "");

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
}

/// Rule 4 fails on a tool that breaks it, with a message that names the
/// tool, the rule and the text.
#[test]
fn a_backticked_word_names_something_known() {
    assert_eq!(problems_of(sound("probe")), "");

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
}

/// Rule 5 fails on a tool that breaks it, with a message that names the
/// tool, the rule and the text.
#[test]
fn an_argument_keeps_a_shape_the_model_can_fill() {
    assert_eq!(problems_of(sound("probe")), "");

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
}

/// Rule 6 fails on a tool that breaks it, with a message that names the
/// tool, the rule and the text.
#[test]
fn an_argument_is_described_within_its_ceiling() {
    assert_eq!(problems_of(sound("probe")), "");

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
