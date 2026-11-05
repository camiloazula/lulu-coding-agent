//! Per-session allow-rules: what `Allow <program> for this session` covers.
//!
//! One function says which rule would cover a call, so the prompt that
//! offers the rule (the session layer's approval request) and the gate that
//! keeps and matches it (the permission capability) can never disagree.
//!
//! A `bash` rule has a positive shape: a command gets one only when every
//! word is of a kind that cannot carry a command, a script or a path, so a
//! rule never covers more than the calls that look exactly like it.
//!
//! A call the gate found risky has no rule, with two exceptions
//! ([`SessionRule::for_asked`]): a `browser_navigate` whose only finding is a
//! local address (a dev server on `localhost`) is covered by a rule keyed by
//! the tool and the host, when the host is an address or `localhost`; and a
//! file call whose only finding is that it reaches beyond the workspace is
//! covered by a rule keyed by the kind of call and the folder.

use std::path::{Component, Path, PathBuf};

use model::RiskFinding;
use serde_json::Value;

use crate::{ToolIdentity, BROWSER_NAVIGATE};

/// The wire name of the URL guard's `local_address` rule
/// (`RiskFinding::rule`): a finding a session rule can cover. The
/// permission capability pins that it is the guard's own name.
pub const LOCAL_ADDRESS_RULE: &str = "local_address";

/// The wire name of the file guard's `write_outside` rule: a write or an edit
/// beyond the workspace, a finding a session rule for the folder can cover.
/// The permission capability pins that it is the guard's own name.
pub const WRITE_OUTSIDE_RULE: &str = "write_outside";

/// The file guard's reason for a write to a place that is only beyond the
/// workspace: not a system or top-level folder, the root of a disk, the home
/// folder or one holding it, or the workspace's own folder. Only such a write
/// is covered by a rule for its folder. The permission capability pins that
/// it is the guard's own words.
pub const OUTSIDE_WRITE_REASON: &str = "writes to a path outside the workspace";

/// The wire name of lulu's own finding for a read beyond the workspace that
/// the file guard found nothing in, which `Manual` asks about: the gate's,
/// not a guard's, and a finding a session rule for the folder can cover.
pub const READ_OUTSIDE_RULE: &str = "read_outside";

/// Programs that never get a rule: runners, which run a command, script or
/// shell given as their arguments (`sudo`, `xargs`, `find -exec`, `npx`),
/// and interpreters or evaluators, any of whose arguments can be code
/// (`python3`, `node`, `sed`, `jq`). Matched lowercased, as it is or without
/// trailing version digits, so `Python3` is `python` and `m4` is `m4`.
const NEVER_A_RULE: &[&str] = &[
    // Shells and runners (with the g-prefixed GNU ones Homebrew installs).
    "arch",
    "ash",
    "bash",
    "builtin",
    "bunx",
    "busybox",
    "caffeinate",
    "chroot",
    "command",
    "coproc",
    "csh",
    "dash",
    "doas",
    "elvish",
    "entr",
    "env",
    "eval",
    "exec",
    "fish",
    "find",
    "flock",
    "genv",
    "gfind",
    "gnice",
    "gnohup",
    "gstdbuf",
    "gtime",
    "gtimeout",
    "gxargs",
    "ionice",
    "ksh",
    "mksh",
    "nice",
    "nix-shell",
    "nocorrect",
    "noglob",
    "nohup",
    "npx",
    "nu",
    "parallel",
    "pkexec",
    "pnpx",
    "pwsh",
    "rlwrap",
    "runuser",
    "sandbox-exec",
    "screen",
    "script",
    "setsid",
    "sh",
    "source",
    "ssh",
    "stdbuf",
    "strace",
    "su",
    "sudo",
    "systemd-run",
    "taskpolicy",
    "taskset",
    "tcsh",
    "time",
    "timeout",
    "tmux",
    "toybox",
    "unbuffer",
    "unshare",
    "uvx",
    "watch",
    "xargs",
    "xcrun",
    "xonsh",
    "yash",
    "zsh",
    // Interpreters and evaluators.
    "awk",
    "bun",
    "deno",
    "ed",
    "emacs",
    "erb",
    "erl",
    "escript",
    "ex",
    "expect",
    "gawk",
    "gdb",
    "gm4",
    "groovy",
    "gsed",
    "guile",
    "irb",
    "java",
    "jjs",
    "jq",
    "jrunscript",
    "jshell",
    "julia",
    "lldb",
    "lua",
    "luajit",
    "m4",
    "mawk",
    "nawk",
    "node",
    "nodejs",
    "nvim",
    "osascript",
    "perl",
    "php",
    "powershell",
    "pydoc",
    "pypy",
    "python",
    "r",
    "racket",
    "rscript",
    "ruby",
    "sed",
    "tclsh",
    "vi",
    "vim",
    "wish",
    "yq",
];

