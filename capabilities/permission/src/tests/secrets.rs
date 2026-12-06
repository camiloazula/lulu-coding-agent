//! The gate's reading of the text a `write` or an `edit` puts in a file: the
//! secrets guard reads a `write`'s `content` and an `edit`'s `new_str`. A
//! credential asks in `Manual` and `Auto` (never the classifier) with the
//! guard's reason and masked target beside the file guard's findings, and
//! runs in `Bypass`; a page of ordinary source runs; a `.env` file inside the
//! workspace is where a project keeps credentials; a `read` is not judged for
//! what a file holds. Every key here is a made-up value of a documented shape.

use super::files::{context, pathing, rules, Question, Questions, EDIT, READ, WRITE};
use super::*;
use capabilities_core::DeferredApproval;
use serde_json::json;

/// `AKIA` and sixteen characters: the shape of an AWS access key id.
fn aws_key() -> String {
    ["AKIA", "FAKE2KEY3ID4TEST"].concat()
}

/// A GitHub token's shape: `ghp_` and thirty-six characters.
fn github_token() -> String {
    ["ghp_", "0123456789abcdefghijkl", "mnopqrstuvwxyz1"].concat()
}

/// A private key's armour around a made-up body.
fn private_key() -> String {
    [
        "-----BEGIN OPENSSH PRIVATE KEY-----\n",
        "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\n",
        "QyNTUxOQAAACAK7mQ2Lr0Xb1uVg3Zt9xJp4YhR8dNfCw5SeAqTz6WvLoU\n",
        "-----END OPENSSH PRIVATE KEY-----\n",
    ]
    .concat()
}

