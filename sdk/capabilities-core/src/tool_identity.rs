//! Canonical identities for built-in capability tools.
//!
//! Tool schema names are still emitted as strings at the model/API boundary, but
//! policy code should parse them once into this enum before branching. That
//! keeps run-loop filters, grounding guards, and history rendering from growing
//! independent string taxonomies.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ToolIdentity {
    Read,
    Write,
    Edit,
    Bash,
    TextSearch,
    RepoMap,
    AstSearch,
    DetectLanguages,
    WebSearch,
    WebFetch,
}

impl ToolIdentity {
    pub const ALL: &'static [Self] = &[
        Self::Read,
        Self::Write,
        Self::Edit,
        Self::Bash,
        Self::TextSearch,
        Self::RepoMap,
        Self::AstSearch,
        Self::DetectLanguages,
        Self::WebSearch,
        Self::WebFetch,
    ];

    pub const IO_CODE_ALL: &'static [Self] = &[
        Self::Read,
        Self::Write,
        Self::Edit,
        Self::Bash,
        Self::TextSearch,
        Self::RepoMap,
        Self::AstSearch,
        Self::DetectLanguages,
    ];

    pub const WEB_ALL: &'static [Self] = &[Self::WebSearch, Self::WebFetch];

    pub const GATHERING: &'static [Self] = &[
        Self::Read,
        Self::RepoMap,
        Self::TextSearch,
        Self::AstSearch,
        Self::WebSearch,
        Self::WebFetch,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Edit => "edit",
            Self::Bash => "bash",
            Self::TextSearch => "text_search",
            Self::RepoMap => "repo_map",
            Self::AstSearch => "ast_search",
            Self::DetectLanguages => "detect_languages",
            Self::WebSearch => "web_search",
            Self::WebFetch => "web_fetch",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "read" => Some(Self::Read),
            "write" => Some(Self::Write),
            "edit" => Some(Self::Edit),
            "bash" => Some(Self::Bash),
            "text_search" => Some(Self::TextSearch),
            "repo_map" => Some(Self::RepoMap),
            "ast_search" => Some(Self::AstSearch),
            "detect_languages" => Some(Self::DetectLanguages),
            "web_search" => Some(Self::WebSearch),
            "web_fetch" => Some(Self::WebFetch),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_gathering(self) -> bool {
        matches!(
            self,
            Self::Read
                | Self::RepoMap
                | Self::TextSearch
                | Self::AstSearch
                | Self::WebSearch
                | Self::WebFetch
        )
    }

    /// Whether the call `self(args)` gathers context, for the run loop's
    /// convergence accounting: every [`Self::is_gathering`] tool, plus a `bash`
    /// call whose command only inspects files (see
    /// [`is_shell_inspection_command`]). A weak model that explores with
    /// `cat`/`grep` instead of `read`/`text_search` must trip the same volume
    /// bound, or it never trips it at all.
    #[must_use]
    pub fn is_gathering_call(self, args: &serde_json::Value) -> bool {
        if self.is_gathering() {
            return true;
        }
        matches!(self, Self::Bash)
            && args
                .get("command")
                .and_then(serde_json::Value::as_str)
                .is_some_and(is_shell_inspection_command)
    }

    #[must_use]
    pub const fn is_search(self) -> bool {
        matches!(self, Self::TextSearch | Self::AstSearch)
    }

    #[must_use]
    pub const fn is_inspection(self) -> bool {
        matches!(
            self,
            Self::Read | Self::TextSearch | Self::AstSearch | Self::RepoMap | Self::DetectLanguages
        )
    }

    #[must_use]
    pub const fn writes_file(self) -> bool {
        matches!(self, Self::Write | Self::Edit)
    }

    #[must_use]
    pub const fn uses_path_arg(self) -> bool {
        matches!(
            self,
            Self::Read
                | Self::Write
                | Self::Edit
                | Self::TextSearch
                | Self::AstSearch
                | Self::RepoMap
                | Self::DetectLanguages
        )
    }
}

/// Shell commands that only inspect the tree or file contents (`ls`, `cat`,
/// `grep`, …). A `bash` call whose command starts with one of these is the
/// model reaching for the shell to *read*, which the structured tools do
/// better: `read` returns numbered lines, `text_search` every match with
/// `file:line`, while shell output comes back clamped. One list serves the io
/// capability's redirect hint and the run loop's convergence accounting, so
/// both agree on what "reading through the shell" means.
pub const SHELL_INSPECTION_COMMANDS: &[&str] = &[
    "ls", "find", "tree", "cat", "pwd", "dir", "du", "stat", "head", "tail", "wc", "grep", "rg",
    "file", "less", "more", "bat", "fd",
];

