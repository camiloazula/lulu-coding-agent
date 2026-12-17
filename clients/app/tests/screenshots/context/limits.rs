//! The Context page's limits: saved for a model, alone, in the index, blank, overridden.

use super::*;

/// A limit's box saves as it is left, through the terminal's call, and
/// rebuilds the agent: `max_tokens` lands under the model's settings in the
/// file and in the config the agent was handed. A value that is not a number
/// is refused in the SDK's words; an empty box clears the setting.
pub(crate) fn a_limit_is_saved_for_the_sessions_model(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    let stored = |rig: &Rig| rig.saver.config().model_settings(&rig.model);

    type_into(&mut cx, rig.handle, &settings, "m.context-reply", "4096");
    until(&mut cx, &rig, "the save", |cx| {
        status(cx, &settings)
            == agent::present::limit_saved(
                agent::model_ops::settings::SamplingField::MaxTokens,
                MODEL,
                "4096",
            )
    });
    assert_eq!(stored(&rig).max_tokens, Some(4096));
    assert_eq!(
        stored(&rig).context_window,
        Some(WINDOW),
        "the other limits are as they were"
    );
    let handed = rig.seen.reloads.lock().unwrap().last().cloned().unwrap();
    assert_eq!(handed.model_settings(&rig.model).max_tokens, Some(4096));
    let file = std::fs::read_to_string(rig.dir.path().join("config.yaml")).unwrap();
    assert!(file.contains("max_tokens: 4096"), "{file}");
    assert_eq!(value_of(&mut cx, &settings, "m.context-reply"), "4096");

    type_into(&mut cx, rig.handle, &settings, "m.context-reply", "lots");
    until(&mut cx, &rig, "the refusal", |cx| {
        status(cx, &settings)
            == agent::present::setting_refused(
                agent::model_ops::settings::SamplingField::MaxTokens,
                agent::model_ops::settings::SamplingRefusal::NotANumber,
            )
    });
    assert_eq!(stored(&rig).max_tokens, Some(4096), "nothing was saved");
    assert_eq!(
        value_of(&mut cx, &settings, "m.context-reply"),
        "4096",
        "the saved value is shown again"
    );

    type_into(&mut cx, rig.handle, &settings, "m.context-reply", "");
    until(&mut cx, &rig, "the clear", |_| {
        stored(&rig).max_tokens.is_none()
    });
}

/// With no session in front the page has no session block and no
/// `Compact` row, and the limits are the default model's; the search lists the
/// row only with a session, and a model-less config has no limits to set.
pub(crate) fn with_no_session_the_page_is_the_limits_alone(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(
        &mut cx,
        &Setup {
            session: false,
            ..Setup::REFERENCE
        },
    );
    // The window's model counts as the session's only with a session: the
    // palette and the sheet read the one answer.
    assert_eq!(
        cx.update(|cx| rig.workspace.read(cx).settings_front()),
        settings::index::FrontSession::default()
    );
    let settings = open(&mut cx, backend);
    frame(&mut cx, rig.handle);
    frame(&mut cx, rig.handle);
    cx.update_window(rig.handle.into(), |_, window, _| {
        for id in ["context-headline", "context-compact", "context-bar"] {
            assert!(window.try_find(id).is_none(), "{id} needs a session");
        }
        for id in ["context-window", "context-reply", "context-thinking"] {
            assert!(window.try_find(id).is_some(), "{id} is drawn");
        }
    })
    .unwrap();
    assert!(
        label(&mut cx, &rig, "context-limits-note").contains("the default model"),
        "{}",
        label(&mut cx, &rig, "context-limits-note")
    );
    assert!(
        !finds(&mut cx, &rig, &settings, "compact")
            .iter()
            .any(|row| row == "Compact the conversation"),
        "it is drawn for a session only"
    );
    assert!(
        finds(&mut cx, &rig, &settings, "window")
            .iter()
            .any(|row| row == "Context window"),
        "the limits are listed without a session"
    );
}

/// The index and the page agree on the Context section, with a session in
/// front (the one the generic check draws has none): every row or field the
/// page draws is in the index under its label, and every row the index
/// names for it is drawn, the boxes included.
pub(crate) fn the_index_and_the_context_page_agree_with_a_session(mut cx: HeadlessAppContext) {
    use settings::index::{self, SettingsTarget};
    use settings::kit::PagePart;
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let registry = backend.integrations.clone().unwrap().registry;
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    let drawn = kit::recording(|| frame(&mut cx, rig.handle)).1;
    let config = rig.saver.config();
    let all = index::settings(
        index::IndexSources {
            cfg: &config,
            global_cfg: &rig.saver.global(),
            registry: Some(&registry),
            skills: &settings::skills::FoundSkills::default(),
            plugins: &settings::plugins::FoundPlugins::default(),
            home: "~/.lulu",
        },
        index::FrontSession {
            session: true,
            model: true,
        },
    );
    let rows: Vec<_> = all
        .iter()
        .filter(|setting| setting.section == NavSection::Context)
        .filter_map(|setting| match &setting.show.place {
            SettingsTarget::Row(spot) => Some((setting, spot)),
            _ => None,
        })
        .collect();
    assert!(rows.len() >= 5, "{} rows", rows.len());
    for part in drawn.iter().filter(|part| {
        matches!(
            part.part,
            PagePart::Row | PagePart::Field | PagePart::Heading
        )
    }) {
        assert!(
            rows.iter()
                .any(|(setting, spot)| spot.id == part.id && setting.name == part.label),
            "the page draws {:?} ({}) that the index does not name",
            part.id,
            part.label
        );
    }
    for (setting, spot) in &rows {
        assert!(
            drawn.iter().any(|part| part.id == spot.id),
            "the index names {:?} ({}), which the page does not draw",
            spot.id,
            setting.name
        );
        if let Some(key) = &spot.field {
            assert!(
                cx.update(|cx| settings.read(cx).input_of(key)).is_some(),
                "{:?} names the box {key}",
                spot.id
            );
        }
    }
    assert!(
        rows.iter().any(|(setting, _)| setting.name == "compaction"),
        "the capability's own row is on the page too"
    );
}

