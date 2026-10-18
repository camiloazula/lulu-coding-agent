//! The one window (`app.md` §7): the sidebar running to the top with the
//! window controls, the transcript, and the composer with its tray. No
//! header, no status line, no hint row.

mod composer;
mod sidebar;
mod transcript;

pub use transcript::TranscriptState;

use std::path::PathBuf;
use std::sync::Arc;

use agent::capabilities_core::SessionMemory;
use agent::{AgentEvent, AgentOp};
use futures::channel::mpsc::UnboundedReceiver;
use futures::StreamExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::{
    div, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, TestSupportExt as _, Window,
};

use crate::bridge::{drain_ready, Bridge};
use crate::clock::Clock;
use crate::conversation::{Conversation, Effect};
use crate::facts::Facts;
use crate::sessions::{self, SessionRow};
use crate::theme::tokens;

/// How often the window ticks while a turn runs.
const TICK: std::time::Duration = std::time::Duration::from_millis(80);

/// The window's way to the agent: absent when a test draws a scripted turn.
#[derive(Clone)]
pub struct Link {
    pub bridge: Bridge,
    pub op_tx: tokio::sync::mpsc::Sender<AgentOp>,
    pub memory: Arc<dyn SessionMemory>,
}

/// The window's root view.
pub struct Workspace {
    link: Option<Link>,
    pub conversation: Conversation,
    /// The transcript's list and what the person opened in it.
    pub transcript: TranscriptState,
    /// Messages sent while a turn runs, held to go behind it (the live area
    /// shows them with edit and remove).
    pub queue: Vec<String>,
    /// How many files the session's tools have changed, from the io
    /// capability's record: the last turn's footer says so.
    pub files_changed: usize,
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
    composer: Entity<TextareaState>,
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
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .submit_on_enter(true)
                .placeholder("Ask Lulu anything, or drop files here")
        });
        let enter = cx.subscribe_in(
            &composer,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = event {
                    this.send(window, cx);
                }
            },
        );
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
        composer.update(cx, |state, cx| state.focus(window, cx));
        let mut this = Self {
            link,
            conversation: Conversation::default(),
            transcript: TranscriptState::new(cx),
            queue: Vec::new(),
            files_changed: 0,
            tick: 0,
            ticking: false,
            facts,
            sessions: Vec::new(),
            current: None,
            notices: Vec::new(),
            workspace,
            clock: Clock::default(),
            composer,
            _subscriptions: vec![enter],
        };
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
                } => self.facts.context_usage(*used_tokens, *window_tokens),
                AgentEvent::SessionCleared => {
                    self.facts.reset_settings();
                    self.files_changed = 0;
                    self.queue.clear();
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
        if saved {
            self.refresh_sessions(cx);
        }
        if idle {
            self.refresh_files_changed(cx);
        }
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
                let _ = this.update(cx, |ws, cx| {
                    ws.files_changed = files.len();
                    ws.transcript.touch();
                    cx.notify();
                });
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

    /// Send what the composer holds, as a new turn. Empty text, or a turn
    /// already running, sends nothing (queueing is #455's).
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation.running() {
            return;
        }
        let text = self.composer.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.composer
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.conversation.begin(text.clone());
        self.transcript.touch();
        self.transcript.follow(cx);
        self.keep_ticking(cx);
        cx.notify();
        let Some(link) = self.link.clone() else {
            return;
        };
        let current = self.current.clone();
        let cwd = self.workspace.to_string_lossy().into_owned();
        let op_tx = link.op_tx.clone();
        let sent = link.bridge.run(async move {
            let session_id = match current {
                Some(id) => id,
                None => reserve_session_id(&op_tx, cwd).await?,
            };
            op_tx
                .send(AgentOp::Chat {
                    session_id: session_id.clone(),
                    text,
                    images: Vec::new(),
                })
                .await
                .map_err(|_| "the agent stopped".to_string())?;
            Ok::<_, String>(session_id)
        });
        cx.spawn(async move |this, cx| {
            let outcome = sent.await;
            let _ = this.update(cx, |ws, cx| match outcome {
                Ok(Ok(id)) => {
                    ws.current.get_or_insert(id);
                }
                Ok(Err(why)) => ws.not_sent(why, cx),
                // A panic says so, with its message (the bridge logged it).
                Err(failed) => ws.not_sent(failed.to_string(), cx),
            });
        })
        .detach();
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
        let t = *tokens(cx);
        h_flex()
            .id("workspace")
            .test_support()
            .size_full()
            .bg(t.bg)
            .text_color(t.text)
            .child(sidebar::render(self, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(transcript::render(self, cx))
                    .child(composer::render(self, window, cx)),
            )
    }
}
