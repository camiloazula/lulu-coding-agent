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
use gpui_kit::{App, KeyBinding};

use crate::directory::View;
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
    View(View),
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

/// A key GPUI listens for and what it asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    /// GPUI's spelling: `cmd-shift-f`.
    pub stroke: &'static str,
    pub act: Act,
}

/// One row of the keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub context: Context,
    /// The key as a widget takes it (`enter`, `y a n`), empty for a row
    /// with chords: those are spelled from the chord ([`chord_label`]).
    pub typed: &'static str,
    /// What GPUI listens for. Empty for a key a widget handles itself
    /// (`enter` in the text box, `y` on a question).
    pub chords: &'static [Chord],
    /// The slash command doing the same, whose palette row shows this key.
    pub command: Option<Builtin>,
    /// What it does, in a word or three (a tooltip's words too).
    pub word: &'static str,
    /// The rest, when a word is not enough.
    pub detail: &'static str,
}

impl Binding {
    const fn new(
        context: Context,
        label: &'static str,
        word: &'static str,
        detail: &'static str,
    ) -> Self {
        Self {
            context,
            typed: label,
            chords: &[],
            command: None,
            word,
            detail,
        }
    }

    /// The key as the app writes it, the first thing on a Help row: `⌘K`.
    /// A chord is spelled the way the system spells it in the menu bar.
    #[must_use]
    pub fn label(&self) -> String {
        match self.chords {
            [] => self.typed.to_string(),
            [chord] => chord_label(chord.stroke),
            [first, ..] => {
                // ⌘1…9: the first chord without its digit, then the range.
                let first = chord_label(first.stroke);
                format!("{}1…9", first.trim_end_matches('1'))
            }
        }
    }

    /// What it does: the item's name where the row is one app item's key.
    #[must_use]
    pub fn word(&self) -> String {
        match self.chords {
            [chord] if !matches!(chord.act, Act::Command(_)) => chord.act.name(),
            _ => self.word.to_string(),
        }
    }

    const fn chords(mut self, chords: &'static [Chord]) -> Self {
        self.chords = chords;
        self
    }

    const fn command(mut self, command: Builtin) -> Self {
        self.command = Some(command);
        self
    }
}

const fn chord(stroke: &'static str, act: Act) -> Chord {
    Chord { stroke, act }
}

const fn command(builtin: Builtin) -> Act {
    Act::Command(builtin)
}

use Context::{Composer, Files, Palette, Popover, Question, ReviewPane, Sessions, Trace, Window};

/// The Popovers row for typed letters, which Help lists and a popover's own
/// keys row leaves out: the filter row (or its absence) says it there.
pub const POPOVER_LETTERS: &str = "Filter or jump";

