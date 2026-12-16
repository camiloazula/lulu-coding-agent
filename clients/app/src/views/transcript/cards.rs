//! The cards of the live area and the buttons on a problem (`app.md` §9.10,
//! §9.11, §9.17, §9.18): the question the turn waits on, the `!cmd` runs that
//! ask to be saved, the side question and its answer.
//!
//! What each is, and what becomes of it, is the SDK's, the same in the
//! terminal: `agent::question` (the choices, the safe one, what a deny
//! settles), `agent::shell` (a run, saved or skipped, and the parts it
//! becomes), `agent::aside` (one card, a reply to a gone card dropped),
//! `agent::ladder` (what `esc` and `enter` do first) and `agent::present`
//! (the words, and the ways forward after a problem). This module holds what
//! only a window does: the buttons and the keys, who has the keyboard, and
//! where a thing is drawn.

mod aside;
pub(super) mod card_button;
pub(super) mod problem;
mod question;
mod run;

use std::rc::Rc;

use agent::aside::{Asides, Card};
use agent::ladder;
use agent::present::{self, Way};
use agent::question::{ApprovalChoice, Prompt};
use agent::shell::{Ended, Runs};
use agent::turn::{Block, Redo};
use agent::{AgentEvent, AgentOp, Part};
use gpui_kit::{AnyElement, App, Context, FocusHandle, SharedString, Window};

use super::diff::EditFacts;
use crate::bridge::AskError;
use crate::theme::Tokens;
use crate::views::{SessionView, TrayFact};

/// What the live area keeps between frames: the `!cmd` runs asking and saved,
/// the aside, and who has the keyboard.
pub(super) struct Cards {
    runs: Runs,
    asides: Asides,
    /// What has the keyboard while a question waits and nothing else is open
    /// over it: the question's card, so that `y a n`, the arrows and `esc`
    /// reach it (the composer is disabled).
    focus: FocusHandle,
    /// `why am I asked?` is open.
    why: bool,
    /// The question the card has met (by approval id), so what is made for a
    /// new one is made once.
    met: Option<u64>,
    /// The diff the open question previews.
    preview: Option<Rc<EditFacts>>,
    /// The question's diff shows past its fold.
    whole: bool,
    /// The window of the model's context, as the agent last said it: the
    /// budget a run's output is cut to when it goes with a message.
    window_tokens: usize,
}

impl Cards {
    /// Whether a card holds the live area: a `!cmd` running or asking what
    /// to do with its output, or an aside.
    pub(super) fn is_up(&self) -> bool {
        self.runs.is_asking()
            || !self.runs.saved().is_empty()
            || self.asides.is_open()
            || self.runs.is_running()
    }

    pub(super) fn new(cx: &mut Context<SessionView>) -> Self {
        Self {
            runs: Runs::default(),
            asides: Asides::default(),
            focus: cx.focus_handle(),
            why: false,
            met: None,
            preview: None,
            whole: false,
            window_tokens: 0,
        }
    }

    /// A new conversation: its runs, its side question and what it asked are
    /// gone, and a command still running is dropped, which kills it.
    pub(super) fn reset(&mut self) {
        self.runs.clear();
        self.asides.dismiss();
        self.why = false;
        self.met = None;
        self.preview = None;
        self.whole = false;
    }
}

/// The cards the live area draws, in the order they sit: the question, the
/// shell card, the aside. Empty when none is up.
pub(super) fn live(
    session_view: &SessionView,
    tokens: &Tokens,
    mono: &SharedString,
    cx: &mut Context<SessionView>,
) -> Vec<AnyElement> {
    let cards = &session_view.transcript.cards;
    let mut out = Vec::new();
    if let Some(prompt) = &session_view.conversation.question {
        out.push(question::card(
            prompt,
            &cards.focus,
            cards.why,
            cards.preview.clone(),
            cards.whole,
            session_view.facts.mode(),
            tokens,
            mono,
            cx,
        ));
    }
    if cards.runs.is_asking() {
        out.push(run::card(&cards.runs, tokens, mono, cx));
    }
    if let Some(card) = cards.asides.card() {
        out.push(aside::card(
            card,
            tokens,
            session_view.ticker().is_still(),
            cx,
        ));
    }
    out
}

/// Whether the live area has a card to draw.
pub(super) fn any(session_view: &SessionView) -> bool {
    session_view.conversation.question.is_some()
        || session_view.transcript.cards.runs.is_asking()
        || session_view.transcript.cards.asides.is_open()
}

