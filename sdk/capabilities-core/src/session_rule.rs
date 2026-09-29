//! Per-session allow-rules: what `Allow <program> for this session` covers.
//!
//! One function says which rule would cover a call, so the prompt that
//! offers the rule (the session layer's approval request) and the gate that
//! keeps and matches it (the permission capability) can never disagree.

use std::path::Path;

use serde_json::Value;

use crate::ToolIdentity;

/// Programs that run another command, script or shell given as their
/// arguments (`find -exec`, `source`). A rule for one would cover any
/// command at all, so none is offered. Matched by the program's file name,
/// so `/usr/bin/env` is `env`.
const COMMAND_RUNNERS: &[&str] = &[
    ".",
    "bash",
    "builtin",
    "chroot",
    "command",
    "csh",
    "dash",
    "doas",
    "env",
    "eval",
    "exec",
    "find",
    "fish",
    "ionice",
    "ksh",
    "nice",
    "nohup",
    "parallel",
    "setsid",
    "sh",
    "source",
    "ssh",
    "nix-shell",
    "stdbuf",
    "su",
    "sudo",
    "tcsh",
    "time",
    "timeout",
    "watch",
    "xargs",
    "zsh",
];

/// Where a runner in [`ARGUMENT_RUNNERS`] finds the command it runs.
enum Runs {
    /// The next word: a rule names it too (`uv run pytest`), so allowing
    /// one command never allows another.
    Next,
    /// After other arguments (a container, an environment, a flag): no rule.
    Later,
}

/// Programs, or a program's subcommands, that run a command given in their
/// arguments (`uv run pytest`, `npx prettier`, `docker exec box ls`). A rule
/// of theirs alone would cover any command. `None` is the program alone.
const ARGUMENT_RUNNERS: &[(&str, Option<&str>, Runs)] = &[
    ("bunx", None, Runs::Next),
    ("npx", None, Runs::Next),
    ("pnpx", None, Runs::Next),
    ("uvx", None, Runs::Next),
    ("bun", Some("run"), Runs::Next),
    ("bun", Some("x"), Runs::Next),
    ("bun", Some("exec"), Runs::Later),
    ("bundle", Some("exec"), Runs::Next),
    ("bundler", Some("exec"), Runs::Next),
    ("conda", Some("run"), Runs::Next),
    ("direnv", Some("exec"), Runs::Later),
    ("docker", Some("compose"), Runs::Later),
    ("docker", Some("exec"), Runs::Later),
    ("docker", Some("run"), Runs::Later),
    ("docker-compose", Some("exec"), Runs::Later),
    ("docker-compose", Some("run"), Runs::Later),
    ("hatch", Some("run"), Runs::Next),
    ("kubectl", Some("debug"), Runs::Later),
    ("kubectl", Some("exec"), Runs::Later),
    ("kubectl", Some("run"), Runs::Later),
    ("mamba", Some("run"), Runs::Next),
    ("micromamba", Some("run"), Runs::Next),
    ("mise", Some("exec"), Runs::Later),
    ("mise", Some("x"), Runs::Later),
    ("nix", Some("develop"), Runs::Later),
    ("nix", Some("run"), Runs::Later),
    ("nix", Some("shell"), Runs::Later),
    ("npm", Some("exec"), Runs::Next),
    ("npm", Some("x"), Runs::Next),
    ("pdm", Some("run"), Runs::Next),
    ("pipenv", Some("run"), Runs::Next),
    ("pipx", Some("run"), Runs::Next),
    ("pnpm", Some("dlx"), Runs::Next),
    ("pnpm", Some("exec"), Runs::Next),
    ("podman", Some("compose"), Runs::Later),
    ("podman", Some("exec"), Runs::Later),
    ("podman", Some("run"), Runs::Later),
    ("poetry", Some("run"), Runs::Next),
    ("rye", Some("run"), Runs::Next),
    ("uv", Some("run"), Runs::Next),
    ("uv", Some("tool"), Runs::Later),
    ("yarn", Some("dlx"), Runs::Next),
    ("yarn", Some("exec"), Runs::Next),
];

