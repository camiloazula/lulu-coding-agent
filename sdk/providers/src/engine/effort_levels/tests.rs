//! The effort levels' tests: the levels each engine and model takes, and the level sent.

use super::*;
use serde_json::json;

fn entry(effort: &Value) -> Value {
    json!({"id": "m", "capabilities": {"effort": effort}})
}

#[test]
fn the_supported_levels_are_read_weakest_first() {
    let item = entry(&json!({
        "supported": true,
        "max": {"supported": true},
        "low": {"supported": true},
        "medium": {"supported": false},
        "high": {"supported": true},
        "xhigh": null,
    }));
    assert_eq!(
        anthropic_effort_levels(&item),
        Some(vec!["low", "high", "max"])
    );
}

#[test]
fn a_model_without_effort_takes_no_level() {
    let item = entry(&json!({"supported": false, "low": {"supported": false}}));
    assert_eq!(anthropic_effort_levels(&item), Some(Vec::new()));
}

#[test]
fn an_entry_that_does_not_say_which_levels_is_unknown() {
    assert_eq!(
        anthropic_effort_levels(&entry(&json!({"supported": true}))),
        None
    );
    assert_eq!(anthropic_effort_levels(&json!({"id": "m"})), None);
    assert_eq!(anthropic_effort_levels(&entry(&Value::Null)), None);
}

#[test]
fn a_level_moves_to_the_nearest_one_the_model_takes() {
    let anthropic = BackendProtocol::Anthropic;
    let accepted = ["low", "medium", "xhigh"];
    assert_eq!(clamp(anthropic, "medium", &accepted), Some("medium"));
    // `high` is not taken: the strongest below it.
    assert_eq!(clamp(anthropic, "high", &accepted), Some("medium"));
    assert_eq!(clamp(anthropic, "max", &accepted), Some("xhigh"));
    // Below everything accepted: the weakest above it.
    assert_eq!(clamp(anthropic, "low", &["high", "max"]), Some("high"));
    assert_eq!(clamp(anthropic, "high", &[]), None);
    // The scale is the protocol's own: `none` is OpenAI's, not Anthropic's.
    assert_eq!(clamp(anthropic, "none", &accepted), None);
    assert_eq!(
        clamp(BackendProtocol::OpenAi, "none", &accepted),
        Some("low")
    );
    assert_eq!(clamp(anthropic, "bogus", &accepted), None);
}

#[test]
fn the_wire_level_follows_the_published_list() {
    let endpoint = "http://127.0.0.1:9/effort-levels-test";
    let proto = BackendProtocol::Anthropic;
    let wire = |model: &str, level: &str| level_for_wire(proto, endpoint, model, None, &[], level);
    // Not read, nothing declared: lulu cannot back an effort, so none is sent.
    assert_eq!(wire("unread", "high"), None);
    remember(proto, endpoint, "partial", vec!["low", "medium"]);
    assert_eq!(wire("partial", "high").as_deref(), Some("medium"));
    // Weaker than everything the model takes: the weakest it takes.
    remember(proto, endpoint, "strong", vec!["high", "max"]);
    assert_eq!(wire("strong", "low").as_deref(), Some("high"));
    remember(proto, endpoint, "none", Vec::new());
    assert_eq!(wire("none", "high"), None);
}

