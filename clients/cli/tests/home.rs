//! `--home` and `LULU_HOME` end to end: the real `lulu` binary run with
//! a throwaway `HOME` and a Lulu home elsewhere keeps its config, sessions and
//! logs there, and never creates `~/.lulu` in the real home.
//!
//! Every run uses `LULU_KEYRING=memory` (the macOS Keychain is not scoped by
//! `HOME`) and a loopback fake server; the keyring-service test uses
//! `LULU_KEYRING=unavailable` instead, which never reaches the OS keyring.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]
mod common;

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use common::fake_openai::FakeOpenAi;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// `lulu` with a throwaway `HOME` and the settings every spawn needs. `HOME`
/// is never unset: lulu would fall back to the passwd entry, the developer's
/// real home, and a regression would write there and call their model server.
fn lulu(real_home: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"));
    command
        .env("LULU_KEYRING", "memory")
        .env_remove("LULU_HOME")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .envs(common::home_env(real_home))
        .kill_on_drop(true);
    command
}

/// A Lulu home whose config points `openai` at the fake server.
fn lulu_home_for(fake: &FakeOpenAi) -> tempfile::TempDir {
    let home = tempfile::TempDir::new().expect("a Lulu home");
    std::fs::write(
        home.path().join("config.yaml"),
        format!(
            "model: {{provider: openai, id: fake}}\n\
             providers: {{openai: {{base_url: {}, models: {{}}}}}}\n\
             capabilities: {{permission: {{enabled: true, configurations: {{mode: default}}}}}}\n",
            fake.base_url
        ),
    )
    .expect("write the config");
    home
}

/// What the run left in `lulu_home`: its config, its sessions and its logs.
fn assert_lives_in(lulu_home: &Path) {
    assert!(lulu_home.join("config.yaml").is_file(), "config.yaml");
    assert!(lulu_home.join("sessions").is_dir(), "sessions/");
    assert!(lulu_home.join("logs").is_dir(), "logs/");
}

async fn one_shot(mut command: tokio::process::Command, workspace: &Path) -> std::process::Output {
    let run = command
        .args(["-1", "say hi"])
        .current_dir(workspace)
        .output();
    tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu")
}

