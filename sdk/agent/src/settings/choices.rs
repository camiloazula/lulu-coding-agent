//! The choices the session settings offer (tui.md §9.12, app.md §9.12), as
//! plain data: which rows the Effort sheet has, in which group, and the words
//! of a row that is locked. A frontend draws them in its own sheet.
//!
//! The reasoning is two groups: **Thinking**, `on` or `off` (only where the
//! engine has an independent switch, else a locked row says so), and
//! **Effort**, that provider's own levels, kept while thinking is off.

use crate::bundle::effort::EffortUnavailable;

/// The group heading of the thinking rows.
pub const THINKING_GROUP: &str = "Thinking";

/// The group heading of the effort levels.
pub const EFFORT_GROUP: &str = "Effort";

/// What a thinking row's id starts with (`thinking:on`), so it cannot be
/// taken for an effort level.
pub const THINKING_ID: &str = "thinking:";

/// Why the thinking row is locked on an engine with no independent switch.
pub const NO_THINKING_SWITCH: &str = "this engine has no independent switch";

/// What a Thinking row says it does, beside its switch.
pub const THINKING_DESCRIPTION: &str = "Turns reasoning on or off.";

/// What an Effort row says it does, beside its select.
pub const EFFORT_DESCRIPTION: &str = "How much the model reasons; kept while thinking is off.";

/// What the Effort sheet says about the two groups.
pub const REASONING_NOTE: &str = "Thinking turns reasoning on or off; effort is how much it reasons, kept while thinking is off.";

/// One row of a choice sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceRow {
    /// What choosing it sends: an effort level, or `thinking:on`.
    pub id: String,
    pub label: String,
    /// It is the one in use.
    pub chosen: bool,
    pub group: &'static str,
    /// A locked row cannot be chosen; this says why.
    pub locked: Option<&'static str>,
}

impl ChoiceRow {
    fn pick(id: &str, label: &str, chosen: bool, group: &'static str) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            chosen,
            group,
            locked: None,
        }
    }

    fn locked(id: &str, label: &str, why: &'static str, group: &'static str) -> Self {
        Self {
            locked: Some(why),
            ..Self::pick(id, label, false, group)
        }
    }

    /// The thinking state a thinking row chooses, `None` for an effort level
    /// or a locked row.
    #[must_use]
    pub fn thinking_state(&self) -> Option<&str> {
        self.id
            .strip_prefix(THINKING_ID)
            .filter(|_| self.locked.is_none())
    }
}

/// The effort rows: one per `levels`, `current` chosen.
#[must_use]
pub fn effort_levels(levels: &[&'static str], current: &str) -> Vec<ChoiceRow> {
    levels
        .iter()
        .map(|level| ChoiceRow::pick(level, level, *level == current, EFFORT_GROUP))
        .collect()
}

/// The locked effort row, saying why the model has no level to offer.
#[must_use]
pub fn effort_locked(reason: EffortUnavailable) -> ChoiceRow {
    ChoiceRow::locked("effort", "effort", reason.row(), EFFORT_GROUP)
}

/// The thinking rows: `on` and `off` where the engine has an independent
/// switch (`state`, the session's), a locked row saying so where it has none.
#[must_use]
pub fn thinking(state: Option<&str>) -> Vec<ChoiceRow> {
    match state {
        Some(state) => ["on", "off"]
            .into_iter()
            .map(|value| {
                ChoiceRow::pick(
                    &format!("{THINKING_ID}{value}"),
                    value,
                    value == state,
                    THINKING_GROUP,
                )
            })
            .collect(),
        None => vec![ChoiceRow::locked(
            "thinking",
            "thinking",
            NO_THINKING_SWITCH,
            THINKING_GROUP,
        )],
    }
}

/// The whole Effort sheet for a model: thinking first, then effort. With no
/// levels and no reason there is no model, and no row at all.
#[must_use]
pub fn reasoning(
    levels: &[&'static str],
    current: &str,
    unavailable: Option<EffortUnavailable>,
    thinking_state: Option<&str>,
) -> Vec<ChoiceRow> {
    let effort = match unavailable {
        Some(reason) => vec![effort_locked(reason)],
        None => effort_levels(levels, current),
    };
    if effort.is_empty() {
        return effort;
    }
    let mut rows = thinking(thinking_state);
    rows.extend(effort);
    rows
}

/// What a profile reads: its guide and skill folders, or that it reads neither
/// (`off`).
#[must_use]
pub fn profile_reads(profile: config::Profile) -> String {
    if profile.instruction_files().is_empty() && profile.skill_roots().is_empty() {
        return "Reads no guide and no skills".to_string();
    }
    format!(
        "Reads {} and the skills in {}",
        profile.instruction_files().join(", "),
        profile.skill_roots().join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinking_comes_first_and_the_current_effort_is_chosen() {
        let rows = reasoning(&["low", "high"], "high", None, Some("on"));
        let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["thinking:on", "thinking:off", "low", "high"]);
        let chosen: Vec<_> = rows
            .iter()
            .filter(|row| row.chosen)
            .map(|row| &*row.id)
            .collect();
        assert_eq!(chosen, ["thinking:on", "high"]);
        assert_eq!(rows[0].thinking_state(), Some("on"));
        assert_eq!(rows[2].thinking_state(), None);
    }

    #[test]
    fn an_engine_with_no_switch_locks_the_thinking_row() {
        let rows = reasoning(&["low"], "low", None, None);
        assert_eq!(rows[0].locked, Some(NO_THINKING_SWITCH));
        assert_eq!(
            rows[0].thinking_state(),
            None,
            "a locked row chooses nothing"
        );
        assert_eq!(rows[0].group, THINKING_GROUP);
    }

    #[test]
    fn a_model_with_no_effort_to_offer_locks_the_effort_row_with_the_reason() {
        let rows = reasoning(&[], "", Some(EffortUnavailable::Unknown), Some("off"));
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2].locked, Some(EffortUnavailable::Unknown.row()));
        assert_eq!(rows[2].group, EFFORT_GROUP);
    }

    #[test]
    fn no_model_means_no_row_at_all() {
        assert!(reasoning(&[], "", None, Some("on")).is_empty());
    }

    #[test]
    fn a_profile_says_what_it_reads() {
        assert_eq!(
            profile_reads(config::Profile::Off),
            "Reads no guide and no skills"
        );
        assert!(profile_reads(config::Profile::Claude).starts_with("Reads "));
    }
}
