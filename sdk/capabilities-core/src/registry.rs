//! Capability factory registries. There is no process-global registry: each
//! agent discovers from the [`Registry`] its caller hands it (an empty one
//! when none is given), so two agents in one process load only their own
//! capabilities. A client fills its registry with [`register_capability`];
//! [`discover_external`] walks it to build the active `Arc<dyn Capability>`
//! set for a given config.
//!
//! "External" means "everything registered via this registry" — i.e.
//! the universe of capabilities the agent picks up at runtime.

use crate::RecoverPoisonedLock;
use crate::{Capability, CapabilityKind};
use config::Config;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};

type CapabilityFactory = Box<dyn Fn(&Config) -> Arc<dyn Capability> + Send + Sync>;

pub struct Registry {
    factories: RwLock<Vec<CapabilityFactory>>,
}

/// The slot findings this process has already said in the log. Statuses are
/// worked out again for every session built and every list shown, and a
/// client builds a registry for each agent it starts (the app, for each
/// project it opens), so a per-registry memory said a stale config pick once
/// for each of them (twice at one start-up). A finding is a fact about the
/// config, so it is one line a process, whichever registry finds it.
static REPORTED: Mutex<Option<HashSet<SlotFinding>>> = Mutex::new(None);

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
            .recover_poisoned()
            .push(Box::new(factory));
    }

    fn instantiate_all_raw(&self, cfg: &Config) -> Vec<Arc<dyn Capability>> {
        self.factories
            .read()
            .recover_poisoned()
            .iter()
            .map(|factory| factory(cfg))
            .collect()
    }
}

/// Say each of `findings` in the log, unless this process has said it.
fn say(findings: Vec<SlotFinding>) {
    let mut reported = REPORTED.lock().recover_poisoned();
    let reported = reported.get_or_insert_with(HashSet::new);
    for finding in findings {
        if reported.contains(&finding) {
            continue;
        }
        finding.log();
        reported.insert(finding);
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let factories = self.factories.read().recover_poisoned().len();
        formatter
            .debug_struct("Registry")
            .field("factories", &factories)
            .finish_non_exhaustive()
    }
}

/// One registered capability plus its effective state under a [`Config`].
///
/// This is the shared projection used by discovery and by frontends. In
/// particular, `selected` means the slot candidate is the actual winner, not
/// merely that its name appears in `capability_slots`.
#[derive(Clone)]
pub struct CapabilityStatus {
    capability: Arc<dyn Capability>,
    enabled: bool,
    active: bool,
    selected: bool,
}

impl CapabilityStatus {
    #[must_use]
    pub fn capability(&self) -> &Arc<dyn Capability> {
        &self.capability
    }

    /// Whether the capability is eligible under the master/per-capability
    /// toggle. Slot candidates may be enabled without being active.
    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.enabled
    }

    /// Whether discovery loads this capability into the active bundle.
    #[must_use]
    pub const fn active(&self) -> bool {
        self.active
    }

    /// Whether this capability is the effective winner of its slot.
    #[must_use]
    pub const fn selected(&self) -> bool {
        self.selected
    }
}

/// Register a capability factory in `registry`. Called once per capability
/// while the registry is set up. The capability's name, kind, and everything
/// else the registry consumers need come from the [`Capability`] the factory
/// builds — nothing is constructed at registration time.
pub fn register_capability(
    registry: &Registry,
    factory: impl Fn(&Config) -> Arc<dyn Capability> + Send + Sync + 'static,
) {
    registry.register(factory);
}

/// Instantiate every factory in `registry` without applying any filters.
/// Used by `/capabilities` to surface the full list of choices (active
/// + inactive) for the user.
pub fn instantiate_all(cfg: &Config, registry: &Registry) -> Vec<Arc<dyn Capability>> {
    dedup_by_name(registry.instantiate_all_raw(cfg))
}

