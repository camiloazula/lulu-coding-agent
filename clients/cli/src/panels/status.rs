//! The status sheet (§10 `/status`, read-only): the workspace, the model,
//! the capabilities and the checks, each a group of facts, then the
//! warnings.

use std::sync::Arc;

use agent::{Config, StatusReport, StatusRow};

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use agent::config_writer::ConfigWriter;

#[derive(Debug)]
pub(crate) struct StatusSheet {
    sheet: Sheet,
}

impl StatusSheet {
    pub(crate) fn new(report: StatusReport) -> Self {
        let mut rows = Vec::new();
        for (group, facts) in report.groups() {
            rows.extend(facts.iter().map(|fact| row(group, fact)));
        }
        let note = report.note();
        rows.extend(report.warnings.iter().enumerate().map(|(at, warning)| {
            Row::fact(&format!("warning/{at}"), warning, None)
                .detail(warning)
                .in_group("Warnings")
        }));
        Self::with_rows(rows, note)
    }

    /// No report to show: `message` says why.
    pub(crate) fn unavailable(message: &str) -> Self {
        Self::with_rows(Vec::new(), message)
    }

    fn with_rows(rows: Vec<Row>, note: &str) -> Self {
        let mut sheet = Sheet::new("Status", Scope::ReadOnly, rows)
            .read_only()
            .with_note(note);
        // Open on the first warning, when there is one.
        sheet.set_focus("warning/0");
        Self { sheet }
    }
}

/// A fact under its group: its field as a label, its value on the right.
fn row(group: &str, fact: &StatusRow) -> Row {
    Row::fact(
        &format!("{group}/{}", fact.field),
        &crate::format::label(&fact.field),
        Some(&fact.value),
    )
    .in_group(group)
}

impl SheetOwner for StatusSheet {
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

    fn report(warnings: &[&str]) -> StatusReport {
        StatusReport {
            workspace: vec![StatusRow::new("git", "main")],
            model: vec![StatusRow::new("max tokens", "4096")],
            limits: Vec::new(),
            openai: Vec::new(),
            capabilities: vec![StatusRow::new("profile", "agents")],
            checks: vec![StatusRow::new("tools", "ok")],
            warnings: warnings.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn each_section_is_a_group_of_labelled_facts() {
        let sheet = StatusSheet::new(report(&[]));
        let rows = sheet.sheet.rows();
        let groups: Vec<_> = rows.iter().filter_map(|row| row.group.as_deref()).collect();
        assert_eq!(groups, ["Workspace", "Model", "Capabilities", "Checks"]);
        let labels: Vec<_> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, ["Git", "Max tokens", "Profile", "Tools"]);
        assert!(labels.iter().all(|label| crate::format::is_label(label)));
        // Read-only: no row edits.
        let keymap = sheet.sheet.keymap();
        assert_eq!(keymap.binding(crate::keymap::Action::Edit), None);
    }

    /// A defined project's rows reach the sheet from the shared report, under
    /// Workspace right after the folder: what `/status` shows in the TUI.
    #[tokio::test]
    async fn a_defined_project_is_shown_under_workspace() {
        let primary = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let cfg = Config {
            projects: vec![agent::config::ProjectConfig {
                name: "lulu".to_string(),
                folders: vec![primary.path().to_path_buf(), library.path().to_path_buf()],
                guides: None,
            }],
            ..Config::default()
        };
        let sources = [primary.path().to_path_buf(), library.path().to_path_buf()];
        let report =
            agent::status_report::status_report(&cfg, None, 0, Vec::new(), None, &sources).await;
        let sheet = StatusSheet::new(report);
        let rows = sheet.sheet.rows();
        let labels: Vec<_> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels[..3], ["Cwd", "Project", "Sources"], "{labels:?}");
        assert_eq!(rows[1].group.as_deref(), Some("Workspace"));
    }

    /// Warnings come last, in their own group, and the sheet opens on the
    /// first; without any, the detail line says the setup looks sound.
    #[test]
    fn warnings_are_rows_and_the_sheet_opens_on_the_first() {
        let sheet = StatusSheet::new(report(&["No model configured.", "Old config."]));
        let focused = sheet.sheet.focused().unwrap();
        assert_eq!(focused.label, "No model configured.");
        assert_eq!(focused.group.as_deref(), Some("Warnings"));
        let sheet = StatusSheet::new(report(&[]));
        assert_eq!(sheet.sheet.focused().unwrap().label, "Git");
    }
}
