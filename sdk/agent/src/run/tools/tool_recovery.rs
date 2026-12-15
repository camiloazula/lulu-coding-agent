use capabilities_core::ToolIdentity;

/// Recover a tool call a weak model emitted as TEXT instead of via the tool-call
/// API. Recognizes the `<function=NAME><parameter=KEY>VALUE</parameter></function>`
/// XML dialect (Nemotron and others), a `<tool_call>…</tool_call>` block, a
/// fenced code block, or the first balanced `{…}` object. Returns `(name,
/// args_json)` ONLY when the parsed name is a KNOWN tool — a strong signal it's a
/// real call, not prose — so it won't hijack a legitimate answer. `args_json` is
/// a JSON string the normal dispatch path parses (`"{}"` if none).
pub(in crate::run) fn recover_tool_call(
    text: &str,
    valid: &std::collections::HashSet<String>,
) -> Option<(String, String)> {
    if let Some(hit) = parse_function_xml(text, valid) {
        return Some(hit);
    }
    if let Some(hit) = parse_name_then_object(text, valid) {
        return Some(hit);
    }
    if let Some(hit) = parse_call_array(text, valid) {
        return Some(hit);
    }
    tool_call_candidates(text)
        .into_iter()
        .find_map(|cand| parse_tool_call_json(cand, valid))
}

/// Curated aliases for tool names weak models hallucinate from training priors,
/// mapped to lulu's real tools. Only well-known, unambiguous names — the caller
/// applies a mapping only when the target tool actually exists.
pub(in crate::run) fn tool_alias(name: &str) -> Option<ToolIdentity> {
    Some(match name {
        "str_replace_editor"
        | "str_replace"
        | "str_replace_based_edit_tool"
        | "text_editor"
        | "edit_file"
        | "apply_patch" => ToolIdentity::Edit,
        "write_file" | "create_file" | "new_file" => ToolIdentity::Write,
        "read_file" | "view" | "view_file" | "open_file" | "cat" => ToolIdentity::Read,
        "list_files" | "list_dir" | "list_directory" => ToolIdentity::Read,
        "grep" | "ripgrep" | "search_text" | "find_in_files" | "search_files" => {
            ToolIdentity::TextSearch
        }
        "shell" | "run_command" | "execute_bash" | "run_shell" | "terminal" => ToolIdentity::Bash,
        _ => return None,
    })
}

/// Parse a bare JSON array of calls, `[{"name": …, "arguments": …}, …]`: the
/// Mistral family's call syntax with its `[TOOL_CALLS]` marker missing, which
/// the agent then does not parse. The first element naming a known tool is
/// recovered; the whole trimmed turn must be the array.
fn parse_call_array(
    text: &str,
    valid: &std::collections::HashSet<String>,
) -> Option<(String, String)> {
    let trimmed = text.trim();
    if !trimmed.starts_with("[{") || !trimmed.ends_with(']') {
        return None;
    }
    let calls: Vec<serde_json::Value> = serde_json::from_str(trimmed).ok()?;
    calls
        .iter()
        .find_map(|call| parse_tool_call_json(&call.to_string(), valid))
}

