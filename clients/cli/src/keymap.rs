//! The keymap (design spec §6): every key the TUI answers to, bound to a
//! semantic [`Action`] in a [`Context`], and the one renderer that turns a
//! context's bindings into its hint row (§9.2) and [`Keymap::slot`] picks
//! the one key the status row offers (§9.3). Key handlers resolve keys
//! through a [`Keymap`] and hints are drawn from the same value, so a hint
//! never shows a key its screen ignores; every key the input accepts is on
//! the keys sheet (`panels/keys.rs`), and a sheet, the file picker, a
//! question and a card show every key they accept on their own keys row.
//!
//! Two kinds of key are accepted without a hint: typing into a text field
//! ([`Typing`]), and the app keys screens share (quit, stop, clear the
//! screen, the palette; the detail view in the file picker), which the
//! spec's own hint rows leave out; the keys sheet lists them. The input shows
//! `ctrl+o expand` instead, while there is a step to open.

use crossterm::event::{KeyCode, KeyEvent, KeyEventState, KeyModifiers};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::theme::theme;

/// Where the keyboard is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Context {
    /// The input box, with the slash-command list under it when that is open.
    Input,
    /// An open sheet: today, one of the panels in `panels/`.
    Sheet,
    /// A question waiting on you: an approval or a confirmation.
    Question,
    /// The full-screen detail view of a step (§9.15).
    Detail,
    /// The `@` file picker.
    FilePicker,
}

impl Context {
    /// Where the keys work, as the keys sheet groups them.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Input => "Input",
            Self::Sheet => "Sheets",
            Self::Question => "Questions",
            Self::Detail => "Detail view",
            Self::FilePicker => "File picker",
        }
    }
}

/// One key: a key code and the modifiers that must be held with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    code: KeyCode,
    modifiers: KeyModifiers,
    /// The action needs a second press: the key matches each press, and
    /// its handler counts them. The label names it twice (`esc esc`).
    twice: bool,
}

/// Modifiers that must match exactly. Shift is compared only for keys that
/// are not characters: a terminal reports it for `?`, `@` or `Y`, where it is
/// part of typing the character rather than a chord.
const CHORD: KeyModifiers = KeyModifiers::CONTROL
    .union(KeyModifiers::ALT)
    .union(KeyModifiers::SUPER)
    .union(KeyModifiers::META)
    .union(KeyModifiers::HYPER);

impl Key {
    pub(crate) const UP: Self = Self::plain(KeyCode::Up);
    pub(crate) const DOWN: Self = Self::plain(KeyCode::Down);
    pub(crate) const LEFT: Self = Self::plain(KeyCode::Left);
    pub(crate) const RIGHT: Self = Self::plain(KeyCode::Right);
    pub(crate) const ENTER: Self = Self::plain(KeyCode::Enter);
    pub(crate) const SHIFT_ENTER: Self = Self::new(KeyCode::Enter, KeyModifiers::SHIFT);
    pub(crate) const ESC: Self = Self::plain(KeyCode::Esc);
    /// `esc` pressed twice: clear the input (§6.2).
    pub(crate) const ESC_TWICE: Self = Self::ESC.twice();
    pub(crate) const TAB: Self = Self::plain(KeyCode::Tab);
    pub(crate) const SHIFT_TAB: Self = Self::plain(KeyCode::BackTab);

