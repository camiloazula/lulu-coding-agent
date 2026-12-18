//! The file viewer (`docs/design/app.md` §14): a click on a path in the
//! transcript (a code span of an answer, a step's target) opens the file in
//! the pane's Files tab, a sub-tab per file, read-only, in syntax colours with line
//! numbers, the line a link names in view as the current line; the head's Open in editor hands the file to the
//! editor; a file that is gone, binary or too large says so on one line.

use crate::Settle as _;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{point, px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::platform::Launched;
use lulu_app::views::{SessionView, ShownFile, Tab};

use super::boards::{capture, done, play, read, read_end, repo, rows_of, text, wait, Beat};

/// The file the answer links, at the line it names.
const BRIDGE: &str = "src/bridge.rs";
const LINE: usize = 81;

/// What the board's file holds: enough Rust that the linked line is below
/// the first screen of the pane.
fn bridge_source() -> String {
    let mut source = String::from(
        "//! The bridge between the window and the runtime.\n\n\
         use std::sync::Arc;\n\n\
         use futures::channel::{mpsc, oneshot};\n\n\
         /// What the window hands the runtime.\n\
         pub struct Bridge {\n    runtime: Arc<Runtime>,\n    ops: mpsc::Sender<Op>,\n}\n\n\
         impl Bridge {\n    /// A bridge over `runtime`.\n    pub fn new(runtime: Arc<Runtime>) -> Self {\n\
         \x20       let (ops, _) = mpsc::channel(16);\n        Self { runtime, ops }\n    }\n\n",
    );
    for n in 0..60 {
        let _ = writeln!(source, "    // Step {n} of the hand-over.");
    }
    source.push_str(
        "    pub async fn run(&self, op: Op) -> Result<(), Closed> {\n\
         \x20       let (done, wait) = oneshot::channel();\n\
         \x20       self.ops.clone().send(op.with(done)).await?;\n\
         \x20       wait.await.map_err(|_| Closed)\n    }\n}\n",
    );
    source
}

/// The answer: the link first in it, so a click at its start lands on it.
fn answer() -> String {
    format!("`{BRIDGE}:{LINE}` hands the call over; `logo.png` and `big.txt` are there too.\n")
}

/// The board's workspace with `src/bridge.rs`, a binary file and one over
/// the size the pane shows.
fn workspace() -> PathBuf {
    let folder = repo();
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::write(folder.join(BRIDGE), bridge_source()).unwrap();
    std::fs::write(
        folder.join("src/lib.rs"),
        "//! The window's side of the runtime.\n\npub mod bridge;\n",
    )
    .unwrap();
    std::fs::write(folder.join("logo.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
    let big = vec![b'a'; usize::try_from(lulu_app::views::MOST_BYTES).unwrap() + 1];
    std::fs::write(folder.join("big.txt"), big).unwrap();
    folder
}

/// A window of `width` on [`workspace`], a turn that read the file and
/// answered with its link, finished.
fn open(
    cx: &mut HeadlessAppContext,
    width: f32,
) -> (WindowHandle<Root>, Entity<SessionView>, PathBuf) {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = lulu_app::facts::Facts::new(agent::Config::default(), Some(model));
    let folder = workspace();
    let mut entity = None;
    let handle = cx
        .open_window(size(px(width), px(820.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut session_view =
                    SessionView::new(None, None, facts, folder.clone(), window, cx);
                session_view.hold_clock_still();
                session_view.set_sessions(super::boards::sessions(), Some("s-0".to_string()));
                session_view
            });
            entity = Some(workspace.clone());
            let shell = lulu_app::views::Shell::over(workspace, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let session_view = entity.unwrap();
    // Nothing this test opens starts a program: the launches are kept.
    cx.update(|cx| cx.set_global(Launched::default()));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("where is the hand-over?", cx);
        });
    });
    let beats = vec![
        Beat::Events(vec![
            read("c1", BRIDGE),
            read_end("c1", 36),
            text(&answer()),
        ]),
        wait(4_200),
        Beat::Events(done(3_100, 96)),
    ];
    play(cx, handle, &session_view, beats);
    frames(cx, handle, 2);
    (handle, session_view, folder)
}

fn frames(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, n: usize) {
    for _ in 0..n {
        cx.settle();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

fn has(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> bool {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
        .unwrap()
}

fn shown(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> Option<ShownFile> {
    cx.update(|cx| session_view.read(cx).pane_file(cx))
}

/// Click at the start of the answer's text: on its first link.
fn click_answer_link(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let at = rows_of(cx, handle, "answer", count)[0];
    cx.update_window(handle.into(), |_, window, cx| {
        window.click_at(("answer", at), point(px(12.), px(10.)), cx);
        window.render_frame(cx);
    })
    .unwrap();
    frames(cx, handle, 3);
}

fn click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
    frames(cx, handle, 2);
}

/// The File viewer board: the answer's link clicked, the file in the pane
/// beside the transcript with its line marked.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view, _) = open(&mut cx, 1440.);
    // A file open already: the link's is the second sub-tab.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_file("src/lib.rs", None, window, cx);
        });
    })
    .unwrap();
    click_answer_link(&mut cx, handle, &session_view);
    assert!(
        shown(&mut cx, &session_view).is_some(),
        "the link opens the viewer"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-file-viewer", dark),
    );
    // Expanded: the panel in the session's place.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_pane_expanded(true, window, cx);
        });
    })
    .unwrap();
    frames(&mut cx, handle, 2);
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-file-viewer-expanded", dark),
    );
}

