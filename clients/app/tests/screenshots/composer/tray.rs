//! The switchers searched and chosen, the tray they change, the queue, the attachments.

use super::*;

/// Click the first attached image's card and let its picture draw, so the
/// lightbox is open and decoded.
fn open_first_image(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| {
        window.click(gpui_kit::SharedString::from("attached-1"), cx);
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx, handle);
}

/// Press `key` in the window and draw it.
fn press_key(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle, key: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.press(key, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// Tells the tray how the provider in use, ollama, last answered: `problem`
/// when it failed.
fn ollama_answered(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
    problem: Option<&str>,
) {
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.facts.heard_from(
                ProviderName::new("ollama").unwrap(),
                problem.map(Into::into),
            );
            cx.notify();
        });
    });
}

/// Whether the tray marks the provider in use as failing.
fn provider_marked(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("fact-provider-alert").is_some()
    })
    .unwrap()
}

/// The switchers by hand: the model list searched and a model chosen from
/// it, a provider chosen opening its models, a provider that fails marked
/// in the tray and the model list saying why, and a level chosen on the
/// effort menu.
pub(super) fn the_switchers_search_choose_and_mark(mut cx: HeadlessAppContext) {
    let config = effort_config();
    let model = config.model.clone();
    let (handle, session_view) = window(&mut cx, Facts::new(config, model), true);
    let row = |id: &str| gpui_kit::SharedString::from(format!("popover-row-{id}"));
    let lists = |cx: &mut HeadlessAppContext, openai: ModelListState| {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.show_model_lists(board_lists(openai), cx);
            });
        });
    };

    // Search: letters narrow the list, and `enter` takes the first left.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("fact-model", cx);
        window.render_frame(cx);
    })
    .unwrap();
    lists(&mut cx, openai_models());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("qwen", cx);
        window.render_frame(cx);
        assert!(window
            .try_find(row("model:openai:qwen3.8-35b-a3b"))
            .is_some());
        assert!(
            window.try_find(row("model:openai:gpt-oss-20b")).is_none(),
            "the search left it out"
        );
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.try_find("popover").is_none(), "choosing closes it");
    })
    .unwrap();
    cx.update(|cx| assert_eq!(session_view.read(cx).facts.model(), "qwen3.8-35b-a3b"));

    // A provider chosen opens the model menu on its models.
    cx.update_window(handle, |_, window, cx| {
        window.click("fact-provider", cx);
        window.render_frame(cx);
    })
    .unwrap();
    lists(&mut cx, openai_models());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(row("provider:ollama"), cx);
        window.render_frame(cx);
        assert!(
            window.try_find("popover-filter").is_some(),
            "the model menu"
        );
        hangs_over(window, "fact-model");
        window.click(row("model:ollama:gemma3:27b"), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert_eq!(session_view.facts.model(), "gemma3:27b");
        assert_eq!(session_view.facts.provider().unwrap().as_str(), "ollama");
    });

    // Groq's key is not used: chosen, its model list says why in `err` and
    // links to its form.
    cx.update_window(handle, |_, window, cx| {
        window.click("fact-provider", cx);
        window.render_frame(cx);
    })
    .unwrap();
    lists(&mut cx, openai_models());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popover-alert-provider:groq").is_some());
        assert!(window.try_find("popover-alert-provider:ollama").is_none());
        window.click(row("provider:groq"), cx);
        window.render_frame(cx);
        assert!(
            window.try_find("popover-filter").is_some(),
            "the model menu"
        );
        assert!(
            window.try_find(row("provider:groq")).is_some(),
            "why it lists none"
        );
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("popover").is_none());
    })
    .unwrap();

    // The provider in use stops answering: the tray marks it once a list
    // says so, and clears it when one answers again.
    ollama_answered(&mut cx, &session_view, Some("connection refused"));
    assert!(
        provider_marked(&mut cx, handle),
        "a provider that fails is marked"
    );
    ollama_answered(&mut cx, &session_view, None);
    assert!(!provider_marked(&mut cx, handle), "and not once it answers");

    // The effort menu: a level chosen moves the tray's words.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_model("openai:nemotron-3.5-lightning".parse().unwrap(), cx);
        });
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("fact-reasoning", cx);
        window.render_frame(cx);
        window.click(row("high"), cx);
        window.render_frame(cx);
        assert!(window.try_find("popover").is_none(), "choosing closes it");
    })
    .unwrap();
    cx.update(|cx| assert_eq!(session_view.read(cx).facts.reasoning_brief(), "High"));
}

