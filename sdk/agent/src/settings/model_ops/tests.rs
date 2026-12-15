//! Whether a provider can work, and the short line a failed list or a down server gets.

use super::*;

#[test]
fn the_config_alone_says_when_a_provider_cannot_work() {
    let mut cfg = Config::default();
    let anthropic = ProviderName::anthropic();
    assert_eq!(
        provider_problem(&anthropic, &cfg, ActionWords::App),
        Some(ProviderProblem::plain(ActionWords::App.no_api_key())),
        "the official cloud with no key"
    );
    cfg.providers.entry(anthropic.clone()).or_default().base_url =
        Some("http://127.0.0.1:9".to_string());
    assert_eq!(
        provider_problem(&anthropic, &cfg, ActionWords::App),
        None,
        "an address of its own may be keyless: its server says"
    );
    let ghost = ProviderName::new("ghost").unwrap();
    assert!(
        provider_problem(&ghost, &cfg, ActionWords::App)
            .is_some_and(|why| why.summary.starts_with("It cannot be used: ")),
        "no protocol to speak"
    );
}

#[test]
fn a_provider_does_not_work_by_its_config_or_by_its_list() {
    let (name, cfg) = provider_at("http://127.0.0.1:9/v1", "k");
    let down = ModelListState::Error(ProviderProblem::plain("Not reachable at 127.0.0.1:9"));
    let lists = [ModelList {
        provider: name.clone(),
        state: Arc::new(Mutex::new(down)),
        fetch: None,
        words: ActionWords::App,
    }];
    assert_eq!(
        problem_in(&lists, &name, &cfg, ActionWords::App),
        Some(ProviderProblem::plain("Not reachable at 127.0.0.1:9")),
        "the list says"
    );
    assert_eq!(
        problem_in(&[], &name, &cfg, ActionWords::App),
        None,
        "never asked"
    );
    let loaded = ModelListState::Loaded(Vec::new());
    assert_eq!(
        problem_of(&name, &cfg, ActionWords::App, Some(&loaded)),
        None
    );
    // The config's reason comes before the list's.
    let ghost = ProviderName::new("ghost").unwrap();
    let said = problem_of(
        &ghost,
        &cfg,
        ActionWords::App,
        Some(&ModelListState::Error(ProviderProblem::plain("late"))),
    )
    .expect("a ghost cannot be used");
    assert!(said.summary.starts_with("It cannot be used: "), "{said:?}");
}

#[test]
fn a_list_names_a_problem_only_when_it_failed() {
    assert_eq!(ModelListState::Loading.problem(), None);
    assert_eq!(ModelListState::Loaded(Vec::new()).problem(), None);
    let problem = ProviderProblem::plain("refused");
    assert_eq!(
        ModelListState::Error(problem.clone()).problem(),
        Some(&problem)
    );
}

fn provider_at(address: &str, key: &str) -> (ProviderName, Config) {
    let name = ProviderName::new("lab").unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        name.clone(),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some(address.to_string()),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(&name, Some(key.into()));
    (name, cfg)
}

#[tokio::test]
async fn a_server_that_is_down_is_a_short_line_with_the_raw_words_behind_it() {
    let key = "sk-secret-0123456789";
    // A port nothing listens on: bind, note it, let go.
    let port = {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.local_addr().unwrap().port()
    };
    let (name, cfg) = provider_at(&format!("http://127.0.0.1:{port}/v1"), key);
    let state = Arc::new(Mutex::new(ModelListState::Loading));
    spawn_models_fetch_within(
        Arc::clone(&state),
        &name,
        &cfg,
        ActionWords::App,
        Duration::from_secs(10),
    )
    .expect("a key is configured, so the fetch starts")
    .await
    .expect("the fetch task completes");
    let guard = state.lock().recover_poisoned();
    let ModelListState::Error(problem) = &*guard else {
        panic!("expected an error, got {guard:?}");
    };
    assert_eq!(
        problem.summary,
        format!("Not reachable at 127.0.0.1:{port}")
    );
    let detail = problem.detail.as_deref().expect("the transport's words");
    assert!(!detail.is_empty() && !detail.contains(key), "{detail}");
}

#[tokio::test]
async fn the_password_of_an_address_shows_in_neither_the_summary_nor_the_details() {
    let port = {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.local_addr().unwrap().port()
    };
    let (name, cfg) = provider_at(&format!("http://user:pw-9f3a1c@127.0.0.1:{port}/v1"), "k");
    let state = Arc::new(Mutex::new(ModelListState::Loading));
    spawn_models_fetch_within(
        Arc::clone(&state),
        &name,
        &cfg,
        ActionWords::App,
        Duration::from_secs(10),
    )
    .unwrap()
    .await
    .unwrap();
    let guard = state.lock().recover_poisoned();
    let ModelListState::Error(problem) = &*guard else {
        panic!("expected an error, got {guard:?}");
    };
    assert_eq!(
        problem.summary,
        format!("Not reachable at 127.0.0.1:{port}")
    );
    let detail = problem.detail.as_deref().expect("the transport's words");
    assert!(!detail.contains("pw-9f3a1c"), "{detail}");
}

#[tokio::test]
async fn a_server_that_never_answers_is_a_timeout_with_nothing_behind_it() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    let (name, cfg) = provider_at(&format!("http://127.0.0.1:{port}"), "k");
    let state = Arc::new(Mutex::new(ModelListState::Loading));
    spawn_models_fetch_within(
        Arc::clone(&state),
        &name,
        &cfg,
        ActionWords::App,
        Duration::from_millis(120),
    )
    .unwrap()
    .await
    .unwrap();
    let guard = state.lock().recover_poisoned();
    let ModelListState::Error(problem) = &*guard else {
        panic!("expected an error, got {guard:?}");
    };
    assert_eq!(
        problem.summary,
        format!("No answer from 127.0.0.1:{port} after 120 ms")
    );
    assert_eq!(problem.detail, None);
}

#[test]
fn a_provider_with_no_key_never_starts_its_fetch_and_says_why() {
    let cfg = Config::default();
    let state = Arc::new(Mutex::new(ModelListState::Loading));
    assert!(spawn_models_fetch_within(
        Arc::clone(&state),
        &ProviderName::anthropic(),
        &cfg,
        ActionWords::App,
        Duration::from_secs(1),
    )
    .is_none());
    assert_eq!(
        *state.lock().unwrap(),
        ModelListState::Error(ProviderProblem::plain(ActionWords::App.no_api_key()))
    );
}