/// A blank box's hint is what is in force once it is blank: with the window
/// set, the reply room's placeholder is the room the plan holds for that
/// window, the very figure the page's Reply room row shows. Values the
/// resolver would ignore are refused, in words that say why, and save nothing.
pub(crate) fn a_blank_box_says_what_is_in_force_and_ignored_values_are_refused(
    mut cx: HeadlessAppContext,
) {
    use agent::model_ops::settings::{SamplingField, SamplingRefusal};
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    let plan = report(WINDOW).plan;
    let placeholder = |cx: &mut HeadlessAppContext, key: &str| {
        cx.update(|cx| settings.read(cx).placeholder_of(key))
            .unwrap()
    };
    assert_eq!(
        placeholder(&mut cx, "m.context-reply"),
        format!("automatic · {}", agent::present::exact_tokens(plan.reply)),
        "the room the set window gives, the figure the plan row shows"
    );
    let shown = label(&mut cx, &rig, ("context-plan", 0usize));
    assert!(
        shown.ends_with(&format!(
            "{} tokens",
            agent::present::exact_tokens(plan.reply)
        )),
        "{shown}"
    );

    let stored = |rig: &Rig| rig.saver.config().model_settings(&rig.model);
    for (key, text, field, refusal) in [
        (
            "m.context-reply",
            "0",
            SamplingField::MaxTokens,
            SamplingRefusal::Zero,
        ),
        (
            "m.context-thinking",
            "0",
            SamplingField::ReasoningBudget,
            SamplingRefusal::Zero,
        ),
        (
            "m.context-window",
            "100000001",
            SamplingField::ContextWindow,
            SamplingRefusal::ImplausibleWindow,
        ),
    ] {
        type_into(&mut cx, rig.handle, &settings, key, text);
        until(&mut cx, &rig, "the refusal", |cx| {
            status(cx, &settings) == agent::present::setting_refused(field, refusal)
        });
    }
    assert_eq!(stored(&rig).max_tokens, None);
    assert_eq!(stored(&rig).reasoning_budget, None);
    assert_eq!(stored(&rig).context_window, Some(WINDOW));
}

/// A project's config cannot set the window, the reply room or the thinking
/// budget: the loader keeps them to the user's own file. With a project file
/// in the session's folder that tries to, a save is the plain one, the typed
/// value is in force, and nothing of the project's file is copied into the
/// user's.
pub(crate) fn a_project_cannot_override_a_limit(mut cx: HeadlessAppContext) {
    let (rig, backend) = rig(&mut cx, &Setup::REFERENCE);
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(folder.path().join(".lulu")).unwrap();
    std::fs::write(
        folder.path().join(".lulu/config.yaml"),
        "providers:\n  \"Local Ollama\":\n    models:\n      qwen3-coder:\n        context_window: 16384\n        max_tokens: 64\n        temperature: 0.9\n",
    )
    .unwrap();
    let project = agent::model_ops::settings::project_settings(folder.path(), &rig.model);
    assert_eq!(project.temperature, Some(0.9), "the file is read");
    assert_eq!(
        project.context_window, None,
        "and the window is not honoured"
    );
    let op_tx = backend.op_tx.clone().unwrap();
    rig.saver.add_agent(op_tx, folder.path().to_path_buf());
    let settings = open(&mut cx, backend);
    until_reported(&mut cx, &rig);
    type_into(&mut cx, rig.handle, &settings, "m.context-window", "65536");
    until(&mut cx, &rig, "the save", |cx| {
        status(cx, &settings)
            == agent::present::limit_saved(
                agent::model_ops::settings::SamplingField::ContextWindow,
                MODEL,
                "65536",
            )
    });
    let user = rig.saver.global().model_settings(&rig.model);
    assert_eq!(user.context_window, Some(65_536));
    assert_eq!(user.temperature, None, "nothing of the project's is copied");
    assert_eq!(
        rig.saver.config().model_settings(&rig.model).context_window,
        Some(65_536),
        "no project value is in force instead"
    );
}
