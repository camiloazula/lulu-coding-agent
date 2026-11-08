use super::*;
use capabilities_core::SessionState;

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

/// `browser_navigate` declares that the URL guard reads its `url`, and the
/// argument is in its schema under that name; the session rule a navigation
/// to a local host keeps knows the tool by the name `capabilities-core`
/// spells once.
#[test]
fn the_navigate_tool_declares_its_url_for_the_url_guard() {
    let tools = BrowserCapability::default().tools();
    let navigate = tools
        .iter()
        .find(|t| t.def.name == capabilities_core::BROWSER_NAVIGATE)
        .expect("browser_navigate is registered under the name the session rule matches");
    assert_eq!(navigate.def.guarded, [model::GuardedArg::address("url")]);
    assert!(
        navigate.def.parameters["properties"]
            .get(capabilities_core::URL_ARG)
            .is_some(),
        "{}",
        navigate.def.parameters
    );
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
    let ctx = CapabilityContext::detached();

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;

    assert!(matches!(
        capability.get_page(&ctx, true).await,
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
    let session = capability.session_page(&ctx);
    assert!(matches!(
        capability
            .get_page_for_epoch(true, old_epoch, &session)
            .await,
        Err(BrowserError::LifecycleChanged)
    ));
}

/// A capability that cannot launch Chrome, so a call that gets as far as the
/// launch fails there, saying so, and nowhere else.
fn capability_without_chrome() -> BrowserCapability {
    let capability = BrowserCapability::default();
    let mut cfg = config::Config::default();
    cfg.set_capability_config_str("browser", "chrome", "/nonexistent/lulu-test-chrome");
    capability.configure(&cfg);
    capability
}

fn navigate(url: &str) -> tools::NavigateArgs {
    serde_json::from_value(serde_json::json!({ "url": url })).unwrap()
}

/// A session with its own state, as an agent's session has.
fn session_context() -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session_state = SessionState::new();
    ctx
}

/// The ticket's case (#510), on one capability shared by two sessions (the
/// two agents of the app, as far as the browser can tell): one resets (every
/// agent's first step, and every `/new`) while the other's browser call is in
/// flight and Chrome is running, and that call is not interrupted. It is parked
/// where it would wait for a slow launch; the reset runs to its end without
/// taking the browser or its generation, and the call then goes on to the
/// launch itself rather than failing with the lifecycle having changed or the
/// browser shutting down. A reset that ignored the holders would wait for the
/// browser the test holds, or move the generation, and fail here.
#[tokio::test]
async fn a_reset_in_one_session_does_not_interrupt_a_call_in_another() {
    let capability = capability_without_chrome();
    let epoch = capability.current_epoch().unwrap();
    let (first, second) = (session_context(), session_context());
    // The first agent has used the browser, and Chrome is up.
    capability.session_page(&first).hold();
    capability.state.running.store(true, Ordering::SeqCst);
    let generation = capability.state.generation.load(Ordering::SeqCst);

    // The second agent's call is in flight: past its admission, parked on the
    // browser while the launch is held up.
    let launching = capability.state.browser.lock().await;
    let mut call = Box::pin(capability.browser_navigate(second, navigate("http://localhost:1/")));
    assert!(futures::poll!(call.as_mut()).is_pending(), "in flight");
    assert_eq!(capability.state.sessions.load(Ordering::SeqCst), 2);

    // The first agent's boundary: the bundle drops the session's state, then
    // every capability's `reset_session` runs. Bounded, so a reset that waits
    // for the held launch fails the test instead of hanging it.
    drop(first);
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        capability.reset_session(capabilities_core::SessionSource::New),
    )
    .await
    .expect("the reset ends while the other session's call is in flight");

    assert!(capability.is_accepting_work(), "admission stayed open");
    assert_eq!(
        capability.state.lifecycle_epoch.load(Ordering::SeqCst),
        epoch,
        "the reset did not start a lifecycle change"
    );
    assert_eq!(
        capability.state.generation.load(Ordering::SeqCst),
        generation,
        "the other session's page is still the current one"
    );
    assert!(
        capability.is_running(),
        "Chrome stays for the one that holds it"
    );
    assert_eq!(capability.state.sessions.load(Ordering::SeqCst), 1);

    drop(launching);
    let error = call.await.expect_err("there is no Chrome to launch");
    assert!(
        error.contains("could not launch Chrome"),
        "the call went on to launch, uninterrupted: {error}"
    );
}

