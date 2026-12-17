//! The `App` struct: all transient TUI state. Methods that mutate this state
//! live in `state.rs`.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use agent::Config;
use agent::Part;
use agent::SlashCommandSpec;

use crate::panels::ActivePanel;
use agent::config_writer::ConfigWriter;
use agent::file_picker;
use agent::typed::SentHistory;

/// An image attached in the composer via drag-drop. Held as structured state
/// (not text) so the path never has to be re-parsed out of the input: the
/// buffer shows a `[Image #id]` chip, and on submit the matching attachments
/// become real `Part::Image` content parts. Numbering is monotonic (ids are
/// never reused), so a chip's `[Image #id]` stays a stable, unambiguous handle.
#[derive(Clone)]
pub(crate) struct Attachment {
    pub(crate) id: usize,
    /// The encoded image (`Part::Image`).
    pub(crate) part: Part,
}

impl Attachment {
    /// The breadcrumb shown in the input buffer and matched on submit.
    pub(crate) fn chip(&self) -> String {
        agent::typed::image_chip(self.id)
    }
}

/// A composed user message parked in the send queue while a turn streams.
/// Carries its attachments so a drop made mid-stream isn't lost.
pub(crate) struct PendingMsg {
    pub(crate) text: String,
    pub(crate) images: Vec<Part>,
}

pub(crate) mod aside_run;
pub(crate) mod detail_view;

pub(crate) mod question;
pub(crate) mod shell;
pub(crate) use agent::turn::Phase;
pub(crate) use detail_view::DetailView;
pub(crate) use question::{ApprovalPrompt, Confirmation};
pub(crate) mod reflow;
pub(crate) mod state;

use reflow::ReflowState;

/// How long an armed double press (`ctrl+c` to quit, `esc` to clear the
/// input) stays live before it disarms. Long enough for a deliberate
/// double-press, short enough that a forgotten first press can't act
/// minutes later.
pub(crate) const DOUBLE_PRESS_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

/// Durable conversation and scrollback state: the SDK's transcript of it
/// (`agent::turn`, which owns every rule of what a turn is), plus what only a
/// terminal needs to print it.
///
pub(crate) struct ConversationState {
    pub(crate) transcript: agent::turn::Transcript,
    /// What each taken block rendered to (`scrollback::reflow_now`).
    pub(crate) render_cache: crate::turn::RenderCache,
    pub(crate) last_pushed_was_blank: bool,
    pub(crate) last_pushed_kind: Option<crate::turn::BlockKind>,
    pub(crate) reflow: ReflowState,
    /// What a loaded session's turns print in place of their cells
    /// (`scrollback::resume`).
    pub(crate) folds: crate::scrollback::resume::Folds,
}

/// Composer, history, command-palette, and file-picker state.
pub(crate) struct ComposerState {
    pub(crate) input_buf: String,
    pub(crate) cursor_pos: usize,
    pub(crate) attachments: Vec<Attachment>,
    pub(crate) next_attachment_id: usize,
    /// The long pastes the input stands for with a chip, by the id in the chip
    /// (shared with `[Image #N]`, so no two chips ever repeat). Kept for the
    /// session: a chip recalled from history, queued behind a turn or sent
    /// back by a failed load still names its text.
    pub(crate) pastes: HashMap<usize, agent::paste::PastedText>,
    /// The messages sent, walked with `↑` and `↓`, and the images an entry
    /// brings back with it (see `App::keep_images_in_history`): a failed
    /// load's queued message returned while the input held other text. `↑` to
    /// the entry puts them back under their chips.
    pub(crate) history: SentHistory<Attachment>,
    /// The `/` palette's focus: rows moved from where it starts (`cmd_focus`).
    pub(crate) palette_idx: i32,
    /// The `@` picker's state (`agent::file_picker`): the files read, the
    /// mention it follows and its rows.
    pub(crate) picker: file_picker::Picker,
    pub(crate) file_index_rx: Option<std::sync::mpsc::Receiver<file_picker::Scan>>,
    /// The folder the file picker lists from, named on its title row.
    pub(crate) fp_root: PathBuf,
    /// The input text `esc` closed the command list or the file picker at:
    /// both stay closed until the text changes (the esc ladder, spec §6.2).
    pub(crate) closed_for: Option<String>,
    /// When a first `esc` on an idle input with text armed the clear the
    /// second one does (the esc ladder's last step, spec §6.2).
    pub(crate) esc_armed_at: Option<Instant>,
}

/// State that exists only while coordinating a model turn.
pub(crate) struct TurnState {
    pub(crate) is_streaming: bool,
    pub(crate) ctrl_c_armed_at: Option<Instant>,
    pub(crate) pending_user_msgs: VecDeque<PendingMsg>,
    pub(crate) stream_start: Option<Instant>,
    pub(crate) stream_out_tokens: u32,
    pub(crate) context_used_tokens: usize,
    pub(crate) context_window_tokens: usize,
    /// What the turn is doing now, from the last event that says so: the
    /// live line's label and the pending step row (§7). Reset when a turn
    /// starts and ends.
    pub(crate) phase: Phase,
    /// When the live line's word last changed: the light's sweep counts
    /// its frames from here, so a new word starts a fresh sweep (§7).
    pub(crate) phase_at: Instant,
    pub(crate) approval_prompt: Option<ApprovalPrompt>,
    pub(crate) suppress_agent_events_until_session_cleared: bool,
    /// What `enter` on the empty input does: the last turn ended on a problem
    /// with an `enter` key (§9.10). Cleared when the next turn starts.
    pub(crate) redo: Option<crate::keymap::Redo>,
}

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

