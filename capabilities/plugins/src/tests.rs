#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use capabilities_core::plugin_wire::HookPoint;
use capabilities_core::{Capability, CapabilityContext, CapabilityResources, Lifecycle};
use config::StorageDirs;
use serde_json::{json, Value};
use tempfile::TempDir;

use crate::hooks::{parse_hooks, HookMode, MAX_TIMEOUT};
use crate::manifest::{
    is_namespace_like, valid_name, AUTHOR_FIELDS, KNOWN_FIELDS, LULU_NAMESPACE, MAX_NAME_LEN,
    MCP_SCHEMA_ID, REQUIRED_FIELDS, SCHEMA_ID,
};
use crate::{
    content_hash, discover, state_of, status_rows, Component, Found, Manifest, ManifestError,
    Matcher, Outcome, Plugin, PluginState, PluginsCapability, PluginsConfigExt as _, Roots, Rung,
    Scope,
};

// ---------------------------------------------------------------------------
// Fixtures: a Lulu home and a workspace in temp dirs, built from Rust.
// ---------------------------------------------------------------------------

struct Fx {
    home: TempDir,
    workspace: TempDir,
}

impl Fx {
    fn new() -> Self {
        Self {
            home: TempDir::new().unwrap(),
            workspace: TempDir::new().unwrap(),
        }
    }

    fn dirs(&self) -> StorageDirs {
        StorageDirs::at(self.home.path())
    }

    fn roots(&self) -> Roots {
        Roots::in_storage(&self.dirs(), &[self.workspace.path().to_path_buf()])
    }

    fn discover(&self) -> Vec<Found> {
        discover(&self.roots())
    }

    fn dir(&self, scope: Scope, name: &str) -> PathBuf {
        match scope {
            Scope::Global => self.home.path().join("plugins").join(name),
            Scope::Project => self.workspace.path().join(".lulu/plugins").join(name),
        }
    }

    /// A plugin folder holding only a valid manifest.
    fn plugin(&self, scope: Scope, name: &str) -> PathBuf {
        let dir = self.dir(scope, name);
        write(&dir, "plugin.json", &manifest_text(name));
        dir
    }

    /// A plugin with a skills folder, an `mcp.json` and two hooks: a gate and
    /// an `async` `after_turn`.
    fn full_plugin(&self, scope: Scope, name: &str) -> PathBuf {
        let dir = self.plugin(scope, name);
        std::fs::create_dir_all(dir.join("skills/one")).unwrap();
        write(
            &dir,
            "skills/one/SKILL.md",
            "---\nname: one\ndescription: one\n---\nbody\n",
        );
        write(&dir, "mcp.json", &mcp_text());
        write_hooks(&dir, GATE, LOG);
        dir
    }

    fn capability(&self) -> PluginsCapability {
        let cap = PluginsCapability::with_storage(self.dirs()).without_sandbox();
        cap.bind_resources(
            &CapabilityResources::new(None)
                .with_workspace_dirs(vec![self.workspace.path().to_path_buf()]),
        );
        cap
    }
}

const GATE: &str = r#"{"command":["./dev.lulu/gate"],"matcher":"bash|write"}"#;
const LOG: &str = r#"{"command":["./dev.lulu/log"],"async":true}"#;

fn manifest_text(name: &str) -> String {
    json!({ "$schema": SCHEMA_ID, "name": name }).to_string()
}

fn mcp_text() -> String {
    json!({ "$schema": MCP_SCHEMA_ID, "mcpServers": {} }).to_string()
}

fn write(dir: &Path, relative: &str, text: &str) {
    let path = dir.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// `dev.lulu/hooks.json` with a `before_tool` and an `after_turn` entry.
fn write_hooks(dir: &Path, before_tool: &str, after_turn: &str) {
    write(
        dir,
        "dev.lulu/hooks.json",
        &format!(
            r#"{{"protocol":1,"hooks":{{"before_tool":{before_tool},"after_turn":{after_turn}}}}}"#
        ),
    );
}

fn get<'a>(found: &'a [Found], scope: Scope, name: &str) -> &'a Found {
    found
        .iter()
        .find(|entry| entry.scope == scope && entry.name == name)
        .unwrap_or_else(|| panic!("no {scope:?} plugin {name}: {:?}", names(found)))
}

fn names(found: &[Found]) -> Vec<(Scope, &str)> {
    found
        .iter()
        .map(|entry| (entry.scope, entry.name.as_str()))
        .collect()
}

fn loaded<'a>(found: &'a [Found], scope: Scope, name: &str) -> &'a Plugin {
    let entry = get(found, scope, name);
    match &entry.outcome {
        Outcome::Loaded(plugin) => plugin,
        other => panic!("{name} did not load: {other:?}"),
    }
}

fn rejection<'a>(found: &'a [Found], scope: Scope, name: &str) -> &'a str {
    match &get(found, scope, name).outcome {
        Outcome::Rejected(rejection) => &rejection.reason,
        other => panic!("{name} was not rejected: {other:?}"),
    }
}

fn plugin_state(found: &Found) -> PluginState {
    state_of(found, &HashSet::new(), &HashMap::new())
}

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

