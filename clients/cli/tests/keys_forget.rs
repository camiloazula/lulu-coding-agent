//! `lulu keys forget` end to end: the real binary, always with
//! `LULU_KEYRING=memory` (a fresh, empty store in the process) or
//! `unavailable`, a throwaway `HOME` and no network. Neither ever reaches the
//! OS keyring, and the entries a real run would remove are covered in the unit
//! tests over `MemoryStore`.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};

/// `lulu` with a throwaway `HOME` (never unset: lulu would fall back to the
/// real one) and the keyring off.
fn lulu(real_home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lulu"));
    command
        .env("LULU_KEYRING", "memory")
        .env_remove("LULU_HOME")
        .envs(common::home_env(real_home))
        .current_dir(real_home);
    command
}

/// Run `command` with `stdin` as its input (`None`: nothing, closed).
fn run(mut command: Command, stdin: Option<&str>) -> Output {
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    let mut child = command.spawn().expect("spawn lulu");
    if let Some(text) = stdin {
        child
            .stdin
            .take()
            .expect("a piped stdin")
            .write_all(text.as_bytes())
            .expect("write the answer");
    }
    child.wait_with_output().expect("lulu finishes")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn describe(output: &Output) -> String {
    format!(
        "{:?}\nstdout: {}\nstderr: {}",
        output.status,
        stdout(output),
        stderr(output)
    )
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("exited with a code")
}

fn service_of(home: &Path) -> String {
    format!(
        "lulu-coding-agent:{}",
        dunce::canonicalize(home)
            .expect("the home exists")
            .display()
    )
}

/// What `dir` holds, recursively, with file contents: to prove a run left it
/// as it was.
fn snapshot(dir: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn walk(dir: &Path, base: &Path, into: &mut Vec<(String, Option<Vec<u8>>)>) {
        for entry in std::fs::read_dir(dir).expect("read the directory") {
            let path = entry.expect("an entry").path();
            let name = path
                .strip_prefix(base)
                .expect("under the base")
                .display()
                .to_string();
            if path.is_dir() {
                into.push((name, None));
                walk(&path, base, into);
            } else {
                into.push((name, Some(std::fs::read(&path).expect("read the file"))));
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

/// A service that is not lulu's is refused with exit 2 before anything is
/// asked or removed, and `--service` cannot be mixed with `--home`.
#[test]
fn a_foreign_service_is_refused_with_exit_2() {
    let real_home = tempfile::tempdir().expect("a home");
    for service in [
        "com.apple.account",
        "lulu-coding-agent",
        "lulu-coding-agent:",
    ] {
        let mut command = lulu(real_home.path());
        command.args(["keys", "forget", "--yes", "--service", service, "Groq"]);
        let output = run(command, None);
        assert_eq!(code(&output), 2, "{service}: {}", describe(&output));
        assert!(
            stderr(&output).contains("refusing the service"),
            "{service}: {}",
            describe(&output)
        );
        assert!(stdout(&output).is_empty(), "{}", describe(&output));
    }

    let mut command = lulu(real_home.path());
    command.args([
        "--home",
        "/elsewhere",
        "keys",
        "forget",
        "--yes",
        "--service",
        "lulu-coding-agent:/x",
    ]);
    let output = run(command, None);
    assert_eq!(code(&output), 2, "{}", describe(&output));
    assert!(
        stderr(&output).contains("--service"),
        "{}",
        describe(&output)
    );

    // An invalid provider name is a usage error, also 2.
    let mut command = lulu(real_home.path());
    command.args(["keys", "forget", "--yes", "a:b"]);
    let output = run(command, None);
    assert_eq!(code(&output), 2, "{}", describe(&output));

    // Nothing was created in the real home.
    assert!(snapshot(real_home.path()).is_empty());
}

/// `--yes` is the only way through without a terminal: a piped answer (even a
/// `y`) or a closed stdin removes nothing and says how to go ahead. In memory
/// mode the command says first that no keyring is involved, and an entry it
/// only asked the keyring to forget is not counted as removed.
#[test]
fn without_a_terminal_only_yes_goes_ahead() {
    let real_home = tempfile::tempdir().expect("a home");
    let service = "lulu-coding-agent:/a/sandbox/that/is/gone";
    let forget = |extra: &[&str], stdin: Option<&str>| {
        let mut command = lulu(real_home.path());
        command.args(["keys", "forget", "--service", service]);
        command.args(extra);
        command.arg("Groq");
        run(command, stdin)
    };

    for stdin in [Some("y\n"), Some("yes\n"), Some("n\n"), None] {
        let output = forget(&[], stdin);
        assert_eq!(code(&output), 1, "{stdin:?}: {}", describe(&output));
        let text = stdout(&output);
        assert!(
            text.contains("stdin is not a terminal")
                && text.contains("Pass --yes to remove entries without asking"),
            "{stdin:?}: {text}"
        );
        assert!(!text.contains("asked the keyring"), "{stdin:?}: {text}");
    }

    let output = forget(&["--yes"], None);
    assert_eq!(code(&output), 0, "{}", describe(&output));
    let text = stdout(&output);
    assert!(
        text.starts_with("LULU_KEYRING=memory: the OS keyring is not touched\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!("Keyring service: {service}")),
        "{text}"
    );
    assert!(!text.contains("[y/N]"), "{text}");
    assert!(
        text.contains("asked the keyring to forget provider:Groq"),
        "{text}"
    );
    assert!(
        text.contains("Done: 1 asked (not known to exist), 0 failed."),
        "{text}"
    );
    assert!(
        !text.contains(" removed,") && !text.contains("  removed "),
        "{text}"
    );

    assert!(snapshot(real_home.path()).is_empty());
}

/// A `LULU_KEYRING` this build does not know is refused with exit 2 before
/// anything is listed or removed: it must not fall back to the OS keyring.
#[test]
fn an_unrecognised_keyring_setting_is_refused_with_exit_2() {
    let real_home = tempfile::tempdir().expect("a home");
    for typo in ["mem", "memory2"] {
        let mut command = lulu(real_home.path());
        command.env("LULU_KEYRING", typo).args([
            "keys",
            "forget",
            "--yes",
            "--service",
            "lulu-coding-agent:/x",
            "Groq",
        ]);
        let output = run(command, None);
        assert_eq!(code(&output), 2, "{typo}: {}", describe(&output));
        assert!(
            stderr(&output).contains(&format!("LULU_KEYRING={typo} is not recognised"))
                && stderr(&output).contains("refusing to touch the OS keyring"),
            "{typo}: {}",
            describe(&output)
        );
        assert!(stdout(&output).is_empty(), "{typo}: {}", describe(&output));
    }
}

/// `--home X` acts on X's service without creating X (or anything in it) and
/// without touching the home in force; the providers its config marks are
/// the ones it forgets.
#[test]
fn a_home_flag_acts_on_that_homes_service_and_creates_nothing() {
    let scratch = tempfile::tempdir().expect("a scratch dir");
    let real_home = scratch.path().join("real-home");
    let in_force = scratch.path().join("in-force");
    let sandbox = scratch.path().join("sandbox");
    for dir in [&real_home, &in_force, &sandbox] {
        std::fs::create_dir(dir).expect("a dir");
    }
    let config = "providers:\n  anthropic: {has_keyring_secret: true}\n  Local Ollama: {base_url: 'http://127.0.0.1:1', protocol: openai-compatible}\n";
    std::fs::write(sandbox.join("config.yaml"), config).expect("write the config");
    std::fs::write(
        in_force.join("config.yaml"),
        "providers:\n  openai: {has_keyring_secret: true}\n",
    )
    .expect("write the config");
    let before = (
        snapshot(&real_home),
        snapshot(&in_force),
        snapshot(&sandbox),
    );

    let mut command = lulu(&real_home);
    command
        .env("LULU_HOME", &in_force)
        .args(["--home"])
        .arg(&sandbox)
        .args(["keys", "forget", "--yes"]);
    let output = run(command, None);
    assert_eq!(code(&output), 0, "{}", describe(&output));
    // Memory mode cannot list, so the marks are what it has: the sandbox's own.
    let text = stdout(&output);
    assert!(
        text.contains(&format!("Keyring service: {}", service_of(&sandbox))),
        "{text}"
    );
    assert!(
        text.contains("asked the keyring to forget provider:anthropic"),
        "{text}"
    );
    assert!(
        !text.contains("openai") && !text.contains("Local Ollama"),
        "{text}"
    );
    assert_eq!(
        before,
        (
            snapshot(&real_home),
            snapshot(&in_force),
            snapshot(&sandbox)
        ),
        "no home was created, written or read into"
    );

    // A home that is gone (never created) is fine: its service comes from the
    // path, nothing is created, and with no marks and no listing it says what
    // to do.
    let gone = scratch.path().join("deleted/sandbox");
    let mut command = lulu(&real_home);
    command
        .args(["--home"])
        .arg(&gone)
        .args(["keys", "forget", "--yes"]);
    let output = run(command, None);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    let text = stdout(&output);
    let missing = dunce::canonicalize(scratch.path())
        .expect("the scratch dir")
        .join("deleted")
        .join("sandbox");
    assert!(
        text.contains(&format!(
            "Keyring service: lulu-coding-agent:{}",
            missing.display()
        )),
        "{text}"
    );
    assert!(text.contains("name the providers"), "{text}");
    assert!(
        !scratch.path().join("deleted").exists(),
        "the home was created"
    );
}

/// With no `--home` it is the home in force: `LULU_HOME`, else `~/.lulu`, and
/// neither is created.
#[test]
fn without_a_home_flag_it_is_the_home_in_force_and_creates_nothing() {
    let scratch = tempfile::tempdir().expect("a scratch dir");
    let real_home = scratch.path().join("real-home");
    let env_home = scratch.path().join("env-home");
    std::fs::create_dir(&real_home).expect("a dir");
    std::fs::create_dir(&env_home).expect("a dir");
    std::fs::write(
        env_home.join("config.yaml"),
        "providers:\n  Groq: {has_keyring_secret: true, base_url: 'http://127.0.0.1:2', protocol: openai-compatible}\n",
    )
    .expect("write the config");
    let before = snapshot(&env_home);

    let mut command = lulu(&real_home);
    command
        .env("LULU_HOME", &env_home)
        .args(["keys", "forget", "--yes"]);
    let output = run(command, None);
    let text = stdout(&output);
    assert!(
        text.contains(&format!("Keyring service: {}", service_of(&env_home))),
        "{}",
        describe(&output)
    );
    assert!(text.contains("provider:Groq"), "{text}");
    assert_eq!(snapshot(&env_home), before);
    assert!(snapshot(&real_home).is_empty());

    // The default home is `~/.lulu` of the (throwaway) HOME, not created.
    let command = {
        let mut command = lulu(&real_home);
        command.args(["keys", "forget", "--yes"]);
        command
    };
    let output = run(command, None);
    let text = stdout(&output);
    assert!(
        text.contains(&format!(
            "{}{}.lulu",
            service_of(&real_home),
            std::path::MAIN_SEPARATOR
        )),
        "{}",
        describe(&output)
    );
    assert!(!real_home.join(".lulu").exists(), "~/.lulu was created");
}

/// With no keyring (`unavailable`) it removes nothing and says so.
#[test]
fn with_no_keyring_it_removes_nothing_and_exits_1() {
    let real_home = tempfile::tempdir().expect("a home");
    let mut command = lulu(real_home.path());
    command.env("LULU_KEYRING", "unavailable");
    command.args([
        "keys",
        "forget",
        "--yes",
        "--service",
        "lulu-coding-agent:/x",
        "Groq",
    ]);
    let output = run(command, None);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(
        stdout(&output).contains("No OS keyring is available"),
        "{}",
        describe(&output)
    );
    assert!(snapshot(real_home.path()).is_empty());
}

/// The command is listed in the help, and its own help says what it does.
#[test]
fn the_help_names_the_command_and_its_options() {
    let real_home = tempfile::tempdir().expect("a home");
    let mut command = lulu(real_home.path());
    command.args(["keys", "forget", "--help"]);
    let output = run(command, None);
    assert_eq!(code(&output), 0, "{}", describe(&output));
    let text = stdout(&output);
    for fragment in [
        "--service",
        "--yes",
        "--home",
        "lulu-coding-agent:",
        "PROVIDER",
    ] {
        assert!(text.contains(fragment), "{fragment}\n{text}");
    }
    let mut command = lulu(real_home.path());
    command.arg("--help");
    assert!(stdout(&run(command, None)).contains("keys"));
}
