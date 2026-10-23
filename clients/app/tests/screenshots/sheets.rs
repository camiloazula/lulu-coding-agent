//! Settings and Help as a sheet over the main window (`app.md` §9.12, §10),
//! headless: how they open and close, that one replaces the other, that the
//! keys are the sheet's while it is up, and that closing leaves a field as
//! `esc` does. A question arriving under a sheet is `cards.rs`'s.

use std::path::Path;

use agent::commands::Builtin;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{point, px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::help::Section as HelpSection;
use lulu_app::keymap::{Act, Do};
use lulu_app::sections::Section;
use lulu_app::settings::Saver;
use lulu_app::views::help as help_sheet;
use lulu_app::views::settings::{self, Show};
use lulu_app::views::{Link, Shell, Workspace};

use super::settings::{backend, board_config};

/// The main window over a session with a link to a stand-in agent (so that
/// Settings has the app to reach), and the folder it keeps its files in.
struct Rig {
    handle: WindowHandle<Root>,
    ws: Entity<Workspace>,
    shell: Entity<Shell>,
    saver: std::sync::Arc<Saver>,
    _dir: tempfile::TempDir,
}

fn rig(cx: &mut HeadlessAppContext) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let storage = agent::StorageDirs::at(dir.path());
    let memory = capability_memory::MemoryCapability::in_storage(&storage).handle();
    let (backend, saver) = backend(&board_config(), dir.path());
    let (op_tx, _ops) = tokio::sync::mpsc::channel(8);
    let link = Link {
        bridge: backend.bridge,
        op_tx,
        memory,
        saver: saver.clone(),
    };
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        lulu_app::views::on_app_action(cx);
        cx.set_global(lulu_app::catalog::Catalog::default());
    });
    let mut made = None;
    let handle = cx
        .open_window(size(px(1280.), px(820.)), |window, cx| {
            let ws = cx.new(|cx| {
                Workspace::new(
                    Some(link),
                    None,
                    Facts::new(board_config(), None),
                    dir.path().to_path_buf(),
                    window,
                    cx,
                )
            });
            let shell = Shell::over(ws.clone(), window, cx);
            made = Some((ws, shell.clone()));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (ws, shell) = made.unwrap();
    let rig = Rig {
        handle,
        ws,
        shell,
        saver,
        _dir: dir,
    };
    rig.frame(cx);
    rig
}

impl Rig {
    fn frame(&self, cx: &mut HeadlessAppContext) {
        cx.update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }

    fn press(&self, cx: &mut HeadlessAppContext, key: &str) {
        cx.update_window(self.handle.into(), |_, window, cx| window.press(key, cx))
            .unwrap();
        self.frame(cx);
    }

    fn settings_up(&self, cx: &mut HeadlessAppContext) -> bool {
        cx.update(|cx| settings::current(cx).is_some())
    }

    fn help_up(&self, cx: &mut HeadlessAppContext) -> bool {
        cx.update(|cx| help_sheet::current(cx).is_some())
    }

    fn up(&self, cx: &mut HeadlessAppContext) -> bool {
        cx.update(|cx| self.shell.read(cx).sheet_open())
    }

    fn windows(cx: &mut HeadlessAppContext) -> usize {
        cx.update(|cx| cx.windows().len())
    }

    fn has(&self, cx: &mut HeadlessAppContext, id: &'static str) -> bool {
        cx.update_window(self.handle.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    }
}

/// `⌘,` opens Settings over the main window: no window of its own, centred at
/// 1040 × 720 on a scrim that covers the sidebar and the strip, with the
/// sections on the left and no title bar.
fn cmd_comma_opens_settings_on_the_main_window(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    let windows = Rig::windows(&mut cx);
    assert!(!rig.up(&mut cx));
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx), "⌘, opened Settings");
    assert_eq!(Rig::windows(&mut cx), windows, "on the one window");
    rig.frame(&mut cx);
    cx.update_window(rig.handle.into(), |_, window, _| {
        let panel = window.find("sheet").bounds();
        let view = window.viewport_size();
        assert_eq!(
            (panel.size.width, panel.size.height),
            (px(1040.), px(720.)),
            "at its widest and tallest in a window this size"
        );
        assert!(
            ((panel.left() + panel.right()).as_f32() / 2. - view.width.as_f32() / 2.).abs() <= 1.
                && ((panel.top() + panel.bottom()).as_f32() / 2. - view.height.as_f32() / 2.).abs()
                    <= 1.,
            "centred in the window"
        );
        // The scrim is the whole window: the sidebar and the strip are under it.
        let scrim = window.find("sheet-scrim").bounds();
        assert_eq!(
            (scrim.size.width, scrim.size.height),
            (view.width, view.height)
        );
        for part in [
            "settings",
            "settings-sections",
            "settings-content",
            "sheet-close",
        ] {
            assert!(window.try_find(part).is_some(), "{part}");
        }
        let nav = window.find("settings-sections").bounds();
        assert_eq!(nav.size.width, px(220.), "the section list's width");
        assert!(window.try_find("help").is_none(), "one sheet at a time");
    })
    .unwrap();
    // The sheet has the keyboard, not the composer: letters go nowhere near it.
    cx.update_window(rig.handle.into(), |_, window, cx| window.input("hello", cx))
        .unwrap();
    cx.update(|cx| assert_eq!(rig.ws.read(cx).composer_text(cx), ""));
    // The sheet is the window's, and the session is told.
    cx.update(|cx| assert!(rig.shell.read(cx).sheet_open()));
}

