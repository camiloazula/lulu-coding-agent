//! What an editor sees of each builtin, pinned whole before the commands
//! are cut into a function each: for every builtin `run_command` answers
//! (and the agent's commands it passes on), how the prompt ends, then its
//! text and the updates that follow it, in order.

use super::*;
use agent::capabilities_core::sandbox::PLATFORM_HAS_SANDBOX;
use agent::commands::sandbox::UNAVAILABLE;

/// A session saved before the command runs, for the commands that load or
/// delete one.
const OLD: &str = "20250101-000000-old";

/// What is saved before a command runs.
#[derive(Clone, Copy)]
enum Saved {
    /// Nothing: the thread has sent no message.
    Nothing,
    /// Another session, [`OLD`].
    Old,
    /// The thread's own conversation.
    Thread,
}

/// Each command line, the editor's answer to a question it asks, and what
/// is saved before it runs.
const LINES: &[(&str, &str, Saved)] = &[
    ("/keys", "allow", Saved::Nothing),
    ("/aside", "allow", Saved::Nothing),
    ("/skills off no-such-skill", "allow", Saved::Nothing),
    ("/plugins", "allow", Saved::Nothing),
    ("/websearch", "allow", Saved::Nothing),
    ("/sandbox", "allow", Saved::Nothing),
    ("/security", "allow", Saved::Nothing),
    ("/settings", "allow", Saved::Nothing),
    ("/profile", "allow", Saved::Nothing),
    ("/profile claude", "allow", Saved::Nothing),
    ("/retry", "allow", Saved::Nothing),
    ("/mode", "allow", Saved::Nothing),
    ("/mode auto", "allow", Saved::Nothing),
    ("/effort", "allow", Saved::Nothing),
    ("/effort high", "allow", Saved::Nothing),
    ("/thinking off", "allow", Saved::Nothing),
    ("/title Pinned name", "allow", Saved::Nothing),
    ("/title Pinned name", "allow", Saved::Thread),
    ("/archive", "allow", Saved::Nothing),
    ("/archive", "allow", Saved::Thread),
    ("/resume", "allow", Saved::Nothing),
    ("/resume 20250101-000000-old", "allow", Saved::Old),
    ("/resume delete 20250101-000000-old", "delete", Saved::Old),
    ("/resume delete 20250101-000000-old", "keep", Saved::Old),
    ("/capabilities", "allow", Saved::Nothing),
    ("/copy", "allow", Saved::Nothing),
    ("/exit", "allow", Saved::Nothing),
    ("/logger", "allow", Saved::Nothing),
    ("/mcp", "allow", Saved::Nothing),
    ("/model", "allow", Saved::Nothing),
    ("/model openai:alpha", "allow", Saved::Nothing),
    ("/provider", "allow", Saved::Nothing),
    ("/telemetry", "allow", Saved::Nothing),
    ("/clear", "allow", Saved::Nothing),
    ("/compact", "allow", Saved::Nothing),
    ("/context", "allow", Saved::Nothing),
    ("/status", "allow", Saved::Nothing),
    ("/skills", "allow", Saved::Nothing),
    ("/agents-skill", "allow", Saved::Nothing),
];