/// Choosing a row changes the tray; escape closes the popover.
pub(super) fn choosing_changes_the_tray(mut cx: HeadlessAppContext) {
    let config = board_config();
    let model = config.model.clone();
    let (handle, session_view) = window(&mut cx, Facts::new(config, model), true);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("fact-model", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.show_model_lists(
                vec![loaded("openai", &["nemotron-3.5-lightning", "gpt-oss-20b"])],
                cx,
            );
        });
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(
            gpui_kit::SharedString::from("popover-row-model:openai:gpt-oss-20b"),
            cx,
        );
        window.render_frame(cx);
        assert!(window.try_find("popover").is_none(), "choosing closes it");
    })
    .unwrap();
    cx.update(|cx| assert_eq!(session_view.read(cx).facts.model(), "gpt-oss-20b"));

    // ⇧⇥ cycles the mode and the tray shows it at once.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("shift-tab", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(
            session_view.read(cx).facts.mode(),
            Mode::Bypass,
            "from auto, the default"
        );
    });
    cx.update_window(handle, |_, window, cx| {
        window.press("shift-tab", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| assert_eq!(session_view.read(cx).facts.mode(), Mode::Manual));

    // The mode fact opens its menu: a press on a row chooses, a press on the
    // fact again closes it without opening it anew, and `escape` closes it.
    cx.update_window(handle, |_, window, cx| {
        window.click("fact-mode", cx);
        window.render_frame(cx);
        window.click(gpui_kit::SharedString::from("popover-row-auto"), cx);
        window.render_frame(cx);
        assert!(window.try_find("popover").is_none(), "choosing closes it");
    })
    .unwrap();
    cx.update(|cx| assert_eq!(session_view.read(cx).facts.mode(), Mode::Auto));
    cx.update_window(handle, |_, window, cx| {
        window.click("fact-mode", cx);
        window.render_frame(cx);
        assert!(window.try_find("popover").is_some());
        window.click("fact-mode", cx);
        window.render_frame(cx);
        assert!(window.try_find("popover").is_none(), "its fact closes it");
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.click("fact-mode", cx);
        window.render_frame(cx);
        assert!(window.try_find("popover").is_some());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("popover").is_none());
    })
    .unwrap();
}

/// Behind a running turn `enter` queues; taking a queued message back brings
/// its images back under their chips; under a question `esc` and the grey
/// button leave the turn alone.
pub(super) fn the_queue_and_a_question(mut cx: HeadlessAppContext) {
    let config = board_config();
    let model = config.model.clone();
    let (handle, session_view) = window(&mut cx, Facts::new(config, model), true);
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.png");
    std::fs::write(&shot, png(32, 24, |x, y| [x as u8 * 8, y as u8 * 10, 99])).unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.begin_turn("first", cx));
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("second", cx);
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.try_find(("queued", 0usize)).is_some(), "queued");
        session_view.update(cx, |session_view, cx| {
            session_view.attach_paths(std::slice::from_ref(&shot), window, cx);
        });
        window.input("third", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.try_find(("queued", 1usize)).is_some());
        assert!(
            window.try_find("attached-1").is_none(),
            "its image went with it"
        );
        window.click(("edit-queued", 1usize), cx);
        window.render_frame(cx);
        assert!(window.try_find(("queued", 1usize)).is_none(), "taken back");
        assert!(
            window.try_find("attached-1").is_some(),
            "its image is back under its chip"
        );
    })
    .unwrap();

    // A question: the grey button does nothing; `esc` is the question's safe
    // choice, answered on its card.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(
                vec![agent::AgentEvent::ApprovalRequest {
                    approval_id: 1,
                    tool_name: "write".to_string(),
                    label: agent::capabilities_core::tool_label("write", &serde_json::json!({})),
                    args: serde_json::json!({}),
                    call_id: "c".to_string(),
                    session_rule: None,
                    findings: Vec::new(),
                }],
                cx,
            );
        });
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(
            session_view.conversation.running(),
            "the turn was not stopped"
        );
        assert!(
            session_view.conversation.waiting.is_some(),
            "the grey button is not an answer"
        );
    });
    cx.update_window(handle, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(
            session_view.conversation.waiting.is_none(),
            "esc answered the question"
        );
    });
}

/// The composer with two images, a long paste and typed text, bypass in the
/// tray (the States board's composer).
pub(crate) fn attachments(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let config = board_config();
    let model = config.model.clone();
    let (handle, session_view) = window(&mut cx, Facts::new(config, model), dark);
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.png");
    std::fs::write(
        &shot,
        png(160, 112, |x, y| {
            [(x * 255 / 160) as u8, 112, (y * 255 / 112) as u8]
        }),
    )
    .unwrap();
    let diagram = dir.path().join("diagram.png");
    std::fs::write(&diagram, png(160, 112, |x, y| [240, (x ^ y) as u8, 90])).unwrap();
    let log = "error[E0599]: no method named `layout`\n".repeat(212);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("why does the layout break? ", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_mode(Mode::Bypass, cx);
        });
    });
    cx.update_window(handle, |_, window, cx| {
        let session_view = session_view.clone();
        session_view.update(cx, |session_view, cx| {
            session_view.attach_paths(&[shot.clone(), diagram.clone()], window, cx);
            assert!(
                session_view.paste_text(&log, window, cx),
                "a long paste is held"
            );
        });
        window.render_frame(cx);
        window.render_frame(cx);
        window.render_frame(cx);
        for part in [
            "attachments",
            "attached-1",
            "attached-2",
            "pasted-3",
            "composer",
        ] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(session_view.read(cx).facts.mode(), Mode::Bypass);
    });
    cx.settle();
    save(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-composer-attachments", dark),
    );

    the_lightbox_opens_whole(&mut cx, handle, out, dark);
    the_other_ways_out(&mut cx, handle, &session_view);
    a_remove_takes_the_attachment(&mut cx, handle);
}

