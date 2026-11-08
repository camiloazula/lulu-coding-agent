//! Actions returned by panel key handlers.

/// Result of a panel's key handler.
#[derive(Debug)]
pub(crate) enum PanelAction {
    /// Keep the panel open, nothing else to do.
    None,
    /// Close the panel.
    Close,
    /// Load a saved session by id. The CLI dispatches `AgentOp::LoadSession`,
    /// tracks it as a pending reply, then surfaces the result without freezing
    /// the event loop.
    LoadSession(String),
    /// Delete a saved session by id, through the bundle's session memory,
    /// which removes its transcript and its workspace directory. The panel has
    /// already dropped the row; the CLI reports the outcome.
    DeleteSession(String),
    /// Activate a model: persist it and hot-swap the agent, keeping the panel
    /// open so the user stays on the list (the active marker just moves). The
    /// CLI handles the oneshot reply through pending-reply state.
    SwapModel(agent::ModelRef),
    /// Switch the session's reasoning effort for the selected provider and
    /// make it the configured default. The CLI routes this through
    /// `slash::permissions::set_effort`, as `/effort` does.
    SetEffort { level: String },
    /// Turn the session's thinking `on` or `off` for the selected provider
    /// and make it the configured default. The CLI routes this through
    /// `slash::permissions::set_thinking`, as `/thinking` does.
    SetThinking { state: String },
    /// Switch the session's permission mode and make it the configured
    /// default. The CLI routes this through
    /// `slash::permissions::set_permission_mode`, the one path that asks the
    /// agent and writes the config.
    SetPermissionMode { mode: capability_permission::Mode },
    /// Switch the session's convention profile and make it the configured
    /// default. The CLI routes this through `slash::profile::set_profile`, as
    /// `/profile` does.
    SetProfile { profile: agent::config::Profile },
    /// Tell the agent that `app.settings.config` was mutated and persisted — it
    /// should rebuild its agent bundle so the new `api_key` / `base_url` /
    /// capability slots take effect without a restart.
    ReloadConfig,
    /// [`Self::ReloadConfig`], and say `message` when the agent has the new
    /// config (a provider deleted).
    ReloadConfigWithMessage(String),
    /// [`Self::ReloadConfigWithMessage`] for a provider renamed from `from` to
    /// `to` (the config already holds it under `to`). The reload names the
    /// rename (`AgentOp::ReloadConfig { renames }`), so the agent and the TUI
    /// both move the session's effort with the name once the agent has the new
    /// config; a reload that does not happen moves neither.
    ProviderRenamed {
        from: agent::ProviderName,
        to: agent::ProviderName,
        message: String,
    },
    /// Write a provider's key to the OS keyring on a thread of its own (or
    /// rename or delete a provider that has one: the same steps in the same
    /// order), then finish the change on the event loop
    /// (`events::pending_reply`): the keyring can wait on the person, so the loop
    /// never calls it. The form that returned it shows `saving…` until the answer
    /// reaches [`SheetOwner::key_write_settled`](super::sheet::SheetOwner).
    WriteKey(Box<agent::provider_ops::KeyJob>),
    /// Skills panel changed durable trust or reloaded the skill roots. Refresh the
    /// running agent bundle and keep the panel open.
    SkillsRefresh,
    /// [`Self::SkillsRefresh`] saying `message` once the agent has the config
    /// (a skill was removed), instead of `Skills refreshed.`.
    SkillsRefreshWith(String),
    /// The Plugins sheet changed the config (a switch, a pin, a removal) or
    /// looked again: reload the agent from it, saying `message` once it has
    /// the config.
    PluginsRefresh(String),
    /// Surface a system message while keeping the panel open.
    Message(String),
    /// Close the panel and submit a slash command selected from a picker.
    RunSlashCommand(String),
    /// Open the settings sheet on `tab` with `row` focused (a settings row
    /// chosen in the palette).
    OpenSettings {
        tab: super::SettingsTab,
        row: String,
    },
    /// Close the panel and put this text in the input (`tab` on a command
    /// in the palette).
    CompleteInput(String),
    /// `/mcp` Reload: re-read global MCP config, reconcile persistent sessions,
    /// refresh MCP inventory, and rebuild the agent bundle.
    McpReload,
    /// Same as `McpReload`, with a panel-originated operation result surfaced
    /// in the turn area first.
    McpReloadWithMessage(String),
    /// `/mcp` Disconnect: close all persistent MCP sessions. The next MCP tool
    /// use reconnects lazily.
    McpDisconnect,
    /// `/browser` Restart: close the running Chrome and relaunch it with the
    /// current settings (also acts as Start when nothing is running). The CLI
    /// awaits the active browser capability's `restart`; the panel stays open so its
    /// Status row reflects the result.
    BrowserRestart,
    /// `/browser` Stop: close the running Chrome. The CLI awaits
    /// active browser capability's `stop`.
    BrowserStop,
}

impl From<agent::provider_ops::Effect> for PanelAction {
    /// What a panel does after a provider operation, as the TUI says it.
    fn from(effect: agent::provider_ops::Effect) -> Self {
        use agent::provider_ops::Effect;
        match effect {
            Effect::Nothing => Self::None,
            Effect::Reload => Self::ReloadConfig,
            Effect::ReloadWith(message) => Self::ReloadConfigWithMessage(message),
            Effect::Renamed { from, to, message } => Self::ProviderRenamed { from, to, message },
            Effect::WriteKey(job) => Self::WriteKey(job),
            Effect::Say(words) => Self::Message(words),
        }
    }
}

/// What a panel did when a key write ended: the action the same outcome had
/// when the form wrote its key on the loop itself.
#[cfg(test)]
pub(crate) trait NextAction {
    fn into_action(self) -> PanelAction;
}

#[cfg(test)]
impl NextAction for agent::provider_ops::Next {
    fn into_action(self) -> PanelAction {
        use agent::provider_ops::Next;
        match self {
            Next::Reload(None) => PanelAction::ReloadConfig,
            Next::Reload(Some(message)) => PanelAction::ReloadConfigWithMessage(message),
            Next::Renamed { from, to, message } => {
                PanelAction::ProviderRenamed { from, to, message }
            }
            Next::Refused(words) => PanelAction::Message(words),
            Next::Step(_) => PanelAction::None,
        }
    }
}