    pub(crate) const fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self {
            code,
            modifiers,
            twice: false,
        }
    }

    /// The same key, pressed twice.
    pub(crate) const fn twice(self) -> Self {
        Self {
            twice: true,
            ..self
        }
    }

    pub(crate) const fn plain(code: KeyCode) -> Self {
        Self::new(code, KeyModifiers::NONE)
    }

    /// A character, either case (`y` also answers to `Y`).
    pub(crate) const fn char(ch: char) -> Self {
        Self::plain(KeyCode::Char(ch))
    }

    pub(crate) const fn ctrl(ch: char) -> Self {
        Self::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    /// The key as the terminal reports it.
    #[cfg(test)]
    pub(crate) const fn event(self) -> KeyEvent {
        KeyEvent::new(self.code, self.modifiers)
    }

    /// Whether `event` is this key.
    pub(crate) fn matches(self, event: KeyEvent) -> bool {
        if self.modifiers & CHORD != event.modifiers & CHORD {
            return false;
        }
        match (self.code, event.code) {
            (KeyCode::Char(ours), KeyCode::Char(theirs)) => {
                ours.to_lowercase().eq(theirs.to_lowercase())
            }
            // Terminals report shift+tab as BackTab, with or without SHIFT.
            (KeyCode::BackTab, KeyCode::BackTab) => true,
            (ours, theirs) => {
                ours == theirs
                    && self.modifiers.contains(KeyModifiers::SHIFT)
                        == event.modifiers.contains(KeyModifiers::SHIFT)
            }
        }
    }

    /// The key in the grammar's words: `↑`, `enter`, `ctrl+u`, `shift+tab`.
    pub(crate) fn label(self) -> String {
        let name = match self.code {
            KeyCode::Up => "↑".to_string(),
            KeyCode::Down => "↓".to_string(),
            KeyCode::Left => "←".to_string(),
            KeyCode::Right => "→".to_string(),
            KeyCode::Enter => "enter".to_string(),
            KeyCode::Esc => "esc".to_string(),
            KeyCode::Tab => "tab".to_string(),
            KeyCode::BackTab => "shift+tab".to_string(),
            KeyCode::Backspace => "backspace".to_string(),
            KeyCode::Delete => "delete".to_string(),
            KeyCode::Home => "home".to_string(),
            KeyCode::End => "end".to_string(),
            KeyCode::PageUp => "page up".to_string(),
            KeyCode::PageDown => "page down".to_string(),
            KeyCode::Char(' ') => "space".to_string(),
            KeyCode::Char(ch) => ch.to_string(),
            other => format!("{other:?}").to_lowercase(),
        };
        let mut label = String::new();
        for (modifier, word) in [
            (KeyModifiers::CONTROL, "ctrl+"),
            (KeyModifiers::ALT, "alt+"),
            (KeyModifiers::SUPER, "cmd+"),
            (KeyModifiers::META, "meta+"),
        ] {
            if self.modifiers.contains(modifier) {
                label.push_str(word);
            }
        }
        if self.modifiers.contains(KeyModifiers::SHIFT) {
            label.push_str("shift+");
        }
        label.push_str(&name);
        if self.twice {
            label = format!("{label} {label}");
        }
        label
    }

    const fn is_arrow(self) -> bool {
        matches!(
            self.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right
        ) && self.modifiers.is_empty()
    }
}

/// What a key does, in the words its hint shows. One variant per meaning;
/// several keys may share one (`↑` and `↓` both move).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    // ── the input ──
    Send,
    Queue,
    NewLine,
    History,
    Commands,
    Files,
    Shell,
    Keys,
    CycleMode,
    ClearInput,
    Stop,
    /// `esc` closes the aside card (§9.17).
    Dismiss,
    /// `enter` on an empty input keeps the aside's answer in the terminal
    /// (§9.17).
    KeepAnswer,
    /// `enter` on an empty input saves the shell card's runs into the
    /// conversation (§9.18).
    SaveRun,
    /// `esc` skips the shell card's runs: they stay out of the conversation
    /// (§9.18).
    Skip,
    Resume,
    TryAgain,
    // ── lists: the slash-command list, the file picker, sheets ──
    Move,
    RunCommand,
    Complete,
    Insert,
    InsertAndType,
    Close,
    Back,
    // ── questions ──
    Answer,
    Allow,
    AllowForSession,
    Deny,
    // ── sheets (today's panels) ──
    Scroll,
    Section,
    EditProvider,
    Run,
    Load,
    Delete,
    Choose,
    Toggle,
    Edit,
    SaveField,
    CancelEdit,
    ClearField,
    RevealField,
    HideField,
    Open,
    Keep,
    // ── the detail view (§9.15) ──
    Step,
    Search,
    Copy,
    BackToConversation,
    NextMatch,
    CloseSearch,
    // ── app keys, on every screen ──
    Quit,
    Interrupt,
    ClearScreen,
    Palette,
    Detail,
}