/// Subcommands that run a command given after them (`uv run`, `npm exec`,
/// `docker compose`): never a rule's subcommand.
const RUNNER_SUBCOMMANDS: &[&str] = &[
    "compose",
    "debug",
    "develop",
    "dlx",
    "exec",
    "run",
    "run-script",
    "shell",
    "tool",
    "x",
];

/// A call the user allowed for the rest of a session: a tool, and for `bash`
/// the program it runs (`cargo test`), for a fetch of a local address the
/// host, for a file call beyond the workspace the folder. Kept in memory for
/// its session only, never saved.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionRule {
    tool: String,
    program: Option<String>,
    /// For a rule kept for a file call beyond the workspace, the folder it
    /// covers, at any depth below. `tool` is then the kind of call (`read`
    /// or `write`), not one tool's name.
    folder: Option<PathBuf>,
}

impl SessionRule {
    /// The rule that covers `tool_name(args)`, or `None` when no rule can.
    /// Skills' trust prompt is covered by its skill (`review`), and any
    /// other tool but `bash` as a whole (`edit`), except a revert, which is
    /// asked every time ([`crate::REVERT_CALL`]: each puts back a different
    /// file, so allowing one would allow the next). A `bash` command is
    /// covered only when it has the positive shape: a bare program name
    /// that is neither a runner nor an interpreter, then, as its first
    /// word only, a bare subcommand that runs nothing (`cargo test`), then
    /// plain flags only (`cargo test --lib`, `ls -la`: `ls`). Any other word
    /// (a path, a script, a pattern, a flag's value, shell syntax) gets no
    /// rule, and a rule covers a later call only when that call's rule is
    /// the same.
    #[must_use]
    pub fn for_call(tool_name: &str, args: &Value) -> Option<Self> {
        if tool_name == crate::REVERT_CALL {
            return None;
        }
        let program = match ToolIdentity::parse(tool_name) {
            // Skills' trust prompt, asked through the approval channel: its
            // rule is the skill, since allowing it trusts that skill only.
            Some(ToolIdentity::UseSkill) => {
                let skill = args.get("skill")?.as_str()?;
                if skill.is_empty() {
                    return None;
                }
                skill.to_string()
            }
            Some(ToolIdentity::Bash) => program(args.get("command")?.as_str()?)?,
            _ => return Some(Self::of(tool_name, None)),
        };
        Some(Self::of(tool_name, Some(program)))
    }

    /// The rule an allow for the session keeps when the gate asked about
    /// `tool_name(args)` with `risks`, or `None` when none can cover it.
    ///
    /// With no risks it is [`Self::for_call`]. A call the gate found risky is
    /// allowed once, with two exceptions.
    ///
    /// A `browser_navigate` whose only finding is `local_address` (the user
    /// runs a dev server on `localhost:3000` and the agent must open it every
    /// turn) is covered by a rule keyed by the tool and the host the URL guard
    /// read, so `http://[::1]:3000/` and `http://[0:0:0:0:0:0:0:1]/` are one
    /// host. It covers any port on that host and nothing else. A spelling the
    /// guard cannot read in one way (`http://2130706433:3000/`) carries a
    /// second finding, `unreadable`, and so has no rule.
    ///
    /// The host must pin an address: an IP literal (`127.0.0.1`, `[::1]`),
    /// `localhost` or a name under it. Any other name gets no rule, because
    /// a name can resolve elsewhere: `169.254.169.254.nip.io` is a
    /// `local_address` to the guard and the metadata service on the wire.
    ///
    /// A file call whose only finding is a write to a place that is only
    /// beyond the workspace ([`WRITE_OUTSIDE_RULE`] with the guard's
    /// [`OUTSIDE_WRITE_REASON`], a `write` or an `edit`; a system folder
    /// has other words) or a read beyond it
    /// ([`READ_OUTSIDE_RULE`], a `read` or a search) is covered by a rule
    /// keyed by the kind of call and the folder: the file's folder, or the
    /// folder a search names (`writes under /data/reports`). The finding's
    /// target is the place the tool touches, absolute and with its links
    /// followed, as the gate gives it, so a link inside the folder that
    /// leads elsewhere is another folder. It covers that folder at any depth
    /// ([`Self::covers`]), the writes or the reads, and nothing else. A folder
    /// that is the home folder or holds it, the root of a disk, or a folder at
    /// its top (`/etc`, `/usr`, `C:\Windows`) gets no rule: allowing it would
    /// allow nearly everything there.
    ///
    /// A finding of any other rule, a second finding, another tool (`web_fetch`
    /// refuses a local address itself, so a rule could never help it) and a
    /// rule kept for a call with no risks never cover a risky call.
    #[must_use]
    pub fn for_asked(tool_name: &str, args: &Value, risks: &[RiskFinding]) -> Option<Self> {
        if risks.is_empty() {
            return Self::for_call(tool_name, args);
        }
        if let Some(rule) = for_folder(tool_name, risks, crate::guard_paths::tool_home()) {
            return Some(rule);
        }
        if tool_name != BROWSER_NAVIGATE {
            return None;
        }
        let host = pinned_local_host(risks)?;
        Some(Self::of(tool_name, Some(format!("fetches of {host}"))))
    }

