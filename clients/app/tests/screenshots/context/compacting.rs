//! The card that opens the page, the agent's report on it, compacting, the page's boards.

use super::*;

/// The meter's card has one row under its parts, behind the gear, under a
/// rule; a press on it closes the card and opens Settings on the Context
/// page. The card says it as its model does.
pub(crate) fn the_card_opens_the_context_page(mut cx: HeadlessAppContext) {
    let (rig, _) = rig(&mut cx, &Setup::REFERENCE);
    let handle = rig.handle;
    let card = cx.update(|cx| rig.workspace.read(cx).meter_card());
    assert_eq!(card.details, "Context details…");
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("meter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, _| {
        let (panel, rows) = (
            window.find("meter-card").bounds(),
            window.find("meter-card-rows").bounds(),
        );
        let (footer, row) = (
            window.find("meter-card-footer").bounds(),
            window.find("meter-card-details"),
        );
        assert_eq!(row.label(), Some("Context details…"));
        let row = row.bounds();
        assert!(rows.bottom() <= footer.top(), "under the parts");
        assert!(
            row.top() > footer.top(),
            "under the rule, which starts the footer"
        );
        assert!(
            panel.contains(&row.origin) && row.bottom() <= panel.bottom(),
            "inside the card"
        );
        // Inset as a menu item is, the same room at its sides and its foot
        // (the card's 1 px border aside), and its gear in line with the parts.
        let (left, right, foot) = (
            row.left() - panel.left(),
            panel.right() - row.right(),
            panel.bottom() - row.bottom(),
        );
        assert!(
            (left - right).abs() < px(0.5) && (left - foot).abs() < px(0.5),
            "the same inset all round: {left:?} {right:?} {foot:?}"
        );
        assert!(left < px(8.), "a menu's inset, not the card's: {left:?}");
        let swatch = window.find("meter-card-row-0").bounds();
        let gear = window.find("meter-card-details-gear").bounds();
        assert!(
            (gear.left() - swatch.left()).abs() < px(0.5),
            "the gear lines up with the swatches: {gear:?} {swatch:?}"
        );
    })
    .unwrap();

    cx.update_window(handle.into(), |_, window, cx| {
        window.click("meter-card-details", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.settle();
    frame(&mut cx, handle);
    assert!(
        !cx.update(|cx| rig.workspace.read(cx).meter_card_open()),
        "a press closes the card"
    );
    let sheet = cx
        .update(|cx| settings::current(cx))
        .expect("it opened Settings");
    cx.update(|cx| assert_eq!(sheet.read(cx).section(), NavSection::Context));
}

/// With a session in front the page reads the agent's report: the card's
/// figures, how the window was known, the parts with their notes, the plan,
/// where it compacts and what compacting frees; the button runs `/compact`
/// and the sheet says how it ended; a switch row turns compaction off through
/// the Capabilities page's save.
pub(crate) fn the_page_reads_the_agents_report_and_compacts(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    assert!(rig.seen.reports.load(Ordering::SeqCst) >= 1);

    let said = |cx: &mut HeadlessAppContext, id: &'static str| label(cx, &rig, id);
    assert_eq!(said(&mut cx, "context-percent"), "14%");
    assert_eq!(said(&mut cx, "context-used"), "~39.1K / 262K");
    assert_eq!(
        said(&mut cx, "context-window-known"),
        "Window: 262,144 tokens, set in config"
    );
    for (at, want) in [
        "System prompt: ~1.4K",
        "Tool definitions: ~7.6K",
        "Messages: ~30.1K",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(label(&mut cx, &rig, ("context-part", at)), want);
    }
    let plan = |cx: &mut HeadlessAppContext, at: usize| label(cx, &rig, ("context-plan", at));
    assert!(plan(&mut cx, 0).starts_with("Reply room: "));
    assert!(plan(&mut cx, 1).starts_with("Thinking allowance: "));
    assert!(plan(&mut cx, 2).starts_with("Tool result cap: "));
    assert!(said(&mut cx, "context-trigger").starts_with("Compacts itself at ~"));
    // The bar is the card's: three segments, each its share of the window.
    cx.update_window(rig.handle.into(), |_, window, _| {
        let bar = window.find("context-bar").bounds();
        for (at, tokens) in [SPLIT.system, SPLIT.tools, SPLIT.messages]
            .into_iter()
            .enumerate()
        {
            let segment = window
                .find(gpui_kit::SharedString::from(format!("context-bar-{at}")))
                .bounds();
            let want = bar.size.width.as_f32() * tokens as f32 / WINDOW as f32;
            assert!(
                (segment.size.width.as_f32() - want).abs() < 1.,
                "segment {at}: {} wide, want {want}",
                segment.size.width.as_f32()
            );
        }
    })
    .unwrap();

    // The limits: the box holds what is set and the others say what
    // automatic gives; the model they are for is the session's.
    assert_eq!(value_of(&mut cx, &settings, "m.context-window"), "262144");
    let placeholder = |cx: &mut HeadlessAppContext, key: &str| {
        cx.update(|cx| settings.read(cx).placeholder_of(key))
            .unwrap()
    };
    assert!(placeholder(&mut cx, "m.context-reply").starts_with("automatic · "));

    // The search lists the row that compacts, for there is a session.
    let found = finds(&mut cx, &rig, &settings, "compact");
    for row in ["Compact the conversation", "compaction"] {
        assert!(found.iter().any(|found| found == row), "{row}: {found:?}");
    }

    // `Compact now` runs `/compact` and the sheet says how it ended; the
    // report is asked for again.
    let asked = rig.seen.reports.load(Ordering::SeqCst);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click("context-compact-button", cx);
    })
    .unwrap();
    wait_until(&mut cx, "the compaction", |cx| {
        frame(cx, rig.handle);
        rig.seen.compacts.load(Ordering::SeqCst) == 1
            && status(cx, &settings) == agent::present::compacted(9, 3)
    });
    until(&mut cx, &rig, "the report to be asked again", |_| {
        rig.seen.reports.load(Ordering::SeqCst) > asked
    });

    // The switch is the Capabilities page's row and save.
    let switch = "context-compaction-switch";
    assert!(
        cx.update_window(rig.handle.into(), |_, window, _| window
            .try_find(switch)
            .is_some())
            .unwrap(),
        "the compaction row is drawn"
    );
    // It is under the fold: the page scrolls to its end first.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.scroll(
            "context",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-4000.))),
            cx,
        );
    })
    .unwrap();
    frame(&mut cx, rig.handle);
    cx.update_window(rig.handle.into(), |_, window, cx| window.click(switch, cx))
        .unwrap();
    frame(&mut cx, rig.handle);
    assert!(
        rig.saver
            .config()
            .capabilities
            .get("compaction")
            .is_some_and(|entry| !entry.enabled),
        "turned off, through the Capabilities page's save"
    );
}

