//! The thinking control each cloud lists per model, and how it is remembered.

use super::*;
use serde_json::json;

fn json(path: &str) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines")
                .join(path),
        )
        .unwrap_or_else(|error| panic!("{path}: {error}")),
    )
    .unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn entry<'a>(list: &'a Value, id: &str) -> &'a Value {
    list["data"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == id))
        .unwrap_or_else(|| panic!("{id} is not in the recorded list"))
}

use Fact::{Documented, Unknown};

/// An Ollama version that publishes the `thinking` field (the local one).
const NEW: &str = "0.40.18";

/// Anthropic's recorded list: Opus 5.5 lists `enabled` unsupported (it
/// thinks always, adaptively) so it takes no off and no cap; Haiku 4.5
/// lists it supported and takes both, with no effort control.
#[test]
fn anthropic_lists_thinking_per_model() {
    let list = json("anthropic/models.json");
    assert_eq!(
        anthropic_thinking(entry(&list, "claude-opus-5-5")),
        Some(ThinkingControl {
            off: Documented(false),
            token_limit: Documented(false),
            effort: Documented(true),
            toggle: Documented(false),
        })
    );
    // Sonnet 4.6 lists both `enabled` and an effort control: it keeps its
    // effort as the knob, so it takes the off switch but records no cap.
    let sonnet = anthropic_thinking(entry(&list, "claude-sonnet-4-6")).expect("listed");
    assert_eq!(
        sonnet,
        ThinkingControl {
            off: Documented(true),
            token_limit: Documented(false),
            effort: Documented(true),
            toggle: Documented(true),
        }
    );
    let haiku = anthropic_thinking(entry(&list, "claude-haiku-4-5-20251001")).expect("listed");
    assert_eq!(
        haiku,
        ThinkingControl {
            off: Documented(true),
            token_limit: Documented(true),
            effort: Documented(false),
            toggle: Documented(true),
        }
    );
    assert!(haiku.has_off_switch());
}

/// An entry that lists no thinking capability, or a type it does not
/// say, records nothing: unknown is today's request.
#[test]
fn an_anthropic_entry_that_lists_nothing_is_unknown() {
    let silent = serde_json::json!({ "id": "m", "max_tokens": 1 });
    assert_eq!(anthropic_thinking(&silent), None);
    let null = serde_json::json!({ "id": "m", "capabilities": { "thinking": null } });
    assert_eq!(anthropic_thinking(&null), None);
    let vague = serde_json::json!({
        "id": "m",
        "capabilities": { "thinking": { "supported": true, "types": {} } }
    });
    let control = anthropic_thinking(&vague).expect("a thinking object");
    assert_eq!(control, ThinkingControl::UNKNOWN);
    // A model with no thinking takes no thinking parameter.
    let none = serde_json::json!({
        "id": "m",
        "capabilities": { "thinking": { "supported": false } }
    });
    let control = anthropic_thinking(&none).expect("a thinking object");
    assert_eq!(
        (control.off, control.token_limit),
        (Documented(false), Documented(false))
    );
    assert!(!control.has_off_switch());
}

/// `OpenRouter`'s recorded catalog: a model whose reasoning is not
/// mandatory takes the off switch; a mandatory one does not; one with no
/// `reasoning` object lists nothing. No cap is ever recorded.
#[test]
fn openrouter_lists_reasoning_per_model() {
    let list = json("openrouter/models-reasoning.json");
    let optional = openrouter_thinking(entry(&list, "anthropic/claude-haiku-4.5"))
        .expect("optional reasoning");
    assert_eq!(
        optional,
        ThinkingControl {
            off: Documented(true),
            token_limit: Unknown,
            effort: Documented(true),
            toggle: Documented(true),
        }
    );
    assert!(optional.has_off_switch());
    let mandatory = openrouter_thinking(entry(&list, "deepseek/deepseek-r1")).expect("mandatory");
    assert_eq!(
        (mandatory.off, mandatory.toggle),
        (Documented(false), Documented(false))
    );
    assert!(!mandatory.has_off_switch());
    assert_eq!(openrouter_thinking(entry(&list, "openai/gpt-4")), None);
}

