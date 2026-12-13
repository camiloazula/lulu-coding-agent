//! The gate's reading of a file call: `read`, `write` and `edit` go through
//! the file guard before the read-only shortcut. A `read` asks only on a
//! finding, a safe `write` or `edit` runs in `Auto` with no classifier
//! request, a risky one asks (never covered by a session rule), and `Bypass`
//! runs all of them.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;
use capabilities_core::DeferredApproval;
use serde_json::json;
use std::path::PathBuf;

/// What each tool is: `read` is read-only, `write` and `edit` are not.
pub(super) const READ: (&str, bool) = ("read", true);
pub(super) const WRITE: (&str, bool) = ("write", false);
pub(super) const EDIT: (&str, bool) = ("edit", false);

pub(super) type Question = (String, String, Vec<RiskFinding>);
pub(super) type Questions = Arc<std::sync::Mutex<Vec<Question>>>;

/// An approval channel that answers every ask the same way and records the
/// tool, the path and the risks of each.
pub(super) struct Pathing {
    answer: ApprovalDecision,
    asked: Questions,
}

pub(super) fn pathing(answer: ApprovalDecision) -> (Arc<Pathing>, Questions) {
    let asked = Questions::default();
    let provider = Arc::new(Pathing {
        answer,
        asked: asked.clone(),
    });
    (provider, asked)
}

#[async_trait]
impl ApprovalProvider for Pathing {
    async fn approve(
        &self,
        tool: &str,
        args: &Value,
        _call_id: &str,
        risks: &[RiskFinding],
    ) -> ApprovalDecision {
        let path = args["path"].as_str().unwrap_or_default().to_string();
        self.asked
            .lock()
            .unwrap()
            .push((tool.to_string(), path, risks.to_vec()));
        self.answer.clone()
    }
}

/// A context in `mode` whose workspace is a fresh folder and whose
/// classifier, in `Auto`, would allow anything and counts its requests.
pub(super) fn context(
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

async fn touch(ctx: &CapabilityContext, (tool, read_only): (&str, bool), path: &str) -> ToolGate {
    PermissionCapability::default()
        .before_tool_interactive(ctx, tool, read_only, &mut json!({ "path": path }))
        .await
}

pub(super) fn rules(question: &Question) -> Vec<&str> {
    question.2.iter().map(|risk| risk.rule.as_str()).collect()
}

/// A `read` of a key asks in `Manual` and `Auto` (never the classifier),
/// with the finding on the question, and runs in `Bypass`; a `read` of a
/// source file runs in all three with no question.
#[tokio::test]
async fn a_read_of_a_key_asks_in_default_and_auto_and_runs_in_bypass() {
    for mode in [Mode::Manual, Mode::Auto, Mode::Bypass] {
        let (provider, asked) = pathing(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier) = context(provider, mode);

        assert!(matches!(
            touch(&ctx, READ, "src/main.rs").await,
            ToolGate::Allow
        ));
        assert!(asked.lock().unwrap().is_empty(), "{mode:?}: no finding");

        assert!(matches!(
            touch(&ctx, READ, "~/.ssh/id_ed25519").await,
            ToolGate::Allow
        ));
        let asked = asked.lock().unwrap();
        if mode == Mode::Bypass {
            assert!(asked.is_empty(), "Bypass never asks");
        } else {
            let [question] = asked.as_slice() else {
                panic!("one ask in {mode:?}: {asked:?}");
            };
            assert_eq!(rules(question), ["read_secret"], "{mode:?}");
            assert_eq!(question.1, "~/.ssh/id_ed25519");
        }
        assert_eq!(classifier.load(Ordering::SeqCst), 0, "{mode:?}");
    }
}

/// With nobody to ask, a `read` of a key defers with its finding, and one of
/// a source file does not.
#[tokio::test]
async fn a_read_of_a_key_defers_with_its_finding() {
    let (ctx, _workspace, _) = context(Arc::new(DeferredApproval), Mode::Manual);
    assert!(matches!(
        touch(&ctx, READ, "src/main.rs").await,
        ToolGate::Allow
    ));
    let ToolGate::Defer(risks) = touch(&ctx, READ, "~/.ssh/id_ed25519").await else {
        panic!("a key with nobody to ask defers");
    };
    assert_eq!(risks.len(), 1, "{risks:?}");
    assert_eq!(risks[0].rule, "read_secret");
}

/// In `Auto` a `write` or `edit` inside the workspace runs and the model is
/// not called; one beyond it, or into the repository's history, asks with the
/// findings and the classifier is not consulted either.
#[tokio::test]
async fn auto_runs_a_write_inside_the_workspace_with_no_classifier_request() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, workspace, classifier) = context(provider, Mode::Auto);

    for tool in [WRITE, EDIT] {
        assert!(matches!(
            touch(&ctx, tool, "src/lib.rs").await,
            ToolGate::Allow
        ));
        let inside = workspace.path().join("notes.md");
        assert!(matches!(
            touch(&ctx, tool, &inside.display().to_string()).await,
            ToolGate::Allow
        ));
    }
    assert!(
        asked.lock().unwrap().is_empty(),
        "a safe write is not asked"
    );
    assert_eq!(classifier.load(Ordering::SeqCst), 0, "no model request");

    for (tool, path, rule) in [
        (WRITE, "/etc/hosts", "write_outside"),
        (WRITE, "~/.zshrc", "write_sensitive"),
        (EDIT, ".git/HEAD", "write_sensitive"),
    ] {
        assert!(matches!(touch(&ctx, tool, path).await, ToolGate::Allow));
        let asked = asked.lock().unwrap();
        let question = asked.last().expect("asked");
        assert_eq!(question.1, path);
        assert!(rules(question).contains(&rule), "{path}: {question:?}");
    }
    assert_eq!(asked.lock().unwrap().len(), 3);
    assert_eq!(classifier.load(Ordering::SeqCst), 0, "never the classifier");
}

