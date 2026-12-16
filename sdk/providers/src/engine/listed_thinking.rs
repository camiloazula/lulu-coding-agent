//! The thinking control a cloud's model list publishes, per model
//! (`docs/design/engines.md`, "The clouds' per-model thinking").
//!
//! Anthropic and `OpenRouter` record how a request may control thinking per
//! model, so the engine profile (one per engine) holds none for them and an
//! adapter writing a per-engine fact would send a rejected request on every
//! step for a model that does not take it. Instead the model list is read
//! once per model, in the background and fail soft, and what it publishes is
//! kept here, tagged *documented* (the API's published answer, not a live run
//! of the request). A model whose entry lists nothing is not
//! here, and a model not here sends today's request.
//!
//! Ollama publishes the control per model too, in `POST /api/show`
//! (`thinking.values`, or only the `thinking` capability), read with the
//! limits ([`ollama_thinking`]).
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
    // A model with an effort control keeps it as its knob: a cap
    // recorded for it would add a fixed thinking budget (`thinking: {type:
    // enabled}`) to its `output_config.effort`. The cap is recorded only
    // where the model has no effort control to give up.
    let takes_limit = match (takes_enabled, effort) {
        (Some(true), Some(true)) => Some(false),
        (taken, _) => taken,
    };
    Some(ThinkingControl {
        off: documented(takes_enabled),
        token_limit: documented(takes_limit),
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
        token_limit: Fact::Unknown,
        effort: documented(efforts),
        toggle: documented(can_turn_off),
    })
}

/// The control Ollama's `POST /api/show` publishes for its model
/// (`thinking: {values, default}`, `ShowResponse.Thinking`, first in v0.34.3),
/// `None` when the answer has neither a usable `thinking` object nor the
/// `thinking` capability on a server new enough to publish the object.
///
/// `values` holds booleans (the model turns thinking on and off) and/or
/// model-defined level names (gpt-oss: `low`, `medium`, `high`). The
/// `/v1/chat/completions` route lulu sends `reasoning_effort` to maps `none`
/// to `false` for a model that lists `false` and takes a named level for one
/// that lists levels, so:
/// - `false` beside `true` or a level: an off switch and a toggle, and the
///   effort is the levels where it lists any;
/// - levels and no `false` (gpt-oss cannot be disabled): no off switch, effort;
/// - `[true]` or `[false]` alone: nothing to control, no effort.
///
/// A usable `thinking` object always wins. Without one, a model whose
/// `capabilities` list `"thinking"` (Ollama 0.40.18's `/api/show` for
/// `ornith-1.5:35b`, `qwen35moe`, answers `["tools", "thinking", ...]` and no
/// object) is a thinking model that publishes no control, and the answer is
/// [`capability_only_thinking`], but only when `version`, the server's
/// `/api/version`, is one that has the field (v0.34.3 and later,
/// [`has_thinking_field`]): before it no model has a `thinking` object, so a
/// missing one says nothing (gpt-oss, which cannot be disabled, lists the
/// capability there too). An unknown version (unreachable, unreadable) is the
/// same as an older one. An unreadable object (`values` missing, empty or
/// holding nothing usable) is the same as an absent one.
///
/// The `default` is not read: nothing acts on it. No cap is ever recorded.
pub(crate) fn ollama_thinking(show: &Value, version: Option<&str>) -> Option<ThinkingControl> {
    object_thinking(show).or_else(|| {
        (lists_thinking_capability(show) && version.is_some_and(has_thinking_field))
            .then(capability_only_thinking)
    })
}

/// Whether an Ollama `version` (`GET /api/version`: `0.40.18`, `0.34.3-rc0`)
/// is one whose `/api/show` has the `thinking` field: v0.34.3 and later
/// (v0.34.2's `ShowResponse` has none, v0.34.3-rc0's does). A version that
/// does not start with three numbers is not known to.
fn has_thinking_field(version: &str) -> bool {
    let numbers: Vec<u64> = version
        .trim()
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .take(3)
        .map_while(|part| part.parse().ok())
        .collect();
    matches!(numbers.as_slice(), [major, minor, patch] if (*major, *minor, *patch) >= (0, 34, 3))
}

