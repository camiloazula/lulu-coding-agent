use model::{Message, Part, Role, ToolDef};

/// Append a capability-contributed `before_request` system suffix to the working
/// copy's system message (always at index 0; see [`request_messages`]). The
/// durable history is never touched. With no leading system message (an empty
/// system prompt) the suffix becomes one, so context a capability put there is
/// never dropped.
pub(super) fn fold_system_suffix(messages: &mut Vec<Message>, suffix: &str) {
    let Some(first) = messages.first_mut().filter(|m| m.role == Role::System) else {
        messages.insert(0, Message::system(suffix));
        return;
    };
    for part in &mut first.parts {
        if let Part::Text { content } = part {
            *content = format!("{content}\n\n{suffix}").into();
            return;
        }
    }
    first.parts.push(Part::Text {
        content: suffix.into(),
    });
}

pub(super) fn append_transient_user_context(messages: &mut Vec<Message>, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    if let Some(last) = messages.last_mut() {
        if last.role == Role::User {
            last.parts.push(Part::Text {
                content: format!("\n\n{text}").into(),
            });
            return;
        }
    }
    messages.push(Message::user(text));
}

pub(super) fn post_hook_request_tokens(messages: &[Message], tools: &[ToolDef]) -> usize {
    model::estimate::history_tokens(messages) + model::estimate::tooldefs_tokens(tools)
}

/// The smallest an assembled request could become, estimated like
/// [`post_hook_request_tokens`]: its leading system message (the prompt and
/// what the capabilities added to it), the text of its last message (the
/// newest input and the context added to it) and the tools it carries.
/// Shedding and compaction take only what lies between, and tool output,
/// which shedding stubs.
pub(super) fn request_floor_tokens(messages: &[Message], tools: &[ToolDef]) -> usize {
    let system = messages
        .iter()
        .take_while(|message| message.role == Role::System)
        .count();
    let newest = messages[system..].last().map(|last| {
        let text = last
            .parts
            .iter()
            .filter(|part| !matches!(part, Part::ToolResult { .. }))
            .cloned()
            .collect();
        Message::new(last.role.clone(), text)
    });
    post_hook_request_tokens(&messages[..system], tools)
        + newest.map_or(0, |newest| {
            model::estimate::history_tokens(std::slice::from_ref(&newest))
        })
}

/// `messages` as a request can be sent: the shedding of the request cycle
/// goes down to every tool-result body once there are more than
/// `PROACTIVE_KEEP_RECENT` of them, and sheds none of a few. The floor
/// ("context full") measures this copy, and so does the choice of what to
/// compact (`TurnHistory::carried_is_larger`). Messages stay in place.
pub(super) fn shed_for_send(mut messages: Vec<Message>) -> Vec<Message> {
    let results = messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter(|part| matches!(part, Part::ToolResult { .. }))
        .count();
    if results > super::PROACTIVE_KEEP_RECENT {
        capabilities_core::budget::shed_stale_tool_results(
            capabilities_core::budget::ToolResultShedTarget::RequestWorkingCopy(&mut messages),
            0,
        );
    }
    messages
}

#[derive(Debug, Default)]
pub(super) struct RequestRepair {
    pub(super) dropped_tool_calls: usize,
    pub(super) dropped_tool_results: usize,
    pub(super) dropped_empty_messages: usize,
}

impl RequestRepair {
    pub(super) fn changed(&self) -> bool {
        self.dropped_tool_calls > 0
            || self.dropped_tool_results > 0
            || self.dropped_empty_messages > 0
    }
}