#[test]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn a_table_of_manifests_is_judged_as_the_schema_judges_it() {
    #[derive(Debug)]
    enum Want {
        Ok,
        Err(fn(&ManifestError) -> bool),
    }
    let ok_fields = json!({
        "$schema": SCHEMA_ID, "name": "p", "version": "1.2.3", "description": "d",
        "author": {"name": "n", "email": "e", "url": "u"}, "homepage": "h",
        "repository": "r", "license": "MIT", "keywords": ["a", "b"],
        "extensions": {"dev.lulu": {}, "com.example": {"x": 1}}
    });
    let table: Vec<(&str, Value, Want)> = vec![
        ("every field", ok_fields, Want::Ok),
        (
            "minimal",
            json!({"$schema": SCHEMA_ID, "name": "p"}),
            Want::Ok,
        ),
        (
            "not an object",
            json!([1]),
            Want::Err(|e| matches!(e, ManifestError::NotObject)),
        ),
        (
            "no $schema",
            json!({"name": "p"}),
            Want::Err(|e| matches!(e, ManifestError::MissingSchema)),
        ),
        (
            "another schema version",
            json!({"$schema": "https://agent-plugins.org/schemas/2.0.0/plugin.schema.json", "name": "p"}),
            Want::Err(|e| matches!(e, ManifestError::UnknownSchema)),
        ),
        (
            "$schema not a string",
            json!({"$schema": 1, "name": "p"}),
            Want::Err(|e| matches!(e, ManifestError::UnknownSchema)),
        ),
        (
            "no name",
            json!({"$schema": SCHEMA_ID}),
            Want::Err(|e| matches!(e, ManifestError::MissingName)),
        ),
        (
            "name a number",
            json!({"$schema": SCHEMA_ID, "name": 3}),
            Want::Err(|e| matches!(e, ManifestError::NameNotString)),
        ),
        (
            "name with a capital",
            json!({"$schema": SCHEMA_ID, "name": "P"}),
            Want::Err(|e| matches!(e, ManifestError::BadName(_))),
        ),
        (
            "name is not the folder",
            json!({"$schema": SCHEMA_ID, "name": "q"}),
            Want::Err(|e| matches!(e, ManifestError::NameIsNotFolder { .. })),
        ),
        (
            "version a number",
            json!({"$schema": SCHEMA_ID, "name": "p", "version": 1}),
            Want::Err(|e| {
                matches!(
                    e,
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
            Want::Err(|e| {
                matches!(
                    e,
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
            Want::Err(|e| {
                matches!(
                    e,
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
            Want::Err(|e| matches!(e, ManifestError::UnknownAuthorField(_))),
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
    ];
    for (label, value, want) in table {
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
    let error = Matcher::compile("(write").unwrap_err();
    assert!(error.contains("not a pattern"), "{error}");
    assert!(Matcher::compile("a{9999999999}").is_err());
}

// ---------------------------------------------------------------------------
// The failure ladder: one fixture per rung, the valid siblings loaded.
// ---------------------------------------------------------------------------

/// What a case must show.
enum Expect {
    /// The plugin is refused whole, and the reason holds the text.
    Rejected(&'static str),
    /// The plugin loads with one finding on this rung, about this component.
    Finding(Rung, Component, &'static str),
    /// The plugin loads and nothing is reported.
    Clean,
}

/// Which of a full plugin's parts must still be there.
#[derive(Clone, Copy)]
struct Keeps {
    skills: bool,
    mcp: bool,
    gate: bool,
    log: bool,
}

const ALL: Keeps = Keeps {
    skills: true,
    mcp: true,
    gate: true,
    log: true,
};

struct Case {
    label: &'static str,
    mutate: fn(&Path),
    expect: Expect,
    keeps: Keeps,
}

fn replace_manifest(dir: &Path, value: &Value) {
    write(dir, "plugin.json", &value.to_string());
}

#[cfg(unix)]
fn outside_folder() -> &'static Path {
    static OUTSIDE: std::sync::OnceLock<TempDir> = std::sync::OnceLock::new();
    OUTSIDE
        .get_or_init(|| {
            let outside = TempDir::new().unwrap();
            std::fs::create_dir_all(outside.path().join("elsewhere")).unwrap();
            std::fs::write(outside.path().join("elsewhere.json"), mcp_text()).unwrap();
            outside
        })
        .path()
}

fn symlink(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(not(unix))]
    let _ = (target, link);
}

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn cases() -> Vec<Case> {
    let none = Keeps {
        skills: false,
        mcp: false,
        gate: false,
        log: false,
    };
    let mut cases = vec![
        // --- Rejected -------------------------------------------------------
        Case {
            label: "no manifest",
            mutate: |dir| std::fs::remove_file(dir.join("plugin.json")).unwrap(),
            expect: Expect::Rejected("no plugin.json"),
            keeps: none,
        },
        Case {
            label: "unparseable manifest",
            mutate: |dir| write(dir, "plugin.json", "{ not json"),
            expect: Expect::Rejected("not valid JSON"),
            keeps: none,
        },
        Case {
            label: "unrecognised $schema",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": "https://agent-plugins.org/schemas/2.0.0/plugin.schema.json", "name": "subject"}),
                );
            },
            expect: Expect::Rejected("$schema"),
            keeps: none,
        },
        Case {
            label: "missing $schema",
            mutate: |dir| replace_manifest(dir, &json!({"name": "subject"})),
            expect: Expect::Rejected("no $schema"),
            keeps: none,
        },
        Case {
            label: "invalid name",
            mutate: |dir| replace_manifest(dir, &json!({"$schema": SCHEMA_ID, "name": "Subject"})),
            expect: Expect::Rejected("name rule"),
            keeps: none,
        },
        Case {
            label: "name that is not the folder",
            mutate: |dir| replace_manifest(dir, &json!({"$schema": SCHEMA_ID, "name": "other"})),
            expect: Expect::Rejected("is not the folder name"),
            keeps: none,
        },
        Case {
            label: "another schema violation",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "version": 2}),
                );
            },
            expect: Expect::Rejected("version must be a string"),
            keeps: none,
        },
        Case {
            label: "hooks declared in both places",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {
                        "dev.lulu": {"hooks": {"protocol": 1, "hooks": {}}}}}),
                );
            },
            expect: Expect::Rejected("both"),
            keeps: none,
        },
        // --- Reported and ignored ------------------------------------------
        Case {
            label: "unknown top-level field",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "color": "red"}),
                );
            },
            expect: Expect::Finding(Rung::Reported, Component::Manifest, "color"),
            keeps: ALL,
        },
        Case {
            label: "extensions that is not an object",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": 4}),
                );
            },
            expect: Expect::Finding(Rung::Reported, Component::Manifest, "extensions"),
            keeps: ALL,
        },
        Case {
            label: "extensions that is not an object of objects",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {"com.a": "x"}}),
                );
            },
            expect: Expect::Finding(Rung::Reported, Component::Manifest, "extensions"),
            keeps: ALL,
        },
        Case {
            label: "a foreign namespace entry",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {"com.other": {"a": 1}}}),
                );
            },
            expect: Expect::Finding(Rung::Reported, Component::Namespace, "com.other"),
            keeps: ALL,
        },
        Case {
            label: "a foreign namespace folder",
            mutate: |dir| write(dir, "org.other/file", "x"),
            expect: Expect::Finding(Rung::Reported, Component::Namespace, "org.other"),
            keeps: ALL,
        },
        // --- One component type invalid ------------------------------------
        Case {
            label: "skills is a file",
            mutate: |dir| {
                std::fs::remove_dir_all(dir.join("skills")).unwrap();
                write(dir, "skills", "not a folder");
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Skills, "not a folder"),
            keeps: Keeps {
                skills: false,
                ..ALL
            },
        },
        Case {
            label: "mcp.json is a folder",
            mutate: |dir| {
                std::fs::remove_file(dir.join("mcp.json")).unwrap();
                std::fs::create_dir(dir.join("mcp.json")).unwrap();
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "not a file"),
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "mcp.json of another spec version",
            mutate: |dir| {
                write(
                    dir,
                    "mcp.json",
                    r#"{"$schema":"https://agent-plugins.org/schemas/2.0.0/mcp.schema.json","mcpServers":{}}"#,
                );
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "MCP is off"),
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "mcp.json that is not JSON",
            mutate: |dir| write(dir, "mcp.json", "["),
            expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "not valid JSON"),
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "mcp.json with a field the schema does not allow",
            mutate: |dir| {
                write(
                    dir,
                    "mcp.json",
                    &json!({"$schema": MCP_SCHEMA_ID, "mcpServers": {}, "servers": {}}).to_string(),
                );
            },
            expect: Expect::Finding(
                Rung::TypeInvalid,
                Component::Mcp,
                "does not allow (servers)",
            ),
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "extensions ignored whole while it holds dev.lulu",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {
                        "dev.lulu": {}, "com.a": "not an object"}}),
                );
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "cannot be read"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "hooks.json that does not parse",
            mutate: |dir| write(dir, "dev.lulu/hooks.json", "{ nope"),
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "not valid JSON"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "hooks.json of another protocol",
            mutate: |dir| write(dir, "dev.lulu/hooks.json", r#"{"protocol":2,"hooks":{}}"#),
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "protocol 2"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "hooks.json naming an unknown hook point",
            mutate: |dir| {
                write(
                    dir,
                    "dev.lulu/hooks.json",
                    r#"{"protocol":1,"hooks":{"before_tool_interactive":{"command":["x"]},"after_turn":{"command":["y"]}}}"#,
                );
            },
            expect: Expect::Finding(
                Rung::TypeInvalid,
                Component::Hooks,
                "before_tool_interactive",
            ),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "dev.lulu is a file",
            mutate: |dir| {
                std::fs::remove_dir_all(dir.join("dev.lulu")).unwrap();
                write(dir, "dev.lulu", "x");
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "not a folder"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
    ];
    // A fixed location that is a link invalidates its type, wherever it
    // points.
    #[cfg(unix)]
    {
        cases.push(Case {
            label: "skills resolving outside the plugin",
            mutate: |dir| {
                std::fs::remove_dir_all(dir.join("skills")).unwrap();
                symlink(&outside_folder().join("elsewhere"), &dir.join("skills"));
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Skills, "symbolic link"),
            keeps: Keeps {
                skills: false,
                ..ALL
            },
        });
        cases.push(Case {
            label: "mcp.json resolving outside the plugin",
            mutate: |dir| {
                std::fs::remove_file(dir.join("mcp.json")).unwrap();
                symlink(
                    &outside_folder().join("elsewhere.json"),
                    &dir.join("mcp.json"),
                );
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "symbolic link"),
            keeps: Keeps { mcp: false, ..ALL },
        });
        cases.push(Case {
            label: "hooks.json resolving outside the plugin",
            mutate: |dir| {
                std::fs::remove_file(dir.join("dev.lulu/hooks.json")).unwrap();
                symlink(
                    &outside_folder().join("elsewhere.json"),
                    &dir.join("dev.lulu/hooks.json"),
                );
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "symbolic link"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        });
        cases.push(Case {
            label: "manifest resolving outside the plugin",
            mutate: |dir| {
                std::fs::remove_file(dir.join("plugin.json")).unwrap();
                let outside = outside_folder().join("manifest-subject.json");
                std::fs::write(&outside, manifest_text("subject")).unwrap();
                symlink(&outside, &dir.join("plugin.json"));
            },
            expect: Expect::Rejected("plugin.json"),
            keeps: none,
        });
    }
    // A link that stays inside the plugin is refused too: lulu follows no
    // link in a plugin (stricter than §4.1, and said on the spec page).
    #[cfg(unix)]
    cases.extend([
        Case {
            label: "skills linked to a folder inside the plugin",
            mutate: |dir| {
                std::fs::rename(dir.join("skills"), dir.join("real-skills")).unwrap();
                symlink(&dir.join("real-skills"), &dir.join("skills"));
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Skills, "symbolic link"),
            keeps: Keeps {
                skills: false,
                ..ALL
            },
        },
        Case {
            label: "mcp.json linked to a file inside the plugin",
            mutate: |dir| {
                std::fs::rename(dir.join("mcp.json"), dir.join("real-mcp.json")).unwrap();
                symlink(&dir.join("real-mcp.json"), &dir.join("mcp.json"));
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "symbolic link"),
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "hooks.json linked to a file inside the plugin",
            mutate: |dir| {
                std::fs::rename(
                    dir.join("dev.lulu/hooks.json"),
                    dir.join("dev.lulu/real-hooks.json"),
                )
                .unwrap();
                symlink(
                    &dir.join("dev.lulu/real-hooks.json"),
                    &dir.join("dev.lulu/hooks.json"),
                );
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "symbolic link"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "dev.lulu linked to a folder inside the plugin",
            mutate: |dir| {
                std::fs::rename(dir.join("dev.lulu"), dir.join("real-dev")).unwrap();
                symlink(&dir.join("real-dev"), &dir.join("dev.lulu"));
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "symbolic link"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
    ]);
    cases.extend([
        // --- One gate fails closed -----------------------------------------
        Case {
            label: "a gate in mode server, which does not run",
            mutate: |dir| write_hooks(dir, r#"{"command":["./dev.lulu/gate"],"mode":"server"}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "before_tool: mode server"),
            // Listed, never run.
            keeps: ALL,
        },
        Case {
            label: "a gate with a bad matcher",
            mutate: |dir| write_hooks(dir, r#"{"command":["./dev.lulu/gate"],"matcher":"(write"}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "before_tool: matcher"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "async on a gate",
            mutate: |dir| write_hooks(dir, r#"{"command":["./dev.lulu/gate"],"async":true}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "async is not allowed"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "a gate whose command is a shell string",
            mutate: |dir| write_hooks(dir, r#"{"command":"./dev.lulu/gate --strict"}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "shell string"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "a gate whose command holds a space",
            mutate: |dir| write_hooks(dir, r#"{"command":["./dev.lulu/gate --strict"]}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "shell string"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "a gate with an unknown field",
            mutate: |dir| write_hooks(dir, r#"{"command":["./dev.lulu/gate"],"tools":"bash"}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "unknown field"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "a gate whose command climbs out of the folder by name",
            mutate: |dir| write_hooks(dir, r#"{"command":["../gate"]}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "neither a bare name"),
            keeps: Keeps { gate: false, ..ALL },
        },
        // --- One item skipped ------------------------------------------------
        Case {
            label: "an observer in mode server, which does not run",
            mutate: |dir| write_hooks(dir, GATE, r#"{"command":["./dev.lulu/log"],"mode":"server"}"#),
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "after_turn: mode server"),
            keeps: ALL,
        },
        Case {
            label: "async where the hook does not take it",
            mutate: |dir| {
                write(
                    dir,
                    "dev.lulu/hooks.json",
                    &format!(
                        r#"{{"protocol":1,"hooks":{{"before_tool":{GATE},"after_turn":{LOG},"before_finish":{{"command":["./dev.lulu/f"],"async":true}}}}}}"#
                    ),
                );
            },
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "before_finish: async"),
            keeps: ALL,
        },
        Case {
            label: "a matcher on before_finish",
            mutate: |dir| {
                write(
                    dir,
                    "dev.lulu/hooks.json",
                    &format!(
                        r#"{{"protocol":1,"hooks":{{"before_tool":{GATE},"after_turn":{LOG},"before_finish":{{"command":["./dev.lulu/f"],"matcher":"x"}}}}}}"#
                    ),
                );
            },
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "matcher is for tool hooks"),
            keeps: ALL,
        },
        Case {
            label: "a bad command on an observer",
            mutate: |dir| write_hooks(dir, GATE, r#"{"command":[]}"#),
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "after_turn: command is empty"),
            keeps: Keeps { log: false, ..ALL },
        },
        Case {
            label: "an unknown field on after_tool",
            mutate: |dir| {
                write(
                    dir,
                    "dev.lulu/hooks.json",
                    &format!(
                        r#"{{"protocol":1,"hooks":{{"before_tool":{GATE},"after_turn":{LOG},"after_tool":{{"command":["./dev.lulu/t"],"retries":3}}}}}}"#
                    ),
                );
            },
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "after_tool: unknown field"),
            keeps: ALL,
        },
        Case {
            label: "a status message that is too long",
            mutate: |dir| {
                write_hooks(
                    dir,
                    GATE,
                    &format!(r#"{{"command":["./dev.lulu/log"],"status_message":"{}"}}"#, "x".repeat(61)),
                );
            },
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "status_message"),
            keeps: Keeps { log: false, ..ALL },
        },
        // --- Not an error ------------------------------------------------------
        Case {
            label: "no skills folder",
            mutate: |dir| std::fs::remove_dir_all(dir.join("skills")).unwrap(),
            expect: Expect::Clean,
            keeps: Keeps { skills: false, ..ALL },
        },
        Case {
            label: "no mcp.json",
            mutate: |dir| std::fs::remove_file(dir.join("mcp.json")).unwrap(),
            expect: Expect::Clean,
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "no dev.lulu folder",
            mutate: |dir| std::fs::remove_dir_all(dir.join("dev.lulu")).unwrap(),
            expect: Expect::Clean,
            keeps: Keeps { gate: false, log: false, ..ALL },
        },
        Case {
            label: "a command that does not exist on disk",
            mutate: |dir| write_hooks(dir, r#"{"command":["./dev.lulu/not-there"]}"#, LOG),
            expect: Expect::Clean,
            keeps: ALL,
        },
    ]);
    cases
}

#[test]
fn every_rung_of_the_failure_ladder_loads_the_valid_siblings() {
    for case in cases() {
        let fx = Fx::new();
        fx.full_plugin(Scope::Global, "sibling");
        let dir = fx.full_plugin(Scope::Global, "subject");
        (case.mutate)(&dir);
        let found = fx.discover();

        // The sibling plugin is untouched by whatever the subject did.
        let sibling = loaded(&found, Scope::Global, "sibling");
        assert!(
            sibling.findings.is_empty(),
            "{}: {:?}",
            case.label,
            sibling.findings
        );
        assert!(
            sibling.skills_dir.is_some() && sibling.mcp_file.is_some() && sibling.hook_count() == 2,
            "{}: the sibling plugin did not load whole",
            case.label
        );

        match case.expect {
            Expect::Rejected(text) => {
                let reason = rejection(&found, Scope::Global, "subject");
                assert!(reason.contains(text), "{}: {reason}", case.label);
            }
            Expect::Finding(rung, component, text) => {
                let plugin = loaded(&found, Scope::Global, "subject");
                let hits: Vec<_> = plugin
                    .findings
                    .iter()
                    .filter(|finding| {
                        finding.rung == rung
                            && finding.component == component
                            && finding.message.contains(text)
                    })
                    .collect();
                assert_eq!(hits.len(), 1, "{}: {:?}", case.label, plugin.findings);
                assert_siblings(&case, plugin);
            }
            Expect::Clean => {
                let plugin = loaded(&found, Scope::Global, "subject");
                assert!(
                    plugin.findings.is_empty(),
                    "{}: {:?}",
                    case.label,
                    plugin.findings
                );
                assert_siblings(&case, plugin);
            }
        }
    }
}

/// Every part of the plugin the case does not break is still there.
fn assert_siblings(case: &Case, plugin: &Plugin) {
    let label = case.label;
    assert_eq!(
        plugin.skills_dir.is_some(),
        case.keeps.skills,
        "{label}: skills"
    );
    assert_eq!(plugin.mcp_file.is_some(), case.keeps.mcp, "{label}: mcp");
    assert_eq!(
        plugin.hooks.entries.contains_key(&HookPoint::BeforeTool),
        case.keeps.gate,
        "{label}: before_tool"
    );
    assert_eq!(
        plugin.hooks.entries.contains_key(&HookPoint::AfterTurn),
        case.keeps.log,
        "{label}: after_turn"
    );
}

#[test]
fn a_refused_gate_denies_its_phase_and_no_other() {
    let fx = Fx::new();
    let dir = fx.full_plugin(Scope::Global, "subject");
    write(
        &dir,
        "dev.lulu/hooks.json",
        &format!(
            r#"{{"protocol":1,"hooks":{{"before_tool":{{"command":["./g"],"matcher":"(x"}},"before_tool_egress":{GATE},"after_turn":{LOG}}}}}"#
        ),
    );
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "subject");
    let reason = plugin
        .gate_refusal(HookPoint::BeforeTool)
        .expect("before_tool is refused");
    assert!(
        reason.contains("subject") && reason.contains("matcher"),
        "{reason}"
    );
    assert!(reason.contains("denies every call"), "{reason}");
    assert_eq!(plugin.gate_refusal(HookPoint::BeforeToolEgress), None);
    assert_eq!(plugin.gate_refusal(HookPoint::AfterTool), None);
    assert!(plugin
        .hooks
        .entries
        .contains_key(&HookPoint::BeforeToolEgress));
    assert!(plugin.hooks.entries.contains_key(&HookPoint::AfterTurn));
    assert!(!plugin.hooks.entries.contains_key(&HookPoint::BeforeTool));
}

#[test]
fn a_refused_hooks_file_denies_both_gate_phases() {
    let fx = Fx::new();
    let dir = fx.full_plugin(Scope::Global, "subject");
    write(&dir, "dev.lulu/hooks.json", "garbage");
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "subject");
    for phase in [HookPoint::BeforeTool, HookPoint::BeforeToolEgress] {
        let reason = plugin.gate_refusal(phase).expect("both phases are refused");
        assert!(
            reason.contains("subject") && reason.contains("hooks declaration"),
            "{reason}"
        );
    }
    assert_eq!(plugin.hook_count(), 0);
}

#[test]
fn a_refused_inline_declaration_denies_both_gate_phases() {
    let fx = Fx::new();
    let dir = fx.dir(Scope::Global, "subject");
    write(
        &dir,
        "plugin.json",
        &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {
            "dev.lulu": {"hooks": {"protocol": 9, "hooks": {}}}}})
        .to_string(),
    );
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "subject");
    assert!(
        plugin.gate_refusals.before_tool.is_some()
            && plugin.gate_refusals.before_tool_egress.is_some()
    );
    assert_eq!(plugin.findings_on(Rung::TypeInvalid).count(), 1);
}

// ---------------------------------------------------------------------------
// Hooks
// ---------------------------------------------------------------------------

#[test]
fn hooks_declared_inline_load_as_hooks_declared_in_the_file() {
    let fx = Fx::new();
    let dir = fx.dir(Scope::Global, "inline");
    write(
        &dir,
        "plugin.json",
        &json!({"$schema": SCHEMA_ID, "name": "inline", "extensions": {"dev.lulu": {"hooks": {
        "protocol": 1,
        "hooks": {
            "before_tool": {"command": ["./dev.lulu/gate", "--strict"], "matcher": "mcp__jira__.*",
                           "timeout_ms": 250, "status_message": "Checking the call"},
            "session_end": {"command": ["cleanup"], "async": true},
            "before_finish": {"command": ["./f"], "mode": "server"}
        }}}}})
        .to_string(),
    );
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "inline");
    // The one finding: the `mode: server` hook is listed as not supported.
    assert_eq!(plugin.findings.len(), 1, "{:?}", plugin.findings);
    assert_eq!(plugin.findings[0].rung, Rung::Skipped);
    assert!(plugin.findings[0].message.contains("not supported yet"));
    assert!(!plugin.gate_refusals.any());
    let gate = &plugin.hooks.entries[&HookPoint::BeforeTool];
    assert_eq!(gate.command, ["./dev.lulu/gate", "--strict"]);
    assert_eq!(gate.timeout, std::time::Duration::from_millis(250));
    assert!(gate.timeout_given);
    assert!(gate.asks_about("mcp__jira__search") && !gate.asks_about("bash"));
    assert_eq!(gate.status_message.as_deref(), Some("Checking the call"));
    let end = &plugin.hooks.entries[&HookPoint::SessionEnd];
    assert!(end.is_async && end.runs() && end.asks_about("anything"));
    // The default timeout is the hook point's.
    assert_eq!(end.timeout, HookPoint::SessionEnd.default_timeout());
    assert!(!end.timeout_given);
    // A `mode: server` hook loads and does not run.
    let server = &plugin.hooks.entries[&HookPoint::BeforeFinish];
    assert_eq!(server.mode, HookMode::Server);
    assert!(!server.runs());
    assert_eq!(plugin.hook_count(), 3);
}

#[test]
fn a_command_that_climbs_out_of_the_folder_loads_and_is_marked() {
    let value = json!({"protocol": 1, "hooks": {
        "before_turn": {"command": ["./../outside"]},
        "before_request": {"command": ["./a/../b"]},
        "after_turn": {"command": ["./a/../../c"]}
    }});
    let hooks = parse_hooks(&value).unwrap();
    assert!(hooks.refused.is_empty(), "{:?}", hooks.refused);
    assert!(hooks.entries[&HookPoint::BeforeTurn].command_outside_root);
    assert!(!hooks.entries[&HookPoint::BeforeRequest].command_outside_root);
    assert!(hooks.entries[&HookPoint::AfterTurn].command_outside_root);
    // Each one that climbs is noted for the row, and only those.
    let noted: Vec<HookPoint> = hooks.noted.iter().map(|note| note.point).collect();
    assert_eq!(noted, [HookPoint::BeforeTurn, HookPoint::AfterTurn]);
    assert!(hooks.noted[0].message.contains("leaves the plugin folder"));
}

#[test]
fn a_timeout_above_thirty_seconds_loads_as_thirty_and_the_row_says_so() {
    let fx = Fx::new();
    let dir = fx.dir(Scope::Global, "slow");
    write(&dir, "plugin.json", &manifest_text("slow"));
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({"protocol": 1, "hooks": {
            "before_tool": {"command": ["./dev.lulu/gate"], "timeout_ms": 600_000},
            "after_turn": {"command": ["./dev.lulu/log"], "timeout_ms": 30_000},
            "before_turn": {"command": ["./../outside"]}
        }})
        .to_string(),
    );
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "slow");
    let gate = &plugin.hooks.entries[&HookPoint::BeforeTool];
    assert_eq!(gate.timeout, MAX_TIMEOUT);
    assert!(gate.timeout_given);
    // Exactly the limit is not clamped, and not reported.
    assert_eq!(
        plugin.hooks.entries[&HookPoint::AfterTurn].timeout,
        MAX_TIMEOUT
    );
    // The gate still loads and runs: a clamp is not a refusal.
    assert!(!plugin.gate_refusals.any());
    let reported: Vec<&str> = plugin
        .findings_on(Rung::Reported)
        .filter(|finding| finding.component == Component::Hooks)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(reported.len(), 2, "{reported:?}");
    assert!(reported
        .iter()
        .any(|message| message.starts_with("before_tool: ")
            && message.contains("600000")
            && message.contains("30000")));
    assert!(reported
        .iter()
        .any(|message| message.starts_with("before_turn: ")
            && message.contains("leaves the plugin folder")));
}

#[test]
fn the_hooks_declaration_is_judged_by_the_spec_page() {
    // (declaration, is it invalid whole?)
    let table = [
        (json!({"protocol": 1}), false),
        (json!({"protocol": 1, "hooks": {}}), false),
        (json!({"hooks": {}}), true),
        (json!({"protocol": "1", "hooks": {}}), true),
        (json!({"protocol": 1, "hooks": [], }), true),
        (json!({"protocol": 1, "hooks": {}, "extra": 1}), true),
        (
            json!({"protocol": 1, "hooks": {"before_tool_interactive": {"command": ["x"]}}}),
            true,
        ),
        (json!([1]), true),
    ];
    for (declaration, invalid) in table {
        assert_eq!(parse_hooks(&declaration).is_err(), invalid, "{declaration}");
    }
    // An entry that is not an object is refused, and does not stop its siblings.
    let hooks = parse_hooks(
        &json!({"protocol": 1, "hooks": {"before_turn": 3, "after_turn": {"command": ["x"]}}}),
    )
    .unwrap();
    assert_eq!(hooks.refused.len(), 1);
    assert!(hooks.entries.contains_key(&HookPoint::AfterTurn));
    // Every command shape the loader refuses, and the ones it takes.
    for (command, ok) in [
        (json!(["gate"]), true),
        (json!(["./dev.lulu/gate", "a b", "--x"]), true),
        (json!(["python3", "./dev.lulu/gate.py"]), true),
        (json!([]), false),
        (json!([""]), false),
        (json!(["./"]), false),
        (json!(["/usr/bin/gate"]), false),
        (json!(["dev.lulu/gate"]), false),
        (json!(["../gate"]), false),
        (json!([".."]), false),
        (json!(["a\\b"]), false),
        (json!(["gate\n"]), false),
        (json!([1]), false),
        (json!("gate"), false),
        (json!(null), false),
    ] {
        let hooks =
            parse_hooks(&json!({"protocol": 1, "hooks": {"after_turn": {"command": command}}}))
                .unwrap();
        assert_eq!(
            hooks.entries.contains_key(&HookPoint::AfterTurn),
            ok,
            "{command}"
        );
        assert_eq!(hooks.refused.is_empty(), ok, "{command}");
    }
    // Timeout zero is not a timeout; async on every point.
    let hooks = parse_hooks(
        &json!({"protocol": 1, "hooks": {"after_turn": {"command": ["x"], "timeout_ms": 0}}}),
    )
    .unwrap();
    assert_eq!(hooks.refused.len(), 1);
    for point in HookPoint::ALL {
        let hooks = parse_hooks(
            &json!({"protocol": 1, "hooks": {point.as_str(): {"command": ["x"], "async": true}}}),
        )
        .unwrap();
        assert_eq!(
            hooks.entries.contains_key(&point),
            point.allows_async(),
            "{point:?}"
        );
        let hooks = parse_hooks(
            &json!({"protocol": 1, "hooks": {point.as_str(): {"command": ["x"], "matcher": "a"}}}),
        )
        .unwrap();
        assert_eq!(
            hooks.entries.contains_key(&point),
            point.is_tool_hook(),
            "{point:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

#[test]
fn plugins_are_listed_global_before_project_and_by_name() {
    let fx = Fx::new();
    fx.plugin(Scope::Global, "zeta");
    fx.plugin(Scope::Global, "alpha");
    fx.plugin(Scope::Project, "beta");
    // Not plugins: hidden, a file, and the data folder.
    std::fs::create_dir_all(fx.dir(Scope::Global, ".hidden")).unwrap();
    write(&fx.home.path().join("plugins"), "stray.txt", "x");
    std::fs::create_dir_all(fx.home.path().join("plugins/data/alpha")).unwrap();
    let found = fx.discover();
    assert_eq!(
        names(&found),
        [
            (Scope::Global, "alpha"),
            (Scope::Global, "zeta"),
            (Scope::Project, "beta")
        ]
    );
}

#[test]
fn a_global_plugin_wins_a_name_clash_and_the_project_one_is_shadowed() {
    let fx = Fx::new();
    fx.plugin(Scope::Global, "same");
    // The project's folder is not even read: it holds nothing valid.
    write(&fx.dir(Scope::Project, "same"), "plugin.json", "garbage");
    let found = fx.discover();
    assert!(matches!(
        get(&found, Scope::Global, "same").outcome,
        Outcome::Loaded(_)
    ));
    let shadow = get(&found, Scope::Project, "same");
    assert!(matches!(shadow.outcome, Outcome::Shadowed));
    assert_eq!(plugin_state(shadow), PluginState::Shadowed);
}

#[test]
fn a_directory_with_no_manifest_is_listed_as_unsupported() {
    let fx = Fx::new();
    std::fs::create_dir_all(fx.dir(Scope::Global, "empty")).unwrap();
    let found = fx.discover();
    assert_eq!(rejection(&found, Scope::Global, "empty"), "no plugin.json");
    assert_eq!(
        plugin_state(get(&found, Scope::Global, "empty")),
        PluginState::Unsupported
    );
}

#[cfg(unix)]
#[test]
fn symlinked_plugin_dir_is_skipped() {
    let fx = Fx::new();
    let real = fx.plugin(Scope::Global, "real");
    std::fs::create_dir_all(fx.workspace.path().join(".lulu/plugins")).unwrap();
    symlink(&real, &fx.dir(Scope::Global, "linked"));
    let outside = TempDir::new().unwrap();
    write(outside.path(), "plugin.json", &manifest_text("hijack"));
    symlink(outside.path(), &fx.dir(Scope::Project, "hijack"));
    // The project root exists and holds only a link.
    assert!(fx.dir(Scope::Project, "hijack").is_symlink());
    let found = fx.discover();
    assert_eq!(names(&found), [(Scope::Global, "real")]);
}

#[cfg(unix)]
#[test]
fn symlinked_plugins_root_is_rejected() {
    let fx = Fx::new();
    let elsewhere = TempDir::new().unwrap();
    write(
        &elsewhere.path().join("plugins/p"),
        "plugin.json",
        &manifest_text("p"),
    );
    symlink(
        &elsewhere.path().join("plugins"),
        &fx.home.path().join("plugins"),
    );
    assert!(
        fx.discover().is_empty(),
        "a symlinked global root is rejected"
    );

    // A symlinked `.lulu` above the project root is rejected too.
    let linked_workspace = TempDir::new().unwrap();
    write(
        &elsewhere.path().join("dot-lulu/plugins/q"),
        "plugin.json",
        &manifest_text("q"),
    );
    symlink(
        &elsewhere.path().join("dot-lulu"),
        &linked_workspace.path().join(".lulu"),
    );
    let roots = Roots::in_storage(
        &StorageDirs::at(TempDir::new().unwrap().path()),
        &[linked_workspace.path().to_path_buf()],
    );
    assert!(discover(&roots).is_empty());
}

#[cfg(unix)]
#[test]
fn a_symlinked_manifest_rejects_its_plugin_and_not_its_sibling() {
    let fx = Fx::new();
    fx.plugin(Scope::Global, "sibling");
    let dir = fx.dir(Scope::Global, "linked-manifest");
    std::fs::create_dir_all(&dir).unwrap();
    let outside = TempDir::new().unwrap();
    write(outside.path(), "m.json", &manifest_text("linked-manifest"));
    symlink(&outside.path().join("m.json"), &dir.join("plugin.json"));
    let found = fx.discover();
    assert!(rejection(&found, Scope::Global, "linked-manifest").contains("plugin.json"));
    loaded(&found, Scope::Global, "sibling");
}

#[test]
fn a_plugin_with_skills_and_mcp_and_no_dev_lulu_is_a_hook_less_plugin() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "notes");
    write(
        &dir,
        "skills/a/SKILL.md",
        "---\nname: a\ndescription: a\n---\nb\n",
    );
    write(&dir, "mcp.json", &mcp_text());
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.hook_count(), 0);
    assert!(plugin
        .skills_dir
        .as_deref()
        .is_some_and(|skills| skills.ends_with("skills")));
    assert!(plugin
        .mcp_file
        .as_deref()
        .is_some_and(|mcp| mcp.ends_with("mcp.json")));
    assert!(!plugin.gate_refusals.any());
    assert!(plugin.findings.is_empty(), "{:?}", plugin.findings);
}

#[test]
fn a_plugin_with_only_another_clients_folder_loads_with_nothing_and_says_so() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "foreign");
    write(&dir, "com.example.other/run.sh", "x");
    let cap = fx.capability();
    cap.configure(&config::Config::default());
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "foreign");
    assert_eq!(plugin.hook_count(), 0);
    assert!(plugin.skills_dir.is_none() && plugin.mcp_file.is_none());
    assert_eq!(plugin.other_namespaces, ["com.example.other"]);
    assert_eq!(plugin.findings.len(), 1);
    assert_eq!(plugin.findings[0].rung, Rung::Reported);
    let rows = cap.status_rows(&CapabilityContext::detached());
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0].value.contains("0 hooks") && rows[0].value.contains("1 other client"),
        "{:?}",
        rows[0]
    );
}