/// The step is the wire level and the one under it, from the same answer as
/// `level_for_wire`: what the agent reads to tell a level the engine takes
/// from a hint it ignores, and to lower the effort one level.
#[test]
fn a_step_names_the_wire_level_and_the_one_below() {
    use model::{EffortStep, Engine};
    let endpoint = "http://127.0.0.1:9/effort-step";
    let proto = BackendProtocol::OpenAi;
    let step = |model: &str, engine: Option<Engine>, declared: &[&str], level: &str| {
        let declared: Vec<String> = declared.iter().map(|name| (*name).to_string()).collect();
        step_for_wire(proto, endpoint, model, engine, &declared, level)
    };
    // The incident's list: Ollama's `false, low, medium, high, xhigh, max`
    // as the protocol names it.
    remember(
        proto,
        endpoint,
        "qwen",
        vec!["low", "medium", "high", "xhigh"],
    );
    assert_eq!(
        step("qwen", Some(Engine::Ollama), &[], "xhigh"),
        Some(EffortStep {
            sent: "xhigh",
            below: Some("high")
        })
    );
    assert_eq!(
        step("qwen", Some(Engine::Ollama), &[], "low"),
        Some(EffortStep {
            sent: "low",
            below: None
        })
    );
    // `none` is a level the protocol names that the model does not take: it
    // is sent as the weakest one, and nothing is below that.
    assert_eq!(
        step("qwen", None, &[], "none"),
        Some(EffortStep {
            sent: "low",
            below: None
        })
    );
    // A level the model lacks is moved first, and the step is under that.
    remember(proto, endpoint, "gappy", vec!["low", "high"]);
    assert_eq!(
        step("gappy", None, &[], "medium"),
        Some(EffortStep {
            sent: "low",
            below: None
        })
    );
    assert_eq!(
        step("gappy", None, &[], "xhigh"),
        Some(EffortStep {
            sent: "high",
            below: Some("low")
        })
    );
    // `none` is never the level below: that turns thinking off.
    remember(proto, endpoint, "switch", vec!["none", "low", "high"]);
    assert_eq!(
        step("switch", None, &[], "low"),
        Some(EffortStep {
            sent: "low",
            below: None
        })
    );
    assert_eq!(
        step("switch", None, &[], "none"),
        Some(EffortStep {
            sent: "none",
            below: None
        })
    );
    // An engine that ignores the hint, a model with no effort, a model
    // nobody knows, and a level off the protocol's scale: no step.
    assert_eq!(step("qwen", Some(Engine::Omlx), &[], "high"), None);
    remember(proto, endpoint, "bare", Vec::new());
    assert_eq!(step("bare", None, &[], "high"), None);
    assert_eq!(step("unread", None, &[], "high"), None);
    assert_eq!(step("qwen", None, &[], "bogus"), None);
    // Declared levels are enough.
    assert_eq!(
        step("unread", None, &["low", "medium"], "xhigh"),
        Some(EffortStep {
            sent: "medium",
            below: Some("low")
        })
    );
}

/// The wire level and the step never disagree.
#[test]
fn the_step_sends_what_the_wire_level_sends() {
    let endpoint = "http://127.0.0.1:9/effort-step-agrees";
    for proto in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        remember(proto, endpoint, "m", vec!["low", "high"]);
        for level in crate::effort_levels(proto) {
            assert_eq!(
                step_for_wire(proto, endpoint, "m", None, &[], level).map(|step| step.sent),
                level_for_wire(proto, endpoint, "m", None, &[], level).as_deref(),
                "{proto:?} {level}"
            );
        }
        for model in ["unread", "bare"] {
            if model == "bare" {
                remember(proto, endpoint, model, Vec::new());
            }
            for level in crate::effort_levels(proto) {
                assert_eq!(
                    step_for_wire(proto, endpoint, model, None, &[], level).map(|step| step.sent),
                    level_for_wire(proto, endpoint, model, None, &[], level).as_deref()
                );
            }
        }
    }
}

/// The three sources, in order (#356): the engine's row, the model's own
/// list, then what the person declared; and nothing otherwise.
#[test]
fn the_levels_come_from_the_engine_then_the_list_then_the_person() {
    use model::Engine;
    let endpoint = "http://127.0.0.1:9/effort-levels-of";
    let proto = BackendProtocol::OpenAi;
    let of = |model: &str, engine: Option<Engine>, declared: &[&str]| {
        let declared: Vec<String> = declared.iter().map(|name| (*name).to_string()).collect();
        effort_levels_of(proto, endpoint, model, engine, &declared)
    };
    // Nobody knows, and nothing is declared.
    assert_eq!(of("m", None, &[]), EffortLevels::Unknown);
    assert_eq!(of("m", Some(Engine::Ollama), &[]), EffortLevels::Unknown);
    // The person declares: those the protocol names, in its order, any case.
    assert_eq!(
        of("m", None, &["High", " low ", "bogus"]),
        EffortLevels::Levels(vec!["low", "high"])
    );
    assert_eq!(of("m", None, &["bogus"]), EffortLevels::Unknown);
    // A published list wins over the declaration.
    remember(proto, endpoint, "listed", vec!["medium"]);
    assert_eq!(
        of("listed", None, &["low", "high"]),
        EffortLevels::Levels(vec!["medium"])
    );
    // A model whose list says it takes none is unsupported, whatever is declared.
    remember(proto, endpoint, "bare", Vec::new());
    assert_eq!(of("bare", None, &["low"]), EffortLevels::Unsupported);
    // An engine that ignores the hint wins over everything.
    assert_eq!(
        of("listed", Some(Engine::Omlx), &["low"]),
        EffortLevels::Unsupported
    );
    assert_eq!(
        of("m", Some(Engine::MlxLm), &["low"]),
        EffortLevels::Unsupported
    );
}