pub(super) fn validate_and_repair_request_working_copy(
    messages: &mut Vec<Message>,
) -> Result<RequestRepair, String> {
    if messages.is_empty() {
        return Err("before_request hooks removed every request message".to_string());
    }

    let mut repair = RequestRepair::default();
    let mut pending_calls = std::collections::HashMap::<String, (usize, usize)>::new();
    let mut drop_positions = std::collections::HashSet::<(usize, usize)>::new();

    for (message_index, message) in messages.iter().enumerate() {
        for (part_index, part) in message.parts.iter().enumerate() {
            match part {
                Part::ToolCall { id, name, .. } => {
                    if message.role != Role::Assistant
                        || id.trim().is_empty()
                        || name.trim().is_empty()
                    {
                        drop_positions.insert((message_index, part_index));
                        repair.dropped_tool_calls += 1;
                        continue;
                    }
                    if pending_calls
                        .insert(id.clone(), (message_index, part_index))
                        .is_some()
                    {
                        return Err(format!("duplicate ToolCall id `{id}`"));
                    }
                }
                Part::ToolResult { call_id, .. } => {
                    if message.role != Role::User || call_id.trim().is_empty() {
                        drop_positions.insert((message_index, part_index));
                        repair.dropped_tool_results += 1;
                        continue;
                    }
                    if pending_calls.remove(call_id).is_none() {
                        drop_positions.insert((message_index, part_index));
                        repair.dropped_tool_results += 1;
                    }
                }
                Part::Thinking { .. } if message.role != Role::Assistant => {
                    return Err("Thinking part appeared outside an assistant message".to_string());
                }
                _ => {}
            }
        }
    }

    for position in pending_calls.into_values() {
        if drop_positions.insert(position) {
            repair.dropped_tool_calls += 1;
        }
    }

    if !drop_positions.is_empty() {
        for (message_index, message) in messages.iter_mut().enumerate() {
            let mut part_index = 0;
            message.parts.retain(|_| {
                let keep = !drop_positions.contains(&(message_index, part_index));
                part_index += 1;
                keep
            });
        }
    }

    let before_len = messages.len();
    messages.retain(|message| !message.parts.is_empty());
    repair.dropped_empty_messages = before_len.saturating_sub(messages.len());

    if messages.is_empty() {
        return Err("before_request hooks left no serializable request messages".to_string());
    }

    Ok(repair)
}

/// Assemble the assistant message for one completed model turn from the
/// accumulated stream state. Thinking blocks come first (Anthropic requires
/// them ahead of text / `tool_use`), each preserving its own signature; then
/// any text; then the tool calls in arrival order. A tool call whose
/// argument fragments don't parse as JSON falls back to an empty object
/// here — the per-tool dispatch path surfaces the real parse error to the
/// model.
pub(super) fn build_assistant_message(
    think_blocks: Vec<(String, String)>,
    text_buf: String,
    tc_order: &[String],
    tc_starts: &std::collections::HashMap<String, String>,
    tc_args: &std::collections::HashMap<String, String>,
) -> Message {
    let mut asst_parts: Vec<Part> = Vec::new();
    for (content, signature) in think_blocks {
        if content.is_empty() {
            continue;
        }
        asst_parts.push(Part::Thinking {
            content: content.into(),
            signature,
        });
    }
    if !text_buf.is_empty() {
        asst_parts.push(Part::Text {
            content: text_buf.into(),
        });
    }
    for id in tc_order {
        let name = tc_starts[id].clone();
        let args_str = &tc_args[id];
        let args = serde_json::from_str(args_str)
            .unwrap_or(serde_json::Value::Object(serde_json::Map::new()));
        asst_parts.push(Part::ToolCall {
            id: id.clone(),
            name,
            args,
        });
    }
    Message::new(Role::Assistant, asst_parts)
}

/// Build the message list for a single model request: the base system prompt
/// (when set), followed by the frozen prefix and current-turn tail.
///
/// The system prompt is injected only into this disposable request copy and is
/// never stored in either part of [`TurnHistory`].
pub(super) fn request_messages(
    system_prompt: &str,
    prefix: &[Message],
    tail: &[Message],
) -> Vec<Message> {
    let include_system = !system_prompt.is_empty();
    let mut out = Vec::with_capacity(prefix.len() + tail.len() + usize::from(include_system));
    if include_system {
        out.push(Message::system(system_prompt.to_string()));
    }
    out.extend_from_slice(prefix);
    out.extend_from_slice(tail);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suffix_joins_the_system_message_after_a_blank_line() {
        let mut messages = vec![Message::system("base"), Message::user("hi")];
        fold_system_suffix(&mut messages, "# Extra");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].text_content(), "base\n\n# Extra");
    }

    /// A request with no system prompt still gets what capabilities added to
    /// it, as a system message of its own.
    #[test]
    fn a_suffix_with_no_system_message_becomes_one() {
        let mut messages = vec![Message::user("hi")];
        fold_system_suffix(&mut messages, "# Extra");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].role, Role::System);
        assert_eq!(messages[0].text_content(), "# Extra");
        assert_eq!(messages[1].text_content(), "hi");
    }
}
