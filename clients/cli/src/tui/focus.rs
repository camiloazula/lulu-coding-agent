//! Which box in the live area has the keyboard (design spec §4, §9.1,
//! §9.12–§9.14). The one box that has it draws its border in `hint`
//! ([`crate::theme::Theme::border`]); every other box draws `line`. Every
//! renderer asks [`Focus::of`], so the rule lives here once.

use crate::app::App;
use crate::keymap::Context;

/// The box that has the keyboard now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    /// The input box, with no list open inside it.
    Input,
    /// A list inside the input box, in the status row's place: the `/`
    /// palette or the `@` file picker. Typing still lands in the input (its
    /// caret stays), but `↑↓`, `enter` and `tab` act on the list.
    List,
    /// An open sheet, a sub-screen included, inside the input box in the
    /// status row's place.
    Sheet,
    /// A question card: an approval or a confirmation. Its border stays
    /// `warn` (a call for attention, not focus); no other box has the
    /// keyboard.
    Question,
    /// The detail view, which covers the screen.
    Detail,
}

impl Focus {
    /// The box holding the keyboard, from the context whose keymap answers.
    pub(crate) fn of(app: &App) -> Self {
        match crate::events::key_events::keymap(app).context() {
            Context::Input if crate::events::key_events::commands_open(app) => Self::List,
            Context::Input => Self::Input,
            Context::FilePicker => Self::List,
            Context::Sheet => Self::Sheet,
            Context::Question => Self::Question,
            Context::Detail => Self::Detail,
        }
    }
}