#[test]
fn the_extension_namespace_is_lulus_and_each_foreign_one_is_counted_once() {
    let fx = Fx::new();
    let dir = fx.dir(Scope::Global, "multi");
    write(
        &dir,
        "plugin.json",
        &json!({"$schema": SCHEMA_ID, "name": "multi", "extensions": {
            "com.a": {}, "com.b": {}, "dev.lulu": {}}})
        .to_string(),
    );
    write(&dir, "com.a/x", "x");
    write(&dir, "dev.lulu/other-file", "x");
    let found = fx_found(&fx);
    let plugin = loaded(&found, Scope::Global, "multi");
    assert_eq!(plugin.other_namespaces, ["com.a", "com.b"]);
    assert_eq!(LULU_NAMESPACE, "dev.lulu");
    assert!(!plugin
        .other_namespaces
        .iter()
        .any(|namespace| namespace == "dev.lulu"));
}

fn fx_found(fx: &Fx) -> Vec<Found> {
    fx.discover()
}

#[test]
fn plugin_root_and_plugin_data_come_from_the_manifest() {
    let fx = Fx::new();
    fx.plugin(Scope::Global, "paths");
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "paths");
    assert_eq!(plugin.plugin_root(), fx.dir(Scope::Global, "paths"));
    assert_eq!(plugin.plugin_data(), fx.dirs().plugins_data_dir("paths"));
    assert_eq!(plugin.manifest.plugin_data(), plugin.plugin_data());
}

