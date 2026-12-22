//! Running `lulu plugin` in a throwaway home: the fixture, its output, local git sources.

use super::*;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";

pub(super) struct Fx {
    _tmp: TempDir,
    /// `$HOME`; lulu's home is `<home>/.lulu`.
    pub(super) home: PathBuf,
    /// The working directory of `lulu`: a project.
    pub(super) work: PathBuf,
    /// Where the tests make sources.
    pub(super) src: PathBuf,
}

impl Fx {
    pub(super) fn new() -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let root = dunce::canonicalize(tmp.path()).expect("canonical temp dir");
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

    pub(super) fn lulu(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lulu"));
        command
            .env("LULU_KEYRING", "memory")
            .env_remove("LULU_HOME")
            .envs(common::home_env(&self.home))
            .current_dir(&self.work);
        no_developer_git(&mut command);
        command
    }

    pub(super) fn plugins(&self) -> PathBuf {
        self.home.join(".lulu").join("plugins")
    }

    pub(super) fn data(&self, name: &str) -> PathBuf {
        self.plugins().join("data").join(name)
    }

    /// Run `lulu plugin <args>`.
    pub(super) fn plugin(&self, args: &[&str]) -> Output {
        let mut command = self.lulu();
        command.arg("plugin").args(args);
        run(command, None)
    }

    /// Make a registry setting in the home's config.
    pub(super) fn use_registry(&self, repository: &Path) {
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

pub(super) fn run(mut command: Command, stdin: Option<&str>) -> Output {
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

pub(super) fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub(super) fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

pub(super) fn describe(output: &Output) -> String {
    format!(
        "{:?}\nstdout: {}\nstderr: {}",
        output.status,
        stdout(output),
        stderr(output)
    )
}

pub(super) fn code(output: &Output) -> i32 {
    output.status.code().expect("exited with a code")
}

/// Write a plugin folder `name` under `parent`, at `version`, with `hooks`
/// (the `hooks` object of `dev.lulu/hooks.json`) when given.
pub(super) fn write_plugin(
    parent: &Path,
    name: &str,
    version: &str,
    hooks: Option<Value>,
) -> PathBuf {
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
pub(super) fn registry(fixture: &Fx) -> PathBuf {
    let repo = fixture.src.join("registry");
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

pub(super) fn assert_ok(output: &Output) {
    assert_eq!(code(output), 0, "{}", describe(output));
}

pub(super) fn version_of(dir: &Path) -> String {
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("plugin.json")).expect("read plugin.json"),
    )
    .expect("plugin.json is JSON");
    manifest["version"].as_str().expect("a version").to_owned()
}