/// `esc` with nothing open inside, `⌘W`, the `×` and a press on the scrim each
/// close the sheet, and the composer has the keyboard back.
fn a_sheet_closes_four_ways(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    for way in ["esc", "⌘W", "×", "scrim"] {
        rig.press(&mut cx, "cmd-,");
        assert!(rig.settings_up(&mut cx), "{way}: up");
        match way {
            "esc" => rig.press(&mut cx, "escape"),
            "⌘W" => rig.press(&mut cx, "cmd-w"),
            "×" => {
                cx.update_window(rig.handle.into(), |_, window, cx| {
                    window.click("sheet-close", cx);
                })
                .unwrap();
                rig.frame(&mut cx);
            }
            _ => {
                // A point in the corner of the window: the scrim, not the sheet.
                cx.update_window(rig.handle.into(), |_, window, cx| {
                    window.click_at("sheet-scrim", point(px(6.), px(6.)), cx);
                })
                .unwrap();
                rig.frame(&mut cx);
            }
        }
        assert!(!rig.up(&mut cx), "{way}: closed");
        rig.frame(&mut cx);
        // The window is as it was: the session, and the keys back with it.
        cx.update_window(rig.handle.into(), |_, window, cx| window.input("x", cx))
            .unwrap();
        cx.update(|cx| assert_eq!(rig.ws.read(cx).composer_text(cx), "x", "{way}"));
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.ws
                .update(cx, |ws, cx| ws.set_composer_text("", window, cx));
        })
        .unwrap();
    }
}

/// Help replaces Settings, Settings replaces Help, and asked for again a sheet
/// shows the section asked for.
fn one_sheet_at_a_time(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx) && !rig.help_up(&mut cx));
    // Help from the menu bar's item (the same `Do` it asks for).
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(Act::Command(Builtin::Keys))), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    assert!(rig.help_up(&mut cx), "Help replaced Settings");
    assert!(!rig.settings_up(&mut cx));
    assert!(rig.has(&mut cx, "help") && !rig.has(&mut cx, "settings"));
    // About, asked for while Help is up, shows About.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(Act::About)), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    cx.update(|cx| {
        assert_eq!(
            help_sheet::current(cx).unwrap().read(cx).section(),
            HelpSection::About
        );
    });
    // And `⌘,` brings Settings back in place of it.
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx) && !rig.help_up(&mut cx));
    // Settings asked for again on another section shows that section.
    cx.update(|cx| {
        settings::open(Show::section(Section::Appearance), cx);
    });
    rig.frame(&mut cx);
    cx.update(|cx| {
        assert_eq!(
            settings::current(cx).unwrap().read(cx).section(),
            Section::Appearance
        );
    });
    cx.update(|cx| {
        settings::open(Show::section(Section::Logs), cx);
    });
    rig.frame(&mut cx);
    cx.update(|cx| {
        assert_eq!(
            settings::current(cx).unwrap().read(cx).section(),
            Section::Logs
        );
    });
    assert_eq!(Rig::windows(&mut cx), 1);
}

