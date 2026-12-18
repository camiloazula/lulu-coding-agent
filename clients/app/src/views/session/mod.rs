//! One open session's view, `SessionView`, its entries (the actions and
//! the keys it takes before the composer does) and what it is made of: what
//! it asks of your attention, its run's folders, its place in the window,
//! the palette it hosts and its tick; `session_frame` draws it.

pub(super) mod attention;
pub(super) mod folders;
pub(super) mod in_window;
pub(super) mod palette_host;
mod session_frame;
pub(super) mod ticker;

use std::path::PathBuf;
use std::sync::Arc;

use agent::capabilities_core::SessionMemory;
use agent::commands::Builtin;
use agent::{AgentEvent, AgentOp};
use futures::StreamExt as _;
use gpui_kit::{App, ClipboardItem, Context, Focusable as _, KeyDownEvent, Subscription, Window};

use self::attention::Attention;
use self::folders::Folders;
use self::in_window::{InWindow, Listed};
use self::palette_host::PaletteHost;
use self::ticker::Ticker;
use crate::bridge::{drain_ready, AskError, Bridge};
use crate::clock::Clock;
use crate::conversation::{Conversation, Effect};
use crate::directory::SessionActivity;
use crate::facts::Facts;
use crate::help_sections::HelpSection;
use crate::keymap::{typed_text, Act, Do};
use crate::nav_sections::{opens_settings, NavSection};
use crate::sessions::SessionRow;
use crate::settings::Saver;
use crate::views::{
    composer, help, lightbox, rail, settings, Pane, Shell, TraceState, TranscriptState, Welcome,
};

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

/// One open session's view: its conversation, transcript, trace, pane and
/// composer, drawn in the centre of the window when it is in front. The
/// window's root view is the `Shell`, which holds one per open session.
pub struct SessionView {
    pub(in crate::views) link: Option<Link>,
    pub conversation: Conversation,
    /// The transcript's list and what the person opened in it.
    pub transcript: TranscriptState,
    /// The Trace view: whether it is on, where its plane is, the node chosen
    /// (`app.md` §16).
    pub(in crate::views) trace: TraceState,
    /// The turn rail at the centre column's right edge, in either view
    /// (`app.md` §7).
    pub(in crate::views) rail: rail::RailState,
    /// How many files the session's tools have changed, from the io
    /// capability's record: the last turn's footer says so.
    pub files_changed: usize,
    /// The review pane: Steps and Changes (`app.md` §14).
    pub(in crate::views) pane: Pane,
    /// The session's tick and clock, and what the running line shows (see
    /// [`ticker`]).
    pub(in crate::views) ticker: Ticker,
    pub facts: Facts,
    /// The session the conversation is saved as; `None` until the first
    /// message reserves one.
    pub current: Option<String>,
    /// One-time notices from the start, shown above the conversation.
    pub notices: Vec<String>,
    /// The folder the session works in, and those its agent started with.
    pub(in crate::views) folders: Folders,
    pub(in crate::views) composer: composer::Composer,
    /// The palette over the window, and what it lists (see
    /// [`palette_host`]).
    pub(in crate::views) palette: PaletteHost,
    /// The image lightbox over the session, while it is open.
    pub(in crate::views) lightbox: Option<lightbox::OpenLightbox>,
    /// The window this session is one of, and what it is there.
    pub(in crate::views) in_window: InWindow,
    /// Whether the person looks at it, and what ended while they did not
    /// (see [`attention`]).
    pub(in crate::views) attention: Attention,
    /// How many times the session was saved, and what a scripted window
    /// lists.
    pub(in crate::views) listed: Listed,
    /// What the empty session offers, and where it could begin (see
    /// [`empty`]).
    pub(in crate::views) welcome: Welcome,
    pub(in crate::views) _subscriptions: Vec<Subscription>,
}

