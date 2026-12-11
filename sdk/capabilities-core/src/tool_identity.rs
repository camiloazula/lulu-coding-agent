//! Canonical identities for built-in capability tools.
//!
//! Tool schema names are still emitted as strings at the model/API boundary, but
//! policy code should parse them once into this enum before branching. That
//! keeps run-loop filters, grounding guards, and history rendering from growing
//! independent string taxonomies.

use std::borrow::Cow;

use model::tool_display::command_label;
use model::{LabelTarget, ToolDisplay, ToolLabel, ToolTarget};

use crate::shell_line::{ShellLine, ShellScope};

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
    /// The skills capability's `use_skill`: loads a skill's guide.
    UseSkill,
    /// The io capability's `wait`: blocks on the session's background job.
    Wait,
    /// The io capability's `stop`: ends the session's background job.
    Stop,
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
        Self::UseSkill,
        Self::Wait,
        Self::Stop,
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
        Self::Wait,
        Self::Stop,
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
            Self::UseSkill => "use_skill",
            Self::Wait => "wait",
            Self::Stop => "stop",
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
            "use_skill" => Some(Self::UseSkill),
            "wait" => Some(Self::Wait),
            "stop" => Some(Self::Stop),
            _ => None,
        }
    }

    /// How a call of this tool reads to a person (design spec §9.6): its
    /// verb and target. The one source of a canonical tool's label: its
    /// `#[tool(canonical)]` definition takes it from here, and so does a
    /// frontend replaying a call it never saw start.
    #[must_use]
    pub const fn display(self) -> ToolDisplay {
        let (verb, target) = match self {
            Self::Read => ("Read", ToolTarget::Path("path")),
            Self::Write => ("Create", ToolTarget::Path("path")),
            Self::Edit => ("Edit", ToolTarget::Path("path")),
            Self::Bash => ("Run", ToolTarget::Command("command")),
            Self::TextSearch | Self::AstSearch => ("Search", ToolTarget::Pattern),
            Self::RepoMap => ("Map", ToolTarget::Folder("path")),
            Self::DetectLanguages => ("Detect", ToolTarget::Text("languages")),
            Self::WebSearch => ("Search", ToolTarget::Text("web: {query}")),
            Self::WebFetch => ("Fetch", ToolTarget::Text("{url}")),
            Self::UseSkill => ("Use", ToolTarget::Text("{name} skill")),
            Self::Wait => ("Wait", ToolTarget::Text("for the background job")),
            Self::Stop => ("Stop", ToolTarget::Text("the background job")),
        };
        ToolDisplay {
            verb: Cow::Borrowed(verb),
            target,
        }
    }

    /// Whether the tool bounds its own result to what the model can use
    /// whole, so the run loop never spills it to a file: `read` clamps its
    /// excerpt and pages by line range, and `repo_map` folds into one row per
    /// directory past its budget. A spill of either would show the model a
    /// head and a tail it cannot page to the part it wanted.
    #[must_use]
    pub const fn bounds_its_own_result(self) -> bool {
        matches!(self, Self::Read | Self::RepoMap)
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
    /// no-progress streak: every [`Self::is_gathering`] tool, plus a `bash`
    /// call whose line [`ShellLineKind::gathers`] (it starts with an
    /// inspection program and writes no file outside scratch). A weak model
    /// that explores with `cat`/`grep` instead of `read`/`text_search` must
    /// be counted in the same streak, or its streak never grows.
    #[must_use]
    pub fn is_gathering_call(self, args: &serde_json::Value, scope: ShellScope<'_>) -> bool {
        if self.is_gathering() {
            return true;
        }
        matches!(self, Self::Bash)
            && args
                .get("command")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|command| classify_shell_line(command, scope).gathers())
    }

    #[must_use]
    pub const fn is_search(self) -> bool {
        matches!(self, Self::TextSearch | Self::AstSearch)
    }

    /// Whether this tool returns text written by someone outside the session (a
    /// web page, a search API), which the run loop marks as evidence, never
    /// instructions ([`crate::mark_external_content`]).
    #[must_use]
    pub const fn carries_external_content(self) -> bool {
        matches!(self, Self::WebSearch | Self::WebFetch)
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

/// The argument that holds the path, in a `read`, `write` or `edit` call: the
/// calls the file guard judges before anything else decides.
pub const PATH_ARG: &str = "path";

/// The argument that holds the whole new content of a file, in a `write`
/// call: what the secrets guard reads before anything else decides. The io
/// capability's own tests pin that it is the tool's argument.
pub const CONTENT_ARG: &str = "content";

/// The argument that holds the text that takes the place of the old one, in
/// an `edit` call: what the secrets guard reads. Pinned like [`CONTENT_ARG`].
pub const REPLACEMENT_ARG: &str = "new_str";

/// The argument that holds the address, in a call that fetches one.
pub const URL_ARG: &str = "url";

/// Whether `tool_name` is the canonical `web_fetch`, whose [`URL_ARG`] the
/// URL guard judges before anything else decides. Every other tool that
/// fetches or sends an address declares it (`model::ToolDef::guarded`, the
/// `#[tool]` macro's `guards(address = "url")`), and the gate reads the
/// declaration; this stays for the one canonical tool, and for a call the
/// gate reads by name alone.
#[must_use]
pub fn fetches_url(tool_name: &str) -> bool {
    ToolIdentity::parse(tool_name) == Some(ToolIdentity::WebFetch)
}

/// The prefix of the name the MCP capability gives a tool it discovered:
/// `mcp__<name parts>__<tool>`: the parts of the server's name (the
/// user's server; or the plugin and, unless it is the plugin's main server,
/// the server) and the tool, joined by `__`. The MCP capability builds every such name from
/// this, so the gate that reads a call's address arguments cannot disagree
/// with it.
pub const MCP_TOOL_PREFIX: &str = "mcp__";

/// The longest name an MCP server may have.
pub const MAX_SERVER_NAME: usize = 64;

/// Why `name` cannot be an MCP server's name, or `None` when it can: ASCII
/// letters, digits, `-` and `_`, 1 to [`MAX_SERVER_NAME`] characters, starting
/// and ending with a letter or digit, and holding no `__`.
///
/// A server's name is a part of its tools' names, which are split at `__`, and
/// the tool name's sanitizer turns other characters into `_`: a name that
/// passes here keeps its parts apart, and the sanitizer leaves it as it is.
#[must_use]
pub fn server_name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() || name.len() > MAX_SERVER_NAME {
        return Some("the name is empty or longer than 64 characters");
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Some("the name has a character other than letters, digits, `-` and `_`");
    }
    let edge = |byte: Option<&u8>| byte.is_some_and(u8::is_ascii_alphanumeric);
    if !edge(name.as_bytes().first()) || !edge(name.as_bytes().last()) {
        return Some("the name must start and end with a letter or digit");
    }
    if name.contains("__") {
        return Some("the name holds `__`, which separates the parts of a tool's name");
    }
    None
}

/// The most characters a model-facing tool name has. The Anthropic/OpenAI
/// tool-name constraint is `^[a-zA-Z0-9_-]{1,64}$`; a longer or otherwise
/// invalid name is rejected with a 400, so every exposed `mcp__server__tool`
/// name is clamped to this.
pub const MAX_TOOL_NAME_LEN: usize = 64;

/// The most characters a part of a tool's name keeps ([`tool_name_part`]). The
/// whole name is clamped as well ([`MAX_TOOL_NAME_LEN`]); this only bounds one
/// part before it is joined, and no part can be longer than the whole.
pub const MAX_TOOL_NAME_PART: usize = MAX_TOOL_NAME_LEN;

