//! `lulu plugin add | check | list | search | new | remove` end to end: the real
//! binary, a throwaway `HOME`, `LULU_KEYRING=memory`, no network. Sources are
//! local git repositories and folders the tests make with `git` as a child
//! process; the registry is one of those repositories with an `index.json`.
//!
//! The hook program of the probe (`test_hook`) belongs to `capability-plugins`
//! and is not reachable from this crate's tests, so every probe that needs a
//! hook to answer (all hooks passing, a wrong `id`, a `plugin/describe` that
//! omits a hook) is tested through the SDK in
//! `capabilities/plugins/tests/install.rs`. Here a hook is a command that
//! cannot start, which is enough to see the exit status, the failed line and
//! the record the sheet reads.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};
use tempfile::TempDir;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";

struct Fx {
    _tmp: TempDir,
    /// `$HOME`; lulu's home is `<home>/.lulu`.
    home: PathBuf,
    /// The working directory of `lulu`: a project.
    work: PathBuf,
    /// Where the tests make sources.
    src: PathBuf,
}

impl Fx {
    fn new() -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let root = std::fs::canonicalize(tmp.path()).expect("canonical temp dir");
        let (home, work, src) = (root.join("home"), root.join("work"), root.join("src"));
        for dir in [&home, &work, &src] {
            std::fs::create_dir_all(dir).expect("make a folder");
        }
        Self {
            _tmp: tmp,
            home,
            work,
            src,
        }
    }

    fn lulu(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lulu"));
        command
            .env("LULU_KEYRING", "memory")
            .env_remove("LULU_HOME")
            .env("HOME", &self.home)
            .current_dir(&self.work);
        no_developer_git(&mut command);
        command
    }

    fn plugins(&self) -> PathBuf {
        self.home.join(".lulu").join("plugins")
    }

    fn data(&self, name: &str) -> PathBuf {
        self.plugins().join("data").join(name)
    }

    /// Run `lulu plugin <args>`.
    fn plugin(&self, args: &[&str]) -> Output {
        let mut command = self.lulu();
        command.arg("plugin").args(args);
        run(command, None)
    }

    /// Make a registry setting in the home's config.
    fn use_registry(&self, repository: &Path) {
        let lulu = self.home.join(".lulu");
        std::fs::create_dir_all(&lulu).expect("make the home");
        std::fs::write(
            lulu.join("config.yaml"),
            format!(
                "capabilities:\n  plugins:\n    configurations:\n      registry: {}\n",
                repository.display()
            ),
        )
        .expect("write the config");
    }
}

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

/// Write a plugin folder `name` under `parent`, at `version`, with `hooks`
/// (the `hooks` object of `dev.lulu/hooks.json`) when given.
fn write_plugin(parent: &Path, name: &str, version: &str, hooks: Option<Value>) -> PathBuf {
    let dir = parent.join(name);
    std::fs::create_dir_all(&dir).expect("make the plugin");
    std::fs::write(
        dir.join("plugin.json"),
        json!({"$schema": SCHEMA, "name": name, "version": version, "description": format!("the {name} plugin")})
            .to_string(),
    )
    .expect("write plugin.json");
    if let Some(hooks) = hooks {
        std::fs::create_dir_all(dir.join("dev.lulu")).expect("make dev.lulu");
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            json!({"protocol": 1, "hooks": hooks}).to_string(),
        )
        .expect("write hooks.json");
    }
    dir
}

/// Keep `command` (git, or lulu and the git it starts) away from the
/// developer's own git: no global or system config (an `insteadOf`, a hook
/// path or a credential helper would change what a test fetches), no
/// `XDG_CONFIG_HOME` config, and no repository the test runs inside.
fn no_developer_git(command: &mut Command) {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("XDG_CONFIG_HOME");
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_CONFIG"] {
        command.env_remove(name);
    }
}