/// Parse the Mistral-family shape `NAME{...}`: a known tool name immediately
/// followed by its JSON arguments, and nothing else in the turn. That is what
/// remains once the agent strips the `[TOOL_CALLS]` marker from a model that
/// did not wrap the call in an array. Requires the whole trimmed text to be
/// the call so ordinary prose with a brace in it is never hijacked.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn parse_name_then_object(
    text: &str,
    valid: &std::collections::HashSet<String>,
) -> Option<(String, String)> {
    let trimmed = text.trim();
    let brace = trimmed.find('{')?;
    let raw_name = trimmed[..brace].trim();
    if raw_name.is_empty()
        || !raw_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    let name = canon_recovered_name(raw_name, valid)?;
    let object = balanced_object(&trimmed[brace..])?;
    if trimmed[brace..].trim_end() != object.trim_end() {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(object).ok()?;
    Some((name, object.to_string()))
}

/// Parse the `<function=NAME> <parameter=KEY> VALUE </parameter> … </function>`
/// XML tool-call dialect some local models emit as text. Parameter values are
/// typed best-effort (bool/number/else string) so the call decodes against the
/// tool's typed args. `None` unless NAME is a known tool.
fn parse_function_xml(
    text: &str,
    valid: &std::collections::HashSet<String>,
) -> Option<(String, String)> {
    let lower = text.to_ascii_lowercase();
    let open = lower.find("<function=")?;
    let name_start = open + "<function=".len();
    let name_end = text[name_start..].find('>')? + name_start;
    let raw_name = text[name_start..name_end].trim().trim_matches('"');
    let name = canon_recovered_name(raw_name, valid)?;
    let mut obj = serde_json::Map::new();
    let mut cursor = name_end;
    while let Some(rel) = lower[cursor..].find("<parameter=") {
        let p_open = cursor + rel + "<parameter=".len();
        let Some(gt_rel) = text[p_open..].find('>') else {
            break;
        };
        let key_end = p_open + gt_rel;
        let key = text[p_open..key_end].trim().trim_matches('"');
        let val_start = key_end + 1;
        let Some(close_rel) = lower[val_start..].find("</parameter>") else {
            break;
        };
        let val_end = val_start + close_rel;
        let value = text[val_start..val_end].trim();
        if !key.is_empty() {
            obj.insert(key.to_string(), infer_json_value(value));
        }
        cursor = val_end + "</parameter>".len();
    }
    serde_json::to_string(&obj).ok().map(|args| (name, args))
}

/// Resolve a recovered tool name to a real one: the name itself if valid, else a
/// curated alias (e.g. `str_replace_editor` → `edit`) if THAT is valid. `None`
/// when neither is a real tool — so recovery won't synthesize a call to a tool
/// that doesn't exist.
fn canon_recovered_name(name: &str, valid: &std::collections::HashSet<String>) -> Option<String> {
    if valid.contains(name) {
        return Some(name.to_string());
    }
    let canon = tool_alias(name)?.as_str();
    valid.contains(canon).then(|| canon.to_string())
}

/// Whether a terminal answer LOOKS like an attempted tool call (used only after
/// [`recover_tool_call`] failed to extract a real one): the tool-call markup tags
/// (strong signal), or a message that is essentially a bare JSON tool-call object.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::run) fn looks_like_tool_call(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("<function")
        || lower.contains("<tool_call")
        || lower.contains("<parameter")
        || lower.contains("<invoke")
    {
        return true;
    }
    let trimmed = text.trim();
    if trimmed.starts_with("[{") && trimmed.ends_with(']') && trimmed.contains("\"name\"") {
        return true;
    }
    if let Some(brace) = trimmed.find('{') {
        let head = trimmed[..brace].trim();
        if !head.is_empty()
            && head.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && trimmed.ends_with('}')
        {
            return true;
        }
    }
    trimmed.starts_with('{')
        && (trimmed.contains("\"name\"") || trimmed.contains("\"tool\""))
        && (trimmed.contains("\"arguments\"")
            || trimmed.contains("\"parameters\"")
            || trimmed.contains("\"args\""))
}

/// Why a reply with no tool call counts as a stall: it announced an action it
/// never took, or the server said it stopped to call a tool and none arrived.
/// The run loop nudges on any of them (see [`announces_action`] and
/// `STALL_NUDGE_LIMIT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) enum StallSignal {
    /// The trimmed reply ends with `:`, introducing something that never came.
    EndsWithColon,
    /// A short last line starts with an intent ("Let me …", "I'll …").
    IntentLine,
    /// A run of [`STALL_BLANK_RUN`] or more blank lines inside the reply.
    BlankRun,
    /// The stop reason was `ToolUse`, but no tool call arrived.
    ToolUseWithoutCall,
}

impl StallSignal {
    /// The stable name the log and the journal record.
    pub(in crate::run) fn as_str(self) -> &'static str {
        match self {
            Self::EndsWithColon => "ends_with_colon",
            Self::IntentLine => "intent_line",
            Self::BlankRun => "blank_run",
            Self::ToolUseWithoutCall => "tool_use_without_call",
        }
    }

    /// What the trace calls the nudge this signal sends: one kind for each
    /// signal, so a new signal is named before it is said.
    pub(in crate::run) const fn nudge_kind(self) -> crate::NudgeKind {
        match self {
            Self::EndsWithColon => crate::NudgeKind::EndsWithColon,
            Self::IntentLine => crate::NudgeKind::Announced,
            Self::BlankRun => crate::NudgeKind::BlankRun,
            Self::ToolUseWithoutCall => crate::NudgeKind::ToolUseWithoutCall,
        }
    }

    /// The one short nudge sent back to the model for this signal.
    pub(in crate::run) fn nudge(self) -> &'static str {
        match self {
            Self::ToolUseWithoutCall => {
                "Your last reply stopped to call a tool, but no tool call arrived, so \
                 nothing ran. Make the tool call now."
            }
            _ => "Your last reply made no tool call, so nothing ran. Make the tool call now.",
        }
    }
}

/// Blank lines in a row, between two lines of text, that mark a stall: the
/// newlines a model writes before a tool call, with no call after them.
pub(in crate::run) const STALL_BLANK_RUN: usize = 10;

/// The longest last line, in characters, that the intent rule reads: an
/// announcement is one short sentence, a real closing paragraph is longer.
const INTENT_LINE_MAX_CHARS: usize = 160;

/// How an announcement of the next step starts, lowercased, with a straight
/// apostrophe.
const INTENT_OPENERS: [&str; 4] = ["let me ", "i'll ", "i will ", "now i'll "];

