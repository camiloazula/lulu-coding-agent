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
