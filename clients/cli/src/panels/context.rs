//! The context sheet (§10 `/context`, read-only): the model's context
//! window and what fills it.
//!
//! Opened by `/context`. Shows the live breakdown (messages / tool schemas /
//! system prompt, plus the autocompact buffer and free space when the window
//! is known) against the model's window. The window itself is a per-model
//! setting, changed from `/model` in the selected model's settings.

use std::sync::Arc;

use agent::capabilities_core::budget::WindowPlan;
use agent::Config;
use agent::ContextBreakdown;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::config_writer::ConfigWriter;
use crate::format::{self, FACT_SEPARATOR};

#[derive(Debug)]
pub(crate) struct ContextSheet {
    sheet: Sheet,
}

impl ContextSheet {
    /// `model_label` is display-only, never parsed back (see
    /// `agent::ModelRef` for why a model id is not a decidable string).
    pub(crate) fn new(model_label: String, breakdown: &ContextBreakdown, plan: WindowPlan) -> Self {
        let used: Vec<(String, usize)> = breakdown
            .segments
            .iter()
            .map(|segment| (segment.label.clone(), segment.tokens))
            .collect();
        let rows = rows(
            &model_label,
            breakdown.used_tokens,
            &used,
            breakdown.window_tokens,
            plan,
        );
        Self {
            sheet: Sheet::new("Context", Scope::ReadOnly, rows)
                .without_filter()
                .read_only()
                .with_note("Set the context window in the model's settings (/model)"),
        }
    }
}

/// The model and its use of the window first, then one row per part of
/// it: its tokens and its share of the window, then what each part of a
/// request may take under the plan. Without a known window (`0`) no share is
/// made up, and there is no buffer or free space to show.
fn rows(
    model: &str,
    used_tokens: usize,
    used: &[(String, usize)],
    window: usize,
    plan: WindowPlan,
) -> Vec<Row> {
    let usage = if window == 0 {
        format!("{} used{FACT_SEPARATOR}window unknown", count(used_tokens))
    } else {
        format!(
            "{} of {}{FACT_SEPARATOR}{:.0}%",
            count(used_tokens),
            count(window),
            share(used_tokens, window)
        )
    };
    let mut rows = vec![
        Row::fact("model", "Model", Some(model)),
        Row::fact("used", "Used", Some(&usage)),
    ];
    let mut parts: Vec<(String, usize)> = used.to_vec();
    if window != 0 {
        // The buffer is the compaction headroom kept free; free space is
        // what remains.
        let reserve = window.saturating_sub(plan.compact_trigger);
        let free = window.saturating_sub(used_tokens).saturating_sub(reserve);
        parts.push(("Autocompact buffer".to_string(), reserve));
        parts.push(("Free space".to_string(), free));
    }
    rows.extend(parts.iter().map(|(label, part)| {
        let value = if window == 0 {
            count(*part)
        } else {
            format!(
                "{}{FACT_SEPARATOR}{:.1}%",
                count(*part),
                share(*part, window)
            )
        };
        Row::fact(&format!("part:{label}"), label, Some(&value)).in_group("Window")
    }));
    // What each part of a request may take: the words `/status` and the
    // editor's `/context` use.
    rows.extend(agent::present::plan_rows(&plan).into_iter().map(|row| {
        Row::fact(&format!("plan:{}", row.field), &row.field, Some(&row.value)).in_group("Plan")
    }));
    rows
}

fn count(n: usize) -> String {
    format::tokens(n as u64)
}

fn share(tokens: usize, window: usize) -> f64 {
    debug_assert_ne!(window, 0);
    tokens as f64 / window as f64 * 100.0
}

impl SheetOwner for ContextSheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        _cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        match event {
            SheetEvent::Close => PanelAction::Close,
            _ => PanelAction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::sheet::RowKind;

    /// Each row as `label  value`.
    fn text(rows: &[Row]) -> String {
        rows.iter()
            .map(|row| match &row.kind {
                RowKind::Value { value, .. } => {
                    format!("{}  {}", row.label, value.clone().unwrap_or_default())
                }
                _ => row.label.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn unknown_window_is_named_without_fake_capacity_or_percentages() {
        let rows = rows(
            "openai:custom",
            4_371,
            &[("Messages".to_string(), 4_000)],
            0,
            WindowPlan::new(0),
        );
        let text = text(&rows);

        assert!(text.contains("Model  openai:custom"), "{text}");
        assert!(text.contains("Used  4.3k used · window unknown"), "{text}");
        assert!(text.contains("Messages  4k"), "{text}");
        assert!(!text.contains('%'), "{text}");
        assert!(!text.contains("Autocompact buffer"));
        assert!(!text.contains("Free space"));
    }

    #[test]
    fn known_window_keeps_percentages_and_capacity_rows() {
        let rows = rows(
            "openai:gpt",
            50_000,
            &[("Messages".to_string(), 40_000)],
            100_000,
            WindowPlan::new(100_000),
        );
        let text = text(&rows);

        assert!(text.contains("Used  50k of 100k · 50%"), "{text}");
        assert!(text.contains("\nMessages  40k · 40.0%\n"), "{text}");
        assert!(text.contains("Autocompact buffer"));
        assert!(text.contains("Free space"));
        assert!(rows.iter().all(|row| row.group.as_deref() == Some("Window")
            || row.group.as_deref() == Some("Plan")
            || ["model", "used"].contains(&row.id.as_str())));
    }

    /// What each part of a request may take sits under the window, in the
    /// words `/status` and the editor use.
    #[test]
    fn the_plan_is_shown_under_the_window_in_the_shared_words() {
        let plan = WindowPlan::new(100_000);
        let rows = rows("openai:gpt", 50_000, &[], 100_000, plan);
        let shared = agent::present::plan_rows(&plan);
        assert_eq!(shared.len(), 3);
        let text = text(&rows);
        for row in &shared {
            assert!(
                text.contains(&format!("{}  {}", row.field, row.value)),
                "{} in {text}",
                row.field
            );
        }
        assert!(rows
            .iter()
            .filter(|row| row.id.starts_with("plan:"))
            .all(|row| row.group.as_deref() == Some("Plan")));
    }
}