/// Every key of the app, by context, in the order Help lists them.
pub const BINDINGS: &[Binding] = &[
    Binding::new(
        Composer,
        "enter",
        "Send",
        "While a turn runs, queues the message behind it",
    ),
    Binding::new(Composer, "⇧enter", "New line", ""),
    Binding::new(
        Composer,
        "↑ ↓",
        "History",
        "Earlier messages, attachments and all",
    ),
    Binding::new(
        Composer,
        "/",
        "Commands",
        "At the start: a list of commands and skills to put in the text",
    ),
    Binding::new(
        Composer,
        "@",
        "Files",
        "The file picker; or drop files onto the composer",
    ),
    Binding::new(
        Composer,
        "!",
        "Shell",
        "At the start: run your own command; its card asks whether to save the output",
    ),
    Binding::new(
        Composer,
        "tab",
        "Starters",
        "In an empty session: to the suggestion under the composer; enter runs it, esc or tab returns",
    ),
    Binding::new(
        Composer,
        "",
        "Commands",
        "Commands, settings, skills, sessions across projects",
    )
    .chords(&[chord("cmd-k", Act::Palette)]),
    Binding::new(
        Composer,
        "",
        "Cycle mode",
        "Cycle manual, auto, bypass; kept for new sessions",
    )
    .chords(&[chord("shift-tab", Act::CycleMode)])
    .command(Builtin::Mode),
    Binding::new(
        Composer,
        "",
        "Add files or photos",
        "From the file chooser, attached to the message",
    )
    .chords(&[chord("cmd-u", Act::AttachFiles)]),
    Binding::new(
        Composer,
        "",
        "Review pane",
        "Steps and Changes beside the conversation",
    )
    .chords(&[chord("cmd-shift-o", Act::ReviewPane)]),
    Binding::new(
        Composer,
        "",
        "Terminal",
        "Your own shell in the review pane's Terminal tab, in this session's folder; again, from the shell, closes the pane",
    )
    .chords(&[chord("ctrl-`", Act::Terminal)]),
    Binding::new(Composer, "?", "Help", "On an empty composer: this sheet").command(Builtin::Keys),
    Binding::new(
        Composer,
        "esc",
        "Back one level",
        "Cancel the edit, close, deny, skip, stop a `!cmd`, then the turn, then clear on a second press",
    ),
    Binding::new(
        Question,
        "y a n",
        "Answer",
        "Allow once, allow for this session, deny; ↑↓ and enter work too",
    ),
    Binding::new(
        Question,
        "esc",
        "Deny",
        "The safe choice; stops the turn so you can say why",
    ),
    Binding::new(Sessions, "", "New session", "In the current project")
        .chords(&[chord("cmd-n", Act::NewSession)]),
    Binding::new(
        Sessions,
        "",
        "New session in a worktree",
        "A checkout and a branch of its own under the project; the folder is left alone",
    )
    .chords(&[chord("alt-cmd-n", Act::NewWorktreeSession)]),
    Binding::new(Sessions, "", "Open project…", "").chords(&[chord("cmd-o", Act::OpenWorkspace)]),
    Binding::new(
        Sessions,
        "",
        "Search sessions",
        "Titles and transcripts, every project",
    )
    .chords(&[chord("cmd-shift-f", Act::SearchSessions)]),
    Binding::new(Sessions, "", "Switch session", "In the sidebar's order").chords(&[
        chord("cmd-1", Act::Switch(1)),
        chord("cmd-2", Act::Switch(2)),
        chord("cmd-3", Act::Switch(3)),
        chord("cmd-4", Act::Switch(4)),
        chord("cmd-5", Act::Switch(5)),
        chord("cmd-6", Act::Switch(6)),
        chord("cmd-7", Act::Switch(7)),
        chord("cmd-8", Act::Switch(8)),
        chord("cmd-9", Act::Switch(9)),
    ]),
    Binding::new(
        Sessions,
        "",
        "Next recent session",
        "Across projects, in the order they were last in front: the one before this, then further back while ⌃ is held, with a chooser; ⌃ let go ends it",
    )
    .chords(&[chord("ctrl-tab", Act::RecentNext)]),
    Binding::new(
        Sessions,
        "",
        "Previous recent session",
        "The other way: the session least recently in front first",
    )
    .chords(&[chord("ctrl-shift-tab", Act::RecentPrevious)]),
    Binding::new(
        Sessions,
        "",
        "Back",
        "The session that was in front before this one, as a browser goes back; the mouse's back button too",
    )
    .chords(&[chord("cmd-[", Act::Go(Way::Back))]),
    Binding::new(
        Sessions,
        "",
        "Forward",
        "The session Back left; nowhere to go once another session is opened",
    )
    .chords(&[chord("cmd-]", Act::Go(Way::Forward))]),
    Binding::new(
        Sessions,
        "",
        "Close project",
        "Its sessions close with it; a turn or a question waiting asks first",
    )
    .chords(&[chord("cmd-shift-w", Act::CloseWorkspace)]),
    Binding::new(
        Sessions,
        "",
        "Archive session",
        "The one in front, out of the sidebar and kept; search finds it, Archived brings it back; never while a turn runs",
    )
    .chords(&[chord("cmd-shift-a", Act::ArchiveSession)]),
    Binding::new(
        Sessions,
        "⇥ ↑ ↓",
        "Move between rows",
        "In the sidebar: ⇥ or ↓ from the search goes to its projects and rows; ⏎ opens the row the keyboard is on, esc goes back to the composer",
    ),
    Binding::new(
        Sessions,
        "← →",
        "Collapse a project",
        "On a project's header in the sidebar: ← collapses it to its header, → opens it, ⏎ or space (or a click) collapses or opens it; Needs you still lists what waits in it. Pinned's heading collapses the same way",
    ),
    Binding::new(
        Sessions,
        "⌘.",
        "Row menu",
        "On a row in the sidebar (also the context-menu key and ⇧F10): Rename, Pin or Unpin, Reveal folder, Copy session id, Archive, Close, Delete…, or the selection's on one of several rows selected; ↑ ↓ ⏎ esc inside it",
    ),
    Binding::new(
        Sessions,
        "esc",
        "Back to sessions",
        "On a row of the Archived view; the view menu at the search field, or View in the menu bar, goes there. By project and By time are in the same menu, and the choice is kept",
    ),
    Binding::new(
        Sessions,
        "F2",
        "Rename session",
        "On a row in the sidebar; ⏎ saves, esc leaves, an emptied field takes the name back; /title takes the words in the composer",
    ),
    Binding::new(
        Sessions,
        "⌘⌫",
        "Delete session",
        "On a row in the sidebar; it asks first, and never while a turn runs. With several rows selected it asks about them all",
    ),
    Binding::new(
        Sessions,
        "⌘-click ⇧-click",
        "Select sessions",
        "In the sidebar: ⌘-click adds a row to the selection or takes it off; ⇧-click, or ⇧↓ ⇧↑ on a row, selects the rows from the one last clicked to here, and the next ⇧ range replaces that one (the ⌘-clicked rows stay, and ⇧↑ after ⇧↓ shrinks it); ⌘A selects every row and esc clears it. The row's menu then archives, closes or deletes them together (restores them, in Archived)",
    ),
    Binding::new(ReviewPane, "← →", "Previous or next step", "Files: the previous or next file"),
    Binding::new(ReviewPane, "↑ ↓", "Scroll", "Steps: a step's whole content"),
    Binding::new(
        ReviewPane,
        "↑ ↓",
        "File",
        "Changes: the previous or next file",
    ),
    Binding::new(ReviewPane, "enter", "Open in editor", "On a changed file"),
    Binding::new(ReviewPane, "/", "Search", "In the step's content, the changed files, or the file shown"),
    Binding::new(ReviewPane, "y", "Copy", "The step's content, or the file shown"),
    Binding::new(
        ReviewPane,
        "esc",
        "Back",
        "Closes the search, then the pane",
    ),
    Binding::new(
        ReviewPane,
        "",
        "Commit changes",
        "The session's changed files, with a message you confirm",
    )
    .chords(&[chord("cmd-enter", Act::Commit)]),
    Binding::new(
        Trace,
        "= +",
        "Zoom in",
        "A step nearer: Far, Mid, Near; a pinch, or ⌘ with the wheel, about the pointer",
    ),
    Binding::new(
        Trace,
        "−",
        "Zoom out",
        "A step farther: Near, Mid, Far; a pinch, or ⌘ with the wheel, about the pointer",
    ),
    Binding::new(
        Trace,
        "0",
        "Fit turn",
        "The turn of the node chosen, or the one in the middle, at Near when it fits, else at Mid",
    ),
    Binding::new(
        Trace,
        "↑ ↓",
        "Move along the turn",
        "Row by row, and on into the next turn or back into the one before; at Far, from turn to turn",
    ),
    Binding::new(
        Trace,
        "← →",
        "Move along a row",
        "The calls side by side, then the hooks and cuts aside the row",
    ),
    Binding::new(
        Trace,
        "enter",
        "Open",
        "The node chosen, in the review pane; at Far, the turn chosen, as Fit turn does (a double click on it too)",
    ),
    Binding::new(
        Trace,
        "/",
        "Search nodes",
        "By title and type; enter goes to the next, esc clears it",
    ),
    Binding::new(
        Trace,
        "esc",
        "Back one level",
        "Clears the span marked on the timeline, then closes the pane, then clears the choice, then as in the composer (deny, stop the turn), then back to the chat",
    ),
    Binding::new(Palette, "↑ ↓", "Move", ""),
    Binding::new(Palette, "enter", "Run, open or load", ""),
    Binding::new(
        Palette,
        "⇥",
        "Complete into the composer",
        "A command or skill",
    ),
    Binding::new(Palette, "esc", "Close", "The first press clears the filter"),
    Binding::new(Popover, "↑ ↓", "Move", ""),
    Binding::new(Popover, "enter", "Use", "The focused row"),
    Binding::new(
        Popover,
        "letters",
        POPOVER_LETTERS,
        "Filter the list on Model; on the others, jump to the next row whose name starts with it",
    ),
    Binding::new(Popover, "esc", "Close", ""),
    Binding::new(Files, "↑ ↓", "Move", ""),
    Binding::new(
        Files,
        "enter",
        "Insert",
        "As an @path and a space; a folder lists what is in it",
    ),
    Binding::new(Files, "⇥", "Insert, no space", ""),
    Binding::new(Files, "esc", "Close", "Until the text changes"),
    Binding::new(
        Window,
        "",
        "Settings",
        "A sheet over the window: providers, defaults, permissions, integrations",
    )
    .chords(&[chord("cmd-,", command(Builtin::Settings))])
    .command(Builtin::Settings),
    Binding::new(Window, "", "Toggle sidebar", "Show or hide it")
        .chords(&[chord("cmd-b", Act::ToggleSidebar)]),
    Binding::new(
        Window,
        "",
        "Trace view",
        "The session as a graph of what ran, in the conversation's place; again for the chat",
    )
    .chords(&[chord("cmd-shift-t", Act::TraceView)]),
    Binding::new(Window, "", "Larger text", "One size up, as far as 17")
        .chords(&[chord("cmd-=", Act::TextSize(TextStep::Larger))]),
    Binding::new(Window, "", "Smaller text", "One size down, as far as 13")
        .chords(&[chord("cmd--", Act::TextSize(TextStep::Smaller))]),
    Binding::new(Window, "", "Default text size", "Back to the default, 14")
        .chords(&[chord("cmd-0", Act::TextSize(TextStep::Reset))]),
    Binding::new(
        Window,
        "",
        "Close",
        "Settings or Help, or the palette, the / or @ list, the meter's card, the image lightbox, a popover, the pane, then the session, then the window",
    )
    .chords(&[chord("cmd-w", Act::CloseTop)]),
    Binding::new(
        Window,
        "esc",
        "Close Settings or Help",
        "Both clear their search field first; Settings then leaves a field",
    ),
    Binding::new(Window, "", "Quit", "")
        .chords(&[chord("cmd-q", command(Builtin::Exit))])
        .command(Builtin::Exit),
];