/// What goes on the wire is the same answer: a declared level is moved to
/// one the person declared, and nothing is sent where lulu cannot tell.
#[test]
fn a_declared_level_is_sent_and_an_unknown_model_is_sent_none() {
    let endpoint = "http://127.0.0.1:9/effort-levels-declared";
    let proto = BackendProtocol::OpenAi;
    let declared = vec!["low".to_string(), "medium".to_string()];
    let wire = |declared: &[String], level: &str| {
        level_for_wire(proto, endpoint, "m", None, declared, level)
    };
    assert_eq!(wire(&declared, "medium").as_deref(), Some("medium"));
    assert_eq!(wire(&declared, "xhigh").as_deref(), Some("medium"));
    assert_eq!(wire(&[], "medium"), None);
}

#[test]
fn openrouter_publishes_a_list_kept_to_the_levels_the_protocol_names() {
    let item = |efforts: Value| json!({"id": "m", "reasoning": {"supported_efforts": efforts}});
    assert_eq!(
        openrouter_effort_levels(&item(json!(["high", "low", "medium"]))),
        Some(vec!["low", "medium", "high"]),
        "in the protocol's order"
    );
    // A level the protocol has no name for is not offered; the rest are.
    assert_eq!(
        openrouter_effort_levels(&item(json!(["minimal", "low", "max"]))),
        Some(vec!["low"])
    );
    // Only such levels: unknown, not "none".
    assert_eq!(openrouter_effort_levels(&item(json!(["minimal"]))), None);
    // An empty list is a model with no effort control.
    assert_eq!(openrouter_effort_levels(&item(json!([]))), Some(Vec::new()));
    // No list, no reasoning object.
    assert_eq!(
        openrouter_effort_levels(&json!({"id": "m", "reasoning": {}})),
        None
    );
    assert_eq!(openrouter_effort_levels(&json!({"id": "m"})), None);
}

/// llama.cpp's `chat_template_caps` (#221): no level and no support is no
/// effort control; every level probed is no answer (the template writes
/// any string); a list that tells levels apart is read like any list; a
/// list that contradicts its flag, or no caps at all, is no answer.
#[test]
fn llama_cpp_props_are_levels_unless_every_probed_one_is_listed() {
    let props = |supported: Value, levels: Value| {
        json!({"chat_template_caps": {
            "supports_reasoning_effort": supported,
            "reasoning_effort_levels": levels,
        }})
    };
    assert_eq!(
        llama_cpp_effort_levels(&props(json!(false), json!([]))),
        Some(Vec::new())
    );
    let every = json!(["minimal", "low", "medium", "high", "xhigh", "max"]);
    assert_eq!(llama_cpp_effort_levels(&props(json!(true), every)), None);
    // In another order, or with a level llama.cpp may probe later.
    let more = json!(["max", "xhigh", "high", "medium", "low", "minimal", "ultra"]);
    assert_eq!(llama_cpp_effort_levels(&props(json!(true), more)), None);
    // The rule is tied to the probe set: five of the six is read as a list
    // that tells its levels apart.
    let five = json!(["low", "medium", "high", "xhigh", "max"]);
    assert_eq!(
        llama_cpp_effort_levels(&props(json!(true), five)),
        Some(vec!["low", "medium", "high", "xhigh"])
    );
    assert_eq!(
        llama_cpp_effort_levels(&props(json!(true), json!(["high", "low", "medium"]))),
        Some(vec!["low", "medium", "high"])
    );
    // `minimal` and `max` are not the protocol's names: left out.
    assert_eq!(
        llama_cpp_effort_levels(&props(json!(true), json!(["minimal", "low", "max"]))),
        Some(vec!["low"])
    );
    for (supported, levels) in [
        (json!(true), json!([])),
        (json!(false), json!(["low"])),
        (json!(null), json!(["low"])),
        (json!(true), json!(null)),
    ] {
        assert_eq!(
            llama_cpp_effort_levels(&props(supported.clone(), levels.clone())),
            None,
            "{supported} {levels}"
        );
    }
    assert_eq!(llama_cpp_effort_levels(&json!({})), None);
}

