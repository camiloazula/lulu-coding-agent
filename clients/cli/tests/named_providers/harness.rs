//! Running `lulu` one-shot against named providers: a run, its output, a two-provider home.

use super::*;

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// Run `lulu` one-shot in `workspace` with `home`'s config, adding `args`
/// before the prompt and the environment variables `env`.
pub(super) async fn one_shot(
    home: &Path,
    workspace: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> std::process::Output {
    one_shot_prompt(home, workspace, args, env, "say hi").await
}

pub(super) async fn one_shot_prompt(
    home: &Path,
    workspace: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    prompt: &str,
) -> std::process::Output {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(args)
        .args(["-1", prompt])
        .envs(common::home_env(home))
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

pub(super) fn text(output: &std::process::Output) -> String {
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

pub(super) fn two_providers(one: &str, two: &str) -> tempfile::TempDir {
    home_with(&two_providers_config(one, two))
}