/// A chord as the system spells it in the menu bar: the modifiers in its
/// order (`⌃⌥⇧⌘`), then the key.
#[must_use]
pub fn chord_label(stroke: &str) -> String {
    let mut modifiers = [false; 4];
    let mut key = "";
    // The key is the last part; a `-` key would end the stroke with it.
    for part in stroke.split('-') {
        match part {
            "ctrl" => modifiers[0] = true,
            "alt" => modifiers[1] = true,
            "shift" => modifiers[2] = true,
            "cmd" => modifiers[3] = true,
            other => key = other,
        }
    }
    let key = match key {
        "tab" => "⇥".to_string(),
        "enter" => "⏎".to_string(),
        "escape" => "⎋".to_string(),
        // `cmd--`: the key is the `-` the split took for a separator.
        "" => "−".to_string(),
        other => other.to_uppercase(),
    };
    let mut label = String::new();
    for (held, glyph) in modifiers.into_iter().zip(["⌃", "⌥", "⇧", "⌘"]) {
        if held {
            label.push_str(glyph);
        }
    }
    label + &key
}

/// The binding GPUI listens for under `act`, if any.
#[must_use]
pub fn for_act(act: Act) -> Option<&'static Binding> {
    BINDINGS
        .iter()
        .find(|binding| binding.chords.iter().any(|chord| chord.act == act))
}

