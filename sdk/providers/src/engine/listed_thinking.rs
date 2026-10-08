//! The thinking control a cloud's model list publishes, per model
//! (`docs/design/engines.md`, "The clouds' per-model thinking (#323)").
//!
//! Anthropic and `OpenRouter` record how a request may control thinking per
//! model, so the engine profile (one per engine) holds none for them and an
//! adapter writing a per-engine fact would send a rejected request on every
//! step for a model that does not take it. Instead the model list is read
//! once per model, in the background and fail soft, and what it publishes is
//! kept here, tagged *documented* (the API's published answer, not a live run
//! of the request; D2 of epic #218). A model whose entry lists nothing is not
//! here, and a model not here sends today's request (D1).
//!
//! `OpenAI`'s model list publishes no capability at all (its per-model
//! `reasoning_effort` values are on the model pages), so nothing is read
//! for it and it stays unknown.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use model::{BackendProtocol, Fact, ThinkingControl};
use serde_json::Value;

type Key = (BackendProtocol, String, String);

/// What each endpoint's model list said about each model's thinking.
static LISTED: OnceLock<RwLock<HashMap<Key, ThinkingControl>>> = OnceLock::new();

fn listed_map() -> &'static RwLock<HashMap<Key, ThinkingControl>> {
    LISTED.get_or_init(|| RwLock::new(HashMap::new()))
}

fn key(protocol: BackendProtocol, endpoint: &str, model: &str) -> Key {
    (
        protocol,
        endpoint.trim_end_matches('/').to_string(),
        model.to_string(),
    )
}

/// Keep what a model list published for `model`; a newer reading replaces an
/// older one.
#[cfg(test)]
pub(crate) fn remember(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    control: ThinkingControl,
) {
    if let Ok(mut guard) = listed_map().write() {
        guard.insert(key(protocol, endpoint, model), control);
    }
}

/// What the endpoint's model list published for `model`, once it was read
/// and listed one.
pub(crate) fn listed(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
) -> Option<ThinkingControl> {
    listed_map()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(protocol, endpoint, model)).copied())
}

/// The `supported` flag of `value` when it is an object that has one.
fn supported(value: Option<&Value>) -> Option<bool> {
    value?.get("supported")?.as_bool()
}

/// The control one entry of Anthropic's model list publishes
/// (`capabilities.thinking.types` and `capabilities.effort`), `None` when the
/// entry lists no thinking capability.
///
/// A model that lists the `enabled` type takes `thinking: {type: disabled}`
/// (the other value of the same parameter) and
/// `thinking: {type: enabled, budget_tokens}`, and its `disabled` does not
/// touch `output_config.effort`, so it has a toggle too. One that lists
/// `enabled` as unsupported (Opus 5.5: thinking is always on, `adaptive`
/// only) takes neither, and one that does not say is unknown. `effort` is the
/// model's `capabilities.effort.supported`, and a model that has one records
/// no cap (its effort level stays the knob).
pub(crate) fn anthropic_thinking(item: &Value) -> Option<ThinkingControl> {
    let capabilities = item.get("capabilities")?;
    let thinking = capabilities.get("thinking")?;
    if !thinking.is_object() {
        return None;
    }
    // A model with no thinking at all takes no thinking parameter.
    let takes_enabled = match supported(Some(thinking)) {
        Some(false) => Some(false),
        _ => supported(thinking.get("types").and_then(|types| types.get("enabled"))),
    };
    let documented = |value: Option<bool>| value.map_or(Fact::Unknown, Fact::Documented);
    let effort = supported(capabilities.get("effort"));
    // A model with an effort control keeps it as its knob: a `Capped` request
    // carries no effort level, so recording a cap for it would turn its
    // `output_config.effort` into a fixed thinking budget (D5). The cap is
    // recorded only where the model has no effort control to give up.
    let cap = match (takes_enabled, effort) {
        (Some(true), Some(true)) => Some(false),
        (taken, _) => taken,
    };
    Some(ThinkingControl {
        off: documented(takes_enabled),
        cap: documented(cap),
        effort: documented(effort),
        toggle: documented(takes_enabled),
    })
}

