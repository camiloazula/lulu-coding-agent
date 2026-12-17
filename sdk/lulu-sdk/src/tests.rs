use serde::{Deserialize, Serialize};

use crate::prelude::*;
use crate::{Capability, Config};

/// The flags in the manifest's `[features]` table, and the names in its
/// `default` list.
fn features() -> (Vec<String>, Vec<String>) {
    let manifest = include_str!("../Cargo.toml");
    let table = manifest
        .split("\n[features]\n")
        .nth(1)
        .expect("the manifest has a [features] table");
    let table = table.split("\n[").next().unwrap_or(table);
    let (default, flags) = table
        .split_once("default = [")
        .and_then(|(_, rest)| rest.split_once(']'))
        .expect("the [features] table has a default list");
    let quoted = |text: &str| -> Vec<String> {
        text.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    };
    let named = flags
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, _)| name.trim().to_owned())
        .collect();
    (named, quoted(default))
}

/// The feature names in a README table, from its first cell in backticks.
fn listed_under<'a>(readme: &'a str, heading: &str) -> Vec<&'a str> {
    let section = readme
        .split(heading)
        .nth(1)
        .unwrap_or_else(|| panic!("the README has a `{heading}` section"));
    let section = section.split("\n#").next().unwrap_or(section);
    section
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|line| line.split_once('`'))
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn the_readme_lists_every_feature_under_its_default() {
    let (flags, default) = features();
    assert!(flags.len() >= 15, "{flags:?}");
    let readme = include_str!("../README.md");
    let on = listed_under(readme, "### On by default");
    let opt_in = listed_under(readme, "### Opt-in");
    for flag in &flags {
        let expected = if default.contains(flag) { &on } else { &opt_in };
        assert!(
            expected.contains(&flag.as_str()),
            "the README lists `{flag}` in the wrong table or not at all"
        );
    }
    let listed = on.len() + opt_in.len();
    assert_eq!(
        listed,
        flags.len(),
        "the README lists a flag that isn't one"
    );
}

#[test]
fn the_opt_in_flags_are_the_ones_that_reach_outside_the_machine() {
    let (flags, default) = features();
    let opt_in: Vec<&str> = flags
        .iter()
        .filter(|flag| !default.contains(flag))
        .map(String::as_str)
        .collect();
    assert_eq!(opt_in, ["mcp", "vision", "web-fetch", "plugins"]);
}

/// Every capability, in the order every frontend registers them
/// (`capabilities::registry`, the one list).
#[cfg(all(
    feature = "io",
    feature = "code",
    feature = "permission",
    feature = "compaction",
    feature = "sanitizer",
    feature = "redaction",
    feature = "workspace-context",
    feature = "memory",
    feature = "grounding",
    feature = "tool-search",
    feature = "skills",
    feature = "mcp",
    feature = "vision",
    feature = "web-fetch",
    feature = "plugins",
))]
#[test]
fn every_feature_on_loads_every_capability_in_lulus_order() {
    let names: Vec<String> = crate::capabilities::enabled()
        .iter()
        .map(|capability| capability.name().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            "io-local",
            "code",
            "permission",
            "compaction",
            "sanitizer",
            "redaction",
            "workspace-context",
            "memory",
            "grounding",
            "web-fetch-direct",
            "tool-search",
            "skills",
            "mcp",
            "vision",
            "plugins",
        ]
    );
}

/// The registry registers what `enabled` builds, in the same order, and the
/// names `order` gives are the capabilities' own.
#[test]
fn the_registry_registers_what_enabled_builds_in_the_same_order() {
    let names = |capabilities: &[std::sync::Arc<dyn Capability>]| -> Vec<String> {
        capabilities
            .iter()
            .map(|capability| capability.name().to_owned())
            .collect()
    };
    let built = names(&crate::capabilities::enabled());
    let order: Vec<String> = crate::capabilities::order()
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(built, order);
    let registry = crate::capabilities::registry([]);
    let config = Config::default();
    let instances = agent::capabilities_core::instantiate_all(&config, &registry);
    assert_eq!(names(&instances), built);
}

