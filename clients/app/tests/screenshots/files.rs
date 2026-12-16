//! The `@` list (`app.md` §9.14), headless: its board over the composer, the
//! keys that drive it while the text keeps the keyboard (`↑↓`, `enter`, `⇥`,
//! `esc`), the files chosen as escaped `@path` mentions, and, against the
//! real agent, that the model is sent what the mention names.

use crate::Settle as _;
use std::path::Path;
use std::time::{Duration, Instant};

use agent::file_picker::FileEntry;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, HeadlessAppContext, SharedString};
use lulu_app::facts::Facts;
use lulu_app::views::SessionView;

use super::composer::{board_config, save, window};
use super::live::LiveWindow;

fn entry(path: &str, is_dir: bool) -> FileEntry {
    FileEntry {
        rel_path: path.to_string(),
        name: path.rsplit('/').next().unwrap_or(path).to_string(),
        is_dir,
        len: 0,
    }
}

/// The workspace the board lists: lulu's own shape, and a folder and a file
/// with a space in their names.
fn tree() -> Vec<FileEntry> {
    let mut all: Vec<FileEntry> = [
        "clients",
        "clients/app",
        "clients/app/src",
        "clients/cli",
        "clients/cli/src",
        "clients/cli/src/tui",
        "docs",
        "docs/design",
        "notes",
        "sdk",
    ]
    .into_iter()
    .map(|path| entry(path, true))
    .collect();
    all.extend(
        [
            "clients/app/src/composer.rs",
            "clients/cli/src/layout.rs",
            "clients/cli/src/status.rs",
            "clients/cli/src/tui.rs",
            "clients/cli/src/tui/mod.rs",
            "clients/cli/src/tui/typed.rs",
            "clients/cli/src/turn.rs",
            "clients/cli/src/tui/file_picker_overlay.rs",
            "docs/design/app.md",
            "docs/design/tui.md",
            "notes/plan notes.md",
            "Cargo.toml",
            "README.md",
            "~$plan.docx",
        ]
        .into_iter()
        .map(|path| entry(path, false)),
    );
    all
}

pub(crate) fn picker_window(
    cx: &mut HeadlessAppContext,
    dark: bool,
) -> (gpui_kit::AnyWindowHandle, Entity<SessionView>) {
    let config = board_config();
    let model = config.model.clone();
    let (handle, session_view) = window(cx, Facts::new(config, model), dark);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_file_index(tree(), cx);
        });
    });
    (handle, session_view)
}

fn draft(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> String {
    cx.update(|cx| session_view.read(cx).draft(cx))
}

fn rows(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> Vec<String> {
    cx.update(|cx| session_view.read(cx).file_rows())
}

fn open(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> bool {
    cx.update(|cx| session_view.read(cx).files_open())
}

fn focus(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> usize {
    cx.update(|cx| session_view.read(cx).file_focus())
}

/// The Files board: `@clients/cli/src/tu` typed in a message, the list over
/// the composer's top edge as the `/` list is, no filter or footer of its
/// own: the names that start with it first (a folder among them), each with
/// its icon, the matched letters in `accent` bold and the folder each sits in
/// muted, the second row focused.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let (handle, session_view) = picker_window(&mut cx, dark);
    // The editor's change event reaches the window once the update that typed
    // has ended, so the typing and what it showed are two updates.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("where is the picker drawn? @clients/cli/src/tu", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("down", cx);
        window.render_frame(cx);
        let list = window.find("files").bounds();
        let composer = window.find("composer").bounds();
        assert!(
            list.bottom() <= composer.top(),
            "over the composer's top edge"
        );
        for gone in ["files-filter", "files-foot", "files-scrim"] {
            assert!(
                window.try_find(gone).is_none(),
                "no {gone}: the text is the filter"
            );
        }
        for path in [
            "clients/cli/src/tui",
            "clients/cli/src/tui.rs",
            "clients/cli/src/turn.rs",
        ] {
            assert!(
                window
                    .try_find(SharedString::from(format!("files-row-{path}")))
                    .is_some(),
                "{path} is a row"
            );
        }
    })
    .unwrap();
    assert_eq!(focus(&mut cx, &session_view), 1, "↓ moved the focus");
    assert_eq!(
        draft(&mut cx, &session_view),
        "where is the picker drawn? @clients/cli/src/tu",
        "the keys moved the list, the text is as typed"
    );
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-files", dark),
    );
}

fn press(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle, keys: &[&str]) {
    cx.update_window(handle, |_, window, cx| {
        for key in keys {
            window.press(key, cx);
        }
        window.render_frame(cx);
    })
    .unwrap();
}

/// Type `text` as a person does: a key at a time, each its own update, so
/// the editor's change event reaches the window before the next key.
fn type_in(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle, text: &str) {
    for ch in text.chars() {
        cx.update_window(handle, |_, window, cx| {
            window.input(&ch.to_string(), cx);
            window.render_frame(cx);
        })
        .unwrap();
    }
}

