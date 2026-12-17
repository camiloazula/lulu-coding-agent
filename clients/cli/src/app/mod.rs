//! The `App` struct: all transient TUI state. Each part of it lives in its
//! own file with its methods; what belongs to no part is here: the `!cmd`
//! runs and the open sheet.
//!
//! What becomes of a `!cmd` run's output (design spec §9.18): `enter` saves
//! it into the conversation, `esc` leaves it out.
//!
//! The rules (a run that ends between turns is printed at once, one that ends
//! while a turn runs waits in the card, saved runs go with the next message
//! as a text part of their own) are `agent::shell::Runs`, the same in every
//! frontend. What is here is the terminal's: where a printed run goes (the
//! blocks the view prints) and when the turn is over.
//!
//! The open sheet, kept up to date with the session.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use agent::Config;
use agent::Part;
use agent::SlashCommandSpec;

use crate::panels::palette::{palette_command_entries, session_entries, setting_entries};
use crate::panels::{every_row, ActivePanel, PaletteSheet, SettingsContext};
use crate::turn::TurnBlock;
use agent::config_writer::ConfigWriter;
use agent::file_picker;
use agent::shell::Ended;
use agent::typed::SentHistory;

pub(crate) mod aside_run;
pub(crate) mod composer;
pub(crate) mod config_state;
pub(crate) mod detail_view;

pub(crate) mod conversation;
pub(crate) mod pending_reply_state;
pub(crate) mod question;
pub(crate) mod turn_state;
pub(crate) use agent::turn::Phase;
pub(crate) use composer::Attachment;
use composer::ComposerState;
use config_state::ConfigState;
#[cfg(test)]
pub(crate) use conversation::answering_agent;
pub(crate) use conversation::reserve_session_id;
use conversation::ConversationState;
pub(crate) use detail_view::DetailView;
use pending_reply_state::PendingReplyState;
pub(crate) use pending_reply_state::{
    LoadingSession, PendingAgentReplyKind, PendingReplyResolution, QueuedReload,
};
pub(crate) use question::{ApprovalPrompt, Confirmation};
pub(crate) use turn_state::PendingMsg;
use turn_state::TurnState;
pub(crate) mod reflow;

use reflow::ReflowState;

/// How long an armed double press (`ctrl+c` to quit, `esc` to clear the
/// input) stays live before it disarms. Long enough for a deliberate
/// double-press, short enough that a forgotten first press can't act
/// minutes later.
pub(crate) const DOUBLE_PRESS_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

/// What an `App` starts from: the model, the session's and the global
/// config, the session to resume, the agent's slash commands, the
/// workspace's folders and the capabilities the TUI reaches directly.
pub(crate) struct AppSeed {
    pub(crate) model: Option<agent::ModelRef>,
    pub(crate) cfg: Arc<Config>,
    pub(crate) global_cfg: Arc<Config>,
    pub(crate) session_id: Option<String>,
    pub(crate) slash_commands: Vec<SlashCommandSpec>,
    pub(crate) workspace_dirs: Arc<[PathBuf]>,
    pub(crate) capabilities: CapabilityHandles,
}

/// Bundle-owned capability controllers that the TUI can operate directly.
///
/// These are the same instances registered with the capability registry, so
/// panel actions and model tools always observe one MCP state rather
/// than consulting process-global fallbacks. `memory` is the bundle's session
/// memory: the session picker lists, loads, and deletes through it.
/// `registry` is the one the agent was built from: the capability panels list
/// its capabilities.
#[derive(Clone)]
pub(crate) struct CapabilityHandles {
    pub(crate) mcp: Arc<capability_mcp::McpCapability>,
    pub(crate) memory: Arc<dyn agent::capabilities_core::SessionMemory>,
    pub(crate) registry: Arc<agent::Registry>,
}

impl CapabilityHandles {
    pub(crate) fn new(
        mcp: Arc<capability_mcp::McpCapability>,
        memory: Arc<dyn agent::capabilities_core::SessionMemory>,
        registry: Arc<agent::Registry>,
    ) -> Self {
        Self {
            mcp,
            memory,
            registry,
        }
    }
}

#[cfg(test)]
impl Default for CapabilityHandles {
    /// Test handles. Session memory lives under the system temp dir, never
    /// the user's `~/.lulu/sessions`: a test turn reserves a session id.
    fn default() -> Self {
        Self::new(
            capability_mcp::McpCapability::shared(),
            capability_memory::MemoryCapability::with_file_backend(
                std::env::temp_dir().join(format!("lulu-cli-test-sessions-{}", std::process::id())),
            )
            .session_memory(),
            Arc::default(),
        )
    }
}