impl Action {
    /// The hint's words for this action.
    pub(crate) const fn words(self) -> &'static str {
        match self {
            Self::Send => "send",
            Self::Queue => "queue for after this turn",
            Self::NewLine => "new line",
            Self::History => "history",
            Self::Commands => "commands",
            Self::Files => "files",
            Self::Shell => "shell",
            Self::Keys => "keys",
            Self::CycleMode => "mode",
            Self::ClearInput => "clear",
            Self::Stop => "stop",
            Self::Dismiss => "dismiss",
            Self::KeepAnswer => "keep",
            Self::SaveRun => "save",
            Self::Skip => "skip",
            Self::Resume => "resume",
            Self::TryAgain => "try again",
            Self::Move => "move",
            Self::RunCommand | Self::Run => "run",
            Self::Complete => "complete",
            Self::Insert => "insert",
            Self::InsertAndType => "insert and keep typing",
            Self::Close => "close",
            Self::Back => "back",
            Self::Answer => "choose",
            Self::Allow => "allow once",
            Self::AllowForSession => "allow for this session",
            Self::Deny => "deny",
            Self::Scroll => "scroll",
            Self::Section => "section",
            Self::EditProvider => "edit provider",
            Self::Load => "load",
            Self::Delete => "delete",
            Self::Choose => "use",
            Self::Toggle => "turn on or off",
            Self::Edit => "edit",
            Self::SaveField => "save the field",
            Self::CancelEdit => "cancel the edit",
            Self::ClearField => "clear the field",
            Self::RevealField => "show",
            Self::HideField => "hide",
            Self::Open => "open",
            Self::Keep => "keep",
            Self::Step => "previous or next step",
            Self::Search => "search",
            Self::Copy => "copy",
            Self::BackToConversation => "back to the conversation",
            Self::NextMatch => "next match",
            Self::CloseSearch => "close the search",
            Self::Quit => "quit",
            Self::Interrupt => "stop, or quit when pressed twice",
            Self::ClearScreen => "clear the screen",
            Self::Detail => "expand",
            Self::Palette => "everything",
        }
    }
}

/// Keys bound to one action. The hint shows every key it lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub(crate) keys: &'static [Key],
    pub(crate) action: Action,
}

impl Binding {
    pub(crate) const fn new(keys: &'static [Key], action: Action) -> Self {
        Self { keys, action }
    }

    pub(crate) fn matches(self, event: KeyEvent) -> bool {
        self.keys.iter().any(|key| key.matches(event))
    }

    /// The keys as the hint shows them: arrows side by side (`↑↓`, `←→`),
    /// anything else after a `/` (`esc/←`).
    pub(crate) fn label(self) -> String {
        let mut label = String::new();
        let mut previous_arrow = false;
        for (at, key) in self.keys.iter().enumerate() {
            let arrow = key.is_arrow();
            if at > 0 && !(arrow && previous_arrow) {
                label.push('/');
            }
            label.push_str(&key.label());
            previous_arrow = arrow;
        }
        label
    }
}

/// Keys typed into a text field rather than bound to an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Typing {
    /// No text field has the keyboard.
    Off,
    /// A one-line field (§6.1): the input box, a sheet's filter, a sheet's
    /// field being edited and the detail view's search. Characters,
    /// backspace and delete, `←` `→` to move the caret, `ctrl+a` / `ctrl+e`
    /// for the start and end of the line.
    Input,
}

