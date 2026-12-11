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
/// with it for a model that lists only them is not recorded (an open question
/// in `docs/design/engines/lmstudio.md`), so such a model is unknown and its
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
    let caps = props.get("chat_template_caps")?;
    let supported = caps.get("supports_reasoning_effort")?.as_bool()?;
    let published = strings(caps.get("reasoning_effort_levels")?.as_array()?);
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
mod tests {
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
        let wire =
            |model: &str, level: &str| level_for_wire(proto, endpoint, model, None, &[], level);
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
                        step_for_wire(proto, endpoint, model, None, &[], level)
                            .map(|step| step.sent),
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
        let listed = item(
            json!({"thinks": true, "efforts": ["low", "medium", "xhigh"], "default": "xhigh"}),
        );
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
}