/// A config for tests that show or set a reasoning effort: the two legacy
/// providers declare their protocols' levels, because lulu offers and sends an
/// effort only for levels it can back and a bare default config backs
/// none.
#[cfg(test)]
pub(crate) fn test_config() -> Config {
    let mut cfg = Config::default();
    for provider in [
        agent::ProviderName::openai(),
        agent::ProviderName::anthropic(),
    ] {
        let protocol = cfg
            .protocol_of(&provider)
            .expect("a legacy provider names its protocol");
        cfg.providers.entry(provider).or_default().effort_levels = Some(
            agent::providers::effort_level_names(protocol)
                .into_iter()
                .map(String::from)
                .collect(),
        );
    }
    cfg
}

/// [`test_config`] in the `manual` permission mode: the drawing tests show the
/// mode that asks (a question card says why it asks), where a fresh config
/// would be in `auto`.
#[cfg(test)]
pub(crate) fn manual_test_config() -> Config {
    let mut cfg = test_config();
    capability_permission::PermissionConfigExt::set_permission_mode(&mut cfg, "manual");
    cfg
}

/// The levels a test provider declares under `effort_levels` (the `OpenAI`
/// protocol's), for fixtures that build a `ProviderConfig` by hand.
#[cfg(test)]
pub(crate) fn test_effort_levels() -> Vec<String> {
    agent::providers::effort_level_names(agent::BackendProtocol::OpenAi)
        .into_iter()
        .map(String::from)
        .collect()
}

/// Give `cfg` the `anthropic` and `openai` providers a user adds for the clouds,
/// each with its protocol and no key, for fixtures that list them.
#[cfg(test)]
pub(crate) fn with_cloud_providers(cfg: &mut Config) {
    for name in [
        agent::ProviderName::anthropic(),
        agent::ProviderName::openai(),
    ] {
        let protocol = name.legacy_protocol();
        cfg.providers.insert(
            name,
            agent::config::schema::ProviderConfig {
                protocol,
                ..Default::default()
            },
        );
    }
}

/// Aggregate root for transient TUI state.
pub(crate) struct App {
    pub(crate) conversation: ConversationState,
    pub(crate) composer: ComposerState,
    pub(crate) turn: TurnState,
    pub(crate) settings: ConfigState,
    pub(crate) pending_reply: PendingReplyState,
    pub(crate) session_id: Option<String>,
    pub(crate) panel: ActivePanel,
    /// A destructive action waiting on its confirmation (§9.11).
    pub(crate) confirmation: Option<Confirmation>,
    /// The side question on screen (§9.17), if any. It is never part of the
    /// conversation.
    pub(crate) aside: agent::aside::Asides,
    /// The answer's rows as `tui::aside_card` last wrapped them, with the width
    /// they were wrapped at: the card is measured and drawn every frame.
    pub(crate) aside_rows: std::cell::RefCell<Option<(usize, Vec<ratatui::text::Line<'static>>)>>,
    /// Finished `!cmd` runs waiting on save or skip, and the saved ones
    /// that go with the next message (§9.18).
    pub(crate) shell: agent::shell::Runs,
    /// The full-screen detail view (§9.15), while it is open.
    pub(crate) detail: Option<DetailView>,
    /// The settings tab last shown: `/settings` opens on it.
    pub(crate) settings_tab: crate::panels::SettingsTab,
    /// The welcome block printed at start-up, printed again by a reflow.
    pub(crate) welcome: crate::runtime::welcome::Welcome,
    /// The terminal's rows, as the run loop last sized the live area on
    /// them: a sheet takes at most its share of them (§9.12). `None` until
    /// then, and in tests that draw no terminal: no share applies.
    pub(crate) screen_rows: Option<u16>,
    pub(crate) app_start: Instant,
}

impl App {
    #[cfg(test)]
    pub(crate) fn new(
        model: Option<agent::ModelRef>,
        cfg: Arc<Config>,
        global_cfg: Arc<Config>,
        session_id: Option<String>,
        slash_commands: Vec<SlashCommandSpec>,
    ) -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::new_with_workspace_dirs(
            model,
            cfg,
            global_cfg,
            session_id,
            slash_commands,
            Arc::from(vec![cwd]),
        )
    }

    #[cfg(test)]
    pub(crate) fn new_with_workspace_dirs(
        model: Option<agent::ModelRef>,
        cfg: Arc<Config>,
        global_cfg: Arc<Config>,
        session_id: Option<String>,
        slash_commands: Vec<SlashCommandSpec>,
        workspace_dirs: Arc<[PathBuf]>,
    ) -> Self {
        Self::new_with_runtime_capabilities(AppSeed {
            model,
            cfg,
            global_cfg,
            session_id,
            slash_commands,
            workspace_dirs,
            capabilities: CapabilityHandles::default(),
        })
    }

