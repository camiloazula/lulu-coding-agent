//! The `@` file picker (`app.md` §9.14), headless: its board over the
//! composer, the keys that drive it (`↑↓`, `tab`, `enter`, `esc`), a chosen
//! file as an escaped `@path` mention, and, against the real agent, that the
//! model is sent what the mention names.

use std::path::Path;
use std::time::{Duration, Instant};

use agent::file_picker::FileEntry;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, HeadlessAppContext, SharedString};
use lulu_app::facts::Facts;
use lulu_app::views::Workspace;

use super::composer::{board_config, save, window};

fn entry(path: &str, is_dir: bool) -> FileEntry {
    FileEntry {
        rel_path: path.to_string(),
        name: path.rsplit('/').next().unwrap_or(path).to_string(),
        is_dir,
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
            "clients/cli/src/tui.rs",
            "clients/cli/src/tui/mod.rs",
            "clients/cli/src/tui/typed.rs",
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

fn picker_window(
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

/// The Files board: `@tui` typed in a message, the picker over the composer
/// listing the names that start with it first, a folder among them, the rest with the matched part bold and the
/// folder each sits in muted, the keys on its last row.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let (handle, ws) = picker_window(&mut cx, dark);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("where is the picker drawn? @tui", cx);
        window.render_frame(cx);
        for part in ["files", "files-title", "files-list", "files-foot"] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        for path in [
            "clients/cli/src/tui",
            "docs/design/tui.md",
            "clients/cli/src/tui/mod.rs",
        ] {
            assert!(
                window
                    .try_find(SharedString::from(format!("files-row-{path}")))
                    .is_some(),
                "{path} is a row"
            );
        }
        assert!(window.try_find("popover").is_none(), "it is not a popover");
    })
    .unwrap();
    let listed = rows(&mut cx, &ws);
    assert!(
        listed.contains(&"clients/cli/src/tui/".to_string()),
        "the folder ends in /: {listed:?}"
    );
    assert!(listed.contains(&"docs/design/tui.md".to_string()));
    assert_eq!(
        draft(&mut cx, &ws),
        "where is the picker drawn? @tui",
        "typing landed in the composer"
    );
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-files", dark),
    );
}

