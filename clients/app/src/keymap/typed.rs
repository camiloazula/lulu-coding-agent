//! What a view asks of a keystroke, read here so that no view matches a key
//! by its name: a key by name, for a place that asks for one or two, and
//! the text a key typed.

use gpui_kit::Keystroke;

/// A key by name, for a place that asks for one or two keys: the keys the
/// views ask for this way, no more. A key held with modifiers is the same
/// key: the place says whether it takes it so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyName {
    Enter,
    Escape,
    Tab,
    Space,
    Left,
    Right,
}

impl KeyName {
    /// The key `keystroke` names, if it is one of these.
    pub(crate) fn of(keystroke: &Keystroke) -> Option<Self> {
        match keystroke.key.as_str() {
            "enter" => Some(Self::Enter),
            "escape" => Some(Self::Escape),
            "tab" => Some(Self::Tab),
            "space" => Some(Self::Space),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    /// Whether `keystroke` is this key.
    pub(crate) fn is(self, keystroke: &Keystroke) -> bool {
        Self::of(keystroke) == Some(self)
    }
}

/// The text the key typed, as the platform reports it (`?` for `⇧/`).
pub(crate) fn typed_text(keystroke: &Keystroke) -> Option<&str> {
    keystroke.key_char.as_deref()
}

/// What a key asks of a row of the sidebar. Not every row answers every
/// key: each row's handler keeps the ones it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowKey {
    /// `↑`, plain.
    Up,
    /// `↓`, plain.
    Down,
    /// `⇥` whatever is held; `back` with `⇧`.
    Tab { back: bool },
    /// `esc`, plain.
    Escape,
    /// `←`, plain: the row's list folds.
    Fold,
    /// `→`, plain: the row's list unfolds.
    Unfold,
    /// `F2`, plain.
    Rename,
    /// `⌫` or `⌦` with `⌘`.
    Delete,
    /// The context-menu key or `F10` whatever is held, or `⌘.`.
    Menu,
}

/// What `keystroke` asks of a sidebar row, if anything.
pub(crate) fn row_key(keystroke: &Keystroke) -> Option<RowKey> {
    let keys = keystroke.modifiers;
    let plain = !keys.modified();
    match keystroke.key.as_str() {
        "up" if plain => Some(RowKey::Up),
        "down" if plain => Some(RowKey::Down),
        "tab" => Some(RowKey::Tab { back: keys.shift }),
        "escape" if plain => Some(RowKey::Escape),
        "left" if plain => Some(RowKey::Fold),
        "right" if plain => Some(RowKey::Unfold),
        "f2" if plain => Some(RowKey::Rename),
        "backspace" | "delete" if keys.platform => Some(RowKey::Delete),
        "menu" | "f10" => Some(RowKey::Menu),
        "." if keys.platform => Some(RowKey::Menu),
        _ => None,
    }
}

/// What a key asks of the sidebar's selection, from a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectionKey {
    /// `⇧↑` (`back`) or `⇧↓`, nothing else held: the selection grows from
    /// the row.
    Extend { back: bool },
    /// `⌘A`, nothing else held: every row drawn.
    All,
}

/// What `keystroke` asks of the sidebar's selection, if anything.
pub(crate) fn selection_key(keystroke: &Keystroke) -> Option<SelectionKey> {
    let keys = keystroke.modifiers;
    match keystroke.key.as_str() {
        which @ ("up" | "down") if keys.shift && !keys.platform && !keys.control && !keys.alt => {
            Some(SelectionKey::Extend {
                back: which == "up",
            })
        }
        "a" if keys.platform && !keys.shift && !keys.control && !keys.alt => {
            Some(SelectionKey::All)
        }
        _ => None,
    }
}

/// What a key asks of a popover's list: `esc`, the arrows, `⏎` and `⌫`
/// whatever is held, else the text it typed, unless `⌘` or `⌃` is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopoverKey<'a> {
    Escape,
    Up,
    Down,
    Enter,
    Backspace,
    /// The text a key typed, for the filter.
    Typed(&'a str),
}

/// What `keystroke` asks of a popover's list, if anything.
pub(crate) fn popover_key(keystroke: &Keystroke) -> Option<PopoverKey<'_>> {
    let keys = keystroke.modifiers;
    match keystroke.key.as_str() {
        "escape" => Some(PopoverKey::Escape),
        "up" => Some(PopoverKey::Up),
        "down" => Some(PopoverKey::Down),
        "enter" => Some(PopoverKey::Enter),
        "backspace" => Some(PopoverKey::Backspace),
        _ if keys.platform || keys.control => None,
        _ => typed_text(keystroke).map(PopoverKey::Typed),
    }
}

