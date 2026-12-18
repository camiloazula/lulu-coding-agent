//! Canonical identities for built-in capability tools.
//!
//! Tool schema names are still emitted as strings at the model/API boundary, but
//! policy code should parse them once into this enum before branching. That
//! keeps run-loop filters, grounding guards, and history rendering from growing
//! independent string taxonomies.

use std::borrow::Cow;

use model::tool_display::command_label;
use model::{LabelTarget, ToolDisplay, ToolLabel, ToolTarget};

use crate::{classify_shell_line, ShellScope};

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
    /// call whose line [`ShellLineKind::gathers`](shell_syntax::ShellLineKind::gathers)
    /// (it starts with an inspection program and writes no file outside
    /// scratch). A weak model that explores with `cat`/`grep` instead of
    /// `read`/`text_search` must be counted in the same streak, or its streak
    /// never grows.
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
pub fn server_name_problem(name: &str) -> Option<ServerNameProblem> {
    if name.is_empty() || name.len() > MAX_SERVER_NAME {
        return Some(ServerNameProblem::Length);
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Some(ServerNameProblem::Character);
    }
    let edge = |byte: Option<&u8>| byte.is_some_and(u8::is_ascii_alphanumeric);
    if !edge(name.as_bytes().first()) || !edge(name.as_bytes().last()) {
        return Some(ServerNameProblem::Edge);
    }
    if name.contains("__") {
        return Some(ServerNameProblem::DoubleUnderscore);
    }
    None
}

/// The rule of [`server_name_problem`] a name breaks. Its `Display` is the
/// sentence a plugin's row and a configured server's row show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ServerNameProblem {
    /// Empty, or longer than [`MAX_SERVER_NAME`].
    #[error("the name is empty or longer than 64 characters")]
    Length,
    /// A character other than an ASCII letter, a digit, `-` or `_`.
    #[error("the name has a character other than letters, digits, `-` and `_`")]
    Character,
    /// It starts or ends with `-` or `_`.
    #[error("the name must start and end with a letter or digit")]
    Edge,
    /// It holds `__`, which splits a tool's name into its parts.
    #[error("the name holds `__`, which separates the parts of a tool's name")]
    DoubleUnderscore,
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
fn has_address_scheme(value: &str) -> bool {
    let cleaned: String = value
        .trim_matches(|ch: char| ch.is_ascii_control() || ch == ' ')
        .chars()
        .filter(|ch| !matches!(ch, '\t' | '\n' | '\r'))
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

#[cfg(test)]
mod tests;