/// What the `thinking` object of an `/api/show` answer says, `None` when it
/// is absent or lists no value.
fn object_thinking(show: &Value) -> Option<ThinkingControl> {
    let values = show.get("thinking")?.get("values")?.as_array()?;
    let has = |wanted: bool| values.iter().any(|value| value.as_bool() == Some(wanted));
    let has_levels = values
        .iter()
        .any(|value| value.as_str().is_some_and(|level| !level.is_empty()));
    let (has_false, has_true) = (has(false), has(true));
    if !(has_false || has_true || has_levels) {
        return None;
    }
    let can_turn_off = has_false && (has_true || has_levels);
    Some(ThinkingControl {
        off: Fact::Documented(can_turn_off),
        token_limit: Fact::Unknown,
        effort: Fact::Documented(has_levels),
        toggle: Fact::Documented(can_turn_off),
    })
}

/// Whether the answer's `capabilities` array lists `"thinking"`.
fn lists_thinking_capability(show: &Value) -> bool {
    show.get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|capability| capability.as_str() == Some("thinking"))
        })
}

/// The control of a model that lists the `thinking` capability but no
/// `thinking` object: an off switch and a toggle, no level, no cap.
///
/// Ollama's `OpenAI` route maps `reasoning_effort: "none"` to `think: false`
/// for every model, whatever it published (`openai/openai.go`
/// `ThinkingFromReasoningEffort`), and the one run on record
/// (`docs/design/engines/ollama.md`, "Measured": `none` gave no reasoning in
/// three runs on `ornith-1.5:35b`, `qwen35moe`) saw it turn thinking off. So
/// the switch is offered. It is tagged *documented*, not *measured*: the
/// mapping is read from the source and the run was on one model family, and
/// the profile promotes a fact to measured only when it was checked for the
/// thing it covers (here, every model that lists the capability). A model that
/// ignores `none` is bounded by the thinking-loop guard, not by this fact.
///
/// The levels stay unknown (no `thinking.values` names any, so
/// `ollama_effort_levels` keeps no entry and the person's declared
/// `effort_levels` apply as before), and the effort fact stays the engine
/// row's own, as it is for a model with no metadata, so nothing here changes
/// what a level does. The cap is unknown: Ollama has no thinking-budget field.
fn capability_only_thinking() -> ThinkingControl {
    ThinkingControl {
        off: Fact::Documented(true),
        token_limit: Fact::Unknown,
        effort: super::profile::engine_profile(model::Engine::Ollama)
            .thinking
            .effort,
        toggle: Fact::Documented(true),
    }
}

/// Whether an `/api/show` answer read from a server of `version` says enough
/// to replace or forget what was kept for its model: one with a usable
/// `thinking` object does, and so does any answer when the version was read
/// (a missing object is then a signal, or not, by the version). An answer with
/// no usable object and no version (`/api/version` timed out while the server
/// was loading a model, say) cannot tell a model that has no control from one
/// whose capability it could not read, so it leaves what was kept as it is.
pub(crate) fn ollama_answer_decides(show: &Value, version: Option<&str>) -> bool {
    version.is_some() || object_thinking(show).is_some()
}

/// Keep what Ollama's `/api/show` published for `model`, read from a server
/// of `version` (see [`ollama_thinking`]), and forget what was kept when it
/// says nothing: a tag pulled again is another model under the same name, so
/// it must not keep the first one's facts. An unread `version` with no usable
/// `thinking` object changes nothing ([`ollama_answer_decides`]).
pub(crate) fn remember_ollama(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    show: &Value,
    version: Option<&str>,
) {
    if !ollama_answer_decides(show, version) {
        return;
    }
    let Ok(mut guard) = listed_map().write() else {
        return;
    };
    let key = key(protocol, endpoint, model);
    match ollama_thinking(show, version) {
        Some(control) => guard.insert(key, control),
        None => guard.remove(&key),
    };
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
mod tests;
