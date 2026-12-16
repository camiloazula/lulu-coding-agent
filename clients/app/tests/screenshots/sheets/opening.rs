//! How a sheet opens and closes, one at a time, and keeps the keys while it is up.

use super::*;

/// [`rig`] with a second session beside the first, in front: `⌘1` would
/// switch to the first, so a chord that leaks through a sheet shows.
fn rig_of_two(cx: &mut HeadlessAppContext) -> Rig {
    build(cx, true, None)
}

/// `⌘,` opens Settings over the main window: no window of its own, centred at
/// 1040 × 720 on a scrim that covers the sidebar and the strip, with the
/// sections on the left and no title bar.
pub(super) fn cmd_comma_opens_settings_on_the_main_window(mut cx: HeadlessAppContext) {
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
    cx.update(|cx| assert_eq!(rig.session_view.read(cx).composer_text(cx), ""));
    // The sheet is the window's, and the session is told.
    cx.update(|cx| assert!(rig.shell.read(cx).sheet_open()));
}

/// `esc` with nothing open inside, `⌘W`, the `×` and a press on the scrim each
/// close the sheet, and the composer has the keyboard back.
pub(super) fn a_sheet_closes_four_ways(mut cx: HeadlessAppContext) {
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
        cx.update(|cx| assert_eq!(rig.session_view.read(cx).composer_text(cx), "x", "{way}"));
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.session_view.update(cx, |session_view, cx| {
                session_view.set_composer_text("", window, cx);
            });
        })
        .unwrap();
    }
}

/// Help replaces Settings, Settings replaces Help, and asked for again a sheet
/// shows the section asked for.
pub(super) fn one_sheet_at_a_time(mut cx: HeadlessAppContext) {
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
        settings::open(Show::section(NavSection::Appearance), cx);
    });
    rig.frame(&mut cx);
    cx.update(|cx| {
        assert_eq!(
            settings::current(cx).unwrap().read(cx).section(),
            NavSection::Appearance
        );
    });
    cx.update(|cx| {
        settings::open(Show::section(NavSection::Logs), cx);
    });
    rig.frame(&mut cx);
    cx.update(|cx| {
        assert_eq!(
            settings::current(cx).unwrap().read(cx).section(),
            NavSection::Logs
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
            .map(|session_view| session_view.read(cx).notices.clone())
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
pub(super) fn the_windows_chords_are_not_heard_under_a_sheet(mut cx: HeadlessAppContext) {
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
        assert!(
            rig.session_view.read(cx).palette().is_none(),
            "⌘K opened no palette"
        );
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
            rig.session_view
                .read(cx)
                .notices
                .contains(&agent::present::ARCHIVE_NOTHING_SAVED.to_string()),
            "⇧⌘A is heard: {:?}",
            rig.session_view.read(cx).notices
        );
    });
    rig.press(&mut cx, "alt-cmd-n");
    cx.update(|cx| {
        assert!(
            rig.session_view
                .read(cx)
                .notices
                .contains(&NO_AGENTS_TO_START_WITH.to_string()),
            "⌥⌘N is heard: {:?}",
            rig.session_view.read(cx).notices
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
    cx.update(|cx| assert!(rig.session_view.read(cx).palette().is_some(), "⌘K is heard"));
}

/// Overlays show one at a time (§9.12): a sheet that opens over the palette or
/// a tray popover closes it first, as `esc` would, and when the sheet closes
/// the keyboard is in the composer, not stranded behind a scrim.
pub(super) fn a_sheet_closes_the_overlays_of_the_session_first(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    let typed_after = |rig: &Rig, cx: &mut HeadlessAppContext, why: &str| {
        rig.press(cx, "escape");
        assert!(!rig.up(cx), "{why}: esc closed the sheet");
        rig.frame(cx);
        cx.update_window(rig.handle.into(), |_, window, cx| window.input("x", cx))
            .unwrap();
        cx.update(|cx| assert_eq!(rig.session_view.read(cx).composer_text(cx), "x", "{why}"));
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.session_view.update(cx, |session_view, cx| {
                session_view.set_composer_text("", window, cx);
            });
        })
        .unwrap();
    };

    // The palette, with the keyboard in its input.
    rig.press(&mut cx, "cmd-k");
    cx.update(|cx| assert!(rig.session_view.read(cx).palette().is_some()));
    rig.press(&mut cx, "cmd-,");
    assert!(rig.settings_up(&mut cx));
    cx.update(|cx| {
        assert!(
            rig.session_view.read(cx).palette().is_none(),
            "the palette went"
        );
    });
    assert!(!rig.has(&mut cx, "palette"), "and is not drawn");
    typed_after(&rig, &mut cx, "palette");

    // A tray popover, asked for as the menu bar asks.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(Act::Command(Builtin::Mode))), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    cx.update(|cx| assert!(rig.session_view.read(cx).open_popover_kind().is_some()));
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(Act::Command(Builtin::Keys))), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    assert!(rig.help_up(&mut cx));
    cx.update(|cx| {
        assert!(
            rig.session_view.read(cx).open_popover_kind().is_none(),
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
    cx.update(|cx| assert!(rig.session_view.read(cx).slash_open()));
    left_for_the_sheet(&mut cx, "the / list");
    cx.update(|cx| {
        assert!(!rig.session_view.read(cx).slash_open(), "the / list went");
        assert_eq!(
            rig.session_view.read(cx).composer_text(cx),
            "/mo",
            "the text is kept"
        );
    });
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text("", window, cx);
        });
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
    while !cx.update(|cx| rig.session_view.read(cx).files_open()) {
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
        assert!(!rig.session_view.read(cx).files_open());
        assert_eq!(
            rig.session_view.read(cx).composer_text(cx),
            "@READ",
            "the text is kept"
        );
    });
}