/// A frontend that holds an instance (it reads its state, drives it) gets
/// that very instance from the registry, found by the capability's name.
#[cfg(feature = "memory")]
#[test]
fn a_shared_instance_is_the_one_every_factory_hands_out() {
    use std::sync::Arc;

    let memory: Arc<dyn Capability> =
        Arc::new(crate::capabilities::memory::MemoryCapability::default());
    let registry = crate::capabilities::registry([Arc::clone(&memory)]);
    let config = Config::default();
    for _ in 0..2 {
        let handed = agent::capabilities_core::instantiate_all(&config, &registry)
            .into_iter()
            .find(|capability| capability.name() == "memory")
            .expect("memory is registered");
        assert!(Arc::ptr_eq(&handed, &memory));
    }
}

/// A frontend that builds the io capability on a project's sources hands it
/// in, and it wins over the entry's own `LocalIo::new()` (the process's
/// folder): every build gets its folders.
#[cfg(feature = "io")]
#[test]
fn a_shared_io_wins_over_the_entrys_own() {
    use std::sync::Arc;

    let folders = vec![
        std::path::PathBuf::from("/work/primary"),
        std::path::PathBuf::from("/work/source"),
    ];
    let io: Arc<dyn Capability> = Arc::new(
        crate::capabilities::io::LocalIo::with_workspace(folders.clone()).expect("two folders"),
    );
    let registry = crate::capabilities::registry([Arc::clone(&io)]);
    let config = Config::default();
    for _ in 0..2 {
        let handed = agent::capabilities_core::instantiate_all(&config, &registry)
            .into_iter()
            .find(|capability| capability.name() == "io-local")
            .expect("io is registered");
        assert!(Arc::ptr_eq(&handed, &io));
        assert_eq!(
            agent::capabilities_core::Provided::of(handed.as_ref())
                .take::<agent::capabilities_core::WorkspaceDirs>(),
            Some(folders.clone())
        );
    }
}

/// What the test tool takes.
#[derive(serde::Deserialize, ToolArgs)]
struct Echo {
    #[field(description = "The text to send back.")]
    text: String,
}

/// What the test tool returns.
#[derive(Clone, serde::Serialize, ToolResult)]
struct Echoed {
    #[field(description = "The text, sent back unchanged.")]
    text: String,
}

#[derive(Clone)]
struct Parrot;

impl Parrot {
    // `model` and `capabilities_core` are not dependencies of this crate:
    // they resolve through the prelude, as they do in an agent's crate.
    #[tool(
        name = "echo",
        description = "Send the text back.",
        verb = "Echo",
        target = "{text}",
        read_only
    )]
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "`#[tool]` takes an async method; this one has nothing to wait for"
    )]
    async fn echo(&self, args: Echo) -> Result<Echoed, String> {
        Ok(Echoed { text: args.text })
    }
}

#[tokio::test]
async fn a_tool_declared_through_the_prelude_joins_the_default_capabilities() {
    let tool = Parrot.echo_tool();
    assert!(tool.read_only);
    assert_eq!(tool.def.parameters["properties"]["text"]["type"], "string");
    // Its declared verb and target are what a frontend shows of a call.
    assert_eq!(
        tool.def.label(&serde_json::json!({"text": "hi"})).text(),
        "Echo hi"
    );
    let reply = (tool.handler)(
        CapabilityContext::detached(),
        serde_json::json!({"text": "hi"}),
    )
    .await
    .expect("the tool answers");
    assert_eq!(reply, "{\n  \"text\": \"hi\"\n}");

    let storage = tempfile::TempDir::new().expect("a storage directory");
    let bundle = crate::builder()
        .model("openai:fake".parse().expect("a model reference"))
        .tool(Parrot.echo_tool())
        .storage_dir(storage.path())
        .build()
        .expect("the agent builds");
    // Every enabled capability loads.
    let enabled = crate::capabilities::enabled();
    assert_eq!(bundle.capability_count(), enabled.len());
    let tools: Vec<String> = bundle
        .runner
        .tool_defs()
        .into_iter()
        .map(|def| def.name)
        .collect();
    assert!(tools.iter().any(|name| name == "echo"), "{tools:?}");
    #[cfg(feature = "io")]
    assert!(tools.iter().any(|name| name == "read"), "{tools:?}");
}

fn ten() -> u32 {
    10
}