impl SessionView {
    /// The session's view over `link`'s agent, applying what `events` brings;
    /// both absent for a scripted session.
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
                        .update(cx, |session_view, cx| session_view.apply_events(batch, cx))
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
            pane: Pane::new(cx),
            ticker: Ticker::new(),
            facts,
            current: None,
            notices: Vec::new(),
            folders: Folders::new(workspace),
            composer,
            palette: PaletteHost::default(),
            lightbox: None,
            in_window: InWindow::new(),
            attention: Attention::new(),
            listed: Listed::default(),
            welcome: Welcome::new(cx),
            _subscriptions: Vec::new(),
        };
        // Settings reaches the running app through this window.
        if let Some(link) = &this.link {
            settings::register(link, cx.weak_entity(), cx);
        }
        this.conversation.set_workspace(this.folder().to_path_buf());
        this.check_provider(cx);
        this
    }

    /// Hold the window's clock still, so a render reads the same on every
    /// run (`clock::Clock::Still`); for a test, before anything is shown.
    pub fn hold_clock_still(&mut self) {
        self.ticker.set_clock(Clock::Still);
        self.conversation.set_clock(Clock::Still);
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
        if events.is_empty() && self.composer.outbox.is_clearing() {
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
            self.listed.saved_again();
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
            self.attention.ended_unseen();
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
    pub(in crate::views) fn see_activity(&mut self) {
        self.ticker
            .see(self.conversation.activity(), self.conversation.now());
    }

    /// What the running line shows for this session now (`app.md` §7), by the
    /// SDK's rule.
    #[must_use]
    pub fn signal(&self) -> agent::turn::Signal {
        self.ticker
            .signal(self.conversation.activity(), self.conversation.now())
    }

    /// Tick every 80 ms while a turn runs, on a clock that moves (a held
    /// clock is a test's and never ticks).
    pub(in crate::views) fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        // A turn that begins starts the sidebar's light over.
        if !self.ticker.began(self.conversation.running()) {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let go = this.update(cx, |session_view, cx| {
                let running = session_view
                    .ticker
                    .step(session_view.conversation.running());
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
    pub(in crate::views) fn not_sent(&mut self, why: String, cx: &mut Context<Self>) {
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
    pub(in crate::views) fn stop(&mut self, cx: &mut Context<Self>) {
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
        self.listed.set_scripted_rows(rows);
        self.current = current;
    }

    /// The window's way to the agent, if this session has one.
    pub(crate) fn link(&self) -> Option<&Link> {
        self.link.as_ref()
    }

    /// Where the session reads skills: its profile, and its folder.
    #[must_use]
    pub fn skills_at(&self) -> settings::skills::SkillsAt {
        settings::skills::SkillsAt {
            profile: self.facts.profile(),
            folders: vec![self.folder().to_path_buf()],
        }
    }

    /// What the session is doing, from its agent's state (`app.md` §5, §13):
    /// the sidebar shows it, and the dock badge counts the ones waiting.
    #[must_use]
    pub fn state(&self) -> SessionActivity {
        if self.conversation.question.is_some() {
            SessionActivity::Waiting
        } else if self.conversation.running() {
            SessionActivity::Running
        } else if self.conversation.stopped() {
            SessionActivity::Stopped
        } else if self.attention.unseen() > 0 {
            SessionActivity::Done
        } else {
            SessionActivity::Idle
        }
    }

    /// Hold the sidebar's light at `tick` on a held clock, so a screenshot
    /// shows it on some letters of the title; for a scripted window.
    pub fn hold_light(&mut self, tick: u32) {
        self.ticker.hold_light(tick);
    }

    /// Note that something happened that moves the session in the sidebar.
    pub(crate) fn stir(&mut self) {
        self.attention.stir(self.ticker.clock());
    }

    /// Take the width of the sidebar (or the rail, or nothing); the session
    /// is drawn again when it changes.
    pub fn set_sidebar_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if self.in_window.set_sidebar_width(width) {
            cx.notify();
        }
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
        if self.attention.set_looking(looking) {
            cx.notify();
        }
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
                    .map_err(|_| AskError::Stopped)?;
                answer
                    .await
                    .map_err(|_| AskError::ReplyDropped)?
                    .map_err(AskError::Op)
            });
            cx.spawn(async move |this, cx| {
                let why = match loaded.await {
                    Ok(Ok(restored)) => {
                        // Loading is a session boundary: it dropped the
                        // record any earlier watch was on, so follow the
                        // loaded session's again. Opening an archived
                        // session took it out of the archive: say so.
                        let shell = this.update(cx, |session_view, cx| {
                            session_view.pane.unfollow();
                            session_view.follow_changes(cx);
                            let restored_now = restored.is_some();
                            if let Some(said) = restored {
                                session_view.say(said, cx);
                            }
                            session_view.in_window.weak_shell().filter(|_| restored_now)
                        });
                        // It is in its workspace's list again, out of Archived.
                        if let Ok(Some(shell)) = shell {
                            let _ = shell.update(cx, Shell::refresh_groups);
                        }
                        return;
                    }
                    Ok(Err(why)) => why.to_string(),
                    Err(failed) => failed.to_string(),
                };
                let _ = this.update(cx, |session_view, cx| session_view.notice(why, cx));
            })
            .detach();
        }
        cx.notify();
    }

    pub(in crate::views) fn on_do(
        &mut self,
        action: &Do,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(action.0, window, cx);
    }

    /// `?` at the start of an empty composer opens Help; anywhere else it is
    /// typed. (`/` there is typed and shows the `/` list, `slash_menu`.)
    pub(in crate::views) fn on_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if self.palette.is_open() || modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        if typed_text(keystroke) != Some("?") {
            return;
        }
        let editor = self.composer.editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window) || !self.composer.text(cx).is_empty() {
            return;
        }
        help::open(HelpSection::Keys, cx);
        cx.stop_propagation();
    }

    /// `/copy` and `/copy N`: an answer on the clipboard, as the SDK picks it
    /// (`/copy` the last, what the model wrote since its last tool call;
    /// `/copy 2` the one before), with what a terminal would not draw taken
    /// out.
    pub(in crate::views) fn copy_command(&mut self, arg: &str, cx: &mut Context<Self>) {
        match agent::commands::plan::copy(arg, self.conversation.transcript()) {
            agent::commands::plan::CopyAsk::Text { text, copied } => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.say(copied, cx);
            }
            agent::commands::plan::CopyAsk::Notice(words)
            | agent::commands::plan::CopyAsk::Usage(words) => self.say(words, cx),
        }
    }
}

