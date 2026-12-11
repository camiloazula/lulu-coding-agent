//! Capability-owned configuration default materialization.

use crate::{instantiate_all, Registry};
use config::Config;

/// Fill each capability's declared [`crate::Capability::default_config`] in
/// `registry` into `cfg.capabilities.<name>.configurations` (creating the entry
/// when absent), without overwriting values the user already set. Run at boot
/// before the global config is written back, so the file lists every
/// capability with its defaults made explicit.
///
/// Returns `true` when it actually added a capability entry or config key — the
/// caller persists only when dirty, so steady-state boots don't rewrite the file.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn materialize_defaults(cfg: &mut Config, registry: &Registry) -> bool {
    // Instantiate every registered capability to read its defaults, collecting
    // into owned data first so the immutable borrow of `cfg` ends before we
    // mutate it.
    let defaults: Vec<(String, serde_json::Map<String, serde_json::Value>)> =
        instantiate_all(cfg, registry)
            .iter()
            .map(|c| (c.name().to_string(), c.default_config()))
            .collect();
    let mut dirty = false;
    for (name, dflt) in defaults {
        let existed = cfg.capabilities.contains_key(&name);
        let entry = cfg.capabilities.entry(name).or_default();
        if !existed {
            dirty = true;
        }
        for (key, value) in dflt {
            if let std::collections::hash_map::Entry::Vacant(slot) = entry.configurations.entry(key)
            {
                slot.insert(value);
                dirty = true;
            }
        }
    }
    dirty
}
