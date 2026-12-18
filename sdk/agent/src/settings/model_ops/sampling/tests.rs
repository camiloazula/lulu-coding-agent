//! The sampling settings: commit, clear, automatic, refusals, and a project's values.

use super::*;

#[test]
fn commit_parses_sets_and_clears() {
    let mut settings = ModelSettings::default();
    assert!(SamplingField::Temperature.commit(&mut settings, "0.2"));
    assert_eq!(settings.temperature, Some(0.2));
    assert!(SamplingField::MaxTokens.commit(&mut settings, "2048"));
    assert_eq!(settings.max_tokens, Some(2048));
    // Empty clears to None.
    assert!(SamplingField::Temperature.commit(&mut settings, ""));
    assert_eq!(settings.temperature, None);
    // Unparseable leaves the value untouched and reports "no change".
    settings.top_k = Some(40);
    assert!(!SamplingField::TopK.commit(&mut settings, "abc"));
    assert_eq!(settings.top_k, Some(40));
}

#[test]
fn stop_sequences_round_trip_and_clear() {
    let mut settings = ModelSettings::default();
    assert!(SamplingField::StopSequences.commit(&mut settings, "END, STOP ,, done"));
    assert_eq!(
        settings.stop_sequences,
        Some(vec!["END".into(), "STOP".into(), "done".into()])
    );
    assert_eq!(
        SamplingField::StopSequences.stored(&settings).as_deref(),
        Some("END, STOP, done")
    );
    assert!(SamplingField::StopSequences.commit(&mut settings, "   "));
    assert_eq!(settings.stop_sequences, None);
}

fn local_with(settings: ModelSettings) -> (Config, ModelRef) {
    let model = ModelRef::new(config::ProviderName::openai(), "m");
    let mut cfg = Config::default();
    cfg.providers.insert(
        config::ProviderName::openai(),
        config::schema::ProviderConfig {
            base_url: Some("http://127.0.0.1:9/v1".into()),
            ..Default::default()
        },
    );
    cfg.set_model_settings(&model, settings);
    (cfg, model)
}

/// What automatic gives a field is read with that field blank and the
/// others as configured: a set window shapes the reply room a blank box
/// would get, so the hint equals what is in force once it is blank.
#[test]
fn automatic_blanks_only_the_field_it_is_asked_about() {
    use model::LimitSource;
    let (cfg, model) = local_with(ModelSettings {
        context_window: Some(262_144),
        max_tokens: Some(512),
        temperature: Some(0.3),
        ..ModelSettings::default()
    });
    let in_force = |cfg: &Config| crate::bundle::model_facts::ModelFacts::for_model(&model, cfg);
    // The window is blank in the window's own answer, and not in the others'.
    let window = automatic(&model, &cfg, SamplingField::ContextWindow);
    assert_ne!(
        window.limits.window.map(|limit| limit.source),
        Some(LimitSource::Configured)
    );
    let reply = automatic(&model, &cfg, SamplingField::MaxTokens);
    assert_eq!(
        reply.limits.window.map(|limit| limit.tokens),
        Some(262_144),
        "the set window stays"
    );
    assert_ne!(reply.plan.reply, 512);
    // That is the room a blank box gets: clearing it makes the plan equal.
    let mut cleared = cfg.clone();
    let mut settings = cleared.model_settings(&model);
    settings.max_tokens = None;
    cleared.set_model_settings(&model, settings);
    assert_eq!(in_force(&cleared).plan.reply, reply.plan.reply);
    // And the budget's hint reads the configured window and reply room.
    let budget = automatic(&model, &cfg, SamplingField::ReasoningBudget);
    assert_eq!(budget.plan.reply, 512);
    assert_eq!(
        cfg.model_settings(&model).context_window,
        Some(262_144),
        "the config keeps what it had"
    );
}

#[test]
fn a_value_the_resolver_would_ignore_is_refused() {
    assert_eq!(
        SamplingField::MaxTokens.check("0"),
        Err(SamplingRefusal::Zero)
    );
    assert_eq!(
        SamplingField::ReasoningBudget.check(" 0 "),
        Err(SamplingRefusal::Zero)
    );
    assert_eq!(
        SamplingField::MaxTokens.check("lots"),
        Err(SamplingRefusal::NotANumber)
    );
    assert_eq!(
        SamplingField::MaxTokens.check("-1"),
        Err(SamplingRefusal::NotANumber)
    );
    assert_eq!(
        SamplingField::ContextWindow.check("0"),
        Err(SamplingRefusal::ImplausibleWindow)
    );
    assert_eq!(
        SamplingField::ContextWindow.check("100000001"),
        Err(SamplingRefusal::ImplausibleWindow)
    );
    assert_eq!(
        SamplingField::ContextWindow.check("x"),
        Err(SamplingRefusal::NotANumber)
    );
    for ok in ["1", "32768", "100000000", ""] {
        assert_eq!(SamplingField::ContextWindow.check(ok), Ok(()), "{ok:?}");
    }
    assert_eq!(SamplingField::MaxTokens.check(""), Ok(()));
    assert_eq!(SamplingField::Temperature.check("0"), Ok(()));
}