fn text(output: &std::process::Output) -> String {
    format!(
        "status: {:?}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// From anywhere in a throwaway home, the first project config at or above it
/// is the build's empty one, so no run reads one further up: not the
/// developer's `~/.lulu/config.yaml`, when the checkout is in their home.
#[test]
fn a_throwaway_home_sits_under_a_project_config_that_says_nothing() {
    let home = common::home_dir();
    let first = home
        .path()
        .ancestors()
        .map(|folder| folder.join(".lulu").join("config.yaml"))
        .find(|config| config.exists())
        .expect("a project config above the home");
    assert_eq!(
        first,
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(".lulu")
            .join("config.yaml")
    );
    assert_eq!(
        std::fs::read_to_string(first).expect("read it"),
        common::EMPTY_PROJECT_CONFIG
    );
}

/// `LULU_HOME` moves everything: the real home gets no `.lulu` at all.
#[tokio::test]
async fn lulu_home_keeps_everything_out_of_the_real_home() {
    let fake = FakeOpenAi::start("true").await;
    let real = tempfile::TempDir::new().expect("a real home");
    let sandbox = lulu_home_for(&fake);
    let workspace = tempfile::tempdir().expect("a workspace");

    let mut command = lulu(real.path());
    command.env("LULU_HOME", sandbox.path());
    let output = one_shot(command, workspace.path()).await;
    assert!(
        !fake.requests().is_empty(),
        "the turn ran: {}",
        text(&output)
    );
    assert_lives_in(sandbox.path());
    assert!(
        !real.path().join(".lulu").exists(),
        "the real home was touched: {:?}",
        std::fs::read_dir(real.path()).map(Iterator::count)
    );
}

/// `--home` works when the real home is unusable (here `HOME` is a regular
/// file, so a regression that reached for `~/.lulu` fails loudly), and a
/// relative path starts at the working directory.
#[tokio::test]
async fn the_flag_works_without_a_usable_home_and_relative_paths_are_absolutised() {
    let fake = FakeOpenAi::start("true").await;
    let workspace = tempfile::tempdir().expect("a workspace");
    let not_a_home = workspace.path().join("not-a-home");
    std::fs::write(&not_a_home, "x").expect("a file standing in for HOME");
    let sandbox = workspace.path().join("sandbox-home");
    std::fs::create_dir_all(&sandbox).expect("the sandbox");
    std::fs::write(
        sandbox.join("config.yaml"),
        format!(
            "model: {{provider: openai, id: fake}}\n\
             providers: {{openai: {{base_url: {}, models: {{}}}}}}\n\
             capabilities: {{permission: {{enabled: true, configurations: {{mode: default}}}}}}\n",
            fake.base_url
        ),
    )
    .expect("write the config");

    let mut command = lulu(&not_a_home);
    command.args(["--home", "sandbox-home"]);
    let output = one_shot(command, workspace.path()).await;
    assert!(
        !fake.requests().is_empty(),
        "the turn ran: {}",
        text(&output)
    );
    assert_lives_in(&sandbox);
    // The workspace's own `.lulu/` (project files, offload) is not the home.
    for moved in ["config.yaml", "logs"] {
        assert!(
            !workspace.path().join(".lulu").join(moved).exists(),
            "{moved} was made in the workspace's `.lulu`"
        );
    }
}

/// A sandbox never reads the real `~/.lulu/config.yaml` as a project config,
/// even when the run starts under the real home.
#[tokio::test]
async fn a_sandbox_does_not_read_the_real_global_config_as_a_project() {
    let sandbox_server = FakeOpenAi::start("true").await;
    let real_server = FakeOpenAi::start("true").await;
    let real = tempfile::TempDir::new().expect("a real home");
    std::fs::create_dir_all(real.path().join(".lulu")).expect("the real .lulu");
    std::fs::write(
        real.path().join(".lulu/config.yaml"),
        format!(
            "model: {{provider: openai, id: real}}\n\
             providers: {{openai: {{api_key: real-key, base_url: {}, models: {{}}}}}}\n",
            real_server.base_url
        ),
    )
    .expect("the real config");
    let sandbox = lulu_home_for(&sandbox_server);
    let workspace = real.path().join("code").join("project");
    std::fs::create_dir_all(&workspace).expect("a project under the real home");

    let mut command = lulu(real.path());
    command.env("LULU_HOME", sandbox.path());
    let output = one_shot(command, &workspace).await;
    assert!(
        !sandbox_server.requests().is_empty(),
        "the turn went to the sandbox's server: {}",
        text(&output)
    );
    assert!(
        real_server.requests().is_empty() && real_server.authorizations().is_empty(),
        "the real config leaked into the sandbox"
    );
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains("is ignored"),
        "the real file was taken for a project's: {}",
        text(&output)
    );
}

/// Both set: the flag wins, and the variable's folder is never created.
#[tokio::test]
async fn the_flag_wins_over_the_environment() {
    let fake = FakeOpenAi::start("true").await;
    let real = tempfile::TempDir::new().expect("a real home");
    let by_flag = lulu_home_for(&fake);
    let by_env = tempfile::TempDir::new().expect("the variable's folder");
    let unused = by_env.path().join("never-made");
    let workspace = tempfile::tempdir().expect("a workspace");

    let mut command = lulu(real.path());
    command
        .env("LULU_HOME", &unused)
        .arg("--home")
        .arg(by_flag.path());
    let output = one_shot(command, workspace.path()).await;
    assert!(
        !fake.requests().is_empty(),
        "the turn ran: {}",
        text(&output)
    );
    assert_lives_in(by_flag.path());
    assert!(!unused.exists(), "the environment's folder was created");
    assert!(!real.path().join(".lulu").exists());
}

/// A path that is a file, or cannot be made, exits 2 with a message before
/// anything else happens.
#[tokio::test]
async fn a_bad_home_exits_two_with_a_message() {
    let real = tempfile::TempDir::new().expect("a real home");
    let file = real.path().join("a-file");
    std::fs::write(&file, "x").expect("a file");
    let workspace = tempfile::tempdir().expect("a workspace");

    for (what, mut command) in [
        ("a file", {
            let mut command = lulu(real.path());
            command.arg("--home").arg(&file);
            command
        }),
        ("under a file", {
            let mut command = lulu(real.path());
            command.env("LULU_HOME", file.join("home"));
            command
        }),
        ("empty flag", {
            let mut command = lulu(real.path());
            command.args(["--home", ""]);
            command
        }),
    ] {
        let run = command
            .arg("-1")
            .arg("hi")
            .current_dir(workspace.path())
            .output();
        let output = tokio::time::timeout(DEADLINE, run)
            .await
            .expect("lulu finished")
            .expect("run lulu");
        assert_eq!(output.status.code(), Some(2), "{what}: {}", text(&output));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("lulu:") || stderr.contains("--home"),
            "{what}: {}",
            text(&output)
        );
        assert!(!real.path().join(".lulu").exists(), "{what}");
    }
    // An empty `LULU_HOME` is unset: the default home is used.
    let mut command = lulu(real.path());
    command.env("LULU_HOME", "");
    let output = one_shot(command, workspace.path()).await;
    assert_ne!(output.status.code(), Some(2), "{}", text(&output));
    assert!(
        real.path().join(".lulu").is_dir(),
        "an empty LULU_HOME is unset: the default home was used"
    );
}

