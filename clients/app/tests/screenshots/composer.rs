//! The composer's boards (`app.md` §11, §9.1, §9.12), headless: the Model
//! popover over the composer, and the composer with two attachments and a
//! long paste, in bypass. Each renders to `target/screenshots/` and asserts
//! what the board shows is there.

use crate::Settle as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent::model_ops::{ModelList, ModelListState};
use agent::present::Frontend;
use agent::ProviderName;
use capability_permission::Mode;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext};
use lulu_app::facts::Facts;
use lulu_app::sessions::SessionRow;
use lulu_app::views::Workspace;

/// A PNG of `width` × `height` whose pixels `colour` picks, written with
/// stored (uncompressed) deflate blocks so the test needs no encoder.
pub(crate) fn png(width: u32, height: u32, colour: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = !0_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    0xEDB8_8320 ^ (crc >> 1)
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0);
        for x in 0..width {
            raw.extend(colour(x, y));
        }
    }
    let (mut a, mut b) = (1_u32, 0_u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(u8::from(blocks.peek().is_none()));
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(block);
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, *b"IHDR", &header);
    chunk(&mut out, *b"IDAT", &zlib);
    chunk(&mut out, *b"IEND", &[]);
    out
}

pub(crate) fn list(provider: &str, state: ModelListState) -> ModelList {
    ModelList {
        provider: ProviderName::new(provider).unwrap(),
        state: Arc::new(Mutex::new(state)),
        fetch: None,
        words: Frontend::App,
    }
}

pub(crate) fn loaded(provider: &str, models: &[&str]) -> ModelList {
    list(
        provider,
        ModelListState::Loaded(models.iter().map(ToString::to_string).collect()),
    )
}

/// The board's providers: a local Ollama, the `openai` provider on a local
/// server (the model in use), Groq with a key that is not used, Anthropic.
pub(crate) fn board_config() -> agent::Config {
    serde_json::from_value(serde_json::json!({
        "model": {"provider": "openai", "id": "nemotron-3.5-lightning"},
        "providers": {
            "ollama": {"protocol": "openai-compatible", "base_url": "http://127.0.0.1:11434/v1"},
            "openai": {"base_url": "http://127.0.0.1:8080/v1"},
            "groq": {"protocol": "openai-compatible", "base_url": "https://api.groq.com/openai/v1"},
            "anthropic": {}
        }
    }))
    .unwrap()
}

pub(crate) fn window(
    cx: &mut HeadlessAppContext,
    facts: Facts,
    dark: bool,
) -> (gpui_kit::AnyWindowHandle, Entity<Workspace>) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut entity = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut ws = Workspace::new(
                    None,
                    None,
                    facts,
                    PathBuf::from("/Users/you/lulu-coding-agent"),
                    window,
                    cx,
                );
                ws.hold_clock_still();
                ws.set_sessions(
                    vec![SessionRow {
                        tree: None,
                        id: "s-1".to_string(),
                        title: "Shell card says esc skip".to_string(),
                        when: "now".to_string(),
                        age: lulu_app::sessions::Age::Today,
                        at: chrono::DateTime::UNIX_EPOCH + chrono::Duration::days(1),
                        pinned: None,
                    }],
                    Some("s-1".to_string()),
                );
                ws
            });
            entity = Some(workspace.clone());
            let shell = lulu_app::views::Shell::over(workspace, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    (handle.into(), entity.unwrap())
}

/// Move the pointer off the overlay (onto the strip, which has no hover), so
/// a board does not bake in the hover of whatever the last click left under
/// the centred panel.
pub(crate) fn park_pointer(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| window.hover("strip", cx))
        .unwrap();
}

pub(crate) fn save(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    out: &Path,
    name: &str,
) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let image = cx.capture_screenshot(handle).expect("Metal rendering");
    super::golden::record(&image, out, name);
}

/// Let a picture's background work finish and draw it: its hash is taken,
/// then its copy decoded, and each step draws again.
pub(crate) fn settle(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle) {
    for _ in 0..3 {
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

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

/// Whether `part` is drawn now.
fn drawn(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    part: &'static str,
) -> bool {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(part).is_some()
    })
    .unwrap()
}

