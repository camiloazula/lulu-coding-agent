//! The keymap's table: a chord and a row, [`BINDINGS`] in Help's order,
//! and the labels a row is shown by.

use agent::commands::Builtin;

use super::{Act, Context, TextStep};
use crate::history::Way;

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
