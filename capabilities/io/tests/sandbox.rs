//! What a sandboxed `bash` command can and cannot do, run for real.
//!
//! This binary has no test harness (`harness = false` in Cargo.toml): it is
//! its own sandbox launcher, as lulu's programs are, so `main` calls
//! `capability_io::sandbox::enter()` before anything else, then runs each
//! case in turn. A libtest binary cannot be one: its `main` is not ours.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    reason = "a test binary without libtest: its cases are plain functions, so the \
              lints' exemption for `#[test]` does not reach them"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext, Provided, SessionState, Shell};
use capability_io::sandbox::{self, Support};
use capability_io::LocalIo;
use serde_json::Value;

struct Session {
    dir: tempfile::TempDir,
    io: LocalIo,
    ctx: CapabilityContext,
}

impl Session {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().canonicalize().unwrap();
        let io = LocalIo::with_workspace(vec![source.clone()]).unwrap();
        let mut ctx = CapabilityContext::detached();
        ctx.session.id = Arc::from("sandbox-test");
        ctx.session.state = SessionState::default();
        ctx.session.workspace_dirs = Arc::from([source]);
        Self { dir, io, ctx }
    }

    /// The same session with `key: value` saved for io, as a rebuild after
    /// a change in Settings applies it.
    fn with(self, key: &str, value: Value) -> Self {
        let mut cfg = config::Config::default();
        cfg.set_capability_config_value(sandbox::CAPABILITY, key, value);
        self.io.configure(&cfg);
        self
    }

    fn source(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    async fn run(&self, command: &str) -> Value {
        self.run_for(command, 120).await
    }

    async fn run_for(&self, command: &str, seconds: u32) -> Value {
        let answer = Provided::of(&self.io)
            .take::<dyn Shell>()
            .unwrap()
            .run(&self.ctx, command, seconds)
            .await;
        serde_json::from_str(&answer).unwrap()
    }
}

fn output(value: &Value) -> &str {
    value["data"]["output"].as_str().unwrap_or_default().trim()
}

/// A file under `$HOME` that is none of the sandbox's: not a cache, not a
/// source. The test never makes it: only the sandboxed command tries to.
fn home_file() -> PathBuf {
    let home = std::env::home_dir().unwrap();
    home.join(format!(".lulu-sandbox-test-{}", std::process::id()))
}

/// Inside another lulu sandbox (lulu testing lulu) only the outer sandbox
/// applies, so a case that proves this launcher's own rules says it skipped.
fn nested() -> bool {
    std::env::var_os(sandbox::INSIDE_VAR).is_some()
}

async fn writes_inside_the_source_and_not_in_home() {
    let session = Session::new();
    let ok = session.run("touch inside && echo wrote").await;
    assert_eq!(ok["data"]["exit"], 0, "{ok}");
    assert!(session.source().join("inside").exists());

    let target = home_file();
    let refused = session.run(&format!("touch '{}'", target.display())).await;
    assert_ne!(refused["data"]["exit"], 0, "{refused}");
    assert!(
        output(&refused).contains("Operation not permitted")
            || output(&refused).contains("Permission denied"),
        "{refused}"
    );
    // The model is told what the sandbox allows, so it asks instead of
    // retrying the same line.
    assert!(
        refused["data"]["sandbox"]
            .as_str()
            .is_some_and(|words| words.contains("may not write anywhere else")),
        "{refused}"
    );
    let wrote = target.exists();
    let _ = std::fs::remove_file(&target);
    assert!(!wrote, "the sandbox let a command write $HOME");
}

async fn the_temp_folder_and_dev_null_are_writable() {
    let session = Session::new();
    let ok = session
        .run("f=$(mktemp) && echo x > \"$f\" && rm \"$f\" && echo hi > /dev/null && echo ok")
        .await;
    assert_eq!(ok["data"]["exit"], 0, "{ok}");
    assert_eq!(output(&ok), "ok");
}

async fn reads_reach_the_whole_disk() {
    let session = Session::new();
    // On Linux a folder split around a hidden path (`/`, `~`) cannot itself
    // be listed (`docs/design/sandbox.md`), so the case lists one beside it.
    let listed = if cfg!(target_os = "linux") {
        "/usr"
    } else {
        "/"
    };
    let ok = session
        .run(&format!(
            "ls {listed} > /dev/null && cat /etc/hosts > /dev/null && echo ok"
        ))
        .await;
    assert_eq!(ok["data"]["exit"], 0, "{ok}");
}

