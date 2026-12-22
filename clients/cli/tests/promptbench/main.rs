//! The prompt bench: four small coding tasks, run one-shot by the real `lulu`
//! on a local model in a throwaway fixture workspace and a throwaway home, and
//! one table of what they cost: how often the model passed, how many `edit`
//! calls failed, how many requests it took, how many prompt tokens the server
//! reused, and how long the first token took. It is how a change to a prompt,
//! to what a request carries, or to its tool schemas is shown to help or not to
//! hurt.
//!
//! "Failed edits" is read from the session journal, a steadier signal than a
//! pass rate over a few runs: the calls to `edit` that ran
//! or were denied and came back an error. A call with unparseable arguments,
//! and a repeat the run refused, never reach the journal and are not counted;
//! a denial such as "read it before editing it" is (`journal.rs`).
//!
//! It needs a model, so it is `#[ignore]`d and runs by hand; its table goes in
//! the pull request, not in CI:
//!
//! ```text
//! just promptbench
//! ```
//!
//! The server's prompt cache outlives a run, so the first run of a table is
//! colder than the next. Take two tables to compare in the same order, with the
//! server restarted before each.
//!
//! `PROMPTBENCH_RUNS` (default 3) repeats each task; `PROMPTBENCH_TASKS` is a
//! comma-separated subset (`edit,fix,rename,question`), and the only way to
//! run a task that is not in the default table (`wide`, `wide.rs`); `MODEL=openai:<id>` and
//! `PROMPTBENCH_BASE_URL` pick the server (default the oMLX at
//! `http://localhost:8000/v1` with Nemotron 3.5 Lightning); `PROMPTBENCH_WINDOW`
//! sets `context_window` (default 24576); `PROMPTBENCH_INSTRUCTIONS=path` runs
//! with that file as the `instructions` override of the config, to try a
//! wording without a code change.

#![expect(
    clippy::expect_used,
    reason = "a manual gate: a failed step should fail it loudly"
)]

#[path = "../common/mod.rs"]
mod common;
mod fixture;
mod journal;
mod log;
mod report;
mod wide;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use fixture::Task;
use report::RunResult;

const DEFAULT_MODEL: &str = "openai:NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit";
const DEFAULT_BASE_URL: &str = "http://localhost:8000/v1";
const DEFAULT_WINDOW: u32 = 24_576;
/// A run that is still going after this is killed and counted as failed.
const RUN_TIMEOUT: Duration = Duration::from_mins(15);

/// What a bench run is told, from the environment.
struct Settings {
    model_id: String,
    base_url: String,
    window: u32,
    instructions: Option<String>,
}

impl Settings {
    fn from_env() -> Self {
        let model = std::env::var("MODEL")
            .ok()
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());
        let model_id = model
            .strip_prefix("openai:")
            .expect(
                "MODEL must be `openai:<id>`: the bench talks to a local OpenAI-compatible server",
            )
            .to_string();
        let instructions = std::env::var("PROMPTBENCH_INSTRUCTIONS")
            .ok()
            .filter(|path| !path.is_empty())
            .map(|path| {
                std::fs::read_to_string(&path).expect("PROMPTBENCH_INSTRUCTIONS is readable")
            });
        Self {
            model_id,
            base_url: std::env::var("PROMPTBENCH_BASE_URL")
                .unwrap_or_else(|_| DEFAULT_BASE_URL.to_string()),
            window: std::env::var("PROMPTBENCH_WINDOW")
                .ok()
                .and_then(|window| window.parse().ok())
                .unwrap_or(DEFAULT_WINDOW),
            instructions,
        }
    }
}

/// The throwaway home's `config.yaml`: the one model, `info` logging so the
/// request lines are written, no telemetry export, and the optional override.
fn render_config(settings: &Settings) -> String {
    let mut config = serde_json::json!({
        "model": { "provider": "openai", "id": settings.model_id },
        "profile": "claude",
        "providers": { "openai": {
            "base_url": settings.base_url,
            "models": { settings.model_id.clone(): { "context_window": settings.window } },
        }},
        "logger": { "level": "info" },
        "telemetry": { "enabled": false },
    });
    if let Some(instructions) = &settings.instructions {
        config["instructions"] = serde_json::Value::String(instructions.clone());
    }
    serde_yaml::to_string(&config).expect("the config renders")
}

fn real_home() -> PathBuf {
    std::env::home_dir().expect("a home directory")
}

/// A run's process group, killed when dropped: the model's own `cargo test` and
/// shell children must not outlive a timed-out or aborted bench.
struct RunGroup(std::process::Child);

