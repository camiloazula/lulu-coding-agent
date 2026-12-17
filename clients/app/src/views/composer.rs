//! The composer (`app.md` §9.1): the text, one to eight rows, typed text in
//! its colours (the TUI's rules, `agent::typed`), with the round send button
//! at its right, which is a square Stop while a turn runs and grey under a
//! question; the attachments on a row above the text; and under a `line`
//! rule the tray ([`tray`]), whose facts open the popovers
//! ([`popover`]).
//!
//! `enter` sends, or queues while a turn runs; `⇧enter` is a new line; `↑`
//! and `↓` walk what was sent; an image or a file dropped or pasted is
//! attached, and a long paste becomes an attachment with its size, both
//! reaching the model as the TUI's chips do ([`crate::composer_draft::ComposerHeld`]).

pub(super) mod add_menu;
pub(super) mod composer_list;
pub(super) mod files;
pub(super) mod meter;
pub(super) mod outbox;
pub(super) mod popover;
pub(super) mod slash_menu;
pub(super) mod tray;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::capabilities_core::RecoverPoisonedLock;
use agent::config::Profile;
use agent::model_ops::ModelList;
use agent::op_loop::RebuildError;
use agent::present::ActionWords;
use agent::sessions::SessionOpError;
use agent::typed::{Look, QUEUE_CAP};
use agent::{AgentOp, SessionSettingError};
use capability_permission::{Mode, PermissionConfigExt as _};
use gpui_kit::component::input::{
    Editor, EditorState, Enter, Escape, IndentInline, InputEvent, MoveDown, MoveUp, OutdentInline,
    Paste, TextDecoration, TextDecorationCollection,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, img, px, App, AppContext as _, ClipboardEntry, Context, Entity, ExternalPaths,
    FocusHandle, HighlightStyle, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, TestSupportExt as _, Window,
};

use futures::FutureExt as _;

use super::column::{self, COLUMN_MARGIN};
use super::{settings, Link, SessionView};
use crate::bridge::{AskError, ChangeError};
use crate::composer_draft::{self, Attached, Carried, ComposerHeld, HeldPaste, Submission};
use crate::icons::{self, Chrome};
use crate::keymap::{KeyName, COMPOSER};
use crate::pictures::Picture;
use crate::popover_rows::{Answer, PopoverSheet};
use crate::theme::{sans, tokens, TextRole, TextSize, Tokens, Type as _, STRONG};
use crate::tray_popovers;
use add_menu::Submenu;
use outbox::Outbox;

/// The reservation of the window's session id, shared by whoever needs it first.
pub(super) type Reserved = futures::future::Shared<
    futures::future::BoxFuture<'static, Result<String, Arc<AskError<SessionOpError>>>>,
>;

/// How long the first `esc` stays armed (tui.md §6.2).
const ESC_WINDOW: Duration = Duration::from_secs(2);
/// How long the words of a saying stay in the tray.
const SAY_FOR: Duration = Duration::from_secs(4);
/// How often a model list still loading is read again.
const POLL: Duration = Duration::from_millis(150);

/// The composer's text: Inter in the `Body` slot, so a row is its line.
fn row(size: TextSize) -> f32 {
    TextRole::Body.line_at(size)
}

/// One character of it, for estimating where a long line wraps: 7.5 px at the
/// default size, in proportion to the text above and below it.
fn char_width(size: TextSize) -> f32 {
    7.5 * TextRole::Body.size_at(size) / TextRole::Body.size_at(TextSize::DEFAULT)
}
/// The text's room beside the box's padding, the `+` and the send button; the
/// column's width (`SessionView::column_width`) is the window less the sidebar and
/// a pane beside it.
const CHROME: f32 = 2. * COLUMN_MARGIN + 106.;
/// The padding gpui-component puts inside an editor (its `Medium` size: 10 px
/// across, 8 px down), which the composer takes back with a negative margin.
const EDITOR_PAD: (f32, f32) = (10., 8.);
/// The most rows the text grows to (§9.1).
const MAX_ROWS: usize = 8;

/// Where each tray fact was last drawn, by its id.
pub(super) type FactBounds = std::rc::Rc<
    std::cell::RefCell<std::collections::HashMap<&'static str, gpui_kit::Bounds<gpui_kit::Pixels>>>,
>;

/// The facts of the tray that open a popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayFact {
    Mode,
    /// The provider whose models the model menu lists.
    Provider,
    Model,
    Effort,
    Profile,
    /// `/status`: the report, read only.
    Status,
    /// `/clear` while a turn runs: asks first.
    Clear,
    /// The composer's `+`: files or photos, a folder, the slash commands
    /// and the plugins (§9.1).
    Add,
    /// The welcome's workspace button: the workspaces open in the sidebar
    /// and Open project… (`views::empty::setup`).
    Workspace,
}

/// A popover that is open.
pub(super) struct OpenPopover {
    pub(super) which: TrayFact,
    pub(super) sheet: PopoverSheet,
    /// The model lists the Model popover reads, fetched live; dropping them
    /// ends the fetches.
    lists: Vec<ModelList>,
    /// The provider the Model popover lists the models of.
    browsing: Option<agent::ProviderName>,
    pub(super) focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
    /// The Add menu's Plugins submenu, while it is open.
    pub(super) sub: Option<add_menu::Sub>,
}

/// The meter's card: whether it is open, and whether the press that closed
/// it landed on the meter.
#[derive(Default)]
pub(super) struct MeterCard {
    /// The card is open (`views::composer::meter`).
    open: bool,
    /// A press outside the card that closed it landed on the meter: that
    /// press's click does not open it again at once.
    shut_by_press: bool,
}

impl MeterCard {
    /// Whether the card is open.
    pub(super) const fn is_open(&self) -> bool {
        self.open
    }

    /// The card opens.
    pub(super) const fn open(&mut self) {
        self.open = true;
    }

    /// The card closes; whether it was open.
    pub(super) const fn close(&mut self) -> bool {
        std::mem::replace(&mut self.open, false)
    }

    /// The press that closed the card landed on the meter (`on`), or not.
    pub(super) const fn shut_by(&mut self, on: bool) {
        self.shut_by_press = on;
    }

    /// Whether the press that closed the card landed on the meter; asked
    /// once.
    pub(super) const fn take_shut_by_press(&mut self) -> bool {
        std::mem::replace(&mut self.shut_by_press, false)
    }
}

/// Words the tray shows for a moment, and which saying they are.
#[derive(Default)]
pub(super) struct TrayWords {
    /// The words, and the saying they are.
    say: Option<(String, u64)>,
    /// How many sayings there were.
    said: u64,
}

impl TrayWords {
    /// The words the tray shows now.
    pub(super) fn words(&self) -> Option<&str> {
        self.say.as_ref().map(|(words, _)| words.as_str())
    }

    /// Show `words`; which saying they are.
    pub(super) fn say(&mut self, words: String) -> u64 {
        self.said += 1;
        let at = self.said;
        self.say = Some((words, at));
        at
    }

    /// The saying `at` is over: its words go, unless another replaced them.
    /// Whether they went.
    pub(super) fn unsay(&mut self, at: u64) -> bool {
        if self.say.as_ref().is_some_and(|(_, said)| *said == at) {
            self.say = None;
            return true;
        }
        false
    }
}

