//! The effort levels an engine's model list publishes, per model (#356).
//!
//! A model takes some of the levels a protocol names, and lulu offers and sends
//! only the ones it can back. Where an engine's model list says which
//! (Anthropic's `capabilities.effort`, `OpenRouter`'s `reasoning.supported_efforts`,
//! LM Studio's `capabilities.reasoning.allowed_options`, llama.cpp's
//! `/props` `chat_template_caps.reasoning_effort_levels`, Splash's
//! `reasoning.efforts`, Ollama's `/api/show` `thinking.values`), that list is
//! kept here, read in the background and fail soft with the thinking control
//! ([`super::listed_thinking`]) or the window, and is what the frontends offer
//! for that model. A model that is not listed, or an engine that lists none, has
//! no entry here: [`effort_levels_of`] then goes on to the levels the person
//! declared, and offers none if there are none. The protocol's own levels are
//! only the grammar a published or declared level is checked against. Nothing
//! here is typed in from a spec.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use model::BackendProtocol;
use serde_json::Value;

type Key = (BackendProtocol, String, String);

static LEVELS: OnceLock<RwLock<HashMap<Key, Vec<&'static str>>>> = OnceLock::new();

fn levels_map() -> &'static RwLock<HashMap<Key, Vec<&'static str>>> {
    LEVELS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn key(protocol: BackendProtocol, endpoint: &str, model: &str) -> Key {
    (
        protocol,
        endpoint.trim_end_matches('/').to_string(),
        model.to_string(),
    )
}

/// Keep `levels` as what the endpoint's list published for `model`.
pub(crate) fn remember(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    levels: Vec<&'static str>,
) {
    if let Ok(mut guard) = levels_map().write() {
        guard.insert(key(protocol, endpoint, model), levels);
    }
}

/// Keep the levels each entry of `list` publishes, read with `read`; an entry
/// that publishes none is not kept (it is unknown here).
pub(crate) fn remember_list(
    protocol: BackendProtocol,
    endpoint: &str,
    list: &Value,
    read: fn(&Value) -> Option<Vec<&'static str>>,
) {
    let Some(items) = list.get("data").and_then(Value::as_array) else {
        return;
    };
    for item in items {
        if let (Some(id), Some(levels)) = (item.get("id").and_then(Value::as_str), read(item)) {
            remember(protocol, endpoint, id, levels);
        }
    }
}

/// The levels `endpoint`'s model list published for `model`: `Some(empty)` for
/// a model that takes no effort, `None` when the list was not read, or listed
/// nothing about it.
#[must_use]
pub fn listed_effort_levels(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
) -> Option<Vec<&'static str>> {
    levels_map()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(protocol, endpoint, model)).cloned())
}

/// What a list that publishes `published` says about a model's levels on the
/// `OpenAI` protocol: those of `published` the protocol names, in its order
/// (weakest first), because a level it has no name for could not be sent
/// (`validate_effort`). One rule for every engine:
/// - an empty published list is a model with no effort control: `Some(empty)`;
/// - a list with nothing the protocol names (LM Studio's `off` and `on`, which
///   are another field's values, or only `minimal`) says nothing lulu can use:
///   `None`, unknown (the model has no answer from its list);
/// - a list that is `none` once the rest is dropped is `None` too, since every
///   chosen level would move to `none`, which turns thinking off.
fn published_levels(published: &[&str]) -> Option<Vec<&'static str>> {
    if published.is_empty() {
        return Some(Vec::new());
    }
    let levels: Vec<&'static str> = crate::effort_levels(BackendProtocol::OpenAi)
        .iter()
        .copied()
        .filter(|level| published.contains(level))
        .collect();
    let only_none = levels == ["none"] && published.len() > 1;
    (!levels.is_empty() && !only_none).then_some(levels)
}

/// The strings of a JSON array, the other kinds left out.
fn strings(array: &[Value]) -> Vec<&str> {
    array.iter().filter_map(Value::as_str).collect()
}

/// The levels one entry of `OpenRouter`'s catalog publishes
/// (`reasoning.supported_efforts`) by [`published_levels`]; `None` when the
/// entry has no such list.
pub(crate) fn openrouter_effort_levels(item: &Value) -> Option<Vec<&'static str>> {
    let published = item
        .get("reasoning")?
        .get("supported_efforts")?
        .as_array()?;
    published_levels(&strings(published))
}