/// What a model's list says it takes: an off switch, named levels, both or
/// neither.
enum Lists {
    Toggle,
    Levels,
    Neither,
    LevelsAndOff,
}

/// Ollama's `/api/show` `thinking.values`, per shape: booleans alone are
/// a toggle (or nothing to control), named levels with no `false` cannot
/// be disabled, and an answer with no `thinking` object is unknown.
#[test]
fn ollama_lists_thinking_per_model() {
    let control = |lists: Lists| {
        let (off, effort) = match lists {
            Lists::Toggle => (true, false),
            Lists::Levels => (false, true),
            Lists::Neither => (false, false),
            Lists::LevelsAndOff => (true, true),
        };
        ThinkingControl {
            off: Documented(off),
            token_limit: Unknown,
            effort: Documented(effort),
            toggle: Documented(off),
        }
    };
    let read = |name: &str| ollama_thinking(&json(&format!("ollama/{name}.json")), Some(NEW));
    assert_eq!(
        read("api-show-thinking-boolean"),
        Some(control(Lists::Toggle))
    );
    assert_eq!(
        read("api-show-thinking-levels"),
        Some(control(Lists::Levels))
    );
    assert_eq!(
        read("api-show-thinking-unsupported"),
        Some(control(Lists::Neither))
    );
    assert_eq!(read("api-show"), None, "no metadata is unknown");
    // No object but the `thinking` capability: the on/off switch the
    // OpenAI route gives every model, and nothing else.
    assert_eq!(
        read("api-show-thinking-capability-only"),
        Some(ThinkingControl {
            off: Documented(true),
            token_limit: Unknown,
            effort: Documented(true),
            toggle: Documented(true),
        })
    );
    let values =
        |values: Value| ollama_thinking(&json!({"thinking": {"values": values}}), Some(NEW));
    assert_eq!(
        values(json!([false, "low", "high"])),
        Some(control(Lists::LevelsAndOff))
    );
    assert_eq!(values(json!([true])), Some(control(Lists::Neither)));
    assert_eq!(values(json!(["low"])), Some(control(Lists::Levels)));
    for unreadable in [json!([]), json!("low"), json!([1, null, ""]), Value::Null] {
        assert_eq!(values(unreadable.clone()), None, "{unreadable}");
    }
    assert_eq!(ollama_thinking(&json!({"thinking": "on"}), Some(NEW)), None);
    assert_eq!(
        ollama_thinking(&json!({"thinking": {"default": true}}), Some(NEW)),
        None
    );
    assert!(
        read("api-show-thinking-boolean").is_some_and(|read_control| read_control.has_off_switch())
    );
    assert!(
        read("api-show-thinking-levels").is_some_and(|read_control| !read_control.has_off_switch())
    );
    assert!(read("api-show-thinking-capability-only")
        .is_some_and(|read_control| read_control.has_off_switch()));
}

/// A missing `thinking` object is a signal only from an Ollama that has
/// the field (v0.34.3, first with it, and later); an older, unknown or
/// unreadable version reads the same body as today (no control), and a
/// `thinking` object is read whatever the version.
#[test]
fn a_missing_thinking_object_needs_a_server_that_publishes_it() {
    let body = json("ollama/api-show-thinking-capability-only.json");
    let read = |version: Option<&str>| ollama_thinking(&body, version);
    for version in [
        "0.34.3",
        "0.34.3-rc0",
        "v0.35.0",
        "0.40.18",
        "1.0.0",
        " 0.40.18 ",
    ] {
        assert!(
            read(Some(version)).is_some_and(|control| control.has_off_switch()),
            "{version}"
        );
    }
    for version in [
        "0.34.2", "0.33.99", "0.0.0", "0.34", "0.34.x", "dev", "", "latest",
    ] {
        assert_eq!(read(Some(version)), None, "{version}");
    }
    assert_eq!(read(None), None, "no version read");
    // An object is read on any version, and no capability is no signal.
    let levels = json("ollama/api-show-thinking-levels.json");
    assert!(ollama_thinking(&levels, None).is_some());
    assert_eq!(
        ollama_thinking(&json("ollama/api-show.json"), Some(NEW)),
        None
    );
}

