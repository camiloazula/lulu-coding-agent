//! Keys, the actions they are bound to, the contexts they act in, and typing into a field.

use crossterm::event::{KeyCode, KeyEvent, KeyEventState, KeyModifiers};

/// Where the keyboard is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Context {
    /// The input box, with the slash-command list under it when that is open.
    Input,
    /// An open sheet: today, one of the panels in `panels/`.
    Sheet,
    /// A question waiting on you: an approval or a confirmation.
    Question,
    /// The full-screen detail view of a step.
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
    pub(super) code: KeyCode,
    pub(super) modifiers: KeyModifiers,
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
    /// `esc` pressed twice: clear the input.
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
    /// `esc` closes the aside card.
    Dismiss,
    /// `enter` on an empty input keeps the aside's answer in the terminal.
    KeepAnswer,
    /// `enter` on an empty input saves the shell card's runs into the
    /// conversation.
    SaveRun,
    /// `esc` skips the shell card's runs: they stay out of the conversation.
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
    /// `enter` answers the trust question yes.
    Trust,
    /// `esc` answers it no.
    KeepAsking,
    // ── the detail view ──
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
            Self::Trust => "trust",
            Self::KeepAsking => "keep asking",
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
    /// A one-line field: the input box, a sheet's filter, a sheet's
    /// field being edited and the detail view's search. Characters,
    /// backspace and delete, `←` `→` to move the caret, `ctrl+a` / `ctrl+e`
    /// for the start and end of the line.
    Input,
}

impl Typing {
    pub(super) fn accepts(self, event: KeyEvent) -> bool {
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

/// A field's caret moves: typing keys, not actions, so no hint row
/// shows them; the keys sheet lists them under Input, Sheets and Detail.
pub(crate) const CARET_KEYS: [(Key, &str); 2] = [
    (Key::ctrl('a'), "start of line"),
    (Key::ctrl('e'), "end of line"),
];

/// The edit a typing key makes to a one-line field: a sheet's filter
/// or field being edited, the detail view's search. The input box reads the
/// same keys itself, around its chips and history. `None` for a key that
/// edits nothing.
pub(crate) fn edit_of(key: KeyEvent) -> Option<agent::field::FieldEdit> {
    use agent::field::FieldEdit;
    Some(match key.code {
        KeyCode::Left => FieldEdit::Left,
        KeyCode::Right => FieldEdit::Right,
        KeyCode::Backspace => FieldEdit::Backspace,
        KeyCode::Delete => FieldEdit::Delete,
        KeyCode::Char('a') if Key::ctrl('a').matches(key) => FieldEdit::Start,
        KeyCode::Char('e') if Key::ctrl('e').matches(key) => FieldEdit::End,
        KeyCode::Char(ch) if !key.modifiers.intersects(CHORD) => FieldEdit::Insert(ch),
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
