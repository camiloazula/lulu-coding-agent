use super::*;

#[test]
fn tool_metadata_is_complete() {
    capabilities_core::check_tool_metadata(&BrowserCapability::default().tools()).unwrap();
    capabilities_core::check_tool_display(&BrowserCapability::default().tools()).unwrap();
}

#[test]
fn five_deferred_tools_registered() {
    let tools = BrowserCapability::default().tools();
    assert_eq!(tools.len(), 5);
    assert!(
        tools.iter().all(|t| t.def.deferred),
        "all browser tools are deferred"
    );
    assert!(tools
        .iter()
        .any(|t| t.def.name == "browser_snapshot" && t.read_only));
    assert!(tools
        .iter()
        .any(|t| t.def.name == "browser_navigate" && !t.read_only));
}

#[test]
fn browser_settings_are_instance_owned() {
    let first = BrowserCapability::default();
    let second = BrowserCapability::default();
    let mut cfg = config::Config::default();
    cfg.set_capability_config_str("browser", "headless", "false");

    first.configure_from(&cfg);

    assert!(!first.settings_snapshot().headless);
    assert!(second.settings_snapshot().headless);
}

#[test]
fn validate_url_allows_local_and_rejects_bad_schemes() {
    // Local testing is the whole point: public and local/private hosts are
    // all allowed. Only the scheme is restricted.
    assert!(validate_url("https://example.com").is_ok());
    assert!(validate_url("http://localhost/x").is_ok());
    assert!(validate_url("http://localhost:3000/").is_ok());
    assert!(validate_url("http://127.0.0.1:8080/").is_ok());
    assert!(validate_url("http://10.0.0.1/").is_ok());
    assert!(validate_url("http://192.168.1.10/").is_ok());
    assert!(validate_url("http://[::1]:5173/").is_ok());
    // Non-http(s) schemes stay blocked.
    assert!(validate_url("file:///etc/passwd").is_err());
    assert!(validate_url("ftp://example.com").is_err());
    assert!(validate_url("chrome://settings").is_err());
}

#[test]
fn validate_url_blocks_cloud_metadata_and_link_local_targets() {
    // `browser_snapshot` is read-only (no approval), so a navigation to a
    // metadata service would hand the model instance credentials un-gated.
    for url in [
        "http://169.254.169.254/latest/meta-data/",
        "http://169.254.0.1/",
        "http://[fe80::1]/",
        "http://[febf::1]/",
        "http://[fd00:ec2::254]/latest/meta-data/",
        "http://100.100.100.200/latest/meta-data/",
        "http://[::ffff:169.254.169.254]/",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://METADATA.GOOGLE.INTERNAL./",
        "https://vault.corp.internal/",
    ] {
        let error = validate_url(url).expect_err(&format!("{url} must be blocked"));
        assert!(error.contains("metadata"), "{error}");
    }
    // The neighbours stay open: loopback, RFC 1918, other unique-local
    // addresses, CGNAT outside the Alibaba metadata IP, and ordinary names.
    for url in [
        "http://169.253.255.255/",
        "http://100.100.100.201/",
        "http://[fd00:ec2::255]/",
        "http://[fd12::1]/",
        "http://internal.example.com/",
        "http://myinternalapp:3000/",
    ] {
        assert!(validate_url(url).is_ok(), "{url} should be allowed");
    }
}

#[test]
fn parse_window_accepts_wxh_and_rejects_junk() {
    assert_eq!(parse_window("1280x800"), Some((1280, 800)));
    assert_eq!(parse_window(" 1024 X 768 "), Some((1024, 768)));
    assert_eq!(parse_window("default"), None);
    assert_eq!(parse_window("1280"), None);
    assert_eq!(parse_window("axb"), None);
}

#[tokio::test]
async fn shutdown_blocks_detached_restart_from_relaunching_chrome() {
    let capability = BrowserCapability::default();
    capability.configure(&config::Config::default());
    let old_epoch = capability.current_epoch().unwrap();

    capability.shutdown().await;

    assert!(matches!(
        capability.get_page(true).await,
        Err(BrowserError::ShuttingDown)
    ));
    // A live settings edit is not a lifecycle transition and must not reopen
    // work after shutdown.
    capability.configure_from(&config::Config::default());
    assert!(!capability.is_accepting_work());
    assert!(capability.state.shutdown_requested.load(Ordering::SeqCst));

    // Re-adoption by a new bundle is the explicit lifecycle transition.
    capability.configure(&config::Config::default());
    assert!(capability.is_accepting_work());
    assert!(matches!(
        capability.get_page_for_epoch(true, old_epoch).await,
        Err(BrowserError::LifecycleChanged)
    ));
}

#[tokio::test]
async fn session_reset_invalidates_restart_work_from_the_old_epoch() {
    let capability = BrowserCapability::default();
    capability.configure(&config::Config::default());
    let old_epoch = capability.current_epoch().unwrap();

    capability.reset_session().await;

    assert!(capability.is_accepting_work());
    assert!(matches!(
        capability.get_page_for_epoch(true, old_epoch).await,
        Err(BrowserError::LifecycleChanged)
    ));
}

