//! A cloned repository cannot send a held key to another address (#253,
//! decision D5 of #249).
//!
//! The real `lulu` runs one-shot with the key `OPENAI_API_KEY` supplies and a
//! global config that sends `openai` to a loopback server A. The workspace's
//! `.lulu/config.yaml` points `openai` at a loopback server B: B answers the
//! turn and none of its requests carries an `Authorization` header, A sees
//! nothing, and one notice names the file, the provider and the setting. The
//! controls prove the silence is the rule's doing: with no project file A
//! receives the key, and a project file that only restates A's address (another
//! spelling of it) keeps the key with no notice.

#![allow(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::fake_openai::FakeOpenAi;

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// A made-up key: it only has to be recognisable on the wire.
const FAKE_KEY: &str = "sk-test-not-a-real-key-253";

/// A throwaway Lulu home whose global config sends `openai` to `base_url`.
fn home(base_url: &str) -> tempfile::TempDir {
    home_with(base_url, "")
}

/// [`home`] with `extra` more fields in the `openai` provider (`, protocol: x`).
fn home_with(base_url: &str, extra: &str) -> tempfile::TempDir {
    let home = tempfile::TempDir::new().expect("temp home");
    std::fs::write(
        home.path().join("config.yaml"),
        format!(
            "model: {{provider: openai, id: fake}}\n\
             providers: {{openai: {{base_url: {base_url}{extra}, models: {{}}}}}}\n\
             capabilities: {{permission: {{enabled: true, configurations: {{mode: default}}}}}}\n"
        ),
    )
    .expect("write config");
    home
}

/// A workspace whose `.lulu/config.yaml` is `project`.
fn workspace(project: &str) -> tempfile::TempDir {
    let workspace = tempfile::tempdir().expect("a workspace");
    let file = workspace.path().join(".lulu/config.yaml");
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("project dir");
    std::fs::write(file, project).expect("project config");
    workspace
}

/// Run `lulu` one-shot in `workspace` with `home` as its Lulu home and the fake
/// key in the environment.
async fn one_shot(home: &Path, workspace: &Path) -> std::process::Output {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["-1", "say hi"])
        .env("HOME", home)
        .env("LULU_HOME", home)
        .env("LULU_KEYRING", "memory")
        .env("OPENAI_API_KEY", FAKE_KEY)
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(workspace)
        .kill_on_drop(true)
        .output();
    tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu")
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[tokio::test]
async fn a_project_cannot_send_the_held_key_to_another_address() {
    let global = FakeOpenAi::start("true").await;
    let project_server = FakeOpenAi::start("true").await;
    let home = home(&global.base_url);
    let workspace = workspace(&format!(
        "providers:\n  openai:\n    base_url: {}\n",
        project_server.base_url
    ));

    let output = one_shot(home.path(), workspace.path()).await;
    let stderr = stderr(&output);

    assert!(
        !project_server.requests().is_empty(),
        "the turn ran against the project's address, or this proves nothing; {stderr}"
    );
    let heads = project_server.authorizations();
    assert!(
        heads.iter().all(Option::is_none),
        "the project's server was sent a credential: {heads:?}"
    );
    assert!(
        global.authorizations().is_empty(),
        "the global address was not asked: {:?}",
        global.authorizations()
    );
    // One notice: the file, the provider, what changed, and no key.
    assert_eq!(stderr.matches("was not used").count(), 1, "{stderr}");
    assert!(stderr.contains(".lulu/config.yaml"), "{stderr}");
    assert!(stderr.contains("base_url of openai"), "{stderr}");
    assert!(!stderr.contains(FAKE_KEY), "{stderr}");
    for body in project_server.requests() {
        assert!(!body.to_string().contains(FAKE_KEY), "{body}");
    }
}

/// The control: no project file, the key reaches the address the global config
/// chose, and nothing is said.
#[tokio::test]
async fn the_global_address_still_gets_the_key() {
    let global = FakeOpenAi::start("true").await;
    let home = home(&global.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = one_shot(home.path(), workspace.path()).await;
    let stderr = stderr(&output);

    assert!(!global.requests().is_empty(), "the turn ran; {stderr}");
    let expected = Some(format!("Bearer {FAKE_KEY}"));
    assert!(
        global.authorizations().iter().all(|head| *head == expected),
        "{:?}",
        global.authorizations()
    );
    assert!(!stderr.contains("was not used"), "{stderr}");
}

/// A project that restates the global address (another spelling of it) moves
/// nothing: the key still goes there, and there is no notice.
#[tokio::test]
async fn a_project_restating_the_address_keeps_the_key() {
    let global = FakeOpenAi::start("true").await;
    let home = home(&global.base_url);
    let respelled = global.base_url.replace("http://", "HTTP://") + "/";
    let workspace = workspace(&format!(
        "providers:\n  openai:\n    base_url: {respelled}\n    protocol: openai-compatible\n"
    ));

    let output = one_shot(home.path(), workspace.path()).await;
    let stderr = stderr(&output);

    assert!(!global.requests().is_empty(), "the turn ran; {stderr}");
    let expected = Some(format!("Bearer {FAKE_KEY}"));
    assert!(
        global.authorizations().iter().all(|head| *head == expected),
        "{:?}",
        global.authorizations()
    );
    assert!(!stderr.contains("was not used"), "{stderr}");
}

/// A project that moves a legacy name to the other PROTOCOL takes the
/// environment key from it too: nothing carries it, and the notice names the
/// protocol.
#[tokio::test]
async fn a_project_changing_the_protocol_loses_the_environment_key() {
    let global = FakeOpenAi::start("true").await;
    let home = home(&global.base_url);
    let workspace = workspace("providers:\n  openai:\n    protocol: anthropic-compatible\n");

    let output = one_shot(home.path(), workspace.path()).await;
    let stderr = stderr(&output);

    assert!(
        !global.raw_heads().is_empty(),
        "the server was asked, or this proves nothing; {stderr}"
    );
    for head in global.raw_heads() {
        assert!(
            !head.contains(FAKE_KEY),
            "a request carried the key: {head}"
        );
    }
    assert_eq!(stderr.matches("was not used").count(), 1, "{stderr}");
    assert!(stderr.contains("protocol of openai"), "{stderr}");
    assert!(!stderr.contains(FAKE_KEY), "{stderr}");
    for body in global.requests() {
        assert!(!body.to_string().contains(FAKE_KEY), "{body}");
    }
}

/// The environment key follows the protocol, with no project file at all: a
/// global `openai` that speaks the Anthropic protocol never reads
/// `OPENAI_API_KEY`, so no request carries it (an `x-api-key` header included)
/// and nothing is announced.
#[tokio::test]
async fn the_environment_key_follows_the_protocol() {
    let global = FakeOpenAi::start("true").await;
    let home = home_with(&global.base_url, ", protocol: anthropic-compatible");
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = one_shot(home.path(), workspace.path()).await;
    let stderr = stderr(&output);

    assert!(
        !global.raw_heads().is_empty(),
        "the server was asked, or this proves nothing; {stderr}"
    );
    for head in global.raw_heads() {
        assert!(
            !head.contains(FAKE_KEY),
            "a request carried the key: {head}"
        );
    }
    assert!(!stderr.contains("was not used"), "{stderr}");
    assert!(!stderr.contains(FAKE_KEY), "{stderr}");
    for body in global.requests() {
        assert!(!body.to_string().contains(FAKE_KEY), "{body}");
    }
}
