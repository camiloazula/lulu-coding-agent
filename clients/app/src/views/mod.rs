//! The one window (`app.md` §7): the sidebar running to the top with the
//! window controls, the transcript, and the composer with its tray. No
//! header, no status line, no hint row.

mod add_menu;
mod brand;
mod commands;
mod composer;
mod composer_list;
pub use add_menu::Submenu;
pub use commands::on_app_action;
pub use composer::Which;
mod empty;
mod files;
pub mod help;
mod keycap;
mod lightbox;
pub mod live_mark;
mod meter;
pub mod neurons;
pub mod palette;
pub mod pane;
mod popover;
pub mod rail;
pub mod run_line;
pub mod settings;
mod setup;
mod sheets;
mod shell;
mod sidebar;
mod slash_menu;
mod strip;
mod toast;
pub mod trace;
mod transcript;
mod tray;

pub use pane::{Pane, ShownFile, StepKey, Tab, MOST_BYTES};
pub use setup::{Folder, Setup};
pub use shell::{
    Announcements, Dock, Env, FrontHistory, FrontViews, GitReads, OpenSessions, PendingClose,
    ProjectDialogs, RowMenus, Rows, Selection, SessionLists, Shell, TopRow,
};
pub use trace::{TraceState, View};
pub use transcript::{ScrollerState, TranscriptState};

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use agent::capabilities_core::{SessionMemory, SessionMeta};
use agent::{AgentEvent, AgentOp};
use futures::StreamExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, TestSupportExt as _, WeakEntity, Window,
};

use crate::bridge::{drain_ready, Bridge};
use crate::clock::Clock;
use crate::conversation::{Conversation, Effect};
use crate::directory::State;
use crate::facts::Facts;
use crate::keymap;
use crate::sessions::SessionRow;
use crate::settings::Saver;
use crate::starters::Starters;
use crate::theme::tokens;
use palette::Palette;

/// The side margin of the centre column: the composer's box sits this far
/// from the column's edges, and the transcript's rows this far from its left
/// edge (at its right they keep the turn rail's gutter, `app.md` §7).
const COLUMN_MARGIN: f32 = 16.;
/// The most the reading column spans, centred: the transcript, the live area
/// and the composer share it (`app.md` §15, "The column"). It is the welcome's
/// block ([`empty::WIDTH`]), so the composer keeps its width when the first
/// message is sent. In a centre column narrower than it plus its margins
/// nothing is capped.
const MEASURE: f32 = empty::WIDTH;

/// How far the reading column's left edge is from the centre column's, in a
/// centre column `column` wide: the margin, or what centres [`MEASURE`].
/// The composer and the live area take the same (`centred`), so the three
/// start on one line at every width.
pub(super) fn column_side(column: f32) -> f32 {
    COLUMN_MARGIN.max((column - MEASURE) / 2.)
}

