//! Settings and Help as a sheet over the main window (`app.md` §9.12, §10),
//! headless: how they open and close, that one replaces the other, that the
//! keys are the sheet's while it is up, and that closing leaves a field as
//! `esc` does. A question arriving under a sheet is `cards.rs`'s.

use crate::Settle as _;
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
use lulu_app::views::{Link, SessionView, Shell};

use super::settings::{backend, board_config};

/// The main window over a session with a link to a stand-in agent (so that
/// Settings has the app to reach), and the folder it keeps its files in.
struct Rig {
    handle: WindowHandle<Root>,
    ws: Entity<SessionView>,
    /// A second session, in front, when the rig has two.
    _other: Option<Entity<SessionView>>,
    shell: Entity<Shell>,
    saver: std::sync::Arc<Saver>,
    /// The workspace's folder (or the one it is made in), kept while the rig
    /// lives.
    kept: Option<tempfile::TempDir>,
}

fn rig(cx: &mut HeadlessAppContext) -> Rig {
    build(cx, false, None)
}

/// [`rig`] in a fresh folder named `lulu-coding-agent`, for a board that
/// shows the workspace's name: the name is the same on every run, and the
/// folder holds nothing another board saved.
fn named_rig(cx: &mut HeadlessAppContext) -> Rig {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("lulu-coding-agent");
    std::fs::create_dir(&dir).unwrap();
    build(cx, false, Some((dir, parent)))
}

/// [`rig`] with a second session beside the first, in front: `⌘1` would
/// switch to the first, so a chord that leaks through a sheet shows.
fn rig_of_two(cx: &mut HeadlessAppContext) -> Rig {
    build(cx, true, None)
}

fn build(
    cx: &mut HeadlessAppContext,
    two: bool,
    fixed: Option<(std::path::PathBuf, tempfile::TempDir)>,
) -> Rig {
    let (dir, temp) = fixed.unwrap_or_else(|| {
        let temp = tempfile::tempdir().unwrap();
        (temp.path().to_path_buf(), temp)
    });
    let storage = agent::StorageDirs::at(&dir);
    let memory = capability_memory::MemoryCapability::in_storage(&storage).handle();
    let (backend, saver) = backend(&board_config(), &dir);
    let (op_tx, _ops) = tokio::sync::mpsc::channel(8);
    let link = Link {
        bridge: backend.bridge,
        op_tx,
        memory,
        saver: saver.clone(),
    };
    let second_link = link.clone();
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        lulu_app::views::on_app_action(cx);
        cx.set_global(lulu_app::catalog::Catalog::default());
    });
    let mut made = None;
    let handle = cx
        .open_window(size(px(1280.), px(820.)), |window, cx| {
            let ws = cx.new(|cx| {
                SessionView::new(
                    Some(link),
                    None,
                    Facts::new(board_config(), None),
                    dir.clone(),
                    window,
                    cx,
                )
            });
            let shell = Shell::over(ws.clone(), window, cx);
            let other = two.then(|| {
                let other = cx.new(|cx| {
                    SessionView::new(
                        Some(second_link),
                        None,
                        Facts::new(board_config(), None),
                        dir.clone(),
                        window,
                        cx,
                    )
                });
                shell.update(cx, |shell, cx| {
                    shell.adopt(other.clone(), dir.clone(), window, cx);
                    shell.switch_to(1, window, cx);
                });
                other
            });
            made = Some((ws, other, shell.clone()));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (ws, other, shell) = made.unwrap();
    let rig = Rig {
        handle,
        ws,
        _other: other,
        shell,
        saver,
        kept: Some(temp),
    };
    rig.frame(cx);
    rig
}

impl Rig {
    fn frame(&self, cx: &mut HeadlessAppContext) {
        cx.update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.settle();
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

/// What a window with no agents of its own says to a session to start.
const NO_AGENTS_TO_START_WITH: &str = "Sessions start with the app's agents; this window has none.";

/// What the window's acts change, for a test to see one leak through a sheet:
/// the session in front, how many are open, and what each says in its notices.
fn changes_of(rig: &Rig, cx: &mut HeadlessAppContext) -> (usize, usize, Vec<Vec<String>>) {
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        let notices = (0..shell.sessions().count())
            .filter_map(|at| shell.sessions().session(at))
            .map(|ws| ws.read(cx).notices.clone())
            .collect();
        (
            shell.sessions().front_index(),
            shell.sessions().count(),
            notices,
        )
    })
}

/// While a sheet is up its keys are its own: the window's chords (`⌘N`, `⌘O`,
/// `⌘B`, `⌘K`, `⌘1…9`, `⇧⌘A`, `⌥⌘N`) do nothing; `⌘,` and `⌘W` are still
/// heard. The rig has two sessions, the second in front, so that `⌘2` would
/// switch, and `⇧⌘A` and `⌥⌘N` would each leave a notice (nothing saved to put
/// away; a window with no agents to start a session with): each is seen to
/// work once the sheet is gone.
fn the_windows_chords_are_not_heard_under_a_sheet(mut cx: HeadlessAppContext) {
    let rig = rig_of_two(&mut cx);
    let (front, ..) = changes_of(&rig, &mut cx);
    assert_eq!(front, 1, "the second session is in front");
    rig.press(&mut cx, "cmd-,");
    let before = changes_of(&rig, &mut cx);
    for key in [
        "cmd-n",
        "alt-cmd-n",
        "cmd-o",
        "cmd-1",
        "cmd-2",
        "cmd-b",
        "cmd-k",
        "shift-cmd-a",
    ] {
        rig.press(&mut cx, key);
        assert!(rig.settings_up(&mut cx), "{key} left the sheet up");
    }
    assert_eq!(
        changes_of(&rig, &mut cx),
        before,
        "no session switched, started or said anything"
    );
    cx.update(|cx| {
        assert!(rig.ws.read(cx).palette().is_none(), "⌘K opened no palette");
        assert!(!rig.shell.read(cx).dock().is_hidden(), "⌘B hid nothing");
        assert!(
            !rig.shell.read(cx).project_dialog().opening(),
            "⌘O opened no dialog"
        );
    });
    // `⌘,` asked for again shows Settings again; `⌘W` closes it.
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx));
    rig.press(&mut cx, "cmd-w");
    assert!(!rig.up(&mut cx));
    // Back in the window the same chords work: `⌘2` switches to the first
    // session (the sidebar lists the one in front on top), which `⇧⌘A` and
    // `⌥⌘N` then speak in, `⌘B` hides the sidebar, `⌘K` opens the palette and
    // `⌘O` opens Open project.
    rig.press(&mut cx, "cmd-2");
    assert_eq!(changes_of(&rig, &mut cx).0, 0, "⌘2 is heard");
    rig.press(&mut cx, "shift-cmd-a");
    cx.update(|cx| {
        assert!(
            rig.ws
                .read(cx)
                .notices
                .contains(&agent::present::ARCHIVE_NOTHING_SAVED.to_string()),
            "⇧⌘A is heard: {:?}",
            rig.ws.read(cx).notices
        );
    });
    rig.press(&mut cx, "alt-cmd-n");
    cx.update(|cx| {
        assert!(
            rig.ws
                .read(cx)
                .notices
                .contains(&NO_AGENTS_TO_START_WITH.to_string()),
            "⌥⌘N is heard: {:?}",
            rig.ws.read(cx).notices
        );
    });
    rig.press(&mut cx, "cmd-b");
    cx.update(|cx| assert!(rig.shell.read(cx).dock().is_hidden()));
    rig.press(&mut cx, "cmd-o");
    cx.update(|cx| {
        assert!(
            rig.shell.read(cx).project_dialog().opening(),
            "⌘O opens Open project"
        );
    });
    rig.press(&mut cx, "cmd-k");
    cx.update(|cx| assert!(rig.ws.read(cx).palette().is_some(), "⌘K is heard"));
}

/// Overlays show one at a time (§9.12): a sheet that opens over the palette or
/// a tray popover closes it first, as `esc` would, and when the sheet closes
/// the keyboard is in the composer, not stranded behind a scrim.
fn a_sheet_closes_the_overlays_of_the_session_first(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    let typed_after = |rig: &Rig, cx: &mut HeadlessAppContext, why: &str| {
        rig.press(cx, "escape");
        assert!(!rig.up(cx), "{why}: esc closed the sheet");
        rig.frame(cx);
        cx.update_window(rig.handle.into(), |_, window, cx| window.input("x", cx))
            .unwrap();
        cx.update(|cx| assert_eq!(rig.ws.read(cx).composer_text(cx), "x", "{why}"));
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.ws
                .update(cx, |ws, cx| ws.set_composer_text("", window, cx));
        })
        .unwrap();
    };

    // The palette, with the keyboard in its input.
    rig.press(&mut cx, "cmd-k");
    cx.update(|cx| assert!(rig.ws.read(cx).palette().is_some()));
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx));
    cx.update(|cx| assert!(rig.ws.read(cx).palette().is_none(), "the palette went"));
    assert!(!rig.has(&mut cx, "palette"), "and is not drawn");
    typed_after(&rig, &mut cx, "palette");

    // A tray popover, asked for as the menu bar asks.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(Act::Command(Builtin::Mode))), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    cx.update(|cx| assert!(rig.ws.read(cx).open_popover_kind().is_some()));
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(Act::Command(Builtin::Keys))), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    assert!(rig.help_up(&mut cx));
    cx.update(|cx| {
        assert!(
            rig.ws.read(cx).open_popover_kind().is_none(),
            "the popover went"
        );
    });
    typed_after(&rig, &mut cx, "popover");

    // What was typed is kept as `esc` keeps it: the `/` list and the `@` list
    // go and their text stays.
    let typed = |cx: &mut HeadlessAppContext, text: &str| {
        cx.update_window(rig.handle.into(), |_, window, cx| window.input(text, cx))
            .unwrap();
        rig.frame(cx);
    };
    let left_for_the_sheet = |cx: &mut HeadlessAppContext, why: &str| {
        rig.press(cx, "cmd-,");
        assert!(rig.settings_up(cx), "{why}");
        rig.press(cx, "escape");
        assert!(!rig.up(cx), "{why}: esc closed the sheet");
        rig.frame(cx);
    };
    typed(&mut cx, "/");
    typed(&mut cx, "mo");
    cx.update(|cx| assert!(rig.ws.read(cx).slash_open()));
    left_for_the_sheet(&mut cx, "the / list");
    cx.update(|cx| {
        assert!(!rig.ws.read(cx).slash_open(), "the / list went");
        assert_eq!(rig.ws.read(cx).composer_text(cx), "/mo", "the text is kept");
    });
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.ws
            .update(cx, |ws, cx| ws.set_composer_text("", window, cx));
    })
    .unwrap();
    // A file in the workspace for the `@` list to show: the window reads the
    // workspace when a mention starts.
    let folder = rig.kept.as_ref().expect("the rig's folder").path();
    std::fs::write(folder.join("README.md"), "# Readme\n").unwrap();
    typed(&mut cx, "@");
    typed(&mut cx, "READ");
    // The files are read off the window's thread; the row shows when they land.
    let started = std::time::Instant::now();
    while !cx.update(|cx| rig.ws.read(cx).files_open()) {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the @ list shows README.md"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.settle();
        rig.frame(&mut cx);
    }
    left_for_the_sheet(&mut cx, "the @ list");
    cx.update(|cx| {
        assert!(!rig.ws.read(cx).files_open());
        assert_eq!(
            rig.ws.read(cx).composer_text(cx),
            "@READ",
            "the text is kept"
        );
    });
}