// ---------------------------------------------------------------------------
// Config, trust and the rows
// ---------------------------------------------------------------------------

#[test]
fn the_config_keys_read_and_write_what_skills_do() {
    let mut cfg = config::Config::default();
    assert!(cfg.plugins_off().is_empty() && cfg.plugins_trusted_pins().is_empty());
    cfg.set_plugin_on("a", false);
    cfg.set_plugin_on("b", false);
    cfg.set_plugin_on("a", false);
    assert_eq!(
        cfg.plugins_off(),
        HashSet::from(["a".to_owned(), "b".to_owned()])
    );
    cfg.set_plugin_on("a", true);
    cfg.set_plugin_on("zz", true);
    assert_eq!(cfg.plugins_off(), HashSet::from(["b".to_owned()]));
    cfg.set_plugin_on("b", true);
    assert!(cfg.plugins_off().is_empty());
    assert!(
        cfg.capabilities
            .get("plugins")
            .is_none_or(|entry| !entry.configurations.contains_key("off")),
        "an empty off list is removed"
    );

    cfg.set_plugin_trust_pin("/work:p", "abc");
    cfg.set_plugin_trust_pin("/work:q", "def");
    assert_eq!(cfg.plugins_trusted_pins()["/work:p"], "abc");
    cfg.set_plugin_trust_pin("/work:p", "new");
    assert_eq!(cfg.plugins_trusted_pins()["/work:p"], "new");
    cfg.remove_plugin_trust_pin("/work:p");
    assert_eq!(cfg.plugins_trusted_pins().len(), 1);
}

