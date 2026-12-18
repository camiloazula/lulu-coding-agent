//! What GPUI is handed: every chord of the table in its context, and the
//! keys taken away or settled where a widget binds its own.

use gpui_kit::{App, KeyBinding};

use super::{Act, Do, BINDINGS, COMMIT, DO, HELP, SETTINGS, SIDEBAR, TERMINAL, WORKSPACE};
use crate::history::Way;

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
    // `⇥` and `⇧⇥` in the sidebar go along its rows (a key handler of
    // theirs): the window's tab stops and its Cycle mode, bound beneath it,
    // are taken away here. A text box under it (the search field, a rename)
    // is deeper, and keeps its own first.
    cx.bind_keys([
        KeyBinding::new("tab", gpui_kit::Unbind("root::Tab".into()), Some(SIDEBAR)),
        KeyBinding::new(
            "shift-tab",
            gpui_kit::Unbind("root::TabPrev".into()),
            Some(SIDEBAR),
        ),
        KeyBinding::new("shift-tab", gpui_kit::Unbind(DO.into()), Some(SIDEBAR)),
    ]);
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
