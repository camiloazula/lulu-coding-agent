//! The gate's reading of a fetch: `web_fetch` and `mcp__pages__open` go
//! through the URL guard before the read-only shortcut, ask on a finding in
//! `Manual` and `Auto` (every time: no session rule covers an address), and
//! run in `Bypass`.

use super::*;
use capabilities_core::DeferredApproval;

const METADATA: &str = "http://169.254.169.254/latest/meta-data/";
const LOOPBACK: &str = "http://localhost:3000/";
const CREDENTIALS: &str = "https://me:hunter2@example.com/";
const PUBLIC: &str = "https://docs.rs/url";

/// What the fetch tools are: the real `web_fetch` is read-only, the
/// `mcp__pages__open` (a tool that declares its address) is not.
const TOOLS: [(&str, bool); 2] = [("web_fetch", true), ("mcp__pages__open", false)];

type Question = (String, String, Vec<RiskFinding>);
type Questions = Arc<std::sync::Mutex<Vec<Question>>>;

/// An approval channel that answers every ask the same way and records the
/// tool, the address and the risks of each.
struct Fetching {
    answer: ApprovalDecision,
    asked: Questions,
}

fn fetching(answer: ApprovalDecision) -> (Arc<Fetching>, Questions) {
    let asked = Questions::default();
    let provider = Arc::new(Fetching {
        answer,
        asked: asked.clone(),
    });
    (provider, asked)
}

#[async_trait]
impl ApprovalProvider for Fetching {
    async fn approve(
        &self,
        tool: &str,
        args: &Value,
        _call_id: &str,
        risks: &[RiskFinding],
    ) -> ApprovalDecision {
        let url = args["url"].as_str().unwrap_or_default().to_string();
        self.asked
            .lock()
            .unwrap()
            .push((tool.to_string(), url, risks.to_vec()));
        self.answer.clone()
    }
}

/// A context in `mode` whose workspace is a fresh folder and whose
/// classifier, in `Auto`, would allow anything and counts its requests.
fn context(
    provider: Arc<dyn ApprovalProvider>,
    mode: Mode,
) -> (CapabilityContext, tempfile::TempDir, Arc<AtomicUsize>) {
    let workspace = tempfile::tempdir().expect("a workspace");
    let mut ctx = ctx_with(provider);
    ctx.session.workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);
    let classifier = Arc::new(AtomicUsize::new(0));
    ctx.model.handle = Some(Arc::new(ScriptedModel {
        reply: "ALLOW",
        calls: classifier.clone(),
    }));
    in_mode(&ctx, mode);
    (ctx, workspace, classifier)
}

async fn gate(ctx: &CapabilityContext, tool: &str, read_only: bool, args: Value) -> ToolGate {
    PermissionCapability::default()
        .before_tool_interactive(&for_call(ctx, tool), tool, read_only, &mut args.clone())
        .await
}

async fn fetch(ctx: &CapabilityContext, tool: &str, read_only: bool, url: &str) -> ToolGate {
    gate(ctx, tool, read_only, serde_json::json!({ "url": url })).await
}

/// A metadata address, a loopback address and a credentialed URL ask in
/// `Manual` and `Auto` with the guard's rule on the question, for both
/// tools, and the auto-mode classifier is not consulted; `Bypass` runs them
/// all and asks nothing.
#[tokio::test]
async fn a_fetch_with_a_finding_asks_in_default_and_auto_and_runs_in_bypass() {
    let cases = [
        (METADATA, "metadata"),
        (LOOPBACK, "local_address"),
        (CREDENTIALS, "credentials"),
        ("file:///etc/passwd", "local_file"),
        ("ftp://example.com/x", "scheme"),
    ];
    for (tool, read_only) in TOOLS {
        for (url, rule) in cases {
            for mode in [Mode::Manual, Mode::Auto] {
                let (provider, asked) = fetching(ApprovalDecision::Allow);
                let (ctx, _workspace, classifier) = context(provider, mode);
                assert!(
                    matches!(fetch(&ctx, tool, read_only, url).await, ToolGate::Allow),
                    "{tool} {url} in {mode:?}"
                );
                let asked = asked.lock().unwrap();
                let [(asked_tool, asked_url, risks)] = asked.as_slice() else {
                    panic!("one ask for {tool} {url} in {mode:?}: {asked:?}");
                };
                assert_eq!((asked_tool.as_str(), asked_url.as_str()), (tool, url));
                assert_eq!(risks[0].rule, rule, "{tool} {url} in {mode:?}");
                assert!(!risks[0].reason.is_empty(), "{risks:?}");
                assert_eq!(
                    classifier.load(Ordering::SeqCst),
                    0,
                    "no classifier call for {tool} {url} in {mode:?}"
                );
            }

            let (provider, asked) = fetching(ApprovalDecision::Deny("asked".into()));
            let (ctx, _workspace, classifier) = context(provider, Mode::Bypass);
            assert!(
                matches!(fetch(&ctx, tool, read_only, url).await, ToolGate::Allow),
                "Bypass runs {tool} {url}"
            );
            assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");
            assert_eq!(classifier.load(Ordering::SeqCst), 0);
        }
    }
}

