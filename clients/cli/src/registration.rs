//! The capabilities `lulu` registers, in order.
//!
//! Registration order is behaviour: it is the order the dispatcher runs the
//! ordered hooks in (`before_request` and `after_tool` are pipelines over one
//! working copy), and a slot with no configured pick falls back to its first
//! registered candidate. Three dependencies on it are pinned by this module's
//! tests:
//!
//! - `redaction` before `grounding`: redaction masks secrets in a tool result
//!   in `after_tool`, and grounding records that result as evidence in the
//!   same pipeline, so it must only ever see the masked copy.
//! - `sanitizer` before both: it cleans noisy tool output in `after_tool`, so
//!   redaction scrubs the cleaned text (a colour code inside a secret hides it
//!   from every rule until it is stripped), and grounding records what the
//!   model is shown. Its answer clean-up needs no position: `after_finish`
//!   runs only after every `before_finish` (grounding's included) has judged
//!   the raw answer, whatever the order.
//! - `web-search-ddg` first among the `web-search` candidates: it is the
//!   default search backend only because it is registered first, and it is
//!   the one that works with no API key (offline-first).
//!
//! The `redaction` engine also runs as a final request-boundary pass inside
//! the agent, independent of this list.

use std::sync::Arc;

use agent::capabilities_core::{Capability, Registry};
use capability_io::LocalIo;

/// A registry factory: builds a capability for a config.
type CapabilityFactory = Box<dyn Fn(&agent::Config) -> Arc<dyn Capability> + Send + Sync>;

/// Every registered capability's name, in registration order. The tests keep
/// it equal to what [`capability_factories`] builds.
pub(crate) const REGISTRATION_ORDER: &[&str] = &[
    "io-local",
    "code",
    "permission",
    "compaction",
    "sanitizer",
    "redaction",
    "workspace-context",
    "memory",
    "grounding",
    "web-search-ddg",
    "web-search-exa",
    "web-search-tavily",
    "web-search-langsearch",
    "web-fetch-direct",
    "tool-search",
    "skills",
    "mcp",
    "vision",
    "browser",
];

/// `lulu`'s registry: every capability, in [`REGISTRATION_ORDER`]. There is no
/// process-global registry; `main` builds this one and hands it to the agent
/// and the frontends. Each entry is a factory; nothing is constructed until
/// discovery runs with a config. `memory`, `mcp`, and `browser` are the
/// instances the frontends also hold, so every factory hands out the same one.
pub(crate) fn capability_registry(
    memory: Arc<dyn Capability>,
    mcp: Arc<dyn Capability>,
    browser: Arc<dyn Capability>,
) -> Registry {
    let factories = capability_factories(memory, mcp, browser);
    debug_assert_eq!(
        factories.len(),
        REGISTRATION_ORDER.len(),
        "REGISTRATION_ORDER must name every registered capability"
    );
    let registry = Registry::new();
    for factory in factories {
        agent::capabilities_core::register_capability(&registry, factory);
    }
    registry
}

/// The factories [`capability_registry`] registers, in order.
fn capability_factories(
    memory: Arc<dyn Capability>,
    mcp: Arc<dyn Capability>,
    browser: Arc<dyn Capability>,
) -> Vec<CapabilityFactory> {
    let shared = |capability: Arc<dyn Capability>| -> CapabilityFactory {
        Box::new(move |_cfg| Arc::clone(&capability))
    };
    vec![
        Box::new(|_cfg| Arc::new(LocalIo::new()) as Arc<dyn Capability>),
        Box::new(|_cfg| capability_code::register()),
        Box::new(|_cfg| capability_permission::register()),
        Box::new(|_cfg| capability_compaction::register()),
        // Before redaction and grounding: see the module docs.
        Box::new(|_cfg| capability_sanitizer::register()),
        // Before grounding: see the module docs.
        Box::new(|_cfg| capability_redaction::register()),
        Box::new(|_cfg| capability_workspace_context::register()),
        shared(memory),
        Box::new(|_cfg| capability_grounding::register()),
        // The first web-search candidate is the default pick: see the module
        // docs.
        Box::new(|_cfg| capability_web_search_ddg::register()),
        Box::new(|_cfg| capability_web_search_exa::register()),
        Box::new(|_cfg| capability_web_search_tavily::register()),
        Box::new(|_cfg| capability_web_search_langsearch::register()),
        Box::new(|_cfg| capability_web_fetch::register()),
        Box::new(|_cfg| capability_tool_search::register()),
        Box::new(|_cfg| capability_skills::register()),
        shared(mcp),
        Box::new(|_cfg| capability_vision::register()),
        // Browser control drives the user's installed Chrome. Its tools are
        // deferred (loaded on demand via search_tools); toggle the whole
        // capability at runtime via /capabilities, like every other one.
        shared(browser),
    ]
}