/// The window's own transients close too: a row's menu, the `ctrl-tab` chooser
/// and a Close ask, which is answered as `esc` answers it: keep.
fn a_sheet_closes_the_windows_transients_first(mut cx: HeadlessAppContext) {
    let rig = rig_of_two(&mut cx);
    let front = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| rig.shell.read(cx).sessions().front().cloned().unwrap())
    };

    // A row's menu: a right click on the workspace's header.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.right_click(("group", 0_usize), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    cx.update(|cx| assert!(rig.shell.read(cx).menus().is_open()));
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx));
    cx.update(|cx| assert!(!rig.shell.read(cx).menus().is_open(), "the menu went"));
    rig.press(&mut cx, "escape");
    assert!(!rig.up(&mut cx));

    // The chooser of the recent sessions.
    rig.press(&mut cx, "ctrl-tab");
    cx.update(|cx| assert!(rig.shell.read(cx).history().is_cycling()));
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx));
    cx.update(|cx| {
        assert!(
            !rig.shell.read(cx).history().is_cycling(),
            "the chooser went"
        );
    });
    rig.press(&mut cx, "escape");
    assert!(!rig.up(&mut cx));

    // A Close ask over a running turn: kept, the session still open.
    let ws = front(&mut cx);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("work", cx)));
    rig.frame(&mut cx);
    rig.press(&mut cx, "cmd-w");
    cx.update(|cx| assert!(rig.shell.read(cx).closing().asked().is_some(), "it asks"));
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx));
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert!(shell.closing().asked().is_none(), "the ask went");
        assert_eq!(shell.sessions().count(), 2, "and kept the session");
    });
    assert!(!rig.has(&mut cx, "close-ask"), "and is not drawn");
    rig.press(&mut cx, "escape");
    assert!(!rig.up(&mut cx));
    cx.update(|cx| assert_eq!(rig.shell.read(cx).sessions().count(), 2));
}

/// A title being renamed in its row is left when a sheet opens, and the row
/// does not take the keyboard from the sheet on its way out: `esc` closes it.
fn a_rename_in_hand_does_not_take_the_keyboard_from_a_sheet(mut cx: HeadlessAppContext) {
    use super::cards::{press, render};
    let lulu = super::boards::repo();
    let rig = super::sessions::rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![super::sessions::session(
            window,
            cx,
            &lulu,
            Some("x-new"),
            None,
        )]
    });
    let handle = rig.handle;
    rig.begin(&mut cx, 0, "a first message");
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.focus_session_row("x-new", cx));
    });
    render(&mut cx, handle);
    press(&mut cx, handle, "f2");
    assert!(super::boards::has(
        &mut cx,
        handle,
        ("session-rename", 0_usize)
    ));
    cx.update(|cx| help_sheet::open(HelpSection::Keys, cx));
    render(&mut cx, handle);
    render(&mut cx, handle);
    assert!(cx.update(|cx| help_sheet::current(cx).is_some()));
    assert!(
        !super::boards::has(&mut cx, handle, ("session-rename", 0_usize)),
        "the rename was left"
    );
    press(&mut cx, handle, "escape");
    press(&mut cx, handle, "escape");
    assert!(
        cx.update(|cx| help_sheet::current(cx).is_none()),
        "esc reached the sheet"
    );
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

/// The window's corner holds Settings and Help (§7), named for a screen
/// reader as the menu bar names them, with the sidebar shown and hidden:
/// Settings and Help open their sheets, and the sidebar has no foot of its
/// own. Open workspace is the sidebar's, on its search row, beside the list
/// it adds to.
fn the_corner_opens_settings_and_help(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    for id in ["settings-button", "help-button"] {
        assert!(rig.has(&mut cx, id), "{id} in the corner");
    }
    assert!(
        !rig.has(&mut cx, "sidebar-nav"),
        "the sidebar's foot is gone"
    );
    let label = |cx: &mut HeadlessAppContext, id: &'static str| {
        super::sidebar::label_of(cx, rig.handle, id)
    };
    assert_eq!(
        label(&mut cx, "open-workspace-button"),
        Act::OpenWorkspace.name(),
        "Open project on the sidebar's search row"
    );
    let corner_has_it = cx
        .update_window(rig.handle.into(), |_, window, _| {
            let corner = window.find("corner").bounds();
            let button = window.find("open-workspace-button").bounds();
            corner.intersects(&button)
        })
        .unwrap();
    assert!(!corner_has_it, "Open project is not in the corner");
    assert_eq!(label(&mut cx, "settings-button"), "Settings");
    assert_eq!(label(&mut cx, "help-button"), "Help");

    let click = |cx: &mut HeadlessAppContext, id: &'static str| {
        cx.update_window(rig.handle.into(), |_, window, cx| window.click(id, cx))
            .unwrap();
        rig.frame(cx);
    };
    click(&mut cx, "settings-button");
    assert!(rig.settings_up(&mut cx), "Settings opened from the corner");
    rig.press(&mut cx, "escape");
    assert!(!rig.up(&mut cx));
    click(&mut cx, "help-button");
    assert!(rig.help_up(&mut cx), "Help opened from the corner");
    rig.press(&mut cx, "escape");
    assert!(!rig.up(&mut cx));

    // With the sidebar hidden the strip still ends in the two; Open
    // workspace is in the menu bar, the palette and `⌘O`.
    rig.press(&mut cx, "cmd-b");
    for id in ["settings-button", "help-button"] {
        assert!(rig.has(&mut cx, id), "{id} with the sidebar hidden");
    }
}