/// The levels one entry of LM Studio's list (`GET /api/v1/models`) publishes
/// (`capabilities.reasoning.allowed_options`) by [`published_levels`]; `None`
/// when the entry lists no reasoning options. `off` and `on` are never levels.
/// Those options belong to the native `/api/v1/chat` `reasoning` field, and
/// what the OpenAI-compatible endpoint lulu sends `reasoning_effort` to does
/// with it for a model that lists only them is not recorded, so such a model is unknown and its
/// request is not changed.
pub(crate) fn lm_studio_effort_levels(item: &Value) -> Option<Vec<&'static str>> {
    let options = item
        .get("capabilities")?
        .get("reasoning")?
        .get("allowed_options")?
        .as_array()?;
    published_levels(&strings(options))
}

/// Keep the levels each model of LM Studio's list publishes, under the model's
/// `key` and under the id of each of its loaded instances (a request may name
/// either). Its list is `models[]`, not `data[]`.
pub(crate) fn remember_lm_studio_list(protocol: BackendProtocol, endpoint: &str, list: &Value) {
    let Some(models) = list.get("models").and_then(Value::as_array) else {
        return;
    };
    for item in models {
        let Some(levels) = lm_studio_effort_levels(item) else {
            continue;
        };
        let instances = item
            .get("loaded_instances")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|instance| instance.get("id").and_then(Value::as_str));
        let key = item.get("key").and_then(Value::as_str);
        for id in key.into_iter().chain(instances) {
            remember(protocol, endpoint, id, levels.clone());
        }
    }
}

/// Every level llama.cpp probes a chat template with (`common/jinja/caps.cpp`
/// 593-642 at b11960, `8642541b2`): it lists those whose render differs from
/// an unknown level's. The over-claim rule is tied to this set: a build that
/// probes fewer levels would have a harmony template list fewer than all of
/// these, and that list would be read as one that tells its levels apart.
const LLAMA_CPP_PROBED_LEVELS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// The levels llama.cpp's `/props` publishes for its loaded model
/// (`chat_template_caps`), by [`published_levels`]; `None` when it says
/// nothing lulu can use. The list is what the template renders, not what the
/// model was trained on (#221):
/// - `supports_reasoning_effort: false` with no levels is a template that
///   reads no level (a Qwen-style one): no effort control, `Some(empty)`;
/// - a list naming every level probed is a template that writes any string
///   into its prompt (gpt-oss's harmony, trained on `low`, `medium` and
///   `high` only, lists all six, and its `xhigh` and `max` think between
///   `medium` and `high` in no order): it says the model reads a level, not
///   which, so it is no answer, and the levels the person declared apply;
/// - any other list is the template telling its levels apart, and is read
///   like every engine's list.
///
/// A list that contradicts its flag (levels without support, or support
/// without levels) is no answer either.
pub(crate) fn llama_cpp_effort_levels(props: &Value) -> Option<Vec<&'static str>> {
    let template_capabilities = props.get("chat_template_caps")?;
    let supported = template_capabilities
        .get("supports_reasoning_effort")?
        .as_bool()?;
    let published = strings(
        template_capabilities
            .get("reasoning_effort_levels")?
            .as_array()?,
    );
    if supported == published.is_empty() {
        return None;
    }
    if LLAMA_CPP_PROBED_LEVELS
        .iter()
        .all(|level| published.contains(level))
    {
        return None;
    }
    published_levels(&published)
}

/// Keep what llama.cpp's `/props` publishes for its loaded model under
/// `model`, the name the requests use ([`llama_cpp_effort_levels`]), and
/// forget what was kept there when it says nothing lulu can use: llama-server
/// serves any name with the model it has loaded, so a server restarted with
/// another model under the same name must not keep the first one's levels.
pub(crate) fn remember_llama_cpp(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    props: &Value,
) {
    let Ok(mut guard) = levels_map().write() else {
        return;
    };
    let key = key(protocol, endpoint, model);
    match llama_cpp_effort_levels(props) {
        Some(levels) => guard.insert(key, levels),
        None => guard.remove(&key),
    };
}

/// The levels Ollama's `/api/show` publishes for its model
/// (`thinking.values`: the level names a model defines, such as gpt-oss's
/// `low`, `medium` and `high`) by [`published_levels`]; `None` when it names
/// no level (absent, or only booleans, which are an on/off switch and not a
/// level) or none the protocol takes. A boolean-only model has no entry: its
/// thinking control says it takes no effort.
pub(crate) fn ollama_effort_levels(show: &Value) -> Option<Vec<&'static str>> {
    let values = show.get("thinking")?.get("values")?.as_array()?;
    let named = strings(values);
    if named.is_empty() {
        return None;
    }
    published_levels(&named)
}