/// A server restarted with another model under the same name: what the
/// new `/props` says replaces the old entry, and an answer lulu cannot use
/// removes it rather than leaving the first model's levels behind.
#[test]
fn a_llama_cpp_model_swap_does_not_keep_the_old_levels() {
    let (proto, endpoint) = (BackendProtocol::OpenAi, "http://127.0.0.1:9/llama-swap");
    let props = |supported: bool, levels: Value| {
        json!({"chat_template_caps": {
            "supports_reasoning_effort": supported,
            "reasoning_effort_levels": levels,
        }})
    };
    remember_llama_cpp(proto, endpoint, "local", &props(false, json!([])));
    assert_eq!(
        listed_effort_levels(proto, endpoint, "local"),
        Some(Vec::new())
    );
    let every = json!(["minimal", "low", "medium", "high", "xhigh", "max"]);
    remember_llama_cpp(proto, endpoint, "local", &props(true, every));
    assert_eq!(listed_effort_levels(proto, endpoint, "local"), None);
    remember_llama_cpp(
        proto,
        endpoint,
        "local",
        &props(true, json!(["low", "high"])),
    );
    assert_eq!(
        listed_effort_levels(proto, endpoint, "local"),
        Some(vec!["low", "high"])
    );
    remember_llama_cpp(proto, endpoint, "local", &json!({}));
    assert_eq!(listed_effort_levels(proto, endpoint, "local"), None);
}

fn ollama_show(name: &str) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines/ollama")
                .join(format!("{name}.json")),
        )
        .unwrap_or_else(|error| panic!("{name}: {error}")),
    )
    .unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// Ollama's `/api/show` names levels only for a model that defines them
/// (gpt-oss's `low`, `medium`, `high`); booleans are an on/off switch and
/// no level, and a body with no metadata is unknown.
#[test]
fn ollama_publishes_the_levels_a_model_defines() {
    assert_eq!(
        ollama_effort_levels(&ollama_show("api-show-thinking-levels")),
        Some(vec!["low", "medium", "high"])
    );
    for name in [
        "api-show-thinking-boolean",
        "api-show-thinking-unsupported",
        "api-show-thinking-capability-only",
        "api-show",
    ] {
        assert_eq!(ollama_effort_levels(&ollama_show(name)), None, "{name}");
    }
    // A level the protocol has no name for is dropped; none left is unknown.
    let values = |values: Value| ollama_effort_levels(&json!({"thinking": {"values": values}}));
    assert_eq!(values(json!([false, "high", "turbo"])), Some(vec!["high"]));
    assert_eq!(values(json!(["turbo"])), None);
}

/// A tag pulled again: what the new answer says replaces the old levels,
/// and an answer with none forgets them.
#[test]
fn an_ollama_model_swap_does_not_keep_the_old_levels() {
    let (proto, endpoint) = (BackendProtocol::OpenAi, "http://127.0.0.1:9/ollama-swap");
    remember_ollama(
        proto,
        endpoint,
        "m",
        &ollama_show("api-show-thinking-levels"),
    );
    assert_eq!(
        listed_effort_levels(proto, endpoint, "m"),
        Some(vec!["low", "medium", "high"])
    );
    remember_ollama(
        proto,
        endpoint,
        "m",
        &ollama_show("api-show-thinking-boolean"),
    );
    assert_eq!(listed_effort_levels(proto, endpoint, "m"), None);
}

/// Ollama: a levels model takes its levels; a boolean-only or
/// no-thinking one takes none whatever the person declared (its own
/// control says so); a model nothing is known about keeps the declaration.
#[test]
fn an_ollama_boolean_model_takes_no_level_whatever_is_declared() {
    use model::Engine;
    let (proto, endpoint) = (BackendProtocol::OpenAi, "http://127.0.0.1:9/ollama-levels");
    let declared = vec!["low".to_string(), "high".to_string()];
    let of =
        |model: &str| effort_levels_of(proto, endpoint, model, Some(Engine::Ollama), &declared);
    for (model, show) in [
        ("levels", "api-show-thinking-levels"),
        ("boolean", "api-show-thinking-boolean"),
        ("none", "api-show-thinking-unsupported"),
        ("capable", "api-show-thinking-capability-only"),
        ("bare", "api-show"),
    ] {
        let show = ollama_show(show);
        super::super::listed_thinking::remember_ollama(
            proto,
            endpoint,
            model,
            &show,
            Some("0.40.18"),
        );
        remember_ollama(proto, endpoint, model, &show);
    }
    assert_eq!(
        of("levels"),
        EffortLevels::Levels(vec!["low", "medium", "high"])
    );
    assert_eq!(of("boolean"), EffortLevels::Unsupported);
    assert_eq!(of("none"), EffortLevels::Unsupported);
    assert_eq!(of("bare"), EffortLevels::Levels(vec!["low", "high"]));
    // A capability-only model has an off switch but no published level:
    // the declaration applies as it does for a model with no metadata.
    assert_eq!(of("capable"), EffortLevels::Levels(vec!["low", "high"]));
    assert_eq!(of("unread"), EffortLevels::Levels(vec!["low", "high"]));
    assert_eq!(
        level_for_wire(
            proto,
            endpoint,
            "boolean",
            Some(Engine::Ollama),
            &declared,
            "high"
        ),
        None
    );
    assert_eq!(
        level_for_wire(
            proto,
            endpoint,
            "levels",
            Some(Engine::Ollama),
            &declared,
            "xhigh"
        )
        .as_deref(),
        Some("high")
    );
}