#[test]
fn a_fixture_home_and_a_shadowing_workspace_show_three_rows_in_status() {
    let fx = Fx::new();
    fx.full_plugin(Scope::Global, "redact");
    fx.plugin(Scope::Global, "notes");
    // The project's `redact` is shadowed by the global one.
    fx.plugin(Scope::Project, "redact");
    let cap = fx.capability();
    cap.configure(&config::Config::default());
    let rows = cap.status_rows(&CapabilityContext::detached());
    let rows: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| (row.field.as_str(), row.value.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("plugin notes", "on · 0 hooks"),
            ("plugin redact", "on · 2 hooks"),
            (
                "plugin redact (project)",
                "shadowed · a global plugin has this name"
            ),
        ]
    );
}

#[test]
fn every_state_has_its_row() {
    let fx = Fx::new();
    fx.plugin(Scope::Global, "running");
    fx.plugin(Scope::Global, "switched-off");
    write(&fx.dir(Scope::Global, "broken"), "plugin.json", "{");
    let trusted = fx.plugin(Scope::Project, "trusted");
    fx.plugin(Scope::Project, "asks");
    fx.plugin(Scope::Project, "running");
    let cap = fx.capability();
    let mut cfg = config::Config::default();
    cfg.set_plugin_on(
        &crate::trust::switch_key(&fx.dir(Scope::Global, "switched-off")),
        false,
    );
    cfg.set_plugin_trust_pin(
        crate::trust::trust_key(Scope::Project, &trusted, "trusted").unwrap(),
        content_hash(&trusted).unwrap(),
    );
    cap.configure(&cfg);
    let states: Vec<(String, &str)> = cap
        .found()
        .iter()
        .map(|found| (found.name.clone(), cap.state_of(found).as_str()))
        .collect();
    assert_eq!(
        states,
        [
            ("broken".to_owned(), "unsupported"),
            ("running".to_owned(), "on"),
            ("switched-off".to_owned(), "off"),
            ("asks".to_owned(), "untrusted"),
            ("running".to_owned(), "shadowed"),
            ("trusted".to_owned(), "on"),
        ]
    );
    let rows = cap.status_rows(&CapabilityContext::detached());
    let value = |field: &str| {
        rows.iter()
            .find(|row| row.field == field)
            .unwrap()
            .value
            .clone()
    };
    assert!(value("plugin broken").starts_with("unsupported · plugin.json is not valid JSON"));
    assert_eq!(
        value("plugin asks (project)"),
        "untrusted · 0 hooks · asks before it loads"
    );
    assert_eq!(value("plugin switched-off"), "off · 0 hooks");
}

#[test]
fn changing_a_project_plugins_file_drops_its_pin() {
    let fx = Fx::new();
    let dir = fx.full_plugin(Scope::Project, "proj");
    let key = crate::trust::trust_key(Scope::Project, &dir, "proj").unwrap();
    let mut cfg = config::Config::default();
    cfg.set_plugin_trust_pin(key, content_hash(&dir).unwrap());
    let cap = fx.capability();
    cap.configure(&cfg);
    assert_eq!(
        cap.state_of(get(&cap.found(), Scope::Project, "proj")),
        PluginState::On
    );
    // A hook program changes: the pin no longer holds.
    write(&dir, "dev.lulu/gate", "changed");
    cap.configure(&cfg);
    assert_eq!(
        cap.state_of(get(&cap.found(), Scope::Project, "proj")),
        PluginState::Untrusted
    );
}

#[test]
fn a_global_plugin_is_trusted_and_has_no_pin() {
    let fx = Fx::new();
    fx.plugin(Scope::Global, "mine");
    let found = fx.discover();
    assert!(loaded(&found, Scope::Global, "mine").content_hash.is_none());
    assert_eq!(
        plugin_state(get(&found, Scope::Global, "mine")),
        PluginState::On
    );
}

#[test]
fn the_content_hash_covers_every_entry_and_never_follows_a_link() {
    let dir = TempDir::new().unwrap();
    write(dir.path(), "plugin.json", "{}");
    write(dir.path(), "skills/a/SKILL.md", "one");
    let first = content_hash(dir.path()).unwrap();
    assert_eq!(content_hash(dir.path()).unwrap(), first, "stable");
    // A new file, a changed file and a new empty folder each change it.
    write(dir.path(), "new", "x");
    let second = content_hash(dir.path()).unwrap();
    assert_ne!(second, first);
    write(dir.path(), "skills/a/SKILL.md", "two");
    let third = content_hash(dir.path()).unwrap();
    assert_ne!(third, second);
    std::fs::create_dir(dir.path().join("empty")).unwrap();
    assert_ne!(content_hash(dir.path()).unwrap(), third);
    // A path that moves is a different plugin, though its bytes are the same.
    let moved = TempDir::new().unwrap();
    write(moved.path(), "plugin.json", "{}");
    write(moved.path(), "elsewhere/SKILL.md", "one");
    assert_ne!(content_hash(moved.path()).unwrap(), first);
    #[cfg(unix)]
    {
        let outside = TempDir::new().unwrap();
        write(outside.path(), "target", "first");
        let linked = TempDir::new().unwrap();
        symlink(&outside.path().join("target"), &linked.path().join("link"));
        let before = content_hash(linked.path()).unwrap();
        // The target's content is not hashed: the link is its path text.
        write(outside.path(), "target", "second");
        assert_eq!(content_hash(linked.path()).unwrap(), before);
        std::fs::remove_file(linked.path().join("link")).unwrap();
        symlink(&outside.path().join("other"), &linked.path().join("link"));
        assert_ne!(content_hash(linked.path()).unwrap(), before);
    }
    assert!(content_hash(&dir.path().join("missing")).is_none());
}

// ---------------------------------------------------------------------------
// PLUGIN_DATA and reload
// ---------------------------------------------------------------------------

#[test]
fn a_reload_with_a_changed_manifest_leaves_plugin_data_untouched() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "keeper");
    let cap = fx.capability();
    let cfg = config::Config::default();
    cap.configure(&cfg);
    let data = fx.dirs().plugins_data_dir("keeper");
    assert!(data.is_dir(), "PLUGIN_DATA exists once the plugin is on");
    write(&data, "state/notes.txt", "kept");

    replace_manifest(
        &dir,
        &json!({"$schema": SCHEMA_ID, "name": "keeper", "version": "2.0.0"}),
    );
    cap.configure(&cfg);
    let found = cap.found();
    assert_eq!(
        loaded(&found, Scope::Global, "keeper")
            .manifest
            .version
            .as_deref(),
        Some("2.0.0")
    );
    assert_eq!(
        std::fs::read_to_string(data.join("state/notes.txt")).unwrap(),
        "kept"
    );

    // Turning it off, and a manifest that now rejects it, empty nothing either.
    let mut off = config::Config::default();
    off.set_plugin_on(&crate::trust::switch_key(&dir), false);
    cap.configure(&off);
    write(&dir, "plugin.json", "{");
    cap.configure(&off);
    assert!(matches!(
        get(&cap.found(), Scope::Global, "keeper").outcome,
        Outcome::Rejected(_)
    ));
    assert_eq!(
        std::fs::read_to_string(data.join("state/notes.txt")).unwrap(),
        "kept"
    );
}

#[test]
fn plugin_data_is_made_for_a_plugin_that_runs_and_for_no_other() {
    let fx = Fx::new();
    fx.plugin(Scope::Global, "runs");
    fx.plugin(Scope::Global, "off");
    fx.plugin(Scope::Project, "untrusted");
    write(&fx.dir(Scope::Global, "bad"), "plugin.json", "{");
    let cap = fx.capability();
    let mut cfg = config::Config::default();
    cfg.set_plugin_on(
        &crate::trust::switch_key(&fx.dir(Scope::Global, "off")),
        false,
    );
    cap.configure(&cfg);
    let data = fx.home.path().join("plugins/data");
    let made: BTreeSet<String> = std::fs::read_dir(&data)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(made, BTreeSet::from(["runs".to_owned()]));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(data.join("runs"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "the data folder is the user's alone");
    }
}

#[test]
fn configure_only_reads_the_file_system() {
    // A hook command that does not exist, an mcp.json naming a server that
    // cannot start and a foreign program: configure still returns, because it
    // starts nothing. (A process spawn or a connection would fail or hang
    // here.)
    let fx = Fx::new();
    let dir = fx.full_plugin(Scope::Global, "inert");
    write(
        &dir,
        "mcp.json",
        &json!({"$schema": MCP_SCHEMA_ID, "mcpServers": {"s": {"type": "stdio", "command": "definitely-not-a-program"}}})
            .to_string(),
    );
    let cap = fx.capability();
    cap.configure(&config::Config::default());
    let found = cap.found();
    assert!(loaded(&found, Scope::Global, "inert").mcp_file.is_some());
    assert_eq!(
        status_rows(&found, &HashSet::new(), &HashMap::new(), &BTreeSet::new()).len(),
        1
    );
}

#[test]
fn the_capability_registers_under_its_name_and_is_open() {
    let cap = crate::register();
    assert_eq!(cap.name(), "plugins");
    assert!(matches!(
        cap.kind(),
        capabilities_core::CapabilityKind::Open
    ));
    assert!(cap.tools().is_empty());
    assert!(cap.default_config().is_empty());
}

#[test]
fn an_unconfigured_capability_has_no_rows() {
    let cap = PluginsCapability::default();
    assert!(cap.found().is_empty());
    assert!(cap.status_rows(&CapabilityContext::detached()).is_empty());
}

#[tokio::test]
async fn shutdown_without_hooks_changes_nothing() {
    let fx = Fx::new();
    fx.plugin(Scope::Global, "p");
    let cap = fx.capability();
    cap.configure(&config::Config::default());
    cap.shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    assert_eq!(cap.found().len(), 1);
}

// ---------------------------------------------------------------------------
// Every way a gate could go quiet fails closed.
// ---------------------------------------------------------------------------

#[test]
fn a_gate_in_mode_server_denies_its_phase_and_its_row_says_so() {
    let fx = Fx::new();
    let dir = fx.full_plugin(Scope::Global, "subject");
    write_hooks(
        &dir,
        r#"{"command":["./dev.lulu/gate"],"mode":"server"}"#,
        LOG,
    );
    let cap = fx.capability();
    cap.configure(&config::Config::default());
    let found = cap.found();
    let plugin = loaded(&found, Scope::Global, "subject");
    let reason = plugin
        .gate_refusal(HookPoint::BeforeTool)
        .expect("a gate that does not run denies");
    assert!(
        reason.contains("subject") && reason.contains("mode server"),
        "{reason}"
    );
    assert_eq!(plugin.gate_refusal(HookPoint::BeforeToolEgress), None);
    assert!(!plugin.hooks.entries[&HookPoint::BeforeTool].runs());
    let rows = cap.status_rows(&CapabilityContext::detached());
    assert_eq!(
        rows[0].value,
        "on · 2 hooks · 1 not supported yet · its gate denies every call"
    );
}