impl Typing {
    fn accepts(self, event: KeyEvent) -> bool {
        let plain = !event.modifiers.intersects(CHORD);
        let character = matches!(event.code, KeyCode::Char(_)) && plain;
        match self {
            Self::Off => false,
            Self::Input => {
                character
                    || (plain
                        && matches!(
                            event.code,
                            KeyCode::Backspace | KeyCode::Delete | KeyCode::Left | KeyCode::Right
                        )
                        && !event.modifiers.contains(KeyModifiers::SHIFT))
                    || CARET_KEYS.iter().any(|(key, _)| key.matches(event))
            }
        }
    }
}

/// The words the keys sheet gives a caret key under Sheets: in a list sheet
/// that offers `edit provider`, `ctrl+e` is that, and the filter does not take
/// it as the end of the line; a field being edited does.
pub(crate) fn sheet_caret_words(key: Key, words: &'static str) -> &'static str {
    if key == Key::ctrl('e') {
        "end of line, in a field (`edit provider` where a list offers it)"
    } else {
        words
    }
}

/// A field's caret moves (§6.1): typing keys, not actions, so no hint row
/// shows them; the keys sheet lists them under Input, Sheets and Detail.
pub(crate) const CARET_KEYS: [(Key, &str); 2] = [
    (Key::ctrl('a'), "start of line"),
    (Key::ctrl('e'), "end of line"),
];

/// The edit a typing key makes to a one-line field (§6.1): a sheet's filter
/// or field being edited, the detail view's search. The input box reads the
/// same keys itself, around its chips and history. `None` for a key that
/// edits nothing.
pub(crate) fn edit_of(key: KeyEvent) -> Option<agent::field::Edit> {
    use agent::field::Edit;
    Some(match key.code {
        KeyCode::Left => Edit::Left,
        KeyCode::Right => Edit::Right,
        KeyCode::Backspace => Edit::Backspace,
        KeyCode::Delete => Edit::Delete,
        KeyCode::Char('a') if Key::ctrl('a').matches(key) => Edit::Start,
        KeyCode::Char('e') if Key::ctrl('e').matches(key) => Edit::End,
        KeyCode::Char(ch) if !key.modifiers.intersects(CHORD) => Edit::Insert(ch),
        _ => return None,
    })
}
/// A letter typed with caps lock on, as the terminal reports it under the
/// keyboard enhancement flags: the key's own (lowercase) code, with
/// `CAPS_LOCK` in its state and no shift. The shifted code comes only with
/// shift, so the letter is uppercased here. With shift held too, the
/// shifted code is left as sent (caps and shift type a capital, as on
/// macOS).
pub(crate) fn with_caps_lock(mut event: KeyEvent) -> KeyEvent {
    if let KeyCode::Char(ch) = event.code {
        if event.state.contains(KeyEventState::CAPS_LOCK)
            && !event.modifiers.intersects(CHORD | KeyModifiers::SHIFT)
            && ch.is_lowercase()
        {
            let mut upper = ch.to_uppercase();
            if let (Some(upper), None) = (upper.next(), upper.next()) {
                event.code = KeyCode::Char(upper);
            }
        }
    }
    event
}

const MOVE_KEYS: &[Key] = &[Key::UP, Key::DOWN];
/// `ctrl+c` on an input with text: clear it (§6.1). On an empty input it is
/// the app key, [`INTERRUPT`].
const CLEAR_KEYS: &[Key] = &[Key::ctrl('c')];
/// The same, where `esc` clears too: an idle input (§6.2's last step).
const CLEAR_KEYS_WITH_ESC: &[Key] = &[Key::ESC_TWICE, Key::ctrl('c')];
const QUIT: Binding = Binding::new(&[Key::ctrl('q')], Action::Quit);
const INTERRUPT: Binding = Binding::new(&[Key::ctrl('c')], Action::Interrupt);
/// `ctrl+k`, the palette, from the input (§6.1, §9.13) and the file picker
/// it opens over.
const PALETTE: Binding = Binding::new(const { &[Key::ctrl('k')] }, Action::Palette);
/// `ctrl+o expand`, the detail view of the last step (§6.1, §9.15): on the
/// input's hint row while there is a step to open, an app key of the file
/// picker. A diff's fold row names it (§9.7) and `/expand` shows it
/// (§10).
pub(crate) const DETAIL: Binding = Binding::new(const { &[Key::ctrl('o')] }, Action::Detail);
/// `? keys`, the keys sheet, on an empty input (§6.1). `/keys` names it as
/// its shortcut (§10).
pub(crate) const KEYS_SHEET: Binding = Binding::new(const { &[Key::char('?')] }, Action::Keys);
/// `ctrl+l`, clear the screen and nothing else (§6.1).
const CLEAR_SCREEN: Binding = Binding::new(const { &[Key::ctrl('l')] }, Action::ClearScreen);

/// App keys where the input has the keyboard. `ctrl+o` is not one: the
/// input shows it, and only while there is a step to open.
const INPUT_APP_KEYS: &[Binding] = &[QUIT, INTERRUPT, PALETTE, CLEAR_SCREEN];
/// App keys where the file picker has the keyboard.
const FILE_PICKER_APP_KEYS: &[Binding] = &[QUIT, INTERRUPT, PALETTE, CLEAR_SCREEN, DETAIL];
/// App keys where a sheet, a question or the detail view has the keyboard:
/// `ctrl+c` means what it means everywhere (§6.1), stop the running turn.
const OVERLAY_APP_KEYS: &[Binding] = &[QUIT, INTERRUPT];

/// What the input box looks like when a key arrives, for [`Keymap::input`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct InputState {
    /// A turn is running.
    pub(crate) running: bool,
    /// The input holds no text and no attachment.
    pub(crate) empty: bool,
    /// The slash-command list is open under the input.
    pub(crate) commands_open: bool,
    /// There is prompt history to walk.
    pub(crate) history: bool,
    /// An aside card is on screen (§9.17).
    pub(crate) aside: bool,
    /// The aside card shows an answer, which `enter` can keep (§9.17).
    pub(crate) answered: bool,
    /// The shell card asks to save `!cmd` runs or leave them out (§9.18).
    pub(crate) shell: bool,
    /// A `!cmd` run is going, which `esc` stops before it stops the turn
    /// (§6.2, §9.18).
    pub(crate) command: bool,
    /// The last turn ended on a problem `enter` answers (§9.10).
    pub(crate) redo: Option<Redo>,
    /// The conversation has a step `ctrl+o` opens in the detail view
    /// (§9.15).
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
/// state (§9.10): its keys row offers it, and the input's hint row too.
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
    /// approval's letters (`y`, `a`, `n`, §9.11).
    choices: Vec<Binding>,
    typing: Typing,
    app_keys: &'static [Binding],
}

