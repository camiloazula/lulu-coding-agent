//! The composer's boards (`app.md` §11, §9.1, §9.12), headless: the Model
//! popover over the composer, the tray with a long model id, and the
//! composer with two attachments and a long paste, in bypass. Each renders
//! to `target/screenshots/` and asserts what the board shows is there.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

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
use lulu_app::views::SessionView;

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
) -> (gpui_kit::AnyWindowHandle, Entity<SessionView>) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut entity = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut ws = SessionView::new(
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

/// The board's lists: Ollama's two, the server in use's two, Groq's key not
/// used, Anthropic's two.
fn board_lists(openai: ModelListState) -> Vec<ModelList> {
    vec![
        loaded("ollama", &["qwen3-coder:30b", "gemma3:27b"]),
        list("openai", openai),
        list(
            "groq",
            ModelListState::Error(
                agent::present::KeyNotUsed::OtherAddress
                    .line(Frontend::App)
                    .into(),
            ),
        ),
        loaded("anthropic", &["claude-sonnet-5-5", "claude-opus-5-5"]),
    ]
}

/// The models the board's server in use lists.
fn openai_models() -> ModelListState {
    ModelListState::Loaded(
        ["gpt-oss-20b", "nemotron-3.5-lightning", "qwen3.8-35b-a3b"]
            .map(str::to_string)
            .to_vec(),
    )
}

/// Assert `part` is a menu over `fact`: above it, on its left edge, with no
/// title, keys row or scrim.
fn hangs_over(window: &gpui_kit::Window, fact: &'static str) {
    for part in ["popover-foot", "popover-title", "popover-scrim"] {
        assert!(window.try_find(part).is_none(), "a menu has no {part}");
    }
    let menu = window.find("popover").bounds();
    let fact = window.find(fact).bounds();
    assert!(menu.bottom() <= fact.top(), "above the fact");
    assert!(
        (menu.left() - fact.left()).abs() < px(1.),
        "on its left edge"
    );
}

/// The Model popover board: the tray's model pressed, the switcher over it
/// as a menu: the search field, the server in use's models as a plain list,
/// the one in use ticked in the accent, the pointer over another.
pub(crate) fn model_popover(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let name = &super::golden::named("app-model-popover", dark);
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
            ws.show_model_lists(board_lists(openai_models()), cx);
        });
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for part in ["popover", "popover-filter", "popover-list", "fact-model"] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        hangs_over(window, "fact-model");
        for row in [
            "popover-row-model:openai:gpt-oss-20b",
            "popover-row-model:openai:nemotron-3.5-lightning",
            "popover-row-model:openai:qwen3.8-35b-a3b",
        ] {
            assert!(
                window.try_find(gpui_kit::SharedString::from(row)).is_some(),
                "{row} is listed"
            );
        }
        assert!(
            window
                .try_find(gpui_kit::SharedString::from(
                    "popover-row-model:ollama:gemma3:27b"
                ))
                .is_none(),
            "another provider's models are on its own list"
        );
        window.hover(
            gpui_kit::SharedString::from("popover-row-model:openai:gpt-oss-20b"),
            cx,
        );
    })
    .unwrap();
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert_eq!(ws.facts.model(), "nemotron-3.5-lightning");
    });
    save(&mut cx, handle, out, name);
}

/// The Provider popover board: the server in use does not answer, so the
/// tray's provider is `err` with the alert icon; the provider menu over it
/// ticks it, marks it and Groq (whose key is not used) the same way, and
/// ends with the way to Providers in Settings.
pub(crate) fn provider_popover(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let name = &super::golden::named("app-provider-popover", dark);
    let config = board_config();
    let model = config.model.clone();
    let facts = Facts::new(config, model);
    let (handle, ws) = window(&mut cx, facts, dark);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("fact-provider-alert").is_none(),
            "a server not heard from yet is not marked"
        );
        window.click("fact-provider", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.show_model_lists(
                board_lists(ModelListState::Error(
                    "Could not reach http://127.0.0.1:8080/v1: connection refused.".into(),
                )),
                cx,
            );
        });
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        hangs_over(window, "fact-provider");
        assert!(
            window.try_find("fact-provider-alert").is_some(),
            "the tray marks the provider in use"
        );
        for failing in ["provider:openai", "provider:groq", "provider:anthropic"] {
            assert!(
                window
                    .try_find(gpui_kit::SharedString::from(format!(
                        "popover-alert-{failing}"
                    )))
                    .is_some(),
                "{failing} is marked"
            );
        }
        assert!(window
            .try_find(gpui_kit::SharedString::from(
                "popover-alert-provider:ollama"
            ))
            .is_none());
        assert!(window
            .try_find(gpui_kit::SharedString::from("popover-row-providers"))
            .is_some());
    })
    .unwrap();
    park_pointer(&mut cx, handle);
    save(&mut cx, handle, out, name);
}

/// The config of the Effort board: the server in use declares its levels.
fn effort_config() -> agent::Config {
    let mut config = board_config();
    config
        .providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .effort_levels = Some(
        ["none", "low", "medium", "high", "xhigh"]
            .map(str::to_string)
            .to_vec(),
    );
    config.set_effort(&ProviderName::openai(), "low");
    config
}