/// Tool arguments that exercise what serde changes on the wire: a renamed
/// field, a defaulted one and one left out when empty.
#[derive(Serialize, Deserialize, ToolArgs)]
#[serde(rename_all = "camelCase")]
struct Filter {
    #[field(description = "The text to match.")]
    search_text: String,
    #[field(
        description = "How many matches to keep.",
        min = 1,
        max = 50,
        default = 10
    )]
    #[serde(default = "ten")]
    limit: u32,
    #[field(description = "A label, left out when empty.")]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    label: String,
}

#[test]
fn a_tool_argument_schema_follows_serde_and_the_field_attributes() {
    let schema = serde_json::to_value(schemars::schema_for!(Filter)).expect("a schema");
    let properties = &schema["properties"];
    // The wire names, not the Rust ones.
    assert!(properties.get("searchText").is_some(), "{schema}");
    assert!(properties.get("search_text").is_none(), "{schema}");
    assert_eq!(
        properties["searchText"]["description"],
        "The text to match."
    );
    assert_eq!(properties["limit"]["default"], 10);
    assert_eq!(properties["limit"]["minimum"], 1);
    assert_eq!(properties["limit"]["maximum"], 50);
    assert_eq!(
        properties["label"]["description"],
        "A label, left out when empty."
    );
    // Only the field without a serde default is required.
    assert_eq!(
        schema["required"],
        serde_json::json!(["searchText"]),
        "{schema}"
    );
}

/// A plugin's hooks run after every in-tree capability's, so `plugins` is the
/// last registration whatever else is on: pinned for the one build that has
/// every feature, as the order test above does, and for this build's own
/// flags.
#[cfg(feature = "plugins")]
#[test]
fn plugins_register_last_whatever_else_is_on() {
    let order = crate::capabilities::order();
    assert_eq!(order.last().copied(), Some("plugins"), "{order:?}");
    assert_eq!(order.iter().filter(|name| **name == "plugins").count(), 1);
    let built: Vec<String> = crate::capabilities::enabled()
        .iter()
        .map(|capability| capability.name().to_owned())
        .collect();
    assert_eq!(built.last().map(String::as_str), Some("plugins"));
}

/// What a turn adds to a session's trace record with what a real run sends:
/// the system prompt and the tool set of every capability this build
/// enables, the first turn carrying them, a later turn referring to them.
/// The sizes are printed (`--nocapture`) and held to a bound.
#[tokio::test]
async fn a_turns_record_costs_little_with_a_real_prompt_and_tool_set() {
    use std::time::Instant;

    use agent::turn::trace::RecordWriter;
    use agent::turn::Transcript;

    let storage = tempfile::TempDir::new().expect("a storage directory");
    let bundle = crate::builder()
        .model("openai:fake".parse().expect("a model reference"))
        .storage_dir(storage.path())
        .build()
        .expect("the agent builds");
    let (messages, tools, _) = bundle
        .runner
        .preview_request_parts(&CapabilityContext::detached(), &[])
        .await;
    let system = messages
        .first()
        .map(Message::text_content)
        .unwrap_or_default();
    let sent = |carried: bool| request_sent(&system, &tools, carried);
    let t0 = Instant::now();
    let mut transcript = Transcript::new();
    let mut writer = RecordWriter::new(None);
    let mut bytes = Vec::new();
    for (turn, carried) in [(0usize, true), (1, false)] {
        play_turn(&mut transcript, turn, carried, t0, &sent);
        let lines = writer.turn_lines(&transcript, turn, &format!("run-{turn}"));
        bytes.push(written_bytes(&lines, turn));
    }
    eprintln!(
        "record with a real prompt ({} B) and {} tools: first turn {} B, a later turn {} B",
        system.len(),
        tools.len(),
        bytes[0],
        bytes[1]
    );
    assert!(bytes[1] < 64 * 1024, "{bytes:?}");
    assert!(bytes[0] < 512 * 1024, "{bytes:?}");
}

/// What a request sends of `system` and `tools`, their text `carried` or
/// only their versions.
fn request_sent(system: &str, tools: &[ToolDef], carried: bool) -> agent::sent::RequestSent {
    use std::sync::Arc;

    use agent::sent::{RequestSent, SentText, SentTool, ToolText, Version};

    RequestSent {
        system: SentText {
            version: Version::of_text(system),
            bytes: system.len(),
            text: carried.then(|| Arc::from(system)),
        },
        blocks: Vec::new(),
        tools: tools
            .iter()
            .map(|def| SentTool {
                name: Arc::from(def.name.as_str()),
                version: Version::of_tool(&def.name, &def.description, &def.parameters),
                tool: carried.then(|| {
                    Arc::new(ToolText {
                        name: def.name.clone(),
                        description: def.description.clone(),
                        parameters: def.parameters.clone(),
                    })
                }),
            })
            .collect(),
        tail: Vec::new(),
        reasoning: None,
        max_tokens: None,
        tool_choice: agent::model::ToolChoice::Auto,
    }
}