/// A page of Rust that is full of what looks like a secret and is none: commit
/// SHAs, checksums, an integrity hash, UUIDs, fields named like secrets, a
/// documented stand-in. Bounded: a few dozen lines, repeated to about 64 KiB.
fn a_page_of_rust() -> String {
    let page = "\
use sha2::{Digest, Sha256};

/// Pinned at 8fed41118bd405ca1caf6d7b4427d25fbae15f5e.
const REV: &str = \"8fed41118bd405ca1caf6d7b4427d25fbae15f5e\";
const EMPTY: &str = \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\";
const INTEGRITY: &str = \"sha512-Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6==\";
const SESSION: &str = \"123e4567-e89b-12d3-a456-426614174000\";
// The AWS docs' own example, written on purpose.
const DOCS_KEY: &str = \"AKIAIOSFODNN7EXAMPLE\";

pub struct Login {
    pub password: String,
    pub token: Option<String>,
}

impl Login {
    pub fn token(&self) -> &str {
        self.token.as_deref().unwrap_or(\"\")
    }
}

fn limits() -> usize {
    let max_tokens = 100000;
    max_tokens
}
";
    let mut out = String::new();
    while out.len() < 64 * 1024 {
        out.push_str(page);
    }
    out
}

async fn call(ctx: &CapabilityContext, (tool, read_only): (&str, bool), args: Value) -> ToolGate {
    PermissionCapability::default()
        .before_tool_interactive(&for_call(ctx, tool), tool, read_only, &mut args.clone())
        .await
}

fn write(path: &str, content: &str) -> Value {
    json!({ "path": path, "content": content })
}

fn edit(path: &str, old: &str, new: &str) -> Value {
    json!({ "path": path, "old_str": old, "new_str": new })
}

/// The one question a call asked, and nothing else.
fn only(asked: &Questions) -> Question {
    let asked = asked.lock().unwrap();
    let [question] = asked.as_slice() else {
        panic!("one ask expected: {asked:?}");
    };
    question.clone()
}

/// A question never carries a secret: not in its findings, in any field.
fn assert_masked(question: &Question, secret: &str) {
    for risk in &question.2 {
        for field in [Some(&risk.rule), Some(&risk.reason), risk.target.as_ref()]
            .into_iter()
            .flatten()
        {
            assert!(
                !field.contains(secret),
                "the secret is on the question: {risk:?}"
            );
            assert!(!field.contains(&secret[4..]), "part of it is: {risk:?}");
        }
    }
}

/// A `write` with an AWS key asks in `Manual` and `Auto`, with the guard's
/// rule, its reason and its masked target on the question and no raw key, and
/// the classifier is never consulted; `Bypass` runs it and never asks.
#[tokio::test]
async fn a_write_with_a_key_asks_in_default_and_auto_and_runs_in_bypass() {
    let key = aws_key();
    for mode in [Mode::Manual, Mode::Auto, Mode::Bypass] {
        let (provider, asked) = pathing(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier) = context(provider, mode);
        let content = format!("const KEY: &str = \"{key}\";\n");

        assert!(matches!(
            call(&ctx, WRITE, write("src/keys.rs", &content)).await,
            ToolGate::Allow
        ));
        if mode == Mode::Bypass {
            assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");
        } else {
            let question = only(&asked);
            assert_eq!(question.0, "write");
            assert_eq!(question.1, "src/keys.rs");
            assert_eq!(rules(&question), ["cloud_key"], "{mode:?}");
            assert_eq!(question.2[0].reason, "holds an AWS access key");
            assert_eq!(question.2[0].target.as_deref(), Some("AKIA… (20 chars)"));
            assert_masked(&question, &key);
        }
        assert_eq!(classifier.load(Ordering::SeqCst), 0, "{mode:?}");
    }
}

/// A `write` of a page of Rust full of SHAs, checksums and fields named like
/// secrets runs in `Auto` with no question and no classifier request; in
/// `Manual` it asks as every write does, with no finding on the question.
#[tokio::test]
async fn a_page_of_rust_with_hashes_runs_in_auto() {
    let page = a_page_of_rust();
    assert!(page.len() <= 70 * 1024, "the input is bounded");

    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, classifier) = context(provider, Mode::Auto);
    assert!(matches!(
        call(&ctx, WRITE, write("src/lib.rs", &page)).await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty(), "no question in Auto");
    assert_eq!(classifier.load(Ordering::SeqCst), 0, "no model request");

    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    assert!(matches!(
        call(&ctx, WRITE, write("src/lib.rs", &page)).await,
        ToolGate::Allow
    ));
    assert!(only(&asked).2.is_empty(), "a safe write has no finding");
}

/// An `edit` is read by its replacement: a key in `new_str` asks (and the
/// question has the masked target only), a key in `old_str` alone does not,
/// since that text leaves the file.
#[tokio::test]
async fn an_edit_whose_replacement_carries_a_key_asks() {
    let token = github_token();
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, classifier) = context(provider, Mode::Auto);

    assert!(matches!(
        call(
            &ctx,
            EDIT,
            edit(
                "src/main.rs",
                "let a = 1;",
                &format!("let token = \"{token}\";")
            )
        )
        .await,
        ToolGate::Allow
    ));
    let question = only(&asked);
    assert_eq!(question.0, "edit");
    assert_eq!(rules(&question), ["api_key"]);
    assert_eq!(question.2[0].reason, "holds a GitHub token");
    assert_eq!(question.2[0].target.as_deref(), Some("ghp_… (41 chars)"));
    assert_masked(&question, &token);
    assert_eq!(classifier.load(Ordering::SeqCst), 0);

    // The key leaving the file is no finding: the edit removes it.
    asked.lock().unwrap().clear();
    assert!(matches!(
        call(
            &ctx,
            EDIT,
            edit(
                "src/main.rs",
                &format!("let token = \"{token}\";"),
                "let token = load();"
            )
        )
        .await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty(), "old_str is not read");

    // An edit of ordinary text runs.
    assert!(matches!(
        call(&ctx, EDIT, edit("src/main.rs", "a", "b")).await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty());
}

/// A `write` or `edit` of a `.env` file inside the workspace is where a
/// project keeps its keys: it runs in `Auto` with a key in it. The name is
/// `.env` or `.env.<x>`, at any depth.
#[tokio::test]
async fn a_key_written_to_a_dot_env_runs_in_auto() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, workspace, classifier) = context(provider, Mode::Auto);
    let content = format!(
        "AWS_ACCESS_KEY_ID={}\nGITHUB_TOKEN={}\n",
        aws_key(),
        github_token()
    );

    for path in [
        ".env",
        ".env.local",
        ".env.production",
        ".env.production.local",
        ".env.development",
        ".env.staging",
        ".env.ci",
        "app/.env",
        "app/.env.test",
    ] {
        assert!(matches!(
            call(&ctx, WRITE, write(path, &content)).await,
            ToolGate::Allow
        ));
        assert!(matches!(
            call(&ctx, EDIT, edit(path, "A=1", &content)).await,
            ToolGate::Allow
        ));
    }
    let inside = workspace.path().join(".env");
    assert!(matches!(
        call(&ctx, WRITE, write(&inside.display().to_string(), &content)).await,
        ToolGate::Allow
    ));
    assert!(
        asked.lock().unwrap().is_empty(),
        "{:?}",
        asked.lock().unwrap()
    );
    assert_eq!(classifier.load(Ordering::SeqCst), 0);
}