    pub(crate) fn new_with_runtime_capabilities(seed: AppSeed) -> Self {
        let AppSeed {
            model,
            cfg,
            global_cfg,
            session_id,
            slash_commands,
            workspace_dirs,
            capabilities,
        } = seed;
        let (file_index_tx, file_index_rx) = std::sync::mpsc::channel();
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let fp_root = file_picker::resolve_scan_root(&workspace_dirs, &cwd);
        let scan_root = fp_root.clone();
        // The folders the session works in: the picker lists the project's
        // other folders too.
        let folders = workspace_dirs.to_vec();
        std::thread::spawn(move || {
            let _ = file_index_tx.send(file_picker::scan_project(&scan_root, &folders));
        });
        let config_stamp = file_stamp(&watched_config_file());

        Self {
            conversation: ConversationState {
                transcript: {
                    let mut transcript = agent::turn::Transcript::new();
                    transcript.set_taken_cap(conversation::TRANSCRIPT_CELL_CAP);
                    transcript
                },
                render_cache: crate::turn::RenderCache::default(),
                last_pushed_was_blank: true,
                last_pushed_kind: None,
                reflow: ReflowState::default(),
                folds: crate::scrollback::resume::Folds::default(),
            },
            composer: ComposerState {
                input_buf: String::new(),
                cursor_pos: 0,
                attachments: Vec::new(),
                next_attachment_id: 1,
                pastes: HashMap::new(),
                history: SentHistory::new(),
                palette_idx: 0,
                picker: file_picker::Picker::default(),
                file_index_rx: Some(file_index_rx),
                fp_root,
                closed_for: None,
                esc_armed_at: None,
            },
            turn: TurnState {
                is_streaming: false,
                ctrl_c_armed_at: None,
                pending_user_msgs: VecDeque::new(),
                stream_start: None,
                stream_out_tokens: 0,
                context_used_tokens: 0,
                context_window_tokens: 0,
                phase: Phase::default(),
                phase_at: Instant::now(),
                approval_prompt: None,
                suppress_agent_events_until_session_cleared: false,
                redo: None,
            },
            settings: ConfigState {
                model,
                agent_providers: cfg.providers.keys().cloned().collect(),
                config: cfg,
                global_config: global_cfg,
                workspace_dirs,
                capabilities,
                #[cfg(not(test))]
                config_writer: ConfigWriter::new(agent::config::user_config_path()),
                #[cfg(test)]
                config_writer: ConfigWriter::test_sink(),
                slash_commands,
                config_stamp,
                config_reload_wanted: false,
                session_permission_mode: None,
                session_effort: HashMap::new(),
                session_thinking: HashMap::new(),
                session_profile: None,
            },
            pending_reply: PendingReplyState {
                pending: None,
                generation: 0,
                loading: None,
                queued_reload: None,
                sent_providers: None,
                owed_message: None,
            },
            session_id,
            panel: ActivePanel::None,
            confirmation: None,
            aside: agent::aside::Asides::default(),
            aside_rows: std::cell::RefCell::new(None),
            shell: agent::shell::Runs::default(),
            detail: None,
            settings_tab: crate::panels::SettingsTab::default(),
            welcome: crate::runtime::welcome::Welcome::default(),
            screen_rows: None,
            app_start: Instant::now(),
        }
    }
}

impl App {
    /// A `!cmd` run ended with `block`, as [`Self::shell_run_ended`] has it
    /// without the run's conversation: a test's way to put a run in the card.
    #[cfg(test)]
    pub(crate) fn shell_run_finished(&mut self, block: TurnBlock) {
        let printed = self.shell.finished(block, self.turn.is_streaming);
        self.print_shell(printed);
    }

    /// A `!cmd` run ended as `ended`: a finished one asks; one you stopped is
    /// printed (during a turn, when it ends) and asks nothing.
    pub(crate) fn shell_run_ended(&mut self, ended: Ended) {
        let printed = self.shell.ended(ended, self.turn.is_streaming);
        self.print_shell(printed);
    }

    /// `esc`: stop the `!cmd` runs going. Each ends as the stopped step,
    /// which comes back through the run's channel like any other end.
    pub(crate) fn stop_shell_runs(&mut self) {
        self.shell.stop();
    }

    /// `enter save`, or a message sent or queued with the card up: every
    /// run asking is saved. One that waited out a turn is printed now if
    /// the turn is over, else when it ends.
    pub(crate) fn save_shell_runs(&mut self) {
        let printed = self.shell.save(self.turn.is_streaming);
        self.print_shell(printed);
    }

