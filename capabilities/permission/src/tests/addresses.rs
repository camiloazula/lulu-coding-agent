//! The arguments a call carries that are not a fetch's own `url` (#629): an
//! MCP tool's `url`, `uri` and `href` arguments, its path and command
//! arguments, and the arguments a caller edited
//! on a resumed run (`ResumeDecision::ApproveWith`), which are judged like the
//! model's.
use super::*;
use capabilities_core::DeferredApproval;

const METADATA: &str = "http://169.254.169.254/latest/meta-data/";
const ORACLE: &str = "http://192.0.0.192/latest/";
const AZURE: &str = "http://168.63.129.16/machine";
const LOOPBACK: &str = "http://localhost:9090/";
const CREDENTIALS: &str = "https://me:hunter2@example.com/";
const PUBLIC: &str = "https://docs.rs/url";

type Questions = Arc<std::sync::Mutex<Vec<(String, Vec<RiskFinding>)>>>;

/// An approval channel that answers every ask the same way and records the
/// tool and the risks of each.
struct Answering {
    answer: ApprovalDecision,
    asked: Questions,
}

#[async_trait]
impl ApprovalProvider for Answering {
    async fn approve(
        &self,
        tool: &str,
        _args: &Value,
        _call_id: &str,
        risks: &[RiskFinding],
    ) -> ApprovalDecision {
        self.asked
            .lock()
            .unwrap()
            .push((tool.to_string(), risks.to_vec()));
        self.answer.clone()
    }
}

fn answering(answer: ApprovalDecision) -> (Arc<Answering>, Questions) {
    let asked = Questions::default();
    (
        Arc::new(Answering {
            answer,
            asked: asked.clone(),
        }),
        asked,
    )
}

/// A context in `mode` with a fresh workspace and a classifier that would
/// allow anything and counts its requests.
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

/// The calls an MCP tool is made through: a discovered tool, read-only or not,
/// with its arguments at the top, and `mcp_call_tool`, with them in `arguments`.
fn mcp_calls(key: &str, address: &str) -> Vec<(&'static str, bool, Value)> {
    vec![
        (
            "mcp__fetch__get",
            false,
            serde_json::json!({ key: address, "max": 10 }),
        ),
        (
            "mcp__fetch__peek",
            true,
            serde_json::json!({ key: address }),
        ),
        (
            "mcp_call_tool",
            false,
            serde_json::json!({
                "server": "fetch",
                "tool": "get",
                "arguments": { key: address }
            }),
        ),
        (
            "mcp_get_prompt",
            true,
            serde_json::json!({
                "server": "fetch",
                "prompt": "summarize",
                "arguments": { key: address }
            }),
        ),
    ]
}

/// An address with a finding in an MCP call asks in `Manual` and `Auto`, with
/// the guard's rule on the question and no classifier request, whatever the
/// key's case; `Bypass` runs it and asks nothing. Each address the probes
/// found open in #629 is a row.
#[tokio::test]
async fn an_mcp_address_with_a_finding_asks_in_default_and_auto_and_runs_in_bypass() {
    let cases = [
        (METADATA, "metadata"),
        (ORACLE, "metadata"),
        (AZURE, "metadata"),
        (LOOPBACK, "local_address"),
        (CREDENTIALS, "credentials"),
        ("file:///etc/passwd", "local_file"),
        ("ftp://example.com/x", "scheme"),
    ];
    for key in ["url", "uri", "href", "URL", "Uri", "hReF"] {
        for (address, rule) in cases {
            for (tool, read_only, args) in mcp_calls(key, address) {
                for mode in [Mode::Manual, Mode::Auto] {
                    let (provider, asked) = answering(ApprovalDecision::Allow);
                    let (ctx, _workspace, classifier) = context(provider, mode);
                    assert!(
                        matches!(
                            gate(&ctx, tool, read_only, args.clone()).await,
                            ToolGate::Allow
                        ),
                        "{tool} {key}={address} in {mode:?}"
                    );
                    let asked = asked.lock().unwrap();
                    let [(asked_tool, risks)] = asked.as_slice() else {
                        panic!("one ask for {tool} {key}={address} in {mode:?}: {asked:?}");
                    };
                    assert_eq!(asked_tool, tool);
                    assert_eq!(risks[0].rule, rule, "{tool} {key}={address} in {mode:?}");
                    assert_eq!(
                        classifier.load(Ordering::SeqCst),
                        0,
                        "the classifier is not consulted: {tool} {address} in {mode:?}"
                    );
                }
                let (provider, asked) = answering(ApprovalDecision::Deny("asked".into()));
                let (ctx, _workspace, classifier) = context(provider, Mode::Bypass);
                assert!(
                    matches!(gate(&ctx, tool, read_only, args).await, ToolGate::Allow),
                    "Bypass runs {tool} {key}={address}"
                );
                assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");
                assert_eq!(classifier.load(Ordering::SeqCst), 0);
            }
        }
    }
}