/// Characters that make a command line more than one simple command: pipes,
/// lists, redirections, substitutions, subshells, escapes and line breaks.
const SHELL_SYNTAX: &[char] = &[
    '|', '&', ';', '<', '>', '(', ')', '$', '`', '\\', '\n', '\r',
];

/// Characters that make a program's name other than what it reads as:
/// quotes, globs, braces and `~`.
const NOT_LITERAL: &[char] = &['\'', '"', '*', '?', '[', '{', '~'];

/// Skills' trust prompt, asked through the approval channel: its rule is the
/// skill, since allowing it trusts that skill only.
const SKILL_TRUST: &str = "use_skill";

/// A call the user allowed for the rest of a session: a tool, and for `bash`
/// the program it runs (`cargo test`). Kept in memory for its session only,
/// never saved.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionRule {
    tool: String,
    program: Option<String>,
}

impl SessionRule {
    /// The rule that covers `tool_name(args)`, or `None` when no rule can.
    /// Skills' trust prompt is covered by its skill (`review`), and any
    /// other tool but `bash` as a whole (`edit`). A `bash` command is
    /// covered by its program only when it is one simple command whose
    /// program does not run other commands: its first word, with the second
    /// when that is a subcommand (`cargo test`), alone when every other word
    /// is a plain flag (`ls -la`, but none for `git --no-pager diff`), and
    /// with the command a runner runs (`uv run pytest`, `npx prettier`).
    #[must_use]
    pub fn for_call(tool_name: &str, args: &Value) -> Option<Self> {
        let program = if tool_name == SKILL_TRUST {
            let skill = args.get("skill")?.as_str()?;
            if skill.is_empty() {
                return None;
            }
            skill.to_string()
        } else if ToolIdentity::parse(tool_name) == Some(ToolIdentity::Bash) {
            program(args.get("command")?.as_str()?)?
        } else {
            return Some(Self {
                tool: tool_name.to_string(),
                program: None,
            });
        };
        Some(Self {
            tool: tool_name.to_string(),
            program: Some(program),
        })
    }

    /// What the rule covers, in words: the program, or the tool's name.
    #[must_use]
    pub fn words(&self) -> &str {
        self.program.as_deref().unwrap_or(&self.tool)
    }
}

/// The program a simple command runs, with its subcommand, and with the
/// command a runner runs (`uv run pytest`).
fn program(command: &str) -> Option<String> {
    if command.contains(SHELL_SYNTAX) {
        return None;
    }
    let mut words = command.split_whitespace();
    let first = words.next()?;
    let name = command_name(first)?;
    if COMMAND_RUNNERS.contains(&name) {
        return None;
    }
    if let Some(runs) = runner(name, None) {
        return ran_by(first, runs, words.next());
    }
    let second = words.next();
    if second.is_some_and(|word| word.starts_with('-')) {
        // A flag may take a value that runs a command (`git -c alias.x=!rm
        // x`) or come before a subcommand (`git -C . push`), so only plain
        // flags (`ls -la`) get the program alone, and never a runner's.
        let plain = |word: &str| word.starts_with('-') && !word.contains('=');
        let all_plain = second.into_iter().chain(words).all(plain);
        return (all_plain && !has_runner(name)).then(|| first.to_string());
    }
    let subcommand = second.filter(|word| {
        word.starts_with(|c: char| c.is_ascii_lowercase())
            && word
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    });
    let Some(subcommand) = subcommand else {
        return (!has_runner(name)).then(|| first.to_string());
    };
    let rule = format!("{first} {subcommand}");
    match runner(name, Some(subcommand)) {
        Some(runs) => ran_by(&rule, runs, words.next()),
        None => Some(rule),
    }
}

