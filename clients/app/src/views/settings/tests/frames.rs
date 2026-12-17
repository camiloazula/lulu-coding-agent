//! The lists a page shows, and what a frame does once: the report it asks
//! the agent for, the page it builds, the folders it reads, the picker it
//! keeps or shuts.

use std::time::Duration;

use super::*;
use agent::config::ThemeChoice;
use agent::AgentOp;

use crate::theme;

/// The lists of `lists` by name, each with its value chosen and what it
/// was made for.
fn chosen(lists: &[ListShown]) -> Vec<(&'static str, Option<String>, Option<String>)> {
    lists
        .iter()
        .map(|list| (list.name, list.selected.clone(), list.made_for.clone()))
        .collect()
}

/// Put the window in `choice`'s mode, as a press on its picture does.
fn choose_mode(sheet: &Sheet, cx: &mut TestAppContext, choice: ThemeChoice) {
    sheet.update(cx, |_, window, cx| {
        theme::choose(choice, window.appearance(), Some(window), cx);
        cx.refresh_windows();
    });
}

#[gpui::test]
fn the_appearance_lists_follow_the_look_and_keep_their_entities(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Appearance);
    let lists = |dark: &str| {
        vec![
            ("preset", Some("Lulu".to_string()), Some(dark.to_string())),
            (
                "accent",
                Some("Named(0)".to_string()),
                Some(dark.to_string()),
            ),
            ("font", Some("Inter".to_string()), None),
            ("size", Some("Default".to_string()), None),
        ]
    };
    let first = sheet.read(cx, SettingsSheet::appearance_lists);
    assert_eq!(chosen(&first), lists("dark true"));
    // The other mode: the preset's and the accent's items are made again for
    // it, in the same four lists.
    choose_mode(&sheet, cx, ThemeChoice::Light);
    let flipped = sheet.read(cx, SettingsSheet::appearance_lists);
    assert_eq!(chosen(&flipped), lists("dark false"));
    let entities = |lists: &[ListShown]| lists.iter().map(|list| list.entity).collect::<Vec<_>>();
    assert_eq!(entities(&flipped), entities(&first));
}