/// `/skills` opens Settings on Skills, where the session's skills are
/// managed: a switch turns one off in the config (none is locked), `/skills
/// remove` asks on a lulu skill's row before its folder goes (Keep keeps it),
/// another agent's skill has no Remove, `enter` in Add a skill's Name field
/// writes a project skill trusted to its content, and `/skills reload`
/// searches the sheet for Reload.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn skills_are_managed_in_settings(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    let folder = cx.update(|cx| rig.ws.read(cx).folder().to_path_buf());
    let profile = rig.saver.config().profile();
    let write = |root: &Path, name: &str| {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: The {name} skill\n---\nBody\n"),
        )
        .unwrap();
        dir
    };
    let mine = write(&folder.join(".lulu/skills"), "mine");
    let convention = profile.skill_roots().first().map(|root| folder.join(root));
    if let Some(root) = &convention {
        write(root, "theirs");
    }
    let typed = |cx: &mut HeadlessAppContext, line: &str| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.ws
                .update(cx, |ws, cx| ws.set_composer_text(line, window, cx));
        })
        .unwrap();
        rig.press(cx, "enter");
        rig.frame(cx);
        rig.frame(cx);
    };
    let found = |cx: &mut HeadlessAppContext, id: (&'static str, usize)| {
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    };

    typed(&mut cx, "/skills");
    assert!(rig.settings_up(&mut cx), "/skills opens Settings");
    assert_eq!(
        cx.update(|cx| settings::current(cx).unwrap().read(cx).section()),
        Section::Skills
    );
    // Project skills come first: lulu's own, then the convention's.
    assert!(found(&mut cx, ("skill", 0)), "mine is listed");
    assert!(
        found(&mut cx, ("skill-remove", 0)),
        "lulu's own can be removed"
    );
    if convention.is_some() {
        assert!(found(&mut cx, ("skill", 1)), "theirs is listed");
        assert!(
            !found(&mut cx, ("skill-remove", 1)),
            "another agent's has no Remove"
        );
    }

    // The switch turns it off in the config.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("skill-switch", 0usize), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    {
        use capability_skills::SkillsConfigExt as _;
        let off = rig.saver.config().skills_off();
        assert!(off.contains(&mine.display().to_string()), "{off:?}");
    }

    // `/skills remove mine` asks on its row: Keep keeps it, Remove deletes
    // its folder.
    rig.press(&mut cx, "escape");
    typed(&mut cx, "/skills remove mine");
    assert!(found(&mut cx, ("skill-asking", 0)), "asked on the row");
    assert!(mine.exists(), "nothing happens until you answer");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("skill-remove-keep", 0usize), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    assert!(
        !found(&mut cx, ("skill-asking", 0)),
        "Keep ends the question"
    );
    assert!(mine.exists(), "and keeps the skill");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("skill-remove", 0usize), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    assert!(found(&mut cx, ("skill-asking", 0)), "Remove… asks again");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("skill-remove-yes", 0usize), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    assert!(!mine.exists(), "its folder is gone");

    // A name typed in Add a skill, Project chosen, and `enter`: the skill is
    // written in the workspace's `.lulu/skills`, trusted to what lulu wrote,
    // listed, and the field is emptied. (An editor that does not exist, so
    // the test opens no window.)
    cx.update(|cx| {
        cx.set_global(lulu_app::settings::Editor(Some(
            "lulu-test-no-such-editor".to_string(),
        )));
    });
    // Add a skill is at the page's end.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.scroll(
            "skills",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            cx,
        );
    })
    .unwrap();
    rig.frame(&mut cx);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click((settings::skills::WHERE_ID, 1usize), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    let sheet = cx.update(|cx| settings::current(cx).unwrap());
    let name = cx
        .update(|cx| sheet.read(cx).input_of(settings::skills::NAME_KEY))
        .expect("the Name field is drawn");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        name.update(cx, |state, cx| state.focus(window, cx));
        window.input("fresh", cx);
        window.press("enter", cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    let fresh = folder.join(".lulu/skills/fresh/SKILL.md");
    assert!(fresh.exists(), "enter in the Name field creates the skill");
    {
        use capability_skills::SkillsConfigExt as _;
        let pins = rig.saver.config().skills_trusted_pins();
        assert!(pins.keys().any(|key| key.ends_with(":fresh")), "{pins:?}");
    }
    assert!(found(&mut cx, ("skill", 0)), "it is listed");
    assert_eq!(
        cx.update(|cx| name.read(cx).value().to_string()),
        "",
        "the field is emptied"
    );

    // `/skills reload` lands on the Reload row through the sheet's search.
    // (The first `esc` leaves the Name field, the next closes the sheet.)
    for _ in 0..3 {
        if !rig.up(&mut cx) {
            break;
        }
        rig.press(&mut cx, "escape");
    }
    assert!(!rig.up(&mut cx), "the sheet is closed");
    typed(&mut cx, "/skills reload");
    let hits = cx.update(|cx| settings::current(cx).unwrap().read(cx).found());
    assert_eq!(
        hits.first().map(|hit| hit.row.as_str()),
        Some(capability_skills::sheet::RELOAD_LABEL),
        "{:?}",
        hits.iter().map(|hit| &hit.row).collect::<Vec<_>>()
    );
}

/// A project plugin `name` in `folder` with a skill and `hooks` as its
/// `dev.lulu/hooks.json`.
fn project_plugin(folder: &Path, name: &str, description: &str, hooks: &str) -> std::path::PathBuf {
    let dir = folder.join(".lulu/plugins").join(name);
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    std::fs::create_dir_all(dir.join("skills/notes")).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        format!(
            r#"{{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"{name}","description":"{description}"}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("skills/notes/SKILL.md"),
        "---\nname: notes\ndescription: Notes\n---\nBody\n",
    )
    .unwrap();
    std::fs::write(dir.join("dev.lulu/hooks.json"), hooks).unwrap();
    dir
}

/// The three plugins of the board and the flows, in the rig's workspace:
/// `redact-paths` (it will be trusted and on, its gate checked), `shell-guard`
/// (asks before it loads) and `turn-log` (trusted, then off).
fn three_plugins(folder: &Path) -> [std::path::PathBuf; 3] {
    let plugins = [
        project_plugin(
            folder,
            "redact-paths",
            "Keeps absolute paths out of answers",
            r#"{"protocol":1,"hooks":{
                "before_tool":{"command":["./dev.lulu/gate"],"matcher":"bash|write","timeout_ms":500},
                "after_finish":{"command":["./dev.lulu/redact"],"status_message":"Redacting paths"}}}"#,
        ),
        project_plugin(
            folder,
            "shell-guard",
            "Refuses shell commands that reach outside the project",
            r#"{"protocol":1,"hooks":{"before_tool":{"command":["./dev.lulu/gate"],"matcher":"bash"}}}"#,
        ),
        project_plugin(
            folder,
            "turn-log",
            "Writes a line to a log after each turn",
            r#"{"protocol":1,"hooks":{"after_turn":{"command":["./dev.lulu/log"],"async":true}}}"#,
        ),
    ];
    // `redact-paths` bundles one server, listed as a read-only line.
    std::fs::write(
        plugins[0].join("mcp.json"),
        r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{
            "browser":{"type":"stdio","command":"npx","args":["-y","browser-mcp@1.2.0","--user-data-dir=${PLUGIN_DATA}/profile"]}}}"#,
    )
    .unwrap();
    record_check(&plugins[0]);
    plugins
}

/// A hermetic Lulu home with no global plugin and no check record: the one
/// the boards share.
pub(crate) fn plugins_home() -> std::path::PathBuf {
    let home = super::live::process_home().to_path_buf();
    std::fs::remove_dir_all(home.join("plugins")).ok();
    std::fs::remove_dir_all(home.join("plugin-checks")).ok();
    home
}

/// The registry's index the Plugins tests and boards read, instead of the
/// network: two plugins to install and `redact-paths`, which the boards have
/// installed and the page then leaves out.
fn registry_index() -> lulu_sdk::capabilities::plugins::registry::Index {
    lulu_sdk::capabilities::plugins::registry::Index::parse(
        r#"{"version":1,"plugins":{
            "lulu-chrome":{"description":"Drive Chrome through DevTools: pages, screenshots, network and console","versions":["0.1.0","0.2.0"],"hooks":[],"language":"typescript"},
            "lulu-playwright":{"description":"Browse and test the web with Playwright, through lulu's egress proxy","versions":["0.1.0"],"language":"typescript"},
            "redact-paths":{"description":"Keeps absolute paths out of answers","versions":["0.3.1"],"language":"rust"}}}"#,
    )
    .unwrap()
}

/// What the page reads as the registry from here on: `answer`, at once.
fn registry_says(
    cx: &mut HeadlessAppContext,
    answer: Result<lulu_sdk::capabilities::plugins::registry::Index, String>,
) {
    cx.update(|cx| cx.set_global(settings::plugins::RegistryFeed::fixed(answer)));
}

/// A global plugin `name`, written straight into the Lulu home.
pub(crate) fn global_plugin(name: &str, description: &str) {
    let dir = super::live::process_home().join("plugins").join(name);
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        format!(
            r#"{{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"{name}","description":"{description}"}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        r#"{"protocol":1,"hooks":{}}"#,
    )
    .unwrap();
}

/// lulu's record of a check of the plugin in `dir` (`redact-paths`): its
/// gate passed and its `after_finish` failed.
fn record_check(dir: &Path) {
    use lulu_sdk::capabilities::plugins::check::{CheckRecord, HookCheck};
    let home = super::live::process_home().to_path_buf();
    let mut hooks = std::collections::BTreeMap::new();
    hooks.insert("before_tool".to_owned(), HookCheck::Passed { millis: 4 });
    hooks.insert(
        "after_finish".to_owned(),
        HookCheck::Failed {
            step: "Protocol(IdMismatch)".to_owned(),
            message: "the answer's id was 2".to_owned(),
        },
    );
    CheckRecord {
        plugin: lulu_sdk::capabilities::plugins::switch_key(dir),
        checked_at: 0,
        hooks,
        content_hash: lulu_sdk::capabilities::plugins::content_hash(dir).unwrap(),
    }
    .write(&home.join("plugin-checks"))
    .unwrap();
}

/// `/plugins` opens Settings on Plugins, where the session's plugins are
/// managed: Trust pins an untrusted one, a switch turns one off in the config,
/// `/plugins remove` asks on the plugin's row before its folder goes (Keep
/// keeps it), Uninstall on an opened row removes one at once, `/plugins
/// <text>` searches the sheet, and what the window wrote
/// is what the plugins capability's rows (the terminal's and the editor's
/// too) read next.
fn plugins_are_managed_in_settings(mut cx: HeadlessAppContext) {
    use lulu_sdk::capabilities::plugins::sheet;
    use lulu_sdk::capabilities::plugins::{PluginState, PluginsConfigExt as _};

    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    let rig = rig(&mut cx);
    let folder = cx.update(|cx| rig.ws.read(cx).folder().to_path_buf());
    let [redact, guard, turn_log] = three_plugins(&folder);
    let typed = |cx: &mut HeadlessAppContext, line: &str| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.ws
                .update(cx, |ws, cx| ws.set_composer_text(line, window, cx));
        })
        .unwrap();
        rig.press(cx, "enter");
        rig.frame(cx);
        rig.frame(cx);
    };
    let found = |cx: &mut HeadlessAppContext, id: (&'static str, usize)| {
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    let click = |cx: &mut HeadlessAppContext, id: (&'static str, usize)| {
        cx.update_window(rig.handle.into(), |_, window, cx| window.click(id, cx))
            .unwrap();
        rig.frame(cx);
    };
    let rows = || sheet::entries(&rig.saver.config(), std::slice::from_ref(&folder));

    typed(&mut cx, "/plugins");
    assert!(rig.settings_up(&mut cx), "/plugins opens Settings");
    assert_eq!(
        cx.update(|cx| settings::current(cx).unwrap().read(cx).section()),
        Section::Plugins
    );
    // Every project plugin is listed, closed; a click on its row opens it,
    // and none of them is trusted yet, so each has its Trust and, beside its
    // switch, Uninstall.
    for at in 0..3 {
        assert!(found(&mut cx, ("plugin", at)), "plugin {at} is listed");
        assert!(
            !found(&mut cx, ("plugin-uninstall", at)),
            "{at} shows its actions only when opened"
        );
        click(&mut cx, ("plugin", at));
        assert!(
            found(&mut cx, ("plugin-uninstall", at)),
            "{at} can be uninstalled"
        );
        assert!(found(&mut cx, ("plugin-trust", at)), "{at} asks for trust");
        assert!(
            found(&mut cx, ("plugin-pill", at)),
            "{at} says it asks before it loads"
        );
    }
    assert!(
        found(&mut cx, ("plugin-hook", 0)),
        "its first hook is a line under redact-paths"
    );
    // The registry offers the two plugins that are not installed, each with
    // its Install button (`redact-paths` is installed, so it is not offered).
    assert!(
        found(&mut cx, ("plugin-install", 0)),
        "lulu-chrome is offered"
    );
    assert!(found(&mut cx, ("plugin-install", 1)), "lulu-playwright too");
    assert!(
        !found(&mut cx, ("plugin-install", 2)),
        "an installed plugin is not offered"
    );
    assert!(rows()
        .iter()
        .all(|entry| entry.state == PluginState::Untrusted));

    // Trust pins redact-paths (the first), and the row reads Untrust.
    click(&mut cx, ("plugin-trust", 0));
    assert_eq!(rig.saver.config().plugins_trusted_pins().len(), 1);
    assert_eq!(rows()[0].state, PluginState::On);

    // The switch turns it off in the config, which every frontend reads.
    click(&mut cx, ("plugin-switch", 0));
    {
        let off = rig.saver.config().plugins_off();
        assert!(off.contains(&redact.display().to_string()), "{off:?}");
    }
    assert_eq!(rows()[0].state, PluginState::Off);
    click(&mut cx, ("plugin-switch", 0));
    assert!(rig.saver.config().plugins_off().is_empty());

    // `/plugins remove shell-guard` asks on its row: Keep keeps it, Remove
    // deletes its folder; Uninstall on a row is the answer itself.
    rig.press(&mut cx, "escape");
    typed(&mut cx, "/plugins remove shell-guard");
    assert!(found(&mut cx, ("plugin-asking", 1)), "asked on the row");
    assert!(guard.exists(), "nothing happens until you answer");
    click(&mut cx, ("plugin-remove-keep", 1));
    assert!(
        !found(&mut cx, ("plugin-asking", 1)),
        "Keep ends the question"
    );
    assert!(guard.exists());
    rig.press(&mut cx, "escape");
    typed(&mut cx, "/plugins remove shell-guard");
    click(&mut cx, ("plugin-remove-yes", 1));
    assert!(!guard.exists(), "its folder is gone");
    assert!(turn_log.exists() && redact.exists());
    assert_eq!(rows().len(), 2);
    // Uninstall on redact-paths' opened row removes it at once, without a
    // question.
    click(&mut cx, ("plugin", 0));
    click(&mut cx, ("plugin-uninstall", 0));
    assert!(!found(&mut cx, ("plugin-asking", 0)), "nothing is asked");
    assert!(!redact.exists(), "redact-paths' folder is gone");
    assert!(turn_log.exists());
    assert_eq!(rows().len(), 1);

    // `/plugins <text>` searches the sheet for the plugin it names.
    // (The first `esc` leaves the sheet's field, the next closes it.)
    for _ in 0..3 {
        if !rig.up(&mut cx) {
            break;
        }
        rig.press(&mut cx, "escape");
    }
    assert!(!rig.up(&mut cx), "the sheet is closed");
    typed(&mut cx, "/plugins turn");
    let hits = cx.update(|cx| settings::current(cx).unwrap().read(cx).found());
    assert_eq!(
        hits.first().map(|hit| hit.row.as_str()),
        Some("turn-log"),
        "{:?}",
        hits.iter().map(|hit| &hit.row).collect::<Vec<_>>()
    );
}