/// The composer's state, beside the window's.
pub(super) struct Composer {
    pub(super) editor: Entity<EditorState>,
    decorations: TextDecorationCollection,
    held: ComposerHeld,
    pub(super) open: Option<OpenPopover>,
    /// Where each tray fact was drawn, by its id: a fixed-choice popover
    /// (mode, effort, profile) hangs from its fact as a menu.
    pub(super) fact_bounds: FactBounds,
    /// The fact a press outside the menu landed on as it closed the menu:
    /// that press's click does not open the menu again at once.
    pub(super) shut_by_press: Option<TrayFact>,
    /// The meter's card (`views::composer::meter`).
    pub(super) meter: MeterCard,
    /// The platform's file chooser is up for the Add menu, and what for.
    pub(super) choosing: Option<crate::platform::Choose>,
    /// The `@` file dialog's state: the SDK's [`agent::file_picker::Picker`],
    /// with the workspace's files it lists from, and what the window keeps
    /// of the dialog while it is open.
    pub(super) files: agent::file_picker::Picker,
    pub(super) files_scroll: composer_list::Scroll,
    /// The `/` list, while the text is a command word being typed
    /// ([`slash_menu`]).
    pub(super) slash: Option<slash_menu::SlashMenu>,
    /// The text as of the last change, to tell what an edit changed.
    pub(super) before: String,
    /// Words the tray shows for a moment.
    tray_words: TrayWords,
    /// The instant the first `esc` of a clearing pair was pressed.
    pub(super) esc_armed: Option<Instant>,
    /// What waits behind the turn, and what holds it (see [`outbox`]).
    pub(super) outbox: Outbox,
    /// The text a recall put in the editor, so its own change does not end
    /// the walk through the history.
    recalled: Option<String>,
    /// Whether the colours were drawn in the dark tokens.
    dark: bool,
    _subscriptions: Vec<Subscription>,
}

impl Composer {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SessionView>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .folding(false)
                .auto_close(false)
                .smart_indent(false)
                .searchable(false)
                .placeholder("Ask Lulu anything, or drop files here")
        });
        let decorations = editor.update(cx, |state, cx| {
            state.create_decorations_collection(Vec::new(), cx)
        });
        let events = cx.subscribe_in(
            &editor,
            window,
            |session_view, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let text = session_view.composer.text(cx);
                    let before = std::mem::replace(&mut session_view.composer.before, text);
                    session_view.welcome.count_edit();
                    session_view.edited(cx);
                    session_view.files_follow(cx);
                    session_view.slash_after_edit(&before, cx);
                }
                // The keyboard went back to the text: a popover is closed.
                InputEvent::Focus => session_view.close_popover_keeping_focus(cx),
                _ => {}
            },
        );
        editor.update(cx, |state, cx| state.focus(window, cx));
        Self {
            editor,
            decorations,
            held: ComposerHeld::default(),
            open: None,
            fact_bounds: FactBounds::default(),
            shut_by_press: None,
            meter: MeterCard::default(),
            choosing: None,
            files: agent::file_picker::Picker::default(),
            files_scroll: composer_list::Scroll::default(),
            slash: None,
            before: String::new(),
            tray_words: TrayWords::default(),
            esc_armed: None,
            outbox: Outbox::default(),
            recalled: None,
            dark: true,
            _subscriptions: vec![events],
        }
    }

    /// The fact whose popover is open.
    pub(super) fn open_kind(&self) -> Option<TrayFact> {
        self.open.as_ref().map(|open| open.which)
    }

    /// The text as written now.
    pub(super) fn text(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// The words the tray's left side holds instead of the facts, if any: a
    /// saying, the armed `esc`, or what `enter` does now.
    pub(super) fn transient(&self, session_view: &SessionView, cx: &App) -> Option<String> {
        if let Some(words) = self.tray_words.words() {
            return Some(words.to_string());
        }
        if self.esc_armed.is_some() {
            return Some(agent::present::ESC_AGAIN_TO_CLEAR.to_string());
        }
        (session_view.conversation.running() && !self.text(cx).trim().is_empty()).then(|| {
            if self.outbox.is_full() {
                format!("the queue is full: {QUEUE_CAP} messages wait")
            } else {
                "enter queues while the turn runs".to_string()
            }
        })
    }

    /// The messages waiting behind the turn.
    pub(super) fn queued(&self) -> Vec<&str> {
        self.outbox.shown()
    }

    /// Whether the text was last styled for the dark mode: what a frame
    /// after a theme switch writes.
    #[cfg(test)]
    pub(super) const fn styled_dark(&self) -> bool {
        self.dark
    }
}

impl SessionView {
    /// What is written in the composer now.
    pub fn draft(&self, cx: &App) -> String {
        self.composer.text(cx)
    }

    /// What the empty composer invites, or says while a question is up.
    pub fn composer_placeholder(&self, cx: &App) -> String {
        self.composer
            .editor
            .read(cx)
            .presentation()
            .placeholder()
            .to_string()
    }

    /// The height of a line the composer's editor last laid its text out
    /// with, in pixels: what a test reads to see the editor follow the text
    /// size. Public and hidden from the docs for the screenshot tests, which
    /// are outside the crate; nothing in the app reads it.
    #[doc(hidden)]
    pub fn composer_row_height(&self, cx: &App) -> Option<f32> {
        crate::theme::laid_out_line(self.composer.editor.read(cx))
    }

    /// The messages written behind the running turn, oldest first.
    pub fn queued_messages(&self) -> Vec<String> {
        self.composer
            .queued()
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    /// Show `words` in the tray for a moment: what the tray's facts cannot
    /// say (a refusal, a saved default, a command the app does not have).
    pub fn say(&mut self, words: impl Into<String>, cx: &mut Context<Self>) {
        let at = self.composer.tray_words.say(words.into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAY_FOR).await;
            let _ = this.update(cx, |session_view, cx| {
                if session_view.composer.tray_words.unsay(at) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The text changed: colour it, and end what a keystroke ends.
    pub(super) fn edited(&mut self, cx: &mut Context<Self>) {
        self.composer.esc_armed = None;
        let text = self.composer.text(cx);
        if self.composer.recalled.as_deref() != Some(text.as_str()) {
            self.composer.recalled = None;
            self.composer.held.stop_browsing();
        }
        self.restyle(cx);
        cx.notify();
    }

    /// Put the TUI's colours on the typed text (`agent::typed`), in this
    /// theme's tokens.
    fn restyle(&mut self, cx: &mut Context<Self>) {
        let tokens = *tokens(cx);
        self.composer.dark = tokens.dark;
        let text = self.composer.text(cx);
        let looks = self.composer.held.looks(&text);
        let bytes: Vec<usize> = text
            .char_indices()
            .map(|(at, _)| at)
            .chain([text.len()])
            .collect();
        let decorations = agent::typed::runs(&looks)
            .into_iter()
            .filter_map(|(range, look)| {
                let style = look_style(look, &tokens)?;
                Some(TextDecoration::new(
                    bytes[range.start]..bytes[range.end],
                    style,
                ))
            })
            .collect();
        self.composer.decorations.set(decorations, cx);
    }

    /// Put `text` in the composer with the caret at byte `caret` (clamped to
    /// a character boundary), to be written on: a command put there by the
    /// `/` list or the palette, the caret after it.
    pub(super) fn set_text_caret_at(
        &mut self,
        text: &str,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_text(text, window, cx);
        let caret = text.floor_char_boundary(caret.min(text.len()));
        let before = &text[..caret];
        let line = before.matches('\n').count();
        let column = before
            .rsplit('\n')
            .next()
            .map_or(0, |last| last.chars().count());
        self.composer.editor.update(cx, |state, cx| {
            state.set_cursor_position(
                gpui_kit::component::input::Position::new(line as u32, column as u32),
                window,
                cx,
            );
        });
    }

    /// Replace the text. The caret goes to its start (the editor's
    /// `set_value` on a text of many lines); [`Self::set_text_caret_at`]
    /// puts it elsewhere.
    pub(super) fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        // Set by code: not an edit that typed anything (a recalled message
        // that ends in a mention must not open the file dialog).
        self.composer.before.clone_from(&text);
        self.composer.editor.update(cx, |state, cx| {
            state.set_value(text.clone(), window, cx);
        });
        self.edited(cx);
    }

    /// What the composer holds to be written on elsewhere: its text and what
    /// the chips in it stand for. Empty text holds nothing.
    pub(super) fn drafted(&self, cx: &App) -> (String, Carried) {
        let text = self.composer.text(cx);
        let carried = self.composer.held.carried(&text);
        (text, carried)
    }

    /// Take up a draft written in another session: its text, the caret at the
    /// end to write on, and what its chips stand for, under the numbers they
    /// had.
    pub(super) fn take_up(
        &mut self,
        text: &str,
        carried: Carried,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.held.restore_carried(carried);
        self.set_text_caret_at(text, text.len(), window, cx);
    }

    /// Insert `text` at the caret.
    fn insert_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.composer
            .editor
            .update(cx, |state, cx| state.insert(text, window, cx));
    }

    /// `enter`: send what is written, or queue it while a turn runs.
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Under a question the composer is not for writing.
        if self.conversation.waiting.is_some() {
            return;
        }
        let text = self.composer.text(cx);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            // `enter` on an empty composer answers what is on screen: the
            // shell card, the aside's answer, a problem.
            self.enter_on_empty(window, cx);
            return;
        }
        // A message with an image is always a turn for the model, as in the TUI.
        let has_images = !self.composer.held.images_in(trimmed).is_empty();
        // A line that starts with a slash is a command, never a message:
        // one dispatcher for the composer, the palette and the menu bar.
        if let Some(line) = crate::slash::parse(trimmed).filter(|_| !has_images) {
            self.set_text("", window, cx);
            self.dispatch_slash(&line.verb, &line.arg, window, cx);
            return;
        }
        // Your own shell command: it runs now, with no approval, whether or
        // not a turn runs; its card asks what to do with the output.
        if trimmed.starts_with('!') && !has_images {
            let Some(sent) = self.composer.held.submit(&text) else {
                return;
            };
            self.set_text("", window, cx);
            let command = sent.text.trim().strip_prefix('!').unwrap_or_default();
            if !command.is_empty() {
                self.run_shell(command.to_string(), cx);
            }
            return;
        }
        let waits = self.conversation.running() || self.composer.outbox.is_clearing();
        if waits && self.composer.outbox.is_full() {
            // Asked before it is taken: the words, images and pastes stay.
            self.say(
                format!("The queue is full ({QUEUE_CAP} messages wait); your message stays here."),
                cx,
            );
            return;
        }
        let Some(sent) = self.composer.held.submit(&text) else {
            return;
        };
        self.set_text("", window, cx);
        if waits {
            // Queueing is sending: a shell card up is saved, and its runs go
            // with this message when it is sent.
            self.save_shell(cx);
            let taken = self.composer.outbox.push(sent);
            debug_assert!(taken, "the queue had room");
            cx.notify();
        } else {
            self.dispatch(sent, cx);
        }
    }

