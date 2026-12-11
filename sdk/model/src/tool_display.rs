//! How a person sees a tool call: a one-word verb and what it acted on
//! (`Read src/main.rs`, `Search web: rust async`), never the tool's id.
//!
//! A tool declares its [`ToolDisplay`] with its definition
//! ([`crate::ToolDef::with_display`]; the `#[tool]` macro's `verb` and
//! `target`), and every frontend shows the [`ToolLabel`] it gives for a
//! call's arguments. It is display only: the model sees the tool's name and
//! schema, never this.

use std::borrow::Cow;

use serde_json::Value;

mod command;

pub use command::{command_headline, command_label, strip_banners, Headline};

/// What a step shows for the project root: a path of `.`, `./` or nothing.
pub const WORKSPACE: &str = "project";

/// The arguments, in order, an MCP call's main argument is looked for in
/// when it has more than one string argument.
const MAIN_ARGUMENTS: &[&str] = &[
    "query", "q", "path", "url", "uri", "pattern", "name", "title", "id",
];

/// A tool's human label: a one-word verb in sentence case (`Read`, `Map`)
/// and the rule that takes its target from a call's arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolDisplay {
    /// The verb a step row starts with. One word in sentence case for a
    /// tool Lulu ships; an MCP server's tool shows its own name made
    /// readable (`Search issues`).
    pub verb: Cow<'static, str>,
    /// What the call acted on.
    pub target: ToolTarget,
}