/// Instantiate every factory in `registry`, then filter by:
///   1. `cfg.capabilities.slots` — for each `Slot(s)`, only the
///      configured name wins (or the first registered candidate if no
///      config exists for that slot).
///   2. `cfg.capability_enabled(name)` — for `Open` and `Slot` caps, the
///      independent on/off toggle, unless the capability is locked.
///   3. `Mandatory` caps are always loaded.
pub fn discover_external(cfg: &Config, registry: &Registry) -> Vec<Arc<dyn Capability>> {
    capability_statuses(cfg, registry)
        .into_iter()
        .filter(CapabilityStatus::active)
        .map(|status| status.capability)
        .collect()
}

/// Project every capability in `registry` into the same effective state used
/// by [`discover_external`], without dropping inactive choices.
pub fn capability_statuses(cfg: &Config, registry: &Registry) -> Vec<CapabilityStatus> {
    let capabilities = instantiate_all(cfg, registry);
    let (statuses, findings) = resolve(cfg, &capabilities);
    say(findings);
    statuses
}

/// Resolve effective state for an already-instantiated capability list.
/// Frontends that need to group or sort the trait objects can use this without
/// reimplementing slot selection policy. It logs nothing: a slot pick is
/// judged against the registry the capabilities came from, which
/// [`capability_statuses`] knows.
pub fn capability_statuses_from(
    cfg: &Config,
    capabilities: &[Arc<dyn Capability>],
) -> Vec<CapabilityStatus> {
    resolve(cfg, capabilities).0
}

/// What is wrong with one configured slot pick, or with a slot's candidates.
#[derive(Clone, PartialEq, Eq, Hash)]
enum SlotFinding {
    /// The picked capability is registered and switched off.
    Disabled { slot: String, capability: String },
    /// The slot has candidates and none is the picked name.
    NotRegistered { slot: String, capability: String },
    /// No pick, and every candidate is switched off.
    AllDisabled { slot: String, first: String },
    /// The pick is for a slot no registered capability fills.
    UnknownSlot { slot: String, capability: String },
}

impl SlotFinding {
    fn log(&self) {
        match self {
            Self::Disabled { slot, capability } => tracing::warn!(
                slot = slot.as_str(),
                capability.name = capability.as_str(),
                "configured slot capability is disabled; slot left unfilled"
            ),
            Self::NotRegistered { slot, capability } => tracing::warn!(
                slot = slot.as_str(),
                capability.name = capability.as_str(),
                "configured slot capability is not registered; slot left unfilled"
            ),
            Self::AllDisabled { slot, first } => tracing::warn!(
                slot = slot.as_str(),
                first_candidate = first.as_str(),
                "all slot candidates are disabled; slot left unfilled"
            ),
            Self::UnknownSlot { slot, capability } => tracing::warn!(
                slot = slot.as_str(),
                capability.name = capability.as_str(),
                "{}",
                unknown_slot_pick(slot, capability)
            ),
        }
    }
}