/// A crowded Plugins page keeps each plugin's lines apart: a dozen plugins
/// with long descriptions, hooks, a refused entry and findings. Every plugin's
/// row and the labelled lines of its card follow each other down the page
/// without overlapping, whatever the window's width.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn a_crowded_plugins_page_keeps_its_lines_apart(mut cx: HeadlessAppContext) {
    use super::sidebar::bounds_of;

    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    for width in [1280., 800.] {
        let rig = rig(&mut cx);
        let folder = cx.update(|cx| rig.ws.read(cx).folder().to_path_buf());
        for n in 0..12 {
            let hooks = if n % 3 == 0 {
                // A refused gate: an unknown field.
                r#"{"protocol":1,"hooks":{"before_tool":{"command":["./dev.lulu/gate"],"nope":1},"after_tool":{"command":["./dev.lulu/x"],"matcher":"mcp_jira/.*"}}}"#
            } else {
                r#"{"protocol":1,"hooks":{"before_tool":{"command":["./dev.lulu/gate"],"matcher":"bash|write|edit|read|text_search|list_files"},"after_turn":{"command":["./dev.lulu/log"],"async":true}}}"#
            };
            let dir = project_plugin(
                &folder,
                &format!("plugin-{n:02}"),
                "A plugin whose description runs long enough to wrap onto a second line in a narrow window, as people write them",
                hooks,
            );
            // A server whose command line is longer than a narrow card.
            std::fs::write(
                dir.join("mcp.json"),
                r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{
                    "browser":{"type":"stdio","command":"npx","args":["-y","browser-mcp@1.2.0","--user-data-dir=${PLUGIN_DATA}/profile","--no-usage-statistics","--no-performance-crux","--chrome-arg=--force-webrtc-ip-handling-policy=disable_non_proxied_udp"]}}}"#,
            )
            .unwrap();
        }
        // A folder the loader rejects: no switch, and a reason longer than
        // its row's one line.
        let broken = folder.join(".lulu/plugins/zz-broken");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("plugin.json"), "{ not json").unwrap();
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.resize(size(px(width), px(820.)));
        })
        .unwrap();
        cx.update(|cx| settings::open_plugins("", cx));
        rig.frame(&mut cx);
        rig.frame(&mut cx);
        // Every plugin opened, to measure its lines.
        cx.update(|cx| {
            let sheet = settings::current(cx).unwrap();
            sheet.update(cx, settings::SettingsSheet::open_all_plugins);
        });
        rig.frame(&mut cx);
        let mut previous_bottom = None;
        for n in 0..12_usize {
            let row = bounds_of(&mut cx, rig.handle, ("plugin", n));
            let detail = bounds_of(&mut cx, rig.handle, ("plugin-detail", n));
            let first = bounds_of(&mut cx, rig.handle, ("plugin-hook", n * 100));
            let server = bounds_of(&mut cx, rig.handle, ("plugin-server", n * 100));
            let parts = bounds_of(&mut cx, rig.handle, ("plugin-parts", n));
            let folder = bounds_of(&mut cx, rig.handle, ("plugin-folder", n));
            let uninstall = bounds_of(&mut cx, rig.handle, ("plugin-uninstall", n));
            assert!(
                row.bottom() <= detail.top() + px(1.),
                "{width}: plugin {n}: its lines overlap its row"
            );
            // Its labelled lines follow each other down the card: Hooks,
            // Runs, Contains, Folder.
            assert!(
                detail.top() <= first.top() && first.bottom() <= server.top() + px(1.),
                "{width}: plugin {n}: its server overlaps its hooks"
            );
            assert!(
                server.bottom() <= parts.top() + px(1.),
                "{width}: plugin {n}: its parts overlap its server"
            );
            // A long command line wraps inside the card, and Uninstall stays
            // in its row.
            assert!(
                server.right() <= detail.right() + px(1.) && server.left() == parts.left(),
                "{width}: plugin {n}: its command line runs out of its card"
            );
            assert!(
                uninstall.left() >= row.left()
                    && uninstall.right() <= row.right()
                    && uninstall.top() >= row.top()
                    && uninstall.bottom() <= row.bottom(),
                "{width}: plugin {n}: Uninstall is outside its row"
            );
            assert!(
                parts.bottom() <= folder.top() + px(1.),
                "{width}: plugin {n}: its folder overlaps its parts"
            );
            assert!(
                folder.bottom() <= detail.bottom() + px(1.),
                "{width}: plugin {n}: its folder runs out of its card"
            );
            // The values start in one column, right of the labels.
            assert!(
                first.left() == parts.left() && parts.left() == folder.left(),
                "{width}: plugin {n}: its lines do not share a column"
            );
            // Two opened cards stand one gap apart, as closed rows do: under
            // its detail the card's 12 px padding and its edge, the gap, then
            // the next card's edge over its row.
            if let Some(bottom) = previous_bottom {
                assert_eq!(
                    row.top() - bottom,
                    px(12. + 1. + settings::plugins::ROW_GAP + 1.),
                    "{width}: plugin {n} is not one gap from the card before it"
                );
            }
            previous_bottom = Some(detail.bottom());
        }
        // The rejected folder is last: its card says why in full, on a line
        // of its own that wraps inside the card.
        {
            use super::sidebar::label_of;
            let row = bounds_of(&mut cx, rig.handle, ("plugin", 12_usize));
            let detail = bounds_of(&mut cx, rig.handle, ("plugin-detail", 12_usize));
            let state = bounds_of(&mut cx, rig.handle, ("plugin-state", 12_usize));
            assert!(row.top() >= previous_bottom.unwrap(), "{width}: zz-broken");
            assert!(
                state.top() >= row.bottom() - px(1.)
                    && state.right() <= detail.right() + px(1.)
                    && state.bottom() <= detail.bottom(),
                "{width}: zz-broken: its reason is not inside its card"
            );
            let why = label_of(&mut cx, rig.handle, ("plugin-state", 12_usize));
            assert!(why.starts_with("Not supported: "), "{why}");
            assert!(
                !super::boards::has(&mut cx, rig.handle, ("plugin-switch", 12_usize)),
                "a rejected folder has no switch"
            );
            previous_bottom = Some(detail.bottom());
        }
        // The registry's rows follow the last plugin, one under the other,
        // each inside the window.
        for n in 0..2_u32 {
            let offer = bounds_of(&mut cx, rig.handle, ("plugin-offer", n));
            let install = bounds_of(&mut cx, rig.handle, ("plugin-install", n));
            assert!(
                offer.top() >= previous_bottom.unwrap(),
                "{width}: offer {n} starts above the last plugin's end"
            );
            assert!(
                install.right() <= offer.right() && install.left() > offer.left(),
                "{width}: offer {n}'s Install is inside its row"
            );
            previous_bottom = Some(offer.bottom());
        }
    }
}