/// The key a slash command shows beside its name: `⌘,` for `/settings`,
/// `?` for `/keys`; the one its binding is marked with, or `None`.
#[must_use]
pub fn command_key(builtin: Builtin) -> Option<String> {
    BINDINGS
        .iter()
        .find(|binding| binding.command == Some(builtin))
        .map(Binding::label)
}

/// Hand GPUI every chord of the keymap, each in its [`Act::context`].
pub fn bind(cx: &mut App) {
    cx.bind_keys(
        BINDINGS
            .iter()
            .flat_map(|binding| binding.chords)
            .map(|chord| KeyBinding::new(chord.stroke, Do(chord.act), chord.act.context())),
    );
    // A text box (`Input`) binds keys of its own deeper than the window's. Where
    // the box takes a key and handles it, the window's item never runs from a
    // box; where it hands the key on, both run. So a chord is settled here
    // for the boxes, after the box's own bindings, to the same depth:
    // `⌘[` and `⌘]` are the window's Back and Forward, not the editor's block
    // outdent and indent (a message has no blocks). (`⇧⌘F` is the editor's
    // replace, which a box that is not searchable hands on: the window's.)
    let in_input = format!("{WORKSPACE} > Input");
    cx.bind_keys([
        KeyBinding::new("cmd-[", Do(Act::Go(Way::Back)), Some(&in_input)),
        KeyBinding::new("cmd-]", Do(Act::Go(Way::Forward)), Some(&in_input)),
    ]);
    // `⌘⏎` in a text box is the box's own (`PressEnter`, which a single line
    // hands on, and a newline in a message): the window's Commit does not
    // run with it. In the commit dialog's message, a box of its own, it is
    // that dialog's Commit.
    cx.bind_keys([KeyBinding::new(
        "cmd-enter",
        gpui_kit::Unbind(DO.into()),
        Some(&in_input),
    )]);
    let in_commit = format!("{COMMIT} > Input");
    cx.bind_keys([KeyBinding::new(
        "cmd-enter",
        Do(Act::Commit),
        Some(&in_commit),
    )]);
    // `⇥` on a chip of the welcome (`views/empty.rs`) is the chips' own, back
    // to the composer: the window's tab stop, which would go on to whatever
    // follows them, is taken away there.
    cx.bind_keys([KeyBinding::new(
        "tab",
        gpui_kit::Unbind("root::Tab".into()),
        Some("Starters"),
    )]);
    // `⇧⇥` in the sidebar goes back along its rows (a key handler of theirs, or
    // the window's tab stops): the window's Cycle mode, bound beneath it, is
    // taken away here. `Unbind` only drops it, and leaves the tab stops.
    cx.bind_keys([KeyBinding::new(
        "shift-tab",
        gpui_kit::Unbind(DO.into()),
        Some(SIDEBAR),
    )]);
    // The terminal's grid is the shell's: `⇥` and `⇧⇥` are its completion and
    // its back-tab, not the window's tab stops, and `⇧⇥` is no Cycle mode
    // there; `⌃C` is the interrupt, not the library's Copy (which off a Mac
    // is bound to it for the text selected on the page).
    cx.bind_keys([
        KeyBinding::new("tab", gpui_kit::Unbind("root::Tab".into()), Some(TERMINAL)),
        KeyBinding::new(
            "shift-tab",
            gpui_kit::Unbind("root::TabPrev".into()),
            Some(TERMINAL),
        ),
        KeyBinding::new("shift-tab", gpui_kit::Unbind(DO.into()), Some(TERMINAL)),
        KeyBinding::new(
            "ctrl-c",
            gpui_kit::Unbind("input::Copy".into()),
            Some(TERMINAL),
        ),
    ]);
    // `esc` in the Help sheet, wherever its keyboard is: the sheet's own
    // ladder (clear the search, then close).
    cx.bind_keys([KeyBinding::new(
        "escape",
        gpui_kit::component::input::Escape,
        Some(HELP),
    )]);
    // And in Settings: the search is cleared first, then an open list or
    // delete question goes, then a field that is being edited is left, then
    // the sheet closes. A widget with its own `esc` takes it before this one,
    // being deeper.
    cx.bind_keys([KeyBinding::new(
        "escape",
        gpui_kit::component::input::Escape,
        Some(SETTINGS),
    )]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chord_is_a_stroke_gpui_parses_and_none_is_bound_twice() {
        let mut seen = std::collections::HashSet::new();
        for binding in BINDINGS {
            for chord in binding.chords {
                assert!(
                    gpui_kit::Keystroke::parse(chord.stroke).is_ok(),
                    "{}",
                    chord.stroke
                );
                assert!(seen.insert(chord.stroke), "{} is bound twice", chord.stroke);
            }
        }
    }

    /// A row is a typed key or chords, never both and never neither; its
    /// label is spelled from its stroke, so the two cannot drift.
    #[test]
    fn a_row_is_typed_or_chorded_and_a_chord_is_spelled_from_its_stroke() {
        for binding in BINDINGS {
            assert_ne!(
                binding.typed.is_empty(),
                binding.chords.is_empty(),
                "{}",
                binding.word
            );
            if let [chord] = binding.chords {
                assert_eq!(binding.label(), chord_label(chord.stroke));
                if !matches!(chord.act, Act::Command(_)) {
                    assert_eq!(binding.word, chord.act.name(), "one name per item");
                }
            }
        }
        for (stroke, label) in [
            ("cmd-k", "⌘K"),
            ("cmd-shift-o", "⇧⌘O"),
            ("cmd-shift-f", "⇧⌘F"),
            ("shift-tab", "⇧⇥"),
            ("cmd-enter", "⌘⏎"),
            ("cmd-,", "⌘,"),
            ("cmd-=", "⌘="),
            ("cmd--", "⌘−"),
            ("cmd-0", "⌘0"),
            ("cmd-[", "⌘["),
            ("cmd-]", "⌘]"),
        ] {
            assert_eq!(chord_label(stroke), label);
        }
    }

    #[test]
    fn app_md_names_these_keys() {
        for (builtin, key) in [
            (Builtin::Settings, "⌘,"),
            (Builtin::Keys, "?"),
            (Builtin::Mode, "⇧⇥"),
            (Builtin::Exit, "⌘Q"),
        ] {
            assert_eq!(command_key(builtin).as_deref(), Some(key), "{builtin:?}");
        }
        for (act, key) in [
            (Act::Palette, "⌘K"),
            (Act::AttachFiles, "⌘U"),
            (Act::NewSession, "⌘N"),
            (Act::NewWorktreeSession, "⌥⌘N"),
            (Act::OpenWorkspace, "⌘O"),
            (Act::SearchSessions, "⇧⌘F"),
            (Act::Switch(4), "⌘1…9"),
            (Act::ReviewPane, "⇧⌘O"),
            (Act::Terminal, "⌃`"),
            (Act::Commit, "⌘⏎"),
            (Act::CloseTop, "⌘W"),
            (Act::CloseWorkspace, "⇧⌘W"),
            (Act::ArchiveSession, "⇧⌘A"),
            (Act::ToggleSidebar, "⌘B"),
            (Act::TraceView, "⇧⌘T"),
            (Act::TextSize(TextStep::Larger), "⌘="),
            (Act::TextSize(TextStep::Smaller), "⌘−"),
            (Act::TextSize(TextStep::Reset), "⌘0"),
            (Act::RecentNext, "⌃⇥"),
            (Act::RecentPrevious, "⌃⇧⇥"),
            (Act::Go(Way::Back), "⌘["),
            (Act::Go(Way::Forward), "⌘]"),
        ] {
            assert_eq!(
                for_act(act).map(Binding::label).as_deref(),
                Some(key),
                "{act:?}"
            );
        }
    }

    /// Only the commands a binding is marked with have a key.
    #[test]
    fn a_command_has_the_key_its_binding_is_marked_with() {
        let keyed: Vec<Builtin> = Builtin::ALL
            .into_iter()
            .filter(|builtin| command_key(*builtin).is_some())
            .collect();
        let marked: Vec<Builtin> = Builtin::ALL
            .into_iter()
            .filter(|builtin| {
                BINDINGS
                    .iter()
                    .any(|binding| binding.command == Some(*builtin))
            })
            .collect();
        assert_eq!(keyed, marked);
        assert_eq!(keyed.len(), 4);
    }

    /// `@` shows the `@` list, whose keys Help lists under File picker.
    #[test]
    fn the_file_pickers_keys_are_in_the_keymap() {
        let keys: Vec<String> = BINDINGS
            .iter()
            .filter(|binding| binding.context == Files)
            .map(Binding::label)
            .collect();
        assert_eq!(keys, ["↑ ↓", "enter", "⇥", "esc"]);
    }

    /// A step takes a size one along, and goes nowhere at an end of the range
    /// or, for Reset, at the default.
    #[test]
    fn a_text_step_goes_one_size_along_and_stops_at_the_ends() {
        let size = |px: u32| TextSize::new(px).expect("in range");
        assert_eq!(TextStep::Larger.from(size(14)), Some(size(15)));
        assert_eq!(TextStep::Smaller.from(size(14)), Some(size(13)));
        assert_eq!(TextStep::Larger.from(TextSize::MAX), None);
        assert_eq!(TextStep::Smaller.from(TextSize::MIN), None);
        assert_eq!(TextStep::Reset.from(size(16)), Some(TextSize::DEFAULT));
        assert_eq!(TextStep::Reset.from(TextSize::DEFAULT), None);
    }

    #[test]
    fn a_chord_a_widget_could_want_is_bound_in_the_workspace_not_everywhere() {
        assert_eq!(Act::CycleMode.context(), Some(WORKSPACE));
        assert_eq!(Act::Commit.context(), Some(WORKSPACE));
        assert_eq!(Act::Terminal.context(), Some(WORKSPACE));
        assert_eq!(Act::Command(Builtin::Exit).context(), None);
        assert_eq!(Act::Palette.context(), None);
    }
}
