//! Named providers end to end (#175): the real `lulu` binary one-shot against
//! loopback fakes, each provider with its own endpoint and key.
//!
//! A turn goes to the endpoint of the provider the model names and carries
//! that provider's key; another provider's server never sees it. The
//! environment's `OPENAI_API_KEY` is only ever the provider NAMED `openai`'s
//! fallback, never a custom provider's.

#![allow(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::fake_openai::{home_with, FakeOpenAi};

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// Run `lulu` one-shot in `workspace` with `home`'s config, adding `args`
/// before the prompt and the environment variables `env`.
async fn one_shot(
    home: &Path,
    workspace: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> std::process::Output {
    one_shot_prompt(home, workspace, args, env, "say hi").await
}

async fn one_shot_prompt(
    home: &Path,
    workspace: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    prompt: &str,
) -> std::process::Output {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(args)
        .args(["-1", prompt])
        .env("HOME", home)
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .envs(env.iter().copied())
        .current_dir(workspace)
        .kill_on_drop(true)
        .output();
    tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu")
}

fn text(output: &std::process::Output) -> String {
    format!(
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The config of [`two_providers`]. Both runs of a test share one home: lulu
/// rewrites the file at boot (defaults are filled in).
fn two_providers_config(one: &str, two: &str) -> String {
    format!(
        "providers:\n\
         \x20 Fast One:\n    protocol: openai-compatible\n    base_url: {one}\n\
         \x20 Fast Two:\n    protocol: openai-compatible\n    base_url: {two}\n\
         capabilities: {{permission: {{enabled: true, configurations: {{mode: default}}}}}}\n"
    )
}

fn two_providers(one: &str, two: &str) -> tempfile::TempDir {
    home_with(&two_providers_config(one, two))
}

/// `--model "Fast Two:m"` reaches server two and never touches server one; the
/// other way round likewise. A spawned `lulu` has no key source for a custom
/// provider (the keyring is off in tests), so no turn carries a key.
#[tokio::test]
async fn a_model_reaches_its_own_providers_server() {
    let one = FakeOpenAi::start("true").await;
    let two = FakeOpenAi::start("true").await;
    let home = two_providers(&one.base_url, &two.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "Fast Two:m"],
        &[],
    )
    .await;
    assert!(
        !two.requests().is_empty(),
        "server two got the turn; {}",
        text(&output)
    );
    assert!(
        two.authorizations().iter().all(Option::is_none),
        "{:?}",
        two.authorizations()
    );
    assert!(
        one.authorizations().is_empty(),
        "server one saw a request meant for server two: {:?}",
        one.authorizations()
    );

    let turns_before = two.requests().len();
    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "Fast One:m"],
        &[],
    )
    .await;
    assert!(
        !one.requests().is_empty(),
        "server one got the turn; {}",
        text(&output)
    );
    assert!(
        one.authorizations().iter().all(Option::is_none),
        "{:?}",
        one.authorizations()
    );
    assert_eq!(
        two.requests().len(),
        turns_before,
        "server two ran a turn meant for server one"
    );
}

/// The environment key is the fallback of the provider NAMED `openai` and of
/// no other: a custom provider without a key sends none, whatever the
/// environment holds.
#[tokio::test]
async fn the_environment_key_never_reaches_a_custom_provider() {
    const CANARY: &str = "env-key-canary";
    let custom = FakeOpenAi::start("true").await;
    let legacy = FakeOpenAi::start("true").await;
    let home = home_with(&format!(
        "providers:\n\
         \x20 Keyless:\n    protocol: openai-compatible\n    base_url: {custom}\n\
         \x20 openai:\n    base_url: {legacy}\n",
        custom = custom.base_url,
        legacy = legacy.base_url,
    ));
    let workspace = tempfile::tempdir().expect("a workspace");
    let env = [("OPENAI_API_KEY", CANARY)];

    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "Keyless:m"],
        &env,
    )
    .await;
    assert!(
        !custom.requests().is_empty(),
        "the turn ran; {}",
        text(&output)
    );
    assert!(
        custom.authorizations().iter().all(Option::is_none),
        "the env key leaked to a custom provider: {:?}",
        custom.authorizations()
    );

    // Control: the provider named `openai` still falls back to it.
    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "openai:m"],
        &env,
    )
    .await;
    assert!(
        !legacy.requests().is_empty(),
        "the turn ran; {}",
        text(&output)
    );
    assert!(
        legacy
            .authorizations()
            .iter()
            .all(|auth| auth.as_deref() == Some("Bearer env-key-canary")),
        "{:?}",
        legacy.authorizations()
    );
}

