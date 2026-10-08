//! The effort levels a cloud's model list publishes, per model (#356).
//!
//! The levels lulu offers come from the wire protocol (`providers::effort_level_names`)
//! and are a superset: a model takes some of them. Where an engine's model list
//! says which (Anthropic's `capabilities.effort`), that list is kept here, read
//! in the background and fail soft with the thinking control
//! ([`super::listed_thinking`]), and is what the frontends offer for that
//! model. A model that is not listed, or an engine that lists none, has no
//! entry: the protocol's levels stand. Nothing here is typed in from a spec.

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
/// that publishes none is not kept (the protocol's levels stand for it).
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

/// The effort level to put on the wire for `model`: `level` itself where the
/// model takes it or its list is not known, the nearest level it takes
/// otherwise, nothing for a model that takes none. A level that is not one of
/// `protocol`'s is passed on as it is, so the backend's own validation refuses
/// it rather than have it moved to a level nobody asked for.
#[must_use]
pub(crate) fn level_for_wire(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    level: &str,
) -> Option<String> {
    let Some(accepted) = listed_effort_levels(protocol, endpoint, model) else {
        return Some(level.to_string());
    };
    if !crate::effort_levels(protocol).contains(&level) {
        return Some(level.to_string());
    }
    clamp(protocol, level, &accepted).map(str::to_string)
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
        // Not read: as chosen.
        assert_eq!(
            level_for_wire(proto, endpoint, "unread", "high").as_deref(),
            Some("high")
        );
        remember(proto, endpoint, "partial", vec!["low", "medium"]);
        assert_eq!(
            level_for_wire(proto, endpoint, "partial", "high").as_deref(),
            Some("medium")
        );
        // Weaker than everything the model takes: the weakest it takes.
        remember(proto, endpoint, "strong", vec!["high", "max"]);
        assert_eq!(
            level_for_wire(proto, endpoint, "strong", "low").as_deref(),
            Some("high")
        );
        remember(proto, endpoint, "none", Vec::new());
        assert_eq!(level_for_wire(proto, endpoint, "none", "high"), None);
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
                level_for_wire(proto, endpoint, "partial", level).as_deref(),
                Some(level)
            );
        }
    }
}