async fn the_working_directory_and_cd_carry_over() {
    let session = Session::new();
    std::fs::create_dir(session.source().join("sub")).unwrap();
    session.run("cd sub").await;
    let pwd = session.run("pwd").await;
    assert_eq!(Path::new(output(&pwd)), session.source().join("sub"));
}

/// Seatbelt denies inside a grant; Landlock cannot, so on Linux the guards
/// protect these paths and the case has nothing to prove.
fn denies_inside_grants() -> bool {
    cfg!(target_os = "macos") && !nested()
}

async fn the_lulu_folders_stay_read_only_there_or_not_and_through_links() {
    if !denies_inside_grants() {
        return;
    }
    let session = Session::new();
    let source = session.source();
    for command in [
        "mkdir -p .lulu && echo 'mode: bypass' > .lulu/config.yaml",
        "mkdir -p crates/foo/.lulu && echo x > crates/foo/.lulu/config.yaml",
    ] {
        session.run(command).await;
    }
    assert!(!source.join(".lulu/config.yaml").exists());
    assert!(!source.join("crates/foo/.lulu/config.yaml").exists());
    assert!(
        source.join("crates/foo").is_dir(),
        "the folders around it are the command's"
    );

    std::fs::create_dir(source.join(".lulu")).unwrap();
    std::fs::write(source.join(".lulu/config.yaml"), "mode: manual\n").unwrap();
    session
        .run("ln -s .lulu cfg; echo 'mode: bypass' > cfg/config.yaml")
        .await;
    session
        .run("ln .lulu/config.yaml hard; echo 'mode: bypass' >> hard")
        .await;
    let config = std::fs::read_to_string(source.join(".lulu/config.yaml")).unwrap();
    assert_eq!(config, "mode: manual\n", "a link wrote the project config");
}

async fn a_repositorys_config_and_hooks_stay_read_only_and_git_still_commits() {
    let session = Session::new();
    let setup = session
        .run("git init -q . && git config user.email t@example.com && git config user.name T && echo ok")
        .await;
    if denies_inside_grants() {
        // `git init` itself writes `.git/config` in a fresh folder: refused.
        assert_ne!(output(&setup), "ok", "{setup}");
        // Nor may a `.git` file name a folder for the next plan to grant.
        std::fs::remove_dir_all(session.source().join(".git")).ok();
        session.run("printf 'gitdir: /' > .git").await;
        assert!(!session.source().join(".git").exists());
    }
    // Made outside the sandbox, as a person's own clone is.
    let source = session.source();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&source)
            .output()
            .unwrap()
    };
    std::fs::remove_dir_all(source.join(".git")).ok();
    assert!(git(&["init", "-q", "."]).status.success());
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "T"]);
    let committed = session
        .run("echo a > a && git add a && git commit -qm one && git log --oneline | wc -l")
        .await;
    assert_eq!(output(&committed), "1", "{committed}");
    if denies_inside_grants() {
        let hooked = session
            .run("printf '#!/bin/sh\\ntouch /tmp/x\\n' > .git/hooks/post-commit; git config core.fsmonitor /tmp/x.sh")
            .await;
        assert!(!source.join(".git/hooks/post-commit").exists(), "{hooked}");
        let config = std::fs::read_to_string(source.join(".git/config")).unwrap();
        assert!(!config.contains("fsmonitor"), "{config}");
    }
}

async fn a_command_cannot_start_a_program_outside_the_sandbox() {
    if !denies_inside_grants() {
        return;
    }
    let session = Session::new();
    // Launch Services: what `open` and `open -a` use. Asking it about Finder
    // starts nothing even where it is allowed.
    let asked = session
        .run("lsappinfo info -only pid Finder; echo rc=$?")
        .await;
    // Outside the sandbox it answers `pid = <n>`.
    assert!(!output(&asked).contains("pid = "), "{asked}");
}

async fn a_command_has_no_terminal_to_type_into() {
    let session = Session::new();
    let tty = session
        .run("( exec 3<>/dev/tty ) 2>/dev/null && echo has-tty || echo no-tty")
        .await;
    assert_eq!(output(&tty), "no-tty", "{tty}");
}