    /// A prompt a command gave (a skill's), as a turn of its own.
    pub(super) fn start_turn(&mut self, text: String, cx: &mut Context<Self>) {
        let sent = Submission {
            shown: text.clone(),
            text,
            images: Vec::new(),
            attached: Vec::new(),
        };
        if self.conversation.running() || self.composer.outbox.is_clearing() {
            self.queue_prompt(sent, cx);
        } else {
            self.dispatch(sent, cx);
        }
    }

    /// A prompt nobody typed waits behind the turn; at the cap it has no
    /// composer to stay in, and is not queued.
    fn queue_prompt(&mut self, sent: Submission, cx: &mut Context<Self>) {
        if !self.composer.outbox.push(sent) {
            self.say(
                format!(
                    "The queue is full ({QUEUE_CAP} messages wait); the prompt was not queued."
                ),
                cx,
            );
        }
        cx.notify();
    }

    /// Show `sent` as your message and start its turn.
    fn dispatch(&mut self, sent: Submission, cx: &mut Context<Self>) {
        // The saved `!cmd` runs go with the message, after its words. Taken
        // before the message is shown, so a run not in the conversation yet
        // lands above it.
        let shell = self.take_shell_parts(cx);
        self.conversation
            .begin_with(sent.shown.clone(), Picture::all(&sent.images));
        self.stir();
        self.transcript.touch();
        self.trace.follow_again();
        self.transcript.follow(cx);
        self.keep_ticking(cx);
        cx.notify();
        let Some(link) = self.link.clone() else {
            return;
        };
        let session = self.session(&link, cx);
        let op_tx = link.op_tx.clone();
        let Submission {
            text, mut images, ..
        } = sent;
        images.extend(shell);
        cx.spawn(async move |this, cx| {
            let outcome: Result<(), AskError> = async {
                let session_id = session.await.map_err(AskError::Session)?;
                link.bridge
                    .run(async move {
                        op_tx
                            .send(AgentOp::Chat {
                                session_id,
                                text,
                                images,
                            })
                            .await
                            .map_err(|_| AskError::Stopped)
                    })
                    .await
                    // A panic says so, with its message (the bridge logged it).
                    .map_err(AskError::Bridge)?
            }
            .await;
            if let Err(why) = outcome {
                let _ = this.update(cx, |session_view, cx| {
                    session_view.not_sent(why.to_string(), cx);
                });
            }
        })
        .detach();
    }

    /// This window's session, reserved once: every action that needs it before
    /// the first reply shares the one reservation, so a setting chosen while a
    /// message goes out lands on the session the message runs in.
    fn session(&mut self, link: &Link, cx: &mut Context<Self>) -> Reserved {
        if let Some(id) = &self.current {
            return futures::FutureExt::shared(futures::future::ready(Ok(id.clone())).boxed());
        }
        if let Some(pending) = self.composer.outbox.reserving() {
            return pending.clone();
        }
        let op_tx = link.op_tx.clone();
        let cwd = self.folder().to_string_lossy().into_owned();
        let asked = link
            .bridge
            .run(async move { super::reserve_session_id(&op_tx, cwd).await });
        let reserved = async move {
            match asked.await {
                Ok(reserved) => reserved.map_err(Arc::new),
                Err(failed) => Err(Arc::new(AskError::Bridge(failed))),
            }
        }
        .boxed();
        let shared: Reserved = futures::FutureExt::shared(reserved);
        self.composer.outbox.reserve(Some(shared.clone()));
        let watched = shared.clone();
        cx.spawn(async move |this, cx| {
            let reserved = watched.await;
            let _ = this.update(cx, |session_view, cx| {
                session_view.composer.outbox.reserve(None);
                if let Ok(id) = reserved {
                    session_view.current.get_or_insert(id);
                    session_view.follow_changes(cx);
                }
                cx.notify();
            });
        })
        .detach();
        shared
    }

    /// The turn ended: the next message written behind it goes.
    pub(super) fn send_next_queued(&mut self, cx: &mut Context<Self>) {
        let (running, waiting) = (
            self.conversation.running(),
            self.conversation.waiting.is_some(),
        );
        if let Some(next) = self.composer.outbox.next(running, waiting) {
            self.dispatch(next, cx);
        }
    }

    /// Take queued message `at` back into the composer to edit (`✎`).
    pub(super) fn edit_queued(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.text(cx).trim().is_empty() {
            if let Some(sent) = self.composer.outbox.take(at) {
                self.composer.held.restore(sent.attached);
                self.set_text(&sent.shown, window, cx);
            }
        } else if let Some(sent) = self.composer.outbox.take(at) {
            // What is being written stays; the message, images and all, is in
            // the history, where the arrows bring it back: a prompt nobody
            // typed is put there now.
            self.composer.held.keep_sent(&sent);
            self.say("Your draft is kept; the message is in your history.", cx);
        }
    }

    /// Hold `text` to be sent when the running turn ends, as `enter` does.
    pub fn queue_message(&mut self, text: String, cx: &mut Context<Self>) {
        let sent = Submission {
            shown: text.clone(),
            text,
            images: Vec::new(),
            attached: Vec::new(),
        };
        self.queue_prompt(sent, cx);
    }