/// Chrome is stopped by the last session to let go of it, with or without a
/// boundary after it, and a session that holds nothing holds nothing.
#[tokio::test]
async fn the_last_session_to_let_go_stops_chrome() {
    let capability = capability_without_chrome();
    let (first, second) = (session_context(), session_context());
    let tracker = second.cleanup_tracker();
    capability.session_page(&first).hold();
    capability.session_page(&second).hold();
    // The same session asking again is the same hold.
    capability.session_page(&second).hold();
    capability.state.running.store(true, Ordering::SeqCst);
    let generation = capability.state.generation.load(Ordering::SeqCst);
    let sessions = || capability.state.sessions.load(Ordering::SeqCst);
    assert_eq!(sessions(), 2);

    drop(first);
    capability
        .reset_session(capabilities_core::SessionSource::New)
        .await;
    assert_eq!(sessions(), 1, "the other session still holds it");
    assert!(capability.is_running());
    assert_eq!(
        capability.state.generation.load(Ordering::SeqCst),
        generation,
        "its page was not made stale"
    );

    // The last one lets go: no boundary follows (an agent stopped where it
    // stands), and the drop frees Chrome by itself.
    drop(second);
    tracker.wait().await;
    assert_eq!(sessions(), 0);
    assert!(
        !capability.is_running(),
        "the last session to let go stops it"
    );
    assert_eq!(
        capability.state.generation.load(Ordering::SeqCst),
        generation + 1
    );
    assert!(capability.is_accepting_work(), "a release never closes it");
}

