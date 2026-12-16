//! /status and the copy buttons: what a command reads out of the session.

use super::*;

/// `/status` opens the report as a read-only popover, the SDK's groups and
/// rows (`changed files` among the capabilities', the `Limits` group), and
/// opens on the first warning.
pub(super) fn status(mut cx: HeadlessAppContext) {
    let (handle, session_view) = window(&mut cx, PathBuf::from("/Users/you/lulu-coding-agent"));
    for route in ROUTES {
        ask(&mut cx, handle, &session_view, Builtin::Status, route);
        cx.update(|cx| {
            assert_eq!(
                session_view.read(cx).open_popover_kind(),
                Some(TrayFact::Status),
                "{route:?}"
            );
        });
        let report = StatusReport {
            workspace: vec![StatusRow::new("cwd", "lulu-coding-agent")],
            model: vec![StatusRow::new("max tokens", "4096")],
            limits: vec![StatusRow::new(
                "context window",
                "32768 tokens (from the engine)",
            )],
            openai: Vec::new(),
            capabilities: vec![StatusRow::new("changed files", "2 (1 modified, 1 added)")],
            checks: vec![StatusRow::new("grounding", "off")],
            warnings: vec!["No API key is set for openai.".to_string()],
        };
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.show_status_report(&report, cx);
            });
        });
        frame(&mut cx, handle);
        for row in [
            "Project/cwd",
            "Model/max tokens",
            "Limits/context window",
            "Capabilities/changed files",
            "Checks/grounding",
            "warning/0",
        ] {
            assert!(
                has(&mut cx, handle, format!("popover-row-{row}")),
                "{route:?}: the {row} row"
            );
        }
        assert!(!has(&mut cx, handle, "popover-row-OpenAI/strict tools"));
        // A read-only report has no filter: a letter jumps to the next row
        // that starts with it (and never narrows the list), `space` does
        // nothing.
        assert!(!has(&mut cx, handle, "popover-filter"), "{route:?}");
        press(&mut cx, handle, "m");
        cx.update(|cx| {
            assert_eq!(
                session_view.read(cx).open_popover_focus().as_deref(),
                Some("Model/max tokens"),
                "{route:?}"
            );
        });
        press(&mut cx, handle, "c");
        cx.update(|cx| {
            assert_eq!(
                session_view.read(cx).open_popover_focus().as_deref(),
                Some("Limits/context window"),
                "{route:?}"
            );
        });
        press(&mut cx, handle, "space");
        cx.update(|cx| {
            assert_eq!(
                session_view.read(cx).open_popover_focus().as_deref(),
                Some("Limits/context window"),
                "{route:?}"
            );
        });
        assert!(has(&mut cx, handle, "popover-row-Project/cwd"), "{route:?}");
        // Read only: `enter` on a fact does nothing, `esc` closes.
        press(&mut cx, handle, "enter");
        cx.update(|cx| {
            assert_eq!(
                session_view.read(cx).open_popover_kind(),
                Some(TrayFact::Status)
            );
        });
        press(&mut cx, handle, "escape");
        cx.update(|cx| assert_eq!(session_view.read(cx).open_popover_kind(), None));
    }

    // With no agent to ask, the sheet stays on its reading line until a
    // report is handed in.
    ask(&mut cx, handle, &session_view, Builtin::Status, Route::Menu);
    assert!(has(&mut cx, handle, "popover"));
    assert!(!has(&mut cx, handle, "popover-row-Project/cwd"));
}