/// `@` shows the list and the text keeps the keyboard: what is typed after
/// the `@` narrows it; `enter` on a folder writes it with its `/` and the list
/// goes on inside it; `enter` on a file writes it with a space and the list
/// goes; `esc` hides it until the text changes; an `@` inside a word is an
/// address.
pub(crate) fn keys(mut cx: HeadlessAppContext) {
    let (handle, session_view) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "@");
    assert!(open(&mut cx, &session_view), "@ shows it");
    assert_eq!(
        rows(&mut cx, &session_view),
        [
            "clients/",
            "docs/",
            "notes/",
            "sdk/",
            "Cargo.toml",
            "README.md",
            "~$plan.docx"
        ],
        "the top level, folders first"
    );
    assert_eq!(draft(&mut cx, &session_view), "@", "typed in the text");

    // `enter` on a folder: `@clients/`, and the list is inside it.
    press(&mut cx, handle, &["enter"]);
    assert_eq!(draft(&mut cx, &session_view), "@clients/");
    assert_eq!(
        rows(&mut cx, &session_view),
        ["clients/app/", "clients/cli/"]
    );
    // `↓` moves, `enter` goes on into `cli/`.
    press(&mut cx, handle, &["down", "enter"]);
    assert_eq!(draft(&mut cx, &session_view), "@clients/cli/");

    // Typing narrows it; `enter` on a file writes it and a space, and the
    // list goes.
    type_in(&mut cx, handle, "src/tui.");
    assert_eq!(rows(&mut cx, &session_view), ["clients/cli/src/tui.rs"]);
    press(&mut cx, handle, &["enter"]);
    assert_eq!(draft(&mut cx, &session_view), "@clients/cli/src/tui.rs ");
    assert!(!open(&mut cx, &session_view), "the mention is finished");
    cx.update(|cx| {
        assert!(
            session_view.read(cx).conversation.turns().is_empty(),
            "nothing sent"
        );
    });

    // `esc` hides it and keeps the text; the next edit shows it again.
    type_in(&mut cx, handle, "and @READ");
    assert!(open(&mut cx, &session_view), "a new @ shows it");
    press(&mut cx, handle, &["escape"]);
    assert!(!open(&mut cx, &session_view), "esc hid it");
    assert_eq!(
        draft(&mut cx, &session_view),
        "@clients/cli/src/tui.rs and @READ"
    );
    press(&mut cx, handle, &["backspace"]);
    assert!(open(&mut cx, &session_view), "an edit shows it again");
    // A space finishes the mention.
    type_in(&mut cx, handle, " ");
    assert!(!open(&mut cx, &session_view));
    // An `@` inside a word is an address, not a mention.
    type_in(&mut cx, handle, "me@");
    assert!(!open(&mut cx, &session_view), "me@ is not a mention");
}