/// The lines of the security page that read the platform (its sandbox,
/// its keyring, where its home is), each as its first words and `<platform>`.
fn steady(text: &str) -> String {
    text.split("\\n")
        .map(|line| {
            if line.starts_with("In force: ") {
                "In force: <platform>".to_string()
            } else if line.starts_with("| Keyring") {
                let name = line.split('|').nth(1).unwrap_or_default().trim();
                format!("| {name} | <platform> |")
            } else if line.ends_with(".lulu | lulu's settings |") {
                "| <place> | lulu's settings |".to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\\n")
}

/// One update as a line: the command lists by their names and the config
/// options by their values (their whole bodies are `options.rs`'s), the
/// rest as its JSON, with each time read as `_`.
fn update_line(update: &SessionUpdate) -> String {
    match update {
        SessionUpdate::AvailableCommandsUpdate(update) => {
            let names: Vec<&str> = update
                .available_commands
                .iter()
                .map(|command| command.name.as_str())
                .collect();
            format!("available_commands_update {}", names.join(" "))
        }
        SessionUpdate::ConfigOptionUpdate(update) => {
            let values: Vec<String> = update
                .config_options
                .iter()
                .map(|option| {
                    let option = serde_json::to_value(option).unwrap();
                    format!("{}={}", option["id"], option["currentValue"])
                })
                .collect();
            format!("config_option_update {}", values.join(" "))
        }
        other => untimed(&serde_json::to_string(other).unwrap()),
    }
}

/// `line` with each time it reads (`0ms`, `1.2s`) as `_`, as
/// `wire_pins.rs` reads them.
fn untimed(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(|ch: char| ch.is_ascii_digit()) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let number = from
            .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
            .unwrap_or(from.len());
        let unit = ["ms", "s"].into_iter().find(|unit| {
            from[number..].starts_with(unit)
                && !from[number + unit.len()..].starts_with(|ch: char| ch.is_alphanumeric())
        });
        let after_digit = out.ends_with(|ch: char| ch.is_alphanumeric());
        match unit {
            Some(unit) if !after_digit => {
                out.push('_');
                out.push_str(unit);
                rest = &from[number + unit.len()..];
            }
            _ => {
                out.push_str(&from[..number]);
                rest = &from[number..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Run `line` on a new thread, the editor answering `decision`: how the
/// prompt ended, then each update the command sent, the harness's folder
/// read as `<dir>`.
async fn answered(line: &'static str, decision: &'static str, saved: Saved) -> String {
    let ((ending, opened), harness) = run(
        Script::new(),
        decision,
        Some("openai:alpha"),
        async move |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let id = match saved {
                Saved::Nothing => None,
                Saved::Old => Some(OLD),
                Saved::Thread => Some(RESERVED_ID),
            };
            if let Some(id) = id {
                harness
                    .store
                    .save_transcript(
                        id,
                        &[Message::user("old")],
                        "openai:alpha",
                        &harness.dir.0.to_string_lossy(),
                    )
                    .await
                    .map_err(|error| util::internal_error(error.to_string()))?;
            }
            let opened = harness.client.lock().unwrap().updates.len();
            let result = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new(line))],
                ))
                .block_task()
                .await;
            let ending = match result {
                Ok(response) => format!("{:?}", response.stop_reason),
                Err(error) => format!("error {} {:?}", i32::from(error.code), error.message),
            };
            Ok((ending, opened))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    // The folder as JSON writes it: a Windows path's `\` is doubled.
    let dir = serde_json::to_string(&harness.dir.0.to_string_lossy()).unwrap();
    let dir = dir.trim_matches('"');
    let updates: String = client.updates[opened..]
        .iter()
        .map(|update| steady(&update_line(update).replace(dir, "<dir>")) + "\n")
        .collect();
    format!("> {line} ({decision})\n{ending}\n{updates}")
}

/// Every builtin through `run_command`, each on a thread of its own: the
/// prompt's end, the reply's text and the updates after it, in order.
#[tokio::test]
async fn every_builtin_answers_its_text_and_follow_ups_in_order() {
    let mut seen = String::new();
    for (line, decision, saved) in LINES {
        seen.push_str(&answered(line, decision, *saved).await);
    }
    assert_eq!(seen, builtins());
}

/// [`BUILTINS`] as this platform says it: with no OS sandbox (Windows),
/// `/sandbox` answers only that, and the security page's sandbox group says it.
fn builtins() -> String {
    if PLATFORM_HAS_SANDBOX {
        return BUILTINS.to_string();
    }
    let pinned: Vec<String> = BUILTINS
        .split_inclusive('\n')
        .scan(false, |sandbox, line| {
            if line.starts_with("> ") {
                *sandbox = line.starts_with("> /sandbox ");
            }
            Some(if *sandbox && line.starts_with('{') {
                format!(
                    "{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\
                     \"text\":\"{UNAVAILABLE}\"}},\"messageId\":\"lulu-message-1\"}}\n"
                )
            } else {
                line.replace("In force: <platform>", UNAVAILABLE)
            })
        })
        .collect();
    pinned.concat()
}

const BUILTINS: &str = r##"> /keys (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"**Commands**\n\n**Common**\n- `/aside` - Ask a side question; the answer is not saved · `question`\n- `/clear` - Clear the conversation history\n- `/compact` - Compact the conversation to free up context\n- `/context` - Show context-window usage\n- `/copy` - Copy last response to clipboard · `[n]`\n- `/keys (/help)` - Every key and command\n- `/retry` - Run the last question again from scratch\n- `/status` - Show project, model, and configuration status\n\n**Configure**\n- `/effort` - The reasoning effort level, kept for new sessions (Effort tab) · `level`\n- `/logger` - The daily log files (Logs tab)\n- `/mode (/permissions)` - The permission mode, kept for new sessions (Permissions tab) · `manual | auto | bypass`\n- `/model` - Switch model · per-model sampling · provider keys (Model tab) · `provider:model`\n- `/profile` - The convention profile, kept for new sessions (Profile tab) · `agents | claude | off`\n- `/provider (/providers)` - The providers lulu talks to: add, edit or remove one (Providers tab)\n- `/settings` - Every setting, one tab each (the tab last used)\n- `/telemetry` - OpenTelemetry span export (Logs tab)\n- `/thinking` - Turn thinking on or off; the effort level is kept (Effort tab) · `on | off`\n\n**Capabilities**\n- `/capabilities` - Turn capabilities on or off (Capabilities tab)\n- `/mcp` - MCP servers: edit, reload, disconnect (Integrations tab)\n- `/plugins` - Plugins: turn on or off, trust, remove, reload · `[text | reload | on | off | trust | untrust | remove <name>]`\n- `/sandbox` - The OS sandbox for shell commands: on, off and its switches (Security tab) · `[on | off | network on|off | secrets on|off | processes on|off]`\n- `/security` - The sandbox, permissions, guards and where keys are kept (Security tab) · `[keys keyring|env]`\n- `/skills` - Agent Skills: turn on or off, trust, add, remove, reload · `[text | new <name> [--project] | remove | trust | untrust | on | off <name> | folder add | remove | on | off <path>]`\n\n**Web**\n- `/websearch` - Web search: the plugin or provider it uses, or choose one (Integrations tab) · `name`\n\n**Sessions**\n- `/archive` - Put this session away: out of the session list, kept and restorable\n- `/exit (/quit)` - Exit\n- `/resume (/session, /sessions)` - Load or delete a saved session · `id | --archived`\n- `/title` - Name this session in the session list · `words | --clear`\n\n**Skills**\n- `/agents-skill` - A skill\n\n**Input**\n- `@path` - inline a file or folder into the next turn\n- `!cmd` - run a shell command directly"},"messageId":"lulu-message-1"}
> /aside (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"✗ Ask a question after /aside."},"messageId":"lulu-message-1"}
> /skills off no-such-skill (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"✗ No skill named no-such-skill; /skills lists them."},"messageId":"lulu-message-1"}
available_commands_update agents-skill archive aside capabilities clear compact context copy effort exit help keys logger mcp mode model permissions plugins profile provider providers quit resume retry sandbox security session sessions settings skills status telemetry thinking title websearch
> /plugins (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"No plugins found."},"messageId":"lulu-message-1"}
config_option_update "mode"="manual" "model"="openai:alpha" "effort"="low" "profile"="agents"
available_commands_update agents-skill archive aside capabilities clear compact context copy effort exit help keys logger mcp mode model permissions plugins profile provider providers quit resume retry sandbox security session sessions settings skills status telemetry thinking title websearch
> /websearch (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Setting | Value |\n| --- | --- |\n| web search | off |\n| plugin | none |\n\nLulu has no web search of its own. Add a plugin with `lulu plugin add lulu-tavily` (or lulu-brave, lulu-exa).\n\nChoose one with /websearch <name>."},"messageId":"lulu-message-1"}
> /sandbox (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"# Security\n\n## Sandbox\n\nIn force: <platform>\n\n## Permission mode\n\n| Field | Value |\n| --- | --- |\n| Manual (in force) | Asks before anything that changes the machine or reads beyond the workspace. |\n| Auto | Safe shell lines and file writes run, risky ones ask; a model screens the rest. |\n| Bypass | Never ask. Refuses lines that delete, wipe a disk or stop the system. |\n\n## Guards\n\nThe guards have no settings: what lulu does with a finding is the mode's.\n\n| Field | Value |\n| --- | --- |\n| shell | asks before it runs |\n| file | asks before it runs |\n| secrets | asks before it runs |\n| url | asks before it runs |\n| Denied even in Bypass | delete, wipe_disk, system_settings, stop_system, send_secret, drop_data, destroy_resources |\n\n## Protected places\n\nLulu's own folders. In Manual: a write or delete asks before it runs; reading is quiet.\n\n| Field | Value |\n| --- | --- |\n| <place> | lulu's settings |\n| <place> | lulu's settings |\n\n## Keys\n\nWhere provider keys are kept; saved to your own config, it applies at the next start. LULU_KEYRING, when set to keyring, memory or unavailable, wins for that run.\n\n| Field | Value |\n| --- | --- |\n| OS keyring (saved) | Keys you enter are kept in the OS keyring. |\n| Environment | Keys come from environment variables only (`api_key_env`); the OS keyring is never touched. |\n| Keyring | <platform> |\n| Keyring service | <platform> |\n\nUsage: /sandbox [on | off | network on|off | secrets on|off | processes on|off]"},"messageId":"lulu-message-1"}
> /security (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"# Security\n\n## Sandbox\n\nIn force: <platform>\n\n## Permission mode\n\n| Field | Value |\n| --- | --- |\n| Manual (in force) | Asks before anything that changes the machine or reads beyond the workspace. |\n| Auto | Safe shell lines and file writes run, risky ones ask; a model screens the rest. |\n| Bypass | Never ask. Refuses lines that delete, wipe a disk or stop the system. |\n\n## Guards\n\nThe guards have no settings: what lulu does with a finding is the mode's.\n\n| Field | Value |\n| --- | --- |\n| shell | asks before it runs |\n| file | asks before it runs |\n| secrets | asks before it runs |\n| url | asks before it runs |\n| Denied even in Bypass | delete, wipe_disk, system_settings, stop_system, send_secret, drop_data, destroy_resources |\n\n## Protected places\n\nLulu's own folders. In Manual: a write or delete asks before it runs; reading is quiet.\n\n| Field | Value |\n| --- | --- |\n| <place> | lulu's settings |\n| <place> | lulu's settings |\n\n## Keys\n\nWhere provider keys are kept; saved to your own config, it applies at the next start. LULU_KEYRING, when set to keyring, memory or unavailable, wins for that run.\n\n| Field | Value |\n| --- | --- |\n| OS keyring (saved) | Keys you enter are kept in the OS keyring. |\n| Environment | Keys come from environment variables only (`api_key_env`); the OS keyring is never touched. |\n| Keyring | <platform> |\n| Keyring service | <platform> |\n"},"messageId":"lulu-message-1"}
> /settings (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Setting | Value |\n| --- | --- |\n| Model | openai:alpha |\n| Permission mode | manual |\n| Reasoning | Effort: low |\n| Profile | agents |\n\n| Field | Value |\n| --- | --- |\n| Engine | OpenAI, the official endpoint |\n| Window | 128,000 tokens, published by the provider |\n| Input limit | unknown |\n| Output cap | 16,384 tokens, published by the provider |\n| Input budget | 111,616 tokens |\n| Reply room | 16,384 tokens |\n| Thinking allowance | none beyond the reply room |\n| Tool result cap | 4,000 characters each, more goes to a file |"},"messageId":"lulu-message-1"}
> /profile (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Profile | State | Description |\n| --- | --- | --- |\n| agents | current | AGENTS.md conventions for Codex, Antigravity, and generic agents. |\n| claude | available | Claude conventions: CLAUDE.md and .claude/skills. |\n| off | available | No project guide and no convention skills. |"},"messageId":"lulu-message-1"}
> /profile claude (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Saved as default: profile claude; it reads CLAUDE.md and the skills in .claude/skills"},"messageId":"lulu-message-1"}
available_commands_update archive aside capabilities claude-skill clear compact context copy effort exit help keys logger mcp mode model permissions plugins profile provider providers quit resume retry sandbox security session sessions settings skills status telemetry thinking title websearch
config_option_update "mode"="manual" "model"="openai:alpha" "effort"="low" "profile"="claude"
> /retry (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Answered on the retry."},"messageId":"lulu-message-1"}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"_ms · 1 in · 1 out"},"messageId":"lulu-message-2"}
> /mode (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Field | Value |\n| --- | --- |\n| mode | manual |\n\nUse `/mode manual|auto|bypass` or the ACP mode selector to change it."},"messageId":"lulu-message-1"}
> /mode auto (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Saved as default: permission mode auto"},"messageId":"lulu-message-1"}
{"sessionUpdate":"current_mode_update","currentModeId":"auto"}
config_option_update "mode"="auto" "model"="openai:alpha" "effort"="low" "profile"="agents"
> /effort (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Field | Value |\n| --- | --- |\n| current | low |\n| provider | openai |\n\nAvailable levels: `none`, `low`, `medium`, `high`, `xhigh`\n\nUse `/effort <level>` or the ACP reasoning-effort selector to change it."},"messageId":"lulu-message-1"}
> /effort high (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Saved as default: effort high for openai"},"messageId":"lulu-message-1"}
config_option_update "mode"="manual" "model"="openai:alpha" "effort"="high" "profile"="agents"
> /thinking off (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"✗ This engine has no independent thinking switch: lulu has not detected it yet or has no recorded off switch for it. Use /effort to set how much it reasons."},"messageId":"lulu-message-1"}
> /title Pinned name (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"✗ Nothing is saved yet to title; send a message first, then name the session."},"messageId":"lulu-message-1"}
> /title Pinned name (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Session titled: Pinned name"},"messageId":"lulu-message-1"}
> /archive (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Nothing is saved yet to archive; send a message first, then archive the session."},"messageId":"lulu-message-1"}
> /archive (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Archived old. This thread continues in a new session: `20260101-000000-proto-test-0001`."},"messageId":"lulu-message-1"}
{"sessionUpdate":"current_mode_update","currentModeId":"manual"}
config_option_update "mode"="manual" "model"="openai:alpha" "effort"="low" "profile"="agents"
available_commands_update agents-skill archive aside capabilities clear compact context copy effort exit help keys logger mcp mode model permissions plugins profile provider providers quit resume retry sandbox security session sessions settings skills status telemetry thinking title websearch
> /resume (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"No saved sessions found."},"messageId":"lulu-message-1"}
> /resume 20250101-000000-old (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Session loaded: `20250101-000000-old`. The steps of earlier turns are not shown here."},"messageId":"lulu-message-1"}
{"sessionUpdate":"current_mode_update","currentModeId":"manual"}
config_option_update "mode"="manual" "model"="openai:alpha" "effort"="low" "profile"="agents"
available_commands_update agents-skill archive aside capabilities clear compact context copy effort exit help keys logger mcp mode model permissions plugins profile provider providers quit resume retry sandbox security session sessions settings skills status telemetry thinking title websearch
> /resume delete 20250101-000000-old (delete)
EndTurn
{"sessionUpdate":"tool_call_update","toolCallId":"lulu-delete-1","status":"completed"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Session deleted: `20250101-000000-old`."},"messageId":"lulu-message-1"}
> /resume delete 20250101-000000-old (keep)
EndTurn
{"sessionUpdate":"tool_call_update","toolCallId":"lulu-delete-1","status":"failed"}
> /capabilities (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Capability | Group | State | Description |\n| --- | --- | --- | --- |"},"messageId":"lulu-message-1"}
> /copy (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Copy is handled by the editor in ACP. Select response text and use the editor copy command."},"messageId":"lulu-message-1"}
> /exit (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ACP sessions are owned by the editor. Close the chat/session from the editor UI, or stop the lulu ACP process."},"messageId":"lulu-message-1"}
> /logger (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Setting | Value |\n| --- | --- |\n| enabled | on |\n| level | info |\n\nConfigure logger settings in the TUI logger panel."},"messageId":"lulu-message-1"}
> /mcp (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ACP uses the MCP capability when configured. Use the TUI MCP panel to add, reload, or inspect servers."},"messageId":"lulu-message-1"}
> /model (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Field | Value |\n| --- | --- |\n| active | openai:alpha |\n\n## Configured Models\n\n### openai\n\n- `openai:alpha`\n\nUse `/model provider:model` or the ACP model selector to switch models."},"messageId":"lulu-message-1"}
> /model openai:alpha (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Model set to `openai:alpha`."},"messageId":"lulu-message-1"}
> /provider (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Provider | Protocol | Endpoint | Engine | API key |\n| --- | --- | --- | --- | --- |\n| openai | openai-compatible | https://api.openai.com/v1 | auto | no API key |\n\nAdd, edit or remove providers in the TUI Providers tab (`/provider`)."},"messageId":"lulu-message-1"}
> /telemetry (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"| Setting | Value |\n| --- | --- |\n| enabled | on |\n| endpoint | not set |\n| experiment | not set |\n| payloads | off |\n\nConfigure telemetry settings in the TUI telemetry panel."},"messageId":"lulu-message-1"}
> /clear (allow)
EndTurn
{"sessionUpdate":"current_mode_update","currentModeId":"manual"}
config_option_update "mode"="manual" "model"="openai:alpha" "effort"="low" "profile"="agents"
available_commands_update agents-skill archive aside capabilities clear compact context copy effort exit help keys logger mcp mode model permissions plugins profile provider providers quit resume retry sandbox security session sessions settings skills status telemetry thinking title websearch
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"clear done"},"messageId":"lulu-message-1"}
> /compact (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"compact done"},"messageId":"lulu-message-1"}
> /context (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"context done"},"messageId":"lulu-message-1"}
> /status (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"status done"},"messageId":"lulu-message-1"}
> /skills (allow)
EndTurn
available_commands_update agents-skill archive aside capabilities clear compact context copy effort exit help keys logger mcp mode model permissions plugins profile provider providers quit resume retry sandbox security session sessions settings skills status telemetry thinking title websearch
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"skills done"},"messageId":"lulu-message-1"}
> /agents-skill (allow)
EndTurn
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"agents-skill done"},"messageId":"lulu-message-1"}
"##;