#[gpui::test]
fn the_defaults_lists_follow_the_provider_browsed(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Defaults);
    let names = Some(r#"["Local Ollama", "anthropic"]"#.to_string());
    let quoted = |name: &str| Some(format!("{name:?}"));
    let first = sheet.read(cx, SettingsSheet::defaults_lists);
    assert_eq!(
        chosen(&first),
        [
            ("provider", quoted("Local Ollama"), names.clone()),
            (
                "model",
                quoted("qwen3-coder"),
                Some(r#"Some("Local Ollama")"#.to_string())
            ),
        ]
    );
    // The page browses the default's provider when nothing is browsed.
    sheet.update(cx, |settings, _, cx| {
        settings.browse(None);
        cx.notify();
    });
    let browsing = sheet.read(cx, |settings, _| settings.browsing().cloned());
    assert_eq!(browsing, Some(ProviderName::new("Local Ollama").unwrap()));
    // Another provider browsed: the Model list is made again for it, and
    // the default's id is not among its items.
    sheet.update(cx, |settings, _, cx| {
        settings.browse(Some(ProviderName::new("anthropic").unwrap()));
        cx.notify();
    });
    let after = sheet.read(cx, SettingsSheet::defaults_lists);
    assert_eq!(
        chosen(&after),
        [
            ("provider", quoted("anthropic"), names),
            ("model", None, Some(r#"Some("anthropic")"#.to_string())),
        ]
    );
    assert_eq!(
        after[0].entity, first[0].entity,
        "the Provider list is kept"
    );
}

#[gpui::test]
fn the_effort_list_is_kept_for_a_model_with_efforts_and_dropped_without_one(
    cx: &mut TestAppContext,
) {
    use agent::config::schema::ProviderConfig;
    let mut cfg = rich_config();
    let llama = ProviderName::new("llama").unwrap();
    cfg.add_provider(
        llama.clone(),
        ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:9931/v1".to_string()),
            effort_levels: Some(vec!["low".to_string(), "high".to_string()]),
            ..Default::default()
        },
    );
    cfg.model = Some("llama:qwen3".parse().unwrap());
    cfg.set_effort(&llama, "high");
    let sheet = sheet_at(cx, &cfg, NavSection::Effort);
    let effort = sheet.read(cx, SettingsSheet::effort_list).unwrap();
    assert_eq!(
        (effort.selected, effort.made_for),
        (Some(r#""high""#.to_string()), Some("llama".to_string()))
    );
    // With no model, a frame drops the list it kept.
    sheet.update(cx, |settings, _, cx| {
        settings.backend.saver.change(|cfg| cfg.model = None);
        cx.notify();
    });
    assert_eq!(sheet.read(cx, SettingsSheet::effort_list), None);
}

#[gpui::test]
fn the_logs_level_list_holds_the_saved_level(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Logs);
    let level = |cx: &mut TestAppContext| {
        sheet.read(cx, |settings, cx| {
            let (state, _) = settings.app_prefs.log_level.as_ref().unwrap();
            (state.entity_id(), state.read(cx).selected_value().copied())
        })
    };
    let (made, chosen) = level(cx);
    assert_eq!(chosen, Some("info"));
    // A level set elsewhere shows in the same list.
    sheet.update(cx, |settings, _, cx| {
        settings.backend.saver.with_docs(|cfg, global, writer| {
            agent::settings_fields::logs::set_level("debug", cfg, global, writer);
        });
        cx.notify();
    });
    assert_eq!(level(cx), (made, Some("debug")));
}

/// The reports the agent was asked for, once what was sent has arrived.
fn asked(ops: &mut tokio::sync::mpsc::Receiver<AgentOp>) -> usize {
    std::thread::sleep(Duration::from_millis(100));
    let mut count = 0;
    while let Ok(op) = ops.try_recv() {
        assert!(matches!(op, AgentOp::ContextReport { .. }));
        count += 1;
    }
    count
}

#[gpui::test]
fn the_context_report_is_asked_for_once_until_it_expires(cx: &mut TestAppContext) {
    let (op_tx, mut ops) = tokio::sync::mpsc::channel(8);
    let sheet = sheet_over(
        cx,
        &rich_config(),
        NavSection::Context,
        |backend, opened| {
            backend.op_tx = Some(op_tx);
            backend.workspace = Some(opened.sessions[0].downgrade());
        },
    );
    assert_eq!(asked(&mut ops), 1, "the first frame asks");
    sheet.draw(cx);
    assert_eq!(asked(&mut ops), 0, "a second frame does not");
    sheet.update(cx, |settings, _, cx| {
        settings.context.expire();
        cx.notify();
    });
    assert_eq!(asked(&mut ops), 1, "a frame after it expired asks again");
}

#[gpui::test]
fn the_security_page_is_built_once_until_forgotten(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Security);
    let built = sheet.read(cx, |settings, _| settings.security_page_at());
    assert!(built.is_some());
    sheet.draw(cx);
    assert_eq!(
        sheet.read(cx, |settings, _| settings.security_page_at()),
        built
    );
    sheet.update(cx, |settings, _, cx| {
        settings.security.forget();
        cx.notify();
    });
    let again = sheet.read(cx, |settings, _| settings.security_page_at());
    assert!(again.is_some());
    assert_ne!(again, built, "built again after a save forgot it");
}

#[gpui::test]
fn the_skills_and_the_plugins_are_read_once_until_forgotten(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Skills);
    let read = |sheet: &Sheet, cx: &mut TestAppContext| {
        sheet.read(cx, |settings, _| {
            (
                std::ptr::from_ref(settings.skills.found()),
                std::ptr::from_ref(settings.plugins.found()),
            )
        })
    };
    let first = read(&sheet, cx);
    sheet.draw(cx);
    assert_eq!(read(&sheet, cx), first, "a second frame reads neither");
    sheet.update(cx, |settings, _, cx| {
        settings.skills.forget();
        settings.plugins.forget();
        cx.notify();
    });
    let again = read(&sheet, cx);
    assert_ne!(again.0, first.0, "the skills read again");
    assert_ne!(again.1, first.1, "the plugins read again");
}

#[gpui::test]
fn a_picker_open_in_one_mode_shuts_when_the_other_shows(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Appearance);
    sheet.update(cx, |settings, window, cx| {
        settings.toggle_picker(appearance::AdjustedColour::Accent, window, cx);
    });
    let open = |cx: &mut TestAppContext| {
        sheet.read(cx, |settings, _| {
            settings
                .appearance
                .picker
                .as_ref()
                .map(|open| (open.which, open.dark))
        })
    };
    assert_eq!(open(cx), Some((appearance::AdjustedColour::Accent, true)));
    choose_mode(&sheet, cx, ThemeChoice::Light);
    assert_eq!(open(cx), None, "the picker is for the mode it opened in");
}
