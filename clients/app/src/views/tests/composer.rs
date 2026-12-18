//! Pins of the composer's popovers, of what `esc` closes first, and of the
//! queue's own hands: which popover each tray fact opens, what it lists and
//! where the keyboard is, what `↓` and `⏎` change in the facts, and the
//! order `esc` walks. The queue's order behind a turn is `outbox.rs`'s. The
//! Model and Provider popovers read model lists the test hands them
//! (`SessionView::show_model_lists`), as a window with no agent is handed
//! them.

use std::sync::{Arc, Mutex};

use agent::model_ops::{ModelList, ModelListState};
use agent::present::ActionWords;
use gpui::{AppContext as _, TestAppContext};

use super::{session_of, Session, Time};
use crate::views::composer::TrayFact;

/// The open popover: which, its rows' ids, and the row with the focus.
fn popover(session: &Session, cx: &mut TestAppContext) -> Option<(TrayFact, Vec<String>, String)> {
    session.read(cx, |session_view, _| {
        let open = session_view.composer.open.as_ref()?;
        let rows = open.sheet.rows().iter().map(|row| row.id.clone()).collect();
        Some((
            session_view.open_popover_kind()?,
            rows,
            session_view.open_popover_focus().unwrap_or_default(),
        ))
    })
}

/// Press each of `keys` on the session's window, one after the other.
pub(super) fn press(session: &Session, cx: &mut TestAppContext, keys: &[&str]) {
    for keys in keys {
        cx.update_window(session.window.into(), |_, window, cx| {
            gpui_kit::test::TestWindowExt::press(window, keys, cx);
        })
        .unwrap();
        super::super::test_support::settle(cx);
    }
}

fn open(session: &Session, cx: &mut TestAppContext, which: TrayFact) {
    session.update(cx, |session_view, window, cx| {
        session_view.open_popover(which, window, cx);
    });
}

#[gpui::test]
fn the_mode_popover_lists_the_modes_and_a_choice_sets_one(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let before = session.read(cx, |session_view, _| session_view.facts.mode());
    open(&session, cx, TrayFact::Mode);
    let (which, rows, focus) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Mode);
    assert_eq!(focus, before.as_str(), "the keyboard on the mode in use");
    let at = rows.iter().position(|id| *id == focus).unwrap();
    let next = rows[at + 1].clone();
    press(&session, cx, &["down"]);
    assert_eq!(popover(&session, cx).unwrap().2, next);
    press(&session, cx, &["enter"]);
    assert!(popover(&session, cx).is_none(), "a choice closes it");
    assert_eq!(
        session.read(cx, |session_view, _| session_view
            .facts
            .mode()
            .as_str()
            .to_string()),
        next
    );
}

#[gpui::test]
fn the_profile_popover_sets_the_profile(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let before = session.read(cx, |session_view, _| session_view.facts.profile());
    open(&session, cx, TrayFact::Profile);
    let (which, rows, focus) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Profile);
    assert_eq!(rows, ["agents", "claude", "off"]);
    assert_eq!(focus, before.as_str());
    // `↑` stops at the first row; `↓ ⏎` chooses the next.
    press(&session, cx, &["up"]);
    assert_eq!(popover(&session, cx).unwrap().2, "agents");
    press(&session, cx, &["down", "enter"]);
    assert!(popover(&session, cx).is_none());
    assert_eq!(
        session.read(cx, |session_view, _| session_view
            .facts
            .profile()
            .as_str()
            .to_string()),
        "claude"
    );
}

/// Two providers on local servers, `omlx` (the model in use's) and `vllm`,
/// and each one's models, as their lists answered.
fn two_providers(session: &Session, cx: &mut TestAppContext) -> Vec<ModelList> {
    session.update(cx, |session_view, _, _| {
        session_view.facts.change_config(|cfg| {
            *cfg = serde_json::from_value(serde_json::json!({
                "model": {"provider": "omlx", "id": "nemotron-3.5-lightning"},
                "providers": {
                    "omlx": {"protocol": "openai-compatible", "base_url": "http://127.0.0.1:8000/v1"},
                    "vllm": {"protocol": "openai-compatible", "base_url": "http://127.0.0.1:8001/v1"}
                }
            }))
            .unwrap();
        });
    });
    let loaded = |provider: &str, models: &[&str]| ModelList {
        provider: agent::ProviderName::new(provider).unwrap(),
        state: Arc::new(Mutex::new(ModelListState::Loaded(
            models.iter().map(ToString::to_string).collect(),
        ))),
        fetch: None,
        words: ActionWords::App,
    };
    vec![
        loaded(
            "omlx",
            &["gpt-oss-20b", "nemotron-3.5-lightning", "qwen3.8-35b-a3b"],
        ),
        loaded("vllm", &["gemma3-27b", "qwen3-coder-30b"]),
    ]
}