impl Keymap {
    /// The input box. `esc` is bound only when the esc ladder (§6.2) gives it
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
                    agent::ladder::Step::SaveRun => {
                        bindings.push(Binding::new(&[Key::ENTER], Action::SaveRun));
                    }
                    agent::ladder::Step::KeepAnswer => {
                        bindings.push(Binding::new(&[Key::ENTER], Action::KeepAnswer));
                    }
                    agent::ladder::Step::Redo(redo) => bindings.push(Redo::from(redo).binding()),
                    agent::ladder::Step::Nothing => {}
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
            // The ladder's order (§6.2): the shell card, then the aside card,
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

    /// The `@` file picker. Typing goes on narrowing the list (§9.14).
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

    /// An approval (§9.11): `↑↓` and `enter` choose, and each choice's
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

    /// A confirmation before a destructive action (§9.11): `enter delete ·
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

    /// The detail view (§9.15). While its search field is open, typing goes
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

    /// The bindings a hint row `width` cells wide draws (the row keeps its
    /// ends when it is too narrow), for [`Self::slot`] to leave out.
    pub(crate) fn hint_bindings(&self, width: usize) -> Vec<Binding> {
        hint_visible(&self.bindings, width)
            .into_iter()
            .map(|at| self.bindings[at])
            .collect()
    }

