//! The `@` file dialog (`app.md` §9.14), headless: its board over the
//! session, the keys that drive it (`↑↓`, `space`, `←→`, `enter`, `esc`), the
//! files chosen as escaped `@path` mentions, and, against the real agent, that the
//! model is sent what the mention names.

use crate::Settle as _;
use std::path::Path;
use std::time::{Duration, Instant};

use agent::file_picker::FileEntry;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, Entity, HeadlessAppContext, SharedString};
use lulu_app::facts::Facts;
use lulu_app::views::Workspace;

use super::composer::{board_config, save, window};

fn entry(path: &str, is_dir: bool) -> FileEntry {
    FileEntry {
        rel_path: path.to_string(),
        name: path.rsplit('/').next().unwrap_or(path).to_string(),
        is_dir,
        // A size to read on the right of a file's row, the same on every run.
        len: if is_dir {
            0
        } else {
            1_000 + 211 * path.len() as u64
        },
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
) -> (gpui_kit::AnyWindowHandle, Entity<Workspace>) {
    let config = board_config();
    let model = config.model.clone();
    let (handle, ws) = window(cx, Facts::new(config, model), dark);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_file_index(tree(), cx)));
    (handle, ws)
}

fn draft(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> String {
    cx.update(|cx| ws.read(cx).draft(cx))
}

fn rows(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> Vec<String> {
    cx.update(|cx| ws.read(cx).file_rows())
}

fn open(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> bool {
    cx.update(|cx| ws.read(cx).files_open())
}

/// The Files board: `@clients/cli/src/tu` typed in a message, the dialog over
/// the session shaped like the palette. The filter is first and largest, the
/// folder it is in a muted prefix before what is typed, the names that start
/// with it first (a folder among them), the matched letters in `accent` bold
/// and the folder each sits in muted, `folder · N files` or a size on the
/// right, two rows selected and the workspace, the count and the keys in the
/// footer.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let (handle, ws) = picker_window(&mut cx, dark);
    // The editor's change event reaches the window once the update that typed
    // has ended, so the typing and what it opened are two updates.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("where is the picker drawn? @clients/cli/src/tu", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for part in [
            "files",
            "files-filter",
            "files-folder",
            "files-list",
            "files-foot",
            "files-where",
        ] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        assert!(
            window.try_find("files-title").is_none(),
            "no title row: the filter is the first thing"
        );
        let panel = window.find("files").bounds();
        let filter = window.find("files-filter").bounds();
        let list = window.find("files-list").bounds();
        let foot = window.find("files-foot").bounds();
        assert!(filter.top() <= panel.top() + px(2.), "the filter is first");
        assert!(
            filter.bottom() <= list.top() + px(1.),
            "the list follows it"
        );
        assert!(list.bottom() <= foot.top() + px(1.), "the footer is last");
        for path in [
            "clients/cli/src/tui",
            "clients/cli/src/tui.rs",
            "clients/cli/src/turn.rs",
            "clients/cli/src/status.rs",
        ] {
            assert!(
                window
                    .try_find(SharedString::from(format!("files-row-{path}")))
                    .is_some(),
                "{path} is a row"
            );
        }
        assert!(window.try_find("popover").is_none(), "it is not a popover");
        // The first and the third row, selected.
        window.press("space", cx);
        window.press("down", cx);
        window.press("down", cx);
        window.press("space", cx);
        window.press("up", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        files_filter(&mut cx, &ws),
        "clients/cli/src/tu",
        "typed after the @, in the dialog"
    );
    assert_eq!(picked(&mut cx, &ws).len(), 2);
    assert_eq!(
        draft(&mut cx, &ws),
        "where is the picker drawn? @clients/cli/src/tu",
        "typed whole it is a mention already there, its words the filter; the space keys after it went to the dialog, not the composer"
    );
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-files", dark),
    );
}