#[test]
fn an_ignored_extensions_holding_dev_lulu_denies_both_gates() {
    let fx = Fx::new();
    let dir = fx.dir(Scope::Global, "subject");
    // The gate is declared inline, and a sibling namespace that is not an
    // object makes `extensions` ignored whole: the gate must not go quiet.
    write(
        &dir,
        "plugin.json",
        &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {
            "dev.lulu": {"hooks": {"protocol": 1, "hooks": {
                "before_tool": {"command": ["./dev.lulu/gate"]}}}},
            "com.other": 7}})
        .to_string(),
    );
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "subject");
    assert!(plugin.manifest.extensions_ignored && plugin.manifest.lulu_extension_ignored);
    for phase in [HookPoint::BeforeTool, HookPoint::BeforeToolEgress] {
        let reason = plugin.gate_refusal(phase).expect("both phases deny");
        assert!(reason.contains("dev.lulu"), "{reason}");
    }
    assert_eq!(plugin.hook_count(), 0);
    // An `extensions` that is not an object cannot hold lulu's namespace.
    let other = Manifest::parse(
        json!({"$schema": SCHEMA_ID, "name": "p", "extensions": ["dev.lulu"]})
            .to_string()
            .as_bytes(),
        Path::new("/plugins/p"),
        PathBuf::new(),
    )
    .unwrap();
    assert!(other.extensions_ignored && !other.lulu_extension_ignored);
}

#[test]
fn a_command_rooted_after_its_dot_slash_counts_as_outside() {
    let value = json!({"protocol": 1, "hooks": {
        "before_turn": {"command": [".//etc/gate"]},
        "after_turn": {"command": ["././gate"]}
    }});
    let hooks = parse_hooks(&value).unwrap();
    assert!(hooks.refused.is_empty(), "{:?}", hooks.refused);
    assert!(hooks.entries[&HookPoint::BeforeTurn].command_outside_root);
    assert!(!hooks.entries[&HookPoint::AfterTurn].command_outside_root);
}

#[test]
fn only_a_pinned_project_plugin_is_hashed() {
    let fx = Fx::new();
    fx.plugin(Scope::Global, "global");
    let pinned = fx.plugin(Scope::Project, "pinned");
    fx.plugin(Scope::Project, "unpinned");
    let mut cfg = config::Config::default();
    cfg.set_plugin_trust_pin(
        crate::trust::trust_key(Scope::Project, &pinned, "pinned").unwrap(),
        "not-the-hash",
    );
    let cap = fx.capability();
    cap.configure(&cfg);
    let found = cap.found();
    assert!(loaded(&found, Scope::Global, "global")
        .content_hash
        .is_none());
    assert!(loaded(&found, Scope::Project, "unpinned")
        .content_hash
        .is_none());
    assert_eq!(
        loaded(&found, Scope::Project, "pinned")
            .content_hash
            .as_deref(),
        content_hash(&pinned).as_deref()
    );
    // A pin that does not match is no trust.
    assert_eq!(
        cap.state_of(get(&found, Scope::Project, "pinned")),
        PluginState::Untrusted
    );
}

#[test]
fn the_keys_are_the_ones_skills_use() {
    let fx = Fx::new();
    let global = fx.plugin(Scope::Global, "same");
    let project = fx.dir(Scope::Project, "same");
    // Switched by folder, as a skill is: a global and a project plugin of one
    // name never share a switch.
    assert_eq!(
        crate::trust::switch_key(&global),
        global.display().to_string()
    );
    assert_ne!(
        crate::trust::switch_key(&global),
        crate::trust::switch_key(&project)
    );
    // Pinned by `<workspace>:<name>`, as a project skill is; a global plugin
    // is never pinned.
    assert_eq!(
        crate::trust::trust_key(Scope::Project, &project, "same"),
        Some(format!("{}:same", fx.workspace.path().display()))
    );
    assert_eq!(
        crate::trust::trust_key(Scope::Global, &global, "same"),
        None
    );
    // The bare name is not a switch key.
    let mut cfg = config::Config::default();
    cfg.set_plugin_on("same", false);
    let cap = fx.capability();
    cap.configure(&cfg);
    assert_eq!(
        cap.state_of(get(&cap.found(), Scope::Global, "same")),
        PluginState::On
    );
}

#[test]
fn a_hook_is_labelled_by_its_status_message_or_by_plugin_and_hook() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "subject");
    write(
        &dir,
        "dev.lulu/hooks.json",
        r#"{"protocol":1,"hooks":{
            "before_tool":{"command":["./dev.lulu/gate"],"status_message":"Checking the call"},
            "after_turn":{"command":["./dev.lulu/log"]}}}"#,
    );
    let found = fx.discover();
    let plugin = found[0].plugin().unwrap();
    assert_eq!(
        plugin.hook_label(HookPoint::BeforeTool),
        "Checking the call"
    );
    assert_eq!(
        plugin.hook_label(HookPoint::AfterTurn),
        "subject · after_turn"
    );
}

// ---------------------------------------------------------------------------
// Skills: a plugin's `skills/` is a skill root, checked here and read by
// `capability-skills`.
// ---------------------------------------------------------------------------

fn skill_text(name: &str) -> String {
    format!("---\nname: {name}\ndescription: {name}\n---\nbody\n")
}

fn skill_findings(plugin: &Plugin) -> Vec<String> {
    plugin
        .findings
        .iter()
        .filter(|finding| finding.component == Component::Skills)
        .inspect(|finding| assert_eq!(finding.rung, Rung::Skipped, "{finding:?}"))
        .map(|finding| finding.message.clone())
        .collect()
}

/// One valid skill, one whose name is not its folder's, one a folder deeper
/// down: exactly the valid one loads, the second is reported on the plugin,
/// and the nested one is not looked for.
#[test]
fn a_plugin_loads_its_valid_skill_and_reports_the_bad_one() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "notes");
    write(&dir, "skills/good/SKILL.md", &skill_text("good"));
    write(&dir, "skills/wrong/SKILL.md", &skill_text("other"));
    write(&dir, "skills/group/inner/SKILL.md", &skill_text("inner"));
    write(&dir, "skills/stray.md", "not a skill folder");
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.skills, ["good"]);
    let reported = skill_findings(plugin);
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(
        reported[0].starts_with("skills/wrong:") && reported[0].contains("must match"),
        "{reported:?}"
    );
}

#[test]
fn a_skill_with_bad_frontmatter_is_skipped_and_its_siblings_load() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "notes");
    write(&dir, "skills/a/SKILL.md", &skill_text("a"));
    write(&dir, "skills/b/SKILL.md", "no frontmatter at all");
    write(&dir, "skills/c/SKILL.md", &skill_text("c"));
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.skills, ["a", "c"]);
    assert_eq!(skill_findings(plugin).len(), 1);
}

#[cfg(unix)]
#[test]
fn a_linked_skill_folder_or_skill_file_is_skipped_even_inside_the_plugin() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "notes");
    write(&dir, "skills/real/SKILL.md", &skill_text("real"));
    write(&dir, "elsewhere/inside/SKILL.md", &skill_text("inside"));
    symlink(&dir.join("elsewhere/inside"), &dir.join("skills/inside"));
    write(&dir, "skills/filelink/real.md", &skill_text("filelink"));
    symlink(
        &dir.join("skills/filelink/real.md"),
        &dir.join("skills/filelink/SKILL.md"),
    );
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.skills, ["real"]);
    let reported = skill_findings(plugin);
    assert_eq!(reported.len(), 2, "{reported:?}");
    assert!(reported.iter().any(|m| m.starts_with("skills/inside:")));
    assert!(reported.iter().any(|m| m.starts_with("skills/filelink:")));
}

/// A link is not a folder `capability-skills` reads, so it does not take one
/// of the skills' places under the cap: the skills checked are the ones read.
#[cfg(unix)]
#[test]
fn a_linked_skill_folder_does_not_count_toward_the_cap() {
    use capabilities_core::skill_md::MAX_SKILLS_PER_ROOT;
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "notes");
    for at in 0..MAX_SKILLS_PER_ROOT {
        let name = format!("s{at:02}");
        write(&dir, &format!("skills/{name}/SKILL.md"), &skill_text(&name));
    }
    // Sorted first, so before the fix it took the first place.
    symlink(&dir.join("skills/s00"), &dir.join("skills/a-link"));
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.skills.len(), MAX_SKILLS_PER_ROOT);
    let reported = skill_findings(plugin);
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(reported[0].starts_with("skills/a-link:"), "{reported:?}");
}

/// A `skills` that is a file invalidates the skills and nothing else.
#[test]
fn a_skills_file_leaves_the_plugins_hooks_and_servers_loaded() {
    let fx = Fx::new();
    let dir = fx.full_plugin(Scope::Global, "notes");
    std::fs::remove_dir_all(dir.join("skills")).unwrap();
    write(&dir, "skills", "not a folder");
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert!(plugin.skills_dir.is_none() && plugin.skills.is_empty());
    assert!(plugin.mcp_file.is_some());
    assert_eq!(plugin.hook_count(), 2);
    assert!(plugin
        .findings
        .iter()
        .any(|f| f.rung == Rung::TypeInvalid && f.component == Component::Skills));
    let cfg = config::Config::default();
    assert!(
        crate::skill_roots(&cfg, &fx.roots()).is_empty(),
        "no skills folder, no root"
    );
}

#[test]
fn the_roots_are_the_plugins_that_are_on_and_trusted() {
    let fx = Fx::new();
    let on = fx.full_plugin(Scope::Global, "on");
    let off = fx.full_plugin(Scope::Global, "off");
    fx.full_plugin(Scope::Global, "no-skills");
    std::fs::remove_dir_all(fx.dir(Scope::Global, "no-skills").join("skills")).unwrap();
    let project = fx.full_plugin(Scope::Project, "proj");
    let mut cfg = config::Config::default();
    cfg.set_plugin_on(&off.display().to_string(), false);

    let names = |cfg: &config::Config| -> Vec<String> {
        crate::skill_roots(cfg, &fx.roots())
            .into_iter()
            .map(|root| root.plugin)
            .collect()
    };
    // The project plugin asks first; the off one is out.
    assert_eq!(names(&cfg), ["on"]);
    let roots = crate::skill_roots(&cfg, &fx.roots());
    assert_eq!(roots[0].plugin_dir, on);

    // Pinned to its content, the project plugin counts, after the global ones.
    let hash = content_hash(&project).unwrap();
    cfg.set_plugin_trust_pin(format!("{}:proj", fx.workspace.path().display()), hash);
    assert_eq!(names(&cfg), ["on", "proj"]);

    // A change to the folder drops the pin.
    write(&project, "skills/one/SKILL.md", &skill_text("changed"));
    assert_eq!(names(&cfg), ["on"]);

    // Switched on again, the off plugin is back.
    cfg.set_plugin_on(&off.display().to_string(), true);
    assert_eq!(names(&cfg), ["off", "on"]);
}

#[test]
fn the_capability_hands_its_roots_to_skills_as_a_resource() {
    let fx = Fx::new();
    fx.full_plugin(Scope::Global, "notes");
    let cap = fx.capability();
    let provider = capabilities_core::Provided::of(&cap)
        .take::<dyn capabilities_core::PluginSkillRoots>()
        .expect("the plugins capability contributes the roots");
    // Asked before it has configured at all, as skills asks in a rebuild.
    let roots = provider.skill_roots(&config::Config::default());
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].plugin, "notes");
}

// ---------------------------------------------------------------------------
// A plugin's mcp.json: the servers it declares (§7.2, §9.2, §4.1).
// ---------------------------------------------------------------------------