/// Whether `command`'s first word is one of [`SHELL_INSPECTION_COMMANDS`]. A
/// leading `cd <dir> &&` (or `cd <dir>;`) is skipped so `cd crates && ls`
/// still counts. Pipelines and compound commands are judged by their first
/// command only: `cat f | wc -l` counts, `cargo test | tail` does not.
#[must_use]
pub fn is_shell_inspection_command(command: &str) -> bool {
    first_shell_command(command)
        .first()
        .is_some_and(|program| SHELL_INSPECTION_COMMANDS.contains(program))
}

/// The words of `command`'s first command: its program and arguments, up to
/// the first `|`, `&&`, `||` or `;`. A leading `cd <dir> &&` (or `cd <dir>;`)
/// is skipped, so `cd src && nl -ba f | head` gives `["nl", "-ba", "f"]`.
/// Empty for an empty command or a bare `cd`.
#[must_use]
pub fn first_shell_command(command: &str) -> Vec<&str> {
    let mut tokens = command.split_whitespace().peekable();
    if tokens.peek() == Some(&"cd") && !tokens.any(|t| t == "&&" || t.ends_with(';')) {
        return Vec::new();
    }
    let mut words = Vec::new();
    for token in tokens {
        if matches!(token, "|" | "&&" | "||" | ";") {
            break;
        }
        if let Some(word) = token.strip_suffix(';') {
            words.extend(Some(word).filter(|w| !w.is_empty()));
            break;
        }
        words.push(token);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::{first_shell_command, is_shell_inspection_command, ToolIdentity};

    #[test]
    fn parses_every_canonical_name_round_trip() {
        for tool in ToolIdentity::ALL {
            assert_eq!(ToolIdentity::parse(tool.as_str()), Some(*tool));
        }
    }

    #[test]
    fn gathering_set_matches_convergence_policy() {
        let gathering: Vec<&str> = ToolIdentity::GATHERING
            .iter()
            .copied()
            .map(ToolIdentity::as_str)
            .collect();
        assert_eq!(
            gathering,
            [
                "read",
                "repo_map",
                "text_search",
                "ast_search",
                "web_search",
                "web_fetch"
            ]
        );
        for tool in ToolIdentity::ALL {
            assert_eq!(
                tool.is_gathering(),
                ToolIdentity::GATHERING.contains(tool),
                "{tool:?}"
            );
        }
    }

    #[test]
    fn shell_inspection_is_judged_by_the_first_command() {
        assert!(is_shell_inspection_command("cat Cargo.toml"));
        assert!(is_shell_inspection_command("grep -r memory sdk/"));
        assert!(is_shell_inspection_command("ls -la"));
        assert!(is_shell_inspection_command("  head -100 GUIDELINES.md"));
        assert!(is_shell_inspection_command("cat f | wc -l"));
        assert!(is_shell_inspection_command("cd crates && ls"));
        assert!(is_shell_inspection_command("cd crates; ls"));
        // Running things is what bash is for.
        assert!(!is_shell_inspection_command("cargo test"));
        assert!(!is_shell_inspection_command("cargo test | tail -20"));
        assert!(!is_shell_inspection_command("cd crates && cargo build"));
        assert!(!is_shell_inspection_command("cd crates"));
        assert!(!is_shell_inspection_command(""));
        // A shell loop is opaque to a first-token check — documented, not caught.
        assert!(!is_shell_inspection_command(
            "for d in sdk/*/; do cat $d/Cargo.toml; done"
        ));
    }

    #[test]
    fn the_first_command_is_its_words_up_to_a_separator() {
        assert_eq!(
            first_shell_command("cd src && nl -ba f | head"),
            ["nl", "-ba", "f"]
        );
        assert_eq!(
            first_shell_command("git show HEAD:f"),
            ["git", "show", "HEAD:f"]
        );
        assert_eq!(
            first_shell_command("cd src; sed -n 1,5p f; ls"),
            ["sed", "-n", "1,5p", "f"]
        );
        assert_eq!(first_shell_command("make && cargo test"), ["make"]);
        assert_eq!(first_shell_command("a || b"), ["a"]);
        assert!(first_shell_command("cd src").is_empty());
        assert!(first_shell_command("   ").is_empty());
    }

    #[test]
    fn a_bash_inspection_call_counts_as_gathering() {
        let cat = serde_json::json!({"command": "cat Cargo.toml"});
        let test = serde_json::json!({"command": "cargo test"});
        assert!(ToolIdentity::Bash.is_gathering_call(&cat));
        assert!(!ToolIdentity::Bash.is_gathering_call(&test));
        assert!(!ToolIdentity::Bash.is_gathering_call(&serde_json::json!({})));
        // Read/search tools gather regardless of arguments; writers never do.
        assert!(ToolIdentity::Read.is_gathering_call(&serde_json::json!({})));
        assert!(!ToolIdentity::Edit.is_gathering_call(&cat));
    }
}
