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
    ".", "bash", "builtin", "chroot", "command", "csh", "dash", "doas", "env", "eval", "exec",
    "find", "fish", "ionice", "ksh", "nice", "nohup", "parallel", "setsid", "sh", "source", "ssh",
    "stdbuf", "su", "sudo", "tcsh", "time", "timeout", "watch", "xargs", "zsh",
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
    /// when that is a subcommand (`cargo test`, but `ls` for `ls -la`).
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

/// The program a simple command runs, with its subcommand.
fn program(command: &str) -> Option<String> {
    if command.contains(SHELL_SYNTAX) {
        return None;
    }
    let mut words = command.split_whitespace();
    let first = words.next()?;
    let name = Path::new(first).file_name()?.to_str()?;
    if first.contains('=')
        || first.contains(NOT_LITERAL)
        || first.starts_with('-')
        || COMMAND_RUNNERS.contains(&name)
    {
        return None;
    }
    let subcommand = words.next().filter(|word| {
        word.starts_with(|c: char| c.is_ascii_lowercase())
            && word
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    });
    Some(match subcommand {
        Some(subcommand) => format!("{first} {subcommand}"),
        None => first.to_string(),
    })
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