/// A save changes the user's own file's field and nothing else, so what a
/// project's config sets is not copied into the file; where the project
/// config sets the field it keeps winning in the session's config, and the
/// save says so, even when the user's file holds the very value the
/// project does.
#[test]
fn a_save_writes_the_users_file_and_a_project_value_still_wins() {
    let (runtime, model) = local_with(ModelSettings {
        temperature: Some(0.9),
        max_tokens: Some(1_000),
        ..ModelSettings::default()
    });
    // The user's file holds the same temperature the project does.
    let (user, _) = local_with(ModelSettings {
        temperature: Some(0.9),
        max_tokens: Some(1_000),
        ..ModelSettings::default()
    });
    let project = ModelSettings {
        temperature: Some(0.9),
        ..ModelSettings::default()
    };
    let mut runtime = Arc::new(runtime);
    let mut global = Arc::new(user);
    let writer = ConfigWriter::test_sink();

    // A field the project does not set: written.
    let saved = save(
        &Entered {
            model: &model,
            label: "Reply room",
            text: "2048",
            project: &project,
        },
        &mut runtime,
        &mut global,
        &writer,
    );
    assert_eq!(saved, SavedSampling::Written);
    assert_eq!(global.model_settings(&model).max_tokens, Some(2048));
    assert_eq!(runtime.model_settings(&model).max_tokens, Some(2048));

    // A field the project sets, to what the user's file holds too: the
    // user's file changes, the session does not.
    let saved = save(
        &Entered {
            model: &model,
            label: "Temperature",
            text: "0.2",
            project: &project,
        },
        &mut runtime,
        &mut global,
        &writer,
    );
    assert_eq!(saved, SavedSampling::Overridden("0.9".into()));
    assert_eq!(global.model_settings(&model).temperature, Some(0.2));
    assert_eq!(runtime.model_settings(&model).temperature, Some(0.9));
    let saved = save(
        &Entered {
            model: &model,
            label: "Temperature",
            text: "",
            project: &project,
        },
        &mut runtime,
        &mut global,
        &writer,
    );
    assert_eq!(saved, SavedSampling::Overridden("0.9".into()));
    assert_eq!(global.model_settings(&model).temperature, None);
    assert_eq!(runtime.model_settings(&model).temperature, Some(0.9));
    // Typing the project's own value is no conflict.
    let saved = save(
        &Entered {
            model: &model,
            label: "Temperature",
            text: "0.9",
            project: &project,
        },
        &mut runtime,
        &mut global,
        &writer,
    );
    assert_eq!(saved, SavedSampling::Written);

    // Refusals change nothing.
    let none = ModelSettings::default();
    assert_eq!(
        save(
            &Entered {
                model: &model,
                label: "Reply room",
                text: "0",
                project: &none,
            },
            &mut runtime,
            &mut global,
            &writer,
        ),
        SavedSampling::Refused(SamplingRefusal::Zero)
    );
    assert_eq!(global.model_settings(&model).max_tokens, Some(2048));
    assert_eq!(
        save(
            &Entered {
                model: &model,
                label: "Nope",
                text: "1",
                project: &none,
            },
            &mut runtime,
            &mut global,
            &writer,
        ),
        SavedSampling::Nothing
    );
}

/// A project config cannot set the window, the reply room or the thinking
/// budget (they are the user's own file's), so none is ever an override;
/// what it may set is read from the file itself.
#[test]
fn what_a_project_may_set_is_read_from_its_file() {
    let dir = std::env::temp_dir().join(format!("lulu-project-settings-{}", std::process::id()));
    let lulu = dir.join(".lulu");
    std::fs::create_dir_all(&lulu).unwrap();
    std::fs::write(
        lulu.join("config.yaml"),
        "providers:\n  openai:\n    protocol: openai-compatible\n    models:\n      m:\n        temperature: 0.9\n        context_window: 4096\n        max_tokens: 64\n",
    )
    .unwrap();
    let model = ModelRef::new(config::ProviderName::openai(), "m");
    let project = project_settings(&dir, &model);
    assert_eq!(project.temperature, Some(0.9));
    assert_eq!(project.context_window, None);
    assert_eq!(project.max_tokens, None);
    let bare = std::env::temp_dir().join(format!("lulu-no-project-{}", std::process::id()));
    std::fs::create_dir_all(&bare).unwrap();
    assert_eq!(project_settings(&bare, &model), ModelSettings::default());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&bare);
}

#[test]
fn integer_field_rejects_float() {
    let mut settings = ModelSettings::default();
    assert!(!SamplingField::MaxTokens.commit(&mut settings, "0.5"));
    assert_eq!(settings.max_tokens, None);
}