/// With no plugin at all the page says so, and the registry's plugins are
/// there to install.
fn an_empty_plugins_page_points_at_the_registry(mut cx: HeadlessAppContext) {
    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    let rig = rig(&mut cx);
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let found = |cx: &mut HeadlessAppContext, id: gpui_kit::ElementId| {
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    assert!(found(&mut cx, "plugins-none".into()), "the empty line");
    assert!(!found(&mut cx, ("plugin", 0_u32).into()), "no plugin row");
    for n in 0..3_u32 {
        assert!(
            found(&mut cx, ("plugin-install", n).into()),
            "offer {n} has an Install"
        );
    }
}

/// The registry failing says why in one line and Refresh asks again; a
/// plugin added from the Add panel (a folder here: nothing touches the
/// network) lands in the Global folder, is reported, and moves into the list.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn plugins_are_added_from_the_page(mut cx: HeadlessAppContext) {
    use lulu_sdk::capabilities::plugins::sheet;

    let home = plugins_home();
    registry_says(&mut cx, Err("no route to host".to_owned()));
    let rig = rig(&mut cx);
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let found = |cx: &mut HeadlessAppContext, id: gpui_kit::ElementId| {
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    let click = |cx: &mut HeadlessAppContext, id: gpui_kit::ElementId| {
        cx.update_window(rig.handle.into(), |_, window, cx| window.click(id, cx))
            .unwrap();
        rig.frame(cx);
    };
    let wait = |cx: &mut HeadlessAppContext, id: gpui_kit::ElementId| {
        for _ in 0..500 {
            rig.frame(cx);
            if found(cx, id.clone()) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    };
    let type_into = |cx: &mut HeadlessAppContext, text: &str| {
        let input = cx
            .update(|cx| {
                settings::current(cx)
                    .unwrap()
                    .read(cx)
                    .input_of(settings::plugins::ADD_KEY)
            })
            .expect("the Add panel draws its box");
        cx.update_window(rig.handle.into(), |_, window, cx| {
            input.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
        })
        .unwrap();
    };

    // The registry could not be read: one line says why, Refresh asks again.
    assert!(found(&mut cx, "plugins-registry-failed".into()));
    assert!(!found(&mut cx, ("plugin-install", 0_u32).into()));
    registry_says(&mut cx, Ok(registry_index()));
    click(&mut cx, "plugins-refresh".into());
    assert!(!found(&mut cx, "plugins-registry-failed".into()));
    assert!(
        found(&mut cx, ("plugin-install", 0_u32).into()),
        "Refresh asked again"
    );

    // The chevron opens the menu under the split button, right edges aligned
    // (it opens leftwards, inside the page); the chevron again closes it, and
    // so does `esc`.
    click(&mut cx, "plugins-add-menu".into());
    assert!(found(&mut cx, "plugins-new".into()), "New plugin…");
    assert!(found(&mut cx, "plugins-open-folder".into()));
    let chevron = super::sidebar::bounds_of(&mut cx, rig.handle, "plugins-add-menu");
    let menu = super::sidebar::bounds_of(&mut cx, rig.handle, "plugins-menu");
    assert!(
        (menu.right() - chevron.right()).abs() < px(1.),
        "the menu's right edge {:?} is the button's {:?}",
        menu.right(),
        chevron.right()
    );
    assert!(
        menu.top() >= chevron.bottom() && menu.top() < chevron.bottom() + px(12.),
        "the menu hangs just under the button: {menu:?} under {chevron:?}"
    );
    click(&mut cx, "plugins-add-menu".into());
    assert!(
        !found(&mut cx, "plugins-menu".into()),
        "a second click closes it"
    );
    click(&mut cx, "plugins-add-menu".into());
    assert!(
        found(&mut cx, "plugins-menu".into()),
        "a third opens it again"
    );
    rig.press(&mut cx, "escape");
    assert!(!found(&mut cx, "plugins-menu".into()), "esc closes it");
    assert!(
        cx.update(|cx| settings::current(cx).is_some()),
        "and leaves the sheet open"
    );

    // New plugin… makes a plugin to write, in the Global folder, and opens
    // its row (the file manager is not started).
    click(&mut cx, "plugins-add-menu".into());
    click(&mut cx, "plugins-new".into());
    assert!(found(&mut cx, "plugins-new-panel".into()));
    assert!(!found(&mut cx, "plugins-new".into()), "the menu closed");
    let input = cx
        .update(|cx| {
            settings::current(cx)
                .unwrap()
                .read(cx)
                .input_of(settings::plugins::NEW_KEY)
        })
        .expect("the New panel draws its box");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        input.update(cx, |state, cx| state.set_value("fresh-start", window, cx));
    })
    .unwrap();
    click(&mut cx, "plugins-create".into());
    assert!(home.join("plugins/fresh-start/plugin.json").exists());
    assert!(!found(&mut cx, "plugins-new-panel".into()), "it closes");
    assert!(
        found(&mut cx, ("plugin-folder", 0_u32).into()),
        "the new plugin's row is open"
    );

    // The face of the split button opens the Add panel.
    assert!(!found(&mut cx, "plugins-add-panel".into()));
    click(&mut cx, "plugins-add".into());
    assert!(found(&mut cx, "plugins-add-panel".into()));

    // Something that is not there is refused, in the report.
    type_into(&mut cx, "/definitely/not/here/some-plugin");
    click(&mut cx, "plugins-install".into());
    assert!(
        wait(&mut cx, ("plugin-report", 0_u32).into()),
        "refusal reported"
    );

    // A folder is installed globally, reported, and listed.
    let source = tempfile::tempdir().unwrap();
    let dir = project_plugin(
        source.path(),
        "folder-made",
        "Made in a folder",
        r#"{"protocol":1,"hooks":{}}"#,
    );
    type_into(&mut cx, &dir.display().to_string());
    click(&mut cx, "plugins-install".into());
    for _ in 0..500 {
        rig.frame(&mut cx);
        if home.join("plugins/folder-made/plugin.json").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(home.join("plugins/folder-made/plugin.json").exists());
    assert!(
        wait(&mut cx, ("plugin", 0_u32).into()),
        "the installed plugin is listed"
    );
    let entries = sheet::entries(&rig.saver.config(), &[]);
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|entry| entry.name == "folder-made"));
    assert!(
        found(&mut cx, ("plugin-report", 0_u32).into()),
        "its report"
    );
}

/// The Plugins board: three project plugins in three states and a global
/// one, `redact-paths` opened (its hooks with the matcher, the timeout or the
/// `async` mark and the result of its last check, its server and what can be
/// done with it), and under them the registry's plugins to install.
#[expect(
    clippy::panic,
    reason = "a board's setup step that fails should fail loudly"
)]
pub(crate) fn plugins_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    use lulu_sdk::capabilities::plugins::ops::{self, Command, Place, Step};

    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    let rig = named_rig(&mut cx);
    let folder = cx.update(|cx| rig.ws.read(cx).folder().to_path_buf());
    three_plugins(&folder);
    global_plugin(
        "session-notes",
        "Keeps a running summary of the session in a file",
    );
    // redact-paths trusted and on, shell-guard asking, turn-log trusted and off.
    for command in [
        Command::Trust {
            name: "redact-paths".into(),
            trust: true,
        },
        Command::Trust {
            name: "turn-log".into(),
            trust: true,
        },
        Command::Switch {
            name: "turn-log".into(),
            on: false,
        },
    ] {
        let config = rig.saver.config();
        let place = Place {
            config: &config,
            profile: config.profile(),
            workspace_dirs: std::slice::from_ref(&folder),
            skill_names: None,
        };
        let Step::Save(saved) = ops::run(command, &place) else {
            panic!("the board's change is saved");
        };
        rig.saver.with_docs(|cfg, global, writer| {
            agent::config_writer::apply_config_change(cfg, global, writer, |doc| {
                for change in &saved.changes {
                    change.apply(doc);
                }
            });
        });
    }
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    // redact-paths is the second row (global plugins come first).
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("plugin", 1_u32), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    super::golden::record(&image, out, &super::golden::named("app-plugins", dark));
}

/// The Plugins board with no plugin: the empty line, the registry's plugins
/// to install, and the Add plugin menu open under its chevron.
pub(crate) fn plugins_empty_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    let rig = named_rig(&mut cx);
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click("plugins-add-menu", cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    super::golden::record(
        &image,
        out,
        &super::golden::named("app-plugins-empty", dark),
    );
}

/// A global plugin `name` whose server `local` is owed a key: `env` is the
/// variable, `label` what the key is called and `url` where to get it.
pub(crate) fn keyed_plugin(name: &str, description: &str, env: &str, label: &str, url: &str) {
    global_plugin(name, description);
    let dir = super::live::process_home().join("plugins").join(name);
    let schema = "https://agent-plugins.org/schemas/1.0.0";
    std::fs::write(
        dir.join("mcp.json"),
        format!(
            r#"{{"$schema":"{schema}/mcp.schema.json","mcpServers":{{
                "local":{{"type":"stdio","command":"npx","args":["-y","some-mcp.0.0"]}}}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        format!(
            r#"{{"protocol":1,"secrets":[{{"server":"local","env":"{env}","label":"{label}","url":"{url}"}}]}}"#
        ),
    )
    .unwrap();
}