/// `lulu acp` follows `LULU_HOME` too: its session lives there.
#[tokio::test]
async fn acp_keeps_its_files_in_the_lulu_home() {
    let fake = FakeOpenAi::start("true").await;
    let real = tempfile::TempDir::new().expect("a real home");
    let sandbox = lulu_home_for(&fake);
    let workspace = tempfile::tempdir().expect("a workspace");

    let mut child = lulu(real.path())
        .env("LULU_HOME", sandbox.path())
        .arg("acp")
        .current_dir(workspace.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start lulu acp");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    for (id, method, params) in [
        (
            1,
            "initialize",
            json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}}),
        ),
        (
            2,
            "session/new",
            json!({"cwd": workspace.path(), "mcpServers": []}),
        ),
    ] {
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        stdin
            .write_all(format!("{message}\n").as_bytes())
            .await
            .expect("send");
        let answered = tokio::time::timeout(DEADLINE, async {
            loop {
                let line = lines
                    .next_line()
                    .await
                    .expect("read")
                    .expect("lulu acp answers");
                let value: Value = serde_json::from_str(&line).expect("json");
                if value["id"] == id && value.get("method").is_none() {
                    break value;
                }
            }
        })
        .await
        .expect("the answer arrives");
        assert!(answered.get("result").is_some(), "{answered}");
    }
    let _ = child.start_kill();
    // What lulu itself made there (the config is the test's own).
    assert!(sandbox.path().join("logs").is_dir(), "logs/");
    assert!(!real.path().join(".lulu").exists());
}

/// `lulu engine check` reads its config from the Lulu home and touches nothing
/// in the real one.
#[tokio::test]
async fn engine_check_follows_the_lulu_home() {
    let fake = FakeOpenAi::start("true").await;
    let real = tempfile::TempDir::new().expect("a real home");
    let sandbox = lulu_home_for(&fake);
    let workspace = tempfile::tempdir().expect("a workspace");

    let mut command = lulu(real.path());
    command
        .env("LULU_HOME", sandbox.path())
        .args(["engine", "check", "-m", "openai:fake"])
        .current_dir(workspace.path());
    let run = command.output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("engine check finished")
        .expect("run lulu");
    // The server it asked is the sandbox config's, not a default.
    assert!(
        !fake.authorizations().is_empty(),
        "the check used the sandbox's provider: {}",
        text(&output)
    );
    assert!(!real.path().join(".lulu").exists());
}

