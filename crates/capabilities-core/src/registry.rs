//! Process-global factory registry. Capability crates call
//! [`register_capability`] once at startup; [`discover_external`] walks
//! the registry to build the active `Arc<dyn Capability>` set for a given
//! config.
//!
//! "External" means "everything registered via this registry" — i.e.
//! the universe of capabilities the agent picks up at runtime.

use crate::{Capability, CapabilityKind};
use config::Config;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};

type CapabilityFactory = Box<dyn Fn(&Config) -> Arc<dyn Capability> + Send + Sync>;

pub struct Registry {
    factories: RwLock<Vec<CapabilityFactory>>,
}

impl Registry {
    #[must_use]
    pub fn new() -> Self {
        Self {
            factories: RwLock::new(Vec::new()),
        }
    }

    /// Register a capability factory in this registry instance.
    pub fn register(
        &self,
        factory: impl Fn(&Config) -> Arc<dyn Capability> + Send + Sync + 'static,
    ) {
        self.factories
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Box::new(factory));
    }

    fn instantiate_all_raw(&self, cfg: &Config) -> Vec<Arc<dyn Capability>> {
        self.factories
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|factory| factory(cfg))
            .collect()
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

static REGISTRY: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();

fn global_registry() -> &'static Registry {
    REGISTRY.get_or_init(Registry::new)
}

/// Register an external capability factory. Called once per capability at
/// startup. The capability's name, kind, and everything else the registry
/// consumers need come from the [`Capability`] the factory builds — nothing is
/// constructed at registration time.
pub fn register_capability(
    factory: impl Fn(&Config) -> Arc<dyn Capability> + Send + Sync + 'static,
) {
    global_registry().register(factory);
}

/// Register a capability factory into an isolated registry. Tests use this to
/// avoid polluting the process-global registry.
pub fn register_capability_in(
    registry: &Registry,
    factory: impl Fn(&Config) -> Arc<dyn Capability> + Send + Sync + 'static,
) {
    registry.register(factory);
}

/// Instantiate every registered factory without applying any filters.
/// Used by `/capabilities` to surface the full list of choices (active
/// + inactive) for the user.
pub fn instantiate_all(cfg: &Config) -> Vec<Arc<dyn Capability>> {
    instantiate_all_with_registry(cfg, global_registry())
}

pub fn instantiate_all_with_registry(
    cfg: &Config,
    registry: &Registry,
) -> Vec<Arc<dyn Capability>> {
    dedup_by_name(registry.instantiate_all_raw(cfg))
}

/// Instantiate every registered factory, then filter by:
///   1. `cfg.capabilities.slots` — for each `Slot(s)`, only the
///      configured name wins (or the first registered candidate if no
///      config exists for that slot).
///   2. `cfg.capability_enabled(name)` — for `Open` and `Slot` caps, the
///      independent on/off toggle, unless the capability is locked.
///   3. `Mandatory` caps are always loaded.
pub fn discover_external(cfg: &Config) -> Vec<Arc<dyn Capability>> {
    discover_external_with_registry(cfg, global_registry())
}

pub fn discover_external_with_registry(
    cfg: &Config,
    registry: &Registry,
) -> Vec<Arc<dyn Capability>> {
    let caps = instantiate_all_with_registry(cfg, registry);

    // Bucket candidates by slot. For each Slot(s), pick exactly one
    // winner: the configured enabled cap when present, otherwise the first
    // registered enabled candidate. A configured name that doesn't match a
    // registered candidate refuses to fill that slot instead of silently
    // falling back to the first candidate.
    let slot_pick = cfg.capability_slots();
    let mut slot_winners: HashMap<&'static str, String> = HashMap::new();
    let mut by_slot: HashMap<&'static str, Vec<&Arc<dyn Capability>>> = HashMap::new();
    for cap in &caps {
        if let CapabilityKind::Slot(slot) = cap.kind() {
            by_slot.entry(slot).or_default().push(cap);
        }
    }
    for (slot, candidates) in by_slot {
        if let Some(configured) = configured_slot_pick(slot_pick, slot) {
            match candidates.iter().find(|cap| cap.name() == configured) {
                Some(cap) if capability_enabled(cfg, cap.as_ref()) => {
                    slot_winners.insert(slot, cap.name().to_string());
                }
                Some(cap) => {
                    tracing::warn!(
                        slot = slot,
                        capability.name = cap.name(),
                        "configured slot capability is disabled; slot left unfilled"
                    );
                }
                None => {
                    tracing::warn!(
                        slot = slot,
                        capability.name = configured,
                        "configured slot capability is not registered; slot left unfilled"
                    );
                }
            }
        } else if let Some(cap) = candidates
            .iter()
            .find(|cap| capability_enabled(cfg, cap.as_ref()))
        {
            slot_winners.insert(slot, cap.name().to_string());
        } else if let Some(cap) = candidates.first() {
            tracing::warn!(
                slot = slot,
                first_candidate = cap.name(),
                "all slot candidates are disabled; slot left unfilled"
            );
        }
    }
    for (slot, configured) in slot_pick {
        if slot == "web" && slot_winners.contains_key("web-search") {
            continue;
        }
        if !slot_winners.contains_key(slot.as_str())
            && !caps.iter().any(|cap| match cap.kind() {
                CapabilityKind::Slot(candidate_slot) => candidate_slot == slot.as_str(),
                CapabilityKind::Mandatory | CapabilityKind::Open => false,
            })
        {
            tracing::warn!(
                slot = slot.as_str(),
                capability.name = configured.as_str(),
                "configured slot has no registered candidates; slot left unfilled"
            );
        }
    }

    caps.into_iter()
        .filter(|c| match c.kind() {
            CapabilityKind::Mandatory => true,
            CapabilityKind::Slot(s) => slot_winners.get(s).map(String::as_str) == Some(c.name()),
            CapabilityKind::Open => capability_enabled(cfg, c.as_ref()),
        })
        .collect()
}