/// `raw` as a part of a tool's name: ASCII letters, digits, `-` and `_`, every
/// other character a `_`, and a run of `_` (written or made) one `_`, so no
/// part holds the `__` that separates the parts. At most
/// [`MAX_TOOL_NAME_PART`] characters; `unnamed` for a `raw` that leaves
/// nothing.
#[must_use]
pub fn tool_name_part(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_was_underscore = false;
    for ch in raw.chars() {
        let next = if ch.is_ascii_alphanumeric() || ch == '-' {
            last_was_underscore = false;
            ch
        } else if last_was_underscore {
            continue;
        } else {
            last_was_underscore = true;
            '_'
        };
        out.push(next);
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "unnamed".to_string()
    } else {
        trimmed.chars().take(MAX_TOOL_NAME_PART).collect()
    }
}

/// The name MCP server `id` goes by, to the model and to the people who read
/// it. `plugin` is the plugin that declared the server (`None` for one the
/// user configured) and `user_ids` the ids of every server the user
/// configured:
///
/// - a server the user configured: its id;
/// - a plugin's server named like its plugin (`<plugin>/<plugin>`, the
///   plugin's main server): the plugin's name, unless the user configured a
///   server that makes the same part of a tool's name, which keeps it;
/// - any other plugin server: its id, `<plugin>/<server>`.
#[must_use]
pub fn mcp_server_name(
    id: &str,
    plugin: Option<&str>,
    user_ids: impl IntoIterator<Item = impl AsRef<str>>,
) -> String {
    let Some(plugin) = plugin else {
        return id.to_owned();
    };
    if id
        .strip_prefix(plugin)
        .and_then(|rest| rest.strip_prefix('/'))
        != Some(plugin)
    {
        return id.to_owned();
    }
    // The user's server displaces the plugin's main server when it goes by
    // the same part of a tool's name, whatever the spelling: `a_b` and the
    // plugin `a.b` both make `a_b`.
    let part = tool_name_part(plugin);
    if user_ids
        .into_iter()
        .any(|user| tool_name_part(user.as_ref()) == part)
    {
        id.to_owned()
    } else {
        plugin.to_owned()
    }
}

/// The MCP capability's own `mcp_call_tool`, which calls any tool of a server
/// by name with its arguments in `arguments`.
pub const MCP_CALL_TOOL: &str = "mcp_call_tool";

/// The MCP capability's own `mcp_get_prompt`, which renders a prompt of a server
/// with the `arguments` it carries, sent to that server like a tool's.
pub const MCP_GET_PROMPT: &str = "mcp_get_prompt";

/// The keys, compared as ASCII text without regard to case, whose string value
/// in an MCP tool call's arguments is judged as an address: `url`, `uri` and
/// `href`, when the value has a scheme of [`MCP_ADDRESS_SCHEMES`]. lulu has no
/// metadata on a discovered tool that says which argument is an address, so the
/// key and the scheme are what tell.
pub const MCP_ADDRESS_KEYS: [&str; 3] = ["url", "uri", "href"];

/// The schemes, compared as ASCII text without regard to case, that make a value
/// under an address key an address the URL guard reads. Any other value (a
/// server's own `repo://owner/name`, a path `/docs/page`, `#anchor`, an empty
/// string) names no place a fetch reaches and is not judged, so a tool that takes
/// such an identifier is not asked about on every call. A `file:` value is
/// judged (the guard finds `local_file`).
pub const MCP_ADDRESS_SCHEMES: [&str; 6] = ["http", "https", "ws", "wss", "ftp", "file"];

/// The addresses an MCP tool call carries, or `None` when `tool_name` is not
/// one. For a discovered tool (`mcp__server__tool`) these are the top-level
/// string arguments whose key is one of [`MCP_ADDRESS_KEYS`]; for
/// `mcp_call_tool` and `mcp_get_prompt` the same keys of their `arguments` object,
/// which is where the called tool's (or prompt's) arguments are. A value that
/// is not a string, one with no scheme of [`MCP_ADDRESS_SCHEMES`], a key nested
/// deeper and any other key are not read.
#[must_use]
pub fn mcp_addresses<'a>(tool_name: &str, args: &'a serde_json::Value) -> Option<Vec<&'a str>> {
    let arguments = if tool_name == MCP_CALL_TOOL || tool_name == MCP_GET_PROMPT {
        args.get("arguments")?
    } else if tool_name.starts_with(MCP_TOOL_PREFIX) {
        args
    } else {
        return None;
    };
    let found = arguments
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| {
            MCP_ADDRESS_KEYS
                .iter()
                .any(|address| key.eq_ignore_ascii_case(address))
        })
        .filter_map(|(_, value)| value.as_str())
        .filter(|value| has_address_scheme(value))
        .collect();
    Some(found)
}

/// The keys, compared as ASCII text without regard to case, whose string value
/// in an MCP tool call's arguments is judged as a path by the file guard:
/// `path`, `file`, `filename`, `dir` and `directory`. As with
/// [`MCP_ADDRESS_KEYS`], the key is what tells until tool metadata can.
pub const MCP_PATH_KEYS: [&str; 5] = ["path", "file", "filename", "dir", "directory"];

/// The keys, compared as ASCII text without regard to case, whose string value
/// in an MCP tool call's arguments is judged as a shell line by the shell
/// guard: `command`, `cmd` and `script`.
pub const MCP_COMMAND_KEYS: [&str; 3] = ["command", "cmd", "script"];

/// The paths an MCP tool call carries, or `None` when `tool_name` is not one:
/// the string arguments under a key of [`MCP_PATH_KEYS`], read where
/// [`mcp_addresses`] reads, that carry their own place. That is a path from
/// the root (`/etc/hosts`), from the home directory (`~/.ssh/id_rsa`) or, on
/// Windows, from a drive (`C:\Users`) or a share (`\\server\share`). A
/// relative path (`src/main.rs`, `../x`) is resolved by the server against a
/// folder lulu does not know (a server of its own, or on another machine), so
/// it names no place here and is not read: a guess would ask with a wrong
/// reason.
#[must_use]
pub fn mcp_paths<'a>(tool_name: &str, args: &'a serde_json::Value) -> Option<Vec<&'a str>> {
    let found = mcp_strings(tool_name, args, &MCP_PATH_KEYS)?
        .into_iter()
        .filter(|path| carries_its_place(path))
        .collect();
    Some(found)
}

/// The shell lines an MCP tool call carries, or `None` when `tool_name` is not
/// one: the string arguments under a key of [`MCP_COMMAND_KEYS`], read where
/// [`mcp_addresses`] reads, that hold anything but whitespace.
#[must_use]
pub fn mcp_commands<'a>(tool_name: &str, args: &'a serde_json::Value) -> Option<Vec<&'a str>> {
    let found = mcp_strings(tool_name, args, &MCP_COMMAND_KEYS)?
        .into_iter()
        .filter(|command| !command.trim().is_empty())
        .collect();
    Some(found)
}

/// Every top-level string argument of an MCP tool call, whatever its key, or
/// `None` when `tool_name` is not one: the text the call sends to its server,
/// which the secrets guard reads for a credential. Read where
/// [`mcp_addresses`] reads.
#[must_use]
pub fn mcp_texts<'a>(tool_name: &str, args: &'a serde_json::Value) -> Option<Vec<&'a str>> {
    mcp_strings(tool_name, args, &[])
}

/// The top-level string arguments of an MCP tool call under a key of `keys`
/// (compared as ASCII text without regard to case; every key when `keys` is
/// empty), or `None` when `tool_name` is not an MCP tool call. For a discovered tool
/// (`mcp__server__tool`) the arguments are `args`; for `mcp_call_tool` and
/// `mcp_get_prompt` the `arguments` object they carry.
fn mcp_strings<'a>(
    tool_name: &str,
    args: &'a serde_json::Value,
    keys: &[&str],
) -> Option<Vec<&'a str>> {
    let arguments = if tool_name == MCP_CALL_TOOL || tool_name == MCP_GET_PROMPT {
        args.get("arguments")?
    } else if tool_name.starts_with(MCP_TOOL_PREFIX) {
        args
    } else {
        return None;
    };
    let found = arguments
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| {
            keys.is_empty() || keys.iter().any(|known| key.eq_ignore_ascii_case(known))
        })
        .filter_map(|(_, value)| value.as_str())
        .collect();
    Some(found)
}

