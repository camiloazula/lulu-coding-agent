//! Which session the TUI's engine ops name.
//!
//! The engine holds no session: every op that touches the conversation names
//! it. The TUI's current conversation is `App::session_id`, set when a session
//! is reserved, loaded, or reported saved, and cleared by `/clear`.

use crate::app::App;

impl App {
    /// The session id an engine op names: the current conversation, or empty
    /// before its first turn (an op then covers no saved history).
    pub(crate) fn conversation_id(&self) -> String {
        self.session_id.clone().unwrap_or_default()
    }

    /// The session id for a model turn. Before the first turn of a
    /// conversation, one is reserved through session memory so the turn is
    /// saved under an id the TUI already knows. If memory cannot reserve one,
    /// the turn still runs under an empty id and is not saved.
    pub(crate) async fn session_for_turn(&mut self) -> String {
        if let Some(id) = &self.session_id {
            return id.clone();
        }
        let cwd = self
            .settings
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        match self
            .settings
            .capabilities
            .memory
            .reserve_session_id(&cwd)
            .await
        {
            Ok(id) => {
                self.session_id = Some(id.clone());
                id
            }
            Err(error) => {
                tracing::warn!(%error, "no session id reserved; this turn will not be saved");
                String::new()
            }
        }
    }
}