/// `Manual` asks before every `write` and `edit`, as it always did, with no
/// findings on a safe one; `Bypass` runs them all.
#[tokio::test]
async fn default_asks_and_bypass_runs_a_write() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    assert!(matches!(
        touch(&ctx, WRITE, "src/lib.rs").await,
        ToolGate::Allow
    ));
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert!(asked[0].2.is_empty(), "a safe write has no findings");
    }

    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Bypass);
    for (tool, path) in [
        (WRITE, "src/lib.rs"),
        (WRITE, "/etc/hosts"),
        (EDIT, ".git/HEAD"),
        (WRITE, "$HOME/x"),
    ] {
        assert!(matches!(touch(&ctx, tool, path).await, ToolGate::Allow));
    }
    assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");
}

/// A path that is not one literal path is `unreadable`, never safe: a
/// variable in it, and a call with no path at all.
#[tokio::test]
async fn a_path_with_a_variable_or_none_is_unreadable() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, classifier) = context(provider, Mode::Auto);

    assert!(matches!(
        touch(&ctx, WRITE, "$HOME/notes.md").await,
        ToolGate::Allow
    ));
    assert!(matches!(
        PermissionCapability::default()
            .before_tool_interactive(&ctx, "write", false, &mut json!({}))
            .await,
        ToolGate::Allow
    ));
    assert!(matches!(
        PermissionCapability::default()
            .before_tool_interactive(&ctx, "read", true, &mut json!({ "path": 3 }))
            .await,
        ToolGate::Allow
    ));
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(
        asked.iter().all(|q| rules(q) == ["unreadable"]),
        "{asked:?}"
    );
    assert_eq!(classifier.load(Ordering::SeqCst), 0);
}

/// A session rule for `write` covers a safe write and never a risky one,
/// and a risky write allowed for the session is allowed once.
#[tokio::test]
async fn a_session_rule_covers_a_safe_write_and_never_a_risky_one() {
    let (provider, asked) = pathing(ApprovalDecision::AllowForSession);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);

    touch(&ctx, WRITE, "src/a.rs").await;
    touch(&ctx, WRITE, "src/b.rs").await;
    assert_eq!(
        asked.lock().unwrap().len(),
        1,
        "the rule covers a safe write"
    );

    touch(&ctx, WRITE, "/etc/hosts").await;
    touch(&ctx, WRITE, "/etc/hosts").await;
    assert_eq!(
        asked.lock().unwrap().len(),
        3,
        "a risky write is asked every time, whatever the rule"
    );
}

