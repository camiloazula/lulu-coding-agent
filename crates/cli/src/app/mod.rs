//! The `App` struct: all transient TUI state. Methods that mutate this state
//! live in `state.rs`.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use capabilities_core::{Capability, SlashCmd};
use config::Config;
use model::Part;

use crate::config_writer::ConfigWriter;
use crate::file_picker;
use crate::panels::ActivePanel;

/// Capability handle used by the slash dispatcher. Carries the trait
/// object for async dispatch + a snapshot of the commands it claims
/// (for palette listing and quick verb matching).
pub(crate) struct SlashCap {
    pub(crate) instance: Arc<dyn Capability>,
    pub(crate) commands: Vec<SlashCmd>,
}

/// An image attached in the composer via drag-drop. Held as structured state
/// (not text) so the path never has to be re-parsed out of the input: the
/// buffer shows a `[Image #id]` chip, and on submit the matching attachments
/// become real `Part::Image` content parts. Numbering is monotonic (ids are
/// never reused), so a chip's `[Image #id]` stays a stable, unambiguous handle.
pub(crate) struct Attachment {
    pub(crate) id: usize,
    /// The encoded image (`Part::Image`).
    pub(crate) part: Part,
}

impl Attachment {
    /// The breadcrumb shown in the input buffer and matched on submit.
    pub(crate) fn chip(&self) -> String {
        format!("[Image #{}]", self.id)
    }
}

/// A composed user message parked in the send queue while a turn streams.
/// Carries its attachments so a drop made mid-stream isn't lost.
pub(crate) struct PendingMsg {
    pub(crate) text: String,
    pub(crate) images: Vec<Part>,
}

pub(crate) mod reflow;
pub(crate) mod state;

use reflow::ReflowState;

/// How long an armed Ctrl+C quit stays live before it disarms. Long enough
/// for a deliberate double-press, short enough that a forgotten first press
/// can't quit the session minutes later.
pub(crate) const CTRL_C_QUIT_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