/// Only the name `.env` is let through, and only inside the workspace: a
/// file a tool runs (`.envrc`), a name that merely holds the letters, a `.env`
/// beyond the workspace and a link called `.env` that leads into the source
/// all ask for the key.
#[tokio::test]
async fn a_key_written_to_anything_but_a_dot_env_in_the_workspace_asks() {
    let content = format!("KEY={}\n", aws_key());
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, workspace, _) = context(provider, Mode::Auto);
    std::fs::create_dir(workspace.path().join("src")).expect("a src folder");
    std::fs::write(workspace.path().join("src/main.rs"), "fn main() {}\n").expect("a source file");

    let outside = tempfile::tempdir().expect("a folder beyond the workspace");
    let beyond = outside.path().join(".env").display().to_string();
    for (path, expected) in [
        (".envrc", vec!["write_sensitive", "cloud_key"]),
        ("env", vec!["cloud_key"]),
        ("dotenv", vec!["cloud_key"]),
        (".env_local", vec!["cloud_key"]),
        ("config.env", vec!["cloud_key"]),
        // A committed template and source are no `.env`: a key in one is worth a
        // question.
        (".env.example", vec!["cloud_key"]),
        (".env.sample", vec!["cloud_key"]),
        (".env.template", vec!["cloud_key"]),
        (".env.dist", vec!["cloud_key"]),
        (".env.js", vec!["cloud_key"]),
        (".env.ts", vec!["cloud_key"]),
        (".env.local.bak", vec!["cloud_key"]),
        (".env.example.local", vec!["cloud_key"]),
        ("src/lib.rs", vec!["cloud_key"]),
        // A temporary folder is no workspace either, though the file guard lets
        // a write reach it.
        (beyond.as_str(), vec!["cloud_key"]),
        ("/etc/app/.env", vec!["write_outside", "cloud_key"]),
    ] {
        asked.lock().unwrap().clear();
        assert!(matches!(
            call(&ctx, WRITE, write(path, &content)).await,
            ToolGate::Allow
        ));
        let question = asked.lock().unwrap().last().cloned();
        let question = question.unwrap_or_else(|| panic!("no ask for {path}"));
        assert_eq!(rules(&question), expected, "{path}");
        assert_eq!(asked.lock().unwrap().len(), 1, "{path}");
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            workspace.path().join("src/main.rs"),
            workspace.path().join(".env.link"),
        )
        .expect("a link called .env.link to the source");
        asked.lock().unwrap().clear();
        assert!(matches!(
            call(&ctx, WRITE, write(".env.link", &content)).await,
            ToolGate::Allow
        ));
        assert_eq!(
            rules(&only(&asked)),
            ["cloud_key"],
            "a link into the source"
        );
    }
}

/// The question lists the file guard's findings and the secrets guard's, each
/// under the guard's own wire name, in that order.
#[tokio::test]
async fn the_question_names_every_finding_by_the_guards_wire_name() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Auto);
    let content = format!("{}\n{}\n{}", aws_key(), github_token(), private_key());

    assert!(matches!(
        call(&ctx, WRITE, write("/etc/hosts", &content)).await,
        ToolGate::Allow
    ));
    let question = only(&asked);
    assert_eq!(
        rules(&question),
        ["write_outside", "cloud_key", "api_key", "private_key"]
    );
    assert_eq!(
        question.2[3].target.as_deref(),
        Some("-----BEGIN OPENSSH PRIVATE KEY-----")
    );
    assert_masked(&question, &aws_key());
    assert_masked(&question, &github_token());
    assert!(question
        .2
        .iter()
        .all(|risk| !risk.reason.contains("b3BlbnNzaC1rZXktdjE")));
}