fn files_filter(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> String {
    cx.update(|cx| ws.read(cx).files_filter())
}

fn picked(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> Vec<String> {
    cx.update(|cx| ws.read(cx).files_picked())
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
/// the editor's change event reaches the window before the next key (and an
/// `@` hands the keyboard to the dialog before what follows it).
fn type_in(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle, text: &str) {
    for ch in text.chars() {
        cx.update_window(handle, |_, window, cx| {
            window.input(&ch.to_string(), cx);
            window.render_frame(cx);
        })
        .unwrap();
    }
}

/// `@` opens the dialog with the keyboard: its own filter narrows the list
/// and the composer's text does not change; `→` goes into a folder and `←`
/// up; `enter` on a file writes it with a space after; `esc` closes it with
/// the text as it was and it stays closed for that mention.
pub(crate) fn keys(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "@");
    assert!(open(&mut cx, &ws), "@ opens it");
    assert_eq!(
        rows(&mut cx, &ws),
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

    // `→` goes into the focused folder, `↓` moves, `→` again goes in.
    press(&mut cx, handle, &["right"]);
    assert_eq!(files_filter(&mut cx, &ws), "clients/");
    assert_eq!(rows(&mut cx, &ws), ["clients/app/", "clients/cli/"]);
    press(&mut cx, handle, &["down", "right"]);
    assert_eq!(files_filter(&mut cx, &ws), "clients/cli/");
    // `←` goes up, one folder at a time.
    press(&mut cx, handle, &["left"]);
    assert_eq!(files_filter(&mut cx, &ws), "clients/");
    press(&mut cx, handle, &["left"]);
    assert_eq!(files_filter(&mut cx, &ws), "");
    assert_eq!(draft(&mut cx, &ws), "@", "the composer was not typed in");

    // Typing is the dialog's filter; `enter` on a file writes it and a space.
    type_in(&mut cx, handle, "clients/cli/src/tui.");
    assert_eq!(rows(&mut cx, &ws), ["clients/cli/src/tui.rs"]);
    press(&mut cx, handle, &["backspace", "."]);
    press(&mut cx, handle, &["enter"]);
    assert_eq!(draft(&mut cx, &ws), "@clients/cli/src/tui.rs ");
    assert!(!open(&mut cx, &ws), "inserting closes it");
    cx.update(|cx| assert!(ws.read(cx).conversation.turns().is_empty(), "nothing sent"));

    // `esc` closes it, the text stays, and typing on in the same mention does
    // not open it again; a new `@` does.
    type_in(&mut cx, handle, "and @READ");
    assert!(open(&mut cx, &ws), "a new @ opens it");
    assert_eq!(
        files_filter(&mut cx, &ws),
        "READ",
        "typed after the @, in the dialog"
    );
    press(&mut cx, handle, &["escape"]);
    assert!(!open(&mut cx, &ws), "esc closed it");
    assert_eq!(
        draft(&mut cx, &ws),
        "@clients/cli/src/tui.rs and @READ",
        "what was typed after the @ is written back"
    );
    type_in(&mut cx, handle, "x");
    assert!(!open(&mut cx, &ws), "the same mention stays closed");
    assert_eq!(draft(&mut cx, &ws), "@clients/cli/src/tui.rs and @READx");
    // An `@` inside a word is an address, not a mention.
    type_in(&mut cx, handle, " me@");
    assert!(!open(&mut cx, &ws), "me@ is not a mention");
}

/// `space` selects any number of files and folders; `enter` writes them all,
/// in the order they were chosen, in place of the `@`, and the text after it
/// stays. A click on a row selects it too.
pub(crate) fn several(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "compare @READ");
    // `README.md` first, then `Cargo.toml` by a click, then a folder.
    press(&mut cx, handle, &["space"]);
    cx.update_window(handle, |_, window, cx| {
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.click("files-row-Cargo.toml", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(
        &mut cx,
        handle,
        &["up", "up", "up", "up", "up", "up", "right"],
    );
    assert_eq!(files_filter(&mut cx, &ws), "clients/");
    press(&mut cx, handle, &["space"]);
    assert_eq!(
        picked(&mut cx, &ws),
        ["README.md", "Cargo.toml", "clients/app"],
        "in the order they were chosen"
    );
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("files-where").is_some());
    })
    .unwrap();
    press(&mut cx, handle, &["enter"]);
    assert_eq!(
        draft(&mut cx, &ws),
        "compare @README.md @Cargo.toml @clients/app/ ",
        "all of them, the folder with its slash"
    );
    assert!(!open(&mut cx, &ws));
}

/// A name with a space is written `\ ` so the loader reads it; the dialog
/// finds it again by the name as it is.
pub(crate) fn spaces(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "@notes/pl");
    assert_eq!(rows(&mut cx, &ws), ["notes/plan notes.md"]);
    press(&mut cx, handle, &["enter"]);
    assert_eq!(draft(&mut cx, &ws), "@notes/plan\\ notes.md ");
    // The agent reads this mention back to the same name.
    assert_eq!(
        agent::capabilities_core::attach::unescape("notes/plan\\ notes.md"),
        "notes/plan notes.md"
    );

    // A leading `~` is written `\~`, or the loader would read it as the home
    // folder.
    type_in(&mut cx, handle, "and @~");
    assert_eq!(rows(&mut cx, &ws), ["~$plan.docx"]);
    press(&mut cx, handle, &["enter"]);
    assert_eq!(
        draft(&mut cx, &ws),
        "@notes/plan\\ notes.md and @\\~$plan.docx "
    );
    assert_eq!(
        agent::capabilities_core::attach::unescape("\\~$plan.docx"),
        "~$plan.docx"
    );
}

/// The esc ladder's rung: with the dialog open `esc` closes only it, even over
/// a running turn; the next one, with nothing open, is the turn's (the rung is `agent::ladder`'s).
pub(crate) fn the_ladder(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("first", cx)));
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    type_in(&mut cx, handle, "@s");
    assert!(open(&mut cx, &ws));
    press(&mut cx, handle, &["escape"]);
    assert!(!open(&mut cx, &ws), "the dialog closed first");
    cx.update(|cx| {
        assert!(
            ws.read(cx).conversation.running(),
            "the turn was not stopped"
        );
    });
    assert_eq!(draft(&mut cx, &ws), "@s", "and the text is what was typed");
}

