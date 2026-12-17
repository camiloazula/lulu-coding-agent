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

/// What a command answers: its text, and what follows the text, in order.
pub(crate) struct CommandReply {
    /// The text the thread is told; nothing when the command has nothing to
    /// say.
    pub(crate) text: Option<String>,
    /// What follows the text, in the order it is sent.
    pub(crate) then: Vec<FollowUp>,
}

/// What a command's text is followed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FollowUp {
    /// The thread's conversation is read again: the command moved the
    /// thread to another, which what follows is about.
    Moved,
    /// The commands are asked for again and advertised.
    Commands,
    /// The config options are announced.
    Options,
    /// The mode is announced, and the config options with it.
    Mode,
    /// The keys the MCP servers are owed are read again.
    ServerKeys,
}

impl CommandReply {
    /// `text`, followed by nothing.
    pub(crate) fn said(text: impl Into<String>) -> Self {
        Self {
            text: Some(text.into()),
            then: Vec::new(),
        }
    }

    /// The reply, followed by `then` after what it already had.
    pub(crate) fn followed_by(mut self, then: &[FollowUp]) -> Self {
        self.then.extend_from_slice(then);
        self
    }

    /// The text (empty when there is none) and whether anything follows it.
    #[cfg(test)]
    pub(crate) fn into_parts(self) -> (String, bool) {
        (self.text.unwrap_or_default(), !self.then.is_empty())
    }
}

impl Answering<'_> {
    /// Send `reply` to the thread whose conversation was `conversation` when
    /// the command began: its text, then what follows it, in its order.
    pub(crate) async fn send(&self, reply: CommandReply, conversation: &str) -> Result<()> {
        if let Some(text) = reply.text {
            self.say(text)?;
        }
        let mut conversation = conversation.to_string();
        for follow in reply.then {
            match follow {
                FollowUp::Moved => conversation = self.state.conversation_for(self.session_id),
                FollowUp::Commands => {
                    let commands = self.state.refresh_commands(&conversation).await;
                    self.advertise(commands)?;
                }
                FollowUp::Options => self.announce_options(&conversation)?,
                FollowUp::Mode => self.announce_mode(&conversation)?,
                FollowUp::ServerKeys => self.state.read_server_keys().await,
            }
        }
        Ok(())
    }
}