/// Whether a reply with no tool call announced an action it never took, and
/// which rule saw it. Fires on any of:
/// 1. the trimmed text ends with `:` ("… to examine:");
/// 2. its last line is short and starts with an intent ("Let me", "I'll",
///    "I will", "Now I'll"), unless it asks the user to "let me know";
/// 3. a run of [`STALL_BLANK_RUN`] or more blank lines between two lines of
///    text.
///
/// A list introduced by a colon ends with the list, so it never fires rule 1.
pub(in crate::run) fn announces_action(text: &str) -> Option<StallSignal> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.ends_with(':') {
        return Some(StallSignal::EndsWithColon);
    }
    if trimmed.lines().last().is_some_and(is_intent_line) {
        return Some(StallSignal::IntentLine);
    }
    has_inner_blank_run(trimmed).then_some(StallSignal::BlankRun)
}

/// Rule 2: a short line that opens with an intent to act.
fn is_intent_line(line: &str) -> bool {
    let line = line.trim();
    if line.chars().count() > INTENT_LINE_MAX_CHARS {
        return false;
    }
    let lower = line.to_lowercase().replace('\u{2019}', "'");
    !lower.contains("let me know")
        && INTENT_OPENERS
            .iter()
            .any(|opener| lower.starts_with(opener))
}

/// Rule 3: `STALL_BLANK_RUN` or more blank lines in a row inside `trimmed`,
/// which starts and ends with text, so every run in it sits between text.
fn has_inner_blank_run(trimmed: &str) -> bool {
    let mut run = 0usize;
    for line in trimmed.lines() {
        if line.trim().is_empty() {
            run += 1;
            if run >= STALL_BLANK_RUN {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Best-effort typing of a stringy parameter value so a text-emitted call decodes
/// against typed tool args: bool, integer, float, or (stripping surrounding
/// quotes) the string.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::run) fn infer_json_value(s: &str) -> serde_json::Value {
    let t = s.trim();
    match t.to_ascii_lowercase().as_str() {
        "true" => return serde_json::Value::Bool(true),
        "false" => return serde_json::Value::Bool(false),
        _ => {}
    }
    if let Ok(i) = t.parse::<i64>() {
        return serde_json::Value::from(i);
    }
    if let Ok(f) = t.parse::<f64>() {
        if let Some(n) = serde_json::Number::from_f64(f) {
            return serde_json::Value::Number(n);
        }
    }
    let unquoted = t
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(t);
    serde_json::Value::String(unquoted.to_string())
}

/// Candidate JSON substrings that might hold a text-emitted tool call, in
/// priority order: an explicit `<tool_call>` block, a fenced code block, then the
/// first balanced object.
fn tool_call_candidates(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    if let Some(inner) = between_ci(text, "<tool_call", "</tool_call>") {
        out.push(inner);
    }
    if let Some(inner) = fenced_block(text) {
        out.push(inner);
    }
    if let Some(obj) = balanced_object(text) {
        out.push(obj);
    }
    out
}

/// Parse one candidate into `(name, args_json)` if it names a known tool. Handles
/// the common shapes: `{name, arguments}`, `{tool, parameters}`, and the
/// OpenAI-style `{function: {name, arguments}}` (where `arguments` is a string).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn parse_tool_call_json(
    candidate: &str,
    valid: &std::collections::HashSet<String>,
) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(candidate.trim())
        .ok()
        .or_else(|| balanced_object(candidate).and_then(|o| serde_json::from_str(o).ok()))?;
    let raw_name = v
        .get("name")
        .and_then(serde_json::Value::as_str)
        .or_else(|| v.get("tool").and_then(serde_json::Value::as_str))
        .or_else(|| {
            v.get("function")
                .and_then(|f| f.get("name"))
                .and_then(serde_json::Value::as_str)
        })?;
    let name = canon_recovered_name(raw_name, valid)?;
    let args_val = v
        .get("arguments")
        .or_else(|| v.get("parameters"))
        .or_else(|| v.get("args"))
        .or_else(|| v.get("input"))
        .or_else(|| v.get("function").and_then(|f| f.get("arguments")));
    let args = match args_val {
        // `arguments` is often already a JSON STRING (OpenAI tool-call shape).
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => "{}".to_string(),
    };
    Some((name, args))
}

/// The text between an opening `<tag…>` and its `</tag>` (ASCII case-insensitive),
/// trimmed. `open` is the tag prefix (e.g. `"<tool_call"`); the opener's own `>`
/// is skipped so attributes are tolerated.
fn between_ci<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let open_at = lower.find(&open.to_ascii_lowercase())?;
    let gt = text[open_at..].find('>')? + open_at;
    let start = gt + 1;
    let close_at = lower[start..].find(&close.to_ascii_lowercase())? + start;
    Some(text[start..close_at].trim())
}

/// The body of the first triple-backtick fenced block, with an optional
/// language-tag line skipped. Trimmed.
fn fenced_block(text: &str) -> Option<&str> {
    let open = text.find("```")?;
    let after = open + 3;
    let body_start = text[after..].find('\n').map_or(after, |nl| after + nl + 1);
    let close = text[body_start..].find("```")? + body_start;
    Some(text[body_start..close].trim())
}

/// The first balanced `{…}` object substring (string-aware brace matching), or
/// `None` if there isn't a complete one.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::run) fn balanced_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for (i, &c) in bytes.iter().enumerate().skip(start) {
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..=i]);
                }
            }
            _ => {}
        }
    }
    None
}