    /// `/clear` drops what waited behind the turn.
    pub(super) fn clear_queue(&mut self) {
        self.composer.outbox.clear();
    }

    /// Drop queued message `at` (`×`).
    pub(super) fn remove_queued(&mut self, at: usize, cx: &mut Context<Self>) {
        self.composer.outbox.take(at);
        cx.notify();
    }

    // -- attachments --------------------------------------------------

    /// Files dropped on the composer, or copied in the Finder and pasted: an
    /// image becomes an `[Image #N]` attachment, any other file an `@path`
    /// mention, which the agent reads as it reads the TUI's.
    pub fn attach_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            match self.composer.held.attach_image_file(path) {
                Ok(chip) => self.insert_text(&format!("{chip} "), window, cx),
                Err(agent::capabilities_core::attach::ImageLoadError::UnsupportedType {
                    ..
                }) => {
                    let mention = mention_of(path, self.folder());
                    self.insert_text(&format!("{mention} "), window, cx);
                }
                Err(error) => self.say(composer_draft::refusal(&error), cx),
            }
        }
        self.restyle(cx);
    }

    /// An image from the clipboard (a screenshot), as `[Image #N]`.
    pub fn attach_image_bytes(
        &mut self,
        bytes: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.composer.held.attach_image("pasted image", bytes) {
            Ok(chip) => self.insert_text(&format!("{chip} "), window, cx),
            Err(error) => self.say(composer_draft::refusal(&error), cx),
        }
        self.restyle(cx);
    }

    /// `⌘V`: whether the clipboard held something the composer takes as an
    /// attachment (an image, files, a path to an image, a long text); else
    /// the editor pastes it as text.
    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    self.attach_image_bytes(image.bytes.clone(), window, cx);
                    return true;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.attach_paths(paths.paths(), window, cx);
                    return true;
                }
                ClipboardEntry::String(_) => {}
            }
        }
        match item.text() {
            Some(text) => self.paste_text(&text, window, cx),
            None => false,
        }
    }

    /// Pasted `text`: whether the composer took it as an attachment (a path
    /// to an image, a long text) rather than leave it to the editor.
    pub fn paste_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A lone path to an image, as a terminal's drag delivers it.
        if let Some(path) = agent::capabilities_core::attach::dropped_file(text, self.folder())
            .filter(|path| is_image_name(path))
        {
            self.attach_paths(&[path], window, cx);
            return true;
        }
        match self.composer.held.hold_paste(text) {
            Some(chip) => {
                self.insert_text(&chip, window, cx);
                self.restyle(cx);
                true
            }
            None => false,
        }
    }

    /// Remove an attachment: its chip leaves the text and the attachment
    /// with it.
    fn remove_chip(&mut self, chip: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.text(cx);
        let without = self.composer.held.remove_chip(&text, chip);
        self.set_text(&without, window, cx);
    }

    // -- history, esc, mode --------------------------------------------

    /// `↑`: the next older message; `↓` the next newer. Whether the key was
    /// the history's: only on the first row going up and the last going down.
    fn walk_history(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let text = self.composer.text(cx);
        let state = self.composer.editor.read(cx);
        let line = state.cursor_position().line as usize;
        let last = text.lines().count().saturating_sub(1);
        let browsing = self.composer.held.browsing();
        let recalled = if up {
            if line != 0 && !browsing {
                return false;
            }
            self.composer.held.older()
        } else {
            if line < last && !browsing {
                return false;
            }
            self.composer.held.newer()
        };
        let Some(recalled) = recalled else {
            return false;
        };
        self.composer.recalled = Some(recalled.clone());
        self.set_text(&recalled, window, cx);
        true
    }

    /// `esc`, the ladder (tui.md §6.2, `agent::ladder`, the one the TUI walks):
    /// close the palette, the meter's card, the file dialog, the lightbox or the
    /// popover; answer an open question with its safe choice, a
    /// deny; leave the shell card's runs out, then close the aside card; stop
    /// the `!cmd` runs going; stop the running turn; clear the text on the second press in a row within
    /// two seconds. Whether it did anything.
    pub(in crate::views) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The meter's card is the top layer and never has the keyboard: the
        // first `esc` is its, whatever lies under it.
        if self.meter_card_open() {
            self.close_meter_card(cx);
            return true;
        }
        use agent::ladder::Rung;
        let rung = self.ladder_rung(!self.composer.text(cx).is_empty(), cx);
        if rung != Rung::Clear {
            self.composer.esc_armed = None;
        }
        match rung {
            // The pane's own layers first, then itself.
            Rung::Detail => {
                self.close_pane_top(window, cx);
                true
            }
            Rung::Surface => {
                // The palette is the one on top, then the meter's card.
                if self.palette.is_open() {
                    self.close_palette(window, cx);
                } else if self.meter_card_open() {
                    self.close_meter_card(cx);
                } else if self.files_open() {
                    self.close_files(cx);
                } else if self.lightbox_open() {
                    self.close_lightbox(window, cx);
                } else if self.composer.open.is_some() {
                    self.close_popover(window, cx);
                }
                // Else the window's sheet, which the shell closes.
                true
            }
            Rung::Deny | Rung::Shell | Rung::Aside | Rung::StopCommand => {
                self.escape_card(rung, window, cx)
            }
            Rung::Stop => {
                self.stop(cx);
                true
            }
            Rung::Clear => {
                let armed = self
                    .composer
                    .esc_armed
                    .take()
                    .is_some_and(|at| at.elapsed() < ESC_WINDOW);
                if armed {
                    self.set_text("", window, cx);
                } else {
                    self.composer.esc_armed = Some(Instant::now());
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(ESC_WINDOW).await;
                        let _ = this.update(cx, |session_view, cx| {
                            let stale = session_view
                                .composer
                                .esc_armed
                                .is_some_and(|at| at.elapsed() >= ESC_WINDOW);
                            if stale {
                                session_view.composer.esc_armed = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                true
            }
            Rung::Keep | Rung::Nothing => false,
        }
    }

    /// The editor that holds the text, for whoever gives the keyboard back.
    pub(in crate::views) fn composer_editor(&self) -> Entity<EditorState> {
        self.composer.editor.clone()
    }

    /// Give the keyboard back to the text.
    pub fn composer_takes_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .editor
            .update(cx, |state, cx| state.focus(window, cx));
    }

    /// `text` with each held paste's chip swapped for what it stands for:
    /// what a command is asked, as a message is.
    pub(in crate::views) fn expand_pastes(&self, text: &str) -> String {
        self.composer.held.expand(text)
    }

    /// `⇧⇥`: the next permission mode, shown in the tray at once.
    pub fn cycle_mode(&mut self, cx: &mut Context<Self>) {
        let next = self.facts.mode().next();
        self.set_mode(next, cx);
    }

    // -- popovers -------------------------------------------------------

    /// Open `which`'s popover over the session; it has the keyboard.
    pub fn open_popover(&mut self, which: TrayFact, window: &mut Window, cx: &mut Context<Self>) {
        let browsing = self.facts.provider().cloned();
        self.open_popover_on(which, browsing, Vec::new(), window, cx);
    }

    /// Open the Model popover on `provider`'s models, as choosing it on the
    /// provider menu does.
    pub fn open_models_of(
        &mut self,
        provider: agent::ProviderName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_popover_on(TrayFact::Model, Some(provider), Vec::new(), window, cx);
    }

    /// Open `which`'s popover, the Model popover on `browsing_provider`'s models;
    /// `lists` are fetches already under way (the provider menu's), else the
    /// provider and model popovers start their own.
    fn open_popover_on(
        &mut self,
        which: TrayFact,
        browsing_provider: Option<agent::ProviderName>,
        lists: Vec<ModelList>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_meter_card(cx);
        self.close_lightbox_keeping_focus(cx);
        self.drop_files(cx);
        let sheet = match which {
            TrayFact::Mode => tray_popovers::mode(self.facts.mode()),
            TrayFact::Profile => tray_popovers::profile(self.facts.profile()),
            TrayFact::Effort => tray_popovers::effort(&self.facts),
            TrayFact::Provider => {
                tray_popovers::provider(self.facts.config(), self.facts.provider(), |provider| {
                    self.facts.provider_problem(provider)
                })
            }
            TrayFact::Model => tray_popovers::model(
                self.facts.config(),
                self.facts.model_ref(),
                browsing_provider.as_ref(),
                &[],
                browsing_provider
                    .as_ref()
                    .and_then(|provider| self.facts.provider_problem(provider))
                    .as_ref(),
            ),
            TrayFact::Status => tray_popovers::status_loading(),
            TrayFact::Clear => tray_popovers::clear_ask(),
            TrayFact::Add => tray_popovers::add(),
            TrayFact::Workspace => tray_popovers::workspaces(
                &self.welcome.setup().menu_rows(),
                self.welcome.setup().at,
            ),
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.composer.open = Some(OpenPopover {
            which,
            sheet,
            lists: Vec::new(),
            browsing: browsing_provider,
            focus,
            scroll: ScrollHandle::new(),
            sub: None,
        });
        if matches!(which, TrayFact::Model | TrayFact::Provider) {
            if lists.is_empty() {
                self.start_model_lists(cx);
            } else {
                self.show_model_lists(lists, cx);
            }
        }
        cx.notify();
    }

    /// Close the popover and give the keyboard back to the text.
    pub(super) fn close_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.open.take().is_some() {
            self.composer
                .editor
                .update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
        }
    }

    /// Close the popover when the text already has the keyboard.
    pub(super) fn close_popover_keeping_focus(&mut self, cx: &mut Context<Self>) {
        self.close_meter_card(cx);
        self.close_lightbox_keeping_focus(cx);
        if self.drop_files(cx) {
            cx.notify();
        }
        if self.composer.open.take().is_some() {
            cx.notify();
        }
    }

    /// The Model popover's lists: one live fetch per provider, started on the
    /// agent's runtime, read again while any is still loading.
    fn start_model_lists(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let config = self.facts.config().clone();
        let started = link.bridge.run(async move {
            config
                .provider_names()
                .into_iter()
                .map(|provider| ModelList::start(provider, &config, ActionWords::App))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let Ok(lists) = started.await else {
                return;
            };
            let _ = this.update(cx, |session_view, cx| {
                session_view.show_model_lists(lists, cx);
            });
        })
        .detach();
    }

    /// The provider and model popovers read `lists` (fetches in flight or
    /// done), and again while any is loading. A window with no agent hands
    /// them lists it made.
    pub fn show_model_lists(&mut self, lists: Vec<ModelList>, cx: &mut Context<Self>) {
        let Some(open) = self
            .composer
            .open
            .as_mut()
            .filter(|open| matches!(open.which, TrayFact::Model | TrayFact::Provider))
        else {
            return;
        };
        open.lists = lists;
        if !self.refresh_model_rows(cx) {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL).await;
            match this.update(cx, SessionView::refresh_model_rows) {
                Ok(true) => {}
                _ => break,
            }
        })
        .detach();
    }

    /// Note what each list answered as its provider's health (the tray marks
    /// a provider whose list failed), and rebuild the open popover's rows
    /// from the lists; whether any is still loading (the caller reads again).
    fn refresh_model_rows(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(open) = self
            .composer
            .open
            .as_mut()
            .filter(|open| matches!(open.which, TrayFact::Model | TrayFact::Provider))
        else {
            return false;
        };
        let mut loading = false;
        for list in &open.lists {
            let state = list.state.lock().recover_poisoned();
            match &*state {
                agent::model_ops::ModelListState::Loading => loading = true,
                answered => self
                    .facts
                    .heard_from(list.provider.clone(), answered.problem().cloned()),
            }
        }
        let facts = &self.facts;
        let sheet = if open.which == TrayFact::Provider {
            tray_popovers::provider(facts.config(), facts.provider(), |provider| {
                facts.provider_problem(provider)
            })
        } else {
            let problem = open
                .browsing
                .as_ref()
                .and_then(|provider| facts.provider_problem(provider));
            tray_popovers::model(
                facts.config(),
                facts.model_ref(),
                open.browsing.as_ref(),
                &open.lists,
                problem.as_ref(),
            )
        };
        open.sheet.set_rows(sheet.rows().to_vec());
        cx.notify();
        loading
    }

    /// Ask the server of the provider in use for its models once, so the
    /// tray can mark a provider that does not answer before any popover is
    /// opened. Only a provider with an address of its own is asked unbidden
    /// (a local server, most often): the official clouds are checked by
    /// their config alone until a popover lists them. A window with no agent
    /// asks nothing.
    pub(super) fn check_provider(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let Some(provider) = self.facts.provider().cloned() else {
            return;
        };
        if self.facts.config().provider_base_url(&provider).is_none() {
            return;
        }
        let config = self.facts.config().clone();
        let started = link
            .bridge
            .run(async move { ModelList::start(provider, &config, ActionWords::App) });
        cx.spawn(async move |this, cx| {
            let Ok(list) = started.await else {
                return;
            };
            loop {
                let answered = {
                    let state = list.state.lock().recover_poisoned();
                    match &*state {
                        agent::model_ops::ModelListState::Loading => None,
                        answered => Some(answered.problem().cloned()),
                    }
                };
                if let Some(problem) = answered {
                    let provider = list.provider.clone();
                    let _ = this.update(cx, |session_view, cx| {
                        session_view.facts.heard_from(provider, problem);
                        cx.notify();
                    });
                    return;
                }
                cx.background_executor().timer(POLL).await;
                if this.update(cx, |_, _| ()).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// A key while a popover has the keyboard.
    pub(super) fn popover_key(
        &mut self,
        event: &gpui_kit::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.composer.open.as_mut() else {
            return;
        };
        // `→` on a row of the Add menu that has a submenu opens it, as
        // `enter` does.
        let submenu = open
            .sheet
            .shown_focus()
            .and_then(|row| Submenu::of_row(&row.id))
            .filter(|_| open.which == TrayFact::Add && KeyName::Right.is(&event.keystroke));
        if let Some(kind) = submenu {
            cx.stop_propagation();
            self.open_submenu(kind, true, window, cx);
            return;
        }
        let answer = popover::answer_of(&mut open.sheet, event);
        // A submenu the pointer opened goes once the keys leave its row.
        let kept = open.sub.as_ref().is_some_and(|sub| {
            open.sheet
                .shown_focus()
                .is_some_and(|row| row.id == sub.kind.row())
        });
        if !kept {
            open.sub = None;
        }
        cx.stop_propagation();
        cx.notify();
        self.answer_popover(answer, window, cx);
    }

    /// A press on a row of the popover: choose it, or follow it.
    pub(super) fn click_popover_row(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.composer.open.as_mut() else {
            return;
        };
        open.sheet.focus_on(id);
        let answer = open.sheet.enter();
        self.answer_popover(answer, window, cx);
    }

    /// Carry out what the popover answered.
    pub(super) fn answer_popover(
        &mut self,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(which) = self.composer.open_kind() else {
            return;
        };
        match answer {
            Answer::None => {}
            Answer::Close => self.close_popover(window, cx),
            // A provider that lists no model links to its form in Settings; the
            // corner link goes to the list.
            Answer::Follow(id) => {
                self.close_popover(window, cx);
                settings::open(
                    settings::Show {
                        section: Some(crate::nav_sections::NavSection::Providers),
                        place: tray_popovers::provider_of(&id).map_or(
                            settings::SettingsTarget::Top,
                            settings::SettingsTarget::Provider,
                        ),
                    },
                    cx,
                );
            }
            // A provider chosen opens the Model popover on its models, with
            // the fetches the provider menu started.
            Answer::Choose { id } if which == TrayFact::Provider => {
                let lists = self
                    .composer
                    .open
                    .take()
                    .map(|open| open.lists)
                    .unwrap_or_default();
                match tray_popovers::provider_of(&id) {
                    Some(provider) => {
                        self.open_popover_on(TrayFact::Model, Some(provider), lists, window, cx);
                    }
                    None => self.composer_takes_keyboard(window, cx),
                }
            }
            // Skills and Plugins open their submenu beside them, with the
            // keyboard; the Add menu stays.
            Answer::Choose { id } if which == TrayFact::Add && Submenu::of_row(&id).is_some() => {
                if let Some(kind) = Submenu::of_row(&id) {
                    self.open_submenu(kind, true, window, cx);
                }
            }
            Answer::Choose { id } if which == TrayFact::Add => {
                self.close_popover(window, cx);
                self.add_chosen(&id, window, cx);
            }
            Answer::Choose { id } if which == TrayFact::Workspace => {
                self.close_popover(window, cx);
                self.workspace_chosen(&id, window, cx);
            }
            Answer::Choose { id } => {
                self.close_popover(window, cx);
                match which {
                    TrayFact::Mode => {
                        if let Some(mode) = Mode::parse(&id) {
                            self.set_mode(mode, cx);
                        }
                    }
                    TrayFact::Profile => {
                        if let Some(profile) = Profile::parse(&id) {
                            self.set_profile(profile, cx);
                        }
                    }
                    TrayFact::Effort => match id.strip_prefix(agent::choices::THINKING_ID) {
                        Some(state) => self.set_thinking(state.to_string(), cx),
                        None => self.set_effort(id, cx),
                    },
                    TrayFact::Model => {
                        if let Some(model) = tray_popovers::model_of(&id) {
                            self.set_model(model, cx);
                        }
                    }
                    TrayFact::Clear => {
                        if id == tray_popovers::CLEAR {
                            self.clear_now(cx);
                        }
                    }
                    // Facts to read; the Add menu is answered above.
                    TrayFact::Status | TrayFact::Provider | TrayFact::Add | TrayFact::Workspace => {
                    }
                }
            }
        }
    }

    // -- what a choice does ---------------------------------------------

    /// The permission mode: this session takes it at once, and it is saved as
    /// the default, so a new session starts in it. A choice that works says
    /// nothing: the tray's fact moving is the answer.
    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.change_setting(capability_permission::MODE_SETTING, mode.as_str(), cx);
        self.save_default(move |cfg| cfg.set_permission_mode(mode.as_str()), cx);
    }

    /// The profile: this session takes it, and it is saved as the default.
    pub fn set_profile(&mut self, profile: Profile, cx: &mut Context<Self>) {
        self.change_setting(agent::PROFILE_SETTING, profile.as_str(), cx);
        self.save_default(move |cfg| cfg.set_profile(profile), cx);
    }

    /// The effort for the model's provider: this session takes it, and it is
    /// saved as that provider's default.
    fn set_effort(&mut self, level: String, cx: &mut Context<Self>) {
        let Some(provider) = self.facts.model_ref().map(|model| model.provider.clone()) else {
            return;
        };
        self.change_setting(agent::EFFORT_SETTING, &level, cx);
        self.save_default(move |cfg| cfg.set_effort(&provider, &level), cx);
    }

    /// Thinking `on` or `off` for the model's provider: this session takes
    /// it, and it is saved as that provider's default.
    fn set_thinking(&mut self, state: String, cx: &mut Context<Self>) {
        let Some(provider) = self.facts.model_ref().map(|model| model.provider.clone()) else {
            return;
        };
        self.change_setting(agent::THINKING_SETTING, &state, cx);
        self.save_default(move |cfg| cfg.set_thinking(&provider, &state), cx);
    }

    /// Change the session's live setting `name` to `value`: the tray shows it
    /// at once, and the agent applies it from the next request (the next tool
    /// call for the mode), mid-turn included. A refusal puts the old value
    /// back and says why.
    fn change_setting(&mut self, name: &'static str, value: &str, cx: &mut Context<Self>) {
        let previous = self.facts.chosen_value(name);
        self.facts.setting_changed(name, value);
        cx.notify();
        let Some(link) = self.link.clone() else {
            return;
        };
        let session = self.session(&link, cx);
        let op_tx = link.op_tx.clone();
        let value = value.to_string();
        cx.spawn(async move |this, cx| {
            let outcome: Result<String, ChangeError<SessionSettingError>> = async {
                let session_id = session.await.map_err(ChangeError::Session)?;
                link.bridge
                    .run(async move {
                        let (reply, answer) = tokio::sync::oneshot::channel();
                        op_tx
                            .send(AgentOp::SetSessionSetting {
                                session_id,
                                name: name.to_string(),
                                value,
                                reply,
                            })
                            .await
                            .map_err(|_| ChangeError::NotRunning)?;
                        answer
                            .await
                            .map_err(|_| ChangeError::NoAnswer)?
                            .map_err(ChangeError::Op)
                    })
                    .await
                    .map_err(ChangeError::Bridge)?
            }
            .await;
            let _ = this.update(cx, |session_view, cx| match outcome {
                Ok(canonical) => {
                    session_view.facts.setting_changed(name, &canonical);
                    cx.notify();
                }
                Err(why) => session_view.setting_refused(name, previous, why.to_string(), cx),
            });
        })
        .detach();
    }

    fn setting_refused(
        &mut self,
        name: &str,
        previous: Option<String>,
        why: String,
        cx: &mut Context<Self>,
    ) {
        self.facts.restore_value(name, previous);
        self.say(format!("{why}; the setting is unchanged."), cx);
    }

    /// Make a change the default: the user's config file is written (off this
    /// thread) and every running agent is handed the new config, each its own
    /// folder's (`Saver::config_in`), so a new session in any of them starts
    /// with it. A session that chose its own value keeps it.
    pub(in crate::views) fn save_default(
        &mut self,
        change: impl Fn(&mut agent::Config) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link.clone() else {
            self.facts.change_config(|cfg| change(cfg));
            return;
        };
        let started_in = link.saver.change(change);
        let config = link
            .saver
            .agent(&link.op_tx)
            .map_or(started_in, |own| link.saver.config_in(&own.folder));
        self.facts.set_config(config.clone());
        let others: Vec<_> = link
            .saver
            .other_agents(&link.op_tx)
            .into_iter()
            .map(|other| {
                let cfg = link.saver.config_in(&other.folder);
                (other, cfg)
            })
            .collect();
        let op_tx = link.op_tx.clone();
        let session_id = self.current.clone().unwrap_or_default();
        let saver = link.saver.clone();
        let written = link.bridge.run(async move {
            let _ = op_tx
                .send(AgentOp::RefreshConfig {
                    cfg: config,
                    session_id,
                })
                .await;
            for (other, cfg) in others {
                let _ = other
                    .op_tx
                    .send(AgentOp::RefreshConfig {
                        cfg,
                        session_id: other.session,
                    })
                    .await;
            }
            tokio::task::spawn_blocking(move || saver.flush())
                .await
                .map_err(crate::settings::SaveError::from)?
                .map_err(crate::settings::SaveError::from)
        });
        cx.spawn(async move |this, cx| {
            let outcome = written.await;
            let failure = match outcome {
                Ok(Ok(())) => return,
                Ok(Err(why)) => why.to_string(),
                Err(failed) => failed.to_string(),
            };
            let _ = this.update(cx, |session_view, cx| {
                session_view.say(format!("Could not save the default: {failure}"), cx);
            });
        })
        .detach();
    }

    /// Swap the agent to `model` (the next request is made against it) and
    /// make it the default, so a new session starts on it. The tray follows
    /// when the agent confirms.
    pub fn set_model(&mut self, model: agent::ModelRef, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            self.facts.set_model(model.clone());
            self.facts
                .change_config(|cfg| cfg.model = Some(model.clone()));
            cx.notify();
            return;
        };
        let session_id = self.current.clone().unwrap_or_default();
        let config = link.saver.config();
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run({
            let model = model.clone();
            async move {
                let (reply, answer) = tokio::sync::oneshot::channel();
                op_tx
                    .send(AgentOp::SetModel {
                        model,
                        cfg: Some(config),
                        session_id,
                        reply,
                    })
                    .await
                    .map_err(|_| ChangeError::NotRunning)?;
                answer
                    .await
                    .map_err(|_| ChangeError::NoAnswer)?
                    .map_err(ChangeError::<RebuildError>::Op)
            }
        });
        cx.spawn(async move |this, cx| {
            let outcome = asked.await;
            let _ = this.update(cx, |session_view, cx| match outcome {
                Ok(Ok(resolved)) => {
                    let adopted = resolved.unwrap_or(model);
                    session_view.facts.set_model(adopted.clone());
                    session_view.check_provider(cx);
                    session_view.save_default(move |cfg| cfg.model = Some(adopted.clone()), cx);
                    cx.notify();
                }
                Ok(Err(why)) => session_view.say(format!("Model change: {why}"), cx),
                Err(failed) => session_view.say(format!("Model change: {failed}"), cx),
            });
        })
        .detach();
    }
}

/// How a look is drawn in the input (`agent::typed::Look`): the TUI's colours
/// as this theme's tokens.
fn look_style(look: Look, tokens: &Tokens) -> Option<HighlightStyle> {
    let coloured = |color| HighlightStyle {
        color: Some(color),
        ..HighlightStyle::default()
    };
    let bold = |color| HighlightStyle {
        font_weight: Some(STRONG),
        ..coloured(color)
    };
    match look {
        Look::Plain => None,
        Look::Verb => Some(bold(tokens.accent)),
        Look::Shell => Some(coloured(tokens.err)),
        Look::ShellWord => Some(bold(tokens.err)),
        Look::Path => Some(coloured(tokens.tag_path)),
        Look::ImageChip => Some(coloured(tokens.chip_image)),
        Look::PasteChip => Some(coloured(tokens.chip_paste)),
    }
}

/// The `@` mention of a dropped file: relative to the workspace when it is
/// inside it, whole otherwise; a folder ends in `/`, as the file dialog
/// writes one, and the agent reads it as its listing.
fn mention_of(path: &Path, workspace: &Path) -> String {
    let shown = path.strip_prefix(workspace).unwrap_or(path).display();
    if path.is_dir() {
        agent::file_picker::mention(&format!("{shown}/"))
    } else {
        agent::file_picker::mention(&shown.to_string())
    }
}

/// Whether a file's name says it is an image the model takes.
fn is_image_name(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            agent::capabilities_core::attach::IMAGE_EXTS.contains(&ext.to_lowercase().as_str())
        })
}