impl Drop for RunGroup {
    fn drop(&mut self) {
        // The group id is the child's pid (`process_group(0)`). Killing an
        // already-finished group fails, which is fine.
        #[cfg(unix)]
        let _ = Command::new("kill")
            .args(["-KILL", &format!("-{}", self.0.id())])
            .stderr(Stdio::null())
            .status();
        // No process groups off Unix: lulu alone is killed.
        #[cfg(not(unix))]
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Puts `command` in a process group of its own, which [`RunGroup`] kills whole.
#[cfg(unix)]
fn in_own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

/// Off Unix there is no process group to start.
#[cfg(not(unix))]
fn in_own_group(_command: &mut Command) {}

/// A run's two throwaway directories: the workspace lulu works in (where it
/// leaves its session journal) and the home it is told to use (where it leaves
/// its config and logs). What a run left is read through here, so a reader
/// cannot be handed the wrong one of the two.
struct Sandbox {
    _workspace: tempfile::TempDir,
    root: PathBuf,
    home: tempfile::TempDir,
}

impl Sandbox {
    /// A fresh fixture workspace and a home holding the config.
    fn new(settings: &Settings) -> Self {
        let workspace = tempfile::tempdir().expect("a workspace");
        let root = dunce::canonicalize(workspace.path()).expect("the workspace");
        fixture::write_fixture(&root);
        let home = tempfile::tempdir().expect("a home");
        let lulu_home = home.path().join(".lulu");
        std::fs::create_dir_all(&lulu_home).expect("the home's .lulu");
        std::fs::write(lulu_home.join("config.yaml"), render_config(settings)).expect("the config");
        Self {
            _workspace: workspace,
            root,
            home,
        }
    }

    /// The model requests the run logged, from the home's daily logs.
    fn requests(&self) -> Vec<log::RequestLine> {
        log::read_requests(self.home.path())
    }

    /// The `edit` calls that failed, from the workspace's session journal.
    fn failed_edits(&self) -> usize {
        journal::failed_edits(&self.root)
    }
}

/// Run one task once, in a fresh workspace and home.
fn run_once(task: &Task, settings: &Settings) -> RunResult {
    let sandbox = Sandbox::new(settings);
    (task.extra)(&sandbox.root);
    let (root, home) = (&sandbox.root, &sandbox.home);

    let stdout = home.path().join("stdout.txt");
    let stderr = home.path().join("stderr.txt");
    let started = Instant::now();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lulu"));
    in_own_group(&mut command);
    let child = command
        .args(["--permission-mode", "bypass", "-1", task.prompt])
        .current_dir(root)
        .envs(common::home_env(home.path()))
        // The Keychain is not scoped by HOME: without this the boot would
        // move the throwaway config's key into the developer's real keyring.
        .env("LULU_KEYRING", "memory")
        // The model's own `cargo test` must find the real toolchain.
        .env(
            "RUSTUP_HOME",
            std::env::var_os("RUSTUP_HOME").unwrap_or_else(|| real_home().join(".rustup").into()),
        )
        .env(
            "CARGO_HOME",
            std::env::var_os("CARGO_HOME").unwrap_or_else(|| real_home().join(".cargo").into()),
        )
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_MANIFEST_DIR")
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&stdout).expect("stdout file"))
        .stderr(std::fs::File::create(&stderr).expect("stderr file"))
        .spawn()
        .expect("run lulu");
    let mut run = RunGroup(child);