/// A question that arrives while the dialog is open does not take the
/// keyboard from it: the letters typed go to the filter, none of them answers
/// the question, and `enter` writes nothing for them. `esc` closes the dialog,
/// and then the question has the keyboard.
pub(crate) fn a_question_does_not_take_the_keyboard(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("first", cx)));
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    type_in(&mut cx, handle, "@");
    assert!(open(&mut cx, &ws));
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(vec![super::cards::approval(1, "c1")], cx);
        });
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    // `a` is Allow for this session, `y` Allow once, `enter` the focused
    // choice: none of them reaches the question (`zz` leaves no file for
    // `enter` to write).
    type_in(&mut cx, handle, "ayzz");
    press(&mut cx, handle, &["enter"]);
    cx.update(|cx| {
        assert!(
            ws.read(cx).conversation.question.is_some(),
            "the question is still unanswered"
        );
    });
    assert_eq!(
        files_filter(&mut cx, &ws),
        "ayzz",
        "the letters were the filter"
    );
    assert!(open(&mut cx, &ws));
    // `esc` closes the dialog, then the question has the keyboard.
    press(&mut cx, handle, &["escape"]);
    assert!(!open(&mut cx, &ws));
    cx.update(|cx| assert!(ws.read(cx).conversation.question.is_some()));
}

/// Only an edit that typed or pasted the `@` opens it: a caret that moves
/// into a mention already written, a message put into the box by code (a
/// recalled one) and typing on in a mention `esc` closed do not.
pub(crate) fn only_a_typed_at_opens_it(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "@READ");
    press(&mut cx, handle, &["enter"]);
    assert_eq!(draft(&mut cx, &ws), "@README.md ");
    assert!(!open(&mut cx, &ws));
    // `←` puts the caret before the space, against the mention: nothing opens.
    press(&mut cx, handle, &["left"]);
    assert!(!open(&mut cx, &ws), "a caret that moves opens nothing");
    // A message set by code that ends in a mention.
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.set_composer_text("see @READ", window, cx));
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    assert!(!open(&mut cx, &ws), "a recalled message opens nothing");
    assert_eq!(draft(&mut cx, &ws), "see @READ");
    // An address is not a mention.
    type_in(&mut cx, handle, " me@");
    assert!(!open(&mut cx, &ws));
}

/// `tab` writes the focused file alone, the caret against it; `backspace` on
/// an empty filter backs out of the dialog, the `@` kept, and the next one
/// takes the `@` away.
pub(crate) fn tab_and_backspace(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "@READ");
    press(&mut cx, handle, &["tab"]);
    assert_eq!(draft(&mut cx, &ws), "@README.md", "no space after");
    assert!(!open(&mut cx, &ws));
    type_in(&mut cx, handle, " @");
    assert!(open(&mut cx, &ws));
    press(&mut cx, handle, &["backspace"]);
    assert!(!open(&mut cx, &ws), "an empty filter: backspace backs out");
    assert_eq!(draft(&mut cx, &ws), "@README.md @", "the @ is kept");
    press(&mut cx, handle, &["backspace"]);
    assert_eq!(
        draft(&mut cx, &ws),
        "@README.md ",
        "and the next one removes it"
    );
}

