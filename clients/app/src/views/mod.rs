//! The one window (`app.md` §7): the sidebar running to the top with the
//! window controls, the transcript, and the composer with its tray. No
//! header, no status line, no hint row.

mod commands;
mod composer;
pub use commands::on_app_action;
pub use composer::Which;
pub mod help;
mod inspector;
mod keycap;
pub mod palette;
pub mod pane;
mod popover;
pub mod settings;
mod sidebar;
mod transcript;
mod tray;

pub use pane::{Pane, StepKey, Tab};
pub use transcript::TranscriptState;

use std::path::PathBuf;
use std::sync::Arc;

use agent::capabilities_core::{SessionMemory, SessionMeta};
use agent::{AgentEvent, AgentOp};
use futures::channel::mpsc::UnboundedReceiver;
use futures::StreamExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::{
    div, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, TestSupportExt as _, Window,
};

use crate::bridge::{drain_ready, Bridge};
use crate::clock::Clock;
use crate::conversation::{Conversation, Effect};
use crate::facts::Facts;
use crate::keymap;
use crate::sessions::{self, SessionRow};
use crate::settings::Saver;
use crate::theme::tokens;
use palette::Palette;

/// How often the window ticks while a turn runs.
const TICK: std::time::Duration = std::time::Duration::from_millis(80);

/// The window's way to the agent: absent when a test draws a scripted turn.
#[derive(Clone)]
pub struct Link {
    pub bridge: Bridge,
    pub op_tx: tokio::sync::mpsc::Sender<AgentOp>,
    pub memory: Arc<dyn SessionMemory>,
    /// What saves a choice as the default (`⌘S` in a popover).
    pub saver: Arc<Saver>,
}