fn capability_enabled(cfg: &Config, cap: &dyn Capability) -> bool {
    cap.locked() || cfg.capability_enabled(cap.name())
}

fn configured_slot_pick<'a>(
    slot_pick: &'a HashMap<String, String>,
    slot: &'static str,
) -> Option<&'a str> {
    slot_pick
        .get(slot)
        .or_else(|| {
            if slot == "web-search" {
                slot_pick.get("web")
            } else {
                None
            }
        })
        .map(String::as_str)
}

fn dedup_by_name(caps: Vec<Arc<dyn Capability>>) -> Vec<Arc<dyn Capability>> {
    let mut seen = HashSet::new();
    let mut deduped = Vec::with_capacity(caps.len());
    for cap in caps {
        let name = cap.name().to_string();
        if seen.insert(name.clone()) {
            deduped.push(cap);
        } else {
            tracing::warn!(
                capability.name = %name,
                "duplicate capability registration ignored; first registration wins"
            );
        }
    }
    deduped
}

/// The subset of `Config` that determines `discover_external`'s output
/// (the master kill-switch, each capability's enabled flag, and slot picks).
/// Two configs with equal fingerprints produce an identical capability set.
#[derive(Clone, PartialEq, Eq)]
struct DiscoveryFingerprint {
    active: bool,
    enabled: Vec<(String, bool)>,
    slots: Vec<(String, String)>,
}

impl DiscoveryFingerprint {
    fn of(cfg: &Config) -> Self {
        let mut enabled: Vec<(String, bool)> = cfg
            .capabilities
            .iter()
            .map(|(name, entry)| (name.clone(), entry.enabled))
            .collect();
        enabled.sort();
        let mut slots: Vec<(String, String)> = cfg
            .capability_slots()
            .iter()
            .map(|(slot, name)| (slot.clone(), name.clone()))
            .collect();
        slots.sort();
        Self {
            active: cfg.capabilities_active(),
            enabled,
            slots,
        }
    }
}

/// Like [`discover_external`], but reuses `prev`'s capability set (cheap
/// `Arc` clones) instead of re-instantiating every registered factory when
/// `cfg`'s discovery-relevant fields haven't changed since `prev_cfg`. A
/// `/model` switch or a config reload triggered by an unrelated panel
/// otherwise pays the full re-instantiation cost — including any real work a
/// factory does, e.g. building an HTTP client — even though the active
/// capability set can't have changed.
pub fn discover_external_cached(
    cfg: &Config,
    prev: Option<(&Config, &[Arc<dyn Capability>])>,
) -> Vec<Arc<dyn Capability>> {
    discover_external_cached_with_registry(cfg, prev, global_registry())
}

pub fn discover_external_cached_with_registry(
    cfg: &Config,
    prev: Option<(&Config, &[Arc<dyn Capability>])>,
    registry: &Registry,
) -> Vec<Arc<dyn Capability>> {
    if let Some((prev_cfg, prev_caps)) = prev {
        if DiscoveryFingerprint::of(cfg) == DiscoveryFingerprint::of(prev_cfg) {
            return prev_caps.to_vec();
        }
    }
    discover_external_with_registry(cfg, registry)
}