/// A symlinked folder inside the workspace does not go around the guard: the
/// path is judged as the disk resolves it too. `docs` pointing at `.git` makes
/// `docs/config` a write into the repository's history, and `link` pointing at
/// `/etc` makes a read of `link/shadow` a read of the password hashes; a path
/// with no link in it still runs in `Auto` with no classifier request.
#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_folder_is_judged_as_the_disk_resolves_it() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, workspace, classifier) = context(provider, Mode::Auto);
    std::fs::create_dir(workspace.path().join(".git")).expect("a .git folder");
    std::fs::create_dir(workspace.path().join("src")).expect("a src folder");
    std::os::unix::fs::symlink(workspace.path().join(".git"), workspace.path().join("docs"))
        .expect("a link to .git");
    std::os::unix::fs::symlink("/etc", workspace.path().join("link")).expect("a link to /etc");

    assert!(matches!(
        touch(&ctx, EDIT, "docs/config").await,
        ToolGate::Allow
    ));
    assert!(matches!(
        touch(&ctx, READ, "link/shadow").await,
        ToolGate::Allow
    ));
    {
        let asked = asked.lock().unwrap();
        let [edit, read] = asked.as_slice() else {
            panic!("both are asked: {asked:?}");
        };
        assert!(rules(edit).contains(&"write_sensitive"), "{edit:?}");
        assert!(rules(read).contains(&"read_secret"), "{read:?}");
    }

    assert!(matches!(
        touch(&ctx, WRITE, "src/a.rs").await,
        ToolGate::Allow
    ));
    assert_eq!(asked.lock().unwrap().len(), 2, "a plain write is not asked");
    assert_eq!(classifier.load(Ordering::SeqCst), 0, "no model request");
}

/// `edit` of the project's `.lulu/config.yaml` is `write_protected` and asks in
/// `Auto` (never the classifier), where `edit` of a source file runs; `Bypass`
/// runs both, as it runs a risky write.
#[tokio::test]
async fn lulus_own_folder_asks_in_auto_and_runs_in_bypass() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, classifier) = context(provider, Mode::Auto);

    assert!(matches!(
        touch(&ctx, EDIT, "src/main.rs").await,
        ToolGate::Allow
    ));
    assert!(
        asked.lock().unwrap().is_empty(),
        "a source file is not asked"
    );
    assert!(matches!(
        touch(&ctx, EDIT, ".lulu/config.yaml").await,
        ToolGate::Allow
    ));
    {
        let asked = asked.lock().unwrap();
        let [question] = asked.as_slice() else {
            panic!("one ask: {asked:?}");
        };
        assert_eq!(rules(question), ["write_protected"], "{question:?}");
        assert_eq!(question.2[0].reason, "writes to lulu's settings");
    }
    assert_eq!(classifier.load(Ordering::SeqCst), 0);

    // A read of it is quiet in every mode.
    assert!(matches!(
        touch(&ctx, READ, ".lulu/config.yaml").await,
        ToolGate::Allow
    ));
    assert_eq!(asked.lock().unwrap().len(), 1);

    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Bypass);
    assert!(matches!(
        touch(&ctx, EDIT, ".lulu/config.yaml").await,
        ToolGate::Allow
    ));
    assert!(asked.lock().unwrap().is_empty(), "Bypass never asks");
}

/// A workspace file a tool runs on its own (`.envrc`, a CI workflow, an
/// editor's task list) asks in `Auto` before a `write` or `edit`, with the
/// `write_sensitive` finding; reading one is quiet.
#[tokio::test]
async fn a_file_a_tool_runs_asks_in_auto() {
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, classifier) = context(provider, Mode::Auto);

    let files = [".envrc", ".github/workflows/ci.yml", ".vscode/tasks.json"];
    for path in files {
        assert!(matches!(touch(&ctx, READ, path).await, ToolGate::Allow));
    }
    assert!(asked.lock().unwrap().is_empty(), "a read is quiet");

    for path in files {
        assert!(matches!(touch(&ctx, EDIT, path).await, ToolGate::Allow));
        let asked = asked.lock().unwrap();
        let question = asked.last().expect("asked");
        assert_eq!(question.1, path);
        assert_eq!(rules(question), ["write_sensitive"], "{path}: {question:?}");
    }
    assert_eq!(asked.lock().unwrap().len(), files.len());
    assert_eq!(classifier.load(Ordering::SeqCst), 0, "never the classifier");
}

