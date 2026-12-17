//! What a command needs to answer the editor: the state, the connection, the
//! thread it was typed in and the prompt that runs it, with the updates a
//! command sends.

use super::super::{
    AcpState, AvailableCommand, Client, ConnectionTo, Result, SessionId, SessionUpdate,
};
use crate::prompts::Running;

/// A command's answer in the making: where it goes and what runs it.
pub(crate) struct Answering<'a> {
    pub(crate) state: &'a AcpState,
    pub(crate) cx: &'a ConnectionTo<Client>,
    /// The editor's thread the command was typed in.
    pub(crate) session_id: &'a SessionId,
    /// The prompt that runs it: its first step is taken through it.
    pub(crate) running: &'a Running,
}

impl Answering<'_> {
    /// Send `text` to the thread as the agent's message.
    pub(crate) fn say(&self, text: impl Into<String>) -> Result<()> {
        self.state.emit_agent_text(self.cx, self.session_id, text)
    }

    /// Send `update` to the thread.
    pub(crate) fn chunk(&self, update: SessionUpdate) -> Result<()> {
        self.state.chunk(self.cx, self.session_id, update)
    }

    /// Tell the thread the commands it may run now.
    pub(crate) fn advertise(&self, commands: Vec<AvailableCommand>) -> Result<()> {
        self.state
            .advertise_commands(self.cx, self.session_id, commands)
    }

    /// Tell the thread the mode of `conversation`, and its config options.
    pub(crate) fn announce_mode(&self, conversation: &str) -> Result<()> {
        self.state
            .announce_mode(self.cx, self.session_id, conversation)
    }

    /// Tell the thread the config options of `conversation`.
    pub(crate) fn announce_options(&self, conversation: &str) -> Result<()> {
        self.state
            .announce_config_options(self.cx, self.session_id, conversation)
    }
}