/// `/copy` puts the reducer's last answer on the clipboard, scrubbed of what
/// a terminal would obey, and says so in the terminal's words.
pub(super) fn copy(mut cx: HeadlessAppContext) {
    let (handle, session_view) = window(&mut cx, PathBuf::from("/Users/you/lulu-coding-agent"));
    for route in ROUTES {
        // Before any answer there is nothing to copy.
        ask(&mut cx, handle, &session_view, Builtin::Copy, route);
        assert_eq!(
            saying(&mut cx, &session_view).as_deref(),
            Some(agent::present::NOTHING_TO_COPY),
            "{route:?}"
        );
    }

    // A thought in the middle of the answer does not cut it, and a control
    // sequence in the model's text does not reach the clipboard.
    answered(
        &mut cx,
        &session_view,
        &[
            text("The bridge hands calls over. "),
            AgentEvent::ThinkingDelta {
                data: "wait, what else?".to_string(),
            },
            text("A `oneshot` returns\u{1b}[2J the reply."),
        ],
    );
    let expected = "The bridge hands calls over. A `oneshot` returns[2J the reply.";
    for route in ROUTES {
        cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new())));
        ask(&mut cx, handle, &session_view, Builtin::Copy, route);
        let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some(expected), "{route:?}");
        assert_eq!(
            saying(&mut cx, &session_view),
            Some(agent::present::copied_last_response(
                expected.chars().count()
            )),
            "{route:?}"
        );
    }
    assert_eq!(
        turns(&mut cx, &session_view),
        1,
        "no turn was started for it"
    );
}

/// Every part of a turn copies on its own (`app.md` §15): your message, the
/// answer and a fenced block of it each from its own control, which then
/// says it copied; `/copy 2` reaches the answer before the last from the
/// keyboard.
pub(super) fn copy_each_part(mut cx: HeadlessAppContext) {
    let (handle, session_view) = window(&mut cx, PathBuf::from("/Users/you/lulu-coding-agent"));
    let clipboard = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };
    let label = |cx: &mut HeadlessAppContext, id: &str| {
        let id = ElementId::Name(SharedString::from(id.to_string()));
        cx.update_window(handle.into(), |_, window, _| {
            window
                .try_find(id)
                .and_then(|found| found.label().map(ToString::to_string))
        })
        .unwrap()
    };
    // A part's control shows while the pointer is over the part, as for a
    // person: the pointer goes there first.
    let hover = |cx: &mut HeadlessAppContext, id: ElementId| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.hover(id, cx);
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
    };
    answered(&mut cx, &session_view, &[text("The first answer.")]);
    answered(
        &mut cx,
        &session_view,
        &[text(
            "Run it:\n\n```sh\ncargo test\n```\n\nThen \u{1b}[2Jread.",
        )],
    );
    frame(&mut cx, handle);

    // The keyboard's way to an earlier answer.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text("/copy 2", window, cx);
        });
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("The first answer."));
    assert_eq!(
        saying(&mut cx, &session_view),
        Some(agent::present::copied_response_back(2, 17))
    );

    // The last turn (rows: the first turn's message, answer and footer, then
    // this one's message and answer): its message, its answer (block 1), and
    // the code in it, each alone.
    assert_eq!(
        label(&mut cx, "copy-message-1").as_deref(),
        Some("Copy your message")
    );
    hover(&mut cx, ElementId::from(("user", 3usize)));
    crate::cards::click(&mut cx, handle, ElementId::Name("copy-message-1".into()));
    assert_eq!(clipboard(&mut cx).as_deref(), Some("what is it?"));
    assert_eq!(
        label(&mut cx, "copy-message-1").as_deref(),
        Some("Copied"),
        "the control says it copied"
    );
    hover(&mut cx, ElementId::from(("answer", 4usize)));
    crate::cards::click(&mut cx, handle, ElementId::Name("copy-answer-1-1".into()));
    assert_eq!(
        clipboard(&mut cx).as_deref(),
        Some("Run it:\n\n```sh\ncargo test\n```\n\nThen [2Jread."),
        "the answer as the model wrote it, scrubbed"
    );
    assert_eq!(
        label(&mut cx, "copy-message-1").as_deref(),
        Some("Copy your message"),
        "one part says it copied at a time"
    );
    // The code block's control is keyed by where the block starts in the
    // answer.
    let code = (0..40)
        .map(|start| format!("copy-code-1-1-{start}"))
        .find(|id| label(&mut cx, id).is_some())
        .expect("the code block has its copy control");
    crate::cards::click(&mut cx, handle, ElementId::Name(code.into()));
    assert_eq!(
        clipboard(&mut cx)
            .map(|code| code.trim_end().to_string())
            .as_deref(),
        Some("cargo test"),
        "the code alone"
    );
}