/// The Plugins board with keys: two plugins whose servers are owed one, both
/// opened. `lulu-exa` has its key kept (`Set` under its box, with **Forget**
/// beside it), `lulu-tavily` has none (its row's pill says `Needs key`, and
/// under its box `Missing`, in `err`, and where to get one). The key is on
/// neither.
pub(crate) fn plugins_keys_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    use agent::credentials::SecretString;

    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    plugins_home();
    keyed_plugin(
        "lulu-exa",
        "Search the web with Exa's own MCP server",
        "EXA_API_KEY",
        "Exa API key",
        "https://dashboard.exa.ai/api-keys",
    );
    keyed_plugin(
        "lulu-tavily",
        "Search the web with Tavily's own MCP server",
        "TAVILY_API_KEY",
        "Tavily API key",
        "https://app.tavily.com",
    );
    registry_says(
        &mut cx,
        Ok(lulu_sdk::capabilities::plugins::registry::Index::default()),
    );
    let rig = named_rig(&mut cx);
    rig.saver
        .credentials()
        .set(
            "mcp:lulu-exa/local:EXA_API_KEY",
            &SecretString::from("exa-board-key-0123456789".to_string()),
        )
        .unwrap();
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    for at in 0..2_u32 {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            window.click(("plugin", at), cx);
        })
        .unwrap();
        rig.frame(&mut cx);
    }
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    // What the board shows, said once each: the plugin whose key is missing
    // wears the pill and the other none; each empty box names its key, and
    // the line under it says the key's state in a word.
    {
        use super::boards::has;
        use super::sidebar::label_of;
        assert!(
            !has(&mut cx, rig.handle, ("plugin-pill", 0_usize)),
            "lulu-exa has its key"
        );
        assert_eq!(
            label_of(&mut cx, rig.handle, ("plugin-pill", 1_usize)),
            "Needs key"
        );
        // Each says which variable its server names, before anything reads it.
        for at in [0_usize, 1] {
            assert!(
                has(&mut cx, rig.handle, ("plugin-asks-for", at * 100)),
                "plugin {at} says which key it asks for"
            );
        }
        let settings = cx.update(|cx| settings::current(cx).unwrap());
        for (account, label, note) in [
            (
                "mcp:lulu-exa/local:EXA_API_KEY",
                "Exa API key",
                "Set · Get a key at dashboard.exa.ai",
            ),
            (
                "mcp:lulu-tavily/local:TAVILY_API_KEY",
                "Tavily API key",
                "Missing · Get a key at app.tavily.com",
            ),
        ] {
            let shown = cx.update(|cx| {
                settings
                    .read(cx)
                    .placeholder_of(&format!("i.key:{account}"))
            });
            assert_eq!(shown.as_deref(), Some(label), "{account}");
            let field: gpui_kit::ElementId = (
                gpui_kit::ElementId::from("server-key"),
                format!("key:{account}"),
            )
                .into();
            assert_eq!(label_of(&mut cx, rig.handle, (field, "note")), note);
        }
        let forget = |account: &str| -> gpui_kit::ElementId {
            (
                gpui_kit::ElementId::from("server-key-forget"),
                format!("key:{account}"),
            )
                .into()
        };
        assert!(has(
            &mut cx,
            rig.handle,
            forget("mcp:lulu-exa/local:EXA_API_KEY")
        ));
        assert!(
            !has(
                &mut cx,
                rig.handle,
                forget("mcp:lulu-tavily/local:TAVILY_API_KEY")
            ),
            "nothing to forget"
        );
    }
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    super::golden::record(&image, out, &super::golden::named("app-plugins-keys", dark));
}

/// The composer's Add menu on a window with an agent behind it: a plugin's
/// switch in its Plugins submenu writes the user's config, as the page's
/// switch does, and `Manage plugins…` closes the menu and opens Settings on
/// Plugins.
pub(crate) fn the_add_menus_plugins_reach_the_file_and_settings(mut cx: HeadlessAppContext) {
    plugins_home();
    global_plugin(
        "session-notes",
        "Keeps a running summary of the session in a file",
    );
    let rig = rig(&mut cx);
    let folder = cx.update(|cx| rig.ws.read(cx).folder().to_path_buf());
    let entries = lulu_sdk::capabilities::plugins::sheet::entries(
        &rig.saver.config(),
        std::slice::from_ref(&folder),
    );
    let row = format!(
        "plugins-row-plugin:{}",
        entries
            .iter()
            .find(|entry| entry.name == "session-notes")
            .unwrap()
            .dir
            .display()
    );
    let click = |cx: &mut HeadlessAppContext, id: String| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            window.click(gpui_kit::SharedString::from(id), cx);
        })
        .unwrap();
        rig.frame(cx);
    };
    let off = || {
        use lulu_sdk::capabilities::plugins::PluginsConfigExt as _;
        rig.saver.config().plugins_off().len()
    };

    click(&mut cx, "composer-add".to_string());
    click(&mut cx, "popover-row-add-plugins".to_string());
    assert_eq!(off(), 0);
    click(&mut cx, row.clone());
    assert_eq!(off(), 1, "the switch is written to the config");
    click(&mut cx, row);
    assert_eq!(off(), 0, "and back");

    // Skills the same way: its submenu in Plugins' place, a switch written
    // to the config, and `Manage skills…` opening Settings on Skills.
    let skill_dir = super::live::process_home().join("skills/menu-notes");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: menu-notes\ndescription: Notes from the menu\n---\nBody\n",
    )
    .unwrap();
    let config = rig.saver.config();
    let roots = lulu_sdk::capabilities::plugins::session_skill_roots(
        &config,
        std::slice::from_ref(&folder),
    );
    let skill = capability_skills::sheet::entries(
        &config,
        config.profile(),
        std::slice::from_ref(&folder),
        &roots,
    )
    .into_iter()
    .find(|entry| entry.skill.name == "menu-notes")
    .unwrap();
    let skills_off = || {
        use capability_skills::SkillsConfigExt as _;
        rig.saver.config().skills_off().len()
    };
    click(&mut cx, "popover-row-add-skills".to_string());
    assert_eq!(skills_off(), 0);
    click(&mut cx, format!("skills-row-skill:{}", skill.id()));
    assert_eq!(
        skills_off(),
        1,
        "the skill's switch is written to the config"
    );
    click(&mut cx, "skills-row-manage-skills".to_string());
    rig.frame(&mut cx);
    assert_eq!(
        cx.update(|cx| settings::current(cx).map(|sheet| sheet.read(cx).section())),
        Some(Section::Skills),
        "Manage skills… opens Settings on Skills"
    );
    std::fs::remove_dir_all(&skill_dir).ok();
    rig.press(&mut cx, "escape");
    assert!(!rig.settings_up(&mut cx));

    click(&mut cx, "composer-add".to_string());
    click(&mut cx, "popover-row-add-plugins".to_string());
    click(&mut cx, "plugins-row-manage-plugins".to_string());
    rig.frame(&mut cx);
    assert!(rig.settings_up(&mut cx), "Manage plugins… opens Settings");
    assert_eq!(
        cx.update(|cx| settings::current(cx).unwrap().read(cx).section()),
        Section::Plugins
    );
    cx.update(|cx| assert!(!rig.ws.read(cx).add_menu_open(), "the menu is gone"));
    plugins_home();
}

/// A skill `name` written into the folder `root`.
fn folder_skill(root: &Path, name: &str) {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: The {name} skill\n---\nBody\n"),
    )
    .unwrap();
}

/// The folders `rig`'s session lists, as the Skills page reads them.
fn skills_folders(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
) -> Vec<capability_skills::sheet::FolderRow> {
    let at = cx.update(|cx| rig.ws.read(cx).skills_at());
    settings::skills::Found::read(&rig.saver.config(), at).folders
}

/// The row of the folder `label` among the page's Folders rows.
#[expect(
    clippy::panic,
    reason = "a board's setup step that fails should fail loudly"
)]
fn folder_row_of(cx: &mut HeadlessAppContext, rig: &Rig, label: &str) -> usize {
    skills_folders(cx, rig)
        .iter()
        .position(|folder| folder.label == label)
        .unwrap_or_else(|| panic!("no folder {label}"))
}

/// Write `changes` to the config the page reads, as the page does.
fn write_skill_changes(rig: &Rig, changes: &[capability_skills::sheet::Change]) {
    rig.saver.with_docs(|cfg, global, writer| {
        agent::config_writer::apply_config_change(cfg, global, writer, |doc| {
            for change in changes {
                change.apply(doc);
            }
        });
    });
}

/// Add the folders `paths` to the config, each on.
fn add_skill_folders(rig: &Rig, paths: &[&str]) {
    let changes: Vec<_> = paths
        .iter()
        .map(|path| capability_skills::sheet::Change::Folder {
            path: (*path).to_string(),
            on: true,
        })
        .collect();
    write_skill_changes(rig, &changes);
}

/// The Skills page's board folder set: the session's profile (Agents) reads
/// `.agents/skills`; `.claude/skills` holds a skill and is off; the user added
/// `~/shared-skills` (global, two skills) and `.github/skills` (project, one).
/// `~` is the run's scratch home, never the developer's.
fn skills_board_folders(cx: &mut HeadlessAppContext, rig: &Rig) {
    let folder = cx.update(|cx| rig.ws.read(cx).folder().to_path_buf());
    let home = super::golden::clean_user_home();
    std::fs::remove_dir_all(super::live::process_home().join("skills")).ok();
    folder_skill(&folder.join(".agents/skills"), "lint");
    folder_skill(&folder.join(".claude/skills"), "release");
    folder_skill(&folder.join(".github/skills"), "labeler");
    folder_skill(&home.join("shared-skills"), "changelog");
    folder_skill(&home.join("shared-skills"), "triage");
    add_skill_folders(rig, &["~/shared-skills", ".github/skills"]);
}

/// The board of Settings › Skills at its Folders: a convention's folder on,
/// another's off, a global folder and a project folder the user added, each
/// with its Remove, then the Add folder row and Reload.
pub(crate) fn skills_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = named_rig(&mut cx);
    skills_board_folders(&mut cx, &rig);
    cx.update(|cx| settings::open_skills("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    show_folders(&mut cx, &rig);
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    super::golden::record(&image, out, &super::golden::named("app-skills", dark));
}

/// Scroll the Skills page by `by` logical pixels, positive toward its top.
fn scroll_skills(cx: &mut HeadlessAppContext, rig: &Rig, by: f32) {
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.scroll(
            "skills",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(by))),
            cx,
        );
    })
    .unwrap();
    rig.frame(cx);
}

/// Where `id` is on the Skills page, when the window shows it.
fn shown_at(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    let id = id.into();
    cx.update_window(rig.handle.into(), |_, window, _| {
        window.try_find(id).map(|found| found.bounds())
    })
    .unwrap()
}