/// A press on the card opens the image whole in the lightbox, at its own
/// size, and its board; `esc` closes it and the card is still there.
fn the_lightbox_opens_whole(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    out: &Path,
    dark: bool,
) {
    // A press on the card opens the image whole in the lightbox, drawn at its
    // own size: 160 × 112 is smaller than the room, so the panel is the
    // title row's least width (`MIN_WIDTH`, 320 px) with the image centred in
    // it. esc closes it, and the card is still there.
    open_first_image(cx, handle);
    cx.update_window(handle, |_, window, _| {
        assert!(
            window.try_find("lightbox-overlay").is_some(),
            "the lightbox opens"
        );
        assert!(window.try_find("lightbox-scrim").is_some());
        let panel = window.find("lightbox").bounds();
        assert!(
            (panel.size.width.as_f32() - 320.).abs() < 0.5,
            "the panel is its least width: {}",
            panel.size.width.as_f32()
        );
        let image = window.find("lightbox-image").bounds();
        assert_eq!(
            (image.size.width.as_f32(), image.size.height.as_f32()),
            (160., 112.),
            "the image is drawn at its own size"
        );
        assert!(window
            .find("lightbox-title")
            .value()
            .is_some_and(|facts| facts.contains("160×112")));
    })
    .unwrap();
    save(
        cx,
        handle,
        out,
        &crate::golden::named("app-composer-image", dark),
    );
    press_key(cx, handle, "escape");
    assert!(!drawn(cx, handle, "lightbox-overlay"), "esc closes it");
    assert!(drawn(cx, handle, "attached-1"));
}

/// The other ways out of the lightbox, each from a fresh open of the first
/// image: the scrim, `⌘W`, `esc`, `⌘K` and `⇧⌘O`.
fn the_other_ways_out(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    session_view: &Entity<SessionView>,
) {
    // The other ways out, each from a fresh open of the first image.
    cx.update(lulu_app::keymap::bind);
    // A press on the scrim where the panel is not.
    open_first_image(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.click_at("lightbox-scrim", gpui_kit::point(px(10.), px(10.)), cx);
    })
    .unwrap();
    assert!(
        !drawn(cx, handle, "lightbox-overlay"),
        "a press on the scrim closes it"
    );
    // `⌘W`.
    open_first_image(cx, handle);
    press_key(cx, handle, "cmd-w");
    assert!(!drawn(cx, handle, "lightbox-overlay"), "⌘W closes it");
    // esc gives the keyboard back to the composer's text: a key typed now
    // is in the text.
    open_first_image(cx, handle);
    press_key(cx, handle, "escape");
    cx.update_window(handle, |_, window, cx| {
        window.input("!", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        cx.update(|cx| session_view.read(cx).draft(cx))
            .contains('!'),
        "the composer has the keyboard again"
    );
    // `⌘K` over it: the palette takes its place, and esc closes the palette
    // and not the lightbox, which is already gone.
    open_first_image(cx, handle);
    press_key(cx, handle, "cmd-k");
    assert!(drawn(cx, handle, "palette-overlay"), "⌘K opens the palette");
    assert!(
        !drawn(cx, handle, "lightbox-overlay"),
        "and the lightbox gives way"
    );
    press_key(cx, handle, "escape");
    assert!(!drawn(cx, handle, "palette-overlay"), "esc closes it");
    // `⇧⌘O` over it: the pane opens in its place, and a second press closes it.
    open_first_image(cx, handle);
    press_key(cx, handle, "cmd-shift-o");
    assert!(
        !drawn(cx, handle, "lightbox-overlay"),
        "⇧⌘O closes the lightbox"
    );
    assert!(
        cx.update(|cx| session_view.read(cx).pane_open()),
        "and opens the pane"
    );
    press_key(cx, handle, "cmd-shift-o");
    assert!(
        !cx.update(|cx| session_view.read(cx).pane_open()),
        "and a second press closes the pane"
    );
}

/// A remove takes the attachment and its chip out, and opens no lightbox.
fn a_remove_takes_the_attachment(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle) {
    // A remove takes the attachment and its chip out, and does not open the
    // lightbox of the card it is in.
    cx.update_window(handle, |_, window, cx| {
        window.click(gpui_kit::SharedString::from("remove-[Image #2]"), cx);
        window.render_frame(cx);
        assert!(window.try_find("attached-2").is_none(), "the image is gone");
        assert!(window.try_find("attached-1").is_some());
        assert!(
            window.try_find("lightbox-overlay").is_none(),
            "a remove does not open the lightbox"
        );
    })
    .unwrap();
}
