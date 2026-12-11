//! Where two keymaps bind one chord, one of them runs and the other's item
//! does not, or both run. Every chord of the app's table, in each place the
//! keyboard can be, with the bindings of the components (the text box's, the
//! root's tab stops) loaded, runs its own item unless the table below says
//! the other one is meant.
//!
//! This reads the keymap, not what a handler does with the key: a binding
//! that is first runs first, and the next one runs too when its handler hands
//! the key on (a single line's `enter`, a box that is not searchable).

use gpui::{KeyContext, Keystroke, TestAppContext};
use lulu_app::keymap::{self, Do, BINDINGS};

/// Where the keyboard can be: the key contexts from the window's root down.
const PLACES: [(&str, &[&str]); 11] = [
    ("composer", &["Root", "Workspace", "Composer", "Input"]),
    ("a text box", &["Root", "Workspace", "Input"]),
    ("the window", &["Root", "Workspace"]),
    ("a popover", &["Root", "Workspace", "Popover"]),
    ("the trace plane", &["Root", "Workspace", "Trace"]),
    ("the review pane", &["Root", "Workspace", "Pane"]),
    ("the sidebar", &["Root", "Workspace", "Sidebar"]),
    (
        "the sidebar's search",
        &["Root", "Workspace", "Sidebar", "Input"],
    ),
    (
        "the commit message",
        &["Root", "Workspace", "Commit", "Input"],
    ),
    ("a text box in Settings", &["Root", "Settings", "Input"]),
    ("a text box in Help", &["Root", "Help", "Input"]),
];

/// Where a chord does not run the app's item, on purpose: the chord, the
/// place, and the binding that is first there.
const MEANT: [(&str, &str, &str); 14] = [
    // A text box outdents with it; the composer takes that and runs Cycle
    // mode itself, and elsewhere there is nothing to outdent.
    ("shift-tab", "composer", "input::OutdentInline"),
    ("shift-tab", "a text box", "input::OutdentInline"),
    ("shift-tab", "the sidebar's search", "input::OutdentInline"),
    ("shift-tab", "the commit message", "input::OutdentInline"),
    (
        "shift-tab",
        "a text box in Settings",
        "input::OutdentInline",
    ),
    ("shift-tab", "a text box in Help", "input::OutdentInline"),
    // In the sidebar it goes back along the rows: their key handler, or the
    // root's tab stops.
    ("shift-tab", "the sidebar", "root::TabPrev"),
    // The editor's replace, handed on by a box that is not searchable: the
    // window's Search sessions runs after it.
    ("cmd-shift-f", "composer", "input::Replace"),
    ("cmd-shift-f", "a text box", "input::Replace"),
    ("cmd-shift-f", "the sidebar's search", "input::Replace"),
    ("cmd-shift-f", "the commit message", "input::Replace"),
    // `⌘⏎` is a text box's own: a newline in the composer, the line's
    // `PressEnter`; the window's Commit does not run with it.
    ("cmd-enter", "composer", BOX_CMD_ENTER),
    ("cmd-enter", "a text box", BOX_CMD_ENTER),
    ("cmd-enter", "the sidebar's search", BOX_CMD_ENTER),
];

/// What runs first for a chord bound to nothing, in [`MEANT`].
const NOTHING: &str = "nothing";

/// What a text box binds `cmd-enter` to. The box's own is `secondary-enter`:
/// `⌘⏎` on a Mac, `ctrl-enter` elsewhere, where `cmd` is the super key and
/// the box binds nothing to it, so with the window's Commit taken away
/// there the chord is nobody's.
const BOX_CMD_ENTER: &str = if cfg!(target_os = "macos") {
    "input::Enter"
} else {
    NOTHING
};

/// The chords whose item must not run behind the box's own either.
const NOT_BEHIND: [&str; 1] = ["cmd-enter"];

/// Where a chord's item must not run at all: the place's own keys take it.
const NOT_HERE: [(&str, &str); 1] = [("shift-tab", "the sidebar")];

#[gpui::test]
fn no_chord_of_the_app_is_taken_or_doubled_by_another_binding(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        keymap::bind(cx);
    });
    let mut wrong = Vec::new();
    cx.update(|cx| {
        let table = cx.key_bindings();
        for binding in BINDINGS {
            for chord in binding.chords {
                let stroke = Keystroke::parse(chord.stroke).unwrap();
                for (place, stack) in PLACES {
                    // The sheets are drawn beside the window's own context: its
                    // chords are not heard while one has the keyboard.
                    if stack[1] != "Workspace" && chord.act.context() == Some(keymap::WORKSPACE) {
                        continue;
                    }
                    let contexts: Vec<KeyContext> = stack
                        .iter()
                        .map(|name| KeyContext::parse(name).unwrap())
                        .collect();
                    let (found, _) = table
                        .borrow()
                        .bindings_for_input(std::slice::from_ref(&stroke), &contexts);
                    let runs = |found: &gpui::KeyBinding| {
                        found
                            .action()
                            .as_any()
                            .downcast_ref::<Do>()
                            .is_some_and(|run| run.0 == chord.act)
                    };
                    let name = found.first().map_or(NOTHING, |first| first.action().name());
                    let meant = MEANT
                        .iter()
                        .any(|(key, at, by)| *key == chord.stroke && *at == place && *by == name);
                    let Some(first) = found.first() else {
                        if !meant {
                            wrong.push(format!("{} in {place} is bound to nothing", chord.stroke));
                        }
                        continue;
                    };
                    if !runs(first) && !meant {
                        wrong.push(format!("{} in {place} is {name}'s", chord.stroke));
                    }
                    if NOT_HERE.contains(&(chord.stroke, place)) && found.iter().any(runs) {
                        wrong.push(format!(
                            "{} in {place} runs the window's item",
                            chord.stroke
                        ));
                    }
                    if meant && NOT_BEHIND.contains(&chord.stroke) && found.iter().any(runs) {
                        wrong.push(format!(
                            "{} in {place} runs {name}, then the window's item",
                            chord.stroke
                        ));
                    }
                }
            }
        }
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
}
