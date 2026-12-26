//! The keymap: every key the TUI answers to, bound to a
//! semantic [`Action`] in a [`Context`], and the one renderer that turns a
//! context's bindings into its hint row and [`Keymap::slot`] picks
//! the one key the status row offers. Key handlers resolve keys
//! through a [`Keymap`] and hints are drawn from the same value, so a hint
//! never shows a key its screen ignores; every key the input accepts is on
//! the keys sheet (`panels/keys.rs`), and a sheet, the file picker, a
//! question and a card show every key they accept on their own keys row.
//!
//! Two kinds of key are accepted without a hint: typing into a text field
//! ([`Typing`]), and the app keys screens share (quit, stop, clear the
//! screen, the palette; the detail view in the file picker), which the
//! hint rows leave out; the keys sheet lists them. The input shows
//! `ctrl+o expand` instead, while there is a step to open.

use crossterm::event::KeyEvent;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::theme::theme;

mod hints;
mod key;

pub(crate) use hints::{hint_line, hint_pair, hint_spans};
pub(crate) use key::{
    edit_of, sheet_caret_words, with_caps_lock, Action, Binding, Context, Key, Typing, CARET_KEYS,
};

const MOVE_KEYS: &[Key] = &[Key::UP, Key::DOWN];
/// `ctrl+c` on an input with text: clear it. On an empty input it is
/// the app key, [`INTERRUPT`].
const CLEAR_KEYS: &[Key] = &[Key::ctrl('c')];
/// The same, where `esc` clears too: an idle input (the esc ladder's last step).
const CLEAR_KEYS_WITH_ESC: &[Key] = &[Key::ESC_TWICE, Key::ctrl('c')];
const QUIT: Binding = Binding::new(&[Key::ctrl('q')], Action::Quit);
const INTERRUPT: Binding = Binding::new(&[Key::ctrl('c')], Action::Interrupt);
/// `ctrl+k`, the palette, from the input and the file picker
/// it opens over.
const PALETTE: Binding = Binding::new(const { &[Key::ctrl('k')] }, Action::Palette);
/// `ctrl+o expand`, the detail view of the last step: in the
/// status row's slot while there is a step to open, an app key of the file
/// picker. A diff's fold row names it and `/expand` shows it.
pub(crate) const DETAIL: Binding = Binding::new(const { &[Key::ctrl('o')] }, Action::Detail);
/// `? keys`, the keys sheet, on an empty input. `/keys` names it as
/// its shortcut.
pub(crate) const KEYS_SHEET: Binding = Binding::new(const { &[Key::char('?')] }, Action::Keys);
/// `ctrl+l`, clear the screen and nothing else.
const CLEAR_SCREEN: Binding = Binding::new(const { &[Key::ctrl('l')] }, Action::ClearScreen);

/// App keys where the input has the keyboard. `ctrl+o` is not one: the
/// input shows it, and only while there is a step to open.
const INPUT_APP_KEYS: &[Binding] = &[QUIT, INTERRUPT, PALETTE, CLEAR_SCREEN];
/// App keys where the file picker has the keyboard.
const FILE_PICKER_APP_KEYS: &[Binding] = &[QUIT, INTERRUPT, PALETTE, CLEAR_SCREEN, DETAIL];
/// App keys where a sheet, a question or the detail view has the keyboard:
/// `ctrl+c` means what it means everywhere: stop the running turn.
const OVERLAY_APP_KEYS: &[Binding] = &[QUIT, INTERRUPT];

/// What the input box looks like when a key arrives, for [`Keymap::input`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct InputState {
    /// A turn is running.
    pub(crate) running: bool,
    /// The input holds no text and no attachment.
    pub(crate) empty: bool,
    /// The slash-command list is open inside the input box.
    pub(crate) commands_open: bool,
    /// There is prompt history to walk.
    pub(crate) history: bool,
    /// An aside card is on screen.
    pub(crate) aside: bool,
    /// The aside card shows an answer, which `enter` can keep.
    pub(crate) answered: bool,
    /// The shell card asks to save `!cmd` runs or leave them out.
    pub(crate) shell: bool,
    /// A `!cmd` run is going, which `esc` stops before it stops the turn.
    pub(crate) command: bool,
    /// The last turn ended on a problem `enter` answers.
    pub(crate) redo: Option<Redo>,
    /// The conversation has a step `ctrl+o` opens in the detail view.
    pub(crate) step: bool,
}