/// The window's root view.
pub struct Workspace {
    link: Option<Link>,
    pub conversation: Conversation,
    /// The transcript's list and what the person opened in it.
    pub transcript: TranscriptState,
    /// How many files the session's tools have changed, from the io
    /// capability's record: the last turn's footer says so.
    pub files_changed: usize,
    /// The review pane: Steps and Changes (`app.md` §14).
    pane: Pane,
    /// The window's tick, once every 80 ms while a turn runs (as the TUI's):
    /// it turns the ring and moves the light, and draws the clock of a turn.
    /// Nothing animates on a frame callback of its own, which would draw the
    /// whole window at the display's rate.
    tick: u32,
    ticking: bool,
    pub facts: Facts,
    /// This workspace's saved sessions, newest first.
    pub sessions: Vec<SessionRow>,
    /// The session the conversation is saved as; `None` until the first
    /// message reserves one.
    pub current: Option<String>,
    /// One-time notices from the start, shown above the conversation.
    pub notices: Vec<String>,
    workspace: PathBuf,
    clock: Clock,
    composer: composer::Composer,
    /// The palette over the window, while it is open.
    palette: Option<Entity<Palette>>,
    palette_events: Option<Subscription>,
    /// The context inspector over the composer, while it is open.
    inspector: Option<inspector::Open>,
    /// The saved sessions of every workspace, for the palette's Sessions
    /// group: read when the palette opens and again when a session is saved.
    all_sessions: Vec<SessionMeta>,
    /// The search of transcripts for the palette's filter, waiting out the
    /// typing; a newer one replaces it.
    search: Option<gpui_kit::Task<()>>,
    /// `⌘B` hid the sidebar.
    sidebar_hidden: bool,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    /// The window over `link`'s agent, applying what `events` brings; both
    /// absent for a scripted window.
    pub fn new(
        link: Option<Link>,
        events: Option<UnboundedReceiver<AgentEvent>>,
        facts: Facts,
        workspace: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = composer::Composer::new(window, cx);
        if let Some(mut events) = events {
            // Everything already queued when the task wakes is applied in
            // one update: a burst of streamed text redraws once.
            cx.spawn(async move |this, cx| {
                while let Some(first) = events.next().await {
                    let batch = drain_ready(first, &mut events);
                    if this
                        .update(cx, |ws, cx| ws.apply_events(batch, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let mut this = Self {
            link,
            conversation: Conversation::default(),
            transcript: TranscriptState::new(cx),
            files_changed: 0,
            pane: Pane::new(cx),
            tick: 0,
            ticking: false,
            facts,
            sessions: Vec::new(),
            current: None,
            notices: Vec::new(),
            workspace,
            clock: Clock::default(),
            composer,
            palette: None,
            palette_events: None,
            inspector: None,
            all_sessions: Vec::new(),
            search: None,
            sidebar_hidden: false,
            _subscriptions: Vec::new(),
        };
        // Settings reaches the running app through this window.
        if let Some(link) = &this.link {
            settings::register(link, cx.weak_entity(), cx);
        }
        this.conversation.set_workspace(this.workspace.clone());
        this.refresh_sessions(cx);
        this
    }

    /// Hold the window's clock still, so a render reads the same on every
    /// run (`clock::Clock::Still`); for a test, before anything is shown.
    pub fn hold_clock_still(&mut self) {
        self.clock = Clock::Still;
        self.conversation.set_clock(Clock::Still);
    }

    /// Whether the clock is held still (a scripted window): nothing turns or
    /// sweeps, so a render reads the same on every run.
    pub fn is_clock_still(&self) -> bool {
        self.clock == Clock::Still
    }

    /// Let `by` pass on the held clock, so a scripted turn gives its steps the
    /// times a screenshot reads.
    pub fn advance_clock(&mut self, by: std::time::Duration) {
        self.conversation.advance(by);
    }

    /// Apply the agent's events, in order.
    pub fn apply_events(&mut self, events: Vec<AgentEvent>, cx: &mut Context<Self>) {
        let mut saved = false;
        let mut idle = false;
        let mut refresh_inspector = false;
        for event in &events {
            match event {
                AgentEvent::SessionSettingChanged {
                    session_id,
                    name,
                    value,
                } if self
                    .current
                    .as_ref()
                    .is_none_or(|current| current == session_id) =>
                {
                    self.facts.setting_changed(name, value);
                }
                AgentEvent::ContextUsage {
                    used_tokens,
                    window_tokens,
                } => {
                    self.facts.context_usage(*used_tokens, *window_tokens);
                    refresh_inspector = true;
                }
                AgentEvent::SessionCleared => {
                    self.facts.reset_settings();
                    self.files_changed = 0;
                    self.pane.reset();
                    self.clear_queue();
                    self.transcript.reset();
                }
                AgentEvent::TurnIdle => idle = true,
                _ => {}
            }
            if let Effect::Saved(id) = self.conversation.apply(event) {
                self.current.get_or_insert(id);
                saved = true;
            }
        }
        // What waited out a turn goes into the conversation now.
        self.cards_after(&events, cx);
        if saved {
            self.refresh_sessions(cx);
            self.refresh_all_sessions(cx);
        }
        if idle {
            self.refresh_files_changed(cx);
        }
        // The meter moved: the inspector reads again the figures it explains,
        // once no turn is running (a report is over the saved conversation,
        // which holds a running turn only after it settles).
        if (refresh_inspector || idle) && self.inspector.is_some() && !self.conversation.running() {
            self.fetch_context_report(cx);
        }
        // The turn that just ended frees what was written behind it.
        self.send_next_queued(cx);
        // The list follows the end by itself while the reader is there.
        self.transcript.touch();
        self.keep_ticking(cx);
        cx.notify();
    }

    /// Tick every 80 ms while a turn runs, on a clock that moves (a held
    /// clock is a test's and never ticks).
    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticking || self.clock == Clock::Still || !self.conversation.running() {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let go = this.update(cx, |ws, cx| {
                let running = ws.conversation.running();
                if running {
                    ws.tick = ws.tick.wrapping_add(1);
                } else {
                    ws.ticking = false;
                }
                cx.notify();
                running
            });
            if !matches!(go, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    /// Ask the io capability's record how many files this session's tools
    /// have changed (the last turn's footer says it).
    fn refresh_files_changed(&mut self, cx: &mut Context<Self>) {
        let (Some(link), Some(session_id)) = (&self.link, self.current.clone()) else {
            return;
        };
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::WorkingSet { session_id, reply })
                .await
                .ok()?;
            answer.await.ok()
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(files)) = asked.await {
                let _ = this.update(cx, |ws, cx| ws.set_changes(files, cx));
            }
        })
        .detach();
    }

    /// Show `count` files changed in the last turn's footer; for a scripted
    /// window.
    pub fn set_files_changed(&mut self, count: usize) {
        self.files_changed = count;
        self.transcript.touch();
    }

    /// Show `prompt` as your message and a turn running for it, as sending
    /// does; for a scripted window.
    pub fn begin_turn(&mut self, prompt: &str, cx: &mut Context<Self>) {
        self.conversation.begin(prompt.to_string());
        self.transcript.touch();
        self.keep_ticking(cx);
        cx.notify();
    }

    /// The turn could not start: say why where its answer would have been.
    fn not_sent(&mut self, why: String, cx: &mut Context<Self>) {
        self.conversation.apply(&AgentEvent::Error {
            message: why,
            source: agent::AgentErrorSource::Agent,
        });
        self.conversation.apply(&AgentEvent::TurnIdle);
        self.transcript.touch();
        cx.notify();
    }

    /// Stop the running turn; the agent ends it and the turn goes idle.
    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(link) = &self.link else {
            return;
        };
        let op_tx = link.op_tx.clone();
        // The runtime runs it from here; the turn's end comes back as events,
        // so nothing waits for the send itself.
        drop(
            link.bridge
                .run(async move { op_tx.send(AgentOp::Cancel).await }),
        );
        cx.notify();
    }

    /// Read this workspace's saved sessions again.
    fn refresh_sessions(&mut self, cx: &mut Context<Self>) {
        let Some(link) = &self.link else {
            return;
        };
        let memory = Arc::clone(&link.memory);
        let workspace = self.workspace.clone();
        let listed = link.bridge.run(async move {
            sessions::workspace_sessions(|n| memory.list_sessions(n), &workspace).await
        });
        let clock = self.clock;
        cx.spawn(async move |this, cx| {
            let listed = match listed.await {
                Ok(listed) => listed,
                Err(failed) => {
                    tracing::warn!(%failed, "the sessions were not listed");
                    return;
                }
            };
            let rows = sessions::rows(listed, clock.now_utc());
            let _ = this.update(cx, |ws, cx| {
                ws.sessions = rows;
                cx.notify();
            });
        })
        .detach();
    }

    /// Show `rows` as this workspace's sessions; for a scripted window.
    pub fn set_sessions(&mut self, rows: Vec<SessionRow>, current: Option<String>) {
        self.sessions = rows;
        self.current = current;
    }

    /// The folder's name, for the sidebar's group header.
    fn workspace_name(&self) -> String {
        self.workspace.file_name().map_or_else(
            || self.workspace.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
    }
}

/// Reserve the id the first turn of a new session is saved under, in `cwd`.
async fn reserve_session_id(
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    cwd: String,
) -> Result<String, String> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ReserveSessionId { cwd, reply })
        .await
        .map_err(|_| "the agent stopped".to_string())?;
    answer
        .await
        .map_err(|_| "the agent dropped the reply".to_string())?
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        transcript::sync_cards(self, window, cx);
        let t = *tokens(cx);
        let sidebar = (!self.sidebar_hidden).then(|| sidebar::render(self, cx));
        let narrow = window.viewport_size().width.as_f32() < pane::REPLACES_BELOW;
        let (replaces, beside) = (self.pane_open() && narrow, self.pane_open() && !narrow);
        h_flex()
            .id("workspace")
            .test_support()
            .key_context(keymap::WORKSPACE)
            .relative()
            .size_full()
            .bg(t.bg)
            .text_color(t.text)
            .on_action(cx.listener(Self::on_do))
            .capture_key_down(cx.listener(Self::on_key))
            .children(sidebar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    // Under 1280 px the pane takes the transcript's place.
                    .child(if replaces {
                        pane::render(self, window, cx, false).into_any_element()
                    } else {
                        transcript::render(self, cx).into_any_element()
                    })
                    .child(composer::render(self, window, cx)),
            )
            .children(beside.then(|| pane::render(self, window, cx, true)))
            .children(pane::commit::render(self, cx))
            .children(self.palette.clone())
    }
}