/// The `thinking` object wins over the capability list, and the capability
/// list alone decides only when it names `thinking`: a levels model that
/// also lists the capability (gpt-oss) still has no off switch, and so does
/// a `[true]` or `[false]` one; an unreadable object falls back to the
/// capability; a body with neither, or with other capabilities only, is
/// unknown.
#[test]
fn the_thinking_object_wins_over_the_capability() {
    let capabilities = json!(["completion", "tools", "thinking"]);
    let show = |thinking: Value, capabilities: &Value| {
        let mut body = json!({ "capabilities": capabilities });
        if !thinking.is_null() {
            body["thinking"] = thinking;
        }
        ollama_thinking(&body, Some(NEW))
    };
    let switch = |control: Option<ThinkingControl>| {
        control.map(|listed_control| listed_control.has_off_switch())
    };
    let levels = json!({"values": ["low", "medium", "high"], "default": "medium"});
    let control = show(levels, &capabilities).expect("levels");
    assert!(!control.has_off_switch());
    assert_eq!(control.effort, Documented(true));
    for values in [json!({"values": [true]}), json!({"values": [false]})] {
        assert_eq!(switch(show(values, &capabilities)), Some(false));
    }
    assert_eq!(
        switch(show(json!({"values": [true, false]}), &capabilities)),
        Some(true)
    );
    // The object lists no value, or is not one: the capability decides.
    for unreadable in [
        json!({"default": true}),
        json!({"values": []}),
        json!({"values": [1, null, ""]}),
        json!("on"),
    ] {
        assert_eq!(
            switch(show(unreadable.clone(), &capabilities)),
            Some(true),
            "{unreadable}"
        );
        assert_eq!(show(unreadable.clone(), &json!(["completion"])), None);
    }
    // No `thinking` capability and no object: unknown.
    assert_eq!(show(Value::Null, &json!(["completion", "tools"])), None);
    assert_eq!(show(Value::Null, &json!([])), None);
    assert_eq!(ollama_thinking(&json!({}), Some(NEW)), None);
    // A capabilities field that is not a list of strings says nothing.
    for odd in [
        json!("thinking"),
        json!({"thinking": true}),
        json!([1, null]),
    ] {
        assert_eq!(show(Value::Null, &odd), None, "{odd}");
    }
}

/// A newer `/api/show` answer replaces an older one under the same name,
/// and one that says nothing forgets it (a tag pulled again).
#[test]
fn ollama_remembers_and_forgets_per_model() {
    let endpoint = "http://listed-thinking.test/ollama";
    let read = |model| listed(BackendProtocol::OpenAi, endpoint, model);
    let show = |name: &str| json(&format!("ollama/{name}.json"));
    remember_ollama(
        BackendProtocol::OpenAi,
        endpoint,
        "m",
        &show("api-show-thinking-boolean"),
        Some(NEW),
    );
    assert!(read("m").is_some_and(|control| control.has_off_switch()));
    assert_eq!(read("other"), None);
    remember_ollama(
        BackendProtocol::OpenAi,
        endpoint,
        "m",
        &show("api-show-thinking-levels"),
        Some(NEW),
    );
    assert!(read("m")
        .is_some_and(|control| !control.has_off_switch() && control.effort == Documented(true)));
    remember_ollama(
        BackendProtocol::OpenAi,
        endpoint,
        "m",
        &show("api-show-thinking-capability-only"),
        Some(NEW),
    );
    assert!(read("m").is_some_and(|control| control.has_off_switch()));
    remember_ollama(
        BackendProtocol::OpenAi,
        endpoint,
        "m",
        &show("api-show-thinking-levels"),
        Some(NEW),
    );
    assert!(
        read("m").is_some_and(|control| !control.has_off_switch()),
        "an object replaces what the capability alone kept"
    );
    remember_ollama(
        BackendProtocol::OpenAi,
        endpoint,
        "m",
        &show("api-show"),
        Some(NEW),
    );
    assert_eq!(read("m"), None, "an answer with no metadata forgets");
    remember_ollama(
        BackendProtocol::OpenAi,
        endpoint,
        "m",
        &show("api-show-thinking-capability-only"),
        Some(NEW),
    );
    remember_ollama(
        BackendProtocol::OpenAi,
        endpoint,
        "m",
        &show("api-show"),
        Some(NEW),
    );
    assert_eq!(read("m"), None, "a capability-only switch is forgotten too");
}

