//! A mode or effort change saved as the default, and one waiting on a model switch.

use super::*;

/// A mode change applies to its session and is saved as the configured
/// default: the agent is told, the config is written, and a thread opened
/// after starts in it. A thread that ran before the change keeps what it ran
/// at, as the agent says (`SessionSettingKept`), until its own boundary
/// returns it to the configured default.
#[tokio::test]
async fn a_mode_change_is_saved_as_the_default_for_new_threads() {
    use capability_permission::PermissionConfigExt;
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let mut configured = Config::default();
    configured.set_permission_mode("auto");
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(configured.clone()),
        global_config: GlobalConfig::new(Arc::new(configured), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    let agent = tokio::spawn(async move {
        let Some(AgentOp::SetSessionSetting {
            session_id,
            name,
            value,
            reply,
        }) = op_rx.recv().await
        else {
            panic!("expected a live-setting change");
        };
        assert_eq!((session_id.as_str(), name.as_str()), ("thread-a", "mode"));
        let _ = reply.send(Ok(value));
    });

    state
        .apply_permission_mode("thread-a", Mode::Bypass)
        .await
        .unwrap();
    agent.await.unwrap();

    assert_eq!(state.session_mode("thread-a"), Mode::Bypass);
    for cfg in [
        state.current_config(),
        state.config_files.global_config.lock().unwrap().clone(),
    ] {
        assert_eq!(
            cfg.permission_mode().as_deref(),
            Some("bypass"),
            "the choice is the saved default"
        );
    }
    assert_eq!(
        state.session_mode("thread-b"),
        Mode::Bypass,
        "a thread opened after starts in it"
    );
    // A thread that ran before keeps what it ran at, as the agent said.
    state.session_settings.kept(
        "thread-c",
        capability_permission::MODE_SETTING,
        "auto",
        None,
    );
    assert_eq!(state.session_mode("thread-c"), Mode::Auto);
    // A boundary for another session leaves it; its own returns it to the
    // configured default.
    state
        .session_boundary("thread-a", async { Ok::<(), std::convert::Infallible>(()) })
        .await
        .unwrap();
    assert_eq!(state.session_mode("thread-c"), Mode::Auto);
    state
        .session_boundary("thread-c", async { Ok::<(), std::convert::Infallible>(()) })
        .await
        .unwrap();
    assert_eq!(state.session_mode("thread-c"), Mode::Bypass);
}

/// An effort change waits out a model switch in flight (`switch_model`
/// holds `settings` until the agent adopts the new model), then validates
/// and records the level against the provider the switch landed on: `none`
/// is an `openai` level, not an `anthropic` one, and an accepted `high` is
/// filed under `anthropic`.
#[tokio::test]
async fn an_effort_change_waits_for_a_model_switch_in_flight() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: Some("openai:test".parse().unwrap()),
        cfg: Arc::new(declared_config()),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    // Stand in for `switch_model`: hold `settings`, let the effort change
    // start, then adopt the new model and release.
    let switch_to_anthropic = |state: &Arc<AcpState>| {
        *state.model_choice.model.lock().unwrap() = Some("anthropic:test".parse().unwrap());
    };
    async fn waits<F: std::future::Future>(change: &mut std::pin::Pin<&mut F>) {
        for _ in 0..8 {
            tokio::select! {
                biased;
                _ = change.as_mut() => panic!("an effort change ran during a model switch"),
                () = tokio::task::yield_now() => {}
            }
        }
    }

    let settings = state.config_files.settings.lock().await;
    let config_option = state.set_config_option("thread-a", "effort", "none".to_string());
    let command = effort_command(&state, "thread-a", "none");
    tokio::pin!(config_option, command);
    waits(&mut config_option).await;
    waits(&mut command).await;
    assert!(op_rx.try_recv().is_err(), "nothing sent mid-switch");
    switch_to_anthropic(&state);
    drop(settings);
    assert!(
        config_option.await.is_err(),
        "`none` is not an Anthropic level"
    );
    let (text, changed) = command.await.into_parts();
    assert_eq!(
        text,
        format!(
            "✗ {}",
            present::unknown_setting(
                present::SessionSetting::Effort,
                "none",
                Some("anthropic"),
                &agent::providers::effort_level_names(agent::BackendProtocol::Anthropic)
            )
        )
    );
    assert!(!changed);
    assert!(op_rx.try_recv().is_err());

    *state.model_choice.model.lock().unwrap() = Some("openai:test".parse().unwrap());
    let settings = state.config_files.settings.lock().await;
    let change = state.set_config_option("thread-a", "effort", "high".to_string());
    tokio::pin!(change);
    waits(&mut change).await;
    switch_to_anthropic(&state);
    drop(settings);
    let agent = async {
        let Some(AgentOp::SetSessionSetting {
            name, value, reply, ..
        }) = op_rx.recv().await
        else {
            panic!("expected an effort change");
        };
        assert_eq!((name.as_str(), value.as_str()), ("effort", "high"));
        let _ = reply.send(Ok(value));
    };
    let (result, ()) = tokio::join!(change, agent);
    result.unwrap();
    assert_eq!(
        state.session_effort("thread-a", &ProviderName::anthropic()),
        "high"
    );
    assert_eq!(
        state
            .session_settings
            .effort("thread-a", &ProviderName::openai()),
        None,
        "not filed under the outgoing provider"
    );
}
