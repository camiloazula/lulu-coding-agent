use super::*;

#[test]
fn tool_metadata_is_complete() {
    capabilities_core::check_tool_metadata(&BrowserCapability.tools()).unwrap();
}

#[test]
fn five_deferred_tools_registered() {
    let tools = BrowserCapability.tools();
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
fn parse_window_accepts_wxh_and_rejects_junk() {
    assert_eq!(parse_window("1280x800"), Some((1280, 800)));
    assert_eq!(parse_window(" 1024 X 768 "), Some((1024, 768)));
    assert_eq!(parse_window("default"), None);
    assert_eq!(parse_window("1280"), None);
    assert_eq!(parse_window("axb"), None);
}

/// Live smoke test: launches the user's real Chrome, renders an in-memory
/// `data:` page (no network), and reads its text back through the same code
/// path the tools use. Ignored by default (needs Chrome + isn't CI-safe); run
/// with `cargo test -p capability-browser -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "launches real Chrome; run manually with --ignored"]
async fn smoke_launch_navigate_read() {
    let page = get_page(true).await.expect("launch + page");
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
