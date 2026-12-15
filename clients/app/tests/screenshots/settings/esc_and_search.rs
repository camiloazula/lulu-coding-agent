//! Esc in the sheet, and the search: what it finds, its board, where it lands.

use super::*;

/// `esc` in Settings (§6): a field being edited is left first, and saved as
/// any leaving saves it; the next `esc` closes the sheet. With no field being
/// edited, the first `esc` closes it.
pub(crate) fn esc_leaves_a_field_then_closes_the_sheet(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (first, saver) = backend(&board_config(), dir.path());
    let (handle, settings) =
        open_settings(&mut cx, first.clone(), Show::section(NavSection::Editor));
    let open = |cx: &mut HeadlessAppContext| cx.update(|cx| settings::current(cx).is_some());
    frame(&mut cx, handle);
    let input = cx
        .update(|cx| settings.read(cx).input_of("a.editor"))
        .expect("drawn");
    cx.update_window(handle.into(), |_, window, cx| {
        input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        window.input("Zed", cx);
    })
    .unwrap();
    let editing = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            settings.read(cx).editing(window, cx)
        })
        .unwrap()
    };
    assert!(editing(&mut cx), "the field has the keyboard");
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    assert!(open(&mut cx), "the first esc leaves the field");
    assert!(!editing(&mut cx), "the field let go of the keyboard");
    assert_eq!(
        saver.config().app.editor(),
        Some("Zed"),
        "and saved what was typed"
    );
    press(&mut cx, handle, "escape");
    assert!(!open(&mut cx), "the next esc closes the sheet");

    // With nothing being edited the first `esc` closes it.
    let (handle, _) = open_settings(&mut cx, first, Show::section(NavSection::Appearance));
    frame(&mut cx, handle);
    press(&mut cx, handle, "escape");
    assert!(
        cx.update(|cx| settings::current(cx).is_none()),
        "esc closes a sheet with no field being edited"
    );

    // The sheet's own lists and questions go before the sheet: the Protocol
    // list, then a delete question.
    let dir = tempfile::tempdir().unwrap();
    let (second, saver) = backend(&board_config(), dir.path());
    let (handle, _) = open_settings(&mut cx, second, Show::provider(name("openai")));
    let open = |cx: &mut HeadlessAppContext| cx.update(|cx| settings::current(cx).is_some());
    let found = |cx: &mut HeadlessAppContext, id: &'static str| {
        cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
            .unwrap()
    };
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("provider-protocol", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    assert!(
        cx.update_window(handle.into(), |_, window, _| {
            window.try_find(("protocol-choice", 0usize)).is_some()
        })
        .unwrap(),
        "the list is open"
    );
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    assert!(open(&mut cx), "esc closes the list, not the sheet");
    assert!(
        cx.update_window(handle.into(), |_, window, _| {
            window.try_find(("protocol-choice", 0usize)).is_none()
        })
        .unwrap(),
        "the list is closed"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("provider-delete", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    assert!(found(&mut cx, "provider-delete-ask"), "it asks");
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    assert!(open(&mut cx), "esc answers the question, not the sheet");
    assert!(!found(&mut cx, "provider-delete-ask"), "kept");
    assert!(saver.config().providers.contains_key(&name("openai")));
    press(&mut cx, handle, "escape");
    assert!(!open(&mut cx), "and then it closes");

    // A field left by clicking another section does not keep the keyboard: the
    // first `esc` closes the sheet.
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Editor));
    frame(&mut cx, handle);
    let input = cx
        .update(|cx| settings.read(cx).input_of("a.editor"))
        .expect("drawn");
    cx.update_window(handle.into(), |_, window, cx| {
        input.update(cx, |state, cx| state.focus(window, cx));
        window.click(("settings-section", NavSection::Appearance as usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(
            !settings.read(cx).editing(window, cx),
            "no field is in hand"
        );
    })
    .unwrap();
    press(&mut cx, handle, "escape");
    assert!(
        cx.update(|cx| settings::current(cx).is_none()),
        "esc closes it after a section was chosen from a field"
    );
}

/// The sheet's search (`app.md` §10): the field has the keyboard when the
/// sheet opens, the section list gives way to the settings it finds grouped
/// by section, `↑ ↓` move over them, `enter` or a click opens the section and
/// the field clears, and nothing typed in it is saved as a setting.
pub(crate) fn search_finds_a_setting_and_opens_its_section(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend(&board_config(), dir.path());
    let before = saver.config().providers.len();
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Providers));
    frame(&mut cx, handle);
    let found = |cx: &mut HeadlessAppContext, id: (&'static str, usize)| {
        cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
            .unwrap()
    };
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(window.try_find("settings-search").is_some(), "the field");
        let settings = settings.read(cx);
        assert!(settings.search_focused(window, cx), "letters search");
        assert!(!settings.editing(window, cx), "it is not a page's field");
    })
    .unwrap();

    // Typing lists the rows found, in the place of the sections.
    cx.update_window(handle.into(), |_, window, cx| window.input("mode", cx))
        .unwrap();
    frame(&mut cx, handle);
    let rows = cx.update(|cx| settings.read(cx).found());
    let at = |section: NavSection, row: &str| {
        rows.iter()
            .position(|hit| hit.section == section && hit.row == row)
            .unwrap_or_else(|| panic!("{section:?} {row} is found by `mode`"))
    };
    let (model, mode) = (
        at(NavSection::Defaults, "Model"),
        at(NavSection::Permissions, "Mode"),
    );
    assert!(
        model < mode,
        "the sections in the order their best row came"
    );
    cx.update(|cx| assert_eq!(settings.read(cx).query(), "mode"));
    assert!(found(&mut cx, ("settings-found", 0)));
    assert!(found(&mut cx, ("settings-found", rows.len() - 1)));
    assert!(!found(&mut cx, ("settings-found", rows.len())));
    assert!(
        !found(
            &mut cx,
            ("settings-section", NavSection::Providers as usize)
        ),
        "the section list gave way"
    );

    // `↓` and `↑` move over the rows; `enter` opens the one they are on.
    press(&mut cx, handle, "down");
    cx.update(|cx| assert_eq!(settings.read(cx).found_at(), 1));
    press(&mut cx, handle, "up");
    cx.update(|cx| assert_eq!(settings.read(cx).found_at(), 0));
    press(&mut cx, handle, "up");
    cx.update(|cx| assert_eq!(settings.read(cx).found_at(), 0, "the first row"));
    for _ in 0..mode {
        press(&mut cx, handle, "down");
    }
    cx.update(|cx| assert_eq!(settings.read(cx).found_at(), mode));
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        let settings = settings.read(cx);
        assert_eq!(settings.section(), NavSection::Permissions, "its section");
        assert_eq!(settings.query(), "", "the field cleared");
        assert!(
            settings.search_focused(window, cx),
            "and keeps the keyboard"
        );
        assert!(window.try_find("permissions").is_some(), "the page is up");
    })
    .unwrap();
    assert!(
        found(
            &mut cx,
            ("settings-section", NavSection::Providers as usize)
        ),
        "the section list is back"
    );

    // A click opens a row's section too.
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("pro", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    let rows = cx.update(|cx| settings.read(cx).found());
    assert!(rows.len() >= 2, "{rows:?}");
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("settings-found", 1usize), cx);
        let settings = settings.read(cx);
        assert_eq!(settings.section(), rows[1].section);
        assert_eq!(settings.query(), "");
    })
    .unwrap();

    // No match: a line says so, and `enter` opens nothing. (The row clicked
    // may have a box of its own, which has the keyboard now.)
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("settings-search", cx);
        window.input("zzzz", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        assert_eq!(settings.read(cx).query(), "zzzz", "typed");
        assert!(
            settings.read(cx).search_focused(window, cx),
            "the field has the keyboard"
        );
        assert!(window.try_find("settings-nothing").is_some());
        let section = settings.read(cx).section();
        window.press("enter", cx);
        assert_eq!(settings.read(cx).section(), section);
        assert_eq!(settings.read(cx).query(), "zzzz", "nothing opened");
    })
    .unwrap();

    // Choosing a section from the list does not take the keyboard from it.
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| settings.set_search("", window, cx));
        window.render_frame(cx);
        window.click(("settings-section", NavSection::Appearance as usize), cx);
        assert!(settings.read(cx).search_focused(window, cx));
    })
    .unwrap();
    assert_eq!(saver.config().providers.len(), before, "nothing was saved");
}