/// While a sheet is up its keys are its own: the window's chords (`⌘N`, `⌘O`,
/// `⌘B`, `⌘K`, `⌘1…9`) do nothing; `⌘,` and `⌘W` are still heard.
fn the_windows_chords_are_not_heard_under_a_sheet(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    rig.press(&mut cx, "cmd-,");
    let notices = cx.update(|cx| rig.ws.read(cx).notices.len());
    for key in [
        "cmd-n",
        "alt-cmd-n",
        "cmd-o",
        "cmd-1",
        "cmd-b",
        "cmd-k",
        "shift-cmd-a",
    ] {
        rig.press(&mut cx, key);
        assert!(rig.settings_up(&mut cx), "{key} left the sheet up");
    }
    cx.update(|cx| {
        let ws = rig.ws.read(cx);
        assert_eq!(ws.notices.len(), notices, "⌘N started nothing");
        assert!(ws.palette().is_none(), "⌘K opened no palette");
        assert!(!rig.shell.read(cx).sidebar_hidden(), "⌘B hid nothing");
        assert!(!rig.shell.read(cx).choosing(), "⌘O asked for no folder");
    });
    // `⌘,` asked for again shows Settings again; `⌘W` closes it.
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx));
    rig.press(&mut cx, "cmd-w");
    assert!(!rig.up(&mut cx));
    // Back in the window the same chords work: `⌘B` hides the sidebar, `⌘K`
    // opens the palette and `⌘O` asks for a folder.
    rig.press(&mut cx, "cmd-b");
    cx.update(|cx| assert!(rig.shell.read(cx).sidebar_hidden()));
    rig.press(&mut cx, "cmd-o");
    cx.update(|cx| assert!(rig.shell.read(cx).choosing(), "⌘O is heard"));
    rig.press(&mut cx, "cmd-k");
    cx.update(|cx| assert!(rig.ws.read(cx).palette().is_some(), "⌘K is heard"));
}

/// A field in hand when the sheet closes is saved as `esc` or a click away
/// saves it: by `⌘W`, by the scrim, and when Help takes its place.
fn a_field_in_hand_is_saved_when_the_sheet_closes(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    let typed = |cx: &mut HeadlessAppContext, text: &str| {
        cx.update(|cx| settings::open(Show::section(Section::Editor), cx));
        rig.frame(cx);
        let settings = cx.update(|cx| settings::current(cx)).expect("up");
        let input = cx
            .update(|cx| settings.read(cx).input_of("a.editor"))
            .expect("drawn");
        cx.update_window(rig.handle.into(), |_, window, cx| {
            input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
            window.input(text, cx);
        })
        .unwrap();
    };
    typed(&mut cx, "Zed");
    rig.press(&mut cx, "cmd-w");
    assert!(!rig.up(&mut cx));
    assert_eq!(rig.saver.config().app.editor(), Some("Zed"), "⌘W");

    typed(&mut cx, "Helix");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click_at("sheet-scrim", point(px(6.), px(6.)), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    assert!(!rig.up(&mut cx));
    assert_eq!(rig.saver.config().app.editor(), Some("Helix"), "the scrim");

    typed(&mut cx, "Nova");
    cx.update(|cx| help_sheet::open(HelpSection::Keys, cx));
    rig.frame(&mut cx);
    assert!(rig.help_up(&mut cx));
    assert_eq!(
        rig.saver.config().app.editor(),
        Some("Nova"),
        "Help taking the place"
    );
}

/// Under 760 px the sheet fills the window with no margin and no rounding.
fn a_narrow_window_is_filled_by_the_sheet(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    cx.update_window(rig.handle.into(), |_, window, _| {
        window.resize(size(px(700.), px(600.)));
    })
    .unwrap();
    rig.press(&mut cx, "cmd-,");
    rig.frame(&mut cx);
    cx.update_window(rig.handle.into(), |_, window, _| {
        let panel = window.find("sheet").bounds();
        let view = window.viewport_size();
        assert_eq!(panel.origin, point(px(0.), px(0.)));
        assert_eq!(panel.size, view);
    })
    .unwrap();
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext, _out: &Path) {
    cmd_comma_opens_settings_on_the_main_window(context());
    a_sheet_closes_four_ways(context());
    one_sheet_at_a_time(context());
    the_windows_chords_are_not_heard_under_a_sheet(context());
    a_field_in_hand_is_saved_when_the_sheet_closes(context());
    a_narrow_window_is_filled_by_the_sheet(context());
}