/// The model in use, in full, and the one the config saves.
fn models(session: &Session, cx: &mut TestAppContext) -> (String, String) {
    session.read(cx, |session_view, _| {
        let in_use = session_view.facts.model_ref().unwrap().to_string();
        let saved = session_view
            .facts
            .config()
            .model
            .as_ref()
            .unwrap()
            .to_string();
        (in_use, saved)
    })
}

#[gpui::test]
fn the_model_popover_lists_the_providers_models_and_a_choice_sets_one(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let lists = two_providers(&session, cx);
    open(&session, cx, TrayFact::Model);
    // With no agent, no list is fetched: the provider's row waits for one.
    let (which, rows, _) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Model);
    assert_eq!(rows, ["provider:omlx"]);
    session.update(cx, |session_view, _, cx| {
        session_view.show_model_lists(lists, cx);
    });
    let (which, rows, focus) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Model);
    assert_eq!(
        rows,
        [
            "model:omlx:gpt-oss-20b",
            "model:omlx:nemotron-3.5-lightning",
            "model:omlx:qwen3.8-35b-a3b"
        ],
        "the models of the provider in use, and no other's"
    );
    assert_eq!(focus, "model:omlx:nemotron-3.5-lightning");
    press(&session, cx, &["down"]);
    assert_eq!(
        popover(&session, cx).unwrap().2,
        "model:omlx:qwen3.8-35b-a3b"
    );
    press(&session, cx, &["enter"]);
    assert!(popover(&session, cx).is_none(), "a choice closes it");
    assert_eq!(
        models(&session, cx),
        (
            "omlx:qwen3.8-35b-a3b".to_string(),
            "omlx:qwen3.8-35b-a3b".to_string()
        ),
        "the session runs it and the config saves it"
    );
}

#[gpui::test]
fn the_provider_popover_opens_the_model_popover_on_the_provider_chosen(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let lists = two_providers(&session, cx);
    open(&session, cx, TrayFact::Provider);
    session.update(cx, |session_view, _, cx| {
        session_view.show_model_lists(lists, cx);
    });
    let (which, rows, focus) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Provider);
    assert_eq!(
        rows,
        [
            "provider:omlx",
            "provider:vllm",
            crate::tray_popovers::PROVIDERS_LINK
        ]
    );
    assert_eq!(
        focus, "provider:omlx",
        "the keyboard on the provider in use"
    );
    // `↓ ⏎` chooses vllm: the Model popover opens on its models, with the
    // lists the provider popover was handed, and nothing is chosen yet.
    press(&session, cx, &["down"]);
    assert_eq!(popover(&session, cx).unwrap().2, "provider:vllm");
    press(&session, cx, &["enter"]);
    let (which, rows, focus) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Model);
    assert_eq!(
        rows,
        ["model:vllm:gemma3-27b", "model:vllm:qwen3-coder-30b"]
    );
    assert_eq!(focus, "model:vllm:gemma3-27b");
    assert_eq!(models(&session, cx).0, "omlx:nemotron-3.5-lightning");
    // `↓ ⏎` there runs vllm's second model.
    press(&session, cx, &["down", "enter"]);
    assert!(popover(&session, cx).is_none());
    assert_eq!(
        models(&session, cx),
        (
            "vllm:qwen3-coder-30b".to_string(),
            "vllm:qwen3-coder-30b".to_string()
        )
    );
}