    /// Whether this rule, kept for the session, covers a call whose own rule
    /// is `call`: the same rule, or for a folder the same kind of call at or
    /// below the folder.
    #[must_use]
    pub fn covers(&self, call: &Self) -> bool {
        match (&self.folder, &call.folder) {
            (Some(kept), Some(asked)) => self.tool == call.tool && asked.starts_with(kept),
            _ => self == call,
        }
    }

    /// What the rule covers, in words: the program, the fetches of a host, the
    /// reads or writes under a folder, or the tool's name.
    #[must_use]
    pub fn words(&self) -> &str {
        self.program.as_deref().unwrap_or(&self.tool)
    }

    fn of(tool_name: &str, program: Option<String>) -> Self {
        Self {
            tool: tool_name.to_string(),
            program,
            folder: None,
        }
    }
}

/// The rule for a file call beyond the workspace, when its one finding is
/// `write_outside` for a `write` or an `edit`, or `read_outside` for a `read`
/// or a search, and the folder is neither `home`, a folder holding it, nor
/// the root of a disk or a folder at its top (see [`SessionRule::for_asked`]).
fn for_folder(
    tool_name: &str,
    risks: &[RiskFinding],
    home: Option<PathBuf>,
) -> Option<SessionRule> {
    let [finding] = risks else {
        return None;
    };
    let identity = ToolIdentity::parse(tool_name)?;
    let (kind, verb) = match (identity, finding.rule.as_str()) {
        // A system or top-level folder, the home folder and the like are a
        // write beyond the workspace too, with their own words: no rule.
        (ToolIdentity::Write | ToolIdentity::Edit, WRITE_OUTSIDE_RULE)
            if finding.reason == OUTSIDE_WRITE_REASON =>
        {
            ("write", "writes")
        }
        (
            ToolIdentity::Read
            | ToolIdentity::TextSearch
            | ToolIdentity::AstSearch
            | ToolIdentity::RepoMap
            | ToolIdentity::DetectLanguages,
            READ_OUTSIDE_RULE,
        ) => ("read", "reads"),
        _ => return None,
    };
    let place = Path::new(finding.target.as_deref()?);
    if !place.is_absolute() {
        return None;
    }
    // A search names the folder it walks; a file's folder holds it.
    let folder = match identity {
        ToolIdentity::Read | ToolIdentity::Write | ToolIdentity::Edit => place.parent()?,
        _ => place,
    };
    let depth = folder
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count();
    if depth < 2 || home.is_some_and(|home| home.starts_with(folder)) {
        return None;
    }
    Some(SessionRule {
        tool: kind.to_string(),
        program: Some(format!("{verb} under {}", folder.display())),
        folder: Some(folder.to_path_buf()),
    })
}