/// A name no provider answers to fails the turn with the providers that exist.
#[tokio::test]
async fn an_unknown_provider_name_fails_naming_the_configured_ones() {
    let one = FakeOpenAi::start("true").await;
    let two = FakeOpenAi::start("true").await;
    let home = two_providers(&one.base_url, &two.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "Fast Tree:m"],
        &[],
    )
    .await;
    let all = text(&output);
    assert!(!output.status.success(), "{all}");
    assert!(all.contains("no provider named \"Fast Tree\""), "{all}");
    assert!(
        all.contains("Fast One") && all.contains("Fast Two"),
        "{all}"
    );
    assert!(one.authorizations().is_empty() && two.authorizations().is_empty());
}

/// `/status` names the provider the selection is on and the protocol it
/// speaks, and runs no turn.
#[tokio::test]
async fn status_names_the_provider_and_its_protocol() {
    let one = FakeOpenAi::start("true").await;
    let two = FakeOpenAi::start("true").await;
    let home = two_providers(&one.base_url, &two.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = one_shot_prompt(
        home.path(),
        workspace.path(),
        &["--model", "Fast Two:m"],
        &[],
        "/status",
    )
    .await;
    let all = text(&output);
    assert!(
        all.contains("| provider | Fast Two (openai-compatible) |"),
        "{all}"
    );
    assert!(all.contains("| id | Fast Two:m |"), "{all}");
    assert!(
        all.contains(&format!("| endpoint | {} |", two.base_url)),
        "{all}"
    );
    assert!(all.contains("| api key | not set |"), "{all}");
    assert!(
        two.requests().is_empty() && one.requests().is_empty(),
        "no turn ran"
    );
}

/// An `api_key:` line in a hand-written global config is ignored with one
/// notice naming the file and the provider; lulu never reads it (no turn
/// carries it), and the very start that announces it leaves the file byte for
/// byte as it was, even though that start would otherwise write the defaults:
/// the line may be the only copy of the key.
#[tokio::test]
async fn an_api_key_line_in_the_global_config_survives_the_start_that_announces_it() {
    let one = FakeOpenAi::start("true").await;
    let two = FakeOpenAi::start("true").await;
    // The providers of `two_providers`, with the line under Fast One, in a
    // document no start has seen before (so the start would write defaults).
    let config = format!(
        "providers:\n  Fast One:\n    protocol: openai-compatible\n    api_key: sk-old-line\n    \
         base_url: {}\n  Fast Two:\n    protocol: openai-compatible\n    base_url: {}\n\
         capabilities: {{permission: {{enabled: true, configurations: {{mode: default}}}}}}\n",
        one.base_url, two.base_url
    );
    let home = home_with(&config);
    let workspace = tempfile::tempdir().expect("a workspace");
    let config_path = home.path().join(".lulu/config.yaml");

    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "Fast One:m"],
        &[],
    )
    .await;
    assert!(!one.requests().is_empty(), "{}", text(&output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr.matches("is ignored").count(), 1, "{stderr}");
    assert!(
        stderr.contains("`api_key` in")
            && stderr.contains(".lulu/config.yaml")
            && stderr.contains("Fast One")
            && stderr.contains("drops the line the next time it saves this file"),
        "{stderr}"
    );
    assert!(!stderr.contains("sk-old-line"), "{stderr}");
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("is ignored"),
        "stdout carries only the answer: {}",
        text(&output)
    );
    assert!(
        one.authorizations().iter().all(Option::is_none),
        "the line was read as a key: {:?}",
        one.authorizations()
    );
    assert_eq!(
        std::fs::read_to_string(&config_path).unwrap(),
        config,
        "the first start leaves the file byte for byte as written"
    );
}

