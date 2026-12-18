//! The app's keymap (`docs/design/app.md` §6): every key the window answers
//! to, in one table the other surfaces read. The grammar is the TUI's with
//! `⌘` where it says `ctrl`, plus the keys only a window has (`⌘N`, `⌘O`,
//! `⇧⌘F`, `⌘1…9`, `⇧⌘O`, `⌘⏎`, `⌘,`, `⌘W`, `⌘B`, `⌘[`, `⌘]`, `⇧⌘T`), spelled the way the menu bar spells them.
//!
//! [`BINDINGS`] is the table. The chords in it are what [`bind`] hands GPUI;
//! the menu bar (`menus`) puts each chord's [`Act`] in a menu, where the
//! system shows its key; the Help sheet's Keys section lists every row,
//! chorded or typed; a tooltip on a control a key duplicates is built from
//! it ([`tip`]); and a command's key in the palette and in Help's Commands
//! section is [`command_key`]. A test walks the table and finds each row in
//! the menu bar or the Help sheet.

use agent::commands::Builtin;

use crate::directory::SidebarList;
use crate::history::Way;
use crate::theme::TextSize;

/// Something the app does that a key, a menu item, the palette or a button
/// can ask for: a slash command, or one of the window's own items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Act {
    /// A builtin slash command (`agent::commands::Builtin`, §10).
    Command(Builtin),
    /// The palette (`⌘K`).
    Palette,
    /// The next permission mode (`⇧⇥`).
    CycleMode,
    /// The platform's file chooser, whose files and photos the composer
    /// attaches (`⌘U`, the composer's Add menu).
    AttachFiles,
    /// A session in the current workspace (`⌘N`).
    NewSession,
    /// A session in a worktree of its own, under the current workspace
    /// (`⌥⌘N`).
    NewWorktreeSession,
    /// Open another workspace (`⌘O`).
    OpenWorkspace,
    /// The project dialog, empty: Add folder… picks the primary first (the
    /// File menu, the palette; no key).
    CreateProject,
    /// The project dialog for the workspace of the session in front: its
    /// record, or a new one with its folder as the primary (the palette; a
    /// header's menu asks for its own workspace's; no key).
    EditProject,
    /// Search sessions (`⇧⌘F`).
    SearchSessions,
    /// The session in the sidebar's `n`th place, from 1 (`⌘1…9`).
    Switch(u8),
    /// The review pane (`⇧⌘O`).
    ReviewPane,
    /// The review pane's Terminal tab, the keyboard in the shell; again, with
    /// the keyboard already there, closes the pane (Ctrl and the backtick).
    Terminal,
    /// Commit the session's changes, from the Changes tab (`⌘⏎`).
    Commit,
    /// Close the Settings or Help sheet when one is up; else the palette, the
    /// meter's card, the file picker, the image lightbox, a popover, the pane's
    /// top layer or the pane, then the session in front (the window, when it
    /// is the only one and has said nothing), in that order (`⌘W`).
    CloseTop,
    /// Close the session in front: what `⌘W` does once nothing else is open.
    CloseSession,
    /// Close the workspace of the session in front, and its sessions (`⇧⌘W`).
    CloseWorkspace,
    /// Put the session in front away: out of the lists, kept (`⇧⌘A`).
    ArchiveSession,
    /// Pin the session in front: the sidebar's Pinned section lists it (the
    /// palette; no key).
    PinSession,
    /// Take the pin of the session in front off (the palette; no key).
    UnpinSession,
    /// The sidebar's column lists this view (the View menu, the palette, the
    /// button at the search).
    View(SidebarList),
    /// The next session along the ones last in front: the previous one, then
    /// further back while `ctrl` is held (`⌃⇥`).
    RecentNext,
    /// The other way along them: the one least recently in front first
    /// (`⌃⇧⇥`).
    RecentPrevious,
    /// Back or Forward along the sessions that were in front (`⌘[`, `⌘]`, the
    /// title row's buttons, the mouse's).
    Go(Way),
    /// Show or hide the sidebar (`⌘B`).
    ToggleSidebar,
    /// The session in front as a Trace of what ran in the conversation's
    /// place, or the chat again (`⇧⌘T`, the strip's switch).
    TraceView,
    /// The window's text one size larger or smaller, or the default size back
    /// (`⌘=`, `⌘−`, `⌘0`), with Settings up or not.
    TextSize(TextStep),
    /// The Help sheet's About section.
    About,
}

/// Which way [`Act::TextSize`] moves the text size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextStep {
    Larger,
    Smaller,
    /// The default size, wherever it is now.
    Reset,
}

impl TextStep {
    /// The size this step takes `size` to, or `None` when it goes nowhere: past
    /// an end of the range, or Reset at the default.
    #[must_use]
    pub const fn from(self, size: TextSize) -> Option<TextSize> {
        match self {
            Self::Larger => size.larger(),
            Self::Smaller => size.smaller(),
            Self::Reset if size.is_default() => None,
            Self::Reset => Some(TextSize::DEFAULT),
        }
    }
}