/// `inner`, which has the column's margins in its own padding, held to the
/// measure and centred in the centre column (the composer and the live area:
/// `column_side` is where the transcript's rows start).
pub(super) fn centred(inner: impl IntoElement) -> gpui_kit::Div {
    div().w_full().flex().justify_center().child(
        div()
            .w_full()
            .max_w(px(MEASURE + 2. * COLUMN_MARGIN))
            .child(inner),
    )
}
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
    /// The Trace view: whether it is on, where its plane is, the node chosen
    /// (`app.md` §16).
    trace: TraceState,
    /// The turn rail at the centre column's right edge, in either view
    /// (`app.md` §7).
    rail: rail::RailState,
    /// How many files the session's tools have changed, from the io
    /// capability's record: the last turn's footer says so.
    pub files_changed: usize,
    /// The folders the session's agent started with (the project's, the
    /// workspace first): the `@` list reads these, not the file's present
    /// word.
    run_folders: Vec<PathBuf>,
    /// The review pane: Steps and Changes (`app.md` §14).
    pane: Pane,
    /// The window's tick, once every 80 ms while a turn runs (as the TUI's):
    /// it turns the ring of the conversation and moves the light, and draws the
    /// clock of a turn.
    /// Nothing else here animates on a frame callback, which would draw the
    /// session at the display's rate: the one thing that asks for frames
    /// continuously is the running line over the content, a view of its own
    /// outside the session ([`run_line::RunLine`]).
    tick: u32,
    /// What the running line shows for this session, and since when a
    /// failure shows: the SDK's rule, fed whenever the activity may have
    /// changed, so a failure's 5 s count from when it happened, in front or
    /// not.
    signaller: agent::turn::Signaller,
    ticking: bool,
    /// The tick the turn that runs began at: the sidebar's light starts at the
    /// first letter of the title with each turn ([`Self::light`]).
    light_from: u32,
    /// A turn was running when the ticking was last looked at.
    was_running: bool,
    /// The tick a scripted window holds the sidebar's light at ([`Self::hold_light`]).
    held_light: Option<u32>,
    pub facts: Facts,
    /// The session the conversation is saved as; `None` until the first
    /// message reserves one.
    pub current: Option<String>,
    /// One-time notices from the start, shown above the conversation.
    pub notices: Vec<String>,
    workspace: PathBuf,
    clock: Clock,
    composer: composer::Composer,
    /// How many times the composer's text has changed: the neurons behind
    /// an empty session light at each (`views::neurons`).
    edits: u64,
    /// The palette over the window, while it is open.
    palette: Option<Entity<Palette>>,
    palette_events: Option<Subscription>,
    /// The image lightbox over the session, while it is open.
    lightbox: Option<lightbox::Open>,
    /// The saved sessions of every workspace, for the palette's Sessions
    /// group: read when the palette opens and again when a session is saved.
    all_sessions: Vec<SessionMeta>,
    /// Whether this session is pinned, as the window's lists say (the shell
    /// hands it over, `Shell::share_pins`): `None` until it is saved, when
    /// the palette offers no Pin.
    pinned: Option<bool>,
    /// The search of transcripts for the palette's filter, waiting out the
    /// typing; a newer one replaces it.
    search: Option<gpui_kit::Task<()>>,
    /// The window this session is one of: the sidebar, the other sessions,
    /// the notifications. Absent in a window of one scripted session.
    shell: Option<WeakEntity<Shell>>,
    /// The person is looking at this session: it is in front and the window
    /// is. A turn that ends while they are not looking is `done` in the
    /// sidebar until they look.
    looking: bool,
    /// How many turns finished since the person last looked.
    unseen: u32,
    /// When its agent last did something that is yours to see: a turn
    /// started, a question arrived. What orders it in the sidebar (with when it
    /// was saved); a session only opened has none and keeps its place.
    active: Option<chrono::DateTime<chrono::Utc>>,
    /// The width of what sits left of the centre column: the sidebar, the rail
    /// or nothing (`Shell::sidebar_width` tells it). A window of one session
    /// with no shell draws the sidebar's width.
    sidebar: f32,
    /// How many times the session was drawn: a test reads it to see what a
    /// notification elsewhere in the window redraws.
    renders: u64,
    /// Where the running line's mark is, in the window, while the line is
    /// drawn: set as the line is laid out, taken away as the session is
    /// drawn again, and read by the view that paints the mark over it
    /// ([`live_mark::LiveMark`]).
    live_slot: Rc<live_mark::Slot>,
    /// How many times the session was saved: the sidebar lists it again each
    /// time (a title, a time).
    saves: u32,
    /// A `/clear` the agent has not finished: the view is already empty, and
    /// the old turn's events are dropped and no message is sent until the
    /// agent's `SessionCleared` (`views/sheets.rs`).
    clearing: bool,
    /// What the empty session offers (`app.md` §9.16).
    pub starters: Starters,
    /// The keyboard's place among them.
    room: empty::Room,
    /// Where the window says the session could begin, for its setup row: the
    /// window sets it before this session draws (it cannot read the others
    /// while it draws).
    setup: Setup,
    /// The saved sessions a scripted window's sidebar lists; the
    /// [`Shell`] over it reads them.
    scripted_rows: Vec<SessionRow>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    /// The window over `link`'s agent, applying what `events` brings; both
    /// absent for a scripted window.
    pub fn new(
        link: Option<Link>,
        events: Option<crate::bridge::Receiver<AgentEvent>>,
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
            trace: TraceState::new(),
            rail: rail::RailState::new(),
            files_changed: 0,
            run_folders: Vec::new(),
            pane: Pane::new(cx),
            tick: 0,
            signaller: agent::turn::Signaller::new(),
            ticking: false,
            light_from: 0,
            was_running: false,
            held_light: None,
            facts,
            current: None,
            notices: Vec::new(),
            workspace,
            clock: Clock::default(),
            composer,
            palette: None,
            palette_events: None,
            lightbox: None,
            all_sessions: Vec::new(),
            pinned: None,
            search: None,
            shell: None,
            looking: true,
            unseen: 0,
            active: None,
            sidebar: sidebar::WIDTH,
            renders: 0,
            live_slot: Rc::default(),
            saves: 0,
            clearing: false,
            starters: Starters::default(),
            room: empty::Room::new(cx),
            edits: 0,
            setup: Setup::default(),
            scripted_rows: Vec::new(),
            _subscriptions: Vec::new(),
        };
        // Settings reaches the running app through this window.
        if let Some(link) = &this.link {
            settings::register(link, cx.weak_entity(), cx);
        }
        this.conversation.set_workspace(this.workspace.clone());
        this.check_provider(cx);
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

    /// Where the running line's mark is in the window (its scene's box), set
    /// as the line is laid out and empty while the line is not drawn. The
    /// view that paints the mark holds it too and reads it as it paints.
    #[must_use]
    pub fn live_slot(&self) -> Rc<live_mark::Slot> {
        self.live_slot.clone()
    }

    /// How many times the composer's text has changed.
    #[must_use]
    pub const fn composer_edits(&self) -> u64 {
        self.edits
    }

    /// Let `by` pass on the held clock, so a scripted turn gives its steps the
    /// times a screenshot reads.
    pub fn advance_clock(&mut self, by: std::time::Duration) {
        self.conversation.advance(by);
        self.trace.touch();
    }

    /// Apply the agent's events, in order.
    pub fn apply_events(&mut self, events: Vec<AgentEvent>, cx: &mut Context<Self>) {
        let events = self.without_cleared_turn(events);
        if events.is_empty() && self.clearing {
            return;
        }
        let asked_before = self.conversation.question.is_some();
        let mut saved = false;
        let mut idle = false;
        for event in &events {
            match event {
                AgentEvent::SessionSettingChanged {
                    session_id,
                    name,
                    value,
                    ..
                } if self
                    .current
                    .as_ref()
                    .is_none_or(|current| current == session_id) =>
                {
                    self.facts.setting_changed(name, value);
                }
                // A new default reached the agent and this session kept what
                // it ran at: the tray keeps showing it, as a choice. An effort
                // or thinking kept for another provider is not the tray's.
                AgentEvent::SessionSettingKept {
                    session_id,
                    name,
                    value,
                    provider,
                } if self
                    .current
                    .as_ref()
                    .is_none_or(|current| current == session_id)
                    && (provider.is_none()
                        || provider.as_ref()
                            == self.facts.model_ref().map(|model| &model.provider)) =>
                {
                    self.facts.setting_changed(name, value);
                }
                AgentEvent::ContextUsage {
                    used_tokens,
                    window_tokens,
                    split,
                } => {
                    self.facts
                        .context_usage(*used_tokens, *window_tokens, *split);
                }
                AgentEvent::SessionCleared => {
                    self.facts.reset_settings();
                    self.files_changed = 0;
                    self.pane.reset();
                    self.drop_queued_run();
                    self.clear_queue();
                    self.transcript.reset();
                    self.trace.reset();
                    self.rail.reset();
                    self.conversation_cleared(cx);
                }
                AgentEvent::WorkingSetChanged { session_id, change }
                    if self.current.as_ref() == Some(session_id) =>
                {
                    self.apply_change(change, cx);
                }
                AgentEvent::TurnIdle => idle = true,
                _ => {}
            }
            // The trace follows the session the window shows, on the model
            // the tray says.
            self.conversation.follow(
                self.current.as_deref(),
                self.facts.model_ref().map(|model| &model.provider),
            );
            if let Effect::Saved(id) = self.conversation.apply(event) {
                self.current.get_or_insert(id);
                saved = true;
            }
        }
        if !asked_before && self.conversation.question.is_some() {
            self.stir();
        }
        // What waited out a turn goes into the conversation now.
        self.cards_after(&events, cx);
        if saved {
            self.saves = self.saves.wrapping_add(1);
            self.refresh_all_sessions(cx);
        }
        self.follow_changes(cx);
        if idle {
            // The record hears of its tools' writes, not of what a `bash`
            // run did to a file (`git checkout`, a formatter): a turn that
            // ran one is followed by one cold read, so the footer's count and
            // the rows are the disk's.
            if self.last_turn_ran_bash() {
                self.read_changes(cx);
            }
            // What ended while nobody looked is `done` in the sidebar until
            // they do; a turn that ended in a problem is `stopped early`
            // instead, which does not wait to be looked at.
            if !self.looking {
                self.unseen = self.unseen.saturating_add(1);
            }
        }
        // The turn that just ended frees what was written behind it.
        // A revert or a commit asked during that turn goes ahead of the
        // messages written after it.
        self.send_next(cx);
        // The list follows the end by itself while the reader is there.
        self.transcript.touch();
        self.trace.touch();
        self.see_activity();
        self.keep_ticking(cx);
        cx.notify();
    }

    /// Let the running line's rule see what the conversation does now: a
    /// failure's first sight starts its 5 s, anything else clears it.
    fn see_activity(&mut self) {
        self.signaller
            .see(self.conversation.activity(), self.conversation.now());
    }

    /// What the running line shows for this session now (`app.md` §7), by the
    /// SDK's rule.
    #[must_use]
    pub fn signal(&self) -> agent::turn::Signal {
        self.signaller
            .at(self.conversation.activity(), self.conversation.now())
    }

    /// When the failure the running line shows goes out, if one stands.
    #[must_use]
    pub fn signal_goes_out_at(&self) -> Option<std::time::Instant> {
        self.signaller.goes_out_at()
    }

    /// Whether the pane is drawn beside the centre column: open and not
    /// expanded, at every window width (the narrowest window holds the
    /// transcript's least and the pane's). Expanded (the strip's Expand Side
    /// Panel), an open pane takes the column's place, its composer's too.
    #[must_use]
    pub fn pane_beside(&self) -> bool {
        self.pane_open() && !self.pane_expanded()
    }

    /// How wide the centre column is in a window `viewport` wide: what is
    /// right of the sidebar, less the pane when it is beside. Where the pane
    /// replaces the column, it is the column. The running line spans it.
    #[must_use]
    pub fn column_width(&self, viewport: f32) -> f32 {
        let content = (viewport - self.sidebar_width()).max(0.);
        if self.pane_beside() {
            (content - self.pane_shown_width(viewport)).max(0.)
        } else {
            content
        }
    }

    /// Whether the person is looking at this session: it is in front and its
    /// window is the active one.
    #[must_use]
    pub const fn is_looking(&self) -> bool {
        self.looking
    }

    /// Tick every 80 ms while a turn runs, on a clock that moves (a held
    /// clock is a test's and never ticks).
    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        // A turn that begins starts the sidebar's light over.
        let running = self.conversation.running();
        if running && !self.was_running {
            self.light_from = self.tick;
        }
        self.was_running = running;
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

    /// Show `count` files changed in the last turn's footer; for a scripted
    /// window.
    pub fn set_files_changed(&mut self, count: usize) {
        self.files_changed = count;
        self.transcript.touch();
        self.trace.touch();
    }

    /// Show `prompt` as your message and a turn running for it, as sending
    /// does; for a scripted window.
    pub fn begin_turn(&mut self, prompt: &str, cx: &mut Context<Self>) {
        self.conversation.begin(prompt.to_string());
        self.stir();
        self.transcript.touch();
        self.trace.follow_again();
        self.see_activity();
        self.keep_ticking(cx);
        cx.notify();
    }

    /// [`Self::begin_turn`] for a message that carried `images` (image
    /// parts); for a scripted window.
    pub fn begin_turn_with_images(
        &mut self,
        prompt: &str,
        images: &[agent::model::Part],
        cx: &mut Context<Self>,
    ) {
        self.conversation
            .begin_with(prompt.to_string(), crate::pictures::Picture::all(images));
        self.stir();
        self.transcript.touch();
        self.trace.follow_again();
        self.see_activity();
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
        self.trace.touch();
        self.see_activity();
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

    /// Show `rows` as this workspace's saved sessions and `current` as the one
    /// in front; for a scripted window, whose [`Shell`] lists them.
    pub fn set_sessions(&mut self, rows: Vec<SessionRow>, current: Option<String>) {
        self.scripted_rows = rows;
        self.current = current;
    }

    /// The rows [`Self::set_sessions`] was given.
    pub(super) fn scripted_rows(&self) -> &[SessionRow] {
        &self.scripted_rows
    }

    /// The window this session is one of.
    #[must_use]
    pub fn shell(&self) -> Option<Entity<Shell>> {
        self.shell.as_ref().and_then(WeakEntity::upgrade)
    }

    /// The window's way to the agent, if this session has one.
    pub(super) fn link(&self) -> Option<&Link> {
        self.link.as_ref()
    }

    /// The folder the session works in.
    #[must_use]
    pub fn folder(&self) -> &std::path::Path {
        &self.workspace
    }

    /// Where the session reads skills: its profile, and its folder.
    #[must_use]
    pub fn skills_at(&self) -> settings::skills::SkillsAt {
        settings::skills::SkillsAt {
            profile: self.facts.profile(),
            folders: vec![self.workspace.clone()],
        }
    }

    /// What the session is doing, from its agent's state (`app.md` §5, §13):
    /// the sidebar shows it, and the dock badge counts the ones waiting.
    #[must_use]
    pub fn state(&self) -> State {
        if self.conversation.question.is_some() {
            State::Waiting
        } else if self.conversation.running() {
            State::Running
        } else if self.conversation.stopped() {
            State::Stopped
        } else if self.unseen > 0 {
            State::Done
        } else {
            State::Idle
        }
    }

    /// The window's tick (80 ms, once for each step while a turn runs): what
    /// turns the ring of a running step and moves the live line's light and
    /// the sidebar's (the live line's mark counts from the turn's first, see
    /// [`Self::light`]).
    #[must_use]
    pub const fn tick(&self) -> u32 {
        self.tick
    }

    /// The tick the light on this session's title in the sidebar stands at
    /// (`app.md` §7), counted from the turn's first: each turn's light starts at
    /// the first letter. On a held clock none, so a render reads the same on
    /// every run, unless a scripted window holds one ([`Self::hold_light`]).
    #[must_use]
    pub fn light(&self) -> Option<u32> {
        if self.clock == Clock::Still {
            self.held_light
        } else {
            Some(self.tick.wrapping_sub(self.light_from))
        }
    }

    /// Hold the sidebar's light at `tick` on a held clock, so a screenshot
    /// shows it on some letters of the title; for a scripted window.
    pub fn hold_light(&mut self, tick: u32) {
        self.held_light = Some(tick);
    }

    /// When its agent last did something that is yours to see: a turn started,
    /// a question arrived. `None` for a session only opened.
    #[must_use]
    pub fn active_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.active
    }

    /// Note that something happened that moves the session in the sidebar.
    pub(super) fn stir(&mut self) {
        self.active = Some(self.clock.stamp());
    }

    /// The width of what sits left of the centre column.
    #[must_use]
    pub fn sidebar_width(&self) -> f32 {
        self.sidebar
    }

    /// Take the width of the sidebar (or the rail, or nothing); the session
    /// is drawn again when it changes.
    pub fn set_sidebar_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if (self.sidebar - width).abs() > f32::EPSILON {
            self.sidebar = width;
            cx.notify();
        }
    }

    /// How many times the session has been drawn.
    #[must_use]
    pub fn renders(&self) -> u64 {
        self.renders
    }

    /// The session's name until it is saved under one: the first line of its
    /// first message.
    #[must_use]
    pub fn title(&self) -> String {
        self.conversation
            .first_message()
            .map_or_else(|| "New session".to_string(), str::to_string)
    }

    /// Whether the session has said nothing yet: the empty session of
    /// `app.md` §9.16.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.conversation.has_turns() && self.notices.is_empty()
    }

    /// The person looks at the session, or stops: what ended while they did
    /// not is `done` until they do.
    pub fn set_looking(&mut self, looking: bool, cx: &mut Context<Self>) {
        if self.looking == looking {
            return;
        }
        self.looking = looking;
        if looking && self.unseen > 0 {
            self.unseen = 0;
        }
        cx.notify();
    }

    /// Put a saved session's turns in the conversation, each as its trace
    /// record (`recorded`) keeps it, and tell the agent it is the session in
    /// use (`AgentOp::LoadSession`): the id every later op names. The
    /// session is the memory capability's; nothing is saved here.
    pub fn resume_saved(
        &mut self,
        id: String,
        messages: &[agent::model::Message],
        recorded: &agent::turn::trace::Recorded,
        cx: &mut Context<Self>,
    ) {
        self.conversation
            .replay(crate::conversation::saved_turns(messages), recorded);
        self.current = Some(id.clone());
        self.transcript.touch();
        self.trace.touch();
        if let Some(link) = &self.link {
            let op_tx = link.op_tx.clone();
            let loaded = link.bridge.run(async move {
                let (reply, answer) = tokio::sync::oneshot::channel();
                op_tx
                    .send(AgentOp::LoadSession {
                        session_id: id,
                        reply,
                    })
                    .await
                    .map_err(|_| "the agent stopped".to_string())?;
                answer
                    .await
                    .map_err(|_| "the agent dropped the reply".to_string())?
            });
            cx.spawn(async move |this, cx| {
                let why = match loaded.await {
                    Ok(Ok(restored)) => {
                        // Loading is a session boundary: it dropped the
                        // record any earlier watch was on, so follow the
                        // loaded session's again. Opening an archived
                        // session took it out of the archive: say so.
                        let shell = this.update(cx, |ws, cx| {
                            ws.pane.unfollow();
                            ws.follow_changes(cx);
                            let restored_now = restored.is_some();
                            if let Some(said) = restored {
                                ws.say(said, cx);
                            }
                            ws.shell.clone().filter(|_| restored_now)
                        });
                        // It is in its workspace's list again, out of Archived.
                        if let Ok(Some(shell)) = shell {
                            let _ = shell.update(cx, Shell::refresh_groups);
                        }
                        return;
                    }
                    Ok(Err(why)) => why,
                    Err(failed) => failed.to_string(),
                };
                let _ = this.update(cx, |ws, cx| ws.notice(why, cx));
            })
            .detach();
        }
        cx.notify();
    }

    /// Give the empty session its starters.
    pub fn set_starters(&mut self, starters: Starters, cx: &mut Context<Self>) {
        self.starters = starters;
        cx.notify();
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        // The running line, when it is drawn, says where its mark is as it is
        // laid out.
        self.live_slot.clear();
        // What the composer, a key or a press changed is seen as it is drawn.
        self.see_activity();
        transcript::sync_cards(self, window, cx);
        let t = *tokens(cx);
        let expanded = self.pane_expanded();
        let beside = self.pane_beside();
        let replaces = self.pane_open() && !beside;
        // The column of every state but the welcome: the pane expanded over
        // the transcript, or the transcript, over the composer.
        // The empty session is the welcome: one block in the middle of the
        // column holds the setup row, the composer and the chips.
        let empty = empty::applies(self);
        // Where the centre column shows neither view, the turn rail is not
        // drawn, and whatever the pointer did on it is over.
        if (empty && !expanded) || replaces {
            self.rail_put_away();
        }
        if !empty && self.room.focused(window) {
            // The chips went with the first message; the keyboard stays
            // with the composer.
            self.leave_starters(window, cx);
        }
        let centre = div().flex().flex_col().flex_1().min_w_0().h_full();
        let centre = if neurons::shows(self) {
            centre.child(empty::welcome(self, window, cx))
        } else {
            centre
                .child(if replaces {
                    pane::render(self, window, cx, false).into_any_element()
                } else if self.trace.view() == View::Trace {
                    trace::render(self, window, cx).into_any_element()
                } else {
                    transcript::render(self, window, cx).into_any_element()
                })
                .when(!expanded, |centre| {
                    centre.child(composer::render(self, window, cx))
                })
        };
        h_flex()
            .id("workspace")
            .test_support()
            .key_context(keymap::WORKSPACE)
            .relative()
            .size_full()
            // The empty session draws no ground: the neurons under it are
            // its ground, in the sidebar's colour (`views::neurons`, mounted
            // by the shell); a session with turns is on `bg`.
            .when(!empty || expanded, |workspace| workspace.bg(t.bg))
            .text_color(t.text)
            .on_action(cx.listener(Self::on_do))
            .capture_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(Self::drag_pane_edge))
            // A scrub of the turn rail goes on past the rail.
            .on_mouse_move(cx.listener(|ws, event: &gpui_kit::MouseMoveEvent, _, cx| {
                ws.rail_scrub(event, cx);
            }))
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.rail_release();
                    ws.drop_pane_edge(cx);
                }),
            )
            .child(centre)
            .children(beside.then(|| pane::render(self, window, cx, true)))
            .children(pane::commit::render(self, window, cx))
            // The overlays (§9.12), over the conversation and the pane beside
            // it: a popover, the meter's card, the picker and the lightbox are
            // exclusive (each closes the others as it opens), the palette closes
            // them and draws above.
            .children(popover::render(self, window, cx))
            .children(meter::render(self, window, cx))
            .children(files::render(self, window, cx))
            .children(slash_menu::render(self, window, cx))
            .children(lightbox::render(self, window, cx))
            .children(self.palette.clone())
    }
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