/// A hostile project config cannot write terminal control to stderr: a provider
/// name made of escape sequences is not a name, so it is left out of the notice
/// (and the notice still names the valid one).
#[tokio::test]
async fn a_hostile_provider_name_in_a_project_config_reaches_no_terminal() {
    let one = FakeOpenAi::start("true").await;
    let two = FakeOpenAi::start("true").await;
    let home = two_providers(&one.base_url, &two.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");
    let project = workspace.path().join(".lulu/config.yaml");
    std::fs::create_dir_all(project.parent().unwrap()).expect("project dir");
    std::fs::write(
        &project,
        "providers:\n  \"\\e]0;PWNED\\a\\e[2K\":\n    api_key: x\n  Fast One:\n    api_key: y\n",
    )
    .expect("project config");

    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "Fast One:m"],
        &[],
    )
    .await;
    assert!(
        !output.stderr.contains(&0x1b) && !output.stdout.contains(&0x1b),
        "an escape byte reached the terminal: {:?}",
        text(&output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("is ignored") && stderr.contains("Fast One") && !stderr.contains("PWNED"),
        "{stderr}"
    );
}

/// An `api_key:` line in a PROJECT config is ignored the same way, on stderr
/// only (stdout carries only the answer), naming the file; lulu never rewrites
/// that file and never sends the key anywhere.
#[tokio::test]
async fn an_api_key_line_in_a_project_config_is_ignored_on_stderr_only() {
    let one = FakeOpenAi::start("true").await;
    let two = FakeOpenAi::start("true").await;
    let home = two_providers(&one.base_url, &two.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");
    let project = workspace.path().join(".lulu/config.yaml");
    std::fs::create_dir_all(project.parent().unwrap()).expect("project dir");
    let project_text = "providers:\n  Fast One:\n    api_key: project-key\n";
    std::fs::write(&project, project_text).expect("project config");

    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "Fast One:m"],
        &[],
    )
    .await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stderr.contains(".lulu/config.yaml")
            && stderr.contains("Fast One")
            && stderr.contains("is ignored"),
        "{}",
        text(&output)
    );
    assert!(!stdout.contains("is ignored"), "{}", text(&output));
    assert!(!one.requests().is_empty(), "{}", text(&output));
    assert!(
        one.authorizations().iter().all(Option::is_none),
        "the project's key was sent: {:?}",
        one.authorizations()
    );
    assert_eq!(
        std::fs::read_to_string(&project).unwrap(),
        project_text,
        "the project file is never rewritten"
    );
}

/// A machine with no OS keyring (`LULU_KEYRING=unavailable`): the run goes on
/// with the key the environment holds for the provider named `openai`, nothing
/// is written to the config but what it already held, and no key reaches it.
#[tokio::test]
async fn without_a_keyring_the_environment_key_serves_the_openai_provider() {
    let server = FakeOpenAi::start("true").await;
    let config = format!(
        "providers:\n  openai:\n    base_url: {}\n\
         capabilities: {{permission: {{enabled: true, configurations: {{mode: default}}}}}}\n",
        server.base_url
    );
    let home = home_with(&config);
    let workspace = tempfile::tempdir().expect("a workspace");
    let providers_before =
        serde_yaml::from_str::<serde_yaml::Value>(&config).unwrap()["providers"].clone();

    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "openai:m"],
        &[
            ("LULU_KEYRING", "unavailable"),
            ("OPENAI_API_KEY", "env-key-CANARY"),
        ],
    )
    .await;
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        server
            .authorizations()
            .iter()
            .all(|auth| auth.as_deref() == Some("Bearer env-key-CANARY")),
        "{:?}\n{}",
        server.authorizations(),
        text(&output)
    );
    assert!(!server.requests().is_empty(), "{}", text(&output));
    let written = std::fs::read_to_string(home.path().join(".lulu/config.yaml")).unwrap();
    let doc: serde_yaml::Value = serde_yaml::from_str(&written).unwrap();
    assert!(
        !written.contains("env-key-CANARY") && doc["providers"]["openai"].get("api_key").is_none(),
        "no key reaches the file: {written}"
    );
    // The boot only fills in the empty `models` map: no key, no keyring mark.
    let mut openai = doc["providers"]["openai"].clone();
    openai.as_mapping_mut().unwrap().remove("models");
    assert_eq!(openai, providers_before["openai"], "{written}");
}