/// Whether `path` says where it is on its own: from the root, the home
/// directory, a Windows drive or a share. Leading spaces are ignored, as a
/// server is likely to ignore them too.
fn carries_its_place(path: &str) -> bool {
    let path = path.trim_start();
    if path.starts_with(['/', '~', '\\']) {
        return true;
    }
    let mut chars = path.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(drive), Some(':'), Some('/' | '\\')) if drive.is_ascii_alphabetic()
    )
}

/// Whether `value` starts with a scheme of [`MCP_ADDRESS_SCHEMES`] and a `:`, as
/// a URL parser reads it: the leading and trailing control characters and
/// spaces it strips, and the tabs and line breaks it drops anywhere, are ignored,
/// so ` http://x` and `ht\ntp://x` are addresses as they are to the server.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn has_address_scheme(value: &str) -> bool {
    let cleaned: String = value
        .trim_matches(|c: char| c.is_ascii_control() || c == ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    cleaned.split_once(':').is_some_and(|(scheme, _)| {
        MCP_ADDRESS_SCHEMES
            .iter()
            .any(|known| scheme.eq_ignore_ascii_case(known))
    })
}

/// What a step shows for a call of `name` when only its name is known (a
/// call replayed from history): a canonical tool's own label, else its name
/// made readable. A live call carries the label its definition declares.
#[must_use]
pub fn tool_label(name: &str, args: &serde_json::Value) -> ToolLabel {
    ToolIdentity::parse(name).map_or_else(
        || ToolLabel::fallback(name, args),
        |identity| identity.display().label(args),
    )
}

/// What a `wait`'s label says before the command of its job.
const WAIT_LEAD: &str = "for ";

/// What a step shows for a `wait` or a `stop` made on the job that runs
/// `command`: `Wait for cargo test`, `Stop cargo test`. The command reads as
/// a `bash` step's does ([`command_label`]), so a frontend cuts it by width
/// the same way. A tool that is neither, or a command with nothing to show,
/// has its static label ([`ToolIdentity::display`]).
#[must_use]
pub fn job_label(identity: ToolIdentity, command: &str) -> ToolLabel {
    let mut label = identity.display().label(&serde_json::Value::Null);
    let shown = command_label(command);
    if shown.is_empty() {
        return label;
    }
    match identity {
        ToolIdentity::Wait => label.target = LabelTarget::Text(format!("{WAIT_LEAD}{shown}")),
        ToolIdentity::Stop => label.target = LabelTarget::Text(shown),
        _ => {}
    }
    label
}

/// The words before the command, and the command, of a label [`job_label`]
/// made for a `wait` or a `stop`: for a frontend that sets the command in
/// code, as a `Run` row's. `None` for any other label, and for the static one
/// of a step that names no job.
#[must_use]
pub fn split_job_label(identity: ToolIdentity, label: &ToolLabel) -> Option<(&'static str, &str)> {
    let LabelTarget::Text(text) = &label.target else {
        return None;
    };
    let lead = match identity {
        ToolIdentity::Wait => WAIT_LEAD,
        ToolIdentity::Stop => "",
        _ => return None,
    };
    let command = text.strip_prefix(lead)?;
    let fixed = identity.display().label(&serde_json::Value::Null);
    (label.target != fixed.target).then_some((lead, command))
}

/// Shell programs that inspect the tree or file contents (`ls`, `cat`,
/// `grep`, …). A `bash` line that starts with one of these is the model
/// reaching for the shell to *read*, which the structured tools do better:
/// `read` returns the numbered lines `edit` works from, and `text_search`
/// every match with `file:line`. One list serves the io capability's
/// hint and the run loop's gathering streak, so both agree on what "reading
/// through the shell" means ([`classify_shell_line`]; a line made only of
/// these and the filters of [`SHELL_FILTER_COMMANDS`] is [`ShellLineKind::Reads`]).
pub const SHELL_INSPECTION_COMMANDS: &[&str] = &[
    "ls", "find", "tree", "cat", "pwd", "dir", "du", "stat", "head", "tail", "wc", "grep", "rg",
    "file", "less", "more", "bat", "fd",
];

/// Programs that only filter what is piped into them, allowed after an
/// inspection program in a line that is still [`ShellLineKind::Reads`] (`grep
/// -rn x src | sort | uniq -c`). Not `sed`, `awk`, `xargs`, `sh` or any other
/// program that can change a file or run another command; `tee` names files
/// ([`ShellLine::redirects_to_file`]).
pub const SHELL_FILTER_COMMANDS: &[&str] = &[
    "head", "tail", "sort", "uniq", "wc", "cut", "tr", "nl", "grep", "rg", "egrep", "fgrep",
    "column", "less", "more",
];

/// Options after which an otherwise reading program writes a file or runs a
/// program, by program: `find -delete`, `sort -o out`, `tree -o out`, `fd -x
/// cmd`, `rg --pre cmd`.
pub(crate) fn has_writing_form(program: &str, args: &[&str]) -> bool {
    let has = |wanted: &[&str]| args.iter().any(|arg| wanted.contains(arg));
    let starts = |prefix: &str| args.iter().any(|arg| arg.starts_with(prefix));
    match program {
        "find" => {
            has(&["-delete", "-exec", "-execdir", "-ok", "-okdir"])
                || starts("-fprint")
                || starts("-fls")
        }
        // `-o file`, `-ofile`, `-uo file` (a cluster with an `o`), `--output`.
        "sort" => args.iter().any(|arg| {
            (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('o'))
                || *arg == "--output"
                || arg.starts_with("--output=")
                || arg.starts_with("--compress-program")
        }),
        "tree" => args.iter().any(|arg| {
            (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('o'))
                || arg.starts_with("--output")
        }),
        "fd" => has(&["-x", "-X", "--exec", "--exec-batch"]),
        "rg" => starts("--pre"),
        // `uniq INPUT OUTPUT` writes OUTPUT.
        "uniq" => args.iter().filter(|arg| !arg.starts_with('-')).count() > 1,
        _ => false,
    }
}

/// Whether `command`'s first word is one of [`SHELL_INSPECTION_COMMANDS`]. A
/// leading `cd <dir> &&` (or `cd <dir>;`) is skipped so `cd crates && ls`
/// still counts. Pipelines and compound commands are judged by their first
/// command only: `cat f | wc -l` counts, `cargo test | tail` does not.
///
/// This is the first program alone: `cat > f << 'EOF'` and `ls && rm x` start
/// with an inspection program too. What a run loop or a hint means by
/// *reading through the shell* is [`is_shell_inspection_command`].
#[must_use]
pub fn runs_inspection_program(command: &str) -> bool {
    first_shell_command(command)
        .first()
        .is_some_and(|program| SHELL_INSPECTION_COMMANDS.contains(program))
}

/// What a `bash` line is to the guards: one classification, three outcomes
/// for a line that starts with an inspection program, and the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellLineKind {
    /// Known to only read: every command of the line is an inspection program
    /// or a pure filter ([`SHELL_FILTER_COMMANDS`]), none has a writing form
    /// (`find -delete`, `sort -o`), nothing in it is unknown to the tokenizer
    /// ([`ShellLine::unmodelled`]) and it redirects to no file but a device.
    /// A gathering call; the one kind that may earn the hint.
    Reads,
    /// Redirects or `tee`s to a real file that is no device and no scratch
    /// ([`ShellLine::writes_file`]), whatever its programs are:
    /// `cat > prog.c << 'EOF'`. No gathering call, and when it succeeds a
    /// change of the workspace.
    WritesFile,
    /// The first program is an inspection program, and the line is neither of
    /// the above: another program later in it (`find . | xargs grep x`, `cat f
    /// | awk …`, `ls && rm x`, `a || echo b`), a writing form, something not
    /// modelled (`ls $(pwd)`), or a redirect to a scratch file. The code
    /// cannot say it only reads, and **it may change files**; the guards still
    /// treat it as a read, as every such line was treated before: a gathering
    /// call, counted by the repeat guard, and a successful run is no change of
    /// the workspace, so that a model that repeats it is stopped. It never
    /// earns the hint.
    Unknown,
    /// The first program is not an inspection program (`cargo test`, `sed -i`,
    /// `cp`): no gathering call, and a change of the workspace when it
    /// succeeds.
    NotInspection,
}

