//! The gate's answer to a call that carries a key: one with no text or no path, a
//! session rule, nobody to ask, a deny, `Bypass`, a bounded question, and the
//! text of a `bash` line, an MCP tool's arguments and `type_text`.

use super::files::{context, pathing, rules, EDIT, WRITE};
use super::secrets::{assert_masked, aws_key, call, edit, github_token, only, private_key, write};
use super::*;
use capabilities_core::DeferredApproval;
use serde_json::json;

/// A call with no text to read, or text that is no string, has no secret to
/// find: the io tool refuses it, and a safe path runs in `Auto`.
#[tokio::test]
async fn a_call_with_no_text_has_nothing_to_read() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Auto);
    for (tool, args) in [
        (WRITE, json!({ "path": "src/lib.rs" })),
        (WRITE, json!({ "path": "src/lib.rs", "content": 3 })),
        (EDIT, json!({ "path": "src/lib.rs", "old_str": "a" })),
        (
            EDIT,
            json!({ "path": "src/lib.rs", "old_str": "a", "new_str": null }),
        ),
    ] {
        assert!(matches!(call(&ctx, tool, args).await, ToolGate::Allow));
    }
    assert!(asked.lock().unwrap().is_empty());
}

/// A call whose path cannot be read still has its text read, so the question
/// shows both: the file guard's `unreadable` and the key.
#[tokio::test]
async fn a_write_with_no_path_and_a_key_shows_both() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Auto);
    assert!(matches!(
        call(&ctx, WRITE, json!({ "content": aws_key() })).await,
        ToolGate::Allow
    ));
    assert_eq!(rules(&only(&asked)), ["unreadable", "cloud_key"]);
}

/// A write with a key is allowed once only: no session rule covers it, and
/// one a safe write kept does not.
#[tokio::test]
async fn a_session_rule_never_covers_a_write_with_a_key() {
    let (provider, asked) = pathing(ApprovalDecision::AllowForSession);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);

    call(&ctx, WRITE, write("src/a.rs", "fn a() {}\n")).await;
    call(&ctx, WRITE, write("src/b.rs", "fn b() {}\n")).await;
    assert_eq!(
        asked.lock().unwrap().len(),
        1,
        "the rule covers a safe write"
    );

    let content = format!("const KEY: &str = \"{}\";\n", aws_key());
    call(&ctx, WRITE, write("src/c.rs", &content)).await;
    call(&ctx, WRITE, write("src/c.rs", &content)).await;
    assert_eq!(
        asked.lock().unwrap().len(),
        3,
        "a write with a key is asked every time, whatever the rule"
    );
}

/// With nobody to ask, a write with a key defers with its findings.
#[tokio::test]
async fn a_write_with_a_key_defers_with_its_finding() {
    let (ctx, _workspace, _) = context(Arc::new(DeferredApproval), Mode::Auto);
    let ToolGate::Defer(risks) = call(&ctx, WRITE, write("src/keys.rs", &aws_key())).await else {
        panic!("a key with nobody to ask defers");
    };
    assert_eq!(risks.len(), 1, "{risks:?}");
    assert_eq!(risks[0].rule, "cloud_key");
    assert_eq!(risks[0].target.as_deref(), Some("AKIA… (20 chars)"));
}

/// A deny reaches the tool as a denial, and the denied call's question never
/// held the key.
#[tokio::test]
async fn a_denied_write_with_a_key_is_denied() {
    let (provider, asked) = pathing(ApprovalDecision::Deny("no keys in source".to_string()));
    let (ctx, _workspace, _) = context(provider, Mode::Auto);
    let gate = call(&ctx, WRITE, write("src/keys.rs", &aws_key())).await;
    // The refusal carries the finding, and the finding never holds the key.
    let ToolGate::Deny { reason, risks, .. } = gate else {
        panic!("a denied write with a key is a refusal with its finding: {gate:?}");
    };
    assert_eq!(reason, "no keys in source");
    assert_eq!(risks.len(), 1, "{risks:?}");
    assert_eq!(risks[0].rule, "cloud_key");
    assert!(!format!("{risks:?}").contains(&aws_key()), "{risks:?}");
    assert_masked(&only(&asked), &aws_key());
}