impl InputState {
    /// Every state the input can be in: each combination of its facts, with
    /// each redo.
    pub(crate) fn every() -> Vec<Self> {
        (0..=511_u16)
            .flat_map(|bits| {
                std::iter::once(None)
                    .chain(Redo::ALL.map(Some))
                    .map(move |redo| Self {
                        running: bits & 1 != 0,
                        empty: bits & 2 != 0,
                        commands_open: bits & 4 != 0,
                        history: bits & 8 != 0,
                        aside: bits & 32 != 0,
                        answered: bits & 64 != 0,
                        shell: bits & 128 != 0,
                        command: bits & 256 != 0,
                        redo,
                        step: bits & 16 != 0,
                    })
            })
            .collect()
    }
}

/// What `enter` on an empty input does after a turn ended on a problem
/// state: its keys row offers it, and the input's hint row too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Redo {
    /// The turn stopped before finishing: send a message that resumes it.
    Resume,
    /// The turn failed: run its question again (`/retry`).
    TryAgain,
}

impl From<agent::turn::Redo> for Redo {
    fn from(redo: agent::turn::Redo) -> Self {
        match redo {
            agent::turn::Redo::Resume => Self::Resume,
            agent::turn::Redo::TryAgain => Self::TryAgain,
        }
    }
}

impl From<Redo> for agent::turn::Redo {
    fn from(redo: Redo) -> Self {
        match redo {
            Redo::Resume => Self::Resume,
            Redo::TryAgain => Self::TryAgain,
        }
    }
}

impl Redo {
    pub(crate) const ALL: [Self; 2] = [Self::Resume, Self::TryAgain];

    /// `enter` bound to this redo.
    pub(crate) const fn binding(self) -> Binding {
        Binding::new(
            &[Key::ENTER],
            match self {
                Self::Resume => Action::Resume,
                Self::TryAgain => Action::TryAgain,
            },
        )
    }
}

/// The bindings of one context in one state: what the keyboard does now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Keymap {
    context: Context,
    bindings: Vec<Binding>,
    /// Keys shown next to their row rather than on the hint row: an
    /// approval's letters (`y`, `a`, `n`).
    choices: Vec<Binding>,
    typing: Typing,
    app_keys: &'static [Binding],
}

impl Keymap {
    /// The input box. `esc` is bound only when the esc ladder gives it
    /// something to do here: close the command list, stop the turn, or clear
    /// the text on a second press. `ctrl+c` clears the text whenever there is
    /// some, and stops the turn (or quits) only on an empty input.
    /// `ctrl+o expand` is bound only while there is a step to open, shown
    /// after `ctrl+k everything` (where that is shown) and before the
    /// history and `shift+tab mode`.
    pub(crate) fn input(state: InputState) -> Self {
        let mut bindings = Vec::new();
        let expand = state.step.then_some(DETAIL);
        let esc = if state.commands_open {
            bindings.extend([
                Binding::new(MOVE_KEYS, Action::Move),
                Binding::new(&[Key::ENTER], Action::RunCommand),
                Binding::new(&[Key::TAB], Action::Complete),
            ]);
            bindings.extend(expand);
            Some(Action::Close)
        } else {
            if state.empty {
                // One meaning for `enter` on an empty input: the answer on
                // screen is kept before a problem state is answered.
                match agent::ladder::enter(agent::ladder::Enter {
                    shell: state.shell,
                    answered: state.answered,
                    running: state.running,
                    redo: state.redo.map(Into::into),
                }) {
                    agent::ladder::EnterAction::SaveRun => {
                        bindings.push(Binding::new(&[Key::ENTER], Action::SaveRun));
                    }
                    agent::ladder::EnterAction::KeepAnswer => {
                        bindings.push(Binding::new(&[Key::ENTER], Action::KeepAnswer));
                    }
                    agent::ladder::EnterAction::Redo(redo) => {
                        bindings.push(Redo::from(redo).binding());
                    }
                    agent::ladder::EnterAction::Nothing => {}
                }
                bindings.extend([
                    Binding::new(const { &[Key::char('/')] }, Action::Commands),
                    Binding::new(const { &[Key::char('@')] }, Action::Files),
                    Binding::new(const { &[Key::char('!')] }, Action::Shell),
                    KEYS_SHEET,
                    // Shown where the welcome mockup shows it; an app key
                    // in every other state of the input.
                    PALETTE,
                ]);
            } else {
                let send = if state.running {
                    Action::Queue
                } else {
                    Action::Send
                };
                bindings.extend([
                    Binding::new(&[Key::ENTER], send),
                    Binding::new(&[Key::SHIFT_ENTER], Action::NewLine),
                ]);
            }
            bindings.extend(expand);
            if state.history {
                bindings.push(Binding::new(MOVE_KEYS, Action::History));
            }
            // The ladder's order: the shell card, then the aside card,
            // close before a `!cmd` stops, the command stops before the turn
            // does, and the turn stops before the text clears.
            if state.shell {
                Some(Action::Skip)
            } else if state.aside {
                Some(Action::Dismiss)
            } else if state.command || state.running {
                Some(Action::Stop)
            } else {
                (!state.empty).then_some(Action::ClearInput)
            }
        };
        bindings.push(Binding::new(&[Key::SHIFT_TAB], Action::CycleMode));
        // `ctrl+c clear` with the way out last; `esc esc` joins it where
        // `esc` clears too.
        match esc {
            Some(Action::ClearInput) => {
                bindings.push(Binding::new(CLEAR_KEYS_WITH_ESC, Action::ClearInput));
            }
            esc => {
                if !state.empty {
                    bindings.push(Binding::new(CLEAR_KEYS, Action::ClearInput));
                }
                if let Some(action) = esc {
                    bindings.push(Binding::new(&[Key::ESC], action));
                }
            }
        }
        Self {
            context: Context::Input,
            bindings,
            choices: Vec::new(),
            typing: Typing::Input,
            app_keys: INPUT_APP_KEYS,
        }
    }