impl ShellLineKind {
    /// Whether the line is a gathering call (counts in the no-progress streak).
    #[must_use]
    pub const fn gathers(self) -> bool {
        matches!(self, Self::Reads | Self::Unknown)
    }
}

/// Classify the `bash` line `command` ([`ShellLineKind`]). `scope` says where
/// the workspace is, so that a file in it is never taken for scratch.
#[must_use]
pub fn classify_shell_line(command: &str, scope: ShellScope<'_>) -> ShellLineKind {
    let line = ShellLine::parse(command);
    if line.writes_file(scope) {
        ShellLineKind::WritesFile
    } else if !runs_inspection_program(command) {
        ShellLineKind::NotInspection
    } else if line.unmodelled || line.redirects_to_file() || !every_command_reads(&line) {
        ShellLineKind::Unknown
    } else {
        ShellLineKind::Reads
    }
}

/// What the io capability's hint says of a `bash` line: which structured
/// tool the line should have used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellHintKind {
    /// The line only reads files or lists directories: `read` returns the
    /// numbered lines, and `repo_map` an overview.
    Reads,
    /// The line searches (`grep -r`, `rg`, `find`, a `grep` over files),
    /// whatever else it does: `text_search` returns every match with
    /// `file:line` and says when it stopped at its limit, and a shell
    /// search does neither.
    Search,
}

/// Programs a line may run to say or set something before the command that
/// matters, which read and write nothing: `cd`, a banner (`echo "=== x ==="`).
const SHELL_PRELUDE_COMMANDS: &[&str] = &["cd", "echo", "printf", "true", ":"];

/// The `grep` flags that take a value, as one letter: their value is the
/// next word, not a file.
const GREP_VALUED_FLAGS: &str = "efmABCdD";

/// `command` past the prelude it starts with: `cd <dir>` (alone, or before
/// `&&`, `;` or a line break) and `echo`/`printf` banners, in any order.
fn without_prelude(command: &str) -> &str {
    let mut rest = command.trim_start();
    loop {
        let after_banner = model::tool_display::strip_banners(rest);
        // A bare `cd` leaves nothing; a line that is no `cd` is returned as it
        // is, so equal lengths say nothing more was taken.
        let after_cd = strip_leading_cd(after_banner).unwrap_or("").trim_start();
        if after_cd.len() == rest.len() {
            return rest;
        }
        rest = after_cd;
    }
}

/// Whether the command `program args…` of a line searches files, as a hint
/// takes it: `find` and `fd` (unless they write), `rg` as the first command of
/// the line (nothing can be piped into it) or with a path, `grep` with a
/// recursive flag or with files after its pattern. A `grep` or `rg` that only
/// filters what is piped into it is no search.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_search_segment(program: &str, args: &[&str], first: bool) -> bool {
    if has_writing_form(program, args) {
        return false;
    }
    let operands = |valued: &str| {
        let mut count = 0;
        let mut skip = false;
        for arg in args {
            if std::mem::take(&mut skip) {
                continue;
            }
            if let Some(flag) = arg
                .strip_prefix('-')
                .filter(|f| !f.starts_with('-') && !f.is_empty())
            {
                skip = flag.ends_with(|c: char| valued.contains(c));
            } else if !arg.starts_with('-') {
                count += 1;
            }
        }
        count
    };
    match program {
        "find" | "fd" => true,
        "rg" => first || operands("efmABCgtTdj") >= 2,
        "grep" | "egrep" | "fgrep" => {
            args.iter().any(|arg| {
                arg.strip_prefix("--").map_or_else(
                    || {
                        arg.strip_prefix('-')
                            .is_some_and(|flags| flags.contains(['r', 'R']))
                    },
                    |long| long.contains("recursive"),
                )
            }) || operands(GREP_VALUED_FLAGS) >= 2
        }
        _ => false,
    }
}

/// What the io capability's hint says of the `bash` line `command`, or `None`
/// for a line it is not for. The line is read past a prelude of `cd` and
/// `echo` banners, so that `cd /project && echo "=== a ===" && grep -rn x .`
/// is a search, and each command of it is judged, not only the first: a line
/// of inspection programs and filters that names a search is a
/// [`ShellHintKind::Search`], one without is [`ShellHintKind::Reads`]; a line
/// that does other things as well (`cargo build; grep -rn x src`) is a
/// `Search` when one of its commands searches, and none otherwise (`cargo
/// test | grep FAIL` filters, and is no search). A line that redirects to a
/// file, or that the tokenizer cannot read to the end, gets none: it is not
/// known to only read, and a model that is told so about a line that does more
/// stops trusting the hint.
///
/// This is not [`classify_shell_line`]: that one decides what a run loop's
/// guards do with the line (what counts as a gathering call, what as a change
/// of the workspace), and widening it to see through a banner would turn a
/// status poll (`echo "polling"; pgrep -f x`) into a read that the repeat
/// guard refuses. The hint only says something.
#[must_use]
pub fn shell_hint_kind(command: &str) -> Option<ShellHintKind> {
    let line = ShellLine::parse(without_prelude(command));
    if line.unmodelled || line.redirects_to_file() {
        return None;
    }
    let programs = line.programs();
    let search = programs
        .iter()
        .enumerate()
        .any(|(at, (program, args))| is_search_segment(program, args, at == 0));
    let reads = programs
        .split_first()
        .is_some_and(|((first, first_args), later)| {
            let only_reads = |program: &str, args: &[&str], allowed: &[&str]| {
                allowed.contains(&program) && !has_writing_form(program, args)
            };
            only_reads(first, first_args, SHELL_INSPECTION_COMMANDS)
                && later.iter().all(|(program, args)| {
                    only_reads(program, args, SHELL_INSPECTION_COMMANDS)
                        || only_reads(program, args, SHELL_FILTER_COMMANDS)
                        || SHELL_PRELUDE_COMMANDS.contains(program)
                        || *program == "tee"
                })
        });
    match (reads, search) {
        (_, true) => Some(ShellHintKind::Search),
        (true, false) => Some(ShellHintKind::Reads),
        (false, false) => None,
    }
}

/// Whether `command` is known to only read ([`ShellLineKind::Reads`]).
#[must_use]
pub fn is_shell_inspection_command(command: &str, scope: ShellScope<'_>) -> bool {
    classify_shell_line(command, scope) == ShellLineKind::Reads
}

/// Whether every command of `line` is an inspection program (the first, after a
/// leading `cd <dir>`) or a pure filter, with no writing form.
fn every_command_reads(line: &ShellLine) -> bool {
    let parsed = line.programs();
    // A leading `cd <dir>` aside.
    let rest = match parsed.split_first() {
        Some((("cd", _), rest)) => rest,
        _ => parsed.as_slice(),
    };
    let reads = |program: &str, args: &[&str], allowed: &[&str]| {
        allowed.contains(&program) && !has_writing_form(program, args)
    };
    let Some(((first, first_args), later)) = rest.split_first() else {
        return false;
    };
    reads(first, first_args, SHELL_INSPECTION_COMMANDS)
        && later.iter().all(|(program, args)| {
            reads(program, args, SHELL_INSPECTION_COMMANDS)
                || reads(program, args, SHELL_FILTER_COMMANDS)
                // A `tee` that names a file is a redirect, which keeps the
                // line from being `Reads`; one that names none is a filter.
                || *program == "tee"
        })
}