/// `Compact now` is replaced by a word while the compaction runs (one is sent,
/// not two), and the sheet says how it ended in the sheet's status line alone.
pub(crate) fn compacting_runs_once_and_says_so_in_one_place(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click("context-compact-button", cx);
        window.render_frame(cx);
        // While it runs the button is not there to be pressed again.
        assert!(window.try_find("context-compact-button").is_none());
        assert!(window.try_find("context-compacting").is_some());
    })
    .unwrap();
    until(&mut cx, &rig, "the compaction", |cx| {
        status(cx, &settings) == agent::present::compacted(9, 3)
    });
    cx.update_window(rig.handle.into(), |_, window, _| {
        assert!(window.try_find("context-compacting").is_none());
    })
    .unwrap();
    assert_eq!(
        rig.seen.compacts.load(Ordering::SeqCst),
        1,
        "one compaction is sent"
    );
}

/// With no link to the agent, `Compact now` says so, and does not re-enter the
/// sheet's own update.
pub(crate) fn compacting_with_no_link_says_so(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(
        &mut cx,
        &Setup {
            linked: false,
            ..Setup::REFERENCE
        },
    );
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click("context-compact-button", cx);
    })
    .unwrap();
    until(&mut cx, &rig, "the refusal", |cx| {
        status(cx, &settings) == "Compacting is not available here."
    });
    assert_eq!(rig.seen.compacts.load(Ordering::SeqCst), 0);
}

/// The compact row is drawn as soon as a session is in front, before the
/// agent's report, and a report the agent failed to give is asked for again at
/// the next draw.
pub(crate) fn the_compact_row_waits_for_the_report_and_a_failed_ask_is_retried(
    mut cx: HeadlessAppContext,
) {
    let (rig, backend) = rig(
        &mut cx,
        &Setup {
            drop_first_report: true,
            ..Setup::REFERENCE
        },
    );
    let settings = open(&mut cx, backend);
    wait_until(&mut cx, "the first ask", |cx| {
        frame(cx, rig.handle);
        rig.seen.reports.load(Ordering::SeqCst) >= 1
    });
    cx.update_window(rig.handle.into(), |_, window, _| {
        assert!(
            window.try_find("context-compact").is_some(),
            "the row is drawn with no report"
        );
        assert!(window.try_find("context-compact-button").is_none());
        assert!(window.try_find("context-trigger").is_none());
    })
    .unwrap();
    // The next draw asks again, and the report lands.
    cx.update(|cx| settings.update(cx, |_, cx| cx.notify()));
    until_reported(&mut cx, &rig);
    assert!(rig.seen.reports.load(Ordering::SeqCst) >= 2);
    cx.update_window(rig.handle.into(), |_, window, _| {
        assert!(window.try_find("context-compact-button").is_some());
    })
    .unwrap();
}

/// The page's board: the reference's session, its headline, parts, plan and
/// compaction, the limits and the switch.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let _settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    crate::settings::save(
        &mut cx,
        rig.handle,
        out,
        &crate::golden::named("app-settings-context", dark),
    );
}

/// The page crowded: a model with a long name, a window nobody knows (no
/// percent, the count alone), and the same page with no session. Nothing
/// leaves the page's width, and both are drawn for review.
pub(crate) fn crowded(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let long = "Local Ollama:Qwen3-Coder-480B-A35B-Instruct-FP8-Dynamic-Long-Context-Preview";
    let (rig, backend) = rig(
        &mut cx,
        &Setup {
            session: true,
            model: long,
            window: 0,
            ..Setup::REFERENCE
        },
    );
    let _settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    assert_eq!(label(&mut cx, &rig, "context-percent"), "~39.1K");
    cx.update_window(rig.handle.into(), |_, window, _| {
        let page = window.find("context").bounds();
        for id in [
            "context-limits-note",
            "context-window-known",
            "context-trigger",
        ] {
            let found = window.find(id).bounds();
            assert!(
                found.right() <= page.right() && found.left() >= page.left(),
                "{id} stays inside the page"
            );
        }
        for at in 0..3usize {
            let part = window.find(("context-part", at)).bounds();
            assert!(part.right() <= page.right(), "part {at} stays inside");
        }
        assert!(
            window.try_find("context-bar-0").is_some(),
            "the bar fills with what is used when the window is unknown"
        );
    })
    .unwrap();
    crate::settings::save(
        &mut cx,
        rig.handle,
        out,
        &crate::golden::named("app-settings-context-crowded", dark),
    );
}
