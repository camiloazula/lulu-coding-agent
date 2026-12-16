//! The composer's popovers: the model, the provider, the effort, a long model's name.

use super::*;

/// The Model popover board: the tray's model pressed, the switcher over it
/// as a menu: the search field, the server in use's models as a plain list,
/// the one in use ticked in the accent, the pointer over another.
pub(crate) fn model_popover(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let name = &crate::golden::named("app-model-popover", dark);
    let config = board_config();
    let model = config.model.clone();
    let facts = Facts::new(config, model);
    let (handle, session_view) = window(&mut cx, facts, dark);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("fact-model", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.show_model_lists(board_lists(openai_models()), cx);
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
        let session_view = session_view.read(cx);
        assert_eq!(session_view.facts.model(), "nemotron-3.5-lightning");
    });
    save(&mut cx, handle, out, name);
}

/// The Provider popover board: the server in use does not answer, so the
/// tray's provider is `err` with the alert icon; the provider menu over it
/// ticks it, marks it and Groq (whose key is not used) the same way, and
/// ends with the way to Providers in Settings.
pub(crate) fn provider_popover(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let name = &crate::golden::named("app-provider-popover", dark);
    let config = board_config();
    let model = config.model.clone();
    let facts = Facts::new(config, model);
    let (handle, session_view) = window(&mut cx, facts, dark);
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
        session_view.update(cx, |session_view, cx| {
            session_view.show_model_lists(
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

/// The Effort board: the tray's reasoning pressed. The brain before `Low` in
/// the tray, and a menu over it of the levels the server takes, by their
/// titles, `Low` ticked; no title, filter, detail line or keys row.
pub(crate) fn effort_popover(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let name = &crate::golden::named("app-effort-popover", dark);
    let config = effort_config();
    let model = config.model.clone();
    let facts = Facts::new(config, model);
    let (handle, session_view) = window(&mut cx, facts, dark);
    cx.update(|cx| assert_eq!(session_view.read(cx).facts.reasoning_brief(), "Low"));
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
    let (handle, session_view) = window(&mut cx, Facts::new(config, model), dark);
    cx.update(|cx| {
        let facts = &session_view.read(cx).facts;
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
        &crate::golden::named("app-tray-long-model", dark),
    );
}