/// The window's own transients close too: a row's menu, the `ctrl-tab` chooser
/// and a Close ask, which is answered as `esc` answers it: keep.
pub(super) fn a_sheet_closes_the_windows_transients_first(mut cx: HeadlessAppContext) {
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
    let session_view = front(&mut cx);
    cx.update(|cx| session_view.update(cx, |session_view, cx| session_view.begin_turn("work", cx)));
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
pub(super) fn a_rename_in_hand_does_not_take_the_keyboard_from_a_sheet(mut cx: HeadlessAppContext) {
    use crate::cards::{press, render};
    let lulu = crate::boards::repo();
    let rig = crate::sessions::rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![crate::sessions::session(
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
    assert!(crate::boards::has(
        &mut cx,
        handle,
        ("session-rename", 0_usize)
    ));
    cx.update(|cx| help_sheet::open(HelpSection::Keys, cx));
    render(&mut cx, handle);
    render(&mut cx, handle);
    assert!(cx.update(|cx| help_sheet::current(cx).is_some()));
    assert!(
        !crate::boards::has(&mut cx, handle, ("session-rename", 0_usize)),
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
pub(super) fn a_field_in_hand_is_saved_when_the_sheet_closes(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    let typed = |cx: &mut HeadlessAppContext, text: &str| {
        cx.update(|cx| settings::open(Show::section(NavSection::Editor), cx));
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
pub(super) fn a_narrow_window_is_filled_by_the_sheet(mut cx: HeadlessAppContext) {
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
pub(super) fn the_corner_opens_settings_and_help(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    for id in ["settings-button", "help-button"] {
        assert!(rig.has(&mut cx, id), "{id} in the corner");
    }
    assert!(
        !rig.has(&mut cx, "sidebar-nav"),
        "the sidebar's foot is gone"
    );
    let label = |cx: &mut HeadlessAppContext, id: &'static str| {
        crate::sidebar::label_of(cx, rig.handle, id)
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