/// The Model popover board: the tray's model pressed, the picker over the
/// composer with providers as groups, the model in use, a provider whose key
/// is not used linking to Settings, the engine facts on the detail line.
pub(crate) fn model_popover(mut cx: HeadlessAppContext, out: &Path, dark: bool, name: &str) {
    let config = board_config();
    let model = config.model.clone();
    let facts = Facts::new(config, model);
    let (handle, ws) = window(&mut cx, facts, dark);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("fact-model", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.show_model_lists(
                vec![
                    loaded("ollama", &["qwen3-coder:30b", "gemma3:27b"]),
                    loaded("openai", &["nemotron-3.5-lightning", "gpt-oss-20b"]),
                    list(
                        "groq",
                        ModelListState::Error(
                            agent::present::KeyNotUsed::OtherAddress.line(Frontend::App),
                        ),
                    ),
                    loaded("anthropic", &["claude-sonnet-5-5", "claude-opus-5-5"]),
                ],
                cx,
            );
        });
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for part in ["popover", "popover-list", "popover-foot", "fact-model"] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        assert!(
            window
                .try_find(gpui_kit::SharedString::from(
                    "popover-row-model:openai:nemotron-3.5-lightning"
                ))
                .is_some(),
            "the model in use is a row"
        );
        assert!(
            window
                .try_find(gpui_kit::SharedString::from("popover-row-provider:groq"))
                .is_some(),
            "the provider with no usable key is a row"
        );
    })
    .unwrap();
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert_eq!(ws.facts.model(), "nemotron-3.5-lightning");
    });
    park_pointer(&mut cx, handle);
    save(&mut cx, handle, out, name);
}

/// The Effort board: `/effort` run. A fixed set of choices is a menu over its
/// tray fact (§9.12): the two groups with their locked rows, a tick on the
/// one in use, no title, filter, detail line or keys row.
pub(crate) fn effort_popover(mut cx: HeadlessAppContext, out: &Path, dark: bool, name: &str) {
    // A cloud model: the sheet shows its two groups, both locked here (no
    // independent switch, no levels read).
    let mut config = board_config();
    config.model = Some("anthropic:claude-sonnet-5-5".parse().unwrap());
    let model = config.model.clone();
    let facts = Facts::new(config, model);
    let (handle, ws) = window(&mut cx, facts, dark);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        ws.update(cx, |ws, cx| {
            ws.open_popover(lulu_app::views::Which::Effort, window, cx);
        });
        window.render_frame(cx);
        for part in ["popover", "popover-list"] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        for part in [
            "popover-filter",
            "popover-foot",
            "popover-title",
            "popover-scrim",
        ] {
            assert!(window.try_find(part).is_none(), "a menu has no {part}");
        }
        // It hangs over its fact; this model shows no reasoning in the tray,
        // so over the model beside it.
        assert!(window.try_find("fact-reasoning").is_none());
        let menu = window.find("popover").bounds();
        let fact = window.find("fact-model").bounds();
        assert!(menu.bottom() <= fact.top(), "above the fact");
        assert!(
            (menu.left() - fact.left()).abs() < px(1.),
            "on its left edge"
        );
    })
    .unwrap();
    park_pointer(&mut cx, handle);
    save(&mut cx, handle, out, name);
}