fn resolve(
    cfg: &Config,
    capabilities: &[Arc<dyn Capability>],
) -> (Vec<CapabilityStatus>, Vec<SlotFinding>) {
    let mut findings = Vec::new();
    // Bucket candidates by slot. For each Slot(s), pick exactly one
    // winner: the configured enabled cap when present, otherwise the first
    // registered enabled candidate. A configured name that doesn't match a
    // registered candidate refuses to fill that slot instead of silently
    // falling back to the first candidate.
    let slot_pick = cfg.capability_slots();
    let mut slot_winners: HashMap<&'static str, String> = HashMap::new();
    let mut by_slot: HashMap<&'static str, Vec<&Arc<dyn Capability>>> = HashMap::new();
    for capability in capabilities {
        if let CapabilityKind::Slot(slot) = capability.kind() {
            by_slot.entry(slot).or_default().push(capability);
        }
    }
    for (slot, candidates) in by_slot {
        if let Some(configured) = configured_slot_pick(slot_pick, slot) {
            match candidates
                .iter()
                .find(|capability| capability.name() == configured)
            {
                Some(capability) if capability_enabled(cfg, capability.as_ref()) => {
                    slot_winners.insert(slot, capability.name().to_string());
                }
                Some(capability) => findings.push(SlotFinding::Disabled {
                    slot: slot.to_owned(),
                    capability: capability.name().to_owned(),
                }),
                None => findings.push(SlotFinding::NotRegistered {
                    slot: slot.to_owned(),
                    capability: configured.to_owned(),
                }),
            }
        } else if let Some(capability) = candidates
            .iter()
            .find(|capability| capability_enabled(cfg, capability.as_ref()))
        {
            slot_winners.insert(slot, capability.name().to_string());
        } else if let Some(capability) = candidates.first() {
            findings.push(SlotFinding::AllDisabled {
                slot: slot.to_owned(),
                first: capability.name().to_owned(),
            });
        }
    }
    for (slot, configured) in slot_pick {
        if !slot_winners.contains_key(slot.as_str())
            && !capabilities
                .iter()
                .any(|capability| match capability.kind() {
                    CapabilityKind::Slot(candidate_slot) => candidate_slot == slot.as_str(),
                    CapabilityKind::Mandatory | CapabilityKind::Open => false,
                })
        {
            findings.push(SlotFinding::UnknownSlot {
                slot: slot.clone(),
                capability: configured.clone(),
            });
        }
    }

    let statuses = capabilities
        .iter()
        .map(|capability| {
            let enabled = capability_enabled(cfg, capability.as_ref());
            let selected = match capability.kind() {
                CapabilityKind::Slot(slot) => {
                    slot_winners.get(slot).map(String::as_str) == Some(capability.name())
                }
                CapabilityKind::Mandatory | CapabilityKind::Open => false,
            };
            let active = match capability.kind() {
                CapabilityKind::Mandatory => true,
                CapabilityKind::Slot(_) => selected,
                CapabilityKind::Open => enabled,
            };
            CapabilityStatus {
                capability: Arc::clone(capability),
                enabled,
                active,
                selected,
            }
        })
        .collect();
    (statuses, findings)
}

/// What the log says of a configured slot pick that names a slot no
/// capability fills: the config is stale (a capability that was removed or
/// became a plugin), and says which entries to take out of it.
fn unknown_slot_pick(slot: &str, configured: &str) -> String {
    format!(
        "the config picks {configured:?} for the slot {slot:?}, which lulu does not know \
         (no capability fills that slot); the slot is left unfilled. Remove \
         `capability_slots.{slot}` and `capabilities.{configured}` from the config"
    )
}

fn capability_enabled(cfg: &Config, capability: &dyn Capability) -> bool {
    capability.locked() || cfg.capability_enabled(capability.name())
}

fn configured_slot_pick<'a>(
    slot_pick: &'a HashMap<String, String>,
    slot: &'static str,
) -> Option<&'a str> {
    slot_pick.get(slot).map(String::as_str)
}

fn dedup_by_name(capabilities: Vec<Arc<dyn Capability>>) -> Vec<Arc<dyn Capability>> {
    let mut seen = HashSet::new();
    let mut deduped = Vec::with_capacity(capabilities.len());
    for capability in capabilities {
        let name = capability.name().to_string();
        if seen.insert(name.clone()) {
            deduped.push(capability);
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

/// Like [`discover_external`], but reuses `previous`'s capability set (cheap
/// `Arc` clones) instead of re-instantiating every registered factory when
/// `cfg`'s discovery-relevant fields haven't changed since `prev_cfg`. A
/// `/model` switch or a config reload triggered by an unrelated panel
/// otherwise pays the full re-instantiation cost — including any real work a
/// factory does, e.g. building an HTTP client — even though the active
/// capability set can't have changed.
pub fn discover_external_cached(
    cfg: &Config,
    previous: Option<(&Config, &[Arc<dyn Capability>])>,
    registry: &Registry,
) -> Vec<Arc<dyn Capability>> {
    if let Some((prev_cfg, prev_caps)) = previous {
        if DiscoveryFingerprint::of(cfg) == DiscoveryFingerprint::of(prev_cfg) {
            return prev_caps.to_vec();
        }
    }
    discover_external(cfg, registry)
}