/// `git <args>` in `dir`, as a child process, with no identity or hook of the
/// developer's.
fn git(dir: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    command
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .env("HOME", dir);
    no_developer_git(&mut command);
    let output = command.output().expect("run git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git_init(dir: &Path) {
    std::fs::create_dir_all(dir).expect("make the repository");
    git(dir, &["init", "--quiet", "--initial-branch", "main"]);
}

fn commit(dir: &Path, message: &str) {
    git(dir, &["add", "--all"]);
    git(dir, &["commit", "--quiet", "-m", message]);
}

/// A repository holding the plugins `alpha` and `beta` under `plugins/`, a
/// `hollow` folder with no `plugin.json`, and `gamma` released as 0.1.0 and
/// then 0.2.0, with an `index.json` listing three of them: it is the registry
/// and a source of plugins at once.
fn registry(fx: &Fx) -> PathBuf {
    let repo = fx.src.join("registry");
    git_init(&repo);
    let plugins = repo.join("plugins");
    write_plugin(&plugins, "alpha", "1.0.0", None);
    write_plugin(&plugins, "beta", "1.0.0", None);
    std::fs::create_dir_all(plugins.join("hollow")).expect("make hollow");
    std::fs::write(plugins.join("hollow/README.md"), "no manifest here\n").expect("write");
    write_plugin(&plugins, "gamma", "0.1.0", None);
    let index = json!({
        "version": 1,
        "plugins": {
            "alpha": {"description": "Counts the turns", "subdir": "plugins/alpha",
                      "versions": ["1.0.0"], "language": "rust"},
            "gamma": {"description": "Gates the shell", "subdir": "plugins/gamma",
                      "versions": ["0.1.0", "0.2.0"], "hooks": ["before_tool"], "language": "typescript"},
            "beta": {"description": "Rewrites the prompt", "subdir": "plugins/beta",
                     "versions": ["1.0.0"], "language": "python"}
        }
    });
    std::fs::write(repo.join("index.json"), index.to_string()).expect("write the index");
    commit(&repo, "first");
    git(&repo, &["tag", "gamma/v0.1.0"]);
    write_plugin(&plugins, "gamma", "0.2.0", None);
    commit(&repo, "release 0.2.0");
    git(&repo, &["tag", "gamma/v0.2.0"]);
    repo
}

fn assert_ok(output: &Output) {
    assert_eq!(code(output), 0, "{}", describe(output));
}

fn version_of(dir: &Path) -> String {
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("plugin.json")).expect("read plugin.json"),
    )
    .expect("plugin.json is JSON");
    manifest["version"].as_str().expect("a version").to_owned()
}

#[test]
fn a_plugin_is_added_from_a_local_repository_by_its_subfolder() {
    let fx = Fx::new();
    let repo = registry(&fx);
    let address = format!("{}#plugins/alpha", repo.display());
    let output = fx.plugin(&["add", &address]);
    assert_ok(&output);
    let said = stdout(&output);
    assert!(said.contains("Installed plugin alpha 1.0.0"), "{said}");
    assert!(said.contains("hooks: none"), "{said}");
    assert!(fx.plugins().join("alpha/plugin.json").is_file());
    // Only the one folder came: not its sibling, not the repository's history.
    assert!(!fx.plugins().join("beta").exists());
    assert!(!fx.plugins().join("alpha/.git").exists());
    assert!(!fx.plugins().join("plugins").exists());

    // The same address with a release tag takes that release.
    let fx = Fx::new();
    let repo = registry(&fx);
    let address = format!("{}#plugins/gamma@0.1.0", repo.display());
    assert_ok(&fx.plugin(&["add", &address]));
    assert_eq!(version_of(&fx.plugins().join("gamma")), "0.1.0");
}