    /// `esc skip`: every run asking stays out of the conversation. A
    /// printed one gets a notice saying so; one that waited out a turn
    /// leaves nothing behind.
    pub(crate) fn skip_shell_runs(&mut self) {
        for notice in self.shell.skip() {
            crate::slash::sys_msg(self, notice);
        }
    }

    /// Print the saved runs that waited out a turn: called when the turn
    /// ends, after its own rows.
    pub(crate) fn print_saved_shell_runs(&mut self) {
        let printed = self.shell.print_saved();
        self.print_shell(printed);
    }

    /// The saved runs as parts for the message being sent (a card still up
    /// counts as saved: sending is saving), in the order they ran, each cut
    /// to the tool-output budget of the window. Empties the saved list.
    pub(crate) fn take_shell_parts(&mut self) -> Vec<Part> {
        let budget =
            agent::capabilities_core::spill::offload_budget(self.turn.context_window_tokens);
        let taken = self.shell.take_parts(self.turn.is_streaming, budget);
        self.print_shell(taken.print);
        taken.parts
    }

    fn print_shell(&mut self, blocks: Vec<TurnBlock>) {
        self.conversation.transcript.pending_blocks.extend(blocks);
    }
}

impl App {
    /// Open the palette (`ctrl+k`, §9.13) on every command, settings row
    /// and skill, and `sessions`, the recent ones. The command list and the
    /// file picker close under it. `tab` completes a command into the input
    /// only while the input is empty: it never replaces what was typed.
    pub(crate) fn open_palette(&mut self, sessions: &[agent::capabilities_core::SessionMeta]) {
        self.close_lists();
        let commands = crate::slash::palette(self);
        let completes = self.composer.input_buf.is_empty() && self.composer.attachments.is_empty();
        let settings = every_row(
            &self.settings_context(),
            &self.settings.config,
            &self.settings.global_config,
        );
        let mut entries = palette_command_entries(&commands, completes);
        entries.extend(setting_entries(settings));
        entries.extend(session_entries(sessions, chrono::Utc::now()));
        self.panel = ActivePanel::Palette(PaletteSheet::new(entries));
    }
    /// What the settings sheet's pages are built from: the agent's handles,
    /// and the session's settings as they stand now.
    pub(crate) fn settings_context(&self) -> SettingsContext {
        let handles = &self.settings.capabilities;
        SettingsContext {
            registry: Arc::clone(&handles.registry),
            mcp: Arc::clone(&handles.mcp),
            mode: self.permission_mode(),
            profile: self.profile(),
            effort_levels: self
                .settings
                .model
                .as_ref()
                .map(|model| agent::effort_levels_for(&self.settings.config, model))
                .unwrap_or_default(),
            effort_unavailable: self
                .settings
                .model
                .as_ref()
                .and_then(|model| agent::effort_unavailable(&self.settings.config, model)),
            effort: self.effort_level(),
            thinking: self.thinking_state(),
            workspace_dirs: Arc::clone(&self.settings.workspace_dirs),
            keys: Some(self.settings.config_writer.server_keys().clone()),
        }
    }

    /// Bring the open sheet up to date before the viewport is sized, before
    /// every frame and before every key: the settings sheet takes the
    /// session's settings as they are now (a model chosen on its Model tab
    /// changes the Effort tab's levels), then the sheet reads its rows again
    /// (see [`crate::panels::sheet::SheetOwner::refresh`]).
    pub(crate) fn refresh_panel(&mut self) {
        if matches!(self.panel, ActivePanel::Settings(_)) {
            let context = self.settings_context();
            if let ActivePanel::Settings(settings) = &mut self.panel {
                settings.set_context(context, &self.settings.config, &self.settings.global_config);
            }
        }
        self.panel
            .refresh(&self.settings.config, &self.settings.global_config);
    }
}

/// The user-global config file the external-edit watcher follows. A unit test
/// never reaches the real one (`user_config_path` creates the home folder),
/// so under test it is a path that does not exist.
pub(crate) fn watched_config_file() -> PathBuf {
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("lulu-watched-config-{}.yaml", std::process::id()))
    }
    #[cfg(not(test))]
    {
        agent::config::user_config_path()
    }
}

/// The stamp of a config file, swallowing any IO errors (missing file,
/// permission denied, …) by returning None. The polling loop treats None as
/// "not yet sampled" and uses the next successful read as the new baseline.
pub(crate) fn file_stamp(path: &std::path::Path) -> Option<agent::config::FileStamp> {
    agent::config::FileStamp::of_path(path)
}

#[cfg(test)]
mod tests;
