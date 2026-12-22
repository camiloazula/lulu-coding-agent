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
//! A call the gate found risky has no rule, with one exception
//! ([`SessionRule::for_asked`]): a file call whose only finding is that it
//! reaches beyond the workspace is covered by a rule keyed by the kind of call
//! and the folder. A local address (a dev server on `localhost`) is asked
//! every time.

use std::path::{Component, Path, PathBuf};

use model::RiskFinding;
use serde_json::Value;

use crate::ToolIdentity;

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
/// the program it runs (`cargo test`), for a file call beyond the workspace
/// the folder. Kept in memory for its session only, never saved.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionRule {
    tool: String,
    program: Option<String>,
    /// For a rule kept for a file call beyond the workspace, the folder it
    /// covers, at any depth below. `tool` is then the kind of call (`read`
    /// or `write`), not one tool's name.
    folder: Option<PathBuf>,
    /// What the tool belongs to (`model::ToolDef::owner`), when its name can
    /// pass to another owner: an MCP tool's server id and its own name there.
    /// A rule never covers a call of a tool another owner has under the same
    /// name: another server's, or another tool of the same server.
    owner: Option<String>,
}

impl SessionRule {
    /// The rule bound to `owner`, what the tool of the call belongs to.
    #[must_use]
    pub fn owned_by(mut self, owner: Option<&str>) -> Self {
        self.owner = owner.map(str::to_owned);
        self
    }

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
    /// allowed once, with one exception.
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
    /// A finding of any other rule (a local address included: `web_fetch`
    /// refuses one itself, and an MCP tool's is asked every time), a second
    /// finding, another tool and a rule kept for a call with no risks
    /// never cover a risky call.
    #[must_use]
    pub fn for_asked(tool_name: &str, args: &Value, risks: &[RiskFinding]) -> Option<Self> {
        if risks.is_empty() {
            return Self::for_call(tool_name, args);
        }
        for_folder(tool_name, risks, crate::guard_paths::tool_home())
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

    /// What the rule covers, in words: the program, the reads or writes under
    /// a folder, or the tool's name.
    #[must_use]
    pub fn words(&self) -> &str {
        self.program.as_deref().unwrap_or(&self.tool)
    }

    fn of(tool_name: &str, program: Option<String>) -> Self {
        Self {
            tool: tool_name.to_string(),
            program,
            folder: None,
            owner: None,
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
    // A search names the folder it walks; a file's folder holds it. Built
    // from its parts, so that it is named with the platform's one separator.
    let folder: PathBuf = match identity {
        ToolIdentity::Read | ToolIdentity::Write | ToolIdentity::Edit => place.parent()?,
        _ => place,
    }
    .components()
    .collect();
    let depth = folder
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count();
    if depth < 2 || home.is_some_and(|home| holds(&folder, &home)) {
        return None;
    }
    Some(SessionRule {
        tool: kind.to_string(),
        program: Some(format!("{verb} under {}", folder.display())),
        folder: Some(folder),
        owner: None,
    })
}

/// Whether `home` is `folder` or lies below it. Windows finds a folder by its
/// name in any case, so there the case is not compared: the wider answer only
/// withholds a rule.
fn holds(folder: &Path, home: &Path) -> bool {
    if cfg!(windows) {
        let folded = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
        folded(home).starts_with(folded(folder))
    } else {
        home.starts_with(folder)
    }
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
    word.starts_with(|ch: char| ch.is_ascii_alphanumeric())
        && word
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '+'))
        && !never_a_rule(word)
}

/// A bare subcommand (`test`, `status`, `nextest`), matching
/// `^[a-z][a-z0-9-]*$`, that runs no command given after it and is not
/// itself a runner or interpreter, so a runner missing from
/// [`NEVER_A_RULE`] still gets no rule for one (`valgrind node`).
fn is_subcommand(word: &str) -> bool {
    word.starts_with(|ch: char| ch.is_ascii_lowercase())
        && word
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        && !RUNNER_SUBCOMMANDS.contains(&word)
        && !never_a_rule(word)
}

/// Whether `word` is in [`NEVER_A_RULE`], matched lowercased, as it is
/// (`m4`) or without trailing version digits (`Python3` is `python`).
fn never_a_rule(word: &str) -> bool {
    let name = word.to_ascii_lowercase();
    NEVER_A_RULE.contains(&name.as_str())
        || NEVER_A_RULE.contains(&name.trim_end_matches(|ch: char| ch.is_ascii_digit()))
}

/// A plain flag with no value: a long one (`--lib`), matching
/// `^--[A-Za-z0-9][A-Za-z0-9-]*$`, or one or two short ones (`-V`, `-la`),
/// matching `^-[A-Za-z0-9]{1,2}$`. A longer short word is an option with
/// its value attached (`-Osh`, `-xreboot`, `-fevil`), so it is not one.
fn is_plain_flag(word: &str) -> bool {
    if let Some(name) = word.strip_prefix("--") {
        name.starts_with(|ch: char| ch.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    } else {
        word.strip_prefix('-').is_some_and(|name| {
            (1..=2).contains(&name.len()) && name.chars().all(|ch| ch.is_ascii_alphanumeric())
        })
    }
}

#[cfg(test)]
mod tests;