/// The host a call's findings pin, when the one finding is `local_address` and
/// its host names a place and not a resolver's answer (an IP literal,
/// `localhost` or a name under `.localhost`): what a session rule for a local
/// fetch is keyed by. The browser reads it too, to know which local host the
/// user allowed a navigation to, so that the pages it then opens on that host
/// are not asked about again.
#[must_use]
pub fn pinned_local_host(risks: &[RiskFinding]) -> Option<&str> {
    let [finding] = risks else {
        return None;
    };
    if finding.rule != LOCAL_ADDRESS_RULE {
        return None;
    }
    finding
        .target
        .as_deref()
        .filter(|host| pins_an_address(host))
}

/// Whether `host`, as the URL guard reads it (an IPv6 address in brackets),
/// names a place and not a resolver's answer: an IP literal, `localhost`, or a
/// name under `.localhost` (which a browser resolves to this machine itself).
fn pins_an_address(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host.parse::<std::net::Ipv4Addr>().is_ok()
        || host
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .is_some_and(|inner| inner.parse::<std::net::Ipv6Addr>().is_ok())
        || host == "localhost"
        || host.ends_with(".localhost")
}

/// The rule for a command of the positive shape: `program`, or `program
/// subcommand`, when only plain flags follow. Words are split on the shell's
/// blanks (space and tab), so a line break or any other shell syntax stays
/// inside a word and fails its check.
fn program(command: &str) -> Option<String> {
    let mut words = command.split([' ', '\t']).filter(|word| !word.is_empty());
    let program = words.next().filter(|word| is_program(word))?;
    let mut words = words.peekable();
    let rule = match words.next_if(|word| is_subcommand(word)) {
        Some(subcommand) => format!("{program} {subcommand}"),
        None => program.to_string(),
    };
    words.all(is_plain_flag).then_some(rule)
}

/// A bare program name (`cargo`, `g++`, `docker-compose`): no path, quote,
/// glob, `~`, `=` or `.`, and not one that is never a rule.
fn is_program(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_alphanumeric())
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'))
        && !never_a_rule(word)
}

/// A bare subcommand (`test`, `status`, `nextest`), matching
/// `^[a-z][a-z0-9-]*$`, that runs no command given after it and is not
/// itself a runner or interpreter, so a runner missing from
/// [`NEVER_A_RULE`] still gets no rule for one (`valgrind node`).
fn is_subcommand(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_lowercase())
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !RUNNER_SUBCOMMANDS.contains(&word)
        && !never_a_rule(word)
}

/// Whether `word` is in [`NEVER_A_RULE`], matched lowercased, as it is
/// (`m4`) or without trailing version digits (`Python3` is `python`).
fn never_a_rule(word: &str) -> bool {
    let name = word.to_ascii_lowercase();
    NEVER_A_RULE.contains(&name.as_str())
        || NEVER_A_RULE.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit()))
}