/// `esc` in Settings (§6): the search is cleared first, then what is open in
/// the page (a list, a question), then the sheet closes. The search has the
/// keyboard when the sheet opens on a provider's form from a link, too: the
/// form never had it.
pub(crate) fn esc_clears_the_search_before_anything_else(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::provider(name("openai")));
    let open = |cx: &mut HeadlessAppContext| cx.update(|cx| settings::current(cx).is_some());
    let found = |cx: &mut HeadlessAppContext, id: (&'static str, usize)| {
        cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
            .unwrap()
    };
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(settings.read(cx).search_focused(window, cx));
        window.click("provider-protocol", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    assert!(found(&mut cx, ("protocol-choice", 0)), "the list is open");
    // (A press on the Protocol button took the keyboard, as any button does;
    // the text is set, not typed.)
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| settings.set_search("mode", window, cx));
    })
    .unwrap();
    frame(&mut cx, handle);
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    cx.update(|cx| assert_eq!(settings.read(cx).query(), "", "the search went first"));
    assert!(open(&mut cx));
    assert!(
        found(&mut cx, ("protocol-choice", 0)),
        "the list is still open"
    );
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    assert!(open(&mut cx));
    assert!(!found(&mut cx, ("protocol-choice", 0)), "then the list");
    press(&mut cx, handle, "escape");
    assert!(!open(&mut cx), "then the sheet");
}

/// The search drawn: the rows found in the place of the sections, the one
/// `enter` opens marked. Not a board with a reference: the page beside it is
/// Settings' own and has its board.
pub(crate) fn search_drawn(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Appearance));
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| settings.set_search("e", window, cx));
    })
    .unwrap();
    frame(&mut cx, handle);
    press(&mut cx, handle, "down");
    save(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-settings-search", dark),
    );
}

/// A setting found and gone to, drawn: `sound` takes the sheet to its switch,
/// which is marked, and `experiment` to a box far down a long page, which the
/// page has scrolled to and which has the keyboard. Not boards with a
/// reference either.
pub(crate) fn search_landing(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = with_registry(&whole_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Appearance));
    frame(&mut cx, handle);
    go_to(
        &mut cx,
        handle,
        &settings,
        "sound",
        NavSection::Editor,
        "Sound",
    );
    save(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-settings-landing-sound", dark),
    );
    go_to(
        &mut cx,
        handle,
        &settings,
        "experiment",
        NavSection::Logs,
        "Experiment ID",
    );
    save(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-settings-landing-box", dark),
    );
}