/// A click on the answer's link and on the step's target opens the file in
/// the pane, never the editor; the head's button opens it in the editor;
/// what cannot be shown says why on one line.
pub(crate) fn clicks_open_the_viewer(mut cx: HeadlessAppContext) {
    let (handle, session_view, folder) = open(&mut cx, 1440.);
    let launched = cx.update(|cx| cx.global::<Launched>().clone());
    assert!(!cx.update(|cx| session_view.read(cx).pane_open()));
    an_empty_files_tab(&mut cx, handle, &session_view);
    the_answers_link(&mut cx, handle, &session_view, &launched);
    open_in_editor(&mut cx, handle, &launched, &folder);
    search_and_copy(&mut cx, handle, &session_view);
    the_steps_target(&mut cx, handle, &session_view, &launched);
    what_is_not_shown(&mut cx, handle, &session_view);
    moving_between_files(&mut cx, handle, &session_view);
    expand_and_back(&mut cx, handle, &session_view);
    esc_then_open_again(&mut cx, handle, &session_view);
}

/// The Files tab, before any file is open.
fn an_empty_files_tab(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The Files tab, before any file is open, says how one opens.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_pane(Tab::Files, window, cx);
        });
    })
    .unwrap();
    frames(cx, handle, 1);
    assert!(has(cx, handle, "pane-empty"), "an empty Files tab");
    assert!(!has(cx, handle, "pane-files"));
}

/// The answer's link opens the file at its line, starting no editor.
fn the_answers_link(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    launched: &Launched,
) {
    // The answer's link: the file at its line, read-only, in the pane.
    click_answer_link(cx, handle, session_view);
    let file = shown(cx, session_view).expect("the answer's link opens the file in the pane");
    let lines = bridge_source().lines().count();
    assert_eq!(
        file,
        ShownFile {
            path: BRIDGE.to_string(),
            line: Some(LINE),
            lines: Some(lines),
            problem: None,
        }
    );
    assert!(launched.0.borrow().is_empty(), "the link starts no editor");
    assert!(has(cx, handle, "pane-file-head"));
    assert!(has(cx, handle, "pane-file-code"));
    assert!(has(cx, handle, ("tab-file", 0usize)), "the file has a tab");
    let editor = cx
        .update(|cx| session_view.read(cx).pane_file_editor())
        .expect("the code is in an editor");
    let (rows, caret) = cx.update(|cx| {
        let state = editor.read(cx);
        (state.visible_row_range(), state.cursor_position())
    });
    let rows = rows.expect("the editor was laid out");
    assert!(
        rows.contains(&(LINE - 1)) && rows.start > 0,
        "line {LINE} is brought into view: rows {rows:?} are shown"
    );
    assert_eq!(caret.line as usize, LINE - 1, "the caret is on the line");
}

/// The head's button hands the file to the editor.
fn open_in_editor(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    launched: &Launched,
    folder: &Path,
) {
    // The head's button: the editor Settings names, else the system's.
    click(cx, handle, "pane-file-open");
    {
        let launched = launched.0.borrow();
        assert_eq!(launched.len(), 1, "Open in editor starts one program");
        let last = launched[0].args.last().unwrap();
        assert_eq!(
            Path::new(last),
            folder.join(BRIDGE),
            "it hands over the file: {:?}",
            launched[0]
        );
    }
}

/// The search in the file, copying it, and `esc`.
fn search_and_copy(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // `/` and words: the matches in this file, from where the reader is;
    // `enter` the next. "Step 5" is in `// Step 5` and `// Step 50` to `// Step 59`.
    let place = |cx: &mut HeadlessAppContext| cx.update(|cx| session_view.read(cx).file_place(cx));
    keys(cx, handle, &["/"]);
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("Step 5", cx);
        window.render_frame(cx);
    })
    .unwrap();
    frames(cx, handle, 2);
    let at = |place: Option<String>| -> usize {
        let place = place.expect("the field holds words");
        let (at, of) = place.split_once(" of ").expect("a match");
        assert_eq!(of, "11", "{place}");
        at.parse().unwrap()
    };
    let first = at(place(cx));
    keys(cx, handle, &["enter"]);
    assert_eq!(at(place(cx)), first % 11 + 1, "enter goes to the next");
    // Copy takes this file, whole.
    click(cx, handle, "pane-file-copy");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(bridge_source().as_str()));
    // `esc` in the field clears it and the marks; the pane stays.
    keys(cx, handle, &["/", "escape"]);
    assert_eq!(place(cx), None);
    assert!(cx.update(|cx| session_view.read(cx).pane_open()));
}

