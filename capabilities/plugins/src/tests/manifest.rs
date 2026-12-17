//! The manifest's typed rules against the vendored schemas, and the matcher.

use super::*;

// ---------------------------------------------------------------------------
// The typed rules agree with the vendored Agent Plugins 1.0.0 schemas.
// ---------------------------------------------------------------------------

fn schema(file: &str) -> Value {
    let path = format!(
        "{}/../../sdk/capabilities-core/golden/agent_plugins/1.0.0/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn keys(value: &Value) -> BTreeSet<String> {
    value.as_object().unwrap().keys().cloned().collect()
}

fn strings(value: &Value) -> BTreeSet<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap().to_owned())
        .collect()
}

fn owned(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

#[test]
fn the_typed_manifest_rules_are_the_vendored_schemas() {
    let plugin = schema("plugin.schema.json");
    assert_eq!(plugin["$id"], SCHEMA_ID);
    assert_eq!(plugin["properties"]["$schema"]["const"], SCHEMA_ID);
    assert_eq!(keys(&plugin["properties"]), owned(&KNOWN_FIELDS));
    assert_eq!(strings(&plugin["required"]), owned(&REQUIRED_FIELDS));
    // The schema refuses an unknown field; the spec (§5.2) and lulu report it
    // and load the plugin. That is the one rule lulu relaxes, on purpose.
    assert_eq!(plugin["additionalProperties"], false);

    let name = &plugin["properties"]["name"];
    assert_eq!(name["minLength"], 1);
    assert_eq!(name["maxLength"], MAX_NAME_LEN);
    assert_eq!(
        name["pattern"],
        r"^(?!.*(?:--|\.\.))[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$"
    );

    let author = &plugin["properties"]["author"];
    assert_eq!(keys(&author["properties"]), owned(&AUTHOR_FIELDS));
    assert_eq!(author["additionalProperties"], false);
    assert_eq!(plugin["properties"]["keywords"]["items"]["type"], "string");
    assert_eq!(
        plugin["properties"]["extensions"]["additionalProperties"]["type"],
        "object"
    );
    for field in [
        "version",
        "description",
        "homepage",
        "repository",
        "license",
    ] {
        assert_eq!(plugin["properties"][field]["type"], "string", "{field}");
    }

    let mcp = schema("mcp.schema.json");
    assert_eq!(mcp["$id"], MCP_SCHEMA_ID);
    assert_eq!(mcp["properties"]["$schema"]["const"], MCP_SCHEMA_ID);
    assert_eq!(strings(&mcp["required"]), owned(&["$schema", "mcpServers"]));
}

/// The name rule written by hand equals the schema's pattern on every string
/// over an alphabet that holds each class the pattern tells apart.
#[test]
fn the_name_rule_equals_the_schemas_pattern_on_every_short_string() {
    // The schema's pattern without its look-ahead, and the look-ahead apart.
    let shape = regex::Regex::new(r"^[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$").unwrap();
    let by_schema = |name: &str| {
        !name.is_empty()
            && name.chars().count() <= 64
            && shape.is_match(name)
            && !name.contains("--")
            && !name.contains("..")
    };
    let alphabet = ['a', '1', '-', '.', 'A', '_'];
    let mut checked = 0_usize;
    let mut frontier = vec![String::new()];
    for _ in 0..6 {
        let mut next = Vec::new();
        for prefix in &frontier {
            for letter in alphabet {
                let name = format!("{prefix}{letter}");
                assert_eq!(valid_name(&name), by_schema(&name), "{name:?}");
                checked += 1;
                next.push(name);
            }
        }
        frontier = next;
    }
    assert!(checked > 50_000);
    for name in [
        "",
        &"a".repeat(64),
        &"a".repeat(65),
        "redact-paths",
        "a.b-c",
        "-a",
        "a-",
        "a--b",
        "a..b",
        "Redact",
        "a b",
    ] {
        assert_eq!(valid_name(name), by_schema(name), "{name:?}");
    }
}

/// What a manifest of the table must come to.
#[derive(Debug)]
enum Want {
    Ok,
    Err(fn(&ManifestError) -> bool),
}

/// The table of manifests: each with its label and what it must come to.
fn manifest_table() -> Vec<(&'static str, Value, Want)> {
    let ok_fields = json!({
        "$schema": SCHEMA_ID, "name": "p", "version": "1.2.3", "description": "d",
        "author": {"name": "n", "email": "e", "url": "u"}, "homepage": "h",
        "repository": "r", "license": "MIT", "keywords": ["a", "b"],
        "extensions": {"dev.lulu": {}, "com.example": {"x": 1}}
    });
    vec![
        ("every field", ok_fields, Want::Ok),
        (
            "minimal",
            json!({"$schema": SCHEMA_ID, "name": "p"}),
            Want::Ok,
        ),
        (
            "not an object",
            json!([1]),
            Want::Err(|manifest_error| matches!(manifest_error, ManifestError::NotObject)),
        ),
        (
            "no $schema",
            json!({"name": "p"}),
            Want::Err(|manifest_error| matches!(manifest_error, ManifestError::MissingSchema)),
        ),
        (
            "another schema version",
            json!({"$schema": "https://agent-plugins.org/schemas/2.0.0/plugin.schema.json", "name": "p"}),
            Want::Err(|manifest_error| matches!(manifest_error, ManifestError::UnknownSchema)),
        ),
        (
            "$schema not a string",
            json!({"$schema": 1, "name": "p"}),
            Want::Err(|manifest_error| matches!(manifest_error, ManifestError::UnknownSchema)),
        ),
        (
            "no name",
            json!({"$schema": SCHEMA_ID}),
            Want::Err(|manifest_error| matches!(manifest_error, ManifestError::MissingName)),
        ),
        (
            "name a number",
            json!({"$schema": SCHEMA_ID, "name": 3}),
            Want::Err(|manifest_error| matches!(manifest_error, ManifestError::NameNotString)),
        ),
        (
            "name with a capital",
            json!({"$schema": SCHEMA_ID, "name": "P"}),
            Want::Err(|manifest_error| matches!(manifest_error, ManifestError::BadName(_))),
        ),
        (
            "name is not the folder",
            json!({"$schema": SCHEMA_ID, "name": "q"}),
            Want::Err(|manifest_error| {
                matches!(manifest_error, ManifestError::NameIsNotFolder { .. })
            }),
        ),
        (
            "version a number",
            json!({"$schema": SCHEMA_ID, "name": "p", "version": 1}),
            Want::Err(|manifest_error| {
                matches!(
                    manifest_error,
                    ManifestError::BadField {
                        field: "version",
                        ..
                    }
                )
            }),
        ),
        (
            "keywords not strings",
            json!({"$schema": SCHEMA_ID, "name": "p", "keywords": [1]}),
            Want::Err(|manifest_error| {
                matches!(
                    manifest_error,
                    ManifestError::BadField {
                        field: "keywords",
                        ..
                    }
                )
            }),
        ),
        (
            "author a string",
            json!({"$schema": SCHEMA_ID, "name": "p", "author": "me"}),
            Want::Err(|manifest_error| {
                matches!(
                    manifest_error,
                    ManifestError::BadField {
                        field: "author",
                        ..
                    }
                )
            }),
        ),
        (
            "author with an unknown field",
            json!({"$schema": SCHEMA_ID, "name": "p", "author": {"handle": "me"}}),
            Want::Err(|manifest_error| {
                matches!(manifest_error, ManifestError::UnknownAuthorField(_))
            }),
        ),
        // Reported and ignored, not refused: the one relaxation of the schema.
        (
            "unknown top-level field",
            json!({"$schema": SCHEMA_ID, "name": "p", "color": "red"}),
            Want::Ok,
        ),
        (
            "extensions a string",
            json!({"$schema": SCHEMA_ID, "name": "p", "extensions": "x"}),
            Want::Ok,
        ),
        (
            "extensions of non-objects",
            json!({"$schema": SCHEMA_ID, "name": "p", "extensions": {"dev.lulu": 1}}),
            Want::Ok,
        ),
    ]
}

#[test]
fn a_table_of_manifests_is_judged_as_the_schema_judges_it() {
    for (label, value, want) in manifest_table() {
        let root = Path::new("/plugins/p");
        let got = Manifest::parse(value.to_string().as_bytes(), root, PathBuf::from("/data/p"));
        match (&got, &want) {
            (Ok(_), Want::Ok) => {}
            (Err(error), Want::Err(check)) => assert!(check(error), "{label}: {error}"),
            _ => panic!("{label}: {got:?} against {want:?}"),
        }
    }
    let parse = |value: Value| {
        Manifest::parse(
            value.to_string().as_bytes(),
            Path::new("/plugins/p"),
            PathBuf::new(),
        )
        .unwrap()
    };
    let relaxed = parse(json!({"$schema": SCHEMA_ID, "name": "p", "color": "red"}));
    assert_eq!(relaxed.unknown_fields, ["color"]);
    let ignored = parse(json!({"$schema": SCHEMA_ID, "name": "p", "extensions": {"dev.lulu": 1}}));
    assert!(ignored.extensions_ignored && ignored.extensions.is_empty());
    let kept = parse(
        json!({"$schema": SCHEMA_ID, "name": "p", "extensions": {"com.a": {}, "dev.lulu": {}}}),
    );
    assert_eq!(kept.foreign_namespaces(), ["com.a"]);
    assert_eq!(kept.plugin_root(), Path::new("/plugins/p"));
}

#[test]
fn a_namespace_is_a_reverse_domain() {
    for yes in ["com.example.other", "dev.lulu", "io.github-x.y"] {
        assert!(is_namespace_like(yes), "{yes}");
    }
    for no in [
        "skills",
        "node_modules",
        "a..b",
        ".hidden",
        "a.",
        "Com.Example",
        "dev lulu",
    ] {
        assert!(!is_namespace_like(no), "{no}");
    }
}

// ---------------------------------------------------------------------------
// The matcher
// ---------------------------------------------------------------------------

#[test]
fn a_matcher_table_pins_the_three_forms() {
    let table = [
        ("*", "anything", true),
        ("", "anything", true),
        ("  ", "anything", true),
        ("bash", "bash", true),
        ("bash", "bashful", false),
        ("bash", "rebash", false),
        ("write|edit", "edit", true),
        ("write|edit", "read", false),
        ("write, edit", "edit", true),
        ("write, edit", "write", true),
        ("write, edit", "bash", false),
        ("write,edit|read", "read", true),
        ("^(write|edit)$", "write", true),
        ("^(write|edit)$", "rewrite", false),
        // Anything else is unanchored.
        ("(write|edit)", "rewrite", true),
        ("mcp__jira__.*", "mcp__jira__search", true),
        ("mcp__jira__.*", "mcp__github__search", false),
        ("mcp_jira/.*", "mcp_jira/lookup", true),
        ("mcp_jira/.*", "mcp_github/lookup", false),
    ];
    for (source, tool, expected) in table {
        let matcher = Matcher::compile(source).unwrap();
        assert_eq!(matcher.matches(tool), expected, "{source:?} on {tool:?}");
        assert_eq!(matcher.source(), source);
    }
    let error = Matcher::compile("(write").unwrap_err().to_string();
    assert!(error.contains("not a pattern"), "{error}");
    assert!(Matcher::compile("a{9999999999}").is_err());
}