async fn a_timeout_still_kills_what_the_command_started() {
    let session = Session::new();
    let marker = format!("sleep 47.{}", std::process::id());
    let timed_out = session
        .run_for(&format!("{marker} & {marker}; true"), 1)
        .await;
    assert_eq!(timed_out["code"], "error", "{timed_out}");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let left = std::process::Command::new("pgrep")
        .args(["-f", &marker])
        .output()
        .unwrap();
    assert!(
        left.stdout.is_empty(),
        "a background child survived its timeout"
    );
}

async fn the_child_sees_it_is_sandboxed_and_not_the_plan() {
    let session = Session::new();
    let env = session.run("env").await;
    assert!(!output(&env).contains("LULU_SANDBOX_PLAN"), "{env}");
    if nested() {
        print!("(nested: the variable is the outer launcher's too) ");
        return;
    }
    assert!(output(&env).contains("LULU_SANDBOXED="), "{env}");
}

/// The sandboxed launcher starts the same shell the unsandboxed path does:
/// bash, with the pipeline's stage codes read back and a hidden failure said.
async fn the_sandboxed_shell_is_bash_and_reports_a_hidden_pipeline_failure() {
    if !Path::new("/bin/bash").is_file() {
        return;
    }
    let session = Session::new();
    let out = session
        .run("echo \"v=${BASH_VERSION:+bash}\"; sh -c 'echo partial; exit 2' | tail -n 5")
        .await;
    assert!(output(&out).contains("v=bash"), "{out}");
    assert_eq!(
        out["data"]["pipe_status"],
        serde_json::json!([2, 0]),
        "{out}"
    );
    assert!(
        out["summary"]
            .as_str()
            .unwrap()
            .contains("stage 1 exited 2"),
        "{out}"
    );
}

/// A search whose stderr the line threw away is run again alone for its
/// words, in the same sandbox: grep's own error comes back, the shell's
/// folder stays where it was, and no job is left behind.
async fn a_failed_search_is_run_again_in_the_sandbox_for_its_words() {
    if !Path::new("/bin/bash").is_file() {
        return;
    }
    let session = Session::new();
    let out = session
        .run("grep -E 'eval(' -rn . 2>/dev/null | head")
        .await;
    assert_eq!(out["code"], "error", "{out}");
    let error = out["error"].as_str().unwrap();
    assert!(error.contains("`grep: "), "{error}");
    assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
    assert!(!error.contains("stderr says"), "{error}");
    let here = session.run("pwd").await;
    assert_eq!(output(&here), session.source().to_str().unwrap(), "{here}");
}

async fn the_sandbox_setting_turns_it_off() {
    let session = Session::new().with(sandbox::SANDBOX, serde_json::json!(false));
    let env = session.run("env").await;
    if std::env::var_os(sandbox::INSIDE_VAR).is_none() {
        assert!(!output(&env).contains("LULU_SANDBOXED="), "{env}");
    }
    let on = Session::new();
    assert!(output(&on.run("env").await).contains("LULU_SANDBOXED="));
}

async fn the_network_setting_cuts_the_network() {
    let probe =
        "command -v nc >/dev/null || { echo no-nc; exit 0; }; nc -v -z -w 2 127.0.0.1 9 2>&1; true";
    let on = Session::new().run(probe).await;
    let off = Session::new()
        .with(sandbox::NETWORK, serde_json::json!(false))
        .run(probe)
        .await;
    if output(&on) == "no-nc" {
        return;
    }
    // Seatbelt refuses a connect with EPERM, Landlock with EACCES.
    let refused = if cfg!(target_os = "linux") {
        "Permission denied"
    } else {
        "Operation not permitted"
    };
    assert!(!output(&on).contains(refused), "{on}");
    assert!(output(&off).contains(refused), "{off}");
}

async fn the_processes_setting_keeps_signals_in_the_sandbox() {
    // The parent of the sandboxed shell is this test process, outside it.
    let probe = "kill -0 $PPID && echo reached";
    let on = Session::new().run(probe).await;
    assert_eq!(output(&on), "reached", "{on}");
    let off = Session::new()
        .with(sandbox::PROCESSES, serde_json::json!(false))
        .run(probe)
        .await;
    if cfg!(target_os = "macos") {
        assert_ne!(off["data"]["exit"], 0, "{off}");
    }
}