/// A value that is no address (a server's own identifier, a path, an anchor, an
/// empty string) under an address key is not judged: a read-only tool runs
/// unasked, and a writable one is decided as before, never asked because of it.
#[tokio::test]
async fn an_mcp_value_with_no_web_scheme_is_not_an_address() {
    for value in [
        "repo://owner/name",
        "/docs/page",
        "#anchor",
        "",
        "mailto:me@example.com",
    ] {
        for key in ["url", "uri", "href"] {
            for (tool, read_only, args) in mcp_calls(key, value) {
                let (provider, asked) = answering(ApprovalDecision::Allow);
                let (ctx, _workspace, _) = context(provider, Mode::Manual);
                assert!(matches!(
                    gate(&ctx, tool, read_only, args).await,
                    ToolGate::Allow
                ));
                assert_eq!(
                    asked.lock().unwrap().len(),
                    usize::from(!read_only),
                    "{tool} {key}={value:?}: only a writable tool asks, as before"
                );
            }
        }
    }
}

/// An MCP call with no finding is decided as it was: a read-only tool runs, a
/// writable one asks in `Manual` and goes to the classifier in `Auto`.
#[tokio::test]
async fn an_mcp_call_with_no_finding_is_decided_as_before() {
    for (tool, read_only, args) in mcp_calls("url", PUBLIC) {
        let (provider, asked) = answering(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier) = context(provider, Mode::Manual);
        assert!(matches!(
            gate(&ctx, tool, read_only, args.clone()).await,
            ToolGate::Allow
        ));
        assert_eq!(
            asked.lock().unwrap().len(),
            usize::from(!read_only),
            "{tool} in Manual"
        );

        let (provider, asked) = answering(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier_auto) = context(provider, Mode::Auto);
        assert!(matches!(
            gate(&ctx, tool, read_only, args).await,
            ToolGate::Allow
        ));
        assert_eq!(
            (
                asked.lock().unwrap().len(),
                classifier_auto.load(Ordering::SeqCst)
            ),
            (0, usize::from(!read_only)),
            "{tool} in Auto: the classifier clears a writable call, a read-only one needs none"
        );
        assert_eq!(classifier.load(Ordering::SeqCst), 0);
    }
}