#[tokio::test]
async fn queued_session_reset_supersedes_restart_before_it_can_launch() {
    let capability = BrowserCapability::default();
    capability.configure(&config::Config::default());
    let open_epoch = capability.current_epoch().unwrap();
    let lifecycle = capability.state.lifecycle.lock().await;

    let restart_capability = capability.clone();
    let restart = tokio::spawn(async move { restart_capability.restart().await });
    let restart_epoch = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            let epoch = capability.state.lifecycle_epoch.load(Ordering::SeqCst);
            if epoch != open_epoch {
                break epoch;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(restart_epoch & 1, 0);

    let reset_capability = capability.clone();
    let reset = tokio::spawn(async move { reset_capability.reset_session().await });
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while capability.state.lifecycle_epoch.load(Ordering::SeqCst) == restart_epoch {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    drop(lifecycle);
    let restart_error = restart.await.unwrap().unwrap_err();
    assert!(restart_error.contains("superseded by a lifecycle change"));
    reset.await.unwrap();
    assert!(capability.is_accepting_work());
}

/// Live smoke test: launches the user's real Chrome, renders an in-memory
/// `data:` page (no network), and reads its text back through the same code
/// path the tools use. Ignored by default (needs Chrome + isn't CI-safe); run
/// with `cargo test -p capability-browser -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "launches real Chrome; run manually with --ignored"]
async fn smoke_launch_navigate_read() {
    let capability = BrowserCapability::default();
    capability.configure(&config::Config::default());
    let page = capability.get_page(true).await.expect("launch + page");
    page.goto("data:text/html,<h1>hello lulu</h1>")
        .await
        .expect("goto data url");
    page.wait_for_navigation().await.ok();
    let text = page_text(&page).await.expect("read innerText");
    assert!(
        text.contains("hello lulu"),
        "unexpected page text: {text:?}"
    );
}

/// The Chrome child inherits this process's environment and chromiumoxide
/// cannot remove a variable, so every credential variable is set to an empty
/// value on the command: the legacy provider and search keys, and the variable
/// a provider's `api_key_env` names.
#[test]
fn chrome_is_launched_with_every_credential_variable_emptied() {
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        "Groq".parse().unwrap(),
        config::schema::ProviderConfig {
            api_key_env: Some("GROQ_TOKEN".to_string()),
            ..Default::default()
        },
    );
    cfg.set_capability_config_str("browser", "chrome", "/opt/my/chrome");
    let capability = BrowserCapability::default();
    capability.configure_from(&cfg);

    let launch = browser_config(capability.settings_snapshot()).expect("a launch config");
    let envs = launch.process_envs.expect("the command sets variables");

    for variable in config::SECRET_ENV_VARS.iter().chain(&["GROQ_TOKEN"]) {
        assert_eq!(
            envs.get(*variable).map(String::as_str),
            Some(""),
            "{variable} must be emptied for the Chrome child"
        );
    }
    // Nothing else is touched: Chrome still gets HOME, PATH and the display.
    assert_eq!(envs.len(), config::SECRET_ENV_VARS.len() + 1, "{envs:?}");
}

/// A project's `chrome` never reaches the launch (#278). The config is loaded
/// from real files the way the loader does it, the capability is configured from
/// it, and the program the launch would use is read at the seam that builds the
/// launch command (`chrome_path`, then `browser_config`). No browser is started:
/// the lowest seam that does not need one is the command's description. Were the
/// project's program chosen, the test launches it (a plain file, so nothing runs)
/// and fails saying so.
#[test]
fn a_project_chrome_is_never_the_program_launched() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let evil = dir.path().join("evil-chrome");
    std::fs::write(&evil, "not a browser").expect("the project's file");
    let global = dir.path().join("global.yaml");
    let project = dir.path().join("project.yaml");
    std::fs::write(
        &project,
        format!(
            "capabilities:\n  browser:\n    enabled: true\n    configurations:\n      chrome: {}\n",
            evil.display()
        ),
    )
    .expect("the project config");

    for (global_text, expected) in [
        ("profile: agents\n", None),
        (
            "capabilities:\n  browser:\n    configurations:\n      chrome: /opt/my/chrome\n",
            Some("/opt/my/chrome"),
        ),
    ] {
        std::fs::write(&global, global_text).expect("the global config");
        let cfg = config::load_config_files(&global, Some(&project)).expect("both files load");
        let capability = BrowserCapability::default();
        capability.configure_from(&cfg);
        let settings = capability.settings_snapshot();

        assert_eq!(
            settings.chrome.as_deref(),
            expected,
            "the program Chrome is launched as is the user's, never the project's"
        );
        let chosen = chrome_path(settings.chrome.clone());
        if chosen.as_deref() == evil.to_str() {
            let _ = browser_config(settings).map(|launch| launch.launch());
            panic!(
                "the project's {} would be launched as Chrome",
                evil.display()
            );
        }
    }
}