    /// The `@` file picker. Typing goes on narrowing the list.
    pub(crate) fn file_picker() -> Self {
        Self {
            context: Context::FilePicker,
            bindings: vec![
                Binding::new(MOVE_KEYS, Action::Move),
                Binding::new(&[Key::TAB], Action::Insert),
                Binding::new(&[Key::ENTER], Action::InsertAndType),
                // The input under it always holds text: at least the `@`.
                Binding::new(CLEAR_KEYS, Action::ClearInput),
                Binding::new(&[Key::ESC], Action::Close),
            ],
            choices: Vec::new(),
            typing: Typing::Input,
            app_keys: FILE_PICKER_APP_KEYS,
        }
    }

    /// An approval: `↑↓` and `enter` choose, and each choice's
    /// letter, shown on its row, picks it (`a` only when the session choice
    /// is offered). `esc` answers with the safe choice, deny, unless the esc
    /// ladder has something to close first (`esc` is then that step).
    pub(crate) fn approval(esc: Action, for_session: bool) -> Self {
        let mut choices = vec![Binding::new(const { &[Key::char('y')] }, Action::Allow)];
        if for_session {
            choices.push(Binding::new(
                const { &[Key::char('a')] },
                Action::AllowForSession,
            ));
        }
        choices.push(Binding::new(const { &[Key::char('n')] }, Action::Deny));
        Self {
            context: Context::Question,
            bindings: vec![
                Binding::new(MOVE_KEYS, Action::Move),
                Binding::new(&[Key::ENTER], Action::Answer),
                Binding::new(&[Key::ESC], esc),
            ],
            choices,
            typing: Typing::Off,
            app_keys: OVERLAY_APP_KEYS,
        }
    }

    /// A confirmation before a destructive action: `enter delete ·
    /// esc keep`, `esc` the safe choice unless the ladder closes something
    /// first.
    pub(crate) fn confirmation(esc: Action) -> Self {
        Self {
            context: Context::Question,
            bindings: vec![
                Binding::new(&[Key::ENTER], Action::Delete),
                Binding::new(&[Key::ESC], esc),
            ],
            choices: Vec::new(),
            typing: Typing::Off,
            app_keys: OVERLAY_APP_KEYS,
        }
    }

    /// The confirmation before a trust: `y trust · esc keep asking`, `esc`
    /// as [`Self::confirmation`] takes it. Not `enter`: the question opens on
    /// an `enter` (a typed command, a sheet's row), and one typed ahead or
    /// held must not answer it.
    pub(crate) fn trust_confirmation(esc: Action) -> Self {
        let mut keymap = Self::confirmation(esc);
        keymap.bindings[0] = Binding::new(const { &[Key::char('y')] }, Action::Trust);
        keymap
    }

    /// A sheet showing a list: `bindings` are what it answers to.
    pub(crate) fn sheet(bindings: Vec<Binding>) -> Self {
        Self {
            context: Context::Sheet,
            bindings,
            choices: Vec::new(),
            typing: Typing::Off,
            app_keys: OVERLAY_APP_KEYS,
        }
    }

    /// The same keymap with `typing` as its text field's keys.
    pub(crate) fn with_typing(mut self, typing: Typing) -> Self {
        self.typing = typing;
        self
    }

    /// The detail view. While its search field is open, typing goes
    /// into the field, `enter` goes to the next match and `esc` closes the
    /// search (the esc ladder's first step: the field being edited).
    pub(crate) fn detail(searching: bool) -> Self {
        let (bindings, typing) = if searching {
            (
                vec![
                    Binding::new(MOVE_KEYS, Action::Scroll),
                    Binding::new(&[Key::ENTER], Action::NextMatch),
                    Binding::new(const { &[Key::ctrl('u')] }, Action::ClearField),
                    Binding::new(&[Key::ESC], Action::CloseSearch),
                ],
                Typing::Input,
            )
        } else {
            (
                vec![
                    Binding::new(MOVE_KEYS, Action::Scroll),
                    Binding::new(&[Key::LEFT, Key::RIGHT], Action::Step),
                    Binding::new(const { &[Key::char('/')] }, Action::Search),
                    Binding::new(const { &[Key::char('y')] }, Action::Copy),
                    Binding::new(&[Key::ESC], Action::BackToConversation),
                ],
                Typing::Off,
            )
        };
        Self {
            context: Context::Detail,
            bindings,
            choices: Vec::new(),
            typing,
            app_keys: OVERLAY_APP_KEYS,
        }
    }