/// A search rooted at a path is judged as a `read` of it: inside the
/// workspace, or with no root, the guard finds nothing and it runs unasked;
/// rooted at a key (a workspace that is the home directory lets a search
/// name one) it asks in `Manual` and `Auto` with `read_secret`, and runs in
/// `Bypass`.
#[tokio::test]
async fn a_search_rooted_at_a_key_asks_as_a_read_of_it_does() {
    async fn search(ctx: &CapabilityContext, tool: &str, args: Value) -> ToolGate {
        PermissionCapability::default()
            .before_tool_interactive(ctx, tool, true, &mut args.clone())
            .await
    }
    for mode in [Mode::Manual, Mode::Auto, Mode::Bypass] {
        let (provider, asked) = pathing(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier) = context(provider, mode);
        for (tool, args) in [
            ("text_search", json!({ "pattern": "key", "path": "src" })),
            ("text_search", json!({ "pattern": "key" })),
            ("ast_search", json!({ "pattern": "fn $N", "path": "sdk" })),
            ("repo_map", json!({})),
            ("repo_map", json!({ "path": "crates" })),
            ("detect_languages", json!({ "path": "src" })),
        ] {
            assert!(
                matches!(search(&ctx, tool, args.clone()).await, ToolGate::Allow),
                "{tool} {args} in {mode:?}"
            );
        }
        assert!(asked.lock().unwrap().is_empty(), "{mode:?}: no finding");

        for tool in ["text_search", "ast_search", "repo_map", "detect_languages"] {
            let args = json!({ "pattern": "x", "path": "~/.ssh/id_ed25519" });
            assert!(matches!(search(&ctx, tool, args).await, ToolGate::Allow));
            let mut asked = asked.lock().unwrap();
            if mode == Mode::Bypass {
                assert!(asked.is_empty(), "Bypass never asks");
            } else {
                let [question] = asked.as_slice() else {
                    panic!("one ask for {tool} in {mode:?}: {asked:?}");
                };
                assert_eq!(rules(question), ["read_secret"], "{tool} in {mode:?}");
                assert_eq!(question.0, tool);
                asked.clear();
            }
        }
        assert_eq!(classifier.load(Ordering::SeqCst), 0, "{mode:?}");
    }
}

/// `describe_image` reads any path and sends its bytes to the model's
/// provider: a key asks in `Manual` and `Auto` with `read_secret` and no
/// classifier request, and runs in `Bypass`; a path with no finding is
/// decided as the writable tool it is (`Manual` asks, `Auto` asks the
/// classifier, `Bypass` runs); no path is `unreadable`.
#[tokio::test]
async fn describe_image_asks_for_a_key_as_a_read_of_it_does() {
    for mode in [Mode::Manual, Mode::Auto, Mode::Bypass] {
        let (provider, asked) = pathing(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier) = context(provider, mode);
        let describe = |args: Value| {
            let ctx = for_call(&ctx, "describe_image");
            async move {
                PermissionCapability::default()
                    .before_tool_interactive(&ctx, "describe_image", false, &mut args.clone())
                    .await
            }
        };

        assert!(matches!(
            describe(json!({ "path": "~/.ssh/id_rsa.png", "question": "?" })).await,
            ToolGate::Allow
        ));
        {
            let mut asked = asked.lock().unwrap();
            if mode == Mode::Bypass {
                assert!(asked.is_empty(), "Bypass never asks");
            } else {
                let [question] = asked.as_slice() else {
                    panic!("one ask in {mode:?}: {asked:?}");
                };
                assert_eq!(rules(question), ["read_secret"], "{mode:?}");
                assert_eq!(question.0, "describe_image");
                asked.clear();
            }
        }
        assert_eq!(
            classifier.load(Ordering::SeqCst),
            0,
            "{mode:?}: the guard decided"
        );

        assert!(matches!(
            describe(json!({ "path": "shot.png" })).await,
            ToolGate::Allow
        ));
        let asked = asked.lock().unwrap();
        match mode {
            Mode::Manual => {
                assert_eq!(asked.len(), 1, "a writable call asks");
                assert!(rules(&asked[0]).is_empty(), "with no finding");
            }
            Mode::Auto => {
                assert!(asked.is_empty());
                assert_eq!(
                    classifier.load(Ordering::SeqCst),
                    1,
                    "the classifier decides"
                );
            }
            Mode::Bypass => assert!(asked.is_empty()),
        }
    }
    let (provider, asked) = pathing(ApprovalDecision::Allow);
    let (ctx, _workspace, _) = context(provider, Mode::Auto);
    assert!(matches!(
        PermissionCapability::default()
            .before_tool_interactive(
                &for_call(&ctx, "describe_image"),
                "describe_image",
                false,
                &mut json!({})
            )
            .await,
        ToolGate::Allow
    ));
    assert_eq!(rules(&asked.lock().unwrap()[0]), ["unreadable"]);
}