/// Turn `turn` of the record, timed from `t0`: four requests (the first
/// carrying the prompt and tools when `carried`), each with a thought and two
/// reads, then the answer.
fn play_turn(
    transcript: &mut agent::turn::Transcript,
    turn: usize,
    carried: bool,
    t0: std::time::Instant,
    sent: &dyn Fn(bool) -> agent::sent::RequestSent,
) {
    use std::sync::Arc;
    use std::time::Duration;

    use agent::turn::UserMessage;
    use agent::AgentEvent;

    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let base = u64::try_from(turn).expect("small") * 100_000;
    transcript.begin_at(
        Some(UserMessage {
            text: "what does this module do?".to_string(),
            verb_len: None,
        }),
        at(base),
    );
    for n in 1..=4u32 {
        let ms = base + u64::from(n) * 1_000;
        let event = AgentEvent::RequestStart {
            n,
            model: "fake".to_string(),
            sent: Arc::new(sent(carried && n == 1)),
        };
        transcript.apply_at(&event, at(ms));
        let thought = AgentEvent::ThinkingDelta {
            data: "Read the module, then its tests.\n".to_string(),
        };
        transcript.apply_at(&thought, at(ms + 1));
        for index in 0..2 {
            let id = format!("call_{index}");
            let args = serde_json::json!({ "path": format!("src/module_{n}_{index}.rs") });
            transcript.apply_at(
                &AgentEvent::ToolStart {
                    name: "read".to_string(),
                    label: agent::capabilities_core::tool_label("read", &args),
                    args,
                    call_id: id.clone(),
                },
                at(ms + 2),
            );
            let result = serde_json::json!({
                "code": "ok",
                "data": { "lines": 212, "excerpt": "fn main() {}\n".repeat(150) },
            })
            .to_string();
            transcript.apply_at(
                &AgentEvent::ToolEnd {
                    call_id: id,
                    result,
                    held: None,
                },
                at(ms + 50),
            );
        }
    }
    transcript.apply_at(
        &AgentEvent::TextDelta {
            data: "It parses the config and hands it to the runtime.".to_string(),
        },
        at(base + 6_000),
    );
    transcript.apply_at(
        &AgentEvent::Done {
            input_tokens: 40_000,
            output_tokens: 900,
        },
        at(base + 6_100),
    );
    transcript.apply_at(&AgentEvent::TurnIdle, at(base + 6_200));
}

/// The bytes turn `turn`'s `lines` add to the record.
fn written_bytes(lines: &[agent::capabilities_core::TraceLine], turn: usize) -> usize {
    // Each version once a record, as memory writes it: the second turn
    // offers what the first wrote, and only its turn line is new.
    lines
        .iter()
        .filter(|line| {
            turn == 0
                || !matches!(
                    line.entry,
                    agent::capabilities_core::TraceEntry::Version { .. }
                )
        })
        .map(|line| serde_json::to_string(line).expect("a line").len() + 1)
        .sum()
}