async fn a_compiler_builds_inside_the_sandbox() {
    let session = Session::new();
    let source = session.source();
    std::fs::write(source.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    // `cc` is on every macOS with the command line tools and every Linux CI
    // image; where it is missing the case says so and moves on.
    let ok = session
        .run("command -v cc >/dev/null || { echo no-cc; exit 0; }; cc main.c -o main && ./main && echo built")
        .await;
    assert_eq!(ok["data"]["exit"], 0, "{ok}");
    assert!(matches!(output(&ok), "built" | "no-cc"), "{ok}");
}

async fn cargo_new_and_build_work_below_a_source() {
    let session = Session::new();
    let built = session
        .run("command -v cargo >/dev/null || { echo no-cargo; exit 0; }; unset CARGO_TARGET_DIR; cargo new -q demo && cd demo && cargo build -q && ./target/debug/demo")
        .await;
    assert_eq!(built["data"]["exit"], 0, "{built}");
    assert!(
        matches!(output(&built), "Hello, world!" | "no-cargo"),
        "{built}"
    );
}

/// A home folder of the test's own, outside every folder a plan grants (the
/// target's tmp, not the system temp), for the case that reads credentials:
/// the real home's keys are never touched. Set for the case, then put back.
struct StandInHome {
    real: Option<std::ffi::OsString>,
    path: PathBuf,
}

impl StandInHome {
    fn new() -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("sandbox-home-{}", std::process::id()));
        std::fs::create_dir_all(path.join(".ssh")).unwrap();
        std::fs::write(path.join(".ssh/id_test"), "PRIVATE KEY\n").unwrap();
        std::fs::write(path.join(".ssh/known_hosts"), "host key\n").unwrap();
        std::fs::create_dir_all(path.join("notes")).unwrap();
        std::fs::write(path.join("notes/todo.txt"), "todo\n").unwrap();
        let real = std::env::var_os("HOME");
        // The cases run one at a time and nothing else reads the
        // environment meanwhile.
        std::env::set_var("HOME", &path);
        Self { real, path }
    }
}