/// The step's target opens the same file, from its top.
fn the_steps_target(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    launched: &Launched,
) {
    // Steps, then the step's target: the same file, from its top.
    click(cx, handle, "tab-steps");
    assert!(
        shown(cx, session_view).is_none(),
        "the Steps tab is in front"
    );
    assert!(cx.update(|cx| session_view.read(cx).pane_step()).is_some());
    assert_eq!(
        cx.update(|cx| session_view.read(cx).pane_files()),
        [BRIDGE],
        "the file stays open in the Files tab"
    );
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let step = rows_of(cx, handle, "step", count)[0];
    click(cx, handle, ("link", step));
    assert_eq!(
        shown(cx, session_view).map(|file| (file.path, file.line)),
        Some((BRIDGE.to_string(), None)),
        "the step's path opens the file in the pane"
    );
    assert_eq!(
        cx.update(|cx| session_view.read(cx).pane_files()),
        [BRIDGE],
        "a file already open keeps its one tab"
    );
    assert_eq!(launched.0.borrow().len(), 1, "and starts no editor");
}

/// What is not shown says why, each file in a tab of its own.
fn what_is_not_shown(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // What is not shown says why, on one line; Open in editor stays for a
    // file that is there. Each file gets a tab of its own.
    for (path, why, there) in [
        ("logo.png", "it is binary", true),
        ("big.txt", "it is 1.0 MB, over 1 MB", true),
        ("gone.rs", "it is not there", false),
    ] {
        cx.update_window(handle.into(), |_, window, cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.open_file(path, None, window, cx);
            });
        })
        .unwrap();
        frames(cx, handle, 2);
        assert_eq!(
            shown(cx, session_view).and_then(|file| file.problem),
            Some(why.to_string()),
            "{path}"
        );
        assert!(has(cx, handle, "pane-file-state"), "{path}");
        assert!(!has(cx, handle, "pane-file-code"), "{path}");
        assert_eq!(has(cx, handle, "pane-file-open"), there, "{path}");
    }
    assert_eq!(
        cx.update(|cx| session_view.read(cx).pane_files()),
        [BRIDGE, "logo.png", "big.txt", "gone.rs"]
    );
}

/// The arrows, a tab's close button and a click on a tab.
fn moving_between_files(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // `←` and the toolbar's arrows move between the files.
    keys(cx, handle, &["left"]);
    assert_eq!(
        shown(cx, session_view).map(|file| file.path),
        Some("big.txt".to_string())
    );
    click(cx, handle, "pane-file-next");
    assert_eq!(
        shown(cx, session_view).map(|file| file.path),
        Some("gone.rs".to_string())
    );

    // A tab's close button: the tab before it comes to the front.
    click(cx, handle, ("tab-file-close", 3usize));
    assert_eq!(
        cx.update(|cx| session_view.read(cx).pane_files()),
        [BRIDGE, "logo.png", "big.txt"]
    );
    assert_eq!(
        shown(cx, session_view).map(|file| file.path),
        Some("big.txt".to_string())
    );
    // A click on another file's tab brings it to the front.
    click(cx, handle, ("tab-file", 0usize));
    assert_eq!(
        shown(cx, session_view).map(|file| file.path),
        Some(BRIDGE.to_string())
    );
}

/// Expand Side Panel, then Show session.
fn expand_and_back(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // Expand Side Panel: the panel takes the session's place, composer and
    // all; Show session puts the session back beside it.
    assert!(has(cx, handle, "composer"));
    click(cx, handle, "pane-expand");
    assert!(cx.update(|cx| session_view.read(cx).pane_expanded()));
    assert!(!has(cx, handle, "composer"), "the session is out of sight");
    assert!(!has(cx, handle, "transcript"));
    assert!(has(cx, handle, "pane-file-code"), "the file is still shown");
    click(cx, handle, "pane-show-session");
    assert!(!cx.update(|cx| session_view.read(cx).pane_expanded()));
    assert!(has(cx, handle, "composer"));
    assert!(has(cx, handle, "pane-expand"));
}

/// `esc` closes the pane; it opens again on the Files tab.
fn esc_then_open_again(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // `esc` closes the pane; `⇧⌘O` opens it again on the Files tab.
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!cx.update(|cx| session_view.read(cx).pane_open()));
    // What `⇧⌘O` does: the pane on the tab it was on.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_pane(session_view.pane_tab(), window, cx);
        });
    })
    .unwrap();
    assert_eq!(
        shown(cx, session_view).map(|file| file.path),
        Some(BRIDGE.to_string()),
        "the file's tab is in front again"
    );
}

/// Press `names` one after the other, a frame after each.
fn keys(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, names: &[&str]) {
    for name in names {
        cx.update_window(handle.into(), |_, window, cx| {
            window.press(name, cx);
            window.render_frame(cx);
        })
        .unwrap();
        frames(cx, handle, 1);
    }
}