impl Act {
    /// The item's one name, in the menu bar, Help, the sidebar and a notice.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Command(builtin) => format!("/{}", builtin.name()),
            Self::Palette => "Commands".to_string(),
            Self::CycleMode => "Cycle mode".to_string(),
            Self::AttachFiles => "Add files or photos".to_string(),
            Self::NewSession => "New session".to_string(),
            Self::NewWorktreeSession => "New session in a worktree".to_string(),
            Self::OpenWorkspace => "Open project…".to_string(),
            Self::CreateProject => "Create project".to_string(),
            Self::EditProject => "Edit project".to_string(),
            Self::SearchSessions => "Search sessions".to_string(),
            Self::Switch(n) => format!("Switch to session {n}"),
            Self::ReviewPane => "Review pane".to_string(),
            Self::Terminal => "Terminal".to_string(),
            Self::Commit => "Commit changes".to_string(),
            Self::CloseTop => "Close".to_string(),
            Self::CloseSession => "Close session".to_string(),
            Self::CloseWorkspace => "Close project".to_string(),
            Self::ArchiveSession => "Archive session".to_string(),
            Self::PinSession => "Pin session".to_string(),
            Self::UnpinSession => "Unpin session".to_string(),
            Self::View(view) => view.words().to_string(),
            Self::RecentNext => "Next recent session".to_string(),
            Self::RecentPrevious => "Previous recent session".to_string(),
            Self::Go(way) => way.words().to_string(),
            Self::ToggleSidebar => "Toggle sidebar".to_string(),
            Self::TraceView => "Trace view".to_string(),
            Self::TextSize(TextStep::Larger) => "Larger text".to_string(),
            Self::TextSize(TextStep::Smaller) => "Smaller text".to_string(),
            Self::TextSize(TextStep::Reset) => "Default text size".to_string(),
            Self::About => format!("About {}", crate::APP_NAME),
        }
    }

    /// Where its chord is listened for: the conversation's window for the
    /// ones a widget could want for itself (`⇧⇥`, `⌘⏎`), so a widget's own
    /// binding, deeper in the tree, wins; everywhere for the app's own.
    #[must_use]
    pub const fn context(self) -> Option<&'static str> {
        match self {
            Self::Palette
            | Self::About
            | Self::CloseTop
            | Self::CloseSession
            | Self::ArchiveSession
            | Self::PinSession
            | Self::UnpinSession
            | Self::TextSize(_)
            | Self::Command(_) => None,
            Self::CycleMode
            | Self::AttachFiles
            | Self::NewSession
            | Self::NewWorktreeSession
            | Self::OpenWorkspace
            | Self::CreateProject
            | Self::EditProject
            | Self::SearchSessions
            | Self::Switch(_)
            | Self::ReviewPane
            | Self::Terminal
            | Self::Commit
            | Self::CloseWorkspace
            | Self::View(_)
            | Self::RecentNext
            | Self::RecentPrevious
            | Self::Go(_)
            | Self::ToggleSidebar
            | Self::TraceView => Some(WORKSPACE),
        }
    }
}

/// The key context of the conversation's window.
pub const WORKSPACE: &str = "Workspace";
/// The key context of the composer's message box, around its editor.
pub const COMPOSER: &str = "Composer";
/// The key context of the sidebar, around its search field and rows.
pub const SIDEBAR: &str = "Sidebar";
/// The key context of the commit dialog, around its message box.
pub const COMMIT: &str = "Commit";
/// The key context of the Help sheet.
pub const HELP: &str = "Help";
/// The key context of the Settings sheet.
pub const SETTINGS: &str = "Settings";
/// The key context of the Trace view's plane, while it has the keyboard.
pub const TRACE: &str = "Trace";
/// The key context of the terminal tab's grid, while it has the keyboard: the
/// shell's keys, which the window's chords for the same ones stand aside for.
pub const TERMINAL: &str = "Terminal";

/// [`Do`]'s name in a keymap, for the bindings that take it away.
const DO: &str = "lulu::Do";

/// The one GPUI action: a key, a menu item or a button asks for an [`Act`].
#[derive(Debug, Clone, PartialEq, gpui_kit::Action)]
#[action(namespace = lulu, no_json)]
pub struct Do(pub Act);

/// Where a key works, as Help's Keys section groups them, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    /// The text box, and the keys that reach the palette and the review
    /// pane from it.
    Composer,
    /// A question card.
    Question,
    /// Sessions and workspaces.
    Sessions,
    /// The review pane.
    ReviewPane,
    /// The Trace view's plane, once a press on it gave it the keyboard.
    Trace,
    /// The palette.
    Palette,
    /// A popover over the session.
    Popover,
    /// The `@` list over the composer, which the text keeps the keyboard
    /// under.
    Files,
    /// The window and the app.
    Window,
}

impl Context {
    /// Every context, in the order Help lists them.
    pub const ALL: [Self; 9] = [
        Self::Composer,
        Self::Question,
        Self::Sessions,
        Self::ReviewPane,
        Self::Trace,
        Self::Palette,
        Self::Popover,
        Self::Files,
        Self::Window,
    ];

    /// The group's heading in Help.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Composer => "Composer",
            Self::Question => "Question",
            Self::Sessions => "Sessions",
            Self::ReviewPane => "Review pane",
            Self::Trace => "Trace view",
            Self::Palette => "Palette",
            Self::Popover => "Popovers",
            Self::Files => "File picker",
            Self::Window => "Window",
        }
    }
}

mod bind;
mod table;
pub(crate) mod terminal_bytes;
mod typed;

pub use self::bind::bind;
pub use self::table::{
    chord_label, command_key, for_act, Binding, Chord, BINDINGS, POPOVER_LETTERS,
};
pub(crate) use self::typed::{
    menu_key, pane_key, picker_key, popover_key, question_key, row_key, selection_key, trace_key,
    typed_text, KeyName, MenuKey, PaneKey, PickerKey, PopoverKey, QuestionKey, RowKey,
    SelectionKey, TraceKey,
};

#[cfg(test)]
mod tests;