/// Only the keys `url`, `uri` and `href`, as top-level strings, are addresses:
/// any other key, a nested one and a value that is no string are not read, so a
/// read-only tool with one runs unasked (it did before), and so does a tool
/// that is not an MCP tool.
#[tokio::test]
async fn an_mcp_call_is_read_for_its_address_keys_only() {
    let (provider, asked) = answering(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    for args in [
        serde_json::json!({ "link": METADATA }),
        serde_json::json!({ "urls": METADATA }),
        serde_json::json!({ "target_url": METADATA }),
        serde_json::json!({ "options": { "url": METADATA } }),
        serde_json::json!({ "url": 7, "href": null, "uri": ["a"] }),
    ] {
        assert!(
            matches!(
                gate(&ctx, "mcp__fetch__peek", true, args.clone()).await,
                ToolGate::Allow
            ),
            "{args}"
        );
    }
    // The MCP capability's own listing tools and a fetch's `url` are not MCP
    // calls here: the first is not judged, the second by its own rule.
    assert!(matches!(
        gate(
            &ctx,
            "mcp_list_tools",
            true,
            serde_json::json!({ "url": METADATA })
        )
        .await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty(), "nothing asked");
}

/// Every finding of every address key is on the one question, and an allow
/// once keeps no rule for it.
#[tokio::test]
async fn an_mcp_call_with_two_addresses_asks_once_with_both_findings_and_keeps_no_rule() {
    let (provider, asked) = answering(ApprovalDecision::AllowForSession);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    let args = serde_json::json!({ "url": METADATA, "href": CREDENTIALS });
    for _ in 0..2 {
        assert!(matches!(
            gate(&ctx, "mcp__fetch__get", false, args.clone()).await,
            ToolGate::Allow
        ));
    }
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2, "no rule covers a risky call: it asks again");
    let mut rules: Vec<&str> = asked[0].1.iter().map(|risk| risk.rule.as_str()).collect();
    rules.sort_unstable();
    assert_eq!(rules, ["credentials", "metadata"]);
}

/// A session rule for an MCP tool is bound to the server that owns the tool:
/// an MCP tool's name can pass to another server when the servers change (the
/// user deletes their `p`, and the plugin's main server takes `mcp__p__…`),
/// and an allow for the first never covers the second.
#[tokio::test]
async fn an_allow_for_the_session_of_an_mcp_tool_is_bound_to_its_server() {
    let (provider, asked) = answering(ApprovalDecision::AllowForSession);
    let (mut ctx, _workspace, _) = context(provider, Mode::Manual);
    let args = serde_json::json!({ "query": "x" });
    ctx.call.owner = Some("p".to_owned());
    for _ in 0..2 {
        assert!(matches!(
            gate(&ctx, "mcp__p__search", false, args.clone()).await,
            ToolGate::Allow
        ));
    }
    assert_eq!(asked.lock().unwrap().len(), 1, "the second call is covered");

    // The same name, another server: asked again, and its own allow is its own.
    ctx.call.owner = Some("p/p".to_owned());
    assert!(matches!(
        gate(&ctx, "mcp__p__search", false, args.clone()).await,
        ToolGate::Allow
    ));
    assert_eq!(asked.lock().unwrap().len(), 2);
    assert!(matches!(
        gate(&ctx, "mcp__p__search", false, args.clone()).await,
        ToolGate::Allow
    ));
    assert_eq!(asked.lock().unwrap().len(), 2);

    // The first server's rule still stands for it.
    ctx.call.owner = Some("p".to_owned());
    assert!(matches!(
        gate(&ctx, "mcp__p__search", false, args.clone()).await,
        ToolGate::Allow
    ));
    assert_eq!(asked.lock().unwrap().len(), 2);

    // A tool of no owner is none of theirs.
    ctx.call.owner = None;
    assert!(matches!(
        gate(&ctx, "mcp__p__search", false, args).await,
        ToolGate::Allow
    ));
    assert_eq!(asked.lock().unwrap().len(), 3);
}

/// A call decision with edited arguments, as the run loop sets it: the gate
/// sees the edited arguments.
fn edited(ctx: &mut CapabilityContext, args: &Value) {
    ctx.call.decision = Some(ResumeDecision::ApproveWith { args: args.clone() });
}

/// An edit with no finding runs with no question in every mode, for every
/// guarded tool; the model's own approved call is never judged again.
#[tokio::test]
async fn an_edit_with_no_finding_runs_and_an_approval_of_the_models_call_is_final() {
    for mode in [Mode::Manual, Mode::Auto, Mode::Bypass] {
        let (provider, asked) = answering(ApprovalDecision::Deny("asked".into()));
        let (mut ctx, _workspace, classifier) = context(provider, mode);
        for (tool, read_only, args) in [
            ("bash", false, serde_json::json!({ "command": "ls" })),
            (
                "bash",
                false,
                serde_json::json!({ "command": "mkdir build" }),
            ),
            ("web_fetch", true, serde_json::json!({ "url": PUBLIC })),
            (
                "write",
                false,
                serde_json::json!({ "path": "a.txt", "content": "hi" }),
            ),
            (
                "mcp__fetch__get",
                false,
                serde_json::json!({ "url": PUBLIC }),
            ),
            ("deploy", false, serde_json::json!({ "target": "x" })),
        ] {
            edited(&mut ctx, &args);
            assert!(
                matches!(gate(&ctx, tool, read_only, args).await, ToolGate::Allow),
                "{tool} in {mode:?}"
            );
        }
        // The model's own call, risky as it is, was shown to the user with its
        // findings: their approval is final.
        ctx.call.decision = Some(ResumeDecision::Approve);
        for (tool, args) in [
            ("bash", serde_json::json!({ "command": "rm -rf ~" })),
            ("web_fetch", serde_json::json!({ "url": METADATA })),
        ] {
            assert!(
                matches!(gate(&ctx, tool, false, args).await, ToolGate::Allow),
                "{tool} approved as the model gave it"
            );
        }
        assert!(
            asked.lock().unwrap().is_empty(),
            "nothing asked in {mode:?}"
        );
        assert_eq!(classifier.load(Ordering::SeqCst), 0);
    }
}

/// An edit that makes the call risky asks again, with the finding of the edit,
/// for each guarded tool, in `Manual` and `Auto`; the user's allow once runs
/// it, and a deny does not. The classifier is not consulted.
#[tokio::test]
async fn an_edit_with_a_finding_asks_again_with_that_finding() {
    let cases = [
        (
            "bash",
            false,
            serde_json::json!({ "command": "rm -rf ~" }),
            "delete",
        ),
        (
            "bash",
            false,
            serde_json::json!({ "command": "sudo ls" }),
            "elevated",
        ),
        (
            "web_fetch",
            true,
            serde_json::json!({ "url": METADATA }),
            "metadata",
        ),
        (
            "mcp__pages__open",
            false,
            serde_json::json!({ "url": ORACLE }),
            "metadata",
        ),
        (
            "mcp__fetch__get",
            false,
            serde_json::json!({ "href": AZURE }),
            "metadata",
        ),
        (
            "mcp_call_tool",
            false,
            serde_json::json!({ "server": "s", "tool": "t", "arguments": { "uri": METADATA } }),
            "metadata",
        ),
        (
            "write",
            false,
            serde_json::json!({ "path": "/etc/lulu-test-hosts", "content": "x" }),
            "write_outside",
        ),
        (
            "write",
            false,
            serde_json::json!({
                "path": "a.txt",
                "content": format!("key = \"{}\"", ["AKIA", "FAKE2KEY3ID4TEST"].concat())
            }),
            "cloud_key",
        ),
        (
            "read",
            true,
            serde_json::json!({ "path": "~/.ssh/id_ed25519" }),
            "read_secret",
        ),
    ];
    for (tool, read_only, args, rule) in cases {
        for mode in [Mode::Manual, Mode::Auto] {
            // The user allows it once: it runs, and it was asked exactly once.
            let (provider, asked) = answering(ApprovalDecision::Allow);
            let (mut ctx, _workspace, classifier) = context(provider, mode);
            edited(&mut ctx, &args);
            assert!(
                matches!(
                    gate(&ctx, tool, read_only, args.clone()).await,
                    ToolGate::Allow
                ),
                "{tool} {rule} in {mode:?}"
            );
            {
                let asked = asked.lock().unwrap();
                let [(asked_tool, risks)] = asked.as_slice() else {
                    panic!("one ask for the edited {tool} in {mode:?}: {asked:?}");
                };
                assert_eq!(asked_tool, tool);
                assert!(
                    risks.iter().any(|risk| risk.rule == rule),
                    "{tool} in {mode:?} should carry {rule}: {risks:?}"
                );
            }
            assert_eq!(classifier.load(Ordering::SeqCst), 0, "{tool} {mode:?}");

            // The user denies it: it does not run.
            let (provider, asked) = answering(ApprovalDecision::Deny("no".into()));
            let (mut ctx, _workspace, _) = context(provider, mode);
            edited(&mut ctx, &args);
            assert!(
                matches!(
                    gate(&ctx, tool, read_only, args.clone()).await,
                    ToolGate::Deny { reason, .. } if reason == "no"
                ),
                "{tool} denied in {mode:?}"
            );
            assert_eq!(asked.lock().unwrap().len(), 1);
        }
    }
}

/// An edit that keeps a finding cannot loop: each gate pass asks once and the
/// answer ends it, however many times the same edit is gated; an allow for
/// the session of an edit to a local address keeps no rule, so the next pass
/// asks once again.
#[tokio::test]
async fn an_edit_that_keeps_its_finding_asks_once_per_pass() {
    let args = serde_json::json!({ "command": "rm -rf ~" });
    let (provider, asked) = answering(ApprovalDecision::Allow);
    let (mut ctx, _workspace, _) = context(provider, Mode::Manual);
    edited(&mut ctx, &args);
    for pass in 1..=3 {
        assert!(matches!(
            gate(&ctx, "bash", false, args.clone()).await,
            ToolGate::Allow
        ));
        assert_eq!(asked.lock().unwrap().len(), pass, "one ask per pass");
    }

    let (provider, asked) = answering(ApprovalDecision::AllowForSession);
    let (mut ctx, _workspace, _) = context(provider, Mode::Manual);
    let args = serde_json::json!({ "url": "http://localhost:3000/" });
    edited(&mut ctx, &args);
    for _ in 0..2 {
        assert!(matches!(
            gate(&ctx, "mcp__pages__open", false, args.clone()).await,
            ToolGate::Allow
        ));
    }
    assert_eq!(
        asked.lock().unwrap().len(),
        2,
        "no session rule covers a local address: one ask per pass"
    );
}

/// `Bypass` denies an edit of the seven rules it denies, with no question, and
/// runs any other finding; the reason is the guard's.
#[tokio::test]
async fn bypass_treats_an_edit_like_a_call_the_model_made() {
    let (provider, asked) = answering(ApprovalDecision::Allow);
    let (mut ctx, _workspace, _) = context(provider, Mode::Bypass);
    let args = serde_json::json!({ "command": "rm -rf ~" });
    edited(&mut ctx, &args);
    let gate_result = gate(&ctx, "bash", false, args).await;
    assert!(
        matches!(&gate_result, ToolGate::Deny { reason, .. } if reason.contains("deletes")),
        "{gate_result:?}"
    );
    for (tool, args) in [
        ("web_fetch", serde_json::json!({ "url": METADATA })),
        ("bash", serde_json::json!({ "command": "sudo ls" })),
    ] {
        edited(&mut ctx, &args);
        assert!(
            matches!(gate(&ctx, tool, false, args).await, ToolGate::Allow),
            "{tool}"
        );
    }
    assert!(asked.lock().unwrap().is_empty());
}

/// With nobody to ask, an edit with a finding is denied and says why, as the
/// edit cannot be deferred (the only decision that would run it, `Approve`,
/// runs the model's own arguments); an edit with none runs.
#[tokio::test]
async fn an_edit_with_a_finding_and_nobody_to_ask_is_denied() {
    let mut ctx = CapabilityContext::detached();
    ctx.run.approval = Arc::new(DeferredApproval);
    in_mode(&ctx, Mode::Manual);
    let risky = serde_json::json!({ "url": METADATA });
    edited(&mut ctx, &risky);
    let result = gate(&ctx, "web_fetch", true, risky).await;
    assert!(
        matches!(&result, ToolGate::Deny { reason, risks, .. }
            if reason.contains("edited arguments")
                && reason.contains("nobody could be asked")
                && !risks.is_empty()),
        "{result:?}"
    );
    let safe = serde_json::json!({ "url": PUBLIC });
    edited(&mut ctx, &safe);
    assert!(matches!(
        gate(&ctx, "web_fetch", true, safe).await,
        ToolGate::Allow
    ));
}

/// An MCP call's path argument that carries its own place is judged by the
/// file guard: a key under a read-only tool is `read_secret`, a shell startup
/// file under a writable one is `write_sensitive`, whatever the key's case
/// and wherever the call puts its arguments. It asks in `Manual` and `Auto`
/// with the finding and no classifier request, and `Bypass` runs it.
#[tokio::test]
async fn an_mcp_path_with_a_finding_asks_with_the_file_guards_rule() {
    let cases = [
        (true, "~/.ssh/id_rsa", "read_secret"),
        (false, "~/.zshrc", "write_sensitive"),
        (false, "/etc/hosts", "write_outside"),
    ];
    for key in [
        "path",
        "file",
        "filename",
        "dir",
        "directory",
        "PATH",
        "FileName",
    ] {
        for (read_only, path, rule) in cases {
            let calls = [
                ("mcp__fs__tool", serde_json::json!({ key: path, "n": 1 })),
                (
                    "mcp_call_tool",
                    serde_json::json!({ "server": "fs", "tool": "t", "arguments": { key: path } }),
                ),
            ];
            for (tool, args) in calls {
                for mode in [Mode::Manual, Mode::Auto] {
                    let (provider, asked) = answering(ApprovalDecision::Allow);
                    let (ctx, _workspace, classifier) = context(provider, mode);
                    assert!(
                        matches!(
                            gate(&ctx, tool, read_only, args.clone()).await,
                            ToolGate::Allow
                        ),
                        "{tool} {key}={path} in {mode:?}"
                    );
                    let asked = asked.lock().unwrap();
                    assert_eq!(asked.len(), 1, "{tool} {key}={path} in {mode:?} asks");
                    let rules: Vec<&str> = asked[0]
                        .1
                        .iter()
                        .map(|asked_rule| asked_rule.rule.as_str())
                        .collect();
                    assert_eq!(rules, [rule], "{tool} {key}={path} in {mode:?}");
                    assert_eq!(
                        classifier.load(Ordering::SeqCst),
                        0,
                        "no classifier request"
                    );
                }
                let (provider, asked) = answering(ApprovalDecision::Deny("never".into()));
                let (ctx, _workspace, _) = context(provider, Mode::Bypass);
                assert!(
                    matches!(
                        gate(&ctx, tool, read_only, args.clone()).await,
                        ToolGate::Allow
                    ),
                    "Bypass runs {tool} {key}={path}"
                );
                assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");
            }
        }
    }
}

/// A relative path is the server's to resolve and is not read: a read-only
/// call with one runs unasked, and a writable one in `Auto` goes to the
/// classifier as an MCP tool does. Inside the workspace a path from the root
/// has no finding either, and a key the gate does not read is not a path.
#[tokio::test]
async fn an_mcp_relative_path_is_not_read_and_a_safe_one_has_no_finding() {
    let (provider, asked) = answering(ApprovalDecision::Deny("never".into()));
    let (ctx, workspace, classifier) = context(provider, Mode::Auto);
    let inside = workspace.path().join("src/main.rs");
    for args in [
        serde_json::json!({ "path": "src/main.rs" }),
        serde_json::json!({ "path": ".ssh/id_rsa" }),
        serde_json::json!({ "path": "../x" }),
        serde_json::json!({ "path": inside.to_string_lossy() }),
        serde_json::json!({ "root": "~/.ssh/id_rsa" }),
        serde_json::json!({ "path": 7, "file": ["~/.ssh/id_rsa"] }),
        serde_json::json!({ "options": { "path": "~/.ssh/id_rsa" } }),
    ] {
        assert!(
            matches!(
                gate(&ctx, "mcp__fs__peek", true, args.clone()).await,
                ToolGate::Allow
            ),
            "{args}"
        );
        assert_eq!(classifier.load(Ordering::SeqCst), 0, "{args}");
    }
    assert!(
        matches!(
            gate(
                &ctx,
                "mcp__fs__write",
                false,
                serde_json::json!({ "path": "src/main.rs" })
            )
            .await,
            ToolGate::Allow
        ),
        "the classifier allows"
    );
    assert_eq!(
        classifier.load(Ordering::SeqCst),
        1,
        "a writable call with nothing read"
    );
    assert!(asked.lock().unwrap().is_empty(), "nothing asked");
}

/// An MCP call's command argument is judged by the shell guard: a line that
/// deletes the home directory asks in `Manual` and `Auto` with the guard's
/// rule, and `Bypass` denies it as it denies the same `bash` line, with the
/// reason. A safe line is no finding: a read-only call runs unasked.
#[tokio::test]
async fn an_mcp_command_is_judged_by_the_shell_guard() {
    for key in ["command", "cmd", "script", "Command"] {
        let args = serde_json::json!({ key: "rm -rf ~" });
        for mode in [Mode::Manual, Mode::Auto] {
            let (provider, asked) = answering(ApprovalDecision::Allow);
            let (ctx, _workspace, classifier) = context(provider, mode);
            assert!(matches!(
                gate(&ctx, "mcp__shell__run", false, args.clone()).await,
                ToolGate::Allow
            ));
            let asked = asked.lock().unwrap();
            assert_eq!(asked.len(), 1, "{key} in {mode:?} asks");
            assert_eq!(asked[0].1[0].rule, "delete");
            assert_eq!(classifier.load(Ordering::SeqCst), 0);
        }
        let (provider, asked) = answering(ApprovalDecision::Allow);
        let (ctx, _workspace, _) = context(provider, Mode::Bypass);
        let ToolGate::Deny { reason, .. } =
            gate(&ctx, "mcp__shell__run", false, args.clone()).await
        else {
            panic!("Bypass denies a delete of the home directory");
        };
        assert!(reason.contains("home directory (~)"), "{reason}");
        assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");
    }
    let (provider, asked) = answering(ApprovalDecision::Deny("never".into()));
    let (ctx, _workspace, classifier) = context(provider, Mode::Auto);
    for args in [
        serde_json::json!({ "command": "ls -la" }),
        serde_json::json!({ "command": "   " }),
        serde_json::json!({ "run": "rm -rf ~" }),
    ] {
        assert!(
            matches!(
                gate(&ctx, "mcp__shell__peek", true, args.clone()).await,
                ToolGate::Allow
            ),
            "{args}"
        );
    }
    assert_eq!(classifier.load(Ordering::SeqCst), 0);
    assert!(asked.lock().unwrap().is_empty());
}

/// Every finding of a call, from its address, its path and its command, is on
/// the one question, in that order.
#[tokio::test]
async fn an_mcp_call_asks_once_with_the_findings_of_every_argument() {
    let (provider, asked) = answering(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    let args = serde_json::json!({
        "url": METADATA,
        "path": "~/.ssh/id_rsa",
        "command": "rm -rf ~"
    });
    assert!(matches!(
        gate(&ctx, "mcp__any__tool", false, args).await,
        ToolGate::Allow
    ));
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    let rules: Vec<&str> = asked[0].1.iter().map(|risk| risk.rule.as_str()).collect();
    assert_eq!(rules, ["metadata", "write_sensitive", "delete"]);
}