/// `/status` names where the config, sessions and logs live: the sandbox, not
/// `~/.lulu`.
#[tokio::test]
async fn status_shows_the_lulu_home() {
    let fake = FakeOpenAi::start("true").await;
    let real = tempfile::TempDir::new().expect("a real home");
    let sandbox = lulu_home_for(&fake);
    let workspace = tempfile::tempdir().expect("a workspace");

    let mut command = lulu(real.path());
    command.env("LULU_HOME", sandbox.path());
    let run = command
        .args(["-1", "/status"])
        .current_dir(workspace.path())
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished")
        .expect("run lulu");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown =
        dunce::canonicalize(sandbox.path()).unwrap_or_else(|_| sandbox.path().to_path_buf());
    assert!(
        stdout.contains(&format!("| home | {} |", sandbox.path().display()))
            || stdout.contains(&format!("| home | {} |", shown.display())),
        "{}",
        text(&output)
    );
    assert!(!real.path().join(".lulu").exists());
}

/// How a run is told where its Lulu home is.
enum Home<'a> {
    /// Neither flag nor variable: `~/.lulu` of the `HOME` given.
    Default,
    /// `LULU_HOME=<path>`.
    Variable(&'a Path),
    /// `--home <path>`.
    Flag(&'a Path),
}

/// The `keyring service` row of `/status` for a run with the throwaway
/// `real_home` as `HOME` and its Lulu home chosen by `home`.
/// `LULU_KEYRING=unavailable` stands in for the OS keyring: it never reaches
/// the real one, and still names the service a real keyring would have been
/// asked for.
async fn keyring_service(real_home: &Path, workspace: &Path, home: Home<'_>) -> String {
    let mut command = lulu(real_home);
    command.env("LULU_KEYRING", "unavailable");
    match home {
        Home::Default => {}
        Home::Variable(path) => {
            command.env("LULU_HOME", path);
        }
        Home::Flag(path) => {
            command.arg("--home").arg(path);
        }
    }
    let run = command
        .args(["-1", "/status"])
        .current_dir(workspace)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished")
        .expect("run lulu");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let row = stdout
        .lines()
        .find_map(|line| line.strip_prefix("| keyring service | "))
        .and_then(|rest| rest.strip_suffix(" |"));
    assert!(row.is_some(), "no keyring service row: {}", text(&output));
    row.expect("checked above").to_string()
}

/// The service a home at `path` has: its canonical path after the prefix.
fn service_of(path: &Path) -> String {
    let canonical = dunce::canonicalize(path).expect("the home exists");
    format!("lulu-coding-agent:{}", canonical.display())
}

/// Every way of choosing a home gives it a keyring service of its own:
/// a sandbox made by pointing only `HOME` elsewhere, `LULU_HOME` and `--home`
/// each name their own folder, and none shares the default home's.
#[tokio::test]
async fn a_home_only_sandbox_has_a_keyring_service_of_its_own() {
    let workspace = tempfile::tempdir().expect("a workspace");
    let real = tempfile::TempDir::new().expect("a real home");
    let sandbox = tempfile::TempDir::new().expect("a sandbox home");
    let by_variable = tempfile::TempDir::new().expect("a LULU_HOME folder");
    let by_flag = tempfile::TempDir::new().expect("a --home folder");
    let (workspace_path, real_path) = (workspace.path(), real.path());

    let of_real = keyring_service(real_path, workspace_path, Home::Default).await;
    let of_sandbox = keyring_service(sandbox.path(), workspace_path, Home::Default).await;
    let of_variable = keyring_service(
        real_path,
        workspace_path,
        Home::Variable(by_variable.path()),
    )
    .await;
    let of_flag = keyring_service(real_path, workspace_path, Home::Flag(by_flag.path())).await;

    // HOME only: each names its own `~/.lulu`.
    assert_eq!(of_real, service_of(&real_path.join(".lulu")));
    assert_eq!(of_sandbox, service_of(&sandbox.path().join(".lulu")));
    // The variable and the flag name the folder they were given, not `~/.lulu`.
    assert_eq!(of_variable, service_of(by_variable.path()));
    assert_eq!(of_flag, service_of(by_flag.path()));
    let all = [&of_real, &of_sandbox, &of_variable, &of_flag];
    for (i, first) in all.iter().enumerate() {
        for second in &all[i + 1..] {
            assert_ne!(first, second, "two homes shared a keyring service");
        }
    }
}