/// The question carries the address as the guard read it and the masked
/// target of a credentialed URL, never the password.
#[tokio::test]
async fn the_question_names_the_host_and_masks_the_password() {
    let (provider, asked) = fetching(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    fetch(&ctx, "web_fetch", true, "http://2130706433:9090/admin").await;
    fetch(&ctx, "web_fetch", true, CREDENTIALS).await;
    let asked = asked.lock().unwrap();
    let local = &asked[0].2[0];
    assert_eq!(local.reason, "fetches your own machine");
    assert_eq!(local.target.as_deref(), Some("127.0.0.1"));
    let credentials = &asked[1].2[0];
    assert_eq!(credentials.rule, "credentials");
    assert_eq!(
        credentials.target.as_deref(),
        Some("https://…@example.com/")
    );
    assert!(
        !format!("{:?}", asked[1].2).contains("hunter2"),
        "the password is never on the question"
    );
}

/// A public page runs as it does today: `web_fetch`, read-only, runs unasked
/// in every mode; `mcp__pages__open` is decided as any call of a tool that is
/// not read-only is (asks in `Manual`, the classifier in `Auto`, runs in
/// `Bypass`), and the question carries no finding.
#[tokio::test]
async fn a_public_page_runs_as_it_does_today() {
    for mode in [Mode::Manual, Mode::Auto, Mode::Bypass] {
        let (provider, asked) = fetching(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier) = context(provider, mode);
        assert!(matches!(
            fetch(&ctx, "web_fetch", true, PUBLIC).await,
            ToolGate::Allow
        ));
        assert!(asked.lock().unwrap().is_empty(), "web_fetch in {mode:?}");
        assert_eq!(classifier.load(Ordering::SeqCst), 0);

        assert!(matches!(
            fetch(&ctx, "mcp__pages__open", false, PUBLIC).await,
            ToolGate::Allow
        ));
        let asked = asked.lock().unwrap();
        let (questions, classified) = match mode {
            Mode::Manual => (1, 0),
            Mode::Auto => (0, 1),
            Mode::Bypass => (0, 0),
        };
        assert_eq!(asked.len(), questions, "mcp__pages__open in {mode:?}");
        assert!(asked.iter().all(|(_, _, risks)| risks.is_empty()));
        assert_eq!(classifier.load(Ordering::SeqCst), classified, "{mode:?}");
    }
}

/// A call with no URL to read is `unreadable`: it asks, and `Bypass` lets the
/// tool fail on its own.
#[tokio::test]
async fn a_fetch_with_no_url_is_unreadable() {
    for (tool, read_only) in TOOLS {
        for args in [
            serde_json::json!({}),
            serde_json::json!({ "url": 5 }),
            serde_json::json!({ "address": PUBLIC }),
            serde_json::json!({ "url": "" }),
        ] {
            for mode in [Mode::Manual, Mode::Auto] {
                let (provider, asked) = fetching(ApprovalDecision::Allow);
                let (ctx, _workspace, _) = context(provider, mode);
                assert!(matches!(
                    gate(&ctx, tool, read_only, args.clone()).await,
                    ToolGate::Allow
                ));
                let asked = asked.lock().unwrap();
                let [(_, _, risks)] = asked.as_slice() else {
                    panic!("one ask for {tool} {args} in {mode:?}: {asked:?}");
                };
                assert_eq!(risks[0].rule, "unreadable", "{tool} {args}");
                assert_eq!(risks[0].target, None, "what cannot be read is not echoed");
            }
            let (provider, asked) = fetching(ApprovalDecision::Allow);
            let (ctx, _workspace, _) = context(provider, Mode::Bypass);
            assert!(matches!(
                gate(&ctx, tool, read_only, args).await,
                ToolGate::Allow
            ));
            assert!(asked.lock().unwrap().is_empty());
        }
    }
}

/// A `file:` URL is placed against the same workspace the shell's paths are:
/// one inside it reads as such.
#[tokio::test]
async fn a_file_url_is_placed_against_the_workspace() {
    let (provider, asked) = fetching(ApprovalDecision::Allow);
    let (ctx, workspace, _) = context(provider, Mode::Manual);
    let url = format!(
        "file://{}",
        workspace
            .path()
            .canonicalize()
            .unwrap()
            .join("a.rs")
            .display()
    );
    fetch(&ctx, "web_fetch", true, &url).await;
    let asked = asked.lock().unwrap();
    assert_eq!(asked[0].2[0].rule, "local_file");
    assert!(
        asked[0].2[0].reason.contains("inside the workspace"),
        "{:?}",
        asked[0].2
    );
}

/// With nobody to ask, a fetch with a finding defers with it, so the caller
/// on the as-data route shows the same question; the caller's own answer
/// comes before the guard.
#[tokio::test]
async fn a_deferred_fetch_carries_its_findings_and_a_decision_comes_first() {
    let (mut ctx, _workspace, _) = context(Arc::new(DeferredApproval), Mode::Manual);
    let ToolGate::Defer(risks) = fetch(&ctx, "web_fetch", true, METADATA).await else {
        panic!("a fetch with a finding and nobody to ask defers");
    };
    assert_eq!(risks.len(), 1, "{risks:?}");
    assert_eq!(risks[0].rule, "metadata");

    ctx.call.decision = Some(ResumeDecision::Deny {
        reason: "not that".into(),
    });
    assert!(matches!(
        fetch(&ctx, "web_fetch", true, PUBLIC).await,
        ToolGate::Deny { reason, .. } if reason == "not that"
    ));
    ctx.call.decision = Some(ResumeDecision::Approve);
    assert!(matches!(
        fetch(&ctx, "web_fetch", true, METADATA).await,
        ToolGate::Allow
    ));
}

/// A local address is asked every time, whatever the answer: no session rule
/// covers it, for a tool that declares its address, for an MCP server's tool
/// whose `url` the gate reads by its key, or for `web_fetch`. `Auto` asks with
/// no classifier request. (A browser plugin's server reaches a dev server on
/// `localhost` through the egress proxy, which lets loopback through by rule.)
#[tokio::test]
async fn a_local_address_is_asked_every_time() {
    for mode in [Mode::Manual, Mode::Auto] {
        let (provider, asked) = fetching(ApprovalDecision::AllowForSession);
        let (ctx, _workspace, classifier) = context(provider, mode);
        let calls = [
            ("mcp__pages__open", false, LOOPBACK),
            ("mcp__pages__open", false, LOOPBACK),
            ("mcp__pages__open", false, "http://127.0.0.1:3000/"),
            ("mcp__chrome__navigate_page", false, LOOPBACK),
            ("mcp__chrome__navigate_page", false, LOOPBACK),
            ("web_fetch", true, LOOPBACK),
            ("web_fetch", true, LOOPBACK),
        ];
        for (tool, read_only, url) in calls {
            assert!(matches!(
                fetch(&ctx, tool, read_only, url).await,
                ToolGate::Allow
            ));
        }
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), calls.len(), "asked every time in {mode:?}");
        assert!(
            asked
                .iter()
                .all(|(_, _, risks)| risks.len() == 1 && risks[0].rule == "local_address"),
            "{asked:?}"
        );
        assert_eq!(classifier.load(Ordering::SeqCst), 0, "no classifier call");
    }
}