/// A plain flag with no value: a long one (`--lib`), matching
/// `^--[A-Za-z0-9][A-Za-z0-9-]*$`, or one or two short ones (`-V`, `-la`),
/// matching `^-[A-Za-z0-9]{1,2}$`. A longer short word is an option with
/// its value attached (`-Osh`, `-xreboot`, `-fevil`), so it is not one.
fn is_plain_flag(word: &str) -> bool {
    if let Some(name) = word.strip_prefix("--") {
        name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    } else {
        word.strip_prefix('-').is_some_and(|name| {
            (1..=2).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        for_folder, SessionRule, LOCAL_ADDRESS_RULE, OUTSIDE_WRITE_REASON, READ_OUTSIDE_RULE,
        WRITE_OUTSIDE_RULE,
    };
    use model::RiskFinding;
    use serde_json::json;
    use std::path::PathBuf;

    fn bash(command: &str) -> Option<SessionRule> {
        SessionRule::for_call("bash", &json!({ "command": command }))
    }

    fn words(command: &str) -> Option<String> {
        bash(command).map(|rule| rule.words().to_string())
    }

    /// A revert is asked every time: no rule covers it, so its question
    /// offers no allow for the session.
    #[test]
    fn a_revert_has_no_session_rule() {
        let revert = json!({ "path": "a.rs", "action": "restore", "content": "" });
        assert!(SessionRule::for_call(crate::REVERT_CALL, &revert).is_none());
        assert!(SessionRule::for_call("edit", &json!({ "path": "a.rs" })).is_some());
    }

    /// The positive shape: a program, maybe a subcommand, then plain flags.
    #[test]
    fn a_command_of_the_positive_shape_is_covered_by_its_rule() {
        for (command, rule) in [
            ("cargo test", "cargo test"),
            ("cargo test --lib", "cargo test"),
            ("cargo test --workspace --all-features", "cargo test"),
            ("cargo nextest", "cargo nextest"),
            ("cargo --version", "cargo"),
            ("cargo -V", "cargo"),
            ("  git   status ", "git status"),
            ("git\tstatus", "git status"),
            ("git status --short", "git status"),
            ("git diff", "git diff"),
            ("ls -la", "ls"),
            ("ls", "ls"),
            ("make", "make"),
            ("make build", "make build"),
            ("rm -rf", "rm"),
            ("echo hi", "echo hi"),
            ("ls src", "ls src"),
            ("npm test", "npm test"),
            ("npm install", "npm install"),
            ("docker ps -a", "docker ps"),
            ("docker --version", "docker"),
            ("just verify", "just verify"),
            ("go vet", "go vet"),
            ("g++ --version", "g++"),
            ("uv sync", "uv sync"),
            ("uv --version", "uv"),
            ("git rebase", "git rebase"),
            ("git grep", "git grep"),
            ("pip install -U", "pip install"),
            ("valgrind cargo", "valgrind cargo"),
            ("ls -l -a", "ls"),
            ("ls -1", "ls"),
        ] {
            assert_eq!(words(command).as_deref(), Some(rule), "{command:?}");
        }
    }

    /// A rule covers a later call only when that call has the same rule.
    #[test]
    fn a_rule_covers_only_calls_of_the_same_shape() {
        assert_eq!(bash("cargo test --lib"), bash("cargo test"), "a flag");
        assert_eq!(bash("ls"), bash("ls -la"));
        for (allowed, other) in [
            ("cargo test", "cargo build"),
            ("cargo test", "cargo --version"),
            ("git status", "git push"),
            ("npm test", "npm install"),
            ("git rebase", "git rebase -xreboot"),
            ("git grep", "git grep -Osh -eTODO"),
            ("make", "make -fevil"),
            ("valgrind cargo", "valgrind node --test"),
            ("valgrind cargo", "valgrind m4"),
            ("valgrind cargo", "valgrind gm4"),
        ] {
            assert_ne!(bash(allowed), bash(other), "{allowed:?} vs {other:?}");
        }
        for command in ["cargo test foo", "cargo test -p lulu status"] {
            assert_eq!(bash(command), None, "a free argument: {command:?}");
        }
        // A name ending in digits is looked up as it is too: `m4` is not `m`.
        for command in ["m4", "M4 -P", "gm4 --version"] {
            assert_eq!(bash(command), None, "{command:?}");
        }
    }

    /// Any word outside the positive shape means no rule: Allow once only.
    #[test]
    fn a_command_outside_the_positive_shape_has_no_rule() {
        for command in [
            // More than one simple command, or shell syntax in a word.
            "cargo test && rm -rf /",
            "cargo test; rm -rf /",
            "cargo test;",
            "cargo test || true",
            "cargo test | tail",
            "cargo test > out.txt",
            "cargo test&",
            "cargo test $(rm -rf /)",
            "cargo test `rm -rf /`",
            "cargo test &",
            "(cargo test)",
            "cargo test \\\n; rm -rf /",
            "cargo test\nrm -rf /",
            "cargo\ntest",
            "cargo test #x",
            "RUST_LOG=debug cargo test",
            // A free argument: a path, a script, a pattern, a value.
            "cargo test foo",
            "cargo test -p lulu status",
            "cargo test -- --nocapture",
            "cargo test --test=foo",
            "rm -rf x",
            "ls src/a.rs",
            "ls src lib",
            "ls .",
            "ls --color=always",
            "git --no-pager diff",
            "git -c alias.x=!rm x",
            "git -C /tmp push",
            "git submodule foreach rm",
            "git bisect run rm",
            "cargo --locked install x",
            "cargo --config x test",
            "echo hi there",
            "grep -r foo",
            // A short option with its value attached.
            "git grep -Osh -eTODO",
            "git grep -eTODO",
            "git rebase -xreboot",
            "make -fevil",
            "pip install -rreqs",
            "pip install -eevil",
            "just verify -fevil",
            "man ls -Psh",
            "ls -lah",
            "-",
            "ls -",
            "ls --",
            "ls ---x",
            "ls -l-",
            // A program that is not a bare literal name.
            "./check.sh fast",
            "/bin/ls",
            "/bin/sh -c 'rm -rf ~'",
            "/usr/bin/env rm x",
            "\"sudo\" rm x",
            "'rm' -rf x",
            "~/bin/tool x",
            "r* -rf x",
            "{rm,ls} x",
            "python3.12 --version",
            "-x",
            "",
            "   ",
            // Runners.
            "sudo cargo test",
            "env cargo test",
            "xargs rm",
            "sh -c 'rm -rf /'",
            "bash --norc",
            "dash -c x",
            "zsh -c x",
            "fish -c x",
            "find . -exec rm {} +",
            "find . -name foo",
            "find -H",
            "source x.sh",
            ". x.sh",
            "nohup cargo",
            "timeout --help",
            "nice cargo",
            "watch -n",
            "ssh host rm x",
            "parallel --version",
            "nix-shell -p x --run rm",
            "busybox sh",
            "npx prettier",
            "npx -y rm x",
            "npx sh -c x",
            "bunx --bun rm x",
            "uvx ruff",
            "uvx --from x rm",
            "arch python3 -mevil",
            "arch -x86_64",
            "gfind -delete",
            "gfind",
            "genv sh",
            "gxargs rm",
            "gnohup cargo",
            "gtimeout --help",
            "gnice cargo",
            "gstdbuf --help",
            "gtime cargo",
            "taskpolicy node --test",
            "noglob node --test",
            "coproc node --test",
            "nocorrect sh -s",
            "taskpolicy bash --login",
            "noglob cargo",
            // A runner or interpreter as the subcommand, whatever runs it.
            "valgrind python3",
            "valgrind node --test",
            "valgrind sh -s",
            "which python3",
            "man bash",
            // Runner subcommands.
            "uv run pytest",
            "uv run -- rm x",
            "uv tool run rm x",
            "uv run sh -c x",
            "uv run sudo rm x",
            "uv run uv run rm x",
            "uv run npx rm",
            "uv run 'rm' x",
            "uv run ./check.py",
            "poetry run env rm x",
            "uv --quiet run rm x",
            "poetry run pytest",
            "pipenv run pytest",
            "conda run -n env rm x",
            "pipx run black",
            "bundle exec rspec",
            "npm exec tsc",
            "npm x tsc",
            "npm run",
            "npm run-script",
            "pnpm dlx tsc",
            "pnpm exec",
            "yarn dlx tsc",
            "bun x tsc",
            "cargo run",
            "docker exec box ls",
            "docker run --rm img rm x",
            "docker compose exec web rm x",
            "docker compose",
            "docker -H h exec box rm x",
            "kubectl exec pod -- rm x",
            "kubectl debug",
            "nix run nixpkgs#hello",
            "nix shell nixpkgs#hello -c rm x",
            "nix develop -c rm x",
            "nix develop",
            "mise exec node@20 -- rm x",
            "mise x",
            "direnv exec . rm x",
            // Interpreters and evaluators.
            "python3 run.py",
            "python3 /tmp/evil.py",
            "node x.js",
            "perl x.pl",
            "python3 --version",
            "python run.py",
            "Python3 -V",
            "pypy3 --version",
            "node server",
            "node --version",
            "deno run x.ts",
            "bun test",
            "perl -e",
            "ruby --version",
            "php -v",
            "lua5 -v",
            "awk --version",
            "sed s/a/b/ f",
            "sed --version",
            "jq --version",
            "osascript -e",
            "erb evil",
            "m4 mevil",
            "gm4 mevil",
            "pydoc3 pevil",
            "jshell jevil",
            "java evil",
            "jrunscript --x",
            "valgrind erb",
        ] {
            assert_eq!(bash(command), None, "{command:?}");
        }
        assert_eq!(
            SessionRule::for_call("bash", &json!({})),
            None,
            "no command"
        );
    }

    fn risk(rule: &str, target: Option<&str>) -> RiskFinding {
        RiskFinding {
            rule: rule.to_string(),
            reason: "fetches your own machine".to_string(),
            target: target.map(str::to_string),
            instead: None,
        }
    }

    fn asked(tool: &str, risks: &[RiskFinding]) -> Option<SessionRule> {
        SessionRule::for_asked(tool, &json!({ "url": "http://localhost:3000/" }), risks)
    }

    const NAVIGATE: &str = "browser_navigate";

    fn local(host: &str) -> [RiskFinding; 1] {
        [risk(LOCAL_ADDRESS_RULE, Some(host))]
    }

    /// A `browser_navigate` whose only finding is a local address is covered
    /// by a rule of its host; any port on the host is the same rule.
    #[test]
    fn a_navigation_to_a_local_host_has_a_rule_of_its_host() {
        let rule = asked(NAVIGATE, &local("localhost")).expect("a rule");
        assert_eq!(rule.words(), "fetches of localhost");
        assert_eq!(
            SessionRule::for_asked(
                NAVIGATE,
                &json!({ "url": "http://localhost:9090/admin" }),
                &local("localhost")
            ),
            Some(rule.clone()),
            "the port is not part of it"
        );
        assert_ne!(
            asked(NAVIGATE, &local("127.0.0.1")),
            Some(rule),
            "another host"
        );
    }

    /// The host must pin an address: an IP literal, `localhost` or a name
    /// under it. A name that resolves elsewhere gets no rule, so the question
    /// asks every time: the guard calls `169.254.169.254.nip.io` a local
    /// address, and on the wire it is the metadata service.
    #[test]
    fn only_a_host_that_pins_an_address_has_a_rule() {
        for host in [
            "localhost",
            "LOCALHOST",
            "127.0.0.1",
            "10.0.0.5",
            "[::1]",
            "[fe80::1]",
            "app.localhost",
        ] {
            assert!(asked(NAVIGATE, &local(host)).is_some(), "{host}");
        }
        for host in [
            "169.254.169.254.nip.io",
            "7f000001.c0a80001.rbndr.us",
            "localtest.me",
            "intranet",
            "box.local",
            "metadata.google.internal",
            "notlocalhost",
            "localhost.example.com",
            "::1",
            "[not an address]",
            "",
        ] {
            assert_eq!(asked(NAVIGATE, &local(host)), None, "{host}");
        }
    }

    /// Nothing else a gate asked about has a rule: `web_fetch` (it refuses a
    /// local address itself), another URL finding, a second finding beside a
    /// local address, no host, another tool, a shell line. A call with no
    /// risks keeps its own rule.
    #[test]
    fn a_risky_call_has_no_rule_but_a_local_navigation() {
        assert_eq!(asked("web_fetch", &local("localhost")), None, "web_fetch");
        for rule in [
            "metadata",
            "credentials",
            "local_file",
            "scheme",
            "unreadable",
            "delete",
        ] {
            assert_eq!(
                asked(NAVIGATE, &[risk(rule, Some("localhost"))]),
                None,
                "{rule}"
            );
        }
        assert_eq!(
            asked(
                NAVIGATE,
                &[
                    risk(LOCAL_ADDRESS_RULE, Some("localhost")),
                    risk("credentials", Some("http://…@localhost/"))
                ]
            ),
            None,
            "a local address with a password in it"
        );
        assert_eq!(
            asked(NAVIGATE, &[risk(LOCAL_ADDRESS_RULE, None)]),
            None,
            "no host"
        );
        assert_eq!(asked("edit", &local("localhost")), None, "another tool");
        assert_eq!(
            SessionRule::for_asked("bash", &json!({"command": "git push"}), &local("localhost")),
            None,
            "a shell line"
        );
        assert_eq!(
            SessionRule::for_asked("bash", &json!({"command": "git push"}), &[]),
            bash("git push"),
            "no risks: the call's own rule"
        );
        assert_ne!(
            asked(NAVIGATE, &[]),
            asked(NAVIGATE, &local("localhost")),
            "a rule for a safe page is not one for a local host"
        );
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

    fn beyond(rule: &str, place: &str) -> Vec<RiskFinding> {
        let reason = if rule == WRITE_OUTSIDE_RULE {
            OUTSIDE_WRITE_REASON
        } else {
            "reads beyond the workspace"
        };
        vec![RiskFinding {
            rule: rule.to_string(),
            reason: reason.to_string(),
            target: Some(place.to_string()),
            instead: None,
        }]
    }

    /// The rule for a file call beyond the workspace, with `/home/me` the
    /// home folder.
    fn folder(tool: &str, rule: &str, place: &str) -> Option<SessionRule> {
        for_folder(tool, &beyond(rule, place), Some(PathBuf::from("/home/me")))
    }

    /// A write beyond the workspace is covered by the file's folder, at any
    /// depth below it, and an `edit` there by the same rule; a sibling
    /// folder, a folder above it and a read are not.
    #[test]
    fn a_write_beyond_the_workspace_has_a_rule_of_its_folder() {
        let kept = folder("write", WRITE_OUTSIDE_RULE, "/data/reports/q3.md").expect("a rule");
        assert_eq!(kept.words(), "writes under /data/reports");
        let covers = |tool: &str, rule: &str, place: &str| {
            folder(tool, rule, place).is_some_and(|call| kept.covers(&call))
        };
        assert!(covers("write", WRITE_OUTSIDE_RULE, "/data/reports/q4.md"));
        assert!(covers(
            "edit",
            WRITE_OUTSIDE_RULE,
            "/data/reports/2026/q1.md"
        ));
        assert!(!covers(
            "write",
            WRITE_OUTSIDE_RULE,
            "/data/reportsold/a.md"
        ));
        assert!(!covers("write", WRITE_OUTSIDE_RULE, "/data/a.md"));
        assert!(!covers("read", READ_OUTSIDE_RULE, "/data/reports/q3.md"));
    }

    /// A read beyond the workspace is covered by the file's folder, a search
    /// by the folder it walks, and either covers the other below it.
    #[test]
    fn a_read_beyond_the_workspace_has_a_rule_of_its_folder() {
        let read = folder("read", READ_OUTSIDE_RULE, "/srv/app/logs/today.log").expect("a rule");
        assert_eq!(read.words(), "reads under /srv/app/logs");
        let search = folder("text_search", READ_OUTSIDE_RULE, "/srv/app").expect("a rule");
        assert_eq!(search.words(), "reads under /srv/app");
        assert!(search.covers(&read));
        assert!(!read.covers(&search), "a folder above is not covered");
        assert!(folder("write", READ_OUTSIDE_RULE, "/srv/app/x").is_none());
        assert!(folder("bash", READ_OUTSIDE_RULE, "/srv/app/x").is_none());
    }

    /// No rule for a folder that would allow nearly everything: the home
    /// folder and what holds it, the root and a folder at the top of a disk.
    /// None either for a place that is not absolute, a second finding or
    /// another rule.
    #[test]
    fn a_broad_folder_or_another_finding_has_no_rule() {
        for place in ["/home/me/notes.md", "/home/x.md", "/x.md", "/etc/hosts"] {
            assert_eq!(folder("write", WRITE_OUTSIDE_RULE, place), None, "{place}");
        }
        assert!(folder("write", WRITE_OUTSIDE_RULE, "/home/me/notes/a.md").is_some());
        assert_eq!(folder("write", WRITE_OUTSIDE_RULE, "../notes/a.md"), None);
        assert_eq!(folder("write", "write_sensitive", "/data/x/.envrc"), None);
        // A system folder is a write beyond the workspace in its own words.
        let mut system = beyond(WRITE_OUTSIDE_RULE, "/private/etc/hosts");
        system[0].reason = "writes to a system folder".to_string();
        assert_eq!(for_folder("write", &system, None), None);
        let mut two = beyond(WRITE_OUTSIDE_RULE, "/data/x/a.md");
        two.extend(beyond("write_sensitive", "/data/x/a.md"));
        assert_eq!(for_folder("write", &two, None), None);
    }

    /// `for_asked` gives the folder rule for a lone finding beyond the
    /// workspace, so the prompt offers it and the gate keeps it.
    #[test]
    fn for_asked_offers_the_folder_rule() {
        let risks = beyond(WRITE_OUTSIDE_RULE, "/data/reports/q3.md");
        let rule =
            SessionRule::for_asked("write", &json!({ "path": "/data/reports/q3.md" }), &risks)
                .expect("a rule");
        assert_eq!(rule.words(), "writes under /data/reports");
    }

    /// A rule with no folder covers only the calls whose rule is the same.
    #[test]
    fn a_rule_with_no_folder_covers_only_itself() {
        let test = bash("cargo test").expect("a rule");
        assert!(test.covers(&bash("cargo test --lib").expect("a rule")));
        assert!(!test.covers(&bash("cargo build").expect("a rule")));
        let write = SessionRule::for_call("write", &json!({ "path": "a.rs" })).expect("a rule");
        let outside = folder("write", WRITE_OUTSIDE_RULE, "/data/reports/q3.md").expect("a rule");
        assert!(
            !write.covers(&outside),
            "a safe write's rule never covers a risky one"
        );
        assert!(!outside.covers(&write));
    }
}