/// What a key asks of a question's card, once nothing over it is open
/// and neither `⌘`, `⌃` nor `⌥` is held (`esc` is asked for by name
/// before: it walks the ladder).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuestionKey {
    /// `↑`, or `↓` (`down`): the focus moves among the choices.
    Move { down: bool },
    /// `⏎`: the choice in focus.
    Enter,
    /// A key whose name is one lower-case letter: the choice whose letter it
    /// is, if any.
    Letter(char),
    /// Any other key: no choice.
    Other,
}

/// What `keystroke` asks of a question's card.
pub(crate) fn question_key(keystroke: &Keystroke) -> QuestionKey {
    match keystroke.key.as_str() {
        "up" => QuestionKey::Move { down: false },
        "down" => QuestionKey::Move { down: true },
        "enter" => QuestionKey::Enter,
        key => {
            let mut chars = key.chars();
            match (chars.next(), chars.next()) {
                (Some(letter), None) if letter.is_ascii_lowercase() => QuestionKey::Letter(letter),
                _ => QuestionKey::Other,
            }
        }
    }
}

/// What a key asks of the trace's plane, once neither `⌃`, `⌥` nor `⌘` is
/// held and its search field is not focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TraceKey {
    /// `=` or `+`: the plane zooms nearer.
    Nearer,
    /// `-`: the plane zooms farther.
    Farther,
    /// `0`: the plane fits.
    Fit,
    Up,
    Down,
    Left,
    Right,
    Enter,
    /// `/`: the search field.
    Find,
    Escape,
}

/// What `keystroke` asks of the trace's plane, if anything.
pub(crate) fn trace_key(keystroke: &Keystroke) -> Option<TraceKey> {
    match keystroke.key.as_str() {
        "=" | "+" => Some(TraceKey::Nearer),
        "-" => Some(TraceKey::Farther),
        "0" => Some(TraceKey::Fit),
        "up" => Some(TraceKey::Up),
        "down" => Some(TraceKey::Down),
        "left" => Some(TraceKey::Left),
        "right" => Some(TraceKey::Right),
        "enter" => Some(TraceKey::Enter),
        "/" => Some(TraceKey::Find),
        "escape" => Some(TraceKey::Escape),
        _ => None,
    }
}

/// What a key asks of the pane, once neither `⌃`, `⌥` nor `⌘` is held: each
/// tab keeps the ones it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaneKey {
    Escape,
    Left,
    Right,
    Up,
    Down,
    Enter,
    /// `/`: the tab's search or filter.
    Find,
    /// `y`: the step's or the file's text is copied.
    Copy,
}

/// What `keystroke` asks of the pane, if anything.
pub(crate) fn pane_key(keystroke: &Keystroke) -> Option<PaneKey> {
    match keystroke.key.as_str() {
        "escape" => Some(PaneKey::Escape),
        "left" => Some(PaneKey::Left),
        "right" => Some(PaneKey::Right),
        "up" => Some(PaneKey::Up),
        "down" => Some(PaneKey::Down),
        "enter" => Some(PaneKey::Enter),
        "/" => Some(PaneKey::Find),
        "y" => Some(PaneKey::Copy),
        _ => None,
    }
}

/// What a key asks of a sidebar row's open menu, once nothing is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuKey {
    Up,
    Down,
    /// `⏎`: the item the keyboard is on.
    Choose,
    /// `esc`: the menu closes.
    Leave,
}

/// What `keystroke` asks of an open row menu, if anything.
pub(crate) fn menu_key(keystroke: &Keystroke) -> Option<MenuKey> {
    match keystroke.key.as_str() {
        "escape" => Some(MenuKey::Leave),
        "up" => Some(MenuKey::Up),
        "down" => Some(MenuKey::Down),
        "enter" => Some(MenuKey::Choose),
        _ => None,
    }
}

/// What a key asks of the colour picker's square or hue strip, once
/// neither `⌘`, `⌃`, `⌥` nor `fn` is held (`⇧` makes a step ten times as
/// long). Each surface keeps the arrows it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerKey {
    /// `⏎`: the picker closes.
    Enter,
    Left,
    Right,
    Up,
    Down,
}

/// What `keystroke` asks of the colour picker, if anything.
pub(crate) fn picker_key(keystroke: &Keystroke) -> Option<PickerKey> {
    match keystroke.key.as_str() {
        "enter" => Some(PickerKey::Enter),
        "left" => Some(PickerKey::Left),
        "right" => Some(PickerKey::Right),
        "up" => Some(PickerKey::Up),
        "down" => Some(PickerKey::Down),
        _ => None,
    }
}