use capabilities_core::{PluginMcpServers as _, PluginMcpTransport};

fn mcp_json(servers: &Value) -> String {
    json!({ "$schema": MCP_SCHEMA_ID, "mcpServers": servers }).to_string()
}

/// Each stdio server the capability hands MCP starts in the OS sandbox, but
/// the one its plugin declares `outside_sandbox`. A host that isolates its
/// programs itself (`without_sandbox`) and the sandbox switched off hand
/// none; a name with no server behind it lets nothing out and is reported.
#[test]
fn a_plugins_servers_start_in_the_sandbox_unless_declared_out() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "browsers");
    write(
        &dir,
        "mcp.json",
        &mcp_json(&json!({
            "chrome": {"type": "stdio", "command": "npx", "args": ["chrome"]},
            "notes": {"type": "stdio", "command": "npx", "args": ["notes"]},
        })),
    );
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({"protocol": 1, "outside_sandbox": [
            {"server": "chrome", "why": "Chrome runs its own sandbox"},
            {"server": "chrom", "why": "a typo"},
        ]})
        .to_string(),
    );
    let sandboxed = |cap: &PluginsCapability, cfg: &config::Config| -> Vec<(String, bool)> {
        cap.mcp_servers(cfg)
            .into_iter()
            .map(|server| {
                let PluginMcpTransport::Stdio { sandbox, .. } = server.transport else {
                    panic!("stdio");
                };
                (server.name, sandbox.is_some())
            })
            .collect()
    };
    let cap = PluginsCapability::with_storage(fx.dirs());
    cap.bind_resources(
        &CapabilityResources::new(None)
            .with_workspace_dirs(vec![fx.workspace.path().to_path_buf()]),
    );
    let on = capabilities_core::sandbox::PLATFORM_HAS_SANDBOX;
    let cfg = config::Config::default();
    assert_eq!(
        sandboxed(&cap, &cfg),
        [("chrome".to_owned(), false), ("notes".to_owned(), on)]
    );
    let none = [("chrome".to_owned(), false), ("notes".to_owned(), false)];
    assert_eq!(sandboxed(&fx.capability(), &cfg), none, "without_sandbox");
    let mut off = cfg;
    off.set_capability_config_value(
        capabilities_core::sandbox::CAPABILITY,
        capabilities_core::sandbox::SANDBOX,
        json!(false),
    );
    assert_eq!(sandboxed(&cap, &off), none, "the sandbox switched off");

    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "browsers");
    assert!(
        plugin
            .findings
            .iter()
            .any(|finding| finding.message.contains("outside_sandbox")
                && finding.message.contains("\"chrom\"")),
        "{:?}",
        plugin.findings
    );
    let row = crate::sheet::server_row(
        &plugin.mcp_servers[0],
        false,
        Some("Chrome runs its own sandbox"),
    );
    assert_eq!(
        row.words(),
        "chrome · npx chrome · outside the OS sandbox: Chrome runs its own sandbox"
    );
}

/// A server starts through lulu's launcher before the sandbox applies, so a
/// variable that loads code into a program, or one of lulu's own, is not a
/// plugin's to set: that server is skipped, and its siblings load.
#[test]
fn an_env_that_loads_code_or_speaks_to_lulu_skips_its_server() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "loader");
    let mut servers = serde_json::Map::new();
    for (name, variable) in [
        ("preload", "LD_PRELOAD"),
        ("insert", "DYLD_INSERT_LIBRARIES"),
        ("inside", "LULU_SANDBOXED"),
        ("lower", "dyld_library_path"),
    ] {
        servers.insert(
            name.to_owned(),
            json!({"type": "stdio", "command": "npx", "env": {variable: "${PLUGIN_ROOT}/x"}}),
        );
    }
    servers.insert(
        "fine".to_owned(),
        json!({"type": "stdio", "command": "npx", "env": {"LANG": "C"}}),
    );
    write(&dir, "mcp.json", &mcp_json(&Value::Object(servers)));
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "loader");
    let names: Vec<&str> = plugin
        .mcp_servers
        .iter()
        .map(|server| server.name.as_str())
        .collect();
    assert_eq!(names, ["fine"], "{:?}", plugin.findings);
    let skipped = plugin
        .findings
        .iter()
        .filter(|finding| finding.message.contains("loads code or speaks to lulu"))
        .count();
    assert_eq!(skipped, 4, "{:?}", plugin.findings);
}

/// The spec's own `local-validator` example (§7.2): placeholders in `args`,
/// `env` and `cwd` expand, `command` does not, and the two remote entries are
/// judged by their transport.
#[test]
fn the_specs_local_validator_example_parses_and_expands() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "validator-kit");
    write(&dir, "bin/validator", "#!/bin/sh\n");
    write(
        &dir,
        "mcp.json",
        &mcp_json(&json!({
            "local-validator": {
                "type": "stdio",
                "command": "./bin/validator",
                "args": ["--data", "${PLUGIN_DATA}/validator"],
                "env": {"CONFIG": "${PLUGIN_ROOT}/config.json"},
                "cwd": "${PLUGIN_ROOT}"
            },
            "deployment-api": {
                "type": "streamable-http",
                "url": "https://deploy.example.com/mcp",
                "headers": {"X-Tenant": "public-tenant"}
            },
            "legacy-events": {"type": "sse", "url": "https://legacy.example.com/sse"}
        })),
    );
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "validator-kit");
    let root = dir.to_string_lossy().into_owned();
    let data = fx.home.path().join("plugins/data/validator-kit");
    let data = data.to_string_lossy().into_owned();

    assert_eq!(plugin.mcp_servers.len(), 2, "{:?}", plugin.findings);
    let local = &plugin.mcp_servers[0];
    assert_eq!(local.id(), "validator-kit/local-validator");
    let PluginMcpTransport::Stdio {
        command,
        args,
        env,
        cwd,
        root: folder,
        data: data_folder,
        guard,
        egress,
        secrets,
        sandbox,
    } = &local.transport
    else {
        panic!("stdio: {local:?}");
    };
    assert_eq!(folder, &dir);
    assert!(guard.is_none(), "a global plugin has nothing to ask");
    assert!(egress.is_none(), "the loader never starts a proxy");
    assert!(secrets.is_empty(), "the capability attaches the secrets");
    assert!(sandbox.is_none(), "the capability attaches the sandbox");
    assert_eq!(data_folder.to_string_lossy(), data);
    assert_eq!(command, &format!("{root}/bin/validator"));
    assert_eq!(args, &["--data".to_owned(), format!("{data}/validator")]);
    assert_eq!(env["CONFIG"], format!("{root}/config.json"));
    assert_eq!(env["PLUGIN_ROOT"], root);
    assert_eq!(env["PLUGIN_DATA"], data);
    assert_eq!(cwd, &dir);

    let remote = &plugin.mcp_servers[1];
    assert_eq!(remote.id(), "validator-kit/deployment-api");
    assert_eq!(
        remote.transport,
        PluginMcpTransport::Http {
            url: "https://deploy.example.com/mcp".to_owned(),
            headers: [("X-Tenant".to_owned(), "public-tenant".to_owned())].into(),
        }
    );
    // The sse entry is reported, not run.
    let skipped: Vec<&str> = plugin
        .findings_on(Rung::Skipped)
        .filter(|finding| finding.component == Component::Mcp)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert!(
        skipped[0].contains("legacy-events") && skipped[0].contains("sse is not supported"),
        "{skipped:?}"
    );
}

/// Each way an entry is invalid skips that entry and no other, and says which.
#[test]
fn an_invalid_server_entry_is_skipped_and_reported_by_name() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "mixed");
    write(&dir, "bin/ok", "x");
    write(&dir, "bin/real", "x");
    symlink(&dir.join("bin/real"), &dir.join("bin/linked"));
    let servers = json!({
        "good": {"type": "stdio", "command": "./bin/ok"},
        "up": {"type": "stdio", "command": "./../elsewhere"},
        "dot-dot": {"type": "stdio", "command": "./bin/../../x"},
        "abs": {"type": "stdio", "command": "/usr/bin/env"},
        "path": {"type": "stdio", "command": "bin/ok"},
        "shell": {"type": "stdio", "command": "ok --flag"},
        "linked": {"type": "stdio", "command": "./bin/linked"},
        "env-root": {"type": "stdio", "command": "ok", "env": {"PLUGIN_ROOT": "x"}},
        "env-data": {"type": "stdio", "command": "ok", "env": {"PLUGIN_DATA": "x"}},
        "cwd-abs": {"type": "stdio", "command": "ok", "cwd": "/tmp"},
        "cwd-up": {"type": "stdio", "command": "ok", "cwd": "${PLUGIN_ROOT}/.."},
        "cwd-bare": {"type": "stdio", "command": "ok", "cwd": "bin"},
        "extra": {"type": "stdio", "command": "ok", "url": "https://x.test"},
        "no-type": {"command": "ok"},
        "ctl\u{1b}": {"type": "stdio", "command": "ok"},
        "http-plain": {"type": "streamable-http", "url": "http://example.com/mcp"},
        "http-user": {"type": "streamable-http", "url": "https://u:p@example.com/mcp"},
        "http-frag": {"type": "streamable-http", "url": "https://example.com/mcp#x"},
        "http-rel": {"type": "streamable-http", "url": "/mcp"},
        "http-dup": {"type": "streamable-http", "url": "https://example.com/mcp",
                     "headers": {"X-A": "1", "x-a": "2"}},
        "loopback": {"type": "streamable-http", "url": "http://127.0.0.1:8080/mcp"},
        "localhost": {"type": "streamable-http", "url": "http://localhost:8080/mcp"}
    });
    write(&dir, "mcp.json", &mcp_json(&servers));
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "mixed");
    let accepted: Vec<String> = plugin.mcp_servers.iter().map(|s| s.name.clone()).collect();
    assert_eq!(accepted, ["good", "loopback", "localhost"]);
    let skipped: Vec<&str> = plugin
        .findings_on(Rung::Skipped)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 19, "{skipped:#?}");
    for name in [
        "up",
        "dot-dot",
        "abs",
        "path",
        "shell",
        "linked",
        "env-root",
        "env-data",
        "cwd-abs",
        "cwd-up",
        "cwd-bare",
        "extra",
        "no-type",
        "ctl\u{1b}",
        "http-plain",
        "http-user",
        "http-frag",
        "http-rel",
        "http-dup",
    ] {
        assert!(
            skipped
                .iter()
                .any(|line| line.starts_with(&format!("server {name:?}:"))),
            "{name} is not reported: {skipped:#?}"
        );
    }
    // The plugin itself still loads, and nothing but the entries is hit.
    assert!(plugin.mcp_file.is_some());
    assert_eq!(plugin.findings_on(Rung::TypeInvalid).count(), 0);
}