/// Make the question's diff, and keep the keyboard where it belongs: with the
/// question's card while it waits and nothing else is open over it (the
/// palette, a popover: a key typed there must never answer it), back with the
/// text once it is gone. Whoever closes a surface hands the keyboard to the
/// text; the next frame gives it to the card, so a question is never left
/// with keys that do nothing. Before a frame is drawn.
pub(super) fn sync(
    session_view: &mut SessionView,
    window: &mut Window,
    cx: &mut Context<SessionView>,
) {
    // A question is answered in the conversation, as the TUI's closes its
    // detail view for one: the pane gives way when a new one arrives. Under
    // the window's sheet it gives way without taking the keyboard.
    let arrived = session_view
        .conversation
        .question
        .as_ref()
        .map(|asked| asked.approval_id);
    if arrived.is_some()
        && session_view.pane_open()
        && !session_view.pane_run_waits()
        && session_view.transcript.cards.met != arrived
    {
        if session_view.sheet_open(cx) {
            session_view.close_pane_keeping_focus(cx);
        } else {
            session_view.close_pane(window, cx);
        }
    }
    let editor = session_view.composer_editor();
    let surface = session_view.surface_open(cx);
    let asked = session_view.conversation.question.as_ref();
    let cards = &mut session_view.transcript.cards;
    if let Some(prompt) = asked {
        if cards.met != Some(prompt.approval_id) {
            cards.met = Some(prompt.approval_id);
            cards.preview = question::preview_of(prompt);
            cards.why = false;
            cards.whole = false;
        }
        if !surface && !cards.focus.is_focused(window) {
            let focus = cards.focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
    } else {
        cards.met = None;
        cards.preview = None;
        if cards.focus.is_focused(window) {
            window.defer(cx, move |window, cx| {
                editor.update(cx, |state, cx| state.focus(window, cx));
            });
        }
    }
}

impl SessionView {
    // -- what is up -----------------------------------------------------

    /// The question the turn waits on.
    #[must_use]
    pub fn question(&self) -> Option<&Prompt> {
        self.conversation.question.as_ref()
    }

    /// The `!cmd` runs asking to be saved or skipped, and the ones saved for
    /// the next message.
    #[must_use]
    pub fn shell_runs(&self) -> &Runs {
        &self.transcript.cards.runs
    }

    /// The open aside card.
    #[must_use]
    pub fn aside_card(&self) -> Option<&Card> {
        self.transcript.cards.asides.card()
    }

    /// Whether something is open over the conversation that `esc` closes
    /// before it answers a question (tui.md §6.2, rungs 1 and 2): the palette,
    /// a tray popover, the file dialog, the meter's card, the lightbox, the pane,
    /// and the window's sheet of Settings or Help, which the window is asked.
    /// The keys of a question are not read while one is open: a letter typed
    /// into a filter must never answer it.
    pub(in crate::views) fn surface_open(&self, cx: &App) -> bool {
        self.palette.is_open()
            || self.composer.open.is_some()
            || self.files_open()
            || self.meter_card_open()
            || self.lightbox_open()
            || self.pane_covers()
            || self.sheet_open(cx)
    }

    /// The window this session is one of has Settings or Help up.
    pub(in crate::views) fn sheet_open(&self, cx: &App) -> bool {
        self.shell()
            .is_some_and(|shell| shell.read(cx).sheet_open())
    }

    /// The pane is open over a question that is not its own: its run (a
    /// revert, a commit) is asked on the card beside it, where the pane stays.
    fn pane_covers(&self) -> bool {
        self.pane_open() && !self.pane_run_waits()
    }

    /// What is on screen that `esc` could answer, for the ladder the TUI also
    /// walks (`agent::ladder`).
    pub(in crate::views) fn ladder_rung(&self, typed: bool, cx: &App) -> ladder::Rung {
        ladder::escape(self.ladder_escape(typed, cx))
    }

    /// What is on screen for the ladder (`agent::ladder::Escape`), with
    /// `typed` text or not.
    pub(in crate::views) fn ladder_escape(&self, typed: bool, cx: &App) -> ladder::Escape {
        // The window's sheet is a surface above all of it: the keys never
        // reach the conversation under it, but if one does, it answers and
        // closes nothing.
        let sheet = self.sheet_open(cx);
        ladder::Escape {
            // The pane is the TUI's detail view: it closes first.
            detail: self.pane_covers() && !sheet,
            surface: sheet
                || self.palette.is_open()
                || self.composer.open.is_some()
                || self.files_open()
                || self.meter_card_open()
                || self.lightbox_open(),
            approval: self.conversation.question.is_some(),
            confirmation: false,
            shell: self.transcript.cards.runs.is_asking(),
            aside: self.transcript.cards.asides.is_open(),
            command: self.transcript.cards.runs.is_running(),
            running: self.conversation.running(),
            typed,
        }
    }

    // -- the question ---------------------------------------------------

    /// Answer the question with `choice`, through the permission capability:
    /// the answer goes to the agent, and a deny settles its step as denied
    /// now (`STEP_DENIED`), because the stop that follows usually ends the
    /// turn before the call's own end arrives.
    pub fn answer_question(
        &mut self,
        choice: ApprovalChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.answer_question_from_afar(choice, cx);
        self.composer_takes_keyboard(window, cx);
    }

    /// [`Self::answer_question`] for an answer given somewhere else: a
    /// notification's Allow once or Deny, for a session that is not in
    /// front. The same answer, to the same agent, with the keyboard left
    /// where it is.
    pub fn answer_question_from_afar(&mut self, choice: ApprovalChoice, cx: &mut Context<Self>) {
        // A question outside a turn (the pane's revert or commit asks through
        // the same route) has no step of a turn to settle: the pane's own run
        // ends it.
        let in_turn = self.conversation.running();
        let Some(ops) = self.conversation.answer(choice, in_turn) else {
            return;
        };
        self.transcript.touch();
        self.trace.touch();
        self.send_ops(ops, cx);
        cx.notify();
    }

    /// Hand `ops` to the agent, in order.
    fn send_ops(&mut self, ops: Vec<AgentOp>, cx: &mut Context<Self>) {
        let Some(link) = &self.link else {
            return;
        };
        let op_tx = link.op_tx.clone();
        let sent = link.bridge.run(async move {
            for op in ops {
                if op_tx.send(op).await.is_err() {
                    return Err(AskError::Stopped);
                }
            }
            Ok::<(), AskError>(())
        });
        cx.spawn(async move |this, cx| {
            let failed = match sent.await {
                Ok(Ok(())) => return,
                Ok(Err(why)) => why.to_string(),
                Err(failed) => failed.to_string(),
            };
            let _ = this.update(cx, |session_view, cx| {
                session_view
                    .conversation
                    .push_blocks([Block::Error { text: failed }]);
                session_view.transcript.touch();
                session_view.trace.touch();
                cx.notify();
            });
        })
        .detach();
    }

    // -- `!cmd` ---------------------------------------------------------

    /// Run `command` as your own shell command (`!cmd`): no approval, it is
    /// your action. It runs in the folder this session works in, which is
    /// not the folder the app was started in (a window has a folder for each
    /// workspace, and the Finder starts an app in `/`). Its card asks, when it
    /// ends, whether to save the output into the conversation.
    pub fn run_shell(&mut self, command: String, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let folder = self.folder().to_path_buf();
        // The run is dropped, which kills the command, when the conversation
        // is left (`reset`) or the window closes: it then ends as nothing.
        let run = self
            .transcript
            .cards
            .runs
            .start(command, folder, agent::shell::TIMEOUT);
        let ran = link.bridge.run(run);
        cx.spawn(async move |this, cx| {
            if let Ok(Some(ended)) = ran.await {
                let _ = this.update(cx, |session_view, cx| session_view.shell_ended(ended, cx));
            }
        })
        .detach();
        // The send button is Stop while a command runs.
        cx.notify();
    }

    /// A `!cmd` run is going: the send button is Stop.
    #[must_use]
    pub fn shell_running(&self) -> bool {
        self.transcript.cards.runs.is_running()
    }

    /// Stop the `!cmd` runs going (`esc`, the Stop button): each ends as the
    /// stopped step, which comes back through its run. Whether there was one.
    pub fn stop_shell(&mut self, cx: &mut Context<Self>) -> bool {
        let stopped = self.transcript.cards.runs.stop();
        if stopped {
            cx.notify();
        }
        stopped
    }

    /// A `!cmd` run ended as `ended`. Between turns its row is in the
    /// conversation at once; during a turn it waits in the card, never between
    /// the agent's own steps. A finished one asks what to do with its output;
    /// a stopped one asks nothing.
    pub fn shell_ended(&mut self, ended: Ended, cx: &mut Context<Self>) {
        let printed = self
            .transcript
            .cards
            .runs
            .ended(ended, self.conversation.running());
        self.traced_run();
        self.print(printed, cx);
    }

    /// The trace hears of the run that just ended, where it ended: in the
    /// turn that runs, or after the turn before it.
    fn traced_run(&mut self) {
        if let Some(block) = self.transcript.cards.runs.take_last() {
            self.conversation.ran_locally(&block);
        }
    }

    /// A `!cmd` run finished with `block`, as [`Self::shell_ended`] has a
    /// finished one.
    pub fn shell_finished(&mut self, block: Block, cx: &mut Context<Self>) {
        let printed = self
            .transcript
            .cards
            .runs
            .finished(block, self.conversation.running());
        self.traced_run();
        self.print(printed, cx);
    }

    /// Save the runs asking into the conversation: they go with the next
    /// message.
    pub fn save_shell(&mut self, cx: &mut Context<Self>) {
        let printed = self.transcript.cards.runs.save(self.conversation.running());
        self.print(printed, cx);
    }

    /// Leave the runs asking out of the conversation. A printed one gets a
    /// notice saying so; one that waited out a turn leaves nothing behind.
    pub fn skip_shell(&mut self, cx: &mut Context<Self>) {
        let notices = self.transcript.cards.runs.skip();
        self.print(notices.into_iter().map(|text| Block::System { text }), cx);
    }

    /// The saved runs as parts for the message being sent, in the order they
    /// ran, each cut to the window's tool-output budget (a card still up
    /// counts as saved: sending is saving). A run not in the conversation yet
    /// lands above the message.
    pub(in crate::views) fn take_shell_parts(&mut self, cx: &mut Context<Self>) -> Vec<Part> {
        let budget =
            agent::capabilities_core::spill::offload_budget(self.transcript.cards.window_tokens);
        let taken = self
            .transcript
            .cards
            .runs
            .take_parts(self.conversation.running(), budget);
        self.print(taken.print, cx);
        taken.parts
    }

    /// Put `blocks` into the conversation.
    fn print(&mut self, blocks: impl IntoIterator<Item = Block>, cx: &mut Context<Self>) {
        self.conversation.push_blocks(blocks);
        self.transcript.touch();
        self.trace.touch();
        cx.notify();
    }

    /// After the agent's events: what waited out a turn goes into the
    /// conversation once the turn is over, after its own rows; and the
    /// window of the context is the agent's last word.
    pub(in crate::views) fn cards_after(&mut self, events: &[AgentEvent], cx: &mut Context<Self>) {
        for event in events {
            if let AgentEvent::ContextUsage { window_tokens, .. } = event {
                self.transcript.cards.window_tokens = *window_tokens;
            }
        }
        if self.conversation.take_ended() {
            let printed = self.transcript.cards.runs.print_saved();
            self.print(printed, cx);
        }
    }

    // -- `/aside` -------------------------------------------------------

    /// Ask a side question: the card opens at once, a side agent answers on
    /// its own and the answer never enters the conversation unless you keep
    /// it. `shown` is the question as you typed it; `asked` is what the side
    /// agent is asked, the text any pasted chip in it stands for.
    pub fn ask_aside(&mut self, shown: &str, asked: String, cx: &mut Context<Self>) {
        let id = self.transcript.cards.asides.open(shown);
        cx.notify();
        let Some(link) = self.link.clone() else {
            return;
        };
        let cfg = self.facts.config().clone();
        let model = self.facts.model_ref().cloned();
        let session_id = self.current.clone().unwrap_or_default();
        let memory = std::sync::Arc::clone(&link.memory);
        let answered = link.bridge.run(async move {
            let side = agent::aside::builder(&cfg, lulu_sdk::capabilities::sanitizer::register());
            agent::aside::ask(side, model, memory, &session_id, &asked).await
        });
        cx.spawn(async move |this, cx| {
            let result = match answered.await {
                Ok(result) => result.map_err(AskError::Op),
                Err(failed) => Err(AskError::Bridge(failed)),
            };
            let _ = this.update(cx, |session_view, cx| {
                session_view.aside_replied(id, result, cx);
            });
        })
        .detach();
    }

    /// The side agent's reply to aside `id`, or why there is none (its card
    /// says it). A reply to a card that is gone (dismissed, or replaced by a
    /// newer question) is dropped.
    pub fn aside_replied(
        &mut self,
        id: u64,
        result: Result<String, AskError<agent::aside::AsideError>>,
        cx: &mut Context<Self>,
    ) {
        if self.transcript.cards.asides.settle(id, result) {
            cx.notify();
        }
    }

    /// Keep the answer in the conversation: a notice with the question and
    /// the answer as assistant text. The card closes.
    pub fn keep_aside(&mut self, cx: &mut Context<Self>) {
        let kept = self.transcript.cards.asides.keep();
        self.print(kept, cx);
    }

    /// Close the aside card; nothing is kept.
    pub fn dismiss_aside(&mut self, cx: &mut Context<Self>) {
        self.transcript.cards.asides.dismiss();
        cx.notify();
    }

    // -- the keys -------------------------------------------------------

    /// `enter` on an empty composer does the one thing on screen it answers:
    /// save the shell card's runs, keep the aside's answer, or take the
    /// problem's way forward (`agent::ladder::enter`, the TUI's order).
    /// Whether it did anything.
    pub(in crate::views) fn enter_on_empty(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let step = ladder::enter(ladder::Enter {
            shell: self.transcript.cards.runs.is_asking(),
            answered: self.transcript.cards.asides.has_answer(),
            running: self.conversation.running(),
            redo: self.conversation.live().redo,
        });
        match step {
            ladder::EnterAction::SaveRun => self.save_shell(cx),
            ladder::EnterAction::KeepAnswer => self.keep_aside(cx),
            ladder::EnterAction::Redo(Redo::Resume) => self.take_way(Way::Resume, window, cx),
            ladder::EnterAction::Redo(Redo::TryAgain) => self.take_way(Way::TryAgain, window, cx),
            ladder::EnterAction::Nothing => return false,
        }
        true
    }

    /// The first rung of the esc ladder that applies, other than the ones that
    /// are the composer's (a popover, stopping the turn, clearing the text).
    /// Whether it did anything.
    pub(in crate::views) fn escape_card(
        &mut self,
        rung: ladder::Rung,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match rung {
            // A question dismissed is never answered yes.
            ladder::Rung::Deny => self.answer_question(ApprovalChoice::SAFE, window, cx),
            ladder::Rung::Shell => self.skip_shell(cx),
            ladder::Rung::Aside => self.dismiss_aside(cx),
            ladder::Rung::StopCommand => {
                self.stop_shell(cx);
            }
            _ => return false,
        }
        true
    }

    // -- problems -------------------------------------------------------

    /// A button after a problem (§9.10): the same ways the TUI offers.
    pub fn take_way(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        match way {
            Way::Resume => self.resume(cx),
            Way::TryAgain | Way::StartOver => self.retry(cx),
            Way::TryAnotherModel | Way::ChangeProvider | Way::CapWindow => {
                self.open_popover(TrayFact::Model, window, cx);
            }
            // Through the dispatcher, as the menu, the palette and a typed
            // `/compact` go: one implementation, one notice (the reducer's).
            Way::Compact => self.dispatch_slash("compact", "", window, cx),
        }
    }

    /// Resume the turn that stopped early: any message does, this one says
    /// only that.
    pub fn resume(&mut self, cx: &mut Context<Self>) {
        self.start_turn(ladder::RESUME_MESSAGE.to_string(), cx);
    }

    /// `/retry`: run the last question again from scratch. The agent answers
    /// with a turn like any other (or an error when there is nothing to
    /// retry), so the turn begins here, as it does for a message.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.conversation.push_blocks([Block::System {
            text: present::RETRYING.to_string(),
        }]);
        self.conversation.begin_unasked();
        self.stir();
        self.transcript.touch();
        self.trace.follow_again();
        self.transcript.follow(cx);
        self.keep_ticking(cx);
        cx.notify();
        let Some(link) = self.link.clone() else {
            return;
        };
        let session_id = self.current.clone().unwrap_or_default();
        let op_tx = link.op_tx.clone();
        let sent = link
            .bridge
            .run(async move { op_tx.send(AgentOp::Retry { session_id }).await.is_ok() });
        cx.spawn(async move |this, cx| {
            if !matches!(sent.await, Ok(true)) {
                let _ = this.update(cx, |session_view, cx| {
                    session_view.not_sent(
                        "Retry could not start a turn because the agent is unavailable."
                            .to_string(),
                        cx,
                    );
                });
            }
        })
        .detach();
    }
}