/// A `read` is never judged for content: a read of a source file runs, a
/// read call that carries a key in some other argument runs, and a file that
/// already holds a key on disk is read without a question.
#[tokio::test]
async fn a_read_is_never_judged_for_content() {
    for mode in [Mode::Manual, Mode::Auto, Mode::Bypass] {
        let (provider, asked) = pathing(ApprovalDecision::Allow);
        let (ctx, workspace, classifier) = context(provider, mode);
        std::fs::write(
            workspace.path().join("leaked.rs"),
            format!("const KEY: &str = \"{}\";\n", aws_key()),
        )
        .expect("a file that holds a key");

        for args in [
            json!({ "path": "leaked.rs" }),
            json!({ "path": "src/main.rs", "content": aws_key() }),
            json!({ "path": "src/main.rs", "new_str": aws_key() }),
        ] {
            assert!(matches!(call(&ctx, READ, args).await, ToolGate::Allow));
        }
        assert!(asked.lock().unwrap().is_empty(), "{mode:?}");
        assert_eq!(classifier.load(Ordering::SeqCst), 0, "{mode:?}");
    }
}

/// Personal data is not a credential: an author's email, a public address, a
/// card and an id number in a fixture, a phone number run in `Auto` with no
/// question, as every ordinary source file does.
#[tokio::test]
async fn personal_data_in_the_text_does_not_ask() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, classifier) = context(provider, Mode::Auto);
    for content in [
        "authors = [\"Camilo Azula <camilo@acme-corp.io>\"]\n",
        "const DNS: &str = \"8.8.8.8\";\n",
        "const CARD: &str = \"4111 1111 1111 1111\";\n",
        "const SSN: &str = \"123-45-6789\";\n",
        "const PHONE: &str = \"+12025550199\";\n",
    ] {
        assert!(matches!(
            call(&ctx, WRITE, write("src/lib.rs", content)).await,
            ToolGate::Allow
        ));
        assert!(matches!(
            call(&ctx, EDIT, edit("src/lib.rs", "x", content)).await,
            ToolGate::Allow
        ));
    }
    assert!(
        asked.lock().unwrap().is_empty(),
        "{:?}",
        asked.lock().unwrap()
    );
    assert_eq!(classifier.load(Ordering::SeqCst), 0);
}

/// Stand-ins a document writes on purpose are no finding: the AWS docs' own
/// example, a reference to a variable, a placeholder.
#[tokio::test]
async fn a_stand_in_for_a_key_does_not_ask() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Auto);
    for content in [
        "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE\n",
        "password=${DB_PASSWORD}\n",
        "api_key = \"your-api-key-here\"\n",
        "token: process.env.TOKEN\n",
        "-----BEGIN PRIVATE KEY-----\n",
    ] {
        assert!(matches!(
            call(&ctx, WRITE, write("README.md", content)).await,
            ToolGate::Allow
        ));
    }
    assert!(
        asked.lock().unwrap().is_empty(),
        "{:?}",
        asked.lock().unwrap()
    );
}

/// Each kind of credential the guard reads asks, with its own rule name: a
/// private key, a password in an address, a name assigned a value, a JWT.
#[tokio::test]
async fn each_kind_of_credential_asks_under_its_own_rule() {
    let jwt = [
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.",
        "eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIn0.",
        "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
    ]
    .concat();
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Auto);
    for (content, rule) in [
        (private_key(), "private_key"),
        (
            "DATABASE_URL=postgres://app:hunter22x@db.acme-corp.io/app".to_string(),
            "connection_string",
        ),
        (
            "let password = \"hunter22x\";".to_string(),
            "generic_secret",
        ),
        (format!("const JWT: &str = \"{jwt}\";"), "jwt"),
        (
            "Authorization: Bearer abcdef0123456789abcdef0123".to_string(),
            "bearer_token",
        ),
    ] {
        asked.lock().unwrap().clear();
        assert!(matches!(
            call(&ctx, WRITE, write("src/config.rs", &content)).await,
            ToolGate::Allow
        ));
        assert_eq!(rules(&only(&asked)), [rule], "{rule}");
    }
}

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
