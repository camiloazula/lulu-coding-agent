//! `lulu engine check` announces an `api_key:` line like every other start
//! (#265): on stderr, once per file, and it saves nothing.

#![allow(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

use std::time::Duration;

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

#[tokio::test]
async fn engine_check_announces_an_ignored_api_key_on_stderr() {
    let home = tempfile::tempdir().expect("temp home");
    let config = home.path().join(".lulu/config.yaml");
    std::fs::create_dir_all(config.parent().expect("a parent")).expect("config dir");
    let text = "model: {provider: openai, id: fake}\n\
                providers: {openai: {base_url: 'http://127.0.0.1:9', api_key: sk-not-a-real-key, models: {}}}\n";
    std::fs::write(&config, text).expect("write config");

    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["engine", "check"])
        .env("HOME", home.path())
        .env("LULU_KEYRING", "memory")
        .env_remove("LULU_HOME")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        // Outside the repository: a project config there would be merged in.
        .current_dir(home.path())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("finished before the deadline")
        .expect("run lulu");
    let (stdout, stderr) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );

    assert_eq!(stderr.matches("is ignored").count(), 1, "{stderr}");
    assert!(
        stderr.contains(&config.display().to_string()) && stderr.contains("(openai)"),
        "{stderr}"
    );
    assert!(!stderr.contains("sk-not-a-real-key"), "{stderr}");
    assert!(!stdout.contains("is ignored"), "{stdout}");
    // The check saves nothing: the line is still there to copy.
    assert_eq!(std::fs::read_to_string(&config).expect("read config"), text);
}