/// Choosing a row changes the tray; escape closes the popover.
fn choosing_changes_the_tray(mut cx: HeadlessAppContext) {
    let config = board_config();
    let model = config.model.clone();
    let (handle, ws) = window(&mut cx, Facts::new(config, model), true);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("fact-model", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.show_model_lists(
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
    cx.update(|cx| assert_eq!(ws.read(cx).facts.model(), "gpt-oss-20b"));

    // ⇧⇥ cycles the mode and the tray shows it at once.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("shift-tab", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(
            ws.read(cx).facts.mode(),
            Mode::Bypass,
            "from auto, the default"
        );
    });
    cx.update_window(handle, |_, window, cx| {
        window.press("shift-tab", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| assert_eq!(ws.read(cx).facts.mode(), Mode::Manual));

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
    cx.update(|cx| assert_eq!(ws.read(cx).facts.mode(), Mode::Auto));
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
fn the_queue_and_a_question(mut cx: HeadlessAppContext) {
    let config = board_config();
    let model = config.model.clone();
    let (handle, ws) = window(&mut cx, Facts::new(config, model), true);
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.png");
    std::fs::write(&shot, png(32, 24, |x, y| [x as u8 * 8, y as u8 * 10, 99])).unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("first", cx)));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("second", cx);
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.try_find(("queued", 0usize)).is_some(), "queued");
        ws.update(cx, |ws, cx| {
            ws.attach_paths(std::slice::from_ref(&shot), window, cx);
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
        ws.update(cx, |ws, cx| {
            ws.apply_events(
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
        let ws = ws.read(cx);
        assert!(ws.conversation.running(), "the turn was not stopped");
        assert!(
            ws.conversation.waiting.is_some(),
            "the grey button is not an answer"
        );
    });
    cx.update_window(handle, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert!(
            ws.conversation.waiting.is_none(),
            "esc answered the question"
        );
    });
}

/// The composer with two images, a long paste and typed text, bypass in the
/// tray (the States board's composer).
pub(crate) fn attachments(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let config = board_config();
    let model = config.model.clone();
    let (handle, ws) = window(&mut cx, Facts::new(config, model), dark);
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
        ws.update(cx, |ws, cx| ws.set_mode(Mode::Bypass, cx));
    });
    cx.update_window(handle, |_, window, cx| {
        let ws = ws.clone();
        ws.update(cx, |ws, cx| {
            ws.attach_paths(&[shot.clone(), diagram.clone()], window, cx);
            assert!(ws.paste_text(&log, window, cx), "a long paste is held");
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
        assert_eq!(ws.read(cx).facts.mode(), Mode::Bypass);
    });
    cx.settle();
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-composer-attachments", dark),
    );

    // A press on the card opens the image whole in the lightbox, drawn at its
    // own size: 160 × 112 is smaller than the room, so the panel is the
    // title row's least width (`MIN_WIDTH`, 320 px) with the image centred in
    // it. esc closes it, and the card is still there.
    open_first_image(&mut cx, handle);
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
        &mut cx,
        handle,
        out,
        &super::golden::named("app-composer-image", dark),
    );
    press_key(&mut cx, handle, "escape");
    assert!(!drawn(&mut cx, handle, "lightbox-overlay"), "esc closes it");
    assert!(drawn(&mut cx, handle, "attached-1"));

    // The other ways out, each from a fresh open of the first image.
    cx.update(lulu_app::keymap::bind);
    // A press on the scrim where the panel is not.
    open_first_image(&mut cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.click_at("lightbox-scrim", gpui_kit::point(px(10.), px(10.)), cx);
    })
    .unwrap();
    assert!(
        !drawn(&mut cx, handle, "lightbox-overlay"),
        "a press on the scrim closes it"
    );
    // `⌘W`.
    open_first_image(&mut cx, handle);
    press_key(&mut cx, handle, "cmd-w");
    assert!(!drawn(&mut cx, handle, "lightbox-overlay"), "⌘W closes it");
    // esc gives the keyboard back to the composer's text: a key typed now
    // is in the text.
    open_first_image(&mut cx, handle);
    press_key(&mut cx, handle, "escape");
    cx.update_window(handle, |_, window, cx| {
        window.input("!", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        cx.update(|cx| ws.read(cx).draft(cx)).contains('!'),
        "the composer has the keyboard again"
    );
    // `⌘K` over it: the palette takes its place, and esc closes the palette
    // and not the lightbox, which is already gone.
    open_first_image(&mut cx, handle);
    press_key(&mut cx, handle, "cmd-k");
    assert!(
        drawn(&mut cx, handle, "palette-overlay"),
        "⌘K opens the palette"
    );
    assert!(
        !drawn(&mut cx, handle, "lightbox-overlay"),
        "and the lightbox gives way"
    );
    press_key(&mut cx, handle, "escape");
    assert!(!drawn(&mut cx, handle, "palette-overlay"), "esc closes it");
    // `⇧⌘O` over it: the pane opens in its place, and a second press closes it.
    open_first_image(&mut cx, handle);
    press_key(&mut cx, handle, "cmd-shift-o");
    assert!(
        !drawn(&mut cx, handle, "lightbox-overlay"),
        "⇧⌘O closes the lightbox"
    );
    assert!(
        cx.update(|cx| ws.read(cx).pane_open()),
        "and opens the pane"
    );
    press_key(&mut cx, handle, "cmd-shift-o");
    assert!(
        !cx.update(|cx| ws.read(cx).pane_open()),
        "and a second press closes the pane"
    );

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

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    choosing_changes_the_tray(context());
    the_queue_and_a_question(context());
}