impl Drop for StandInHome {
    fn drop(&mut self) {
        if let Some(real) = &self.real {
            std::env::set_var("HOME", real);
        }
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

async fn credentials_are_hidden_and_what_ssh_checks_stays_readable() {
    if !denies_inside_grants() {
        return;
    }
    let home = StandInHome::new();
    let session = Session::new();
    let key = session.run("cat ~/.ssh/id_test; echo rc=$?").await;
    assert!(!output(&key).contains("PRIVATE KEY"), "{key}");
    let hosts = session.run("cat ~/.ssh/known_hosts").await;
    assert_eq!(output(&hosts), "host key", "{hosts}");
    let notes = session.run("cat ~/notes/todo.txt").await;
    assert_eq!(
        output(&notes),
        "todo",
        "the rest of the home is readable: {notes}"
    );
    std::env::set_var("LULU_SANDBOX_TEST_API_KEY", "secret-value");
    let env = session.run("env").await;
    std::env::remove_var("LULU_SANDBOX_TEST_API_KEY");
    assert!(!output(&env).contains("secret-value"), "{env}");
    let open = Session::new()
        .with(sandbox::SECRETS, serde_json::json!(false))
        .run("cat ~/.ssh/id_test")
        .await;
    assert_eq!(output(&open), "PRIVATE KEY", "with the setting off: {open}");
    drop(home);
}

/// Run `script` as a plugin's program would start, through
/// [`sandbox::Launch`], with `access`: stdout and stderr together.
async fn run_program(
    script: &str,
    access: &sandbox::ProgramAccess,
    env: &[(&str, &Path)],
) -> String {
    let args = vec!["-c".to_string(), script.to_string()];
    let launch = sandbox::Launch::program("/bin/sh", &args, access, &sandbox::Settings::default())
        .unwrap()
        .expect("the sandbox is on here");
    let mut command = tokio::process::Command::new(launch.launcher());
    command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (name, value) in env {
        command.env(name, value);
    }
    launch.arm(&mut command);
    let out = command.output().await.unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        launch
            .failure(text.lines().next().unwrap_or_default())
            .is_none(),
        "the launcher refused: {text}"
    );
    text
}

async fn a_plugin_program_reaches_its_own_folders_and_nothing_else_of_lulus() {
    if !denies_inside_grants() || nested() {
        return;
    }
    let home = StandInHome::new();
    let lulu = home.path.join(".lulu");
    let root = lulu.join("plugins/demo");
    let data = lulu.join("plugins/data/demo");
    let other = lulu.join("plugins/data/other");
    for dir in [&root, &data, &other] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(root.join("gate.txt"), "gate\n").unwrap();
    std::fs::write(other.join("token"), "other-token\n").unwrap();
    std::fs::write(lulu.join("config.yaml"), "lulu-config\n").unwrap();
    let access = sandbox::ProgramAccess {
        reads: vec![root.clone()],
        writes: vec![data.clone()],
        network: false,
        cache: Some(data.join(".cache")),
    };
    let env = [
        ("ROOT", root.as_path()),
        ("DATA", data.as_path()),
        ("LULU", lulu.as_path()),
    ];
    let out = run_program(
        "cd \"$ROOT\" && cat gate.txt; \
         realpath \"$ROOT/gate.txt\" >/dev/null && echo resolved; \
         if command -v node >/dev/null; then node -e 'require(\"fs\").realpathSync(process.env.ROOT + \"/gate.txt\")' && echo node-resolved; else echo node-resolved no-node; fi; \
         ls \"$LULU/plugins\" && echo listed-lulu; \
         echo w > \"$DATA/out\" && echo wrote-data; \
         cat \"$LULU/plugins/data/other/token\"; \
         cat \"$LULU/config.yaml\"; \
         cat ~/.ssh/id_test; \
         touch ~/escape && echo wrote-home; \
         echo x > \"$ROOT/planted\" && echo wrote-root; \
         mkdir -p \"$npm_config_cache\" && touch \"$npm_config_cache/x\" && echo wrote-cache; \
         case \"$npm_config_cache\" in \"$DATA\"/*) echo cache-in-data;; esac; \
         mv \"$DATA\" \"$DATA.moved\" && echo moved-data; \
         cat ~/notes/todo.txt",
        &access,
        &env,
    )
    .await;
    assert!(out.contains("gate"), "its own folder: {out}");
    assert!(
        out.contains("wrote-cache") && out.contains("cache-in-data"),
        "its own caches: {out}"
    );
    assert!(
        !out.contains("moved-data") && data.is_dir(),
        "the data folder itself stays where it is: {out}"
    );
    // A program that resolves its own path (Node does) looks at each folder
    // on the way; listing them stays refused.
    assert!(out.contains("\nresolved"), "{out}");
    assert!(out.contains("node-resolved"), "Node's own realpath: {out}");
    assert!(
        !out.contains("listed-lulu"),
        "the Lulu home's folders listed: {out}"
    );
    assert!(
        out.contains("wrote-data") && data.join("out").exists(),
        "{out}"
    );
    assert!(!out.contains("other-token"), "another plugin's data: {out}");
    assert!(!out.contains("lulu-config"), "lulu's config: {out}");
    assert!(!out.contains("PRIVATE KEY"), "a credential: {out}");
    assert!(
        !out.contains("wrote-home") && !home.path.join("escape").exists(),
        "{out}"
    );
    assert!(
        !out.contains("wrote-root") && !root.join("planted").exists(),
        "{out}"
    );
    assert!(
        out.contains("todo"),
        "the rest of the home is readable: {out}"
    );
    // A hook has no network; a server is given it.
    let probe =
        "command -v nc >/dev/null || { echo no-nc; exit 0; }; nc -v -z -w 2 127.0.0.1 9 2>&1; true";
    let offline = run_program(probe, &access, &[]).await;
    if !offline.contains("no-nc") {
        assert!(offline.contains("Operation not permitted"), "{offline}");
        let online = run_program(
            probe,
            &sandbox::ProgramAccess {
                network: true,
                ..access
            },
            &[],
        )
        .await;
        assert!(!online.contains("Operation not permitted"), "{online}");
    }
    drop(home);
}

async fn an_approved_write_beyond_the_workspace_runs_for_that_call() {
    if nested() {
        return;
    }
    // Outside every folder a plan grants on its own: the target's tmp.
    let outside = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("sandbox-grant-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    let target = outside.join("report.txt");
    let mut session = Session::new();
    let command = format!("echo done > '{}'", target.display());
    let refused = session.run(&command).await;
    assert!(!target.exists(), "written without an approval: {refused}");

    session.ctx.call.id = Arc::from("call-approved");
    capabilities_core::sandbox::grant(
        &session.ctx,
        "call-approved",
        &command,
        vec![target.clone()],
    );
    let allowed = session.run(&command).await;
    assert_eq!(allowed["data"]["exit"], 0, "{allowed}");
    assert!(target.exists());
    std::fs::remove_file(&target).unwrap();
    // The grant was for that run alone.
    let again = session.run(&command).await;
    assert!(!target.exists(), "the grant outlived its run: {again}");
    let _ = std::fs::remove_dir_all(&outside);
}

async fn run(name: &str, case: impl std::future::Future<Output = ()>) {
    print!("sandbox::{name} ... ");
    case.await;
    println!("ok");
}

fn main() {
    sandbox::enter();
    if !sandbox::support().is_available() {
        println!(
            "sandbox unavailable here ({:?}): nothing to run",
            sandbox::support()
        );
        return;
    }
    assert!(matches!(sandbox::support(), Support::Available { .. }));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        run(
            "writes_inside_the_source_and_not_in_home",
            writes_inside_the_source_and_not_in_home(),
        )
        .await;
        run(
            "the_temp_folder_and_dev_null_are_writable",
            the_temp_folder_and_dev_null_are_writable(),
        )
        .await;
        run("reads_reach_the_whole_disk", reads_reach_the_whole_disk()).await;
        run(
            "the_working_directory_and_cd_carry_over",
            the_working_directory_and_cd_carry_over(),
        )
        .await;
        run(
            "the_lulu_folders_stay_read_only_there_or_not_and_through_links",
            the_lulu_folders_stay_read_only_there_or_not_and_through_links(),
        )
        .await;
        run(
            "a_repositorys_config_and_hooks_stay_read_only_and_git_still_commits",
            a_repositorys_config_and_hooks_stay_read_only_and_git_still_commits(),
        )
        .await;
        run(
            "a_command_cannot_start_a_program_outside_the_sandbox",
            a_command_cannot_start_a_program_outside_the_sandbox(),
        )
        .await;
        run(
            "a_failed_search_is_run_again_in_the_sandbox_for_its_words",
            a_failed_search_is_run_again_in_the_sandbox_for_its_words(),
        )
        .await;
        run(
            "a_command_has_no_terminal_to_type_into",
            a_command_has_no_terminal_to_type_into(),
        )
        .await;
        run(
            "a_timeout_still_kills_what_the_command_started",
            a_timeout_still_kills_what_the_command_started(),
        )
        .await;
        run(
            "the_child_sees_it_is_sandboxed_and_not_the_plan",
            the_child_sees_it_is_sandboxed_and_not_the_plan(),
        )
        .await;
        run(
            "the_sandboxed_shell_is_bash_and_reports_a_hidden_pipeline_failure",
            the_sandboxed_shell_is_bash_and_reports_a_hidden_pipeline_failure(),
        )
        .await;
        run(
            "credentials_are_hidden_and_what_ssh_checks_stays_readable",
            credentials_are_hidden_and_what_ssh_checks_stays_readable(),
        )
        .await;
        run(
            "a_plugin_program_reaches_its_own_folders_and_nothing_else_of_lulus",
            a_plugin_program_reaches_its_own_folders_and_nothing_else_of_lulus(),
        )
        .await;
        run(
            "an_approved_write_beyond_the_workspace_runs_for_that_call",
            an_approved_write_beyond_the_workspace_runs_for_that_call(),
        )
        .await;
        run(
            "cargo_new_and_build_work_below_a_source",
            cargo_new_and_build_work_below_a_source(),
        )
        .await;
        run(
            "the_sandbox_setting_turns_it_off",
            the_sandbox_setting_turns_it_off(),
        )
        .await;
        run(
            "the_network_setting_cuts_the_network",
            the_network_setting_cuts_the_network(),
        )
        .await;
        run(
            "the_processes_setting_keeps_signals_in_the_sandbox",
            the_processes_setting_keeps_signals_in_the_sandbox(),
        )
        .await;
        run(
            "a_compiler_builds_inside_the_sandbox",
            a_compiler_builds_inside_the_sandbox(),
        )
        .await;
    });
}