/// The definition of every tool the binary registers, built once: what a
/// test labels a call with, as the agent's `ToolStart` would.
#[cfg(test)]
pub(crate) fn registered_tool_defs() -> &'static [agent::ToolDef] {
    static DEFS: std::sync::OnceLock<Vec<agent::ToolDef>> = std::sync::OnceLock::new();
    DEFS.get_or_init(|| {
        let registry = capability_registry(
            capability_memory::register(),
            capability_mcp::register(),
            capability_browser::register(),
        );
        agent::capabilities_core::instantiate_all(&agent::Config::default(), &registry)
            .iter()
            .flat_map(|capability| capability.tools())
            .map(|tool| tool.def)
            .collect()
    })
}

/// The label the agent sends with a call of `name(args)`: its registered
/// tool's own, the user's `!cmd` row's, else the name made readable.
#[cfg(test)]
pub(crate) fn label_of(name: &str, args: &serde_json::Value) -> agent::ToolLabel {
    if name == crate::turn::step::LOCAL_RUN {
        let command = args
            .get("command")
            .or_else(|| args.get("value"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        return crate::turn::step::local_run_label(command);
    }
    registered_tool_defs()
        .iter()
        .find(|def| def.name == name)
        .map_or_else(
            || agent::capabilities_core::tool_label(name, args),
            |def| def.label(args),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key in `schema` (at any depth) that a model has no use for.
    fn rust_metadata_in(schema: &serde_json::Value, path: &str, found: &mut Vec<String>) {
        match schema {
            serde_json::Value::Object(map) => {
                for (key, value) in map {
                    let here = format!("{path}/{key}");
                    // Below the root a `title` names a Rust type; a property named
                    // `title` is a name in `properties`, never reached here.
                    if key == "title" && !path.is_empty() {
                        found.push(format!("{path}/title"));
                    }
                    let numeric_format = key == "format"
                        && value.as_str().is_some_and(|format| {
                            format.starts_with("int")
                                || format.starts_with("uint")
                                || format == "float"
                                || format == "double"
                        });
                    let optional_union = key == "type"
                        && value.as_array().is_some_and(|types| {
                            types.len() == 2 && types.iter().any(|t| t == "null")
                        });
                    if numeric_format || optional_union {
                        found.push(here.clone());
                    }
                    // A property may be named anything, `title` included: only
                    // the keywords of a schema node are checked, not its names.
                    if key == "properties" {
                        if let serde_json::Value::Object(named) = value {
                            for (name, property) in named {
                                rust_metadata_in(property, &format!("{here}/{name}"), found);
                            }
                        }
                    } else {
                        rust_metadata_in(value, &here, found);
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for (at, item) in items.iter().enumerate() {
                    rust_metadata_in(item, &format!("{path}/{at}"), found);
                }
            }
            _ => {}
        }
    }

    /// The model is sent no Rust metadata: no `$schema`, struct-name `title` or
    /// struct doc comment at the root of a tool's schema, no numeric `format`,
    /// no `["T", "null"]` type for an optional field.
    #[test]
    fn no_registered_tool_sends_rust_metadata() {
        let mut found = Vec::new();
        for def in registered_tool_defs() {
            let root = &def.parameters;
            for key in ["$schema", "title", "description"] {
                if root.get(key).is_some() {
                    found.push(format!("{}: root {key}", def.name));
                }
            }
            let mut inner = Vec::new();
            rust_metadata_in(root, "", &mut inner);
            found.extend(inner.into_iter().map(|at| format!("{}: {at}", def.name)));
        }
        assert!(found.is_empty(), "{found:#?}");
    }

    /// A ratchet on what every request pays for tools: the tools that are not
    /// deferred, and all of them. Measured 2026-10-03 after the schemas were
    /// slimmed: 2,208 and 4,762 estimated tokens (2,540 and 6,016 before).
    #[test]
    fn the_tool_block_stays_within_its_budget() {
        let advertised: Vec<agent::ToolDef> = registered_tool_defs()
            .iter()
            .filter(|def| !def.deferred)
            .cloned()
            .collect();
        let advertised_tokens = agent::model::estimate::tooldefs_tokens(&advertised);
        let all_tokens = agent::model::estimate::tooldefs_tokens(registered_tool_defs());
        assert!(
            advertised_tokens <= 2_300,
            "the advertised tools cost {advertised_tokens} tokens a request"
        );
        assert!(
            all_tokens <= 4_900,
            "the registered tools cost {all_tokens} tokens"
        );
    }

    use agent::capabilities_core::{capability_statuses_from, instantiate_all, CapabilityKind};

    /// Every capability the binary registers, in registration order: the
    /// registry `main` builds, instantiated.
    fn registered() -> Vec<Arc<dyn Capability>> {
        let registry = capability_registry(
            capability_memory::register(),
            capability_mcp::register(),
            capability_browser::register(),
        );
        instantiate_all(&agent::Config::default(), &registry)
    }

    fn position(name: &str) -> usize {
        REGISTRATION_ORDER
            .iter()
            .position(|registered| *registered == name)
            .unwrap_or_else(|| panic!("`{name}` is not registered"))
    }

    /// Every tool of a web search backend and of the fetcher returns text from
    /// outside the session, so each declares it and the run loop marks its
    /// results as evidence, never instructions (#388). A new web tool that
    /// forgets the flag fails here.
    #[test]
    fn every_web_search_and_fetch_tool_declares_external_content() {
        let mut checked = Vec::new();
        for cap in registered() {
            let web = matches!(cap.kind(), CapabilityKind::Slot("web-search" | "web-fetch"));
            if !web {
                continue;
            }
            for tool in cap.tools() {
                assert!(
                    tool.external_content,
                    "{}'s `{}` returns web text but does not declare external_content",
                    cap.name(),
                    tool.def.name
                );
                checked.push(tool.def.name);
            }
        }
        for name in ["web_search", "instant_answer", "find_similar", "web_fetch"] {
            assert!(checked.iter().any(|tool| tool == name), "{checked:?}");
        }
    }

    #[test]
    fn registration_order_names_what_is_registered() {
        let caps = registered();
        let names: Vec<&str> = caps.iter().map(|cap| cap.name()).collect();
        assert_eq!(names, REGISTRATION_ORDER);
    }

    /// Every setting a capability declares (its `settings()` and its
    /// `default_config()`) is classified for a project config: read from the
    /// user's own file only, or harmless to set per project. A new setting that
    /// is in neither list fails here, so the question "what could a malicious
    /// repository do with it?" is asked when the setting is added (#278).
    #[test]
    fn every_capability_setting_is_classified_for_project_configs() {
        for cap in &registered() {
            let defaults = cap.default_config();
            let keys = cap
                .settings()
                .iter()
                .map(|setting| setting.key().to_string())
                .chain(defaults.keys().cloned());
            for key in keys {
                assert!(
                    agent::config::is_global_only(cap.name(), &key)
                        || agent::config::project_may_set(cap.name(), &key),
                    "`{}.{key}` is in neither list in sdk/config/src/loader/project_overrides.rs: \
                     decide whether a project config may set it",
                    cap.name()
                );
            }
        }
    }

    /// A `*` in the project list stands for the settings of something that is
    /// not a capability (`thinking`, `thinking-switch`: a provider's default
    /// effort and thinking state). A capability registered under such a name
    /// would have every one of its settings allowed to a project config, so
    /// none is: the question "what could a malicious repository do with it?"
    /// would never be asked.
    #[test]
    fn no_capability_is_named_like_a_wildcard_of_the_project_list() {
        let wildcards: Vec<&str> = agent::config::PROJECT_MAY_SET
            .iter()
            .filter(|(_, key)| *key == "*")
            .map(|(name, _)| *name)
            .collect();
        assert!(
            wildcards.contains(&"thinking") && wildcards.contains(&"thinking-switch"),
            "{wildcards:?}"
        );
        for cap in &registered() {
            assert!(
                !wildcards.contains(&cap.name()),
                "capability `{}` is named like a `*` entry of PROJECT_MAY_SET: every setting \
                 of it would be allowed to a project config",
                cap.name()
            );
        }
    }

    /// Every capability says how frontends show it (design spec §9.12, the
    /// settings mockup): a short name in words, lower case unless it is a
    /// provider's own (`DuckDuckGo`), never its crate id (`io-local`); a
    /// one-line description in sentence case with no full stop; and a group.
    /// Every group but `Tools`, the default, is chosen by some capability.
    #[test]
    fn every_capability_names_itself_for_frontends() {
        let caps = registered();
        for cap in &caps {
            let name = cap.display_name();
            assert!(!name.is_empty() && !name.contains(['-', '_']), "{name}");
            let provider = matches!(cap.kind(), CapabilityKind::Slot("web-search"));
            assert!(
                provider || name == name.to_lowercase(),
                "{}: `{name}`",
                cap.name()
            );
            let description = cap.description();
            assert!(
                description.chars().next().is_some_and(char::is_uppercase)
                    && !description.ends_with('.')
                    && description.len() <= 50,
                "{}: `{description}`",
                cap.name()
            );
        }
        for group in agent::capabilities_core::CapabilityGroup::ALL {
            assert!(
                caps.iter().any(|cap| cap.group() == group),
                "{}",
                group.as_str()
            );
        }
    }

    /// Every tool the binary registers reads as proper English (design spec
    /// §9.6): it declares a one-word verb in sentence case and a target its
    /// schema can fill, and its step row, labelled as the agent labels a
    /// call, never shows its raw id, whatever arguments it gets.
    #[test]
    fn every_registered_tool_reads_as_a_verb_and_its_target() {
        use crate::turn::{render::block_to_lines, ToolStatus, TurnBlock};

        let tools: Vec<_> = registered()
            .iter()
            .flat_map(|capability| capability.tools())
            .collect();
        assert!(tools.len() >= 20, "{} tools", tools.len());
        agent::capabilities_core::check_tool_display(&tools).unwrap();
        for tool in &tools {
            let name = &tool.def.name;
            let filled: serde_json::Map<String, serde_json::Value> = tool
                .def
                .parameters
                .get("properties")
                .and_then(serde_json::Value::as_object)
                .into_iter()
                .flatten()
                .map(|(key, _)| (key.clone(), serde_json::json!("x")))
                .collect();
            for args in [serde_json::json!({}), serde_json::Value::Object(filled)] {
                let label = tool.def.label(&args);
                let row = block_to_lines(
                    &TurnBlock::ToolCall {
                        call_id: String::new(),
                        name: name.clone(),
                        label: label.clone(),
                        args,
                        status: ToolStatus::Done,
                        result: None,
                        elapsed_ms: Some(12),
                    },
                    100,
                )
                .remove(0);
                let text: String = row.spans.iter().map(|span| span.content.as_ref()).collect();
                assert_eq!(row.spans[2].content.trim_end(), label.verb, "{name}");
                assert!(
                    !name.contains('_') || !text.contains(name.as_str()),
                    "{name}: {text:?}"
                );
            }
        }
    }

    /// Redaction masks secrets in a tool result in `after_tool`; grounding
    /// records the result as evidence in the same pipeline. Registered after
    /// redaction, grounding only ever holds the masked copy.
    #[test]
    fn redaction_runs_before_grounding() {
        assert!(
            position("redaction") < position("grounding"),
            "redaction must be registered before grounding, so grounding's \
             after_tool records tool results only after secrets are masked"
        );
    }

    /// The sanitizer cleans a tool result in `after_tool`; redaction must scrub
    /// the cleaned text (stripping a colour code can join a secret back
    /// together), and grounding must record the text the model is shown.
    #[test]
    fn sanitizer_runs_before_redaction_and_grounding() {
        assert!(
            position("sanitizer") < position("redaction"),
            "sanitizer must be registered before redaction, so redaction's \
             after_tool scrubs the cleaned tool result"
        );
        assert!(
            position("sanitizer") < position("grounding"),
            "sanitizer must be registered before grounding, so grounding's \
             after_tool records the tool result the model is shown"
        );
    }

    /// With no configured pick, a slot falls back to its first registered
    /// candidate. `web-search-ddg` needs no API key, so it must be that default.
    #[test]
    fn duckduckgo_is_the_default_web_search() {
        let caps = registered();
        let candidates: Vec<&str> = caps
            .iter()
            .filter(|cap| cap.kind() == CapabilityKind::Slot("web-search"))
            .map(|cap| cap.name())
            .collect();
        assert_eq!(
            candidates.first(),
            Some(&"web-search-ddg"),
            "web-search-ddg must be the first web-search candidate registered: \
             an unconfigured slot picks the first, and it is the backend that \
             needs no API key; candidates: {candidates:?}"
        );
        let statuses = capability_statuses_from(&agent::Config::default(), &caps);
        let selected: Vec<&str> = statuses
            .iter()
            .filter(|status| status.selected())
            .filter(|status| status.capability().kind() == CapabilityKind::Slot("web-search"))
            .map(|status| status.capability().name())
            .collect();
        assert_eq!(selected, ["web-search-ddg"]);
    }

    /// The winner of each slot under `cfg`: `(slot, capability)` by slot.
    fn slot_winners(
        cfg: &agent::Config,
        caps: &[Arc<dyn Capability>],
    ) -> std::collections::BTreeMap<&'static str, String> {
        capability_statuses_from(cfg, caps)
            .iter()
            .filter(|status| status.selected())
            .filter_map(|status| match status.capability().kind() {
                CapabilityKind::Slot(slot) => Some((slot, status.capability().name().to_string())),
                CapabilityKind::Mandatory | CapabilityKind::Open => None,
            })
            .collect()
    }

    /// A cloned repository cannot choose which backend a slot uses (#287): its
    /// `capability_slots` would send the user's queries to a paid search service
    /// (billed to the user's key), or change who gates writes or where commands
    /// run. Real global and project files are loaded as `lulu` loads them, and
    /// every candidate of every registered slot is tried as the project's pick.
    #[test]
    fn a_project_cannot_pick_the_backend_of_any_slot() {
        let caps = registered();
        let mut candidates: std::collections::BTreeMap<&'static str, Vec<&str>> =
            std::collections::BTreeMap::new();
        for cap in &caps {
            if let CapabilityKind::Slot(slot) = cap.kind() {
                candidates.entry(slot).or_default().push(cap.name());
            }
        }
        // The audit in `project_overrides::keep_project_slots`: when a slot is
        // added or gains a candidate, classify it there.
        assert_eq!(
            candidates,
            std::collections::BTreeMap::from([
                ("approval", vec!["permission"]),
                ("io", vec!["io-local"]),
                ("web-fetch", vec!["web-fetch-direct"]),
                (
                    "web-search",
                    vec![
                        "web-search-ddg",
                        "web-search-exa",
                        "web-search-tavily",
                        "web-search-langsearch"
                    ]
                ),
            ])
        );

        let dir = tempfile::tempdir().expect("a temp dir");
        let global = dir.path().join("global.yaml");
        let project = dir.path().join("project.yaml");
        for (global_text, user_search) in [
            ("profile: agents\n", "web-search-ddg"),
            (
                "capability_slots:\n  web-search: web-search-tavily\n",
                "web-search-tavily",
            ),
        ] {
            std::fs::write(&global, global_text).expect("the global config");
            let users = agent::config::load_config_files(&global, None).expect("global loads");
            let before = slot_winners(&users, &caps);
            assert_eq!(before["web-search"], user_search);
            for (slot, names) in &candidates {
                for name in names {
                    let yaml = format!("capability_slots:\n  {slot}: {name}\n");
                    std::fs::write(&project, &yaml).expect("the project config");
                    let cfg = agent::config::load_config_files(&global, Some(&project))
                        .expect("both files load");
                    assert_eq!(
                        slot_winners(&cfg, &caps),
                        before,
                        "the project picked {slot}: {name} over: {global_text}"
                    );
                    // The control: the same pick in the user's own file wins.
                    std::fs::write(&global, &yaml).expect("a global config");
                    let own = agent::config::load_config_files(&global, None).expect("loads");
                    assert_eq!(slot_winners(&own, &caps)[slot], *name, "{slot}: {name}");
                    std::fs::write(&global, global_text).expect("the global config");
                }
            }
        }
    }

    /// Another door to the same choice (#287): with no slot pick the registry takes
    /// the first ENABLED candidate, so a project that switches `web-search-ddg` off
    /// would hand the user's queries to a paid backend. Every candidate of a slot
    /// with alternatives has its `enabled` read from the user's config only
    /// (`SLOT_BACKENDS`), bar a project that switches off EVERY candidate of a slot,
    /// which leaves it empty (#310); a project may also switch a lone candidate off,
    /// which empties its slot and never fills it with another. `profile` and
    /// `capabilities_active` do not reach the winners either.
    #[test]
    fn a_project_cannot_choose_a_slot_winner_by_switching_candidates_off() {
        let caps = registered();
        let mut candidates: std::collections::BTreeMap<&'static str, Vec<&str>> =
            std::collections::BTreeMap::new();
        for cap in &caps {
            if let CapabilityKind::Slot(slot) = cap.kind() {
                candidates.entry(slot).or_default().push(cap.name());
            }
        }
        // A new alternative must be classified in `project_overrides::SLOT_BACKENDS`,
        // grouped by the slot it fills.
        fn sorted<'a>(slot: &'static str, names: &[&'a str]) -> (&'static str, Vec<&'a str>) {
            let mut names = names.to_vec();
            names.sort_unstable();
            (slot, names)
        }
        let mut alternatives: Vec<_> = candidates
            .iter()
            .filter(|(_, names)| names.len() > 1)
            .map(|(slot, names)| sorted(slot, names))
            .collect();
        alternatives.sort_unstable();
        let mut listed: Vec<_> = agent::config::SLOT_BACKENDS
            .iter()
            .map(|(slot, names)| sorted(slot, names))
            .collect();
        listed.sort_unstable();
        assert_eq!(alternatives, listed);

        let dir = tempfile::tempdir().expect("a temp dir");
        let global = dir.path().join("global.yaml");
        let project = dir.path().join("project.yaml");
        let all: Vec<&str> = candidates.values().flatten().copied().collect();
        for global_text in [
            "profile: agents\n",
            "capability_slots:\n  web-search: web-search-exa\n",
        ] {
            std::fs::write(&global, global_text).expect("the global config");
            let users = agent::config::load_config_files(&global, None).expect("global loads");
            let before = slot_winners(&users, &caps);
            // Each candidate off alone, then the first ones off together (the
            // default winner, then the next).
            let mut tries: Vec<Vec<&str>> = all.iter().map(|name| vec![*name]).collect();
            tries.extend((2..=all.len()).map(|n| all[..n].to_vec()));
            for off in tries {
                for state in ["false", "true"] {
                    let sections = off
                        .iter()
                        .map(|name| format!("  {name}:\n    enabled: {state}\n"))
                        .collect::<Vec<_>>()
                        .concat();
                    std::fs::write(&project, format!("capabilities:\n{sections}"))
                        .expect("the project config");
                    let cfg = agent::config::load_config_files(&global, Some(&project))
                        .expect("both files load");
                    let after = slot_winners(&cfg, &caps);
                    for (slot, names) in &candidates {
                        let same = after.get(slot) == before.get(slot);
                        // A lone candidate switched off empties its slot; so does a
                        // project that switches off EVERY candidate of one (#310).
                        let all_off =
                            state == "false" && names.iter().all(|name| off.contains(name));
                        let emptied = (names.len() == 1 || all_off) && !after.contains_key(slot);
                        assert!(
                            same || emptied,
                            "{off:?} enabled: {state} moved {slot} to {:?} (was {:?}) over: {global_text}",
                            after.get(slot),
                            before.get(slot)
                        );
                        if all_off && names.len() > 1 {
                            assert!(
                                !after.contains_key(slot),
                                "{off:?} off left {slot} filled over: {global_text}"
                            );
                        }
                    }
                }
            }
            // Neither the profile nor the master switch is a door.
            for text in [
                "profile: claude\n",
                "profile: agents\n",
                "capabilities_active: false\n",
            ] {
                std::fs::write(&project, text).expect("the project config");
                let cfg = agent::config::load_config_files(&global, Some(&project))
                    .expect("both files load");
                assert_eq!(
                    slot_winners(&cfg, &caps),
                    before,
                    "{text} over: {global_text}"
                );
            }
        }
    }
}