/// Scroll the Skills page to its Folders group as whole as the page allows:
/// the heading at the top when the rows, Add folder and Reload fit under it;
/// else Reload at the foot with the first row that is whole flush at the top
/// edge, so that no row is cut there.
#[expect(
    clippy::panic,
    reason = "a board's setup step that fails should fail loudly"
)]
fn show_folders(cx: &mut HeadlessAppContext, rig: &Rig) {
    let rows = skills_folders(cx, rig).len();
    let page = cx
        .update_window(rig.handle.into(), |_, window, _| {
            window.find("skills").bounds()
        })
        .unwrap();
    let reach = |cx: &mut HeadlessAppContext, id: gpui_kit::ElementId| {
        scroll_skills(cx, rig, 100_000.);
        for _ in 0..80 {
            if let Some(at) = shown_at(cx, rig, id.clone()) {
                return at;
            }
            scroll_skills(cx, rig, -200.);
        }
        panic!("{id:?} never came into view");
    };
    // The first row, 48 below the top: its group's heading stands above it.
    let at = reach(cx, ("skill-folder", 0usize).into());
    scroll_skills(cx, rig, page.top().as_f32() + 48. - at.top().as_f32());
    let reload = shown_at(cx, rig, settings::skills::RELOAD_ID);
    if reload.is_some_and(|reload| reload.bottom() <= page.bottom() - px(16.)) {
        return;
    }
    let reload = reach(cx, settings::skills::RELOAD_ID.into());
    scroll_skills(
        cx,
        rig,
        page.bottom().as_f32() - 16. - reload.bottom().as_f32(),
    );
    let first = (0..rows)
        .find_map(|n| shown_at(cx, rig, ("skill-folder", n)).filter(|row| row.top() >= page.top()))
        .expect("a whole row is on the page");
    scroll_skills(cx, rig, page.top().as_f32() - first.top().as_f32());
}

/// Bring the element `id` of the Skills page into view: the window finds only
/// what it shows, so the page is scrolled to its top and down a step at a
/// time until `id` is found. One the top already shows is put `above` logical
/// pixels below the top of the view (48 leaves its group's heading above it);
/// one it had to scroll to is left where it came into view, a step clear of
/// the foot.
#[expect(
    clippy::panic,
    reason = "a board's setup step that fails should fail loudly"
)]
fn reveal(cx: &mut HeadlessAppContext, rig: &Rig, id: impl Into<gpui_kit::ElementId>, above: f32) {
    let id = id.into();
    let scroll = |cx: &mut HeadlessAppContext, by: f32| scroll_skills(cx, rig, by);
    let shown = |cx: &mut HeadlessAppContext| {
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find(id.clone()).is_some()
        })
        .unwrap()
    };
    scroll(cx, 100_000.);
    if shown(cx) {
        let top = cx
            .update_window(rig.handle.into(), |_, window, _| {
                let page = window.find("skills").bounds();
                window.find(id.clone()).bounds().top() - page.top() - px(above)
            })
            .unwrap();
        scroll(cx, -top.as_f32());
        return;
    }
    for _ in 0..80 {
        scroll(cx, -200.);
        if shown(cx) {
            // It may be only half in view at the foot: a step more.
            scroll(cx, -150.);
            return;
        }
    }
    panic!("{id:?} never came into view");
}

/// The folders in a crowd: a dozen the user added, global and project, with
/// paths longer than a row, in a window wide and narrow.
fn crowded_folders(cx: &mut HeadlessAppContext, rig: &Rig) -> Vec<String> {
    let folder = cx.update(|cx| rig.ws.read(cx).folder().to_path_buf());
    let home = super::golden::user_home();
    let mut paths = Vec::new();
    for n in 0..6 {
        let global = format!(
            "~/Library/Application Support/A Team With A Long Name/agent-skills/for-the-{n}th-project/skills"
        );
        folder_skill(
            &home.join(format!(
                "Library/Application Support/A Team With A Long Name/agent-skills/for-the-{n}th-project/skills"
            )),
            &format!("global-{n}"),
        );
        paths.push(global);
        let project =
            format!("tools/ai/assistants/shared-between-teams/{n}/skills-of-the-whole-company");
        folder_skill(&folder.join(&project), &format!("project-{n}"));
        paths.push(project);
    }
    // A path of long names that break only at its slashes.
    paths.push(format!(
        "/Volumes/{}/skills",
        "a-volume-with-a-long-name-nobody-would-break/another-long-segment-of-a-path"
    ));
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    add_skill_folders(rig, &refs);
    paths
}

/// The board of the same page in a crowd of folders with long paths.
pub(crate) fn skills_crowded_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = named_rig(&mut cx);
    skills_board_folders(&mut cx, &rig);
    crowded_folders(&mut cx, &rig);
    cx.update(|cx| settings::open_skills("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    show_folders(&mut cx, &rig);
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    super::golden::record(
        &image,
        out,
        &super::golden::named("app-skills-crowded", dark),
    );
}

/// Settings › Skills › Folders: lulu's own folder has its words and no
/// control; a convention's has a switch, which turns it on and off in the
/// config and brings its skills in and out; Add folder…, whose chooser's
/// answer is handed to the page, adds a global folder, a project folder
/// inside the workspace, switches a listed one on, and refuses one listed
/// already, in the capability's words; a folder the user added has a Remove,
/// which asks nothing and touches no file; and `/skills folder …` typed in
/// the composer does the same on the page.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn skill_folders_are_managed_in_settings(mut cx: HeadlessAppContext) {
    use capability_skills::SkillsConfigExt as _;

    let rig = rig(&mut cx);
    let folder = cx.update(|cx| rig.ws.read(cx).folder().to_path_buf());
    let home = super::golden::clean_user_home();
    folder_skill(&folder.join(".claude/skills"), "theirs");
    folder_skill(&folder.join(".agents/skills"), "ours");
    folder_skill(&home.join("shared-skills"), "shared");
    // Both bring the folder's row into view first: the window finds only what
    // it shows.
    let found = |cx: &mut HeadlessAppContext, id: (&'static str, usize)| {
        reveal(cx, &rig, ("skill-folder", id.1), 8.);
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    let click = |cx: &mut HeadlessAppContext, id: (&'static str, usize)| {
        reveal(cx, &rig, ("skill-folder", id.1), 8.);
        cx.update_window(rig.handle.into(), |_, window, cx| window.click(id, cx))
            .unwrap();
        rig.frame(cx);
    };
    let listed = |cx: &mut HeadlessAppContext, name: &str| {
        let at = cx.update(|cx| rig.ws.read(cx).skills_at());
        settings::skills::Found::read(&rig.saver.config(), at)
            .skills
            .iter()
            .any(|entry| entry.skill.name == name)
    };
    let kept = |rig: &Rig| -> Vec<(String, bool)> {
        rig.saver
            .config()
            .skills_folders()
            .into_iter()
            .map(|folder| (folder.path, folder.on))
            .collect()
    };
    let typed = |cx: &mut HeadlessAppContext, line: &str| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.ws
                .update(cx, |ws, cx| ws.set_composer_text(line, window, cx));
        })
        .unwrap();
        rig.press(cx, "enter");
        rig.frame(cx);
        rig.frame(cx);
    };
    let status = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            settings::current(cx)
                .and_then(|sheet| sheet.read(cx).status().map(|(_, words)| words.clone()))
        })
    };

    cx.update(|cx| settings::open_skills("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);

    // Lulu's own folder: its words and nothing to press. A convention's: a
    // switch, and no Remove.
    let own = folder_row_of(&mut cx, &rig, ".lulu/skills");
    assert!(found(&mut cx, ("skill-folder", own)));
    assert!(!found(&mut cx, ("skill-folder-switch", own)), "always read");
    assert!(!found(&mut cx, ("skill-folder-remove", own)));
    let claude = folder_row_of(&mut cx, &rig, ".claude/skills");
    assert!(found(&mut cx, ("skill-folder-switch", claude)));
    assert!(!found(&mut cx, ("skill-folder-remove", claude)));
    assert!(!listed(&mut cx, "theirs"), "off: its skills are not read");
    assert!(listed(&mut cx, "ours"));

    // The switch turns it on and off.
    click(&mut cx, ("skill-folder-switch", claude));
    assert_eq!(kept(&rig), [(".claude/skills".to_string(), true)]);
    assert!(listed(&mut cx, "theirs"), "on: its skills are listed");
    click(&mut cx, ("skill-folder-switch", claude));
    assert_eq!(kept(&rig), [(".claude/skills".to_string(), false)]);
    assert!(!listed(&mut cx, "theirs"));

    // Add folder…: the chooser's answer is handed to the page (no test opens
    // the system's chooser). A dismissed chooser changes nothing; a folder
    // outside the workspace is global, one inside it is a project folder by
    // its path from the workspace, one listed and off is switched on, and one
    // listed already, or lulu's own, is refused in words that name its row.
    let sheet = cx.update(|cx| settings::current(cx).unwrap());
    let pick = |cx: &mut HeadlessAppContext, path: Option<std::path::PathBuf>| {
        cx.update(|cx| sheet.update(cx, |sheet, cx| sheet.chosen_skills_folder(path, cx)));
        rig.frame(cx);
        rig.frame(cx);
    };
    // The button puts the chooser up and the answer, here a dismissal, takes
    // it down.
    reveal(&mut cx, &rig, settings::skills::ADD_FOLDER_BUTTON_ID, 8.);
    assert!(!cx.update(|cx| sheet.read(cx).choosing_skills_folder()));
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(settings::skills::ADD_FOLDER_BUTTON_ID, cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    assert!(
        cx.update(|cx| sheet.read(cx).choosing_skills_folder()),
        "Add folder… puts the chooser up"
    );
    pick(&mut cx, None);
    assert_eq!(kept(&rig), [(".claude/skills".to_string(), false)]);
    assert!(!cx.update(|cx| sheet.read(cx).choosing_skills_folder()));

    pick(&mut cx, Some(home.join("shared-skills")));
    assert_eq!(
        kept(&rig),
        [
            (".claude/skills".to_string(), false),
            ("~/shared-skills".to_string(), true)
        ]
    );
    assert!(listed(&mut cx, "shared"));
    let shared = folder_row_of(&mut cx, &rig, "~/shared-skills");
    assert!(found(&mut cx, ("skill-folder-switch", shared)));
    assert!(found(&mut cx, ("skill-folder-remove", shared)));

    pick(&mut cx, Some(folder.join(".github/skills")));
    assert!(kept(&rig).contains(&(".github/skills".to_string(), true)));
    assert_eq!(
        kept(&rig).len(),
        3,
        "a folder inside the workspace is added by its path from it: {:?}",
        kept(&rig)
    );

    pick(&mut cx, Some(folder.join(".claude/skills")));
    assert!(kept(&rig).contains(&(".claude/skills".to_string(), true)));
    assert!(listed(&mut cx, "theirs"), "a listed folder is switched on");

    for (chosen, words) in [
        (
            folder.join(".github/skills"),
            ".github/skills is listed already.",
        ),
        (
            home.join("shared-skills"),
            "~/shared-skills is listed already.",
        ),
        (
            folder.join(".claude/skills"),
            ".claude/skills is listed already.",
        ),
        (folder.join(".lulu/skills"), "lulu's own folder"),
    ] {
        let before = kept(&rig);
        pick(&mut cx, Some(chosen.clone()));
        assert!(
            status(&mut cx).is_some_and(|said| said.contains(words)),
            "{}: {:?}",
            chosen.display(),
            status(&mut cx)
        );
        assert_eq!(kept(&rig), before, "a refusal changes nothing");
    }

    // Remove: no question; the folder leaves the config and stays on disk.
    let github = folder_row_of(&mut cx, &rig, ".github/skills");
    click(&mut cx, ("skill-folder-remove", github));
    assert!(kept(&rig).iter().all(|(path, _)| path != ".github/skills"));
    let shared = folder_row_of(&mut cx, &rig, "~/shared-skills");
    click(&mut cx, ("skill-folder-remove", shared));
    assert!(kept(&rig).iter().all(|(path, _)| path != "~/shared-skills"));
    assert!(
        home.join("shared-skills/shared/SKILL.md").exists(),
        "nothing on disk is touched"
    );
    assert!(!listed(&mut cx, "shared"));

    // The composer's forms reach the page.
    rig.press(&mut cx, "escape");
    typed(&mut cx, "/skills folder add ~/shared-skills");
    assert!(rig.settings_up(&mut cx), "the page opens on the folder");
    assert!(kept(&rig).contains(&("~/shared-skills".to_string(), true)));
    rig.press(&mut cx, "escape");
    typed(&mut cx, "/skills folder off .agents/skills");
    assert!(kept(&rig).contains(&(".agents/skills".to_string(), false)));
    assert!(!listed(&mut cx, "ours"));
    rig.press(&mut cx, "escape");
    typed(&mut cx, "/skills folder remove .agents/skills");
    assert!(
        status(&mut cx).is_some_and(|words| words.contains("/skills folder off")),
        "{:?}",
        status(&mut cx)
    );
    assert!(kept(&rig).contains(&(".agents/skills".to_string(), false)));
}

/// A crowd of folders with long paths keeps each row apart: a row stands under
/// the one before it, its switch and Remove stay inside it and Remove stands
/// left of the switch, and the Add folder row, then Reload, come after the
/// last row, in a window wide and narrow.
fn a_crowded_skills_page_keeps_its_folders_apart(mut cx: HeadlessAppContext) {
    use super::sidebar::bounds_of;

    for width in [1280., 800.] {
        let rig = rig(&mut cx);
        skills_board_folders(&mut cx, &rig);
        crowded_folders(&mut cx, &rig);
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.resize(size(px(width), px(820.)));
        })
        .unwrap();
        cx.update(|cx| settings::open_skills("", cx));
        rig.frame(&mut cx);
        rig.frame(&mut cx);
        let folders = skills_folders(&mut cx, &rig);
        assert!(folders.len() > 20, "{} folders", folders.len());
        // Each row is brought into view with the one after it (the next
        // folder, or Reload), so that their places are read in one frame.
        for (n, folder) in folders.iter().enumerate() {
            reveal(&mut cx, &rig, ("skill-folder", n), 8.);
            let row = bounds_of(&mut cx, rig.handle, ("skill-folder", n));
            let next = if n + 1 < folders.len() {
                bounds_of(&mut cx, rig.handle, ("skill-folder", n + 1))
            } else {
                bounds_of(&mut cx, rig.handle, settings::skills::ADD_FOLDER_ID)
            };
            assert!(
                next.top() >= row.bottom(),
                "{width}: the row after {} overlaps it",
                folder.label
            );
            if folder.key.is_none() {
                continue;
            }
            let switch = bounds_of(&mut cx, rig.handle, ("skill-folder-switch", n));
            assert!(
                switch.left() >= row.left()
                    && switch.right() <= row.right()
                    && switch.top() >= row.top()
                    && switch.bottom() <= row.bottom(),
                "{width}: the switch of {} is outside its row",
                folder.label
            );
            if folder.removable() {
                let remove = bounds_of(&mut cx, rig.handle, ("skill-folder-remove", n));
                assert!(
                    remove.left() >= row.left()
                        && remove.right() <= switch.left()
                        && remove.top() >= row.top()
                        && remove.bottom() <= row.bottom(),
                    "{width}: Remove of {} is outside its row or over its switch",
                    folder.label
                );
            }
        }
        // The Add folder row follows the last folder with its button inside
        // it, and Reload follows it and ends the folders.
        reveal(&mut cx, &rig, settings::skills::ADD_FOLDER_ID, 8.);
        let add_row = bounds_of(&mut cx, rig.handle, settings::skills::ADD_FOLDER_ID);
        let add = bounds_of(&mut cx, rig.handle, settings::skills::ADD_FOLDER_BUTTON_ID);
        let reload = bounds_of(&mut cx, rig.handle, settings::skills::RELOAD_ID);
        assert!(
            add.left() >= add_row.left()
                && add.right() <= add_row.right()
                && add.top() >= add_row.top()
                && add.bottom() <= add_row.bottom(),
            "{width}: the Add folder button is outside its row"
        );
        assert!(
            reload.top() >= add_row.bottom(),
            "{width}: Reload follows the Add folder row"
        );
    }
}