pub(crate) struct App {
    /// Finalized blocks waiting to flush into permanent scrollback. Each
    /// element will become its own `insert_before` call. New blocks are
    /// pushed here when a content boundary closes them, *not* at turn end.
    pub(crate) pending_blocks: Vec<crate::turn::TurnBlock>,
    /// Source-of-truth conversation log. Every block that finalizes (a
    /// pending block flushed to scrollback, or a stable chunk peeled off
    /// a streaming Text/Thinking buffer) lands here. The TUI uses this
    /// when terminal width changes and the previously-wrapped lines in
    /// the terminal's scrollback no longer fit — we wipe and re-emit
    /// from this source at the new width. `pending_blocks` is a transient
    /// queue; this is the durable record.
    pub(crate) transcript_cells: Vec<crate::turn::TranscriptCell>,
    /// The currently-streaming block. None between blocks (e.g. just after a
    /// boundary flush) and before the first event of a new turn.
    /// For Text/Thinking, `block.text` is just the partial trailing line —
    /// complete lines live in scrollback, pushed by `drain_streaming_lines`.
    pub(crate) active_block: Option<crate::turn::TurnBlock>,
    /// Markdown code-fence state for the currently-streaming Text block.
    /// Persists across per-line commits so a fence opened in one commit
    /// stays open for the next. Reset whenever `active_block` leaves Text.
    pub(crate) stream_in_fence: bool,
    /// True when the most recent line we pushed to scrollback was blank
    /// (no non-whitespace content). Used to collapse consecutive blank
    /// lines to exactly one — protects against the case where a model
    /// text block ends with `\n\n` and the joiner's inter-block blank
    /// line would otherwise stack into multiple empty rows.
    pub(crate) last_pushed_was_blank: bool,
    /// Kind of the most recently emitted block (from either the pending
    /// queue or the streaming active block). The scrollback joiner uses
    /// this to insert one blank line at every kind transition —
    /// section spacing applied uniformly regardless of which flush a
    /// block lands in.
    pub(crate) last_pushed_kind: Option<crate::turn::BlockKind>,
    pub(crate) input_buf: String,
    pub(crate) cursor_pos: usize,
    /// Images attached in the composer (drag-drop), shown as `[Image #id]`
    /// chips in `input_buf` and turned into `Part::Image` content parts on
    /// submit. See [`Attachment`].
    pub(crate) attachments: Vec<Attachment>,
    /// Monotonic id source for [`Attachment`] chips (never reused).
    pub(crate) next_attachment_id: usize,
    pub(crate) is_streaming: bool,
    /// Set when an idle Ctrl+C arms the quit sequence: quitting takes a
    /// SECOND Ctrl+C within [`CTRL_C_QUIT_WINDOW`], so a stray one can't kill
    /// the session. Any other key (or the window lapsing) disarms. The status
    /// bar shows "press ctrl+c again to exit" while armed.
    pub(crate) ctrl_c_armed_at: Option<Instant>,
    /// Messages the user submitted while a turn was in flight. Drained
    /// FIFO when streaming ends — one queued message kicks the next
    /// turn, the rest stay parked until that turn finishes too. Cancel
    /// (Esc/Ctrl+C) only stops the *current* turn; the queue survives
    /// and advances. Rendered as a dim stack directly above the input.
    pub(crate) pending_user_msgs: VecDeque<PendingMsg>,
    pub(crate) stream_start: Option<Instant>,
    /// Cumulative input/output tokens reported by the provider during
    /// the current stream. Updated by `EngineEvent::UsageUpdate` and
    /// reset to 0 at the start of each turn. The "Working" bar uses
    /// them to render the same `Xs - ↑in ↓out tokens` shape as the
    /// end-of-turn stats line — providers that don't ship incremental
    /// usage simply leave these at 0 until `Done`.
    pub(crate) stream_in_tokens: u32,
    pub(crate) stream_out_tokens: u32,
    /// Latest next-request estimate vs. model context-window in tokens.
    /// Source: `EngineEvent::ContextUsage` (emitted after compaction, after
    /// each turn, and after a config reload). Drives the context-utilisation
    /// gauge in the status bar; both stay 0 until the first event arrives.
    pub(crate) context_used_tokens: usize,
    pub(crate) context_window_tokens: usize,
    /// Wall-clock when the current Thinking block started — set by
    /// `append_thinking` on the first delta of a new block, cleared in
    /// `flush_active`. The settled `TurnBlock::Thinking.elapsed_ms` is
    /// computed off this. Per-block (not per-turn) because a single
    /// turn may contain multiple Thinking blocks interleaved with
    /// tool calls.
    pub(crate) thinking_started_at: Option<Instant>,
    /// Wall-clock when the active tool call started — set by the `ToolStart`
    /// engine event, consumed (taken) by `ToolEnd` to stamp the settled
    /// `TurnBlock::ToolCall.elapsed_ms`. Per-call, like `thinking_started_at`:
    /// tools run serially, so a single instant tracks the in-flight call.
    pub(crate) tool_started_at: Option<Instant>,
    /// Turn-level thinking view state: `true` = show every settled Thinking
    /// block's reasoning body, `false` = collapse to the compact `◇ Thought
    /// for Xs` row. Toggled by `Ctrl+R` (see `toggle_current_turn_thinking`)
    /// and inherited by blocks as they settle (`flush_active`), so a mid-turn
    /// toggle also reveals thinking segments that arrive after the press.
    /// Reset to collapsed at the start of every turn.
    pub(crate) thinking_expanded: bool,
    pub(crate) input_history: Vec<String>,
    pub(crate) history_idx: i32,
    pub(crate) session_id: Option<String>,
    /// Engine-authoritative resolved model name. Updated from engine replies
    /// after swaps/reloads, not from local config guesses.
    pub(crate) model_name: String,
    pub(crate) palette_idx: i32,
    /// Shared config Arc — used by slash commands that need to read or write
    /// settings (telemetry, prompt, capability state…).
    pub(crate) config: Arc<Config>,
    /// User-global config document. Runtime saves mutate and persist this doc,
    /// never the merged global⊕project view in `config`.
    pub(crate) global_config: Arc<Config>,
    /// Single serialized writer for runtime config saves.
    pub(crate) config_writer: ConfigWriter,
    /// Last fully-rendered assistant response — preserved here so /copy can
    /// grab it even after the turn has been flushed to scrollback.
    pub(crate) last_response: String,
    /// Currently-open overlay panel (None when streaming view is shown).
    pub(crate) panel: ActivePanel,
    /// Stable anchor for animation timing. Spinners and other time-driven UI
    /// derive their phase from `app_start.elapsed()` so a new `Instant::now()`
    /// on every frame doesn't reset the phase to zero.
    pub(crate) app_start: Instant,
    // ── @-mention file picker ────────────────────────────────────────────────
    /// Cached flat file index, filled in from `file_index_rx` once the
    /// background scan (kicked off in `App::new`) completes.
    pub(crate) file_index: Option<Vec<file_picker::FileEntry>>,
    /// Receiving end of the background file-index scan. `scan_files` walks
    /// the whole repo tree (up to depth 6 / 5000 entries) and used to run
    /// synchronously on the event-loop thread the first time `@` opened the
    /// picker, freezing input/rendering on a large repo; spawning it on a
    /// plain OS thread at startup means the first `@`-mention just checks
    /// whether the result has arrived yet instead of blocking. `None` once
    /// drained into `file_index`.
    pub(crate) file_index_rx: Option<std::sync::mpsc::Receiver<Vec<file_picker::FileEntry>>>,
    /// Filtered entries currently visible in the picker overlay.
    pub(crate) fp_entries: Vec<file_picker::FileEntry>,
    /// Selected entry index within `fp_entries`.
    pub(crate) fp_idx: usize,
    /// Byte position of the active `@` in `input_buf` (None when no picker).
    pub(crate) fp_at_char: Option<usize>,
    /// Query string captured during the previous refresh. Used to decide when
    /// to reset `fp_idx`: only on a real query change (typing/backspace), not
    /// on cursor moves like the arrow-key navigation that drives the picker.
    pub(crate) fp_last_query: String,
    /// Pending interactive approval prompt. When `Some`, the TUI renders
    /// an overlay above the input asking the user to allow/deny the
    /// tool call, and keystrokes are intercepted (y/n/esc). Cleared
    /// once the user answers, which fires `EngineOp::ApprovalResponse`.
    pub(crate) approval_prompt: Option<ApprovalPrompt>,
    /// Loaded capabilities that contribute slash commands. The slash
    /// dispatcher walks this list before falling through to the built-in
    /// commands so capabilities can own their own verbs.
    pub(crate) slash_caps: Vec<SlashCap>,
    /// Last-seen mtime of the user-global config file. Set whenever the
    /// CLI itself saves the file or notices an external edit; the run
    /// loop polls the file's mtime and triggers a reload when it
    /// advances past this value. `None` means "not yet sampled" — the
    /// first observation just seeds the baseline, no reload.
    pub(crate) config_mtime: Option<SystemTime>,
    /// Reply-bearing engine op currently in flight from the TUI. Kept as App
    /// state so the event loop can keep rendering and polling keys while the
    /// reply is outstanding.
    pub(crate) pending_engine_reply: Option<PendingEngineReply>,
    /// Set by `/clear` when a turn is in flight. The engine may still have
    /// buffered deltas or completion events from the cancelled/old turn; the
    /// CLI ignores engine events until it receives `SessionCleared`.
    pub(crate) suppress_engine_events_until_session_cleared: bool,
    /// Monotonic guard for late engine replies. Local state changes that should
    /// not be clobbered by an abandoned reply advance this generation.
    pub(crate) engine_reply_generation: u64,
    /// Debounced scheduler for transcript-driven scrollback rebuilds on
    /// terminal resize. Holds last-observed width, last-rebuilt width,
    /// and the pending deadline. See `app::reflow` for the state machine.
    pub(crate) reflow: ReflowState,
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovalPrompt {
    pub(crate) approval_id: u64,
    pub(crate) tool_name: String,
    pub(crate) args_summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingEngineReplyKind {
    ModelChange,
    ConfigReload,
    SessionLoad,
    Compact,
    ContextReport,
}

impl PendingEngineReplyKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ModelChange => "model change",
            Self::ConfigReload => "config reload",
            Self::SessionLoad => "session load",
            Self::Compact => "compaction",
            Self::ContextReport => "context report",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PendingEngineReply {
    pub(crate) generation: u64,
    pub(crate) kind: PendingEngineReplyKind,
    pub(crate) abandoned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingReplyResolution {
    Active,
    Abandoned,
    Stale,
}

impl App {
    pub(crate) fn new(
        model_name: String,
        config: Arc<Config>,
        global_config: Arc<Config>,
        session_id: Option<String>,
        slash_caps: Vec<SlashCap>,
    ) -> Self {
        // Kick off the file-index scan now, on a plain OS thread (not the
        // tokio reactor the event loop also uses), so it runs concurrently
        // with startup instead of stalling the first `@`-mention later.
        let (file_index_tx, file_index_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
            let root = file_picker::resolve_scan_root(&cwd);
            let _ = file_index_tx.send(file_picker::scan_files(&root));
        });

        Self {
            pending_blocks: Vec::new(),
            transcript_cells: Vec::new(),
            active_block: None,
            stream_in_fence: false,
            last_pushed_was_blank: true, // suppress any initial leading blank
            last_pushed_kind: None,
            input_buf: String::new(),
            cursor_pos: 0,
            attachments: Vec::new(),
            next_attachment_id: 1,
            is_streaming: false,
            ctrl_c_armed_at: None,
            pending_user_msgs: VecDeque::new(),
            stream_start: None,
            stream_in_tokens: 0,
            stream_out_tokens: 0,
            context_used_tokens: 0,
            context_window_tokens: 0,
            thinking_started_at: None,
            tool_started_at: None,
            thinking_expanded: false,
            input_history: Vec::new(),
            history_idx: -1,
            session_id,
            model_name,
            palette_idx: 0,
            config,
            global_config,
            // Unit tests get a throwaway sink so a test `App` can never write
            // the real `~/.lulu/config.yaml` (see `ConfigWriter::test_sink`).
            #[cfg(not(test))]
            config_writer: ConfigWriter::user(),
            #[cfg(test)]
            config_writer: ConfigWriter::test_sink(),
            last_response: String::new(),
            panel: ActivePanel::None,
            app_start: Instant::now(),
            file_index: None,
            file_index_rx: Some(file_index_rx),
            fp_entries: Vec::new(),
            fp_idx: 0,
            fp_at_char: None,
            fp_last_query: String::new(),
            approval_prompt: None,
            slash_caps,
            config_mtime: file_mtime(&config::user_config_path()),
            pending_engine_reply: None,
            suppress_engine_events_until_session_cleared: false,
            engine_reply_generation: 0,
            reflow: ReflowState::default(),
        }
    }
}

/// Read the mtime of a config file, swallowing any IO errors (missing
/// file, permission denied, …) by returning None. The polling loop
/// treats None as "not yet sampled" and uses the next successful read
/// as the new baseline.
pub(crate) fn file_mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok().and_then(|m| m.modified().ok())
}