/// A version that could not be read (a timeout while the server loads a
/// model) must not undo what an earlier reading kept: a switch stays when
/// the later answer has no object and no version, an older version that
/// was read does forget it, and an object replaces it whatever the
/// version.
#[test]
fn an_unread_version_keeps_what_was_kept() {
    let endpoint = "http://listed-thinking.test/ollama-version";
    let read = |model| listed(BackendProtocol::OpenAi, endpoint, model);
    let show = |name: &str| json(&format!("ollama/{name}.json"));
    let remember = |name: &str, version: Option<&str>| {
        remember_ollama(BackendProtocol::OpenAi, endpoint, "m", &show(name), version);
    };
    remember("api-show-thinking-capability-only", Some(NEW));
    assert!(read("m").is_some_and(|control| control.has_off_switch()));
    remember("api-show-thinking-capability-only", None);
    assert!(
        read("m").is_some_and(|control| control.has_off_switch()),
        "kept"
    );
    remember("api-show", None);
    assert!(
        read("m").is_some_and(|control| control.has_off_switch()),
        "kept"
    );
    remember("api-show-thinking-levels", None);
    assert!(
        read("m")
            .is_some_and(|control| !control.has_off_switch() && control.effort == Documented(true)),
        "an object replaces it"
    );
    remember("api-show-thinking-capability-only", Some(NEW));
    remember("api-show-thinking-capability-only", Some("0.34.2"));
    assert_eq!(read("m"), None, "a version that was read forgets it");
    // Nothing kept and no version: still nothing.
    remember("api-show-thinking-capability-only", None);
    assert_eq!(read("m"), None);
}

/// `OpenAI`'s recorded list publishes no capability: nothing to read.
#[test]
fn openai_lists_no_capability() {
    let list = json("openai/models.json");
    for item in list["data"].as_array().expect("models") {
        assert_eq!(anthropic_thinking(item), None);
        assert_eq!(openrouter_thinking(item), None);
    }
}

/// A list is kept per endpoint and model, and a newer reading replaces
/// an older one.
#[test]
fn a_list_is_remembered_per_endpoint_and_model() {
    let list = json("anthropic/models.json");
    let endpoint = "http://listed-thinking.test/a/";
    assert_eq!(
        remember_list(
            BackendProtocol::Anthropic,
            endpoint,
            &list,
            anthropic_thinking
        ),
        3
    );
    let read = |model| {
        listed(
            BackendProtocol::Anthropic,
            "http://listed-thinking.test/a",
            model,
        )
    };
    assert!(read("claude-haiku-4-5-20251001").is_some_and(|control| control.has_off_switch()));
    assert!(read("claude-opus-5-5").is_some_and(|control| !control.has_off_switch()));
    assert_eq!(read("claude-unlisted"), None);
    assert_eq!(
        listed(
            BackendProtocol::Anthropic,
            "http://listed-thinking.test/b",
            "claude-opus-5-5"
        ),
        None,
        "another endpoint"
    );
    assert_eq!(
        listed(BackendProtocol::OpenAi, endpoint, "claude-opus-5-5"),
        None,
        "another protocol"
    );
    remember(
        BackendProtocol::Anthropic,
        endpoint,
        "claude-opus-5-5",
        ThinkingControl::UNKNOWN,
    );
    assert_eq!(read("claude-opus-5-5"), Some(ThinkingControl::UNKNOWN));
}