/// `command` without a leading `cd <dir> &&` (or `cd <dir>;`, or `cd <dir>`
/// on a line of its own): what follows it, which may be empty. A command that
/// does not start with `cd` is returned as it is (less leading whitespace).
/// `None` for a `cd` that is not followed by `&&`, `;` or a line break: the
/// command is only a change of directory.
///
/// A line break ends the `cd` as `;` does: a model that writes `cd /project`
/// and then its command on the next line gets that command judged, not a
/// `cd` that takes the rest of the lines for its arguments.
#[must_use]
pub fn strip_leading_cd(command: &str) -> Option<&str> {
    strip_cd(command, true)
}

/// [`strip_leading_cd`], with or without the line break ending the `cd`. The
/// run loop's classification ([`first_shell_command`]) does not take it: it
/// reads a `cd` on its own line as it always did, so that `cd /proj` and
/// `tail -n 20 /tmp/x.log` on the next line stays no read, and a poll of a
/// running job is never a refused repeat.
fn strip_cd(command: &str, newline_ends: bool) -> Option<&str> {
    let command = command.trim_start();
    let mut offset = 0;
    let mut first = true;
    loop {
        // The next whitespace-separated word, and where it ends.
        let rest = command[offset..].trim_start();
        if rest.is_empty() {
            // Only `cd …` and nothing after it, or no command at all.
            return if first { Some(command) } else { None };
        }
        let start = command.len() - rest.len();
        // A break between the last word and this one ends the `cd`.
        if newline_ends && !first && command[offset..start].contains('\n') {
            return Some(&command[offset..]);
        }
        let end = start + rest.find(char::is_whitespace).unwrap_or(rest.len());
        let word = &command[start..end];
        offset = end;
        if first {
            if word != "cd" {
                return Some(command);
            }
            first = false;
        } else if word == "&&" || word.ends_with(';') {
            return Some(&command[end..]);
        }
    }
}