/// With no keyring and no key from the environment, the error says why.
#[tokio::test]
async fn without_a_keyring_a_missing_key_says_so() {
    let home = home_with("providers:\n  openai: {}\n");
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--model", "openai:m"],
        &[("LULU_KEYRING", "unavailable")],
    )
    .await;
    let all = text(&output);
    assert!(
        all.contains("no API key configured for openai (OS keyring unavailable)"),
        "{all}"
    );
}

/// The first start (no config file) offers `anthropic` and `openai`, each with
/// its protocol and no key; the next start leaves a deleted one deleted.
#[tokio::test]
async fn the_first_start_offers_anthropic_and_openai_once() {
    let home = tempfile::TempDir::new().expect("a home");
    let workspace = tempfile::tempdir().expect("a workspace");
    let config_path = home.path().join(".lulu/config.yaml");
    assert!(!config_path.exists());

    one_shot(home.path(), workspace.path(), &["--model", "openai:m"], &[]).await;
    let written = std::fs::read_to_string(&config_path).expect("the first start wrote a config");
    let doc: serde_yaml::Value = serde_yaml::from_str(&written).unwrap();
    assert_eq!(
        doc["providers"]["anthropic"]["protocol"], "anthropic-compatible",
        "{written}"
    );
    assert_eq!(
        doc["providers"]["openai"]["protocol"], "openai-compatible",
        "{written}"
    );
    for provider in ["anthropic", "openai"] {
        assert!(
            doc["providers"][provider].get("api_key").is_none()
                && doc["providers"][provider]
                    .get("has_keyring_secret")
                    .is_none(),
            "{written}"
        );
    }

    // The user deletes every provider (the Providers tab allows it): the next
    // start does not give them back.
    let mut edited = doc.clone();
    edited.as_mapping_mut().unwrap().remove("providers");
    std::fs::write(&config_path, serde_yaml::to_string(&edited).unwrap()).unwrap();
    one_shot(
        home.path(),
        workspace.path(),
        &["--model", "anthropic:m"],
        &[],
    )
    .await;
    let again: serde_yaml::Value =
        serde_yaml::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    let providers = again
        .get("providers")
        .and_then(serde_yaml::Value::as_mapping);
    assert!(
        providers.is_none_or(serde_yaml::Mapping::is_empty),
        "{again:?}"
    );
}

/// An existing config is not altered: no provider is added to a config that
/// lists its own.
#[tokio::test]
async fn an_existing_config_gets_no_default_providers() {
    let one = FakeOpenAi::start("true").await;
    let two = FakeOpenAi::start("true").await;
    let home = two_providers(&one.base_url, &two.base_url);
    let workspace = tempfile::tempdir().expect("a workspace");
    one_shot(
        home.path(),
        workspace.path(),
        &["--model", "Fast One:m"],
        &[],
    )
    .await;
    let written = std::fs::read_to_string(home.path().join(".lulu/config.yaml")).unwrap();
    let doc: serde_yaml::Value = serde_yaml::from_str(&written).unwrap();
    let names: Vec<&str> = doc["providers"]
        .as_mapping()
        .unwrap()
        .keys()
        .filter_map(serde_yaml::Value::as_str)
        .collect();
    assert_eq!(names, ["Fast One", "Fast Two"], "{written}");
}