/// The control one entry of `OpenRouter`'s model list publishes
/// (`data[].reasoning`: `mandatory`, `supported_efforts`), `None` when the
/// entry has no `reasoning` object.
///
/// A model whose reasoning is not `mandatory` takes the request's
/// `reasoning: {enabled: false}`, independent of any effort; one whose is
/// mandatory takes no off switch. The object lists no cap, so none is
/// recorded.
pub(crate) fn openrouter_thinking(item: &Value) -> Option<ThinkingControl> {
    let reasoning = item.get("reasoning")?;
    if !reasoning.is_object() {
        return None;
    }
    let can_turn_off = reasoning
        .get("mandatory")
        .and_then(Value::as_bool)
        .map(|mandatory| !mandatory);
    let efforts = reasoning
        .get("supported_efforts")
        .and_then(Value::as_array)
        .map(|efforts| !efforts.is_empty());
    let documented = |value: Option<bool>| value.map_or(Fact::Unknown, Fact::Documented);
    Some(ThinkingControl {
        off: documented(can_turn_off),
        cap: Fact::Unknown,
        effort: documented(efforts),
        toggle: documented(can_turn_off),
    })
}

/// Keep what every entry of a model list published, read with `read`, for the
/// models of `endpoint`: an entry that lists nothing is kept as unknown (the
/// same as not being here, but it says the list was read). Returns how many
/// entries were kept.
pub(crate) fn remember_list(
    protocol: BackendProtocol,
    endpoint: &str,
    list: &Value,
    read: fn(&Value) -> Option<ThinkingControl>,
) -> usize {
    let Some(items) = list.get("data").and_then(Value::as_array) else {
        return 0;
    };
    let entries: Vec<(Key, ThinkingControl)> = items
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?;
            Some((
                key(protocol, endpoint, id),
                read(item).unwrap_or(ThinkingControl::UNKNOWN),
            ))
        })
        .collect();
    let kept = entries.len();
    if let Ok(mut guard) = listed_map().write() {
        guard.extend(entries);
    }
    kept
}

/// The endpoints whose whole catalog was read (`OpenRouter`'s is large, so it
/// is read once per endpoint, whichever models it names).
static CATALOGS: OnceLock<RwLock<std::collections::HashSet<(BackendProtocol, String)>>> =
    OnceLock::new();

fn catalogs() -> &'static RwLock<std::collections::HashSet<(BackendProtocol, String)>> {
    CATALOGS.get_or_init(|| RwLock::new(std::collections::HashSet::new()))
}

/// Whether `endpoint`'s catalog was read.
pub(crate) fn catalog_read(protocol: BackendProtocol, endpoint: &str) -> bool {
    let (protocol, endpoint, _) = key(protocol, endpoint, "");
    catalogs()
        .read()
        .is_ok_and(|guard| guard.contains(&(protocol, endpoint)))
}

/// Note that `endpoint`'s catalog was read.
pub(crate) fn mark_catalog_read(protocol: BackendProtocol, endpoint: &str) {
    let (protocol, endpoint, _) = key(protocol, endpoint, "");
    if let Ok(mut guard) = catalogs().write() {
        guard.insert((protocol, endpoint));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    use Fact::{Documented as D, Unknown as U};

    /// Anthropic's recorded list: Opus 5.5 lists `enabled` unsupported (it
    /// thinks always, adaptively) so it takes no off and no cap; Haiku 4.5
    /// lists it supported and takes both, with no effort control.
    #[test]
    fn anthropic_lists_thinking_per_model() {
        let list = json("anthropic/models.json");
        assert_eq!(
            anthropic_thinking(entry(&list, "claude-opus-5-5")),
            Some(ThinkingControl {
                off: D(false),
                cap: D(false),
                effort: D(true),
                toggle: D(false),
            })
        );
        // Sonnet 4.6 lists both `enabled` and an effort control: it keeps its
        // effort as the knob, so it takes the off switch but records no cap.
        let sonnet = anthropic_thinking(entry(&list, "claude-sonnet-4-6")).expect("listed");
        assert_eq!(
            sonnet,
            ThinkingControl {
                off: D(true),
                cap: D(false),
                effort: D(true),
                toggle: D(true),
            }
        );
        let haiku = anthropic_thinking(entry(&list, "claude-haiku-4-5-20251001")).expect("listed");
        assert_eq!(
            haiku,
            ThinkingControl {
                off: D(true),
                cap: D(true),
                effort: D(false),
                toggle: D(true),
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
        assert_eq!((control.off, control.cap), (D(false), D(false)));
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
                off: D(true),
                cap: U,
                effort: D(true),
                toggle: D(true),
            }
        );
        assert!(optional.has_off_switch());
        let mandatory =
            openrouter_thinking(entry(&list, "deepseek/deepseek-r1")).expect("mandatory");
        assert_eq!((mandatory.off, mandatory.toggle), (D(false), D(false)));
        assert!(!mandatory.has_off_switch());
        assert_eq!(openrouter_thinking(entry(&list, "openai/gpt-4")), None);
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
        assert!(read("claude-haiku-4-5-20251001").is_some_and(|c| c.has_off_switch()));
        assert!(read("claude-opus-5-5").is_some_and(|c| !c.has_off_switch()));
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
}