/// The words of `command`'s first command: its program and arguments, up to
/// the first `|`, `&&`, `||` or `;`. A leading `cd <dir> &&` (or `cd <dir>;`)
/// is skipped, so `cd src && nl -ba f | head` gives `["nl", "-ba", "f"]`.
/// Empty for an empty command or a bare `cd`. A `cd` on a line of its own is
/// not skipped here (see [`strip_cd`]): `cd src\nls` gives nothing.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn first_shell_command(command: &str) -> Vec<&str> {
    let Some(rest) = strip_cd(command, false) else {
        return Vec::new();
    };
    let mut words = Vec::new();
    for token in rest.split_whitespace() {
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
    use super::{
        classify_shell_line, fetches_url, first_shell_command, job_label, mcp_addresses,
        mcp_commands, mcp_paths, mcp_server_name, mcp_texts, runs_inspection_program,
        server_name_problem, shell_hint_kind, strip_leading_cd, tool_label, tool_name_part,
        ShellHintKind, ShellLineKind, ToolIdentity, MAX_SERVER_NAME, MAX_TOOL_NAME_PART,
    };
    use crate::shell_line::ShellScope;

    /// [`super::is_shell_inspection_command`] with no workspace known.
    fn is_shell_inspection_command(line: &str) -> bool {
        super::is_shell_inspection_command(line, ShellScope::NONE)
    }

    /// [`classify_shell_line`] with no workspace known.
    fn kind(line: &str) -> ShellLineKind {
        classify_shell_line(line, ShellScope::NONE)
    }

    fn shell_line_writes_file(line: &str) -> bool {
        crate::shell_line::shell_line_writes_file(line, ShellScope::NONE)
    }

    #[test]
    fn parses_every_canonical_name_round_trip() {
        for tool in ToolIdentity::ALL {
            assert_eq!(ToolIdentity::parse(tool.as_str()), Some(*tool));
        }
    }

    /// An MCP call's path arguments are read under their keys, whatever the
    /// key's case and wherever the call puts its arguments, and only a path
    /// that carries its own place is kept: a relative one is the server's to
    /// resolve. A tool that is not an MCP tool has none.
    #[test]
    fn an_mcp_calls_paths_are_the_ones_that_carry_their_place() {
        use serde_json::json;
        let args = json!({
            "path": "/etc/hosts",
            "FILE": "~/.ssh/id_rsa",
            "dir": "src",
            "Directory": "../x",
            "filename": " C:\\Users\\me\\x",
            "share": "\\\\server\\share",
            "root": "/not-a-path-key",
            "cmd": 7
        });
        // In the order the arguments map keeps its keys.
        let mut found = mcp_paths("mcp__fs__read", &args).expect("an MCP call");
        found.sort_unstable();
        assert_eq!(found, [" C:\\Users\\me\\x", "/etc/hosts", "~/.ssh/id_rsa"]);
        assert_eq!(
            mcp_paths(
                "mcp_call_tool",
                &json!({ "arguments": { "path": "\\\\srv\\s" } })
            ),
            Some(vec!["\\\\srv\\s"])
        );
        assert_eq!(
            mcp_paths("mcp__fs__read", &json!({ "path": "c:/x", "file": "c:x" })),
            Some(vec!["c:/x"])
        );
        assert_eq!(mcp_paths("read", &args), None);
        assert_eq!(mcp_paths("mcp_list_tools", &args), None);
    }

    /// An MCP call's command arguments are read under their keys, and one
    /// that holds only whitespace is not a line.
    #[test]
    fn an_mcp_calls_commands_are_read_under_their_keys() {
        use serde_json::json;
        let args = json!({ "command": "rm -rf ~", "CMD": "  ", "script": "ls", "run": "x" });
        assert_eq!(
            mcp_commands("mcp__shell__run", &args),
            Some(vec!["rm -rf ~", "ls"])
        );
        assert_eq!(
            mcp_commands("mcp_get_prompt", &json!({ "arguments": { "cmd": "ls" } })),
            Some(vec!["ls"])
        );
        assert_eq!(mcp_commands("bash", &args), None);
    }

    /// Every string argument of an MCP call is text sent to its server,
    /// whatever its key; a value that is no string is not.
    #[test]
    fn an_mcp_calls_texts_are_every_string_argument() {
        use serde_json::json;
        let args = json!({ "query": "a", "path": "/b", "n": 3, "items": ["c"] });
        let mut found = mcp_texts("mcp__notes__add", &args).expect("an MCP call");
        found.sort_unstable();
        assert_eq!(found, ["/b", "a"]);
        assert_eq!(
            mcp_texts("mcp_call_tool", &json!({ "arguments": { "body": "x" } })),
            Some(vec!["x"])
        );
        assert_eq!(mcp_texts("read", &args), None);
    }

    /// The canonical labels (design spec §9.6): one-word verbs, and the
    /// workspace root in words.
    #[test]
    fn each_canonical_tool_reads_as_a_verb_and_its_target() {
        use serde_json::json;
        for (name, args, shown) in [
            ("read", json!({ "path": "src/main.rs" }), "Read src/main.rs"),
            ("read", json!({ "path": "." }), "Read project"),
            ("write", json!({ "path": "new.rs" }), "Create new.rs"),
            ("edit", json!({ "path": "lib.rs" }), "Edit lib.rs"),
            (
                "bash",
                json!({ "command": "cargo test\nmore" }),
                "Run cargo test",
            ),
            (
                "text_search",
                json!({ "pattern": "todo", "path": "src" }),
                "Search \"todo\" in src",
            ),
            (
                "ast_search",
                json!({ "pattern": "fn $N", "language": "rust" }),
                "Search \"fn $N\"",
            ),
            ("repo_map", json!({}), "Map project"),
            ("repo_map", json!({ "path": "sdk" }), "Map sdk"),
            ("detect_languages", json!({}), "Detect languages"),
            (
                "web_search",
                json!({ "query": "ratatui" }),
                "Search web: ratatui",
            ),
            (
                "web_fetch",
                json!({ "url": "https://example.com/a" }),
                "Fetch example.com/a",
            ),
            ("use_skill", json!({ "name": "review" }), "Use review skill"),
        ] {
            assert_eq!(tool_label(name, &args).text(), shown, "{name}");
        }
        for tool in ToolIdentity::ALL {
            assert!(
                model::tool_display::is_one_word_verb(&tool.display().verb),
                "{tool:?}"
            );
        }
        assert_eq!(
            tool_label("search_issues", &json!({})).text(),
            "Search issues",
            "an unknown tool's name made readable"
        );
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

    /// A line that starts with a reading program but writes a file changes
    /// the workspace: it is not reading through the shell. The program alone
    /// is still `cat`.
    #[test]
    fn a_line_that_writes_a_file_is_not_an_inspection() {
        for line in [
            "cat > f.c << 'EOF'\nint main(void) { return 0; }\nEOF",
            "cat >> notes.txt <<EOF\nmore\nEOF",
            "echo x > f",
            "head -n 3 a > b",
            "ls > listing.txt",
            "cd src && ls | tee out.txt",
            "grep -rn todo . &> found.txt",
            "cat a 2> err.log",
        ] {
            assert!(!is_shell_inspection_command(line), "{line}");
        }
        for line in [
            "cat > f.c << 'EOF'\nx\nEOF",
            "ls > listing.txt",
            "cat a 2> err.log",
        ] {
            assert!(runs_inspection_program(line), "{line}");
        }
        // Not a write: a descriptor copy, a redirect to nowhere, a `>` in a
        // quote, a `>` in a heredoc's body, input.
        for line in [
            "cat f 2>&1",
            "grep -rn todo . 2>/dev/null",
            "ls > /dev/null",
            "grep '>' f",
            "cat f | grep \"a > b\"",
            "cat << EOF\nx > y\nEOF",
            "cat < f",
            "ls | tee",
        ] {
            assert!(is_shell_inspection_command(line), "{line}");
        }
    }

    /// The three outcomes of a line that starts with an inspection program,
    /// and the rest, line by line. `Reads` is true of the whole line or it is
    /// not said; a line the code cannot say only reads is `Unknown` and is
    /// still a gathering call, as every such line was before: it may change
    /// files, and the guards bound a repeat of it all the same.
    #[test]
    fn a_line_is_classified_into_one_of_the_outcomes() {
        use ShellLineKind::{NotInspection, Reads, Unknown, WritesFile};
        let table: &[(&str, ShellLineKind)] = &[
            // READS: every command an inspection program or a pure filter, no
            // writing form, nothing unmodelled, no file written.
            ("cat Cargo.toml", Reads),
            ("  head -100 GUIDELINES.md", Reads),
            ("cat f | head -n 5", Reads),
            ("grep -rn x src | sort | uniq -c", Reads),
            ("cd sub && ls -la", Reads),
            ("cd sub; ls", Reads),
            ("find . -name '*.rs' | wc -l", Reads),
            ("ls; pwd", Reads),
            ("ls && pwd || ls", Reads),
            ("cat a b | sort -n | uniq", Reads),
            ("ls | LANG=C sort", Reads),
            ("ls | cut -d. -f1 | tr a-z A-Z | column -t", Reads),
            ("cat f | tee", Reads),
            ("ls > /dev/null 2>&1", Reads),
            ("cat f 2>&1", Reads),
            ("cat << EOF\nx > y\nEOF", Reads),
            // WRITES A FILE: a real file that is no scratch and no device,
            // whatever the programs are.
            ("cat > f.c << 'EOF'\nint x;\nEOF", WritesFile),
            ("cat >> notes.txt <<EOF\nmore\nEOF", WritesFile),
            ("echo x > f", WritesFile),
            ("ls > listing.txt", WritesFile),
            ("cd src && ls | tee out.txt", WritesFile),
            ("grep -rn todo . &> found.txt", WritesFile),
            ("cat a 2> err.log", WritesFile),
            ("grep $'it\\'s' f > out", WritesFile),
            ("ls $((1<<2))\necho x > f", WritesFile),
            ("make > build.log", WritesFile),
            // UNKNOWN: starts with an inspection program, and is neither: a
            // program later in the line, a writing form, an unmodelled
            // construct, a redirect to scratch. Gathering, repeat-guarded, no
            // change, no hint.
            ("find . -name '*.txt' | xargs grep -n TODO", Unknown),
            ("cat f | awk '{print $1}'", Unknown),
            ("grep x f | sed -n 1,5p", Unknown),
            ("cat a.txt 2>/dev/null || echo missing", Unknown),
            ("wc -l $(find . -name '*.rs')", Unknown),
            ("ls $(pwd)", Unknown),
            ("grep -rl old src | xargs sed -i 's/old/new/'", Unknown),
            ("ls && rm -rf build", Unknown),
            ("ls\nrm x", Unknown),
            ("ls; rm x", Unknown),
            ("ls || rm x", Unknown),
            ("ls & rm x", Unknown),
            ("ls | xargs touch", Unknown),
            ("ls | sed s/a/b/", Unknown),
            ("ls | sh", Unknown),
            ("find . -name '*.o' -delete", Unknown),
            ("find . -exec rm {} \\;", Unknown),
            ("find . -execdir rm {} +", Unknown),
            ("find . -ok rm {} \\;", Unknown),
            ("find . -fprint out.txt", Unknown),
            ("find . -fls out.txt", Unknown),
            ("cat a | sort --output=b", Unknown),
            ("cat a | sort -uo b", Unknown),
            ("cat f | uniq in out", Unknown),
            ("tree -o listing.txt", Unknown),
            ("fd -x rm", Unknown),
            ("rg --pre ./filter x", Unknown),
            ("cat \"$(ls > /tmp/x)\"", Unknown),
            ("cat `ls`", Unknown),
            ("cat <> f", Unknown),
            ("ls $((1<<2))", Unknown),
            ("cat f | awk '{print}' > /tmp/out", Unknown),
            ("grep -rn foo . > /tmp/g.txt && cat /tmp/g.txt", Unknown),
            ("ls > /tmp/x", Unknown),
            ("cat a.rs | tee /tmp/copy", Unknown),
            // NOT AN INSPECTION: the first program is not one.
            ("cargo test", NotInspection),
            ("cargo test | tail -20", NotInspection),
            ("cd crates && cargo build", NotInspection),
            ("cd crates", NotInspection),
            ("echo hi", NotInspection),
            ("sed -i s/a/b/ f", NotInspection),
            ("cp a b", NotInspection),
            ("", NotInspection),
            ("for d in sdk/*/; do cat $d/Cargo.toml; done", NotInspection),
            ("sudo ls", NotInspection),
            // The first word is the program, as it always was.
            ("LANG=C ls", NotInspection),
            ("eval ls", NotInspection),
            ("echo x > /tmp/scratch", NotInspection),
            ("[[ a > b ]]", NotInspection),
        ];
        for (line, expected) in table {
            let found = kind(line);
            assert_eq!(found, *expected, "{line:?}");
            assert_eq!(
                found.gathers(),
                matches!(found, Reads | Unknown),
                "{line:?}"
            );
            assert_eq!(
                is_shell_inspection_command(line),
                found == Reads,
                "{line:?}"
            );
        }
        // A `[[ … ]]`'s `>` is a comparison, no write.
        assert!(!shell_line_writes_file("[[ a > b ]]"));
        // The program alone is what the sanitizer asks.
        for line in [
            "cat > f.c << 'EOF'\nx\nEOF",
            "ls && rm x",
            "ls > listing.txt",
        ] {
            assert!(runs_inspection_program(line), "{line}");
        }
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
    fn a_leading_cd_is_stripped_and_a_bare_one_is_none() {
        assert_eq!(strip_leading_cd("cd /app && pytest -x"), Some(" pytest -x"));
        assert_eq!(strip_leading_cd("  cd /app; ls"), Some(" ls"));
        assert_eq!(strip_leading_cd("cd /app &&"), Some(""));
        assert_eq!(strip_leading_cd("pytest -x"), Some("pytest -x"));
        assert_eq!(strip_leading_cd("  pytest -x"), Some("pytest -x"));
        // Extra spaces and tabs around `&&`, and a multi-byte directory name.
        assert_eq!(strip_leading_cd("cd  /app   &&\t ls"), Some("\t ls"));
        assert_eq!(
            strip_leading_cd("cd /répertoire/日本 && ls é"),
            Some(" ls é")
        );
        assert_eq!(strip_leading_cd("cd /日本; ls"), Some(" ls"));
        assert_eq!(strip_leading_cd("cd /app&&ls"), None);
        assert_eq!(strip_leading_cd("cd /app"), None);
        assert_eq!(strip_leading_cd("cd"), None);
        assert_eq!(strip_leading_cd("cdx /app && ls"), Some("cdx /app && ls"));
        assert_eq!(strip_leading_cd(""), Some(""));
        // A line break ends the `cd` as `;` does: the next line is the command.
        assert_eq!(
            strip_leading_cd("cd /app\ngrep -rn x ."),
            Some("\ngrep -rn x .")
        );
        assert_eq!(strip_leading_cd("cd /app \n  ls"), Some(" \n  ls"));
        assert_eq!(strip_leading_cd("cd /app\n"), None);
        assert_eq!(strip_leading_cd("cd /app\r\nls"), Some("\r\nls"));
    }

    #[test]
    fn a_bash_inspection_call_counts_as_gathering() {
        let cat = serde_json::json!({"command": "cat Cargo.toml"});
        let test = serde_json::json!({"command": "cargo test"});
        let none = ShellScope::NONE;
        assert!(ToolIdentity::Bash.is_gathering_call(&cat, none));
        assert!(!ToolIdentity::Bash.is_gathering_call(&test, none));
        assert!(!ToolIdentity::Bash.is_gathering_call(&serde_json::json!({}), none));
        // A heredoc that writes a file gathers nothing: it changes the workspace.
        let heredoc = serde_json::json!({"command": "cat > f.c << 'EOF'\nint x;\nEOF"});
        assert!(!ToolIdentity::Bash.is_gathering_call(&heredoc, none));
        // A line not known to only read, that starts with a reading program,
        // gathers as it always did: the repeat guard bounds a model that
        // repeats it.
        for command in [
            "find . -name '*.rs' | xargs grep -n TODO",
            "cat f | awk '{print $1}'",
            "grep x f | sed -n 1,5p",
            "cat a.txt 2>/dev/null || echo missing",
            "wc -l $(find . -name '*.rs')",
            "ls $(pwd)",
            "ls && rm -rf build",
        ] {
            let args = serde_json::json!({ "command": command });
            assert!(
                ToolIdentity::Bash.is_gathering_call(&args, none),
                "{command}"
            );
        }
        // Read/search tools gather regardless of arguments; writers never do.
        assert!(ToolIdentity::Read.is_gathering_call(&serde_json::json!({}), none));
        assert!(!ToolIdentity::Edit.is_gathering_call(&cat, none));
    }

    /// The one call whose address the URL guard reads by name: the
    /// canonical `web_fetch`. Every other fetching tool declares its address
    /// (`ToolDef::guarded`) and is not matched here.
    #[test]
    fn the_calls_that_send_an_address_are_named_once() {
        assert!(fetches_url("web_fetch"));
        for name in [
            "open_page",
            "web_search",
            "page_snapshot",
            "mcp_call_tool",
            "",
        ] {
            assert!(!fetches_url(name), "{name}");
        }
    }

    /// An MCP call's addresses: the top-level string arguments keyed `url`,
    /// `uri` or `href` of a discovered tool, and the same keys of
    /// `mcp_call_tool`'s `arguments`. Nothing else is read.
    #[test]
    fn an_mcp_calls_addresses_are_its_url_uri_and_href_strings() {
        use serde_json::json;
        let read = |name: &str, args: serde_json::Value| -> Option<Vec<String>> {
            mcp_addresses(name, &args).map(|found| found.into_iter().map(String::from).collect())
        };
        assert_eq!(
            read(
                "mcp__fetch__get",
                json!({ "url": "http://a/", "URI": "http://b/", "Href": "http://c/" })
            )
            .map(|mut found| {
                found.sort();
                found
            }),
            Some(vec![
                "http://a/".to_string(),
                "http://b/".to_string(),
                "http://c/".to_string()
            ])
        );
        // Another key, a longer key, a nested key and a value that is no
        // string are not addresses.
        assert_eq!(
            read(
                "mcp__s__t",
                json!({ "link": "http://a/", "urls": "http://b/", "x": { "url": "http://c/" },
                        "href": 3, "uri": null, "url ": "http://d/" })
            ),
            Some(vec![])
        );
        // `mcp_call_tool` carries the called tool's arguments in `arguments`.
        assert_eq!(
            read(
                "mcp_call_tool",
                json!({ "server": "s", "tool": "t", "url": "http://not-this/",
                        "arguments": { "url": "http://a/" } })
            ),
            Some(vec!["http://a/".to_string()])
        );
        assert_eq!(read("mcp_call_tool", json!({ "server": "s" })), None);
        assert_eq!(
            read("mcp_call_tool", json!({ "arguments": "http://a/" })),
            Some(vec![])
        );
        // `mcp_get_prompt` sends its `arguments` to the server like a call does.
        assert_eq!(
            read(
                "mcp_get_prompt",
                json!({ "server": "s", "prompt": "p", "url": "http://not-this/",
                        "arguments": { "href": "https://a/", "x": "http://b/" } })
            ),
            Some(vec!["https://a/".to_string()])
        );
        assert_eq!(read("mcp_get_prompt", json!({ "server": "s" })), None);
        // Only a value with a web scheme is an address: a server's own
        // identifier, a path, an anchor, an empty string and another scheme
        // name no place a fetch reaches.
        for value in [
            "repo://owner/name",
            "/docs/page",
            "docs/page",
            "#anchor",
            "",
            "   ",
            "mailto:me@example.com",
            "javascript:alert(1)",
            "httpx://a/",
            "http",
            "see http://a/",
            "//a/b",
        ] {
            assert_eq!(
                read(
                    "mcp__s__t",
                    json!({ "uri": value, "href": value, "url": value })
                ),
                Some(vec![]),
                "{value:?}"
            );
        }
        // Every web scheme is, in any case, and as a URL parser reads it:
        // leading spaces and controls and line breaks inside are ignored.
        for value in [
            "http://a/",
            "HTTPS://a/",
            "Ws://a/",
            "wss://a/",
            "ftp://a/",
            "file:///etc/passwd",
            "http:a",
            " http://a/",
            "\thttp://a/ ",
            "ht\ntp://a/",
            "ht\ttps://a/",
        ] {
            assert_eq!(
                read("mcp__s__t", json!({ "uri": value })),
                Some(vec![value.to_string()]),
                "{value:?}"
            );
        }
        // Not an MCP tool: no address is read here.
        assert_eq!(read("web_fetch", json!({ "url": "http://a/" })), None);
        assert_eq!(read("mcp_list_tools", json!({ "url": "http://a/" })), None);
        // A call whose arguments are no object has none.
        assert_eq!(read("mcp__s__t", json!("http://a/")), Some(vec![]));
    }

    #[test]
    fn a_server_name_is_letters_digits_hyphen_and_underscore_with_no_double_underscore() {
        let longest = "a".repeat(MAX_SERVER_NAME);
        for good in ["a", "a-b", "a_b", "A1", longest.as_str()] {
            assert_eq!(server_name_problem(good), None, "{good}");
        }
        let too_long = "a".repeat(MAX_SERVER_NAME + 1);
        for bad in [
            "a.b",
            "a/b",
            "a__b",
            "notes__local",
            "_a",
            "a_",
            "-a",
            "a-",
            "\u{fc}ber",
            "",
            too_long.as_str(),
            "a._b",
            "a_.b",
        ] {
            assert!(server_name_problem(bad).is_some(), "{bad:?}");
        }
        assert!(server_name_problem("a__b").unwrap().contains("`__`"));
        assert!(server_name_problem("a.b").unwrap().contains("character"));
        assert!(server_name_problem("_a").unwrap().contains("start and end"));
    }

    #[test]
    fn a_plugins_main_server_goes_by_the_plugin_unless_a_user_server_has_its_name() {
        let none: [&str; 0] = [];
        assert_eq!(mcp_server_name("notes", None, none), "notes");
        assert_eq!(
            mcp_server_name("lulu-exa/lulu-exa", Some("lulu-exa"), none),
            "lulu-exa"
        );
        assert_eq!(
            mcp_server_name("lulu-exa/other", Some("lulu-exa"), none),
            "lulu-exa/other"
        );
        assert_eq!(
            mcp_server_name("lulu-exa/lulu-exa", Some("lulu-exa"), ["lulu-exa"]),
            "lulu-exa/lulu-exa"
        );
        // Another spelling of the same part of a tool's name displaces it too.
        assert_eq!(mcp_server_name("a.b/a.b", Some("a.b"), ["a_b"]), "a.b/a.b");
        assert_eq!(mcp_server_name("a.b/a.b", Some("a.b"), ["other"]), "a.b");
        // A server that only starts like the plugin is not its main server.
        assert_eq!(mcp_server_name("p/pp", Some("p"), none), "p/pp");
    }

    #[test]
    fn a_tool_name_part_has_no_double_underscore() {
        assert_eq!(
            tool_name_part("slack/search messages"),
            "slack_search_messages"
        );
        assert_eq!(tool_name_part("a__b"), "a_b");
        assert_eq!(tool_name_part("!!!"), "unnamed");
        assert_eq!(tool_name_part(&"a".repeat(80)).len(), MAX_TOOL_NAME_PART);
    }

    /// A `cd` on a line of its own is a prelude for the hint and the labels
    /// (`strip_leading_cd`), which see the command after it. The run loop's
    /// classification reads it as it always did: a poll that starts with a
    /// `cd` line is no read, so the repeat guard can never end a turn that is
    /// waiting for a job. A banner in front of a command is not read as the
    /// command either.
    #[test]
    fn a_cd_on_its_own_line_is_a_prelude() {
        assert_eq!(
            strip_leading_cd("cd /app\ngrep -rn x ."),
            Some("\ngrep -rn x .")
        );
        for line in [
            "cd /app\ngrep -rn x .",
            "cd /app\n\nls -la",
            "cd /proj\ntail -n 20 /tmp/x.log",
            "cd /app\ncargo test",
        ] {
            assert_eq!(kind(line), ShellLineKind::NotInspection, "{line}");
        }
        assert!(!runs_inspection_program("cd /app\ncat Cargo.toml"));
        assert!(runs_inspection_program("cd /app && cat Cargo.toml"));
        // The run loop's classification still does not see through a banner,
        // so a poll is no read, and never a refused repeat.
        for poll in [
            "echo \"=== poll ===\"; pgrep -f cargo",
            "echo poll && sleep 2 && ls /tmp/log",
            "echo \"===\"; grep -rn x .",
        ] {
            assert_eq!(kind(poll), ShellLineKind::NotInspection, "{poll}");
        }
    }

    /// The hint reads each command of a line past a prelude of `cd` and
    /// banners, and says what the line is.
    #[test]
    fn the_hint_sees_a_search_after_a_banner_and_anywhere_in_the_line() {
        use ShellHintKind::{Reads, Search};
        let hint = shell_hint_kind;
        // The session's lines: a banner, a `cd`, then the search.
        for line in [
            "echo \"=== unsafe ===\"; grep -rniE 'unsafe|todo' clients | head -30",
            "cd /Users/me/proj\necho \"=== a ===\" && grep -rn x . | head",
            "cd /Users/me/proj && rg -n 'process::exit'",
            "find . -name '*.rs' -not -path '*/target/*' | xargs wc -l",
            "echo \"== a ==\"; grep -rn a src; echo \"== b ==\"; grep -rn b src",
            "cargo build && grep -rn TODO src",
            "grep -n foo src/lib.rs src/main.rs",
            "grep -c foo src/lib.rs",
            "ls src; find . -name '*.toml'",
        ] {
            assert_eq!(hint(line), Some(Search), "{line}");
        }
        for line in [
            "cat Cargo.toml",
            "cd /Users/me/proj\nls -la",
            "echo \"=== files ===\"; ls src; echo; wc -l src/*.rs",
            "head -50 f.rs | tail -20",
            "grep -n foo | head",
        ] {
            assert_eq!(hint(line), Some(Reads), "{line}");
        }
        // No hint: not reading or searching, or not known to only read.
        for line in [
            "cargo test",
            "cargo test 2>&1 | grep -n FAIL",
            "echo \"=== poll ===\"; pgrep -f cargo",
            "echo hi | grep hi",
            "sleep 5; cat /tmp/log | tail -3 > /tmp/out",
            "grep -rn x . > /tmp/out",
            "cat > f.c << 'EOF'\nint x;\nEOF",
            "grep -rn $(cat pat) .",
            "find . -name '*.orig' -delete",
            "",
        ] {
            assert_eq!(hint(line), None, "{line}");
        }
        // A grep of a file after a pattern with a valued flag is a filter, not
        // a search of one file.
        assert_eq!(hint("cargo test | grep -A 3 FAIL"), None);
    }

    /// A wait and a stop name the job's command as a `Run` row does: the
    /// line that does something, past a `cd` and a banner; and say nothing
    /// they cannot know when the command has nothing to show.
    #[test]
    fn a_wait_and_a_stop_name_the_command_of_their_job() {
        use super::split_job_label;
        let wait = job_label(ToolIdentity::Wait, "just verify");
        assert_eq!(wait.text(), "Wait for just verify");
        let stop = job_label(ToolIdentity::Stop, "cd /work/app && cargo test\nexit 0");
        assert_eq!(stop.verb, "Stop");
        assert_eq!(stop.text(), "Stop cargo test");
        let banner = job_label(ToolIdentity::Wait, "echo '== go ==' && make all\nmake more");
        assert_eq!(banner.text(), "Wait for make all");
        // Nothing to show: the static label, which reads as it always did.
        assert_eq!(
            job_label(ToolIdentity::Wait, "").text(),
            "Wait for the background job"
        );
        assert_eq!(
            job_label(ToolIdentity::Stop, "  ").text(),
            "Stop the background job"
        );
        // A frontend sets the command in code: the words before it, and it.
        assert_eq!(
            split_job_label(ToolIdentity::Wait, &wait),
            Some(("for ", "just verify"))
        );
        assert_eq!(
            split_job_label(ToolIdentity::Stop, &stop),
            Some(("", "cargo test"))
        );
        assert_eq!(
            split_job_label(ToolIdentity::Wait, &job_label(ToolIdentity::Wait, "")),
            None,
            "the static label names no job"
        );
        assert_eq!(split_job_label(ToolIdentity::Read, &wait), None);
        // Not a job tool: its own label.
        assert_eq!(
            job_label(ToolIdentity::Read, "ls").verb,
            ToolIdentity::Read
                .display()
                .label(&serde_json::Value::Null)
                .verb
        );
    }
}