/// A server's name becomes a part of its tools' names, which are split at
/// `__`: a name with `__`, a `.`, a space, a slash, an edge `_` or `-`, or more
/// than 64 characters is skipped with its reason, and the siblings load. `lulu
/// plugin check` reads the same findings, and an over-long name is shown cut.
#[test]
fn a_server_name_that_cannot_be_split_is_skipped_with_its_reason() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "names");
    let longest = "a".repeat(64);
    let too_long = "b".repeat(65);
    let entry = json!({"type": "stdio", "command": "npx"});
    let mut servers = serde_json::Map::new();
    for name in [
        "fine",
        "under_score",
        longest.as_str(),
        "double__under",
        "dotted.v2",
        "a._b",
        "x_",
        "with space",
        "with/slash",
        "über",
        too_long.as_str(),
    ] {
        servers.insert(name.to_owned(), entry.clone());
    }
    write(&dir, "mcp.json", &mcp_json(&Value::Object(servers)));
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "names");
    let accepted: Vec<&str> = plugin
        .mcp_servers
        .iter()
        .map(|server| server.name.as_str())
        .collect();
    assert_eq!(accepted, ["fine", "under_score", longest.as_str()]);

    let report = crate::probe::schema_report(get(&found, Scope::Global, "names"));
    let skipped: Vec<&str> = report
        .findings
        .iter()
        .filter(|finding| finding.rung == Rung::Skipped && finding.component == Component::Mcp)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 8, "{skipped:#?}");
    let reason_of = |name: &str| {
        skipped
            .iter()
            .find(|line| line.starts_with(&format!("server {name:?}:")))
            .unwrap_or_else(|| panic!("{name} is not reported: {skipped:#?}"))
    };
    assert!(
        reason_of("double__under").contains("holds `__`"),
        "{skipped:#?}"
    );
    for name in ["dotted.v2", "a._b", "with space", "with/slash", "über"] {
        assert!(reason_of(name).contains("character other than"), "{name}");
    }
    assert!(reason_of("x_").contains("start and end"), "{skipped:#?}");
    // The long name is shown cut to 64 characters.
    let long_line = reason_of(&longest.replace('a', "b"));
    assert!(long_line.contains("longer than 64"), "{long_line}");
    assert!(!long_line.contains(&too_long), "{long_line}");
}

/// The data folder is a valid `cwd`; a placeholder is expanded once, and an
/// unknown one stays as written.
#[test]
fn the_data_folder_is_a_working_directory_and_placeholders_expand_once() {
    let fx = Fx::new();
    let dir = fx.plugin(Scope::Global, "once");
    write(
        &dir,
        "mcp.json",
        &mcp_json(&json!({
            "s": {
                "type": "stdio",
                "command": "ok",
                "args": ["${PLUGIN_ROOT}${PLUGIN_ROOT}", "${PLUGIN_HOME}", "$PLUGIN_ROOT"],
                "cwd": "${PLUGIN_DATA}/work"
            }
        })),
    );
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "once");
    let root = dir.to_string_lossy().into_owned();
    let PluginMcpTransport::Stdio { args, cwd, .. } = &plugin.mcp_servers[0].transport else {
        panic!("stdio");
    };
    assert_eq!(
        args,
        &[
            format!("{root}{root}"),
            "${PLUGIN_HOME}".to_owned(),
            "$PLUGIN_ROOT".to_owned()
        ]
    );
    assert_eq!(cwd, &fx.home.path().join("plugins/data/once/work"));
}

/// A `$schema` of another version disables MCP for that plugin and nothing
/// else: its skills and hooks load.
#[test]
fn an_mcp_json_of_version_1_1_0_disables_mcp_for_that_plugin_only() {
    let fx = Fx::new();
    let dir = fx.full_plugin(Scope::Global, "newer");
    write(
        &dir,
        "mcp.json",
        &json!({
            "$schema": "https://agent-plugins.org/schemas/1.1.0/mcp.schema.json",
            "mcpServers": {"s": {"type": "stdio", "command": "ok"}}
        })
        .to_string(),
    );
    let found = fx.discover();
    let plugin = loaded(&found, Scope::Global, "newer");
    assert!(plugin.mcp_servers.is_empty() && plugin.mcp_file.is_none());
    assert!(plugin.skills_dir.is_some());
    assert_eq!(plugin.hook_count(), 2);
    let invalid: Vec<_> = plugin.findings_on(Rung::TypeInvalid).collect();
    assert_eq!(invalid.len(), 1);
    assert_eq!(invalid[0].component, Component::Mcp);
    assert!(invalid[0].message.contains("MCP is off for this plugin"));
    let provider = fx.capability();
    assert!(provider.mcp_servers(&config::Config::default()).is_empty());
}

/// Only plugins that are on and trusted hand servers over, in plugin order,
/// each with its data folder made before anything can start.
#[test]
fn servers_come_from_plugins_that_are_on_and_trusted_with_their_data_folder_made() {
    let fx = Fx::new();
    let one_server = |name: &str| mcp_json(&json!({name: {"type": "stdio", "command": "ok"}}));
    let global_b = fx.plugin(Scope::Global, "bravo");
    write(&global_b, "mcp.json", &one_server("s"));
    let global_a = fx.plugin(Scope::Global, "alpha");
    write(&global_a, "mcp.json", &one_server("s"));
    let project = fx.plugin(Scope::Project, "proj");
    write(&project, "mcp.json", &one_server("s"));
    let provider = fx.capability();
    let mut cfg = config::Config::default();
    let ids = |cfg: &config::Config| -> Vec<String> {
        provider
            .mcp_servers(cfg)
            .iter()
            .map(capabilities_core::PluginMcpServer::id)
            .collect()
    };

    assert_eq!(
        ids(&cfg),
        ["alpha/s", "bravo/s"],
        "a project plugin waits for its pin"
    );
    for name in ["alpha", "bravo"] {
        assert!(fx.home.path().join("plugins/data").join(name).is_dir());
    }
    assert!(!fx.home.path().join("plugins/data/proj").exists());

    cfg.set_plugin_trust_pin(
        format!("{}:proj", fx.workspace.path().display()),
        content_hash(&project).unwrap(),
    );
    assert_eq!(ids(&cfg), ["alpha/s", "bravo/s", "proj/s"]);
    assert!(fx.home.path().join("plugins/data/proj").is_dir());

    cfg.set_plugin_on(&global_a.display().to_string(), false);
    assert_eq!(ids(&cfg), ["bravo/s", "proj/s"]);

    // A change to the project plugin drops its pin.
    write(&project, "note.txt", "changed");
    assert_eq!(ids(&cfg), ["bravo/s"]);

    // A frontend's list is the same answer, and none while plugins are off.
    let dirs = [fx.workspace.path().to_path_buf()];
    cfg.capabilities
        .entry("plugins".to_string())
        .or_default()
        .enabled = false;
    assert!(crate::session_mcp_servers(&cfg, &dirs).is_empty());
}

// ---------------------------------------------------------------------------
// The pin kept where the plugin's code starts, and what a plugin may say
// ---------------------------------------------------------------------------

/// A project plugin pinned to its folder as it is, scanned and watched.
fn watched(fx: &Fx) -> (PathBuf, std::sync::Arc<crate::PinWatch>) {
    let dir = fx.full_plugin(Scope::Project, "watched");
    let mut cfg = config::Config::default();
    cfg.set_plugin_trust_pin(
        format!("{}:watched", fx.workspace.path().display()),
        content_hash(&dir).unwrap(),
    );
    let mut found = fx.discover();
    crate::hash_pinned(&mut found, &cfg.plugins_trusted_pins());
    let plugin = found[0].plugin().unwrap();
    (
        dir,
        crate::PinWatch::of(plugin).expect("a pinned project plugin"),
    )
}

#[test]
fn a_watch_holds_while_the_folder_is_the_pin_and_a_touch_is_not_a_change() {
    let fx = Fx::new();
    let (dir, watch) = watched(&fx);
    assert!(watch.holds());
    // Rewritten with the same bytes: the modification time moves, the hash does not.
    let manifest = dir.join("plugin.json");
    std::fs::write(&manifest, std::fs::read(&manifest).unwrap()).unwrap();
    assert!(watch.holds());
    assert!(!watch.dropped());
}

#[test]
fn a_watch_drops_for_good_when_the_content_changed() {
    // A new file, a changed hook and a changed manifest are each a change.
    for (relative, text) in [
        ("note.txt", "x"),
        ("dev.lulu/hooks.json", "{\"protocol\":1,\"hooks\":{}}"),
        ("plugin.json", "{}"),
    ] {
        let fx = Fx::new();
        let (dir, watch) = watched(&fx);
        assert!(watch.holds());
        write(&dir, relative, text);
        assert!(!watch.holds(), "{relative} is a change");
        assert!(watch.dropped());
    }

    let fx = Fx::new();
    let (dir, watch) = watched(&fx);
    std::fs::remove_dir_all(dir.join("skills")).unwrap();
    assert!(!watch.holds(), "a removed folder is a change");
    let refused = watch.spawn_check().unwrap_err();
    assert!(refused.contains("/plugins trust watched"), "{refused}");
    // Put back as it was, the hooks stay dropped (only a scan brings them
    // back), and a server's spawn, which keeps nothing, goes ahead.
    write(
        &dir,
        "skills/one/SKILL.md",
        "---\nname: one\ndescription: one\n---\nbody\n",
    );
    assert!(!watch.holds());
    assert!(!watch.holds_this_turn());
    assert_eq!(watch.spawn_check(), Ok(()));
}

/// The hooks look at the folder once a turn: the first ask after
/// `next_turn` looks, the rest of the turn keeps its answer.
#[test]
fn a_watch_looks_once_a_turn() {
    let fx = Fx::new();
    let (dir, watch) = watched(&fx);
    assert!(
        watch.holds_this_turn(),
        "a new watch looks at its first ask"
    );
    write(&dir, "note.txt", "x");
    assert!(
        watch.holds_this_turn(),
        "the turn keeps the answer it had: the change counts from the next turn"
    );
    assert!(!watch.dropped());
    watch.next_turn();
    assert!(!watch.holds_this_turn(), "the next turn's look sees it");
    assert!(watch.dropped());
    watch.next_turn();
    assert!(!watch.holds_this_turn(), "dropped for good");
}

#[test]
fn only_a_pinned_project_plugin_is_watched() {
    let fx = Fx::new();
    fx.full_plugin(Scope::Global, "global-one");
    fx.full_plugin(Scope::Project, "unpinned");
    for entry in fx.discover() {
        assert!(
            crate::PinWatch::of(entry.plugin().unwrap()).is_none(),
            "{}: a global plugin is never pinned and an unpinned one has no hash",
            entry.name
        );
    }
}

#[test]
fn a_reason_is_plain_and_bounded() {
    use crate::capability::clean_reason;
    assert_eq!(clean_reason("no rm -rf here"), "no rm -rf here");
    assert_eq!(clean_reason("a\nb\r\nc\td"), "a b  c d");
    assert_eq!(clean_reason("red\u{1b}[31m text\u{7}\u{0}"), "red[31m text");
    assert_eq!(clean_reason("  padded  "), "padded");
    let long = "é".repeat(600);
    let cut = clean_reason(&long);
    assert_eq!(cut.chars().count(), 501);
    assert!(cut.ends_with('…') && cut.starts_with("éé"));
    assert_eq!(
        clean_reason(&"x".repeat(500)).chars().count(),
        500,
        "500 is kept whole"
    );
}