/// Reserve the id the first turn of a new session is saved under, in `cwd`.
pub(in crate::views) async fn reserve_session_id(
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    cwd: String,
) -> Result<String, AskError<agent::sessions::SessionOpError>> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ReserveSessionId { cwd, reply })
        .await
        .map_err(|_| AskError::Stopped)?;
    answer
        .await
        .map_err(|_| AskError::ReplyDropped)?
        .map_err(AskError::Op)
}

/// What an app action does when the keyboard is not in the conversation (the
/// Settings or Help sheet has it, or nothing does): quit, open Help or
/// Settings over the main window, close the window in front. The conversation
/// handles the rest itself, and under a sheet nothing of it is heard.
pub fn on_app_action(cx: &mut App) {
    cx.on_action(|action: &Do, cx| match action.0 {
        Act::Command(Builtin::Exit) => cx.quit(),
        Act::Command(Builtin::Keys) => help::open(HelpSection::Keys, cx),
        Act::About => help::open(HelpSection::About, cx),
        Act::Command(builtin) if opens_settings(builtin) => {
            let section = NavSection::opened_by(builtin);
            settings::open(
                settings::Show {
                    section,
                    place: settings::SettingsTarget::Top,
                },
                cx,
            );
        }
        Act::CloseTop => {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        }
        _ => {}
    });
}