    /// The app keys this context answers to without showing them.
    pub(crate) const fn app_keys(&self) -> &'static [Binding] {
        self.app_keys
    }

    pub(crate) const fn context(&self) -> Context {
        self.context
    }

    /// The bindings its hint row shows, in order.
    pub(crate) fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// The keys shown on their rows, not on the hint row.
    pub(crate) fn choices(&self) -> &[Binding] {
        &self.choices
    }

    /// The action `event` asks for: a shown binding first, then a choice's
    /// key, then an app key.
    pub(crate) fn resolve(&self, event: KeyEvent) -> Option<Action> {
        self.bindings
            .iter()
            .chain(&self.choices)
            .chain(self.app_keys)
            .find(|binding| binding.matches(event))
            .map(|binding| binding.action)
    }

    /// Whether `event` is typing into this context's text field.
    pub(crate) fn is_typing(&self, event: KeyEvent) -> bool {
        self.resolve(event).is_none() && self.typing.accepts(event)
    }

    /// The binding `action` is shown under, if any.
    pub(crate) fn binding(&self, action: Action) -> Option<Binding> {
        self.bindings
            .iter()
            .copied()
            .find(|binding| binding.action == action)
    }

    /// The hint row at `width` cells.
    pub(crate) fn hint_line(&self, width: usize) -> Line<'static> {
        hint_line(&self.bindings, width)
    }

    /// What the status row's one hint slot says now: at most one key,
    /// read from this keymap and never one drawn twice on the screen. The
    /// first of
    ///
    /// 1. the second press an `armed` first one waits for;
    /// 2. nothing, while a list, sheet, file picker, question or the detail
    ///    view has the keyboard (they carry their own keys rows);
    /// 3. `esc stop`, for a `!cmd` going while no turn is `running` (during
    ///    one the live line shows it; a card over the input binds `esc` to
    ///    its own keys row);
    /// 4. `ctrl+o expand`, while there is a step to open;
    /// 5. `? keys`, on an empty input.
    ///
    /// Under typed text it shows `ctrl+o expand` with a step to open,
    /// `esc stop` while a `!cmd` runs between turns, and else nothing.
    pub(crate) fn slot(&self, armed: Option<Armed>, running: bool) -> Option<StatusHint> {
        if let Some(armed) = armed {
            return Some(StatusHint::Armed(armed));
        }
        // The command list is the input's keymap with its moves bound.
        if self.context != Context::Input || self.binding(Action::Move).is_some() {
            return None;
        }
        let stop = self
            .bindings
            .iter()
            .copied()
            .find(|binding| binding.keys == [Key::ESC] && binding.action == Action::Stop)
            .filter(|_| !running);
        stop.into_iter()
            .chain(
                [Action::Detail, Action::Keys]
                    .into_iter()
                    .filter_map(|action| self.binding(action)),
            )
            .next()
            .map(StatusHint::Key)
    }
}

/// The first press of a key that needs a second, still waiting for it: the
/// status row says what the second does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Armed {
    /// `ctrl+c` on an idle, empty input: a second quits.
    Quit,
    /// `esc` on an idle input with text: a second clears it.
    Clear,
}

/// What the status row's hint slot shows ([`Keymap::slot`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusHint {
    /// An armed second press, in bold `accent`, in the SDK's words
    /// (`press esc again to clear`).
    Armed(Armed),
    /// One key and its words, as a hint row shows them.
    Key(Binding),
}

impl StatusHint {
    /// The slot as the status row draws it.
    pub(crate) fn spans(self) -> Vec<Span<'static>> {
        match self {
            Self::Armed(armed) => {
                // The words are the SDK's, the app's tray says the same.
                let words = match armed {
                    Armed::Quit => agent::present::CTRL_C_AGAIN_TO_EXIT,
                    Armed::Clear => agent::present::ESC_AGAIN_TO_CLEAR,
                };
                vec![Span::styled(
                    words,
                    Style::default()
                        .fg(theme().accent)
                        .add_modifier(Modifier::BOLD),
                )]
            }
            Self::Key(binding) => hint_spans(binding).into(),
        }
    }
}

#[cfg(test)]
pub(crate) mod test_keys;
#[cfg(test)]
mod tests;