#[test]
fn lm_studio_options_are_levels_except_off_and_on() {
    let item = |options: Value| json!({"key": "m", "capabilities": {"reasoning": {"allowed_options": options}}});
    assert_eq!(
        lm_studio_effort_levels(&item(json!(["low", "medium", "high"]))),
        Some(vec!["low", "medium", "high"])
    );
    // `off` and `on` are another field's values, not an effort: such a
    // model is unknown (its request is not changed), not "takes none".
    for options in [json!(["off", "on"]), json!(["on"]), json!(["minimal"])] {
        assert_eq!(
            lm_studio_effort_levels(&item(options.clone())),
            None,
            "{options}"
        );
    }
    // The shared rule: a list that is only `none` once the rest is dropped
    // would move every level to `none`, which turns thinking off.
    assert_eq!(
        lm_studio_effort_levels(&item(json!(["none", "minimal"]))),
        None
    );
    assert_eq!(
        lm_studio_effort_levels(&item(json!(["none"]))),
        Some(vec!["none"])
    );
    assert_eq!(
        lm_studio_effort_levels(&item(json!(["off", "low", "on"]))),
        Some(vec!["low"])
    );
    assert_eq!(
        lm_studio_effort_levels(&json!({"key": "m", "capabilities": null})),
        None
    );
    assert_eq!(lm_studio_effort_levels(&json!({"key": "m"})), None);
}

/// A level that is not one of the protocol's (a typo, or another
/// protocol's) is passed on as it is for the backend to refuse, not moved
/// to a level nobody asked for.
#[test]
fn a_level_the_protocol_does_not_name_is_passed_on_to_be_refused() {
    let endpoint = "http://127.0.0.1:9/effort-levels-refused";
    let proto = BackendProtocol::Anthropic;
    remember(proto, endpoint, "partial", vec!["low", "medium"]);
    for level in ["bogus", "none"] {
        assert_eq!(
            level_for_wire(proto, endpoint, "partial", None, &[], level).as_deref(),
            Some(level)
        );
    }
}

/// Splash lists the levels a model's template distinguishes under
/// `reasoning.efforts`; an empty list is a model for which a level decides
/// nothing (it does not think, thinks whatever the level, or the server
/// fixes the level), so none is offered.
#[test]
fn splash_publishes_its_levels_per_model() {
    let item = |reasoning: Value| json!({"id": "m", "reasoning": reasoning});
    let listed =
        item(json!({"thinks": true, "efforts": ["low", "medium", "xhigh"], "default": "xhigh"}));
    assert_eq!(
        splash_chat_effort_levels(&listed),
        Some(vec!["low", "medium", "xhigh"])
    );
    assert_eq!(
        splash_messages_effort_levels(&listed),
        Some(vec!["low", "medium", "xhigh"])
    );
    let none = item(json!({"thinks": null, "efforts": [], "default": null}));
    assert_eq!(splash_chat_effort_levels(&none), Some(Vec::new()));
    assert_eq!(splash_messages_effort_levels(&none), Some(Vec::new()));
    let bare = json!({"id": "m"});
    assert_eq!(splash_chat_effort_levels(&bare), None);
    assert_eq!(splash_messages_effort_levels(&bare), None);
    // Each protocol keeps the levels of its own scale: Chat has no `minimal`
    // or `max`, Messages has no `none`, `minimal`.
    let low_end = item(json!({"efforts": ["minimal", "high", "max"]}));
    assert_eq!(splash_chat_effort_levels(&low_end), Some(vec!["high"]));
    assert_eq!(
        splash_messages_effort_levels(&low_end),
        Some(vec!["high", "max"])
    );
    let only_minimal = item(json!({"efforts": ["minimal"]}));
    assert_eq!(splash_messages_effort_levels(&only_minimal), None);
    assert_eq!(splash_chat_effort_levels(&only_minimal), None);
}