#[gpui::test]
fn the_add_and_clear_popovers_list_their_rows_and_esc_closes(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    open(&session, cx, TrayFact::Add);
    let (which, rows, focus) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Add);
    assert_eq!(
        rows,
        [
            crate::tray_popovers::ADD_FILES,
            crate::tray_popovers::ADD_FOLDER,
            crate::tray_popovers::ADD_COMMANDS,
            crate::tray_popovers::ADD_SKILLS,
            crate::tray_popovers::ADD_PLUGINS
        ]
    );
    assert_eq!(focus, crate::tray_popovers::ADD_FILES);
    press(&session, cx, &["escape"]);
    assert!(popover(&session, cx).is_none());
    // Another popover takes the place of the one open.
    open(&session, cx, TrayFact::Clear);
    open(&session, cx, TrayFact::Status);
    assert_eq!(popover(&session, cx).unwrap().0, TrayFact::Status);
    open(&session, cx, TrayFact::Clear);
    let (_, rows, _) = popover(&session, cx).unwrap();
    assert_eq!(
        rows,
        [crate::tray_popovers::KEEP, crate::tray_popovers::CLEAR]
    );
    // Keep closes it and changes nothing.
    press(&session, cx, &["enter"]);
    assert!(popover(&session, cx).is_none());
}

/// What is up over the composer: the popover's kind, the meter's card, the
/// @ list, the slash list, and the text.
fn layers(
    session: &Session,
    cx: &mut TestAppContext,
) -> (Option<TrayFact>, bool, bool, bool, String) {
    session.read(cx, |session_view, cx| {
        (
            session_view.open_popover_kind(),
            session_view.meter_card_open(),
            session_view.files_open(),
            session_view.slash_open(),
            session_view.composer.text(cx),
        )
    })
}

fn escape(session: &Session, cx: &mut TestAppContext) -> bool {
    session.update(cx, |session_view, window, cx| {
        session_view.escape(window, cx)
    })
}

#[gpui::test]
fn esc_closes_the_layer_on_top_then_clears_on_a_second_press(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    // Nothing up and no text: `esc` does nothing.
    assert!(!escape(&session, cx));
    // The meter's card is closed first, and opening it closes a popover.
    open(&session, cx, TrayFact::Mode);
    session.update(cx, |session_view, window, cx| {
        session_view.open_meter_card(window, cx);
    });
    assert_eq!(
        layers(&session, cx),
        (None, true, false, false, String::new())
    );
    assert!(escape(&session, cx));
    assert_eq!(
        layers(&session, cx),
        (None, false, false, false, String::new())
    );
    // A popover: closed, the text kept.
    session.update(cx, |session_view, window, cx| {
        session_view.set_text("draft", window, cx);
        session_view.open_popover(TrayFact::Effort, window, cx);
    });
    assert!(escape(&session, cx));
    assert_eq!(
        layers(&session, cx),
        (None, false, false, false, "draft".to_string())
    );
    // Then the text: the first press arms, the second clears.
    assert!(escape(&session, cx));
    assert_eq!(layers(&session, cx).4, "draft");
    assert!(escape(&session, cx));
    assert_eq!(layers(&session, cx).4, "");
    // A popover opened between two presses disarms the first.
    session.update(cx, |session_view, window, cx| {
        session_view.set_text("again", window, cx);
    });
    assert!(escape(&session, cx));
    open(&session, cx, TrayFact::Mode);
    assert!(escape(&session, cx));
    assert!(escape(&session, cx));
    assert_eq!(layers(&session, cx).4, "again", "armed anew, not cleared");
}

#[gpui::test]
fn the_queue_takes_removes_and_clears(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let queued = |cx: &mut TestAppContext| {
        session.read(cx, |session_view, _| session_view.queued_messages())
    };
    for text in ["one", "two", "three"] {
        session.update(cx, |session_view, _, cx| {
            session_view.queue_message(text.to_string(), cx);
        });
    }
    assert_eq!(queued(cx), ["one", "two", "three"]);
    session.update(cx, |session_view, _, cx| session_view.remove_queued(1, cx));
    assert_eq!(queued(cx), ["one", "three"]);
    // Out of range removes nothing.
    session.update(cx, |session_view, _, cx| session_view.remove_queued(5, cx));
    assert_eq!(queued(cx), ["one", "three"]);
    session.update(cx, |session_view, _, _| session_view.clear_queue());
    assert!(queued(cx).is_empty());
}