/// A word's program name, matched by its file name (`/usr/bin/env` is
/// `env`), when the word is literal: no assignment, flag, quote, glob or `~`.
fn command_name(word: &str) -> Option<&str> {
    if word.contains('=') || word.contains(NOT_LITERAL) || word.starts_with('-') {
        return None;
    }
    Path::new(word).file_name()?.to_str()
}

/// Where `program` with `subcommand` (`None`: alone) finds the command it
/// runs, when it runs one.
fn runner(program: &str, subcommand: Option<&str>) -> Option<&'static Runs> {
    ARGUMENT_RUNNERS
        .iter()
        .find(|(name, sub, _)| *name == program && *sub == subcommand)
        .map(|(_, _, runs)| runs)
}

/// The rule for runner `prefix` followed by `command`: both, when the runner
/// runs its next word and that word is a literal program running no other.
fn ran_by(prefix: &str, runs: &Runs, command: Option<&str>) -> Option<String> {
    let Runs::Next = runs else {
        return None;
    };
    let command = command?;
    let name = command_name(command)?;
    let runs_others = COMMAND_RUNNERS.contains(&name) || has_runner(name);
    (!runs_others).then(|| format!("{prefix} {command}"))
}

/// Whether `program`, alone or with a subcommand, runs other commands.
fn has_runner(program: &str) -> bool {
    ARGUMENT_RUNNERS.iter().any(|(name, ..)| *name == program)
}

#[cfg(test)]
mod tests {
    use super::SessionRule;
    use serde_json::json;

    fn bash(command: &str) -> Option<SessionRule> {
        SessionRule::for_call("bash", &json!({ "command": command }))
    }

    fn words(command: &str) -> Option<String> {
        bash(command).map(|rule| rule.words().to_string())
    }

    #[test]
    fn a_simple_command_is_covered_by_its_program_and_subcommand() {
        assert_eq!(
            words("cargo test -p lulu status").as_deref(),
            Some("cargo test")
        );
        assert_eq!(words("  git   status ").as_deref(), Some("git status"));
        assert_eq!(words("make").as_deref(), Some("make"));
        assert_eq!(words("ls -la").as_deref(), Some("ls"), "a flag");
        assert_eq!(words("cargo --version").as_deref(), Some("cargo"));
        assert_eq!(
            words("python3 run.py").as_deref(),
            Some("python3"),
            "a file"
        );
        assert_eq!(words("./check.sh fast").as_deref(), Some("./check.sh fast"));
        assert_eq!(bash("cargo test -p a"), bash("cargo test"), "one rule");
        assert_ne!(
            bash("cargo test"),
            bash("cargo build"),
            "another subcommand"
        );
    }

    #[test]
    fn a_command_that_is_more_than_one_simple_command_has_no_rule() {
        for command in [
            "cargo test && rm -rf /",
            "cargo test; rm -rf /",
            "cargo test || true",
            "cargo test | tail",
            "cargo test > out.txt",
            "cargo test $(rm -rf /)",
            "cargo test `rm -rf /`",
            "cargo test &",
            "(cargo test)",
            "cargo test \\\n; rm -rf /",
            "cargo test\nrm -rf /",
            "RUST_LOG=debug cargo test",
            "sudo cargo test",
            "env cargo test",
            "xargs rm",
            "sh -c 'rm -rf /'",
            "/bin/sh -c 'rm -rf ~'",
            "/usr/bin/env rm x",
            "\"sudo\" rm x",
            "'rm' -rf x",
            "~/bin/tool x",
            "r* -rf x",
            "{rm,ls} x",
            "find . -exec rm {} +",
            "find . -name foo",
            "source x.sh",
            ". x.sh",
            "dash -c x",
            "ssh host rm x",
            "nix-shell -p x --run rm",
            "docker exec box rm x",
            "docker run --rm img rm x",
            "docker compose exec web rm x",
            "docker -H h exec box rm x",
            "docker --version",
            "git --no-pager diff",
            "git -c alias.x=!rm x",
            "git -C /tmp push",
            "cargo --locked install x",
            "ls --color=always",
            "kubectl exec pod -- rm x",
            "nix run nixpkgs#hello",
            "nix shell nixpkgs#hello -c rm x",
            "nix develop -c rm x",
            "mise exec node@20 -- rm x",
            "direnv exec . rm x",
            "uv tool run rm x",
            "uv --quiet run rm x",
            "uv run -- rm x",
            "uv run sh -c x",
            "uv run sudo rm x",
            "uv run uv run rm x",
            "uv run npx rm",
            "uv run 'rm' x",
            "poetry run env rm x",
            "conda run -n env rm x",
            "npx -y rm x",
            "npx sh -c x",
            "bunx --bun rm x",
            "uvx --from x rm",
            "-x",
            "",
            "   ",
        ] {
            assert_eq!(bash(command), None, "{command:?}");
        }
        assert_eq!(
            SessionRule::for_call("bash", &json!({})),
            None,
            "no command"
        );
    }

