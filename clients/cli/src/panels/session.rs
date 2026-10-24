//! The sessions sheet (§10 `/resume`): the saved sessions, the pinned ones
//! first (marked `pinned`) and then the newest, archived ones left out;
//! `/resume --archived` opens it on those alone, each row marked. `enter`
//! loads the focused one (an archived one is restored by it); `ctrl+d`
//! deletes it, after asking.

use std::sync::Arc;

use agent::capabilities_core::SessionMeta;
use agent::Config;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner, MAX_LABEL};
use super::PanelAction;
use crate::format::FACT_SEPARATOR;
use agent::config_writer::ConfigWriter;

#[derive(Debug)]
pub(crate) struct SessionsSheet {
    sessions: Vec<SessionMeta>,
    sheet: Sheet,
}

impl SessionsSheet {
    pub(crate) fn new(sessions: Vec<SessionMeta>) -> Self {
        let sheet = Sheet::new("Sessions", Scope::Sessions, rows(&sessions))
            .loading()
            .deleting()
            .with_note("No saved sessions yet: each conversation is saved as it goes.");
        Self { sessions, sheet }
    }

    /// The archived sessions alone (`/resume --archived`).
    pub(crate) fn archived(sessions: Vec<SessionMeta>) -> Self {
        let sheet = Sheet::new("Archived sessions", Scope::Sessions, rows(&sessions))
            .loading()
            .deleting()
            .with_note("No archived sessions: /archive puts the current session away.");
        Self { sessions, sheet }
    }

    /// Drop the row for a session that no longer exists.
    pub(crate) fn remove_session(&mut self, session_id: &str) {
        self.sessions.retain(|session| session.id != session_id);
        self.sheet.set_rows(rows(&self.sessions));
    }

    #[cfg(test)]
    pub(crate) fn session_ids(&self) -> Vec<&str> {
        self.sessions
            .iter()
            .map(|session| session.id.as_str())
            .collect()
    }
}

/// The word that marks an archived session's row.
const ARCHIVED: &str = "archived";
/// The word that marks a pinned session's row.
const PINNED: &str = "pinned";

/// One row per session, an action that loads it: its title (its id when it
/// has none), then its turns, when it was last saved and, for a pinned or an
/// archived one, `pinned` or `archived`, and its id, model and folder on the
/// detail line.
fn rows(sessions: &[SessionMeta]) -> Vec<Row> {
    sessions
        .iter()
        .map(|session| {
            let title = session
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or(&session.id);
            let turns = match session.turns {
                1 => "1 turn".to_string(),
                turns => format!("{turns} turns"),
            };
            let saved = saved_at(&session.timestamp);
            let value = [
                turns.as_str(),
                saved.as_str(),
                if session.pinned.is_some() { PINNED } else { "" },
                if session.archived { ARCHIVED } else { "" },
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(FACT_SEPARATOR);
            let detail = [session.id.as_str(), &session.model, &session.cwd]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(FACT_SEPARATOR);
            // A title is cut to the label column (design spec §9.12), so
            // its turns line up.
            Row::action(
                &session.id,
                &crate::ui_text::truncate_to_width(title, MAX_LABEL),
                false,
            )
            .describe(&value)
            .asking(&agent::present::delete_session(&session.id))
            .detail(&detail)
        })
        .collect()
}

/// `2026-09-28 14:03` from an RFC 3339 timestamp; what it has otherwise.
fn saved_at(timestamp: &str) -> String {
    timestamp
        .chars()
        .take(16)
        .collect::<String>()
        .replace('T', " ")
}

impl SheetOwner for SessionsSheet {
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
            // The CLI dispatches `AgentOp::LoadSession` as a pending reply,
            // so the event loop stays responsive and a failed load is
            // reported instead of dropped.
            SheetEvent::Run(id) => PanelAction::LoadSession(id),
            // The delete runs through session memory in the CLI, which
            // reports it and drops the row only once the session is gone
            // (the active session is refused mid-turn).
            SheetEvent::Delete(id) => PanelAction::DeleteSession(id),
            SheetEvent::Close => PanelAction::Close,
            _ => PanelAction::None,
        }
    }
}