/// What each capability says it is, in registration order: its name, kind,
/// group, whether it is locked, the name frontends show, and whether it
/// describes itself.
#[cfg(all(
    feature = "io",
    feature = "code",
    feature = "permission",
    feature = "compaction",
    feature = "sanitizer",
    feature = "redaction",
    feature = "workspace-context",
    feature = "memory",
    feature = "grounding",
    feature = "tool-search",
    feature = "skills",
    feature = "mcp",
    feature = "vision",
    feature = "web-fetch",
    feature = "plugins",
))]
#[test]
fn each_capability_is_what_it_says() {
    let said: Vec<String> = crate::capabilities::enabled()
        .iter()
        .map(|capability| {
            format!(
                "{} {:?} {:?} locked={} display={:?} described={}",
                capability.name(),
                capability.kind(),
                capability.group(),
                capability.locked(),
                capability.display_name(),
                !capability.description().is_empty(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            r#"io-local Slot("io") Core locked=true display="io" described=true"#,
            r#"code Open Tools locked=false display="code" described=true"#,
            r#"permission Slot("approval") Core locked=true display="permission" described=true"#,
            r#"compaction Open Context locked=false display="compaction" described=true"#,
            r#"sanitizer Open Core locked=false display="sanitizer" described=true"#,
            r#"redaction Mandatory Core locked=true display="redaction" described=true"#,
            r#"workspace-context Open Context locked=false display="workspace context" described=true"#,
            r#"memory Mandatory Context locked=true display="memory" described=true"#,
            r#"grounding Open Core locked=true display="grounding" described=true"#,
            r#"web-fetch-direct Slot("web-fetch") Web locked=false display="web fetch" described=true"#,
            r#"tool-search Open Tools locked=false display="tool search" described=true"#,
            r#"skills Open Tools locked=false display="skills" described=true"#,
            r#"mcp Open Tools locked=false display="mcp" described=true"#,
            r#"vision Open Tools locked=true display="vision" described=true"#,
            r#"plugins Open Tools locked=false display="plugins" described=true"#,
        ]
    );
}

/// The hook traits each capability names ([`Capability::hooks`]), in
/// registration order. A trait a capability implements and does not name is
/// never asked, so a name missing here is a hook that never fires.
#[cfg(all(
    feature = "io",
    feature = "code",
    feature = "permission",
    feature = "compaction",
    feature = "sanitizer",
    feature = "redaction",
    feature = "workspace-context",
    feature = "memory",
    feature = "grounding",
    feature = "tool-search",
    feature = "skills",
    feature = "mcp",
    feature = "vision",
    feature = "web-fetch",
    feature = "plugins",
))]
#[test]
fn each_capability_names_its_hooks() {
    const ALL: &[&str] = &[
        "turn",
        "request",
        "gates",
        "results",
        "finish",
        "slash",
        "lifecycle",
    ];
    let names: [(&str, &[&str]); 15] = [
        ("io-local", &[]),
        ("code", &[]),
        ("permission", &["gates"]),
        ("compaction", &[]),
        ("sanitizer", &["results", "finish"]),
        ("redaction", &["results"]),
        (
            "workspace-context",
            &["turn", "request", "gates", "results"],
        ),
        ("memory", &["request", "lifecycle"]),
        (
            "grounding",
            &["turn", "request", "gates", "results", "finish"],
        ),
        ("web-fetch-direct", &[]),
        ("tool-search", &["request", "results"]),
        ("skills", &["turn", "request", "slash"]),
        ("mcp", &["lifecycle"]),
        ("vision", &[]),
        ("plugins", ALL),
    ];
    let built = crate::capabilities::enabled();
    assert_eq!(built.len(), names.len());
    for (capability, (name, hooks)) in built.iter().zip(names) {
        assert_eq!(capability.name(), name);
        assert_eq!(capability.hooks().names(), hooks, "{name}");
    }
}

/// Every entry of the list builds a capability of the name it registers
/// under.
#[test]
fn every_entry_builds_a_capability_of_its_name() {
    let order = crate::capabilities::order();
    let built = crate::capabilities::enabled();
    assert_eq!(built.len(), order.len());
    for (name, capability) in order.into_iter().zip(&built) {
        assert_eq!(capability.name(), name, "the entry {name} builds another");
    }
}

/// Every entry of the list is named by its crate's `ID`, never by a text of
/// its own, so the name it registers under is the one its crate declares.
#[test]
fn every_entry_is_named_by_its_crates_id() {
    let source = include_str!("capabilities.rs");
    let list = source
        .split_once("fn entries()")
        .map(|(_, list)| list)
        .expect("capabilities.rs holds the list");
    let names: Vec<&str> = list
        .lines()
        .filter_map(|line| line.trim().strip_prefix("name: "))
        .collect();
    assert_eq!(names.len(), 15, "{names:?}");
    for name in names {
        let named_by = name
            .strip_suffix("::ID,")
            .unwrap_or_else(|| panic!("an entry is named `{name}`, not by its crate's ID"));
        assert!(
            !named_by.is_empty()
                && named_by
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch == '_'),
            "an entry is named `{name}`, not by its crate's ID"
        );
    }
}