/// Runtime settings and the agent-authoritative command/model catalog.
pub(crate) struct ConfigState {
    pub(crate) model: Option<agent::ModelRef>,
    pub(crate) config: Arc<Config>,
    pub(crate) global_config: Arc<Config>,
    /// Workspace roots owned by the active agent bundle. Frontend-only
    /// discovery (file mentions and the skills panel) must use this snapshot
    /// instead of process-global workspace state.
    pub(crate) workspace_dirs: Arc<[PathBuf]>,
    pub(crate) capabilities: CapabilityHandles,
    pub(crate) config_writer: ConfigWriter,
    pub(crate) slash_commands: Vec<SlashCommandSpec>,
    /// The stamp (modification time and inode) of the user-global config file
    /// as this process last saw it: the external-edit watcher reloads when the
    /// file has another.
    pub(crate) config_stamp: Option<agent::config::FileStamp>,
    /// A reload from disk is wanted whatever the stamp says: the one that was
    /// under way was dropped because this process saved meanwhile.
    pub(crate) config_reload_wanted: bool,
    /// The providers the config the agent runs on has: what the last config it
    /// accepted named. A provider in it that a later config lacks was deleted
    /// (or renamed by hand), and the agent forgets the session's levels for it.
    pub(crate) agent_providers: BTreeSet<agent::ProviderName>,
    /// The permission mode the current session chose, as the agent confirmed
    /// it (`SessionSettingChanged`); `None` runs at the configured default.
    /// Reset at every session boundary, as the agent resets it.
    pub(crate) session_permission_mode: Option<capability_permission::Mode>,
    /// The reasoning effort the current session chose, per provider, as the
    /// agent confirmed it; a provider missing here runs at the configured
    /// default. Reset at every session boundary, as the agent resets it.
    pub(crate) session_effort: HashMap<agent::ProviderName, String>,
    /// The thinking switch the current session chose, per provider, as the
    /// agent confirmed it; a provider missing here runs at the configured
    /// default. Reset at every session boundary, as the agent resets it.
    pub(crate) session_thinking: HashMap<agent::ProviderName, String>,
    /// The convention profile the current session chose, as the agent
    /// confirmed it; `None` runs at the configured default. Reset at every
    /// session boundary, as the agent resets it.
    pub(crate) session_profile: Option<agent::config::Profile>,
}

/// Generation-guarded reply operation currently awaiting agent acknowledgement.
pub(crate) struct PendingReplyState {
    pub(crate) pending: Option<PendingAgentReply>,
    pub(crate) generation: u64,
    /// The session a `/resume` load is switching to, while it is pending:
    /// a setting changed meanwhile names it (the agent applies it after the
    /// load, in op order), and what the agent confirms for it is kept here
    /// until the load lands. `None` when no load is pending.
    pub(crate) loading: Option<LoadingSession>,
    /// A config reload asked for while another operation held the slot (the
    /// TUI's config is ahead of the agent's until it is sent): sent when the slot
    /// frees, from the config as it is then.
    pub(crate) queued_reload: Option<QueuedReload>,
    /// The providers the config handed to the agent with the operation now
    /// pending names (a reload, a model change): what the agent's config has once
    /// it answers ([`App::agent_adopted`]).
    pub(crate) sent_providers: Option<BTreeSet<agent::ProviderName>>,
    /// The part of the pending reload's message that a skipped reload owed (the
    /// rename notice folded into it), apart from the reload's own: a disk read
    /// whose result is not adopted drops its own words and keeps these.
    pub(crate) owed_message: Option<String>,
}

/// What a skipped config reload still owes the agent: the message to say when it
/// lands and the provider renames it names (`AgentOp::ReloadConfig { renames }`).
/// Several skipped reloads are one: their messages join and their renames
/// follow in order, a rename of a name an earlier one made composing with it.
#[derive(Debug, Default)]
pub(crate) struct QueuedReload {
    pub(crate) message: Option<String>,
    pub(crate) renames: Vec<(agent::ProviderName, agent::ProviderName)>,
}

impl QueuedReload {
    /// This reload and the `later` one, as one.
    pub(crate) fn then(mut self, later: Self) -> Self {
        self.message = match (self.message, later.message) {
            (Some(first), Some(second)) => Some(format!("{first} {second}")),
            (first, second) => first.or(second),
        };
        for (from, to) in later.renames {
            match self.renames.iter().position(|(_, made)| *made == from) {
                Some(at) if self.renames[at].0 == to => {
                    self.renames.remove(at);
                }
                Some(at) => self.renames[at].1 = to,
                None => self.renames.push((from, to)),
            }
        }
        self
    }
}

/// A session being loaded, and the live settings the agent confirmed for it
/// before the load landed (`name`, `value`).
pub(crate) struct LoadingSession {
    pub(crate) id: String,
    pub(crate) settings: Vec<(String, String)>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingAgentReplyKind {
    ModelChange,
    ConfigReload,
    McpReload,
    SessionLoad,
    Compact,
    ContextReport,
    /// A provider's API key being written to the OS keyring, off the event loop.
    ProviderKey,
    /// The config files read, and the keys fetched, for an external edit, off the
    /// event loop.
    ConfigRead,
}

impl PendingAgentReplyKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ModelChange => "model change",
            Self::ConfigReload => "config reload",
            Self::McpReload => "MCP reload",
            Self::SessionLoad => "session load",
            Self::Compact => "compaction",
            Self::ContextReport => "context report",
            Self::ProviderKey => "API key save",
            Self::ConfigRead => "config reload",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PendingAgentReply {
    pub(crate) generation: u64,
    pub(crate) kind: PendingAgentReplyKind,
    pub(crate) abandoned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingReplyResolution {
    Active,
    Abandoned,
    Stale,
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
                    transcript.set_taken_cap(state::TRANSCRIPT_CELL_CAP);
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