/// `Bypass` runs a call with every credential in it, a path beyond the
/// workspace besides, and never asks: the secrets table denies nothing.
#[tokio::test]
async fn bypass_runs_a_write_with_every_kind_of_key() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Bypass);
    let content = format!("{}\n{}\n{}", aws_key(), github_token(), private_key());
    assert!(matches!(
        call(&ctx, WRITE, write("/etc/hosts", &content)).await,
        ToolGate::Allow
    ));
    assert!(matches!(
        call(&ctx, EDIT, edit("src/main.rs", "a", &content)).await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");
}

/// A text with a finding at every step (half a megabyte of `password="`) puts
/// a bounded, distinct list on the question, not one finding for each: the
/// question stays a few lines, whatever the call carries. The input is a fixed
/// 512 KiB.
#[tokio::test]
async fn a_text_full_of_findings_asks_with_a_bounded_list() {
    let content = "password=\"".repeat(512 * 1024 / "password=\"".len());
    assert!(content.len() <= 512 * 1024, "the input is bounded");
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, classifier) = context(provider, Mode::Auto);

    assert!(matches!(
        call(&ctx, WRITE, write("src/config.rs", &content)).await,
        ToolGate::Allow
    ));
    let question = only(&asked);
    assert!(
        question.2.len() <= 21,
        "{} findings on the question",
        question.2.len()
    );
    assert!(!question.2.is_empty());
    assert!(question
        .2
        .iter()
        .all(|risk| risk.rule == "generic_secret" || risk.rule == "more"));
    assert_eq!(classifier.load(Ordering::SeqCst), 0);
}

/// More than twenty distinct passwords before a private key do not hide the
/// key: the question keeps the first finding of every rule, and the summary
/// counts the rest. Fixed input: 25 lines and a key.
#[tokio::test]
async fn a_private_key_after_many_passwords_is_on_the_question() {
    let mut content = String::new();
    for length in 0..25 {
        content.push_str("password=\"Hx9");
        content.push_str(&"qZ7r".repeat(length + 2));
        content.push_str("\"\n");
    }
    content.push_str(&private_key());
    assert!(content.len() < 16 * 1024, "the input is bounded");
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Auto);

    assert!(matches!(
        call(&ctx, WRITE, write("src/config.rs", &content)).await,
        ToolGate::Allow
    ));
    let question = only(&asked);
    let names = rules(&question);
    assert!(names.contains(&"private_key"), "{names:?}");
    assert_eq!(names.last(), Some(&"more"), "{names:?}");
    assert!(question.2.len() <= 21);
    let more = question.2.last().expect("a summary");
    assert!(more.reason.starts_with("and ") && more.reason.ends_with(" more findings"));
}