/// A `read` or a search of a place beyond the workspace (under no workspace
/// folder, the Lulu home or a temporary folder) asks in `Manual`, with lulu's
/// `read_outside` finding naming the place on the disk, as `cat` of it does;
/// `Auto` and `Bypass` run it, and a temporary file runs in every mode.
#[tokio::test]
async fn manual_asks_before_a_read_beyond_the_workspace() {
    let (_root, _app, beside, _other) = folders_outside_temp();
    std::fs::write(beside.join("notes.txt"), "beside").expect("a file beside");
    let notes = beside.join("notes.txt").display().to_string();
    for mode in [Mode::Manual, Mode::Auto, Mode::Bypass] {
        let (provider, asked) = pathing(ApprovalDecision::Allow);
        let (ctx, _workspace, classifier) = context(provider, mode);
        assert!(matches!(touch(&ctx, READ, &notes).await, ToolGate::Allow));
        assert!(matches!(
            touch(&ctx, READ, "/tmp/scratch.json").await,
            ToolGate::Allow
        ));
        let search = PermissionCapability::default()
            .before_tool_interactive(
                &ctx,
                "text_search",
                true,
                &mut json!({ "pattern": "x", "path": beside.display().to_string() }),
            )
            .await;
        assert!(matches!(search, ToolGate::Allow));
        let asked = asked.lock().unwrap();
        if mode == Mode::Manual {
            let [read, search] = asked.as_slice() else {
                panic!("the read and the search are asked: {asked:?}");
            };
            assert_eq!(rules(read), ["read_outside"]);
            assert_eq!(read.2[0].reason, "reads beyond the workspace");
            assert_eq!(read.2[0].target.as_deref(), Some(notes.as_str()));
            assert_eq!(rules(search), ["read_outside"]);
        } else {
            assert!(asked.is_empty(), "{mode:?} runs it: {asked:?}");
        }
        assert_eq!(classifier.load(Ordering::SeqCst), 0, "{mode:?}");
    }
}

/// An allow for the session of a read beyond the workspace keeps a rule for
/// the file's folder: a later read or search at or below it runs, one beside
/// it is asked.
#[tokio::test]
async fn a_read_beyond_the_workspace_is_allowed_for_its_folder() {
    let (_root, _app, beside, _other) = folders_outside_temp();
    let logs = beside.join("logs");
    std::fs::create_dir_all(logs.join("old")).expect("a logs folder");
    let (provider, asked) = pathing(ApprovalDecision::AllowForSession);
    let (ctx, _workspace, _) = context(provider, Mode::Manual);
    let at = |path: PathBuf| path.display().to_string();

    touch(&ctx, READ, &at(logs.join("today.log"))).await;
    touch(&ctx, READ, &at(logs.join("yesterday.log"))).await;
    touch(&ctx, READ, &at(logs.join("old/a.log"))).await;
    assert_eq!(
        asked.lock().unwrap().len(),
        1,
        "the folder's rule covers them"
    );

    touch(&ctx, READ, &at(beside.join("other.log"))).await;
    assert_eq!(
        asked.lock().unwrap().len(),
        2,
        "a folder beside it is asked"
    );
}

/// A write beyond the workspace asks in `Manual` and `Auto` with
/// `write_outside`, whose target is the place the tool writes; an allow for
/// the session keeps a rule for the file's folder that covers later writes
/// and edits at or below it, and nothing beside it.
#[tokio::test]
async fn a_write_beyond_the_workspace_is_allowed_for_its_folder() {
    let (_root, _app, beside, _other) = folders_outside_temp();
    let reports = beside.join("reports");
    let at = |path: PathBuf| path.display().to_string();
    for mode in [Mode::Manual, Mode::Auto] {
        let (provider, asked) = pathing(ApprovalDecision::AllowForSession);
        let (ctx, _workspace, classifier) = context(provider, mode);

        touch(&ctx, WRITE, &at(reports.join("q3.md"))).await;
        {
            let asked = asked.lock().unwrap();
            let [question] = asked.as_slice() else {
                panic!("one ask in {mode:?}: {asked:?}");
            };
            assert_eq!(rules(question), ["write_outside"], "{mode:?}");
            assert_eq!(
                question.2[0].target.as_deref(),
                Some(at(reports.join("q3.md")).as_str())
            );
        }
        touch(&ctx, WRITE, &at(reports.join("q4.md"))).await;
        touch(&ctx, EDIT, &at(reports.join("2026/q1.md"))).await;
        assert_eq!(asked.lock().unwrap().len(), 1, "{mode:?}: covered");

        touch(&ctx, WRITE, &at(beside.join("notes.md"))).await;
        assert_eq!(asked.lock().unwrap().len(), 2, "{mode:?}: beside it");
        assert_eq!(classifier.load(Ordering::SeqCst), 0, "{mode:?}");
    }
}