/// `↑↓` move over the rows, `tab` inserts the focused one against the caret,
/// `enter` inserts it and a space, a folder goes in and keeps the picker open,
/// `esc` closes it with the text kept and typing opens it again.
pub(crate) fn keys(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("@", cx);
        window.render_frame(cx);
    })
    .unwrap();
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

    // A folder: `tab` writes it with a slash and the picker goes into it.
    cx.update_window(handle, |_, window, cx| {
        window.press("tab", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(draft(&mut cx, &ws), "@clients/");
    assert_eq!(rows(&mut cx, &ws), ["clients/app/", "clients/cli/"]);

    // `↓` moves the focus, `enter` takes that row.
    cx.update_window(handle, |_, window, cx| {
        window.press("down", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(draft(&mut cx, &ws), "@clients/cli/");
    assert!(open(&mut cx, &ws), "a folder keeps it open");
    // A file: `enter` adds a space and closes it; the text is not sent.
    cx.update_window(handle, |_, window, cx| {
        window.input("src/tui.", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(rows(&mut cx, &ws), ["clients/cli/src/tui.rs"]);
    cx.update_window(handle, |_, window, cx| {
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(draft(&mut cx, &ws), "@clients/cli/src/tui.rs ");
    assert!(!open(&mut cx, &ws), "a file closes it");
    cx.update(|cx| assert!(ws.read(cx).conversation.turns().is_empty(), "nothing sent"));

    // `esc` closes it, the text stays; the first press does not arm the clear.
    cx.update_window(handle, |_, window, cx| {
        window.input("and @READ", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(rows(&mut cx, &ws), ["README.md"]);
    cx.update_window(handle, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("files").is_none(), "esc closed it");
    })
    .unwrap();
    assert_eq!(draft(&mut cx, &ws), "@clients/cli/src/tui.rs and @READ");
    cx.update_window(handle, |_, window, cx| {
        window.input("M", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(open(&mut cx, &ws), "typing opens it again");
    cx.update_window(handle, |_, window, cx| {
        window.press("tab", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        draft(&mut cx, &ws),
        "@clients/cli/src/tui.rs and @README.md"
    );
    // As in the TUI, a file chosen with `tab` is `@path` against the caret, still
    // a mention, so the picker goes on listing it until the text moves on.
    assert!(open(&mut cx, &ws), "tab on a file leaves it listed");
    assert_eq!(rows(&mut cx, &ws), ["README.md"]);
    cx.update_window(handle, |_, window, cx| {
        window.input(" ", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!open(&mut cx, &ws), "a space ends the mention");
}

/// `shift+enter` is a new line even with the picker open, as in the TUI: it
/// is not a choice.
pub(crate) fn shift_enter(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("@READ", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(open(&mut cx, &ws));
    cx.update_window(handle, |_, window, cx| {
        window.press("shift-enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(draft(&mut cx, &ws), "@READ\n", "a new line, nothing chosen");
}

/// A name with a space is written `\ ` so the loader reads it; the picker
/// finds it again by the name as it is.
pub(crate) fn spaces(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("@notes/pl", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(rows(&mut cx, &ws), ["notes/plan notes.md"]);
    cx.update_window(handle, |_, window, cx| {
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(draft(&mut cx, &ws), "@notes/plan\\ notes.md ");
    // The agent reads this mention back to the same name.
    assert_eq!(
        agent::capabilities_core::attach::unescape("notes/plan\\ notes.md"),
        "notes/plan notes.md"
    );

    // A leading `~` is written `\~`, or the loader would read it as the home
    // folder.
    cx.update_window(handle, |_, window, cx| {
        window.input("and @~", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(rows(&mut cx, &ws), ["~$plan.docx"]);
    cx.update_window(handle, |_, window, cx| {
        window.press("tab", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        draft(&mut cx, &ws),
        "@notes/plan\\ notes.md and @\\~$plan.docx"
    );
    assert_eq!(
        agent::capabilities_core::attach::unescape("\\~$plan.docx"),
        "~$plan.docx"
    );
}

/// The esc ladder's rung: with the picker open `esc` closes only it, even over
/// a running turn; the next one, with nothing open, is the turn's (the rung is `agent::ladder`'s).
pub(crate) fn the_ladder(mut cx: HeadlessAppContext) {
    let (handle, ws) = picker_window(&mut cx, true);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("first", cx)));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("@s", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(open(&mut cx, &ws));
    cx.update_window(handle, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!open(&mut cx, &ws), "the picker closed first");
    cx.update(|cx| {
        assert!(
            ws.read(cx).conversation.running(),
            "the turn was not stopped"
        );
    });
    assert_eq!(draft(&mut cx, &ws), "@s", "and the text stayed");
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    for size in [(1440., 900.), (1100., 640.)] {
        overlays_stay_in_the_window(context(), size);
    }
    keys(context());
    spaces(context());
    shift_enter(context());
    the_ladder(context());
}

/// Every overlay is centred over the session and inside the window, under the
/// strip, at any size the window can have (`app.md` §9.12): the model popover
/// with its lists, the context inspector and the file picker.
fn overlays_stay_in_the_window(mut cx: HeadlessAppContext, (width, height): (f32, f32)) {
    use gpui_kit::{px, size};
    let (handle, _) = picker_window(&mut cx, true);
    cx.update_window(handle, |_, window, cx| {
        window.resize(size(px(width), px(height)));
        window.bounds_changed(cx);
        window.render_frame(cx);
    })
    .unwrap();
    // `part` is the panel's id, `open` what opens it.
    let inside = |cx: &mut HeadlessAppContext, part: &'static str| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let panel = window.find(part).bounds();
            let (top, bottom) = (panel.origin.y.as_f32(), panel.bottom().as_f32());
            let what = format!("{part} at {width} × {height}: {top}..{bottom}");
            assert!(top >= 34. + 24. - 0.5, "{what} is under the strip");
            assert!(bottom <= height - 24. + 0.5, "{what} is inside the window");
            assert!(panel.right().as_f32() <= width, "{what} is inside, across");
            // Centred on the session: the middle of the room under the strip.
            let middle = f32::midpoint(top, bottom);
            assert!(
                (middle - f32::midpoint(34., height)).abs() <= 1.,
                "{what} is centred"
            );
        })
        .unwrap();
    };
    cx.update_window(handle, |_, window, cx| {
        window.click("fact-model", cx);
    })
    .unwrap();
    inside(&mut cx, "popover");
    cx.update_window(handle, |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.update_window(handle, |_, window, cx| window.click("meter", cx))
        .unwrap();
    inside(&mut cx, "inspector");
    cx.update_window(handle, |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.input("where is the picker drawn? @", cx);
    })
    .unwrap();
    inside(&mut cx, "files");
}

/// Against the real agent: `@` reads the workspace through the SDK's walk, a
/// file picked with `tab` is the `@path` the model is sent the file behind.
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
            cx.run_until_parked();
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
        window.press("tab", cx);
        window.render_frame(cx);
        window.input(" and say what it holds", cx);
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
