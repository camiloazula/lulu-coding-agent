//! Permission modes — the user-facing posture toggle.
//!
//! Three modes:
//!
//! - `Manual` — read-only tools (reads, code search) run automatically, and
//!   so does a shell line that only reads inside the workspace (`ls`,
//!   `git status`); the user confirms every other writable call (write/edit,
//!   and a `bash` line that changes the machine, reads beyond the workspace
//!   or that the shell guard cannot read in full) before it runs. The promise
//!   is to ask before anything that changes the machine or reads beyond the
//!   workspace (see [`crate::policy`]).
//! - `Auto` — a shell line is judged by the shell guard and a `write` or
//!   `edit` by the file guard: a safe one runs, a risky one asks with the
//!   findings. A model classifies only the writable calls no guard reads:
//!   routine, easily-reversed actions run without asking; anything risky
//!   falls back to the `Manual` prompt. The classifier is a SEPARATE model
//!   request (see [`crate::auto`]), never the agent approving itself, and every
//!   failure — garbage verdict, error, timeout, no model — degrades to asking,
//!   not allowing.
//! - `Bypass` — never asks. A shell line with a finding of the few rules
//!   where being wrong once costs a disk, a home directory or a running
//!   system is denied without asking (see [`crate::policy`]); the rest runs.
//!
//! Enforcement lives in the capability's `before_tool` gate (see
//! [`crate::PermissionCapability`]), which intercepts every tool call at
//! dispatch time: safe calls pass through, unsafe ones are routed to the user
//! for approval (or auto-allowed in `Bypass`). The model is not told the
//! policy in advance — it discovers the boundary when an unsafe call is held
//! for approval or denied.
//!
//! The mode is a live setting: each session holds its own in its
//! `SessionState`, starting at the configured default: `Auto` when none is
//! configured.

/// The selectable permission modes.
///
/// The enum is the single source of truth, split across two accessors that
/// each own one thing: [`Mode::ALL`] owns the variant set and the Shift+Tab
/// cycle order, and [`Mode::as_str`] owns the canonical spelling. Everything
/// else — `parse`, `from_config_str`, `next`, the `/permissions` help list,
/// the picker panel — derives from those two, so there is no parallel list of
/// strings to keep in sync. The `as_str` match is exhaustive, so adding a
/// variant is a compile error until you give it a spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    Manual,
    #[default]
    Auto,
    Bypass,
}

impl Mode {
    /// Every mode, in Shift+Tab cycle order — arranged by increasing autonomy,
    /// so each press hands the agent more rope and the wrap-around returns to
    /// the safest posture.
    pub const ALL: [Mode; 3] = [Mode::Manual, Mode::Auto, Mode::Bypass];

    /// The canonical lowercase spelling — the inverse of [`Self::parse`] /
    /// [`Self::from_config_str`]. The single place mode strings are written.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Manual => "manual",
            Mode::Auto => "auto",
            Mode::Bypass => "bypass",
        }
    }

    /// The name a person reads for the mode, capitalized as every frontend
    /// labels it (the TUI's status line, the app's tray, an ACP editor's mode
    /// picker). [`Self::as_str`] stays the spelling configs and commands use.
    pub fn title(self) -> &'static str {
        match self {
            Mode::Manual => "Manual",
            Mode::Auto => "Auto",
            Mode::Bypass => "Bypass",
        }
    }

    /// Strict parse: `Some` only for an exact (case-insensitive) mode spelling.
    /// Use this when an unknown value should be rejected (e.g. `/permissions x`).
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn parse(s: &str) -> Option<Self> {
        Mode::ALL
            .into_iter()
            .find(|m| m.as_str().eq_ignore_ascii_case(s))
    }

    /// Lenient parse for the persisted config: an unknown spelling lands on the
    /// safest mode, [`Mode::Manual`], never on a more permissive one.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn from_config_str(s: &str) -> Self {
        Mode::parse(s).unwrap_or(Mode::Manual)
    }

    /// The one-line blurb for the mode (presentation copy only: spelling and
    /// order stay owned by the enum). An exhaustive match, so a new mode
    /// without a blurb is a compile error rather than a row that never
    /// renders.
    pub fn blurb(self) -> &'static str {
        match self {
            Mode::Manual => {
                "Asks before anything that changes the machine or reads beyond the workspace."
            }
            Mode::Auto => {
                "Safe shell lines and file writes run, risky ones ask; a model screens the rest."
            }
            Mode::Bypass => "Never ask. Refuses lines that delete, wipe a disk or stop the system.",
        }
    }

    /// The next mode in cycle order, wrapping around. Backs Shift+Tab.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn next(self) -> Self {
        let i = Mode::ALL.iter().position(|&m| m == self).unwrap_or(0);
        Mode::ALL[(i + 1) % Mode::ALL.len()]
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn as_str_round_trips_through_parse() {
        for m in Mode::ALL {
            assert_eq!(Mode::parse(m.as_str()), Some(m), "round-trip for {m:?}");
        }
    }

    #[test]
    fn parse_is_case_insensitive_but_strict() {
        assert_eq!(Mode::parse("BYPASS"), Some(Mode::Bypass));
        assert_eq!(Mode::parse("Manual"), Some(Mode::Manual));
        assert_eq!(Mode::parse("nope"), None);
        assert_eq!(Mode::parse(""), None);
    }

    #[test]
    fn from_config_str_falls_back_to_default() {
        assert_eq!(Mode::from_config_str("bypass"), Mode::Bypass);
        assert_eq!(Mode::from_config_str("garbage"), Mode::Manual);
        assert_eq!(Mode::from_config_str(""), Mode::Manual);
    }

    #[test]
    fn auto_is_the_default_and_manual_is_spelled_manual() {
        assert_eq!(Mode::default(), Mode::Auto);
        assert_eq!(Mode::Manual.as_str(), "manual");
        // The old spelling names no mode now: it lands on the safest one.
        assert_eq!(Mode::parse("default"), None);
        assert_eq!(Mode::from_config_str("default"), Mode::Manual);
    }

    #[test]
    fn next_cycles_and_wraps() {
        // Increasing autonomy, wrapping back to the safest posture.
        assert_eq!(Mode::Manual.next(), Mode::Auto);
        assert_eq!(Mode::Auto.next(), Mode::Bypass);
        assert_eq!(Mode::Bypass.next(), Mode::Manual);
    }

    #[test]
    fn every_mode_has_a_blurb() {
        for m in Mode::ALL {
            assert!(m.blurb().ends_with('.'), "{m:?}");
        }
    }

    #[test]
    fn all_lists_every_variant_in_declaration_order() {
        assert_eq!(Mode::ALL, [Mode::Manual, Mode::Auto, Mode::Bypass]);
    }

    #[test]
    fn auto_round_trips_through_config_spelling() {
        assert_eq!(Mode::Auto.as_str(), "auto");
        assert_eq!(Mode::parse("auto"), Some(Mode::Auto));
        assert_eq!(Mode::parse("AUTO"), Some(Mode::Auto));
        assert_eq!(Mode::from_config_str("auto"), Mode::Auto);
        // Unknown spellings still land on the safest mode.
        assert_eq!(Mode::from_config_str("automatic"), Mode::Manual);
    }
}