/// The rule a step's target follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolTarget {
    /// Nothing beyond the verb.
    None,
    /// The path in this argument, as given; the project root (`.`, `./`
    /// or empty) reads [`WORKSPACE`], and an omitted one shows nothing.
    Path(&'static str),
    /// A folder argument that, omitted, means the project root: as
    /// [`Self::Path`], but an omitted one reads [`WORKSPACE`] too.
    Folder(&'static str),
    /// A shell command in this argument, as [`command_label`] shows it: the
    /// first line that does something, past a `cd` into an absolute
    /// directory, a comment, setup lines and `echo` banners. `Run cd /Users/…`
    /// says nothing about what ran.
    Command(&'static str),
    /// A search: the quoted `pattern` (or `query`) argument, and `in <path>`
    /// when the `path` argument narrows it.
    Pattern,
    /// Words with `{key}` holes filled from the arguments: a value's first
    /// line, a URL without its scheme. A `[…]` part is left out when a hole
    /// in it is empty; an empty hole anywhere else leaves no target.
    /// `web: {query}`, `MCP tools[ on {server}]`.
    Text(&'static str),
    /// A tool an MCP server exposes: the server id and, when one is obvious,
    /// the call's main argument (`github: lulu`).
    Remote(Cow<'static, str>),
    /// A call that names the MCP tool it runs (`mcp_call_tool`): its verb is
    /// that tool's name made readable (`Search issues`), its target the
    /// `server` argument and the main argument of `arguments`.
    RemoteCall,
}

/// What a step shows for one call: the verb and the target.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ToolLabel {
    pub verb: String,
    pub target: LabelTarget,
}

/// A step's target, resolved from the call's arguments.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelTarget {
    None,
    /// A path as the call gave it; a frontend shortens it (relative, from
    /// the left).
    Path(String),
    Text(String),
}

impl ToolDisplay {
    /// A display of `verb` and `target`.
    #[must_use]
    pub fn new(verb: impl Into<Cow<'static, str>>, target: ToolTarget) -> Self {
        Self {
            verb: verb.into(),
            target,
        }
    }

    /// The display of a tool an MCP server exposes as `tool`: its name made
    /// readable, and the server it runs on.
    #[must_use]
    pub fn remote(server: impl Into<Cow<'static, str>>, tool: &str) -> Self {
        Self::new(humanize(tool), ToolTarget::Remote(server.into()))
    }

    /// The label for a call with `args`.
    #[must_use]
    pub fn label(&self, args: &Value) -> ToolLabel {
        let mut verb = self.verb.to_string();
        let target = match &self.target {
            ToolTarget::None => LabelTarget::None,
            ToolTarget::Path(key) => match args.get(*key).and_then(Value::as_str) {
                Some(path) => path_target(Some(path)),
                None => LabelTarget::None,
            },
            ToolTarget::Folder(key) => path_target(args.get(*key).and_then(Value::as_str)),
            ToolTarget::Command(key) => match args.get(*key).and_then(Value::as_str) {
                Some(command) => Some(command_label(command))
                    .filter(|label| !label.is_empty())
                    .map_or(LabelTarget::None, LabelTarget::Text),
                None => LabelTarget::None,
            },
            ToolTarget::Pattern => pattern_target(args),
            ToolTarget::Text(template) => {
                fill(template, args).map_or(LabelTarget::None, LabelTarget::Text)
            }
            ToolTarget::Remote(server) => remote_target(server, args),
            ToolTarget::RemoteCall => {
                if let Some(tool) = arg_text(args, "tool") {
                    verb = humanize(&tool);
                }
                let server = arg_text(args, "server").unwrap_or_default();
                remote_target(&server, args.get("arguments").unwrap_or(&Value::Null))
            }
        };
        ToolLabel { verb, target }
    }

    /// The argument keys the target reads, for checking them against the
    /// tool's schema. `Err` names a malformed template.
    ///
    /// # Errors
    ///
    /// When a [`ToolTarget::Text`] template has an unclosed `{` or `[`.
    pub fn argument_keys(&self) -> Result<Vec<&'static str>, String> {
        match &self.target {
            ToolTarget::None | ToolTarget::Remote(_) => Ok(Vec::new()),
            ToolTarget::Path(key) | ToolTarget::Folder(key) | ToolTarget::Command(key) => {
                Ok(vec![key])
            }
            ToolTarget::Pattern => Ok(vec!["pattern", "path"]),
            ToolTarget::Text(template) => template_keys(template),
            ToolTarget::RemoteCall => Ok(vec!["server", "tool", "arguments"]),
        }
    }
}

impl ToolLabel {
    /// The label of a tool that declared none: its name made readable, and
    /// the call's main argument if one is obvious.
    #[must_use]
    pub fn fallback(name: &str, args: &Value) -> Self {
        Self {
            verb: humanize(name),
            target: main_argument(args).map_or(LabelTarget::None, LabelTarget::Text),
        }
    }

    /// The label as one line of words: `Read src/main.rs`.
    #[must_use]
    pub fn text(&self) -> String {
        match &self.target {
            LabelTarget::None => self.verb.clone(),
            LabelTarget::Path(target) | LabelTarget::Text(target) => {
                format!("{} {target}", self.verb).trim().to_string()
            }
        }
    }
}

/// A tool name made readable: underscores, dashes and case changes become
/// spaces, in sentence case. `search_issues` and `searchIssues` both read
/// `Search issues`.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn humanize(name: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut after_lower = false;
    for c in name.chars() {
        if c == '_' || c == '-' || c == '.' || c == '/' || c.is_whitespace() {
            words.extend((!word.is_empty()).then(|| std::mem::take(&mut word)));
            after_lower = false;
            continue;
        }
        if c.is_uppercase() && after_lower {
            words.push(std::mem::take(&mut word));
        }
        after_lower = c.is_lowercase() || c.is_ascii_digit();
        word.extend(c.to_lowercase());
    }
    words.extend((!word.is_empty()).then_some(word));
    let joined = words.join(" ");
    let mut chars = joined.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The argument that says what a call is about, when one is obvious: the
/// first of [`MAIN_ARGUMENTS`] given, else the only text argument.
#[must_use]
pub fn main_argument(args: &Value) -> Option<String> {
    if let Some(found) = MAIN_ARGUMENTS.iter().find_map(|key| arg_text(args, key)) {
        return Some(found);
    }
    let map = args.as_object()?;
    let mut texts = map.keys().filter_map(|key| arg_text(args, key));
    match (texts.next(), texts.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

/// A path argument's target: the path, or [`WORKSPACE`] for the root (or
/// none given).
fn path_target(path: Option<&str>) -> LabelTarget {
    match path.map(str::trim) {
        None | Some("" | "." | "./") => LabelTarget::Text(WORKSPACE.to_string()),
        Some(path) => LabelTarget::Path(path.to_string()),
    }
}

fn pattern_target(args: &Value) -> LabelTarget {
    let Some(pattern) = arg_text(args, "pattern").or_else(|| arg_text(args, "query")) else {
        return LabelTarget::None;
    };
    match path_target(args.get("path").and_then(Value::as_str)) {
        LabelTarget::Path(path) => LabelTarget::Text(format!("\"{pattern}\" in {path}")),
        _ => LabelTarget::Text(format!("\"{pattern}\"")),
    }
}

fn remote_target(server: &str, args: &Value) -> LabelTarget {
    let text = match (server.trim(), main_argument(args)) {
        ("", None) => return LabelTarget::None,
        ("", Some(main)) => main,
        (server, None) => server.to_string(),
        (server, Some(main)) => format!("{server}: {main}"),
    };
    LabelTarget::Text(text)
}

/// An argument as a target shows it: a value's first line, trimmed; a URL
/// without its scheme or a trailing `/`. `None` when absent or empty.
fn arg_text(args: &Value, key: &str) -> Option<String> {
    let text = match args.get(key)? {
        Value::String(text) => text.lines().next().unwrap_or("").trim().to_string(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        _ => return None,
    };
    let text = match text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
    {
        Some(rest) => rest.strip_suffix('/').unwrap_or(rest).to_string(),
        None => text,
    };
    (!text.is_empty()).then_some(text)
}

/// `template` with its holes filled from `args` (see [`ToolTarget::Text`]).
fn fill(template: &str, args: &Value) -> Option<String> {
    let mut out = String::new();
    let mut rest = template;
    while !rest.is_empty() {
        if let Some(group) = rest.strip_prefix('[') {
            let end = group.find(']')?;
            if let Some(filled) = fill_holes(&group[..end], args) {
                out.push_str(&filled);
            }
            rest = &group[end + 1..];
        } else {
            let end = rest.find('[').unwrap_or(rest.len());
            out.push_str(&fill_holes(&rest[..end], args)?);
            rest = &rest[end..];
        }
    }
    let out = out.trim();
    (!out.is_empty()).then(|| out.to_string())
}

/// `part`'s holes filled from `args`; `None` when one is empty.
fn fill_holes(part: &str, args: &Value) -> Option<String> {
    let mut out = String::new();
    let mut rest = part;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let end = rest[start..].find('}')? + start;
        out.push_str(&arg_text(args, &rest[start + 1..end])?);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// The keys of `template`'s holes, in order.
fn template_keys(template: &'static str) -> Result<Vec<&'static str>, String> {
    let mut keys = Vec::new();
    let mut rest = template;
    let mut in_group = false;
    while let Some(at) = rest.find(['{', '[', ']']) {
        match rest.as_bytes()[at] {
            b'[' if !in_group => in_group = true,
            b']' if in_group => in_group = false,
            b'{' => {
                let end = rest[at..]
                    .find('}')
                    .ok_or_else(|| format!("unclosed `{{` in `{template}`"))?;
                keys.push(&rest[at + 1..at + end]);
                rest = &rest[at + end + 1..];
                continue;
            }
            _ => return Err(format!("unbalanced `[` or `]` in `{template}`")),
        }
        rest = &rest[at + 1..];
    }
    if in_group {
        return Err(format!("unclosed `[` in `{template}`"));
    }
    Ok(keys)
}

/// Whether `verb` is one word in sentence case: an upper-case letter, then
/// lower-case ones (`Read`, `Map`), with no `_`, `-` or space.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn is_one_word_verb(verb: &str) -> bool {
    let mut chars = verb.chars();
    chars.next().is_some_and(|first| first.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_lowercase())
}

#[cfg(test)]
mod tests;