/// Keep what Ollama's `/api/show` publishes for `model` ([`ollama_effort_levels`])
/// and forget what was kept when it says nothing lulu can use, as a tag pulled
/// again is another model under the same name.
pub(crate) fn remember_ollama(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    show: &Value,
) {
    let Ok(mut guard) = levels_map().write() else {
        return;
    };
    let key = key(protocol, endpoint, model);
    match ollama_effort_levels(show) {
        Some(levels) => guard.insert(key, levels),
        None => guard.remove(&key),
    };
}

/// The levels one entry of Anthropic's model list publishes
/// (`capabilities.effort`): the levels that list as `supported`, weakest first;
/// empty for a model whose effort is unsupported; `None` when the entry lists
/// no effort capability, or lists it without saying which levels.
pub(crate) fn anthropic_effort_levels(item: &Value) -> Option<Vec<&'static str>> {
    let effort = item.get("capabilities")?.get("effort")?;
    if !effort.is_object() {
        return None;
    }
    if effort.get("supported").and_then(Value::as_bool) == Some(false) {
        return Some(Vec::new());
    }
    let levels: Vec<&'static str> = crate::anthropic::ANTHROPIC_EFFORTS
        .iter()
        .copied()
        .filter(|level| {
            effort
                .get(*level)
                .and_then(|entry| entry.get("supported"))
                .and_then(Value::as_bool)
                == Some(true)
        })
        .collect();
    (!levels.is_empty()).then_some(levels)
}

/// The levels one entry of Splash's list publishes (`reasoning.efforts`: the
/// levels the model's template tells apart; empty where a request's level
/// decides nothing: a model that does not think, one that thinks whatever the
/// level (Flint), or a server started with its own `--reasoning-effort`) as
/// the `OpenAI` protocol takes them, by [`published_levels`]; `None` when the
/// entry has no such list.
pub(crate) fn splash_chat_effort_levels(item: &Value) -> Option<Vec<&'static str>> {
    let published = item.get("reasoning")?.get("efforts")?.as_array()?;
    published_levels(&strings(published))
}

/// The same list as Messages takes it: the levels of Anthropic's own scale it
/// contains, weakest first; empty where the list is (see above); `None` when
/// the entry has no list, or the list holds none of that scale's levels.
pub(crate) fn splash_messages_effort_levels(item: &Value) -> Option<Vec<&'static str>> {
    let published = strings(item.get("reasoning")?.get("efforts")?.as_array()?);
    if published.is_empty() {
        return Some(Vec::new());
    }
    let levels: Vec<&'static str> = crate::anthropic::ANTHROPIC_EFFORTS
        .iter()
        .copied()
        .filter(|level| published.contains(level))
        .collect();
    (!levels.is_empty()).then_some(levels)
}