/// Every other address finding is allowed once too: the metadata
/// service, a password in the URL, a file, a scheme and an unreadable call
/// are asked every time, and a rule kept for a safe page never covers a risky
/// one.
#[tokio::test]
async fn no_other_finding_is_allowed_for_the_session() {
    let (provider, asked) = fetching(ApprovalDecision::AllowForSession);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    for url in [
        METADATA,
        CREDENTIALS,
        "file:///etc/passwd",
        "ftp://example.com/",
    ] {
        for _ in 0..2 {
            fetch(&ctx, "web_fetch", true, url).await;
        }
    }
    gate(&ctx, "web_fetch", true, serde_json::json!({})).await;
    gate(&ctx, "web_fetch", true, serde_json::json!({})).await;
    assert_eq!(asked.lock().unwrap().len(), 10, "asked every time");

    // A rule for a safe page (the tool asks about it, so it can keep the
    // tool as a whole) does not cover a risky address.
    let (provider, asked) = fetching(ApprovalDecision::AllowForSession);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    fetch(&ctx, "mcp__pages__open", false, PUBLIC).await;
    fetch(&ctx, "mcp__pages__open", false, "https://docs.rs/other").await;
    assert_eq!(asked.lock().unwrap().len(), 1, "the safe page is covered");
    fetch(&ctx, "mcp__pages__open", false, METADATA).await;
    fetch(&ctx, "mcp__pages__open", false, LOOPBACK).await;
    assert_eq!(asked.lock().unwrap().len(), 3, "a risky address is asked");
}

/// The one tool name the gate matches for its address is `web_fetch`.
#[test]
fn the_one_name_the_gate_matches_is_web_fetch() {
    assert!(capabilities_core::fetches_url("web_fetch"));
    // Every other fetching tool declares its address instead.
    assert!(!capabilities_core::fetches_url("mcp__pages__open"));
    assert!(!capabilities_core::fetches_url("page_text"));
    assert!(!capabilities_core::fetches_url("web_search"));
}