    /// What the status row's one hint slot says now (§9.3): at most one key,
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
    /// 5. `? keys`, on an empty input;
    ///
    /// leaving out any key `on_hint_row`, the ones a new session's hint row
    /// draws now. Under typed text it shows `ctrl+o expand` with a step to
    /// open, `esc stop` while a `!cmd` runs between turns, and else nothing.
    pub(crate) fn slot(
        &self,
        armed: Option<Armed>,
        running: bool,
        on_hint_row: &[Binding],
    ) -> Option<Slot> {
        if let Some(armed) = armed {
            return Some(Slot::Armed(armed));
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
            .find(|binding| !on_hint_row.contains(binding))
            .map(Slot::Key)
    }
}

/// The first press of a key that needs a second, still waiting for it
/// (§6.2): the status row says what the second does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Armed {
    /// `ctrl+c` on an idle, empty input: a second quits.
    Quit,
    /// `esc` on an idle input with text: a second clears it.
    Clear,
}

/// What the status row's hint slot shows ([`Keymap::slot`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    /// An armed second press, in bold `accent`, in the SDK's words
    /// (`press esc again to clear`).
    Armed(Armed),
    /// One key and its words, as a hint row shows them.
    Key(Binding),
}

impl Slot {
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

/// One hint: the keys in `text` bold, the words in `hint`.
pub(crate) fn hint_spans(binding: Binding) -> [Span<'static>; 3] {
    hint_pair(binding.label(), binding.action.words())
}

/// `keys words` in the hint style: the keys (or a `/command`) in `text`
/// bold, the words in `hint`.
pub(crate) fn hint_pair(keys: String, words: &str) -> [Span<'static>; 3] {
    [
        Span::styled(
            keys,
            Style::default()
                .fg(theme().text)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(words.to_string(), Style::default().fg(theme().hint)),
    ]
}

/// The one hint-row renderer (§9.2): `key action` pairs separated by
/// `  ·  `. When the row is too wide the last hint (the way out) stays, then
/// the first, then as many of the others as fit, in order.
pub(crate) fn hint_line(bindings: &[Binding], width: usize) -> Line<'static> {
    let mut spans = Vec::new();
    for (position, at) in hint_visible(bindings, width).into_iter().enumerate() {
        if position > 0 {
            spans.push(Span::styled(
                crate::format::HINT_SEPARATOR,
                Style::default().fg(theme().hint),
            ));
        }
        spans.extend(hint_spans(bindings[at]));
    }
    crate::ui_text::fit_line_to_width(Line::from(spans), width)
}

/// The indexes of the `bindings` a hint row `width` cells wide draws.
fn hint_visible(bindings: &[Binding], width: usize) -> Vec<usize> {
    let separator = crate::ui_text::display_width(crate::format::HINT_SEPARATOR);
    let hint_width = |binding: &Binding| {
        crate::ui_text::display_width(&binding.label())
            + 1
            + crate::ui_text::display_width(binding.action.words())
    };
    let total = bindings.iter().map(hint_width).sum::<usize>()
        + bindings.len().saturating_sub(1) * separator;
    if total <= width || bindings.len() <= 1 {
        (0..bindings.len()).collect()
    } else {
        let last = bindings.len() - 1;
        let mut shown = vec![last];
        let mut used = hint_width(&bindings[last]);
        if hint_width(&bindings[0]) + separator + used <= width {
            shown.insert(0, 0);
            used += separator + hint_width(&bindings[0]);
        }
        for (at, binding) in bindings.iter().enumerate().take(last).skip(1) {
            let extra = separator + hint_width(binding);
            if used + extra <= width {
                shown.insert(shown.len() - 1, at);
                used += extra;
            }
        }
        shown
    }
}

#[cfg(test)]
pub(crate) mod test_keys;
#[cfg(test)]
mod tests;