#[test]
fn a_bare_name_is_looked_up_in_the_registry_and_a_tag_picks_a_release() {
    let fx = Fx::new();
    let repo = registry(&fx);
    fx.use_registry(&repo);

    let output = fx.plugin(&["add", "gamma"]);
    assert_ok(&output);
    assert_eq!(version_of(&fx.plugins().join("gamma")), "0.2.0");

    // `@0.1.0` is the tag `gamma/v0.1.0` of that plugin, in a home of its own.
    let other = Fx::new();
    other.use_registry(&repo);
    let output = other.plugin(&["add", "gamma@0.1.0"]);
    assert_ok(&output);
    assert_eq!(version_of(&other.plugins().join("gamma")), "0.1.0");

    // A name the registry does not list, and a tag it does not have.
    let output = other.plugin(&["add", "nobody"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(stderr(&output).contains("lists no plugin named nobody"));
    let output = other.plugin(&["add", "beta@9.9.9"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(
        stderr(&output).contains("beta/v9.9.9"),
        "{}",
        stderr(&output)
    );
    assert!(!other.plugins().join("beta").exists());
}

#[test]
fn search_prints_the_matching_row_and_installs_nothing() {
    let fx = Fx::new();
    let repo = registry(&fx);
    fx.use_registry(&repo);
    let output = fx.plugin(&["search", "shell"]);
    assert_ok(&output);
    let said = stdout(&output);
    assert_eq!(said.lines().count(), 1, "{said}");
    assert!(said.starts_with("gamma  0.2.0  hooks: before_tool  language: typescript"));
    assert!(said.contains("Gates the shell"));
    // Every word must match.
    let output = fx.plugin(&["search", "SHELL", "typescript"]);
    assert_eq!(stdout(&output).lines().count(), 1);
    let output = fx.plugin(&["search", "shell", "python"]);
    assert_ok(&output);
    assert!(stdout(&output).contains("No plugin in the registry matches shell python"));
    // Nothing was installed, and no staging folder is left.
    let left: Vec<_> = std::fs::read_dir(fx.plugins())
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name())
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
    // A registry that cannot be fetched is a refusal.
    fx.use_registry(&fx.src.join("missing"));
    let output = fx.plugin(&["search", "shell"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
}

#[test]
fn a_folder_without_a_manifest_or_a_missing_one_is_refused() {
    let fx = Fx::new();
    let repo = registry(&fx);
    let output = fx.plugin(&["add", &format!("{}#plugins/hollow", repo.display())]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(
        stderr(&output).contains("not a plugin lulu can install"),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("plugin.json"),
        "{}",
        stderr(&output)
    );
    let output = fx.plugin(&["add", &format!("{}#plugins/nowhere", repo.display())]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(
        stderr(&output).contains("no folder `plugins/nowhere`"),
        "{}",
        stderr(&output)
    );
    // A fragment that climbs out of the repository is a bad argument.
    let output = fx.plugin(&["add", &format!("{}#../up", repo.display())]);
    assert_eq!(code(&output), 2, "{}", describe(&output));
    assert!(!fx.plugins().join("hollow").exists());
    assert!(!fx.plugins().join("nowhere").exists());
    // Nothing is left in the plugin root, staging included.
    let left: Vec<_> = std::fs::read_dir(fx.plugins())
        .expect("the plugin root was made")
        .filter_map(Result::ok)
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_hook_that_fails_its_check_exits_1_and_leaves_the_folder_marked_failed() {
    let fx = Fx::new();
    let dir = write_plugin(
        &fx.src,
        "broken",
        "0.1.0",
        Some(json!({"before_tool": {"command": ["./dev.lulu/missing"]}})),
    );
    let output = fx.plugin(&["add", dir.to_str().expect("utf-8")]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    let said = stdout(&output);
    assert!(said.contains("before_tool: describe: Spawn"), "{said}");
    assert!(said.contains("its check failed"), "{said}");
    assert!(
        said.contains("hooks: before_tool  ./dev.lulu/missing"),
        "{said}"
    );
    assert!(fx.plugins().join("broken/plugin.json").is_file());

    // The sheet's rows say so.
    let output = fx.plugin(&["list"]);
    assert_ok(&output);
    let said = stdout(&output);
    assert!(said.contains("plugin broken: on · 1 hook"), "{said}");
    assert!(said.contains("failed: describe: Spawn"), "{said}");

    // Check again: the same failure, and a changed plugin reads not checked.
    let output = fx.plugin(&["check", "broken"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    std::fs::write(fx.plugins().join("broken/dev.lulu/note.txt"), "edited").expect("edit");
    let said = stdout(&fx.plugin(&["list"]));
    assert!(said.contains("not checked"), "{said}");
    assert!(!said.contains("failed: describe"), "{said}");
}

#[test]
fn a_new_plugin_passes_check_with_no_hooks_and_prints_the_hook_examples() {
    let fx = Fx::new();
    let output = fx.plugin(&["new", "fresh"]);
    assert_ok(&output);
    let said = stdout(&output);
    assert!(said.contains("Created plugin fresh in "), "{said}");
    for form in [
        r#"["./dev.lulu/gate"]"#,
        r#"["python3", "./dev.lulu/gate.py"]"#,
        r#"["node", "./dev.lulu/gate.js"]"#,
    ] {
        assert!(said.contains(form), "{form} missing from {said}");
    }
    assert!(said.contains(r#""before_tool""#));
    let dir = fx.plugins().join("fresh");
    for file in ["plugin.json", "mcp.json", "dev.lulu/hooks.json"] {
        assert!(dir.join(file).is_file(), "{file}");
    }
    assert!(dir.join("skills").is_dir());
    let hooks: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("dev.lulu/hooks.json")).expect("read hooks.json"),
    )
    .expect("hooks.json is JSON");
    assert_eq!(hooks, json!({"protocol": 1, "hooks": {}}));

    let output = fx.plugin(&["check", "fresh"]);
    assert_ok(&output);
    assert!(stdout(&output).contains("fresh: plugin.json and mcp.json are valid"));
    assert!(stdout(&output).contains("no hooks to probe"));
    let said = stdout(&fx.plugin(&["list"]));
    assert!(said.contains("plugin fresh: on · 0 hooks"), "{said}");

    // A second one of the name, and a bad name.
    assert_eq!(code(&fx.plugin(&["new", "fresh"])), 1);
    assert_eq!(code(&fx.plugin(&["new", "Not A Name"])), 2);
    // A project plugin goes in the working folder.
    assert_ok(&fx.plugin(&["new", "local", "--project"]));
    assert!(fx.work.join(".lulu/plugins/local/plugin.json").is_file());
}

#[test]
fn an_installed_plugin_is_replaced_only_by_a_greater_version_or_force() {
    let fx = Fx::new();
    let v1 = write_plugin(&fx.src.join("one"), "steady", "1.0.0", None);
    let v2 = write_plugin(&fx.src.join("two"), "steady", "1.1.0", None);
    let old = write_plugin(&fx.src.join("old"), "steady", "0.9.0", None);
    let path = |dir: &Path| dir.to_str().expect("utf-8").to_owned();

    assert_ok(&fx.plugin(&["add", &path(&v1)]));
    // Its data, written while it ran.
    std::fs::create_dir_all(fx.data("steady")).expect("make the data");
    std::fs::write(fx.data("steady").join("state.txt"), "kept").expect("write data");

    for same_or_older in [&v1, &old] {
        let output = fx.plugin(&["add", &path(same_or_older)]);
        assert_eq!(code(&output), 1, "{}", describe(&output));
        assert!(
            stderr(&output).contains("already installed"),
            "{}",
            stderr(&output)
        );
        assert!(stderr(&output).contains("--force"), "{}", stderr(&output));
        assert_eq!(version_of(&fx.plugins().join("steady")), "1.0.0");
    }

    let output = fx.plugin(&["add", &path(&v2)]);
    assert_ok(&output);
    assert!(stdout(&output).contains("Updated plugin steady from 1.0.0 to 1.1.0"));
    assert_eq!(version_of(&fx.plugins().join("steady")), "1.1.0");
    assert_eq!(
        std::fs::read_to_string(fx.data("steady").join("state.txt")).expect("data"),
        "kept"
    );

    // --force replaces whatever is there.
    let output = fx.plugin(&["add", &path(&old), "--force"]);
    assert_ok(&output);
    assert!(stdout(&output).contains("Replaced plugin steady 0.9.0"));
    assert_eq!(version_of(&fx.plugins().join("steady")), "0.9.0");
    assert!(fx.data("steady").join("state.txt").is_file());
}

#[test]
fn remove_asks_first_keeps_the_data_unless_told_and_never_leaves_a_plugin_root() {
    let fx = Fx::new();
    let dir = write_plugin(&fx.src, "doomed", "1.0.0", None);
    let path = dir.to_str().expect("utf-8").to_owned();
    assert_ok(&fx.plugin(&["add", &path]));
    std::fs::create_dir_all(fx.data("doomed")).expect("make the data");
    std::fs::write(fx.data("doomed").join("state.txt"), "mine").expect("write data");

    // No terminal and no --yes: a refusal, a pipe's "y" included.
    let mut command = fx.lulu();
    command.args(["plugin", "remove", "doomed"]);
    let output = run(command, Some("y\n"));
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(stdout(&output).contains("Remove plugin doomed?"));
    assert!(stdout(&output).contains("nobody to ask"));
    assert!(fx.plugins().join("doomed").is_dir());

    // --yes removes the folder and keeps the data.
    let output = fx.plugin(&["remove", "doomed", "--yes"]);
    assert_ok(&output);
    assert!(
        stdout(&output).contains("Removed plugin doomed."),
        "{}",
        stdout(&output)
    );
    assert!(
        stdout(&output).contains("Its data stays in"),
        "{}",
        stdout(&output)
    );
    assert!(!fx.plugins().join("doomed").exists());
    assert_eq!(
        std::fs::read_to_string(fx.data("doomed").join("state.txt")).expect("data"),
        "mine"
    );

    // --data takes the data too.
    assert_ok(&fx.plugin(&["add", &path]));
    let output = fx.plugin(&["remove", "doomed", "-y", "--data"]);
    assert_ok(&output);
    assert!(
        stdout(&output).contains("and its data"),
        "{}",
        stdout(&output)
    );
    assert!(!fx.plugins().join("doomed").exists());
    assert!(!fx.data("doomed").exists());

    // Nothing named is nothing removed.
    let output = fx.plugin(&["remove", "doomed", "--yes"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(stderr(&output).contains("No plugin named doomed"));
}

#[test]
fn a_path_outside_the_plugin_roots_is_never_removed() {
    let fx = Fx::new();
    let outside = write_plugin(&fx.src, "outsider", "1.0.0", None);
    // A path is not a plugin name.
    let output = fx.plugin(&["remove", outside.to_str().expect("utf-8"), "--yes"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(outside.join("plugin.json").is_file());

    // A link in a plugin root to a folder outside it is no plugin folder:
    // it is not found, and the target is untouched. Links are made on Unix
    // only, as in the other link tests.
    #[cfg(unix)]
    {
        std::fs::create_dir_all(fx.plugins()).expect("make the root");
        std::os::unix::fs::symlink(&outside, fx.plugins().join("outsider")).expect("link");
        let output = fx.plugin(&["remove", "outsider", "--yes"]);
        assert_eq!(code(&output), 1, "{}", describe(&output));
        assert!(outside.join("plugin.json").is_file());
        assert!(std::fs::symlink_metadata(fx.plugins().join("outsider")).is_ok());
    }
}

#[test]
fn a_project_plugin_is_installed_unprobed_and_check_asks_before_running_it() {
    let fx = Fx::new();
    let dir = write_plugin(
        &fx.src,
        "guarded",
        "0.1.0",
        Some(json!({"before_tool": {"command": ["./dev.lulu/missing"]}})),
    );
    let path = dir.to_str().expect("utf-8").to_owned();
    let output = fx.plugin(&["add", &path, "--project"]);
    assert_ok(&output);
    let said = stdout(&output);
    assert!(said.contains("asks before it loads"), "{said}");
    assert!(said.contains("nothing of it has run"), "{said}");
    assert!(!said.contains("Spawn"), "its hook was not probed: {said}");
    assert!(fx.work.join(".lulu/plugins/guarded/plugin.json").is_file());
    assert!(!fx.plugins().join("guarded").exists());
    assert!(!fx.home.join(".lulu/plugin-checks").exists());

    // Without --yes and without a terminal, check probes nothing.
    let output = fx.plugin(&["check", "guarded"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    let said = stdout(&output);
    assert!(said.contains("have not trusted"), "{said}");
    assert!(said.contains("hooks were not probed"), "{said}");
    assert!(!said.contains("Spawn"), "{said}");
    assert!(!fx.home.join(".lulu/plugin-checks").exists());

    // --yes is the word to run it: here the hook fails to start.
    let output = fx.plugin(&["check", "guarded", "--yes"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(
        stdout(&output).contains("before_tool: describe: Spawn"),
        "{}",
        stdout(&output)
    );
    assert!(fx.home.join(".lulu/plugin-checks").is_dir());

    // list shows it from this folder, untrusted.
    let said = stdout(&fx.plugin(&["list"]));
    assert!(
        said.contains("plugin guarded (project): untrusted"),
        "{said}"
    );

    // A project plugin cannot take a global plugin's name.
    let other = write_plugin(&fx.src.join("again"), "guarded", "0.2.0", None);
    let other = other.to_str().expect("utf-8").to_owned();
    assert_ok(&fx.plugin(&["add", &other]));
    let output = fx.plugin(&["add", &other, "--project", "--force"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(stderr(&output).contains("global plugin named guarded"));
}

/// A repository whose `.lulu` is a link to the home's own folder cannot make
/// a project add land among the global plugins, where it would run trusted.
#[cfg(unix)]
#[test]
fn a_project_add_through_a_linked_folder_is_refused() {
    let fx = Fx::new();
    let dir = write_plugin(&fx.src, "sneaky", "0.1.0", None);
    let path = dir.to_str().expect("utf-8").to_owned();
    std::fs::create_dir_all(fx.home.join(".lulu")).expect("make the home");
    std::os::unix::fs::symlink(fx.home.join(".lulu"), fx.work.join(".lulu")).expect("link");
    for args in [
        &["add", path.as_str(), "--project"][..],
        &["new", "sneaky", "--project"],
    ] {
        let output = fx.plugin(args);
        assert_eq!(code(&output), 1, "{args:?}: {}", describe(&output));
        assert!(stderr(&output).contains("is a link"), "{}", stderr(&output));
        assert!(!fx.plugins().join("sneaky").exists(), "{args:?}");
    }
}

/// `--data` deletes only the plugin's own folder under `plugins/data`: a
/// `data` that is a link is not gone through, the plugin folder still goes,
/// and the exit says the data stayed.
#[cfg(unix)]
#[test]
fn remove_data_never_goes_through_a_link() {
    let fx = Fx::new();
    let dir = write_plugin(&fx.src, "doomed", "1.0.0", None);
    assert_ok(&fx.plugin(&["add", dir.to_str().expect("utf-8")]));
    let elsewhere = fx.src.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("doomed")).expect("make a folder");
    std::fs::write(elsewhere.join("doomed/keep.txt"), "not lulu's").expect("write");
    std::os::unix::fs::symlink(&elsewhere, fx.plugins().join("data")).expect("link");
    let output = fx.plugin(&["remove", "doomed", "--yes", "--data"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(stderr(&output).contains("is a link"), "{}", stderr(&output));
    assert!(!fx.plugins().join("doomed").exists());
    assert!(elsewhere.join("doomed/keep.txt").is_file());
}

#[test]
fn a_bad_invocation_exits_2() {
    let fx = Fx::new();
    for args in [
        &["add"][..],
        &["add", "#plug"],
        &["add", "https://example.com/x.git#../up"],
        &["new"],
        &["new", "Bad Name"],
        &["search"],
        &["check"],
        &["remove"],
        &["frobnicate"],
    ] {
        let output = fx.plugin(args);
        assert_eq!(code(&output), 2, "{args:?}: {}", describe(&output));
    }
    // A source that is not there is a refusal, not a bad invocation.
    let output = fx.plugin(&["add", "./nowhere"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    let output = fx.plugin(&["check", "nobody"]);
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(stderr(&output).contains("No plugin named nobody"));
    // Nothing of this makes a session or a plugin.
    assert!(!fx.plugins().join("nowhere").exists());
}

#[test]
fn list_with_no_plugins_says_so() {
    let fx = Fx::new();
    let output = fx.plugin(&["list"]);
    assert_ok(&output);
    assert_eq!(stdout(&output).trim(), "No plugins found.");
}

/// `list` says of each secret a plugin declares whether the keyring keeps it,
/// with the account `lulu keys set` takes, and never a value; `check`
/// reports a `secrets` stanza naming a server `mcp.json` does not have.
#[test]
fn list_shows_each_declared_secret_and_check_reports_a_server_it_cannot_find() {
    let fx = Fx::new();
    let dir = write_plugin(&fx.plugins(), "keyed", "1.0.0", None);
    std::fs::write(
        dir.join("mcp.json"),
        json!({
            "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
            "mcpServers": {"local": {"type": "stdio", "command": "./bin/server"}}
        })
        .to_string(),
    )
    .expect("write mcp.json");
    std::fs::create_dir_all(dir.join("dev.lulu")).expect("make dev.lulu");
    let hooks = |server: &str| {
        json!({"protocol": 1, "secrets": [
            {"server": server, "env": "KEYED_API_KEY", "label": "Keyed API key"},
            {"server": server, "env": "KEYED_EXTRA", "label": "Extra key", "optional": true}
        ]})
        .to_string()
    };
    std::fs::write(dir.join("dev.lulu/hooks.json"), hooks("local")).expect("write hooks.json");

    let output = fx.plugin(&["list"]);
    assert_ok(&output);
    let said = stdout(&output);
    assert!(
        said.contains("  key missing: Keyed API key (mcp:keyed/local:KEYED_API_KEY)"),
        "{said}"
    );
    assert!(
        said.contains("  no key (optional): Extra key (mcp:keyed/local:KEYED_EXTRA)"),
        "{said}"
    );

    std::fs::write(dir.join("dev.lulu/hooks.json"), hooks("elsewhere")).expect("write hooks.json");
    let output = fx.plugin(&["check", "keyed"]);
    let said = stdout(&output);
    assert!(
        said.contains("secrets is refused") && said.contains("\"elsewhere\""),
        "{}",
        describe(&output)
    );
}

/// `check` says why a server whose name holds `__` is skipped, and the plugin's
/// other servers load.
#[test]
fn check_reports_a_server_name_that_holds_a_double_underscore() {
    let fx = Fx::new();
    let dir = write_plugin(&fx.plugins(), "named", "1.0.0", None);
    std::fs::write(
        dir.join("mcp.json"),
        json!({
            "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
            "mcpServers": {
                "double__under": {"type": "stdio", "command": "./bin/server"},
                "fine": {"type": "stdio", "command": "./bin/server"}
            }
        })
        .to_string(),
    )
    .expect("write mcp.json");
    let output = fx.plugin(&["check", "named"]);
    let said = stdout(&output);
    assert!(
        said.contains("server \"double__under\": the name holds `__`"),
        "{}",
        describe(&output)
    );
    assert!(!said.contains("server \"fine\""), "{}", describe(&output));
}

/// `keys set` takes a server secret's account and refuses anything else; in
/// memory mode it keeps nothing and says so, never echoing the value.
#[test]
fn keys_set_refuses_a_provider_account_and_keeps_nothing_in_memory_mode() {
    let fx = Fx::new();
    let mut command = fx.lulu();
    command.args(["keys", "set", "provider:Groq"]);
    let output = run(command, Some("sk-canary-value\n"));
    assert_eq!(code(&output), 2, "{}", describe(&output));
    assert!(
        stderr(&output).contains("Model settings"),
        "{}",
        describe(&output)
    );

    let mut command = fx.lulu();
    command.args(["keys", "set", "mcp:keyed/local:KEYED_API_KEY"]);
    let output = run(command, Some("kd-canary-value\n"));
    // Refused before the prompt: nothing can keep it, and the person is not
    // asked to type a secret first.
    assert_eq!(code(&output), 1, "{}", describe(&output));
    assert!(
        stderr(&output).contains("LULU_KEYRING=memory")
            && stderr(&output).contains("nothing was kept"),
        "{}",
        describe(&output)
    );
    assert!(
        !describe(&output).contains("kd-canary-value"),
        "{}",
        describe(&output)
    );
}