/// `⇥` writes the focused file with the caret against it, no space; a press
/// on a row writes it as `enter` does, a folder's lists inside it; the text
/// after the mention stays.
pub(crate) fn tab_and_presses(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "@READ");
    press(&mut cx, handle, &["tab"]);
    assert_eq!(
        draft(&mut cx, &session_view),
        "@README.md",
        "no space after"
    );

    // A press, in front of a word: the word stays after the mention.
    cx.update_window(handle, |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text("", window, cx);
        });
    })
    .unwrap();
    type_in(&mut cx, handle, "a b");
    press(&mut cx, handle, &["left"]);
    type_in(&mut cx, handle, "@");
    assert!(
        open(&mut cx, &session_view),
        "an @ that starts a word shows it"
    );
    cx.update_window(handle, |_, window, cx| {
        window.click("files-row-README.md", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(draft(&mut cx, &session_view), "a @README.md b");
    type_in(&mut cx, handle, "and ");
    assert_eq!(
        draft(&mut cx, &session_view),
        "a @README.md and b",
        "the caret was after it"
    );

    // A press on a folder lists inside it.
    type_in(&mut cx, handle, "@");
    cx.update_window(handle, |_, window, cx| {
        window.click("files-row-clients", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(open(&mut cx, &session_view));
    assert_eq!(
        rows(&mut cx, &session_view),
        ["clients/app/", "clients/cli/"]
    );
}

/// A name with a space is written `\ ` so the loader reads it; the list
/// finds it again by the name as it is.
pub(crate) fn spaces(mut cx: HeadlessAppContext) {
    let (handle, session_view) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "@notes/pl");
    assert_eq!(rows(&mut cx, &session_view), ["notes/plan notes.md"]);
    press(&mut cx, handle, &["enter"]);
    assert_eq!(draft(&mut cx, &session_view), "@notes/plan\\ notes.md ");
    // The agent reads this mention back to the same name.
    assert_eq!(
        agent::capabilities_core::attach::unescape("notes/plan\\ notes.md"),
        "notes/plan notes.md"
    );

    // A leading `~` is written `\~`, or the loader would read it as the home
    // folder.
    type_in(&mut cx, handle, "and @~");
    assert_eq!(rows(&mut cx, &session_view), ["~$plan.docx"]);
    press(&mut cx, handle, &["enter"]);
    assert_eq!(
        draft(&mut cx, &session_view),
        "@notes/plan\\ notes.md and @\\~$plan.docx "
    );
    assert_eq!(
        agent::capabilities_core::attach::unescape("\\~$plan.docx"),
        "~$plan.docx"
    );
}

/// The esc ladder: with the list up `esc` hides only it, even over a running
/// turn.
pub(crate) fn the_ladder(mut cx: HeadlessAppContext) {
    let (handle, session_view) = picker_window(&mut cx, true);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.begin_turn("first", cx));
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    type_in(&mut cx, handle, "@s");
    assert!(open(&mut cx, &session_view));
    press(&mut cx, handle, &["escape"]);
    assert!(!open(&mut cx, &session_view), "the list went first");
    cx.update(|cx| {
        assert!(
            session_view.read(cx).conversation.running(),
            "the turn was not stopped"
        );
    });
    assert_eq!(
        draft(&mut cx, &session_view),
        "@s",
        "and the text is what was typed"
    );
}

/// A question that arrives takes the list away (the composer waits on it);
/// another overlay opening does too.
pub(crate) fn a_question_and_other_overlays(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = picker_window(&mut cx, true);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.begin_turn("first", cx));
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    type_in(&mut cx, handle, "@");
    assert!(open(&mut cx, &session_view));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(vec![super::cards::approval(1, "c1")], cx);
        });
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    assert!(!open(&mut cx, &session_view), "the question took it away");
    cx.update(|cx| assert!(session_view.read(cx).conversation.question.is_some()));

    // The palette takes its place.
    let (handle, session_view) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "@");
    assert!(open(&mut cx, &session_view));
    press(&mut cx, handle, &["cmd-k"]);
    assert!(!open(&mut cx, &session_view), "the palette closed it");
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    keys(context());
    tab_and_presses(context());
    spaces(context());
    the_ladder(context());
    a_question_and_other_overlays(context());
}

/// Against the real agent: `@` reads the workspace through the SDK's walk, a
/// file picked with `enter` is the `@path` the model is sent the file behind.
pub(crate) fn then_pick_a_file_and_send(live: &mut LiveWindow<'_>) {
    let cx = &mut *live.cx;
    let handle = live.handle;
    let session_view = &live.session_view;
    let workspace = live.workspace.as_path();
    let requests = &live.requests;
    const MARKER: &str = "picker-marker-7731";
    std::fs::create_dir_all(workspace.join("notes")).unwrap();
    std::fs::write(
        workspace.join("notes/plan notes.md"),
        format!("The plan: {MARKER}.\n"),
    )
    .unwrap();
    let wait = |cx: &mut HeadlessAppContext,
                what: &str,
                mut ready: Box<dyn FnMut(&mut HeadlessAppContext) -> bool>| {
        let started = Instant::now();
        while !ready(cx) {
            std::thread::sleep(Duration::from_millis(20));
            cx.settle();
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            assert!(
                started.elapsed() < super::live::DEADLINE,
                "timed out waiting for {what}"
            );
        }
    };
    let turns_before = cx.update(|cx| session_view.read(cx).conversation.turns().len());
    cx.update_window(handle, |_, window, cx| {
        // The steps before left the keyboard in the pane.
        session_view.update(cx, |session_view, cx| {
            session_view.composer_takes_keyboard(window, cx);
        });
        window.input("read @notes/pl", cx);
        window.render_frame(cx);
    })
    .unwrap();
    // The files are read off the window's thread; the row appears when they land.
    wait(
        cx,
        "the picker to list the file",
        Box::new({
            let session_view = session_view.clone();
            move |cx| cx.update(|cx| session_view.read(cx).file_rows() == ["notes/plan notes.md"])
        }),
    );
    cx.update_window(handle, |_, window, cx| {
        window.press("enter", cx);
        window.render_frame(cx);
        window.input("and say what it holds", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| session_view.read(cx).draft(cx)),
        "read @notes/plan\\ notes.md and say what it holds"
    );
    cx.update_window(handle, |_, window, cx| {
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(
        cx,
        "the turn with the mention",
        Box::new({
            let session_view = session_view.clone();
            move |cx| {
                cx.update(|cx| {
                    let state = session_view.read(cx);
                    !state.conversation.running()
                        && state.conversation.turns().len() == turns_before + 1
                })
            }
        }),
    );
    let sent = requests.lock().unwrap().clone();
    let body = sent.last().unwrap();
    assert!(
        body.contains(MARKER),
        "the model is sent the file the mention names: {body}"
    );
}