/// `level` moved to one `accepted` holds: itself if it is there, else the
/// strongest accepted level below it, else the weakest above it, in the order
/// of `protocol`'s own levels (weakest first). `None` when nothing is accepted,
/// or `level` is not one of `protocol`'s levels.
#[must_use]
pub fn clamp(
    protocol: BackendProtocol,
    level: &str,
    accepted: &[&'static str],
) -> Option<&'static str> {
    let scale = crate::effort_levels(protocol);
    let rank = |name: &str| scale.iter().position(|known| *known == name);
    let wanted = rank(level)?;
    let mut below: Option<(usize, &'static str)> = None;
    let mut above: Option<(usize, &'static str)> = None;
    for candidate in accepted {
        let Some(at) = rank(candidate) else { continue };
        if at <= wanted && below.is_none_or(|(best, _)| at > best) {
            below = Some((at, candidate));
        }
        if at > wanted && above.is_none_or(|(best, _)| at < best) {
            above = Some((at, candidate));
        }
    }
    below.or(above).map(|(_, name)| name)
}

/// What lulu can say about the effort levels of one model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffortLevels {
    /// It takes these (weakest first): offered, and sent.
    Levels(Vec<&'static str>),
    /// Known to take none: its engine ignores the hint (a measured
    /// fact, oMLX and `mlx_lm`, and llama.cpp over Messages), or its list
    /// says it has no effort control. Nothing is offered or sent.
    Unsupported,
    /// lulu cannot tell which it takes: no list was read for it, no engine row
    /// records it, and the person declared none. Nothing is offered or sent;
    /// declaring `effort_levels` under the provider turns it on.
    Unknown,
}

/// The levels `model` at `endpoint` takes, from the first source that has an
/// answer (#356):
/// 1. its `engine` ignores the hint, or its own thinking control says it takes
///    no effort (Ollama's boolean-only models): [`EffortLevels::Unsupported`];
/// 2. the levels its endpoint's model list published for it (none published:
///    `Unsupported`);
/// 3. the levels the person `declared` under the provider, those `protocol`
///    names;
/// 4. otherwise [`EffortLevels::Unknown`].
///
/// Nothing is typed in from a spec: the protocol's own levels are only the
/// grammar a declared or published level is checked against.
#[must_use]
pub fn effort_levels_of(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    engine: Option<model::Engine>,
    declared: &[String],
) -> EffortLevels {
    // The model's own control where its endpoint published one (Ollama's
    // boolean-only models take no level), else the engine's row.
    let ignored = engine.is_some_and(|engine| {
        super::thinking::profile_for(protocol, endpoint, engine, model)
            .thinking
            .effort
            .value()
            == Some(false)
    });
    if ignored {
        return EffortLevels::Unsupported;
    }
    if let Some(published) = listed_effort_levels(protocol, endpoint, model) {
        return if published.is_empty() {
            EffortLevels::Unsupported
        } else {
            EffortLevels::Levels(published)
        };
    }
    let named: Vec<&'static str> = crate::effort_levels(protocol)
        .iter()
        .copied()
        .filter(|level| {
            declared
                .iter()
                .any(|name| name.trim().eq_ignore_ascii_case(level))
        })
        .collect();
    if named.is_empty() {
        EffortLevels::Unknown
    } else {
        EffortLevels::Levels(named)
    }
}

/// What a chosen `level` becomes on the wire for `model`, and the level one
/// step below it ([`model::EffortStep`]): `None` where [`effort_levels_of`]
/// says unsupported or unknown, or `level` is not one of `protocol`'s (nothing
/// can say what is below it). `sent` is `level` itself where the model takes
/// it and the nearest level it takes otherwise ([`clamp`]); `below` is the
/// strongest level the model takes that ranks under `sent`, the one that turns
/// thinking off (`none`) never counted: stepping down lowers the effort, it
/// does not switch thinking off.
#[must_use]
pub(crate) fn step_for_wire(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    engine: Option<model::Engine>,
    declared: &[String],
    level: &str,
) -> Option<model::EffortStep> {
    let EffortLevels::Levels(accepted) =
        effort_levels_of(protocol, endpoint, model, engine, declared)
    else {
        return None;
    };
    let sent = clamp(protocol, level, &accepted)?;
    let scale = crate::effort_levels(protocol);
    let rank = |name: &str| scale.iter().position(|known| *known == name);
    let sent_rank = rank(sent)?;
    let below = accepted
        .iter()
        .copied()
        .filter(|candidate| *candidate != "none")
        .filter_map(|candidate| rank(candidate).map(|at| (at, candidate)))
        .filter(|(at, _)| *at < sent_rank)
        .max_by_key(|(at, _)| *at)
        .map(|(_, name)| name);
    Some(model::EffortStep { sent, below })
}

/// The effort level to put on the wire for `model`, for a chosen `level`:
/// nothing where [`effort_levels_of`] says unsupported or unknown; else `level`
/// itself where the model takes it and the nearest level it takes otherwise. A
/// level that is not one of `protocol`'s is passed on as it is, so the backend's
/// own validation refuses it rather than have it moved to a level nobody asked
/// for.
#[must_use]
pub(crate) fn level_for_wire(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    engine: Option<model::Engine>,
    declared: &[String],
    level: &str,
) -> Option<String> {
    if !crate::effort_levels(protocol).contains(&level) {
        return Some(level.to_string());
    }
    step_for_wire(protocol, endpoint, model, engine, declared, level)
        .map(|step| step.sent.to_string())
}

/// Keep `levels` as what `endpoint`'s list published for `model`, for tests of
/// the crates above this one that cannot read a list: they stand in for the
/// background read. Not for production use.
#[doc(hidden)]
pub fn seed_listed_effort_levels(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    levels: Vec<&'static str>,
) {
    remember(protocol, endpoint, model, levels);
}

/// Keep what Ollama's `/api/show` answer `show` publishes for `model` at
/// `endpoint`, the thinking control and the effort levels both, as the
/// background read of a real server does, for tests of the crates above this
/// one that cannot read one. Not for production use.
#[doc(hidden)]
pub fn seed_ollama_show(endpoint: &str, model: &str, show: &Value) {
    let protocol = BackendProtocol::OpenAi;
    super::listed_thinking::remember_ollama(protocol, endpoint, model, show, None);
    remember_ollama(protocol, endpoint, model, show);
}

#[cfg(test)]
mod tests;