/// The rows the text takes, estimated from its width: each line wraps every
/// `columns` characters (Geist Mono's advance is 0.6 em).
fn rows_for(text: &str, columns: usize) -> usize {
    let columns = columns.max(1);
    let rows: usize = if text.is_empty() {
        1
    } else {
        text.split('\n')
            .map(|line| line.chars().count().div_ceil(columns).max(1))
            .sum()
    };
    rows.clamp(1, MAX_ROWS)
}

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(super) fn render(
    session_view: &mut SessionView,
    window: &mut Window,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let tokens = *tokens(cx);
    // A theme switch repaints the colours the text was given.
    if session_view.composer.dark != tokens.dark {
        session_view.restyle(cx);
    }
    let focused = session_view
        .composer
        .editor
        .read(cx)
        .focus_handle(cx)
        .is_focused(window);
    // A revert or a commit from the review pane that waits on a question has
    // no turn to stop, and Stop is what cancels it.
    let pane_waits = session_view.pane_run_waits();
    let running = session_view.conversation.running() || pane_waits || session_view.shell_running();
    let waiting = session_view.conversation.waiting.is_some();
    sync_editor(session_view, waiting, window, cx);
    // The caret may have moved without the text changing.
    session_view.slash_follow_caret(cx);
    session_view.files_follow(cx);

    let text = session_view.composer.text(cx);
    // The column the box is in.
    let column = session_view.column_width(window.viewport_size().width.as_f32());
    // The box is held to the measure, in the welcome and under the transcript.
    let column = column.min(column::MEASURE + 2. * COLUMN_MARGIN);
    let columns = ((column - CHROME) / char_width(tokens.size)) as usize;
    let height = rows_for(&text, columns) as f32 * row(tokens.size) + 2. + 2. * EDITOR_PAD.1;
    let images: Vec<Attached> = session_view
        .composer
        .held
        .images_in(&text)
        .into_iter()
        .cloned()
        .collect();
    let pastes = session_view.composer.held.pastes_in(&text);
    let bounds = session_view.composer.fact_bounds.clone();

    column::centred(
        v_flex().px(px(COLUMN_MARGIN)).pb(px(16.)).pt(px(4.)).child(
            v_flex()
                .id("composer")
                .test_support()
                .relative()
                // Where the box is drawn: the Add menu opens over it.
                .child(
                    gpui_kit::canvas(
                        move |drawn, _, _| {
                            bounds.borrow_mut().insert(add_menu::COMPOSER_BOX, drawn);
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .bg(tokens.surface)
                .rounded(px(10.))
                .border_1()
                // The one box that has the keyboard draws its border in `hint`.
                .border_color(if focused || session_view.composer.open.is_some() {
                    tokens.hint
                } else {
                    tokens.line
                })
                .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(tokens.hint))
                .on_drop(
                    cx.listener(|session_view, paths: &ExternalPaths, window, cx| {
                        session_view.attach_paths(paths.paths(), window, cx);
                    }),
                )
                .when(!images.is_empty() || !pastes.is_empty(), |element| {
                    element.child(attachments(&images, &pastes, &tokens, cx))
                })
                .child(
                    h_flex()
                        .items_end()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(10.))
                        .child(add_menu::button(session_view, &tokens, cx))
                        .child(
                            div()
                                // The composer's key context (Help's Composer keys).
                                .key_context(COMPOSER)
                                .flex_1()
                                .min_w_0()
                                .slot(TextRole::Body, &tokens)
                                .mx(px(-EDITOR_PAD.0))
                                .my(px(-EDITOR_PAD.1))
                                // The keys the composer owns, ahead of the editor's.
                                // `enter` sends: stopped here, so the editor never takes it for a
                                // newline; `shift+enter` is the editor's own.
                                .capture_action(cx.listener(
                                    |session_view, action: &Enter, window, cx| {
                                        if session_view.slash_open()
                                            && !action.shift
                                            && !action.secondary
                                        {
                                            session_view.slash_pick(None, window, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if session_view.files_open()
                                            && !action.shift
                                            && !action.secondary
                                        {
                                            session_view.files_pick(true, window, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        // `shift+enter` and `⌘⏎` are the editor's own.
                                        if !action.shift && !action.secondary {
                                            session_view.send(window, cx);
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .capture_action(cx.listener(
                                    |session_view, _: &Paste, window, cx| {
                                        if session_view.paste(window, cx) {
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .capture_action(cx.listener(
                                    |session_view, _: &Escape, window, cx| {
                                        if session_view.slash_open() {
                                            session_view.close_slash(cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if session_view.files_open() {
                                            session_view.close_files(cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if session_view.escape(window, cx) {
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .capture_action(cx.listener(
                                    |session_view, _: &MoveUp, window, cx| {
                                        if session_view.slash_open() {
                                            session_view.slash_move(true, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if session_view.files_open() {
                                            session_view.files_move(-1, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if session_view.walk_history(true, window, cx) {
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .capture_action(cx.listener(
                                    |session_view, _: &MoveDown, window, cx| {
                                        if session_view.slash_open() {
                                            session_view.slash_move(false, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if session_view.files_open() {
                                            session_view.files_move(1, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if session_view.walk_history(false, window, cx) {
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .capture_action(cx.listener(
                                    |session_view, _: &OutdentInline, _, cx| {
                                        session_view.cycle_mode(cx);
                                        cx.stop_propagation();
                                    },
                                ))
                                .capture_action(cx.listener(
                                    |session_view, _: &IndentInline, window, cx| {
                                        if session_view.slash_open() {
                                            session_view.slash_pick(None, window, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if session_view.files_open() {
                                            session_view.files_pick(false, window, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        // `tab` indents nothing in a message: in an
                                        // empty session it goes to the chips.
                                        session_view.enter_starters(window, cx);
                                        cx.stop_propagation();
                                    },
                                ))
                                .child(
                                    Editor::new(&session_view.composer.editor)
                                        // The editor sets the code face for source; what you type is
                                        // prose, in the body slot (§9.1).
                                        .sans(TextRole::Body, &tokens, sans(cx))
                                        .appearance(false)
                                        .bordered(false)
                                        .disabled(waiting)
                                        .h(px(height))
                                        .aria_label("Message"),
                                ),
                        )
                        .child(send_button(&tokens, running, waiting && !pane_waits, cx)),
                )
                .child(div().h(px(1.)).bg(tokens.line))
                .child(tray::render(session_view, window, cx)),
        ),
    )
}

/// A question says why the text is disabled (the `Editor` element is given the
/// disabled state itself, so nothing writes it per frame); the placeholder
/// otherwise invites. Changed only when it differs, so a frame does not redraw
/// itself.
fn sync_editor(
    session_view: &mut SessionView,
    waiting: bool,
    window: &mut Window,
    cx: &mut Context<SessionView>,
) {
    let editor = session_view.composer.editor.clone();
    let placeholder = editor.read(cx).presentation().placeholder().clone();
    let wanted: SharedString = if waiting {
        "Answer the question above to continue".into()
    } else {
        "Ask Lulu anything, or drop files here".into()
    };
    if placeholder != wanted {
        editor.update(cx, |state, cx| state.set_placeholder(wanted, window, cx));
    }
}

/// The row above the text: a thumbnail for each image and a card for each
/// long paste, each with a remove (§9.1).
fn attachments(
    images: &[Attached],
    pastes: &[HeldPaste],
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let card = |id: SharedString| {
        h_flex()
            .id(id)
            .test_support()
            .gap(px(8.))
            .pr(px(8.))
            .pl(px(4.))
            .py(px(4.))
            .items_center()
            .border_1()
            .border_color(tokens.line)
            .rounded(px(4.))
            .bg(tokens.bg)
            .slot(TextRole::Meta, tokens)
            .text_color(tokens.muted)
    };
    let remove = |chip: String, cx: &mut Context<SessionView>| {
        div()
            .id(SharedString::from(format!("remove-{chip}")))
            .test_support()
            .ml(px(4.))
            .cursor_pointer()
            .text_color(tokens.hint)
            .hover(|style| style.text_color(tokens.text))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Remove").build(window, cx)
            })
            // The card opens the image on a press; a press here only removes.
            .on_click(cx.listener(move |session_view, _, window, cx| {
                session_view.remove_chip(&chip, window, cx);
                cx.stop_propagation();
            }))
            .child(Chrome::Remove.icon())
    };
    let mut cards: Vec<gpui_kit::AnyElement> = Vec::new();
    for attached in images {
        let chip = attached.chip();
        let opened = attached.clone();
        cards.push(
            card(SharedString::from(format!("attached-{}", attached.id)))
                .cursor_pointer()
                .hover(|style| style.border_color(tokens.hint))
                .aria_label("Open image")
                .on_click(cx.listener(move |session_view, _, window, cx| {
                    session_view.open_lightbox(&opened, window, cx);
                }))
                .child(
                    img(attached.thumbnail.clone())
                        .w(px(40.))
                        .h(px(28.))
                        .rounded(px(3.))
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    v_flex()
                        .child(div().text_color(tokens.chip_image).child(chip.clone()))
                        .child(
                            div()
                                .slot(TextRole::Meta, tokens)
                                .text_color(tokens.hint)
                                .child(format!(
                                    "{} · {}",
                                    attached.name,
                                    composer_draft::size_words(attached.bytes)
                                )),
                        ),
                )
                .child(remove(chip, cx))
                .into_any_element(),
        );
    }
    for paste in pastes {
        cards.push(
            card(SharedString::from(format!("pasted-{}", paste.id)))
                .child(
                    div()
                        .w(px(40.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .bg(tokens.accent_soft)
                        .text_color(tokens.chip_paste)
                        .child(Chrome::File.icon()),
                )
                .child(
                    v_flex()
                        .child(
                            div()
                                .text_color(tokens.chip_paste)
                                .child(format!("Pasted text #{}", paste.id)),
                        )
                        .child(
                            div()
                                .slot(TextRole::Meta, tokens)
                                .text_color(tokens.hint)
                                .child(format!("{} · {}", paste.size, paste.first_line)),
                        ),
                )
                .child(remove(paste.chip.clone(), cx))
                .into_any_element(),
        );
    }
    h_flex()
        .id("attachments")
        .test_support()
        .gap(px(10.))
        .flex_wrap()
        .px(px(10.))
        .pt(px(10.))
        .children(cards)
}

/// The round `accent` send button with an up arrow; a square Stop while a
/// turn runs; grey under a question (§5).
fn send_button(
    tokens: &Tokens,
    running: bool,
    waiting: bool,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let (chrome, role, label) = icons::send_look(running, waiting);
    let fill = tokens.of(role);
    div()
        .id("send")
        .test_support()
        .flex_none()
        .size(px(30.))
        .rounded_full()
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .child(chrome.painted(tokens.bg))
        // Under a question the button is grey and does nothing: the question
        // is answered on its card, and Stop is not how it ends.
        .when(!waiting, |button| {
            button
                .cursor_pointer()
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
                })
                .on_click(cx.listener(move |session_view, _, window, cx| {
                    if running {
                        // The ladder's order (`esc`): a command going stops
                        // before the turn does.
                        if !session_view.stop_shell(cx) {
                            session_view.stop(cx);
                        }
                    } else {
                        session_view.send(window, cx);
                    }
                }))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_takes_one_to_eight_rows_by_its_lines_and_how_they_wrap() {
        assert_eq!(rows_for("", 80), 1);
        assert_eq!(rows_for("short", 80), 1);
        assert_eq!(rows_for("a\nb\nc", 80), 3);
        assert_eq!(rows_for(&"x".repeat(161), 80), 3, "a long line wraps");
        assert_eq!(
            rows_for(&"line\n".repeat(30), 80),
            8,
            "never more than eight"
        );
        assert_eq!(rows_for("a\n", 80), 2, "the empty last line is a row");
    }

    #[test]
    fn a_dropped_file_is_mentioned_from_the_workspace() {
        let workspace = Path::new("/work/lulu");
        assert_eq!(
            mention_of(Path::new("/work/lulu/src/main.rs"), workspace),
            "@src/main.rs"
        );
        assert_eq!(
            mention_of(Path::new("/elsewhere/notes.md"), workspace),
            "@/elsewhere/notes.md"
        );
    }

    #[test]
    fn a_folder_is_mentioned_with_its_slash() {
        let workspace = tempfile::tempdir().unwrap();
        let docs = workspace.path().join("design docs");
        std::fs::create_dir(&docs).unwrap();
        assert_eq!(mention_of(&docs, workspace.path()), "@design\\ docs/");
    }

    #[test]
    fn only_an_image_name_is_an_image() {
        assert!(is_image_name(Path::new("a/shot.PNG")));
        assert!(is_image_name(Path::new("shot.webp")));
        assert!(!is_image_name(Path::new("notes.txt")));
        assert!(!is_image_name(Path::new("png")));
    }
}