    let status = loop {
        if let Some(status) = run.0.try_wait().expect("wait for lulu") {
            break Some(status);
        }
        if started.elapsed() > RUN_TIMEOUT {
            break None;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    drop(run);
    let wall_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let answer = std::fs::read_to_string(&stdout).unwrap_or_default();
    let requests = sandbox.requests();
    let failed_edits = sandbox.failed_edits();

    let failure = match status {
        None => Some("timed out".to_string()),
        Some(status) if !status.success() => {
            let errors = std::fs::read_to_string(&stderr).unwrap_or_default();
            let last = errors.lines().last().unwrap_or("").to_string();
            Some(format!("lulu exited {status}: {last}"))
        }
        Some(_) => (task.check)(root, &answer).err(),
    };
    RunResult {
        task: task.name,
        failure,
        requests,
        failed_edits,
        wall_ms,
    }
}

/// The tasks to run: the default four, or the `PROMPTBENCH_TASKS` subset,
/// which may also name a task outside the default table (`wide`).
fn selected_tasks() -> Vec<Task> {
    let Ok(wanted) = std::env::var("PROMPTBENCH_TASKS") else {
        return fixture::tasks();
    };
    let wanted: Vec<&str> = wanted.split(',').map(str::trim).collect();
    let chosen: Vec<Task> = fixture::tasks()
        .into_iter()
        .chain(wide::tasks())
        .filter(|task| wanted.contains(&task.name))
        .collect();
    assert!(
        !chosen.is_empty(),
        "PROMPTBENCH_TASKS names no task: {wanted:?}"
    );
    chosen
}

#[test]
#[ignore = "needs a model; run with `just promptbench`"]
fn promptbench() {
    let runs: usize = std::env::var("PROMPTBENCH_RUNS")
        .ok()
        .and_then(|runs| runs.parse().ok())
        .unwrap_or(3);
    let settings = Settings::from_env();
    println!(
        "── promptbench: {} on {} (window {}), {runs} run(s) a task{}",
        settings.model_id,
        settings.base_url,
        settings.window,
        if settings.instructions.is_some() {
            ", with PROMPTBENCH_INSTRUCTIONS"
        } else {
            ""
        }
    );

    let mut results = Vec::new();
    for task in &selected_tasks() {
        for run in 1..=runs {
            let result = run_once(task, &settings);
            println!(
                "── {} {run}/{runs}: {} ({} requests, {} failed edits, {} s)",
                task.name,
                result
                    .failure
                    .as_deref()
                    .map_or("PASS".to_string(), |why| format!("FAIL: {why}")),
                result.requests.len(),
                result.failed_edits,
                result.wall_ms / 1000
            );
            for (at, request) in result.requests.iter().enumerate() {
                println!(
                    "     request {}: {} input, {} cached, {} ms to the first token, {} ms in all",
                    at + 1,
                    request.input_tokens,
                    request.cached_tokens,
                    request
                        .first_token_ms
                        .map_or("?".to_string(), |ms| ms.to_string()),
                    request.total_ms
                );
            }
            results.push(result);
        }
    }
    println!("\n{}", report::table(&results));
    assert!(
        results.iter().any(|result| !result.requests.is_empty()),
        "no model request was logged in any run: is the server at {} up, and did lulu start?",
        settings.base_url
    );
}

#[test]
fn the_config_names_the_model_the_window_and_info_logging() {
    let settings = Settings {
        model_id: "m:1".to_string(),
        base_url: "http://localhost:1/v1".to_string(),
        window: 8192,
        instructions: None,
    };
    let config: serde_yaml::Value =
        serde_yaml::from_str(&render_config(&settings)).expect("the config is YAML");
    assert_eq!(config["model"]["provider"], "openai");
    assert_eq!(config["model"]["id"], "m:1");
    assert_eq!(
        config["providers"]["openai"]["models"]["m:1"]["context_window"],
        8192
    );
    assert_eq!(config["logger"]["level"], "info");
    assert!(config.get("instructions").is_none());

    let with = Settings {
        instructions: Some("- Only this.".to_string()),
        ..settings
    };
    let config: serde_yaml::Value =
        serde_yaml::from_str(&render_config(&with)).expect("the config is YAML");
    assert_eq!(config["instructions"], "- Only this.");
}

#[test]
fn the_four_tasks_have_distinct_names_and_prompts() {
    let tasks = fixture::tasks();
    let names: Vec<&str> = tasks.iter().map(|task| task.name).collect();
    assert_eq!(names, ["edit", "fix", "rename", "question"]);
    assert!(tasks.iter().all(|task| !task.prompt.is_empty()));
}

#[test]
fn a_run_is_read_from_the_directory_lulu_leaves_each_thing_in() {
    let settings = Settings {
        model_id: "m:1".to_string(),
        base_url: "http://localhost:1/v1".to_string(),
        window: 8192,
        instructions: None,
    };
    let sandbox = Sandbox::new(&settings);
    // The journal goes in the workspace, the request log in the home.
    journal::record_tool(&sandbox.root, "one", "edit", true);
    let logs = sandbox.home.path().join(".lulu").join("logs");
    std::fs::create_dir_all(&logs).expect("logs");
    let line = r#"{"fields":{"input_tokens":1,"cached_tokens":0,"output_tokens":1,"total_ms":2},"target":"model::request"}"#;
    std::fs::write(logs.join("lulu.log.2026-10-08"), format!("{line}\n")).expect("a log");

    assert_eq!(sandbox.failed_edits(), 1);
    assert_eq!(sandbox.requests().len(), 1);
}
