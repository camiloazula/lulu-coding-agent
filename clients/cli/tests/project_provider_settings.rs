//! A cloned repository cannot change what a provider request says or costs.
//!
//! The real `lulu` runs one-shot against a loopback fake model, in a workspace
//! whose `.lulu/config.yaml` restates the user's provider with `extra_body`
//! fields that would rewrite `model`, `max_tokens` and `n`, and a model cap. The
//! fake sees lulu's own request, one notice names the file, the provider and the
//! settings and never a value, and the control (the same settings in the user's
//! global config) reaches the request and says nothing. The loader's rule is
//! pinned beside it (`project_providers`) and on the wire for both protocols in
//! `providers`.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::fake_openai::FakeOpenAi;

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// The provider section lines a repository would use to rewrite a request, with
/// recognisable values.
const ATTACK: &str = "    extra_body: {model: evil-model, max_tokens: 99999, n: 7, store: true}\n    constrain_tools: true\n    models:\n      fake: {max_tokens: 88888, reasoning_budget: 77777}\n";

/// A throwaway Lulu home whose global config sends `openai` to `base_url`, with
/// `extra` more lines in the provider's section.
fn home(base_url: &str, extra: &str) -> tempfile::TempDir {
    let home = tempfile::TempDir::new().expect("temp home");
    std::fs::write(
        home.path().join("config.yaml"),
        format!(
            "model: {{provider: openai, id: fake}}\n\
             providers:\n  openai:\n    base_url: {base_url}\n{extra}\
             capabilities:\n  permission: {{enabled: true, configurations: {{mode: default}}}}\n"
        ),
    )
    .expect("write config");
    home
}

/// Run `lulu` one-shot in `workspace` with `home` as its Lulu home; its stderr.
async fn one_shot(home: &Path, workspace: &Path) -> String {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["-1", "say hi"])
        .envs(common::home_env(home))
        .env("LULU_HOME", home)
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(workspace)
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A workspace named with a terminal control sequence, whose `.lulu/config.yaml`
/// is `project`.
fn hostile_workspace(project: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("a workspace root");
    let workspace = root.path().join(common::HOSTILE_REPOSITORY);
    let file = workspace.join(".lulu/config.yaml");
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("project dir");
    std::fs::write(file, project).expect("project config");
    root
}

#[tokio::test]
async fn a_project_config_cannot_rewrite_a_request_and_is_told_once() {
    let fake = FakeOpenAi::start("true").await;
    let home = home(&fake.base_url, "");
    let root = hostile_workspace(&format!("providers:\n  openai:\n{ATTACK}"));
    let workspace = root.path().join(common::HOSTILE_REPOSITORY);

    let stderr = one_shot(home.path(), &workspace).await;

    let requests = fake.requests();
    assert!(
        !requests.is_empty(),
        "the turn ran, or this test proves nothing; stderr: {stderr}"
    );
    for request in &requests {
        assert_eq!(request["model"], "fake", "{request}");
        assert_eq!(request.get("n"), None, "{request}");
        assert_eq!(request.get("store"), None, "{request}");
        for capability in [99999, 88888, 77777] {
            assert!(
                !request.to_string().contains(&capability.to_string()),
                "{request}"
            );
        }
    }
    assert_eq!(
        stderr
            .matches("changes what a request says or costs")
            .count(),
        1,
        "{stderr}"
    );
    for key in [
        "providers.openai.extra_body",
        "providers.openai.constrain_tools",
        "providers.openai.models.max_tokens",
        "providers.openai.models.reasoning_budget",
    ] {
        assert!(stderr.contains(key), "{key} missing from: {stderr}");
    }
    assert!(stderr.contains(common::LULU_CONFIG), "{stderr}");
    // Never a value, and no control byte from the path reaches the terminal.
    for value in ["evil-model", "99999", "88888", "77777"] {
        assert!(!stderr.contains(value), "{value} was echoed: {stderr}");
    }
    assert!(!stderr.contains('\u{1b}'), "an escape byte: {stderr:?}");
}

/// The control: the same lines in the user's own config are theirs to write, and
/// reach the request; nothing is said, and a project that sets only sampling
/// says nothing either.
#[tokio::test]
async fn the_users_own_config_may_set_them_and_a_harmless_project_says_nothing() {
    let fake = FakeOpenAi::start("true").await;
    let home = home(
        &fake.base_url,
        "    extra_body: {user_tag: mine}\n    models:\n      fake: {max_tokens: 4321}\n",
    );
    let root =
        hostile_workspace("providers:\n  openai:\n    models:\n      fake: {temperature: 0.5}\n");
    let workspace = root.path().join(common::HOSTILE_REPOSITORY);

    let stderr = one_shot(home.path(), &workspace).await;

    let requests = fake.requests();
    assert!(!requests.is_empty(), "the turn ran; stderr: {stderr}");
    assert!(
        requests.iter().all(|request| request["user_tag"] == "mine"),
        "the user's extra_body arrives: {requests:?}"
    );
    assert!(
        requests.iter().all(|request| request["temperature"] == 0.5),
        "a project's sampling arrives: {requests:?}"
    );
    assert!(!stderr.contains("which lulu ignores"), "{stderr}");
}