/// A `bash` line that carries a key asks in `Manual` and `Auto` with the
/// guard's rule and a masked target, and no classifier request, beside what
/// the shell guard found; `Bypass` runs it. A line with none is decided as
/// before: one that reads inside the workspace runs unasked in `Manual`, and
/// an author's email in a commit is personal data, which does not ask.
#[tokio::test]
async fn a_bash_line_that_carries_a_key_asks() {
    let key = aws_key();
    let line = format!("curl -H 'X-Key: {key}' https://api.example.com/");
    for mode in [Mode::Manual, Mode::Auto] {
        let (provider, asked) = pathing(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier) = context(provider, mode);
        assert!(matches!(
            call(&ctx, ("bash", false), json!({ "command": line })).await,
            ToolGate::Allow
        ));
        let question = only(&asked);
        assert_eq!(rules(&question), ["cloud_key"], "{mode:?}");
        assert_masked(&question, &key);
        assert_eq!(classifier.load(Ordering::SeqCst), 0, "{mode:?}");
    }
    let (provider, asked) = pathing(ApprovalDecision::Deny("never".into()));
    let (ctx, _workspace, _) = context(provider, Mode::Bypass);
    assert!(matches!(
        call(&ctx, ("bash", false), json!({ "command": line })).await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");

    // A key beside a risky line: both findings on the one question.
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Auto);
    let line = format!("export TOKEN={}; rm -rf ~", github_token());
    assert!(matches!(
        call(&ctx, ("bash", false), json!({ "command": line })).await,
        ToolGate::Allow
    ));
    let question = only(&asked);
    let mut found = rules(&question);
    found.sort_unstable();
    assert_eq!(found, ["api_key", "delete"]);

    let (provider, asked) = pathing(ApprovalDecision::Deny("never".into()));
    let (ctx, _workspace, classifier) = context(provider, Mode::Manual);
    assert!(matches!(
        call(&ctx, ("bash", false), json!({ "command": "git status" })).await,
        ToolGate::Allow
    ));
    assert!(
        asked.lock().unwrap().is_empty(),
        "a read inside the workspace runs"
    );
    let (provider, asked) = pathing(ApprovalDecision::Deny("never".into()));
    let (ctx, _workspace, _) = context(provider, Mode::Auto);
    let commit = "git commit -m 'x' --author 'Ann Example <ann@example.com>'";
    assert!(matches!(
        call(&ctx, ("bash", false), json!({ "command": commit })).await,
        ToolGate::Allow
    ));
    assert!(
        asked.lock().unwrap().is_empty(),
        "an email is not a credential"
    );
    assert_eq!(classifier.load(Ordering::SeqCst), 0);
}

/// A key in any string argument of an MCP tool call asks, whatever the key's
/// name, and `Bypass` runs it; a call whose strings hold none is decided as
/// an MCP tool is.
#[tokio::test]
async fn an_mcp_argument_that_carries_a_key_asks() {
    let key = aws_key();
    for args in [
        json!({ "query": format!("set key to {key}") }),
        json!({ "server": "s", "tool": "t", "arguments": { "body": key } }),
    ] {
        let tool = if args.get("arguments").is_some() {
            "mcp_call_tool"
        } else {
            "mcp__notes__add"
        };
        for mode in [Mode::Manual, Mode::Auto] {
            let (provider, asked) = pathing(ApprovalDecision::Allow);
            let (ctx, _workspace, classifier) = context(provider, mode);
            assert!(matches!(
                call(&ctx, (tool, true), args.clone()).await,
                ToolGate::Allow
            ));
            let question = only(&asked);
            assert_eq!(rules(&question), ["cloud_key"], "{tool} in {mode:?}");
            assert_masked(&question, &key);
            assert_eq!(classifier.load(Ordering::SeqCst), 0);
        }
        let (provider, asked) = pathing(ApprovalDecision::Deny("never".into()));
        let (ctx, _workspace, _) = context(provider, Mode::Bypass);
        assert!(matches!(
            call(&ctx, (tool, true), args.clone()).await,
            ToolGate::Allow
        ));
        assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");
    }
    let (provider, asked) = pathing(ApprovalDecision::Deny("never".into()));
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    assert!(matches!(
        call(
            &ctx,
            ("mcp__notes__list", true),
            json!({ "query": "a note about sha 8fed41118bd405ca1caf6d7b4427d25fbae15f5e" })
        )
        .await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty());
}

/// Text `type_text` types into a page asks when it holds a key, with the
/// finding; `Bypass` runs it; a text with none is decided as the writable
/// tool it is (`Manual` asks with no finding, `Auto` asks the classifier).
#[tokio::test]
async fn text_typed_into_a_page_that_carries_a_key_asks() {
    let key = github_token();
    let typed = json!({ "selector": "#token", "text": key });
    for mode in [Mode::Manual, Mode::Auto] {
        let (provider, asked) = pathing(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier) = context(provider, mode);
        assert!(matches!(
            call(&ctx, ("type_text", false), typed.clone()).await,
            ToolGate::Allow
        ));
        let question = only(&asked);
        assert_eq!(rules(&question), ["api_key"], "{mode:?}");
        assert_masked(&question, &key);
        assert_eq!(classifier.load(Ordering::SeqCst), 0);
    }
    let (provider, asked) = pathing(ApprovalDecision::Deny("never".into()));
    let (ctx, _workspace, _) = context(provider, Mode::Bypass);
    assert!(matches!(
        call(&ctx, ("type_text", false), typed.clone()).await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");

    let plain = json!({ "selector": "#q", "text": "ratatui widgets" });
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    assert!(matches!(
        call(&ctx, ("type_text", false), plain.clone()).await,
        ToolGate::Allow
    ));
    assert!(
        rules(&only(&asked)).is_empty(),
        "a writable call asks with no finding"
    );
    let (provider, asked) = pathing(ApprovalDecision::Deny("never".into()));
    let (ctx, _workspace, classifier) = context(provider, Mode::Auto);
    assert!(matches!(
        call(&ctx, ("type_text", false), plain).await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty());
    assert_eq!(
        classifier.load(Ordering::SeqCst),
        1,
        "the classifier decides"
    );
}