/// What is after the `@` in the text stays, the caret ends after what was
/// written, and an `@` typed in front of a word replaces that whole word.
pub(crate) fn the_text_after_the_mention_stays(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "a b");
    press(&mut cx, handle, &["left"]);
    type_in(&mut cx, handle, "@");
    assert!(open(&mut cx, &ws), "an @ in front of a word opens it");
    press(&mut cx, handle, &["down", "down", "space", "enter"]);
    // `b` was the rest of the mention: it goes with it.
    let written = draft(&mut cx, &ws);
    assert!(
        written.starts_with("a @") && written.ends_with(' '),
        "{written}"
    );
    assert!(!written.contains(" b"), "{written}");
    // Typing goes on after what was written.
    type_in(&mut cx, handle, "and so on");
    assert!(
        draft(&mut cx, &ws).ends_with(" and so on"),
        "{}",
        draft(&mut cx, &ws)
    );
}

/// A double press on a row writes that row alone, whatever else is selected,
/// and goes into a folder; a press on the scrim closes the dialog as `esc`
/// does; another overlay opening closes it.
pub(crate) fn presses_and_other_overlays(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = picker_window(&mut cx, true);
    type_in(&mut cx, handle, "@");
    cx.update_window(handle, |_, window, cx| {
        window.click("files-row-README.md", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(picked(&mut cx, &ws), ["README.md"], "a press selects");
    cx.update_window(handle, |_, window, cx| {
        window.double_click("files-row-Cargo.toml", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        draft(&mut cx, &ws),
        "@Cargo.toml ",
        "that row alone: README.md was selected and is not written"
    );
    assert!(!open(&mut cx, &ws));
    // A folder is gone into by a double press.
    type_in(&mut cx, handle, "@");
    cx.update_window(handle, |_, window, cx| {
        window.double_click("files-row-clients", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(files_filter(&mut cx, &ws), "clients/");
    assert!(open(&mut cx, &ws));
    // The scrim.
    cx.update_window(handle, |_, window, cx| {
        window.click_at("files-scrim", gpui_kit::point(px(10.), px(10.)), cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!open(&mut cx, &ws), "a press on the scrim closed it");
    assert_eq!(
        draft(&mut cx, &ws),
        "@Cargo.toml @clients/",
        "the text as typed"
    );
    // The palette takes its place.
    type_in(&mut cx, handle, " @");
    assert!(open(&mut cx, &ws));
    press(&mut cx, handle, &["cmd-k"]);
    assert!(!open(&mut cx, &ws), "the palette closed it");
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    keys(context());
    a_question_does_not_take_the_keyboard(context());
    only_a_typed_at_opens_it(context());
    tab_and_backspace(context());
    the_text_after_the_mention_stays(context());
    presses_and_other_overlays(context());
    several(context());
    spaces(context());
    the_ladder(context());
}

/// Against the real agent: `@` reads the workspace through the SDK's walk, a
/// file picked with `enter` is the `@path` the model is sent the file behind.
pub(crate) fn then_pick_a_file_and_send(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    ws: &Entity<Workspace>,
    workspace: &Path,
    requests: &std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) {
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
    let turns_before = cx.update(|cx| ws.read(cx).conversation.turns().len());
    cx.update_window(handle, |_, window, cx| {
        // The steps before left the keyboard in the pane or the inspector.
        ws.update(cx, |ws, cx| ws.composer_takes_keyboard(window, cx));
        window.input("read @notes/pl", cx);
        window.render_frame(cx);
    })
    .unwrap();
    // The files are read off the window's thread; the row appears when they land.
    wait(
        cx,
        "the picker to list the file",
        Box::new({
            let ws = ws.clone();
            move |cx| cx.update(|cx| ws.read(cx).file_rows() == ["notes/plan notes.md"])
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
        cx.update(|cx| ws.read(cx).draft(cx)),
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
            let ws = ws.clone();
            move |cx| {
                cx.update(|cx| {
                    let state = ws.read(cx);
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