/// The Skills page's flows: its folders.
pub(crate) fn skills_run(context: impl Fn() -> HeadlessAppContext) {
    skill_folders_are_managed_in_settings(context());
    a_crowded_skills_page_keeps_its_folders_apart(context());
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext, _out: &Path) {
    mcp_reads_a_plugins_servers_by_the_name_the_model_is_shown(context());
    the_add_menus_plugins_reach_the_file_and_settings(context());
    the_corner_opens_settings_and_help(context());
    skills_are_managed_in_settings(context());
    skills_run(&context);
    plugins_are_managed_in_settings(context());
    a_crowded_plugins_page_keeps_its_lines_apart(context());
    an_empty_plugins_page_points_at_the_registry(context());
    plugins_are_added_from_the_page(context());
    cmd_comma_opens_settings_on_the_main_window(context());
    a_sheet_closes_four_ways(context());
    one_sheet_at_a_time(context());
    the_windows_chords_are_not_heard_under_a_sheet(context());
    a_sheet_closes_the_overlays_of_the_session_first(context());
    a_sheet_closes_the_windows_transients_first(context());
    a_rename_in_hand_does_not_take_the_keyboard_from_a_sheet(context());
    a_field_in_hand_is_saved_when_the_sheet_closes(context());
    a_narrow_window_is_filled_by_the_sheet(context());
}

/// A global plugin `lulu-exa` with a main server (named like the plugin) and
/// a second, each owed a key.
fn main_server_plugin() {
    global_plugin("lulu-exa", "Search the web with Exa");
    let dir = super::live::process_home().join("plugins/lulu-exa");
    let schema = "https://agent-plugins.org/schemas/1.0.0";
    std::fs::write(
        dir.join("mcp.json"),
        format!(
            r#"{{"$schema":"{schema}/mcp.schema.json","mcpServers":{{
                "lulu-exa":{{"type":"stdio","command":"npx","args":["-y","some-mcp.0.0"]}},
                "other":{{"type":"stdio","command":"npx","args":["-y","some-mcp.0.0"]}}}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        r#"{"protocol":1,"secrets":[
            {"server":"lulu-exa","env":"EXA_API_KEY","label":"Exa API key"},
            {"server":"other","env":"OTHER_API_KEY","label":"Other API key"}]}"#,
    )
    .unwrap();
}

/// Settings › MCP servers reads a server as the transcript and `/status` do:
/// a plugin's main server (named like its plugin) by the plugin's name, its
/// other server by `plugin/server`; and, once the user configures a server
/// of the plugin's name, which keeps it, the plugin's main server by
/// `plugin/plugin`. What a row opens and the keys it holds stay the id's.
pub(crate) fn mcp_reads_a_plugins_servers_by_the_name_the_model_is_shown(
    mut cx: HeadlessAppContext,
) {
    use super::sidebar::label_of;

    plugins_home();
    main_server_plugin();
    registry_says(
        &mut cx,
        Ok(lulu_sdk::capabilities::plugins::registry::Index::default()),
    );
    let rig = rig(&mut cx);
    cx.update(|cx| settings::open(Show::section(Section::Mcp), cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let row = |cx: &mut HeadlessAppContext, at: usize| label_of(cx, rig.handle, ("mcp-server", at));
    assert_eq!(row(&mut cx, 0), "lulu-exa", "the plugin's main server");
    assert_eq!(row(&mut cx, 1), "lulu-exa/other");

    // Opening the main server's row opens its keys: the box is the id's account.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let settings_sheet = cx.update(|cx| settings::current(cx).unwrap());
    let shown = cx.update(|cx| {
        settings_sheet
            .read(cx)
            .placeholder_of("i.key:mcp:lulu-exa/lulu-exa:EXA_API_KEY")
    });
    assert_eq!(shown.as_deref(), Some("Paste the key"));

    // The user's server of the plugin's name keeps it.
    rig.saver.with_docs(|cfg, global, writer| {
        let id = agent::mcp_config::add_server(cfg, global, writer, agent::mcp_config::STDIO);
        agent::mcp_config::save_field(
            &id,
            agent::mcp_config::Field::Name,
            "lulu-exa",
            cfg,
            global,
            writer,
        )
        .unwrap();
    });
    cx.update(|cx| settings::open(Show::section(Section::Mcp), cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    assert_eq!(row(&mut cx, 0), "lulu-exa", "the user's server");
    assert_eq!(
        row(&mut cx, 1),
        "lulu-exa/lulu-exa",
        "the plugin's main server, displaced"
    );
    assert_eq!(row(&mut cx, 2), "lulu-exa/other");
}