    /// A runner's rule names the command it runs, so allowing `uv run
    /// pytest` never allows `uv run rm`.
    #[test]
    fn a_runner_is_covered_with_the_command_it_runs() {
        for (command, rule) in [
            ("uv run pytest -q", "uv run pytest"),
            ("poetry run pytest", "poetry run pytest"),
            ("pipenv run pytest", "pipenv run pytest"),
            ("conda run pytest", "conda run pytest"),
            ("pipx run black .", "pipx run black"),
            ("bundle exec rspec", "bundle exec rspec"),
            ("npm exec tsc", "npm exec tsc"),
            ("pnpm exec tsc", "pnpm exec tsc"),
            ("pnpm dlx tsc", "pnpm dlx tsc"),
            ("yarn exec tsc", "yarn exec tsc"),
            ("yarn dlx tsc", "yarn dlx tsc"),
            ("bun x tsc", "bun x tsc"),
            ("npx prettier --check .", "npx prettier"),
            ("bunx tsc", "bunx tsc"),
            ("uvx ruff check", "uvx ruff"),
            ("uv run ./check.py", "uv run ./check.py"),
            ("npm test", "npm test"),
            ("docker ps -a", "docker ps"),
        ] {
            assert_eq!(words(command).as_deref(), Some(rule), "{command:?}");
        }
        for (allowed, other) in [
            ("uv run pytest", "uv run rm -rf x"),
            ("poetry run pytest", "poetry run rm -rf x"),
            ("bundle exec rspec", "bundle exec rm x"),
            ("npm exec tsc", "npm exec rm x"),
            ("npx prettier", "npx rm x"),
        ] {
            assert_ne!(bash(allowed), bash(other), "{allowed:?} vs {other:?}");
        }
        assert_eq!(bash("docker exec box ls"), None, "a container first");
    }

    #[test]
    fn any_other_tool_is_covered_as_a_whole() {
        let edit = SessionRule::for_call("edit", &json!({"path": "a.rs"})).expect("a rule");
        assert_eq!(edit.words(), "edit");
        assert_eq!(
            SessionRule::for_call("edit", &json!({"path": "b.rs"})),
            Some(edit),
            "every edit"
        );
        let mcp = SessionRule::for_call("github_create_issue", &json!({})).expect("a rule");
        assert_eq!(mcp.words(), "github_create_issue");
        assert_ne!(
            SessionRule::for_call("write", &json!({})),
            SessionRule::for_call("edit", &json!({})),
            "each tool its own"
        );
    }

    /// Skills' trust prompt trusts one skill, so its rule is that skill.
    #[test]
    fn a_skill_trust_prompt_is_covered_by_its_skill() {
        let trust = |args| SessionRule::for_call("use_skill", &args);
        let review = trust(json!({"skill": "review", "content_hash": "a"})).expect("a rule");
        assert_eq!(review.words(), "review");
        assert_ne!(trust(json!({"skill": "deploy"})), Some(review));
        assert_eq!(trust(json!({})), None, "no skill");
        assert_eq!(trust(json!({"skill": ""})), None, "an empty name");
    }
}
