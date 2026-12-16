//! The Terminal tab (`docs/design/app.md` §14): the pane open on it, its grid
//! a `Term` fed a fixed byte fixture in place of a shell
//! (`SessionView::feed_terminal`), so the board is the same on every run: a
//! prompt, `ls` and `git log` in colour, the sixteen colours as text and as
//! swatches, a 256-colour strip and a truecolor ramp, the styles, and the
//! cursor after a prompt. The sixteen follow the theme (dark and light differ),
//! the 256 strip's greys and cube and the truecolor ramp do not.

use crate::Settle as _;
use std::fmt::Write as _;
use std::path::Path;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::HeadlessAppContext;
use lulu_app::views::Tab;

use super::boards::{answer_beats, capture, changed, has, repo, session_at, third_turn_to_the_run};

/// The colours' names, in the order of SGR 30 to 37.
const NAMES: [&str; 8] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

/// What the shell printed: lines of at most 56 columns, each ended as a pty
/// ends it (`CR LF`), the last with no end so that the cursor sits after the
/// prompt.
fn fixture() -> Vec<u8> {
    let mut out = String::new();
    // A prompt and `ls --color`: directories bold blue, a program bold green,
    // a link cyan, an archive red.
    out.push_str("\x1b[1;34m~/lulu-coding-agent\x1b[0m \x1b[36mmain\x1b[0m $ ls --color\r\n");
    out.push_str(
        "\x1b[1;34mcapabilities\x1b[0m  \x1b[1;34mclients\x1b[0m  \x1b[1;34mdocs\x1b[0m  \x1b[1;34msdk\x1b[0m\r\n\
         \x1b[1;32mjustfile\x1b[0m  \x1b[36mlatest\x1b[0m  \x1b[31mdump.tar.gz\x1b[0m  Cargo.toml\r\n",
    );
    // `git log --oneline --color`: the hash yellow, the refs bold cyan and
    // green.
    out.push_str(
        "\x1b[1;34m~/lulu-coding-agent\x1b[0m \x1b[36mmain\x1b[0m $ git log --oneline -3\r\n",
    );
    out.push_str(
        "\x1b[33md11f2e1\x1b[0m\x1b[33m (\x1b[1;36mHEAD -> \x1b[1;32mterminal\x1b[0m\x1b[33m)\x1b[0m app: screenshot refs\r\n\
         \x1b[33m83a54ce\x1b[0m app: name alacritty's colour\r\n\
         \x1b[33m5f44397\x1b[0m\x1b[33m (\x1b[1;31morigin/main\x1b[0m\x1b[33m)\x1b[0m Merge remote main\r\n\r\n",
    );
    // The sixteen as text, then as swatches: normal and bright rows.
    for base in [30, 90] {
        for (at, name) in NAMES.iter().enumerate() {
            let _ = write!(out, "\x1b[{}m{name} \x1b[0m", base + at);
        }
        out.push_str("\r\n");
    }
    for base in [40, 100] {
        for at in 0..8 {
            let _ = write!(out, "\x1b[{}m    \x1b[0m", base + at);
        }
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    // 256: the cube's first rows (16 to 51), the 24 greys (232 to 255), and a
    // truecolor ramp. None of them follows the theme.
    for n in 16..52 {
        let _ = write!(out, "\x1b[48;5;{n}m ");
    }
    out.push_str("\x1b[0m\r\n");
    for n in 232..256 {
        let _ = write!(out, "\x1b[48;5;{n}m  ");
    }
    out.push_str("\x1b[0m\r\n");
    for i in 0..48u32 {
        let _ = write!(out, "\x1b[48;2;{};{};128m ", 255 - i * 5, i * 5);
    }
    out.push_str("\x1b[0m\r\n\r\n");
    // The styles, alone and together.
    out.push_str(
        "\x1b[1mbold\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munderline\x1b[0m \x1b[2mdim\x1b[0m \
         \x1b[9mstrike\x1b[0m \x1b[7minverse\x1b[0m\r\n\
         \x1b[1;3;31mbold italic red\x1b[0m \x1b[4;32munderlined green\x1b[0m\r\n\r\n",
    );
    // The prompt that waits: the cursor is after it.
    out.push_str("\x1b[1;34m~/lulu-coding-agent\x1b[0m \x1b[36mmain\x1b[0m $ ");
    out.into_bytes()
}

/// The Terminal board: the pane open on its fourth tab in the Done session,
/// the grid the fixture's, the keyboard in it (the cursor a steady beam).
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.extend(answer_beats());
    let (handle, session_view) = session_at(&mut cx, 1440., repo(), beats, &[]);
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_changes(
                vec![
                    changed("clients/cli/src/tui/shell.rs", 1, 1),
                    changed("clients/cli/src/tui/tests.rs", 2, 2),
                ],
                cx,
            );
            session_view.feed_terminal(&fixture(), cx);
            session_view.open_pane(Tab::Terminal, window, cx);
        });
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.settle();
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    assert_eq!(
        cx.update(|cx| session_view.read(cx).pane_tab()),
        Tab::Terminal
    );
    assert!(has(&mut cx, handle, "tab-terminal"), "the fourth tab");
    assert!(has(&mut cx, handle, "pane-terminal"), "the grid's tab");
    assert!(
        !has(&mut cx, handle, "pane-terminal-ended"),
        "a shell that has not ended says nothing under the grid"
    );
    assert!(
        cx.update(|cx| session_view.read(cx).terminal_running(cx)),
        "the fed terminal is a terminal that runs"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-terminal", dark),
    );
}