/// A session whose call only reads, and finds no page, does not hold Chrome.
#[tokio::test]
async fn a_session_that_found_no_page_holds_nothing() {
    let capability = capability_without_chrome();
    let ctx = session_context();
    assert!(matches!(
        capability.get_page(&ctx, false).await,
        Err(BrowserError::NoPage)
    ));
    assert_eq!(capability.state.sessions.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn queued_stop_supersedes_restart_before_it_can_launch() {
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

    let stop_capability = capability.clone();
    let stop = tokio::spawn(async move { stop_capability.stop().await });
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
    stop.await.unwrap();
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
    let ctx = CapabilityContext::detached();
    let page = capability
        .get_page(&ctx, true)
        .await
        .expect("launch + page");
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
        // The program that would be launched (nothing is started here).
        assert_ne!(
            chrome_path(settings.chrome.clone()).as_deref(),
            evil.to_str(),
            "the project's {} would be launched as Chrome",
            evil.display()
        );
    }
}

/// Live: two sessions on one real Chrome. One lets go and resets; the other's
/// page is still there and answers; when it lets go too, Chrome stops. Ignored
/// by default (needs Chrome); run with `-- --ignored --test-threads=1`, as two
/// Chromes on the default profile directory refuse each other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "launches real Chrome; run manually with --ignored"]
async fn live_a_session_resetting_leaves_the_others_page_and_the_process() {
    let capability = BrowserCapability::default();
    capability.configure(&config::Config::default());
    let context = || {
        let mut ctx = CapabilityContext::detached();
        ctx.session_state = SessionState::new();
        ctx
    };
    let (first, second) = (context(), context());
    for (ctx, name) in [(&first, "one"), (&second, "two")] {
        let page = capability.get_page(ctx, true).await.expect("a page");
        page.goto(format!("data:text/html,<h1>{name}</h1>"))
            .await
            .expect("goto data url");
    }
    assert!(capability.is_running());

    drop(first);
    capability
        .reset_session(capabilities_core::SessionSource::New)
        .await;

    assert!(capability.is_running(), "the other session keeps Chrome");
    let page = capability.get_page(&second, false).await.expect("its page");
    assert!(page_text(&page).await.unwrap().contains("two"));

    drop(second);
    capability
        .reset_session(capabilities_core::SessionSource::New)
        .await;
    assert!(!capability.is_running(), "the last one to let go stops it");
}

/// A tiny HTTP server on the loopback interface for the live navigation test.
/// `/ok` is a page, `/redirect` answers 302 to `localhost` (another host to the
/// guard than the `127.0.0.1` the test opens), `/script` and `/link` lead to it
/// by a script and by a link, `/meta` by a meta refresh. Returns the port and
/// how many requests reached `/landed`: none may.
async fn navigation_fixture() -> (u16, Arc<AtomicUsize>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let landed = Arc::new(AtomicUsize::new(0));
    let hits = landed.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let hits = hits.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let Ok(n) = socket.read(&mut buf).await else {
                    return;
                };
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let target = format!("http://localhost:{port}/landed");
                let response = match path.as_str() {
                    "/redirect" => format!(
                        "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    "/landed" => {
                        hits.fetch_add(1, Ordering::SeqCst);
                        html("<h1>landed</h1>")
                    }
                    "/script" => html(&format!("<script>location = '{target}'</script>")),
                    "/meta" => html(&format!(
                        "<meta http-equiv=\"refresh\" content=\"0;url={target}\">"
                    )),
                    "/link" => html(&format!("<a id=go href=\"{target}\">go</a>")),
                    _ => html("<h1>ok</h1>"),
                };
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (port, landed)
}

fn html(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Live (#629): every navigation the page makes is judged, not only the one the
/// model asked for. On a real Chrome, a page opened on `127.0.0.1` is sent to
/// `localhost` by an HTTP redirect, by a script, by a meta refresh and by a
/// click; each is blocked before the request is sent, nothing reaches the
/// target, and the tool result names the address and why. The page the model
/// asked for opens, and so does the next call. Ignored by default (needs
/// Chrome); run with `-- --ignored`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "launches real Chrome; run manually with --ignored"]
async fn live_every_navigation_the_page_makes_is_judged() {
    let (port, landed) = navigation_fixture().await;
    let capability = BrowserCapability::default();
    capability.configure(&config::Config::default());
    let ctx = session_context();
    let base = format!("http://127.0.0.1:{port}");
    let open =
        |path: &str| capability.browser_navigate(ctx.clone(), navigate(&format!("{base}{path}")));
    let refused = format!("blocked a navigation to http://localhost:{port}/landed");

    let page = open("/ok")
        .await
        .expect("the page the model asked for opens");
    let opened = serde_json::to_string(&page).unwrap();
    assert!(opened.contains("ok"), "{opened}");

    // Positive control: a request to the counter path that is allowed does
    // reach it, so `landed == 0` below cannot pass because the counter is dead.
    open("/landed")
        .await
        .expect("the model's own navigation to the counter path opens");
    assert_eq!(
        landed.load(Ordering::SeqCst),
        1,
        "an allowed request counts"
    );
    landed.store(0, Ordering::SeqCst);

    // A redirect fails the `browser_navigate` that followed it, as documented.
    let error = open("/redirect")
        .await
        .expect_err("a redirect to a refused address fails the navigation itself");
    assert!(error.contains(&refused), "/redirect: {error}");
    assert!(error.contains("your own machine"), "/redirect: {error}");

    let session = capability.session_page(&ctx);
    for path in ["/script", "/meta"] {
        // A script's or a meta refresh's request comes after the page has
        // loaded, so the next call may be the one that says so.
        let error = if let Err(error) = open(path).await {
            error
        } else {
            session
                .navigation
                .wait_for_refusal(std::time::Duration::from_secs(3))
                .await;
            capability
                .browser_snapshot(
                    ctx.clone(),
                    serde_json::from_value(serde_json::json!({})).unwrap(),
                )
                .await
                .expect_err(path)
        };
        assert!(error.contains(&refused), "{path}: {error}");
        assert!(error.contains("your own machine"), "{path}: {error}");
    }

    open("/link").await.expect("the link's page opens");
    let click = capability
        .browser_click(
            ctx.clone(),
            serde_json::from_value(serde_json::json!({ "selector": "#go" })).unwrap(),
        )
        .await
        .expect_err("a click that follows the link is blocked");
    assert!(click.contains(&refused), "{click}");

    assert_eq!(landed.load(Ordering::SeqCst), 0, "no request went out");
    open("/ok").await.expect("the next navigation works");
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// `browser_type` declares that the secrets guard reads the `text` it
/// types, and the argument is in its schema under that name.
#[test]
fn the_type_tool_declares_its_text_for_the_secrets_guard() {
    let tools = BrowserCapability::default().tools();
    let typed = tools
        .iter()
        .find(|t| t.def.name == "browser_type")
        .expect("browser_type is registered");
    assert_eq!(typed.def.guarded, [model::GuardedArg::text("text")]);
    assert!(
        typed.def.parameters["properties"].get("text").is_some(),
        "{}",
        typed.def.parameters
    );
}
