//! What the permission capability tells a page about itself: the modes, and
//! what each guard's finding does in the mode in force.
//!
//! The Security page (`agent::commands::security`) lives in `sdk/`, which may
//! not depend on the permission capability, so the capability fills these
//! plain words (`capability_permission::facts`) and a client passes them in.
//! The words come from the gate's own policy, so the page cannot drift from it.

/// One permission mode as a page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeFact {
    /// The spelling configs and commands use (`manual`).
    pub id: &'static str,
    /// The name a person reads (`Manual`).
    pub title: &'static str,
    /// One line on what it does.
    pub blurb: &'static str,
}

/// One guard as a page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardFact {
    /// The guard's name (`shell`).
    pub name: &'static str,
    /// What it reads, in a few words.
    pub reads: &'static str,
    /// What lulu does with a finding of it in the mode in force.
    pub on_finding: String,
}

/// The permission capability's facts for one mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionFacts {
    /// The mode in force (a [`ModeFact::id`]).
    pub mode: &'static str,
    /// Every mode, in cycle order.
    pub modes: Vec<ModeFact>,
    /// Every guard, with what `mode` does with its findings.
    pub guards: Vec<GuardFact>,
    /// The wire names of the rules that deny a shell line even in `bypass`.
    pub denied_in_bypass: Vec<&'static str>,
}