/// The Effort board: the tray's reasoning pressed. The brain before `Low` in
/// the tray, and a menu over it of the levels the server takes, by their
/// titles, `Low` ticked; no title, filter, detail line or keys row.
pub(crate) fn effort_popover(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let name = &super::golden::named("app-effort-popover", dark);
    let config = effort_config();
    let model = config.model.clone();
    let facts = Facts::new(config, model);
    let (handle, ws) = window(&mut cx, facts, dark);
    cx.update(|cx| assert_eq!(ws.read(cx).facts.reasoning_brief(), "Low"));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("fact-reasoning", cx);
        window.render_frame(cx);
        assert!(window.try_find("popover-filter").is_none(), "a fixed set");
        hangs_over(window, "fact-reasoning");
        for level in ["none", "low", "medium", "high", "xhigh"] {
            assert!(
                window
                    .try_find(gpui_kit::SharedString::from(format!("popover-row-{level}")))
                    .is_some(),
                "{level} is a row"
            );
        }
    })
    .unwrap();
    park_pointer(&mut cx, handle);
    save(&mut cx, handle, out, name);
}

/// The long-name board's model, as a local engine names a quantized build.
const LONG_MODEL: &str = "unsloth/Qwen4-35B-A3B-GGUF:UD-Q4_K_M";

/// The config of the long-name board: a local server named `splash` serving
/// [`LONG_MODEL`] at `Extra` reasoning, with the default profile, Agents.
fn long_model_config() -> agent::Config {
    let splash = ProviderName::new("splash").unwrap();
    let mut config: agent::Config = serde_json::from_value(serde_json::json!({
        "model": {"provider": "splash", "id": LONG_MODEL},
        "providers": {
            "splash": {"protocol": "openai-compatible", "base_url": "http://127.0.0.1:8080/v1"}
        }
    }))
    .unwrap();
    config.providers.get_mut(&splash).unwrap().effort_levels = Some(
        ["low", "medium", "high", "xhigh"]
            .map(str::to_string)
            .to_vec(),
    );
    config.set_effort(&splash, "xhigh");
    config
}

/// The tray's long-name board (`app-tray-long-model`, §7): a model whose id
/// is wider than the model's fact may be, in a column wide enough for the
/// profile. The model is cut with an ellipsis inside its 220 px, its chevron
/// whole, and the reasoning, the profile and the meter keep their words; the
/// pointer on the model shows its whole id as the tooltip.
pub(crate) fn long_model_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let config = long_model_config();
    let model = config.model.clone();
    let (handle, ws) = window(&mut cx, Facts::new(config, model), dark);
    cx.update(|cx| {
        let facts = &ws.read(cx).facts;
        assert_eq!(facts.model(), LONG_MODEL);
        assert_eq!(facts.reasoning_brief(), "Extra");
        assert_eq!(facts.profile().title(), "Agents");
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for part in [
            "fact-mode",
            "fact-provider",
            "fact-model",
            "fact-reasoning",
            "fact-profile",
        ] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        let model = window.find("fact-model").bounds();
        assert!(
            model.size.width <= px(220.5),
            "the model is held to its widest, {:?}",
            model.size.width
        );
        assert!(
            model.size.width >= px(219.5),
            "the long id reaches the cap and is cut, {:?}",
            model.size.width
        );
        let reasoning = window.find("fact-reasoning").bounds();
        let profile = window.find("fact-profile").bounds();
        assert!(model.right() <= reasoning.left(), "the model ends before");
        assert!(reasoning.right() <= profile.left());
        // The tray's left side ends 8 px before the meter: the profile is
        // inside it, so nothing of it is cut.
        let meter = window.find("meter").bounds();
        assert!(
            profile.right() + px(8.) <= meter.left() + px(0.5),
            "the profile is whole: it ends at {:?}, the meter starts at {:?}",
            profile.right(),
            meter.left()
        );
        window.hover("fact-model", cx);
    })
    .unwrap();
    for _ in 0..4 {
        cx.advance_clock(std::time::Duration::from_millis(250));
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-tray-long-model", dark),
    );
}

/// The switchers by hand: the model list searched and a model chosen from
/// it, a provider chosen opening its models, a provider that fails marked
/// in the tray and the model list saying why, and a level chosen on the
/// effort menu.
fn the_switchers_search_choose_and_mark(mut cx: HeadlessAppContext) {
    let config = effort_config();
    let model = config.model.clone();
    let (handle, ws) = window(&mut cx, Facts::new(config, model), true);
    let row = |id: &str| gpui_kit::SharedString::from(format!("popover-row-{id}"));
    let lists = |cx: &mut HeadlessAppContext, openai: ModelListState| {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.show_model_lists(board_lists(openai), cx)));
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
    cx.update(|cx| assert_eq!(ws.read(cx).facts.model(), "qwen3.8-35b-a3b"));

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
        let ws = ws.read(cx);
        assert_eq!(ws.facts.model(), "gemma3:27b");
        assert_eq!(ws.facts.provider().unwrap().as_str(), "ollama");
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
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.facts.heard_from(
                ProviderName::new("ollama").unwrap(),
                Some("connection refused".into()),
            );
            cx.notify();
        });
    });
    let marked = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("fact-provider-alert").is_some()
        })
        .unwrap()
    };
    assert!(marked(&mut cx), "a provider that fails is marked");
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.facts
                .heard_from(ProviderName::new("ollama").unwrap(), None);
            cx.notify();
        });
    });
    assert!(!marked(&mut cx), "and not once it answers");

    // The effort menu: a level chosen moves the tray's words.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.set_model("openai:nemotron-3.5-lightning".parse().unwrap(), cx);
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
    cx.update(|cx| assert_eq!(ws.read(cx).facts.reasoning_brief(), "High"));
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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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
    the_switchers_search_choose_and_mark(context());
    the_queue_and_a_question(context());
}
