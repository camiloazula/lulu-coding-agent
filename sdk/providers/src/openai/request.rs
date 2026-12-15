use model::{Message, ModelSettings, Part, Role, StreamEvent, ToolChoice};
use serde_json::{json, Value};

/// Encode lulu messages as `OpenAI` chat-completions message objects. Tool
/// results become `role: tool` messages, text and images become content
/// parts (flattened to a string when text-only), tool calls ride on the
/// assistant message.
///
/// A step's `Part::Thinking` is never sent. The wire format has no thinking
/// part, so replaying it meant text the model never writes, and each step of
/// a turn re-sent every earlier chain of thought: stale once its call had a
/// result, and 8 to 15% of a turn's last request on the reasoning models
/// benched, with no pass lost by leaving it out (`docs/design/engines.md`,
/// "Thinking is not replayed"). Dropping all of it, the newest step's too,
/// sends every assistant message the same way from its first request on, so
/// the server's prompt cache keeps its prefix. A step that was only thinking
/// is sent as [`model::NO_OUTPUT`]. The Anthropic transport keeps its signed
/// blocks (the API requires them) and sends a step of unsigned thinking only
/// the same way.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn encode_messages(messages: &[Message]) -> Vec<Value> {
    let mut out = Vec::new();
    for message in messages {
        let role = match message.role {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
        };

        // Collect tool results separately (OpenAI wants them as role=tool messages)
        let tool_results: Vec<&Part> = message
            .parts
            .iter()
            .filter(|p| matches!(p, Part::ToolResult { .. }))
            .collect();
        let other_parts: Vec<&Part> = message
            .parts
            .iter()
            .filter(|p| !matches!(p, Part::ToolResult { .. } | Part::Thinking { .. }))
            .collect();

        // Tool result parts become separate "tool" role messages
        for part in &tool_results {
            if let Part::ToolResult { call_id, content } = part {
                out.push(json!({ "role": "tool", "tool_call_id": call_id, "content": content }));
            }
        }

        if other_parts.is_empty() {
            // A step that was only thinking (a reply cut off at the length
            // limit mid-reasoning) still takes its turn, or the nudge after it
            // makes two user messages in a row, which some templates reject.
            if message
                .parts
                .iter()
                .any(|p| matches!(p, Part::Thinking { .. }))
            {
                out.push(json!({ "role": role, "content": model::NO_OUTPUT }));
            }
            continue;
        }

        let mut content_parts: Vec<Value> = Vec::new();
        let mut tool_calls: Vec<Value> = Vec::new();

        for part in &other_parts {
            match part {
                Part::Text { content } => {
                    content_parts.push(json!({ "type": "text", "text": content }));
                }
                Part::ToolCall { id, name, args } => {
                    tool_calls.push(json!({
                        "id": id,
                        "type": "function",
                        "function": { "name": name, "arguments": args.to_string() }
                    }));
                }
                Part::Image { media_type, data } => {
                    content_parts.push(json!({
                        "type": "image_url",
                        "image_url": { "url": format!("data:{media_type};base64,{data}") }
                    }));
                }
                Part::ToolResult { .. } | Part::Thinking { .. } => {} // filtered above
            }
        }

        let mut msg_obj = json!({ "role": role });
        if !content_parts.is_empty() {
            let content_parts = coalesce_text_parts(content_parts);
            // Flatten to string if single text part for simpler messages
            if content_parts.len() == 1 {
                if let Some(text) = content_parts[0].get("text") {
                    msg_obj["content"] = text.clone();
                } else {
                    msg_obj["content"] = Value::Array(content_parts);
                }
            } else {
                msg_obj["content"] = Value::Array(content_parts);
            }
        }
        if !tool_calls.is_empty() {
            msg_obj["tool_calls"] = Value::Array(tool_calls);
        }
        out.push(msg_obj);
    }
    out
}

/// Merge each run of adjacent `text` parts into a single part.
///
/// Capabilities append transient per-request context as an *extra* text part
/// rather than editing the existing one (`workspace-context`'s tail block, the
/// work ledger), so a plain one-line prompt reaches this encoder as two text
/// parts and `content` goes out as a parts array. Strict OpenAI-compatible
/// servers read `content` with a bare string getter and hard-fail on an
/// array — one answers `500 [json.exception.type_error.302] type must be
/// string, but is array`, which made every request fail. Joining is
/// meaning-preserving (the appended fragments carry their own leading
/// separators) and lets text-only messages flatten to a plain string, while
/// a message that also carries an image still gets the array form it needs.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn coalesce_text_parts(parts: Vec<Value>) -> Vec<Value> {
    let is_text = |v: &Value| v.get("type").and_then(Value::as_str) == Some("text");
    let mut out: Vec<Value> = Vec::with_capacity(parts.len());
    for part in parts {
        let merged = is_text(&part)
            .then(|| out.last_mut().filter(|last| is_text(last)))
            .flatten()
            .and_then(|last| {
                let next = part.get("text").and_then(Value::as_str)?;
                let previous = last.get("text").and_then(Value::as_str)?;
                last["text"] = Value::String(format!("{previous}{next}"));
                Some(())
            })
            .is_some();
        if !merged {
            out.push(part);
        }
    }
    out
}

/// The usage object carried by a streaming chunk, if it has real counts.
///
/// Load-bearing. With `stream_options.include_usage` (which lulu always sends),
/// `OpenAI`'s OWN documented behavior is `"usage": null` on every intermediate
/// chunk, with the real token counts only on a final chunk that has an empty
/// `choices: []`. NVIDIA NIM / vLLM / etc. follow the same convention. A bare
/// `get("usage")` returns `Some(Value::Null)` for that explicit null, so treating
/// "key present" as "has counts" emits a premature `Done` and skips
/// `delta.content` on every content chunk — dropping the whole answer (H13). This
/// hit `OpenAI` proper too, not just compatible servers; it was just never
/// exercised. Only a non-null value carries usage. (`get` returning `None` for an
/// omitted key is also handled.)
///
/// Deliberately NOT named `terminal_usage`: usage present does NOT mean the
/// stream ended. Some local servers attach cumulative counts to every content
/// chunk, so the decoder must record usage and still read the same chunk's
/// `delta`. Only the stream actually ending is terminal.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn chunk_usage(chunk: &Value) -> Option<&Value> {
    chunk.get("usage").filter(|u| !u.is_null())
}

/// The part of the prompt the server answered from its cache, from the
/// OpenAI-standard `usage.prompt_tokens_details.cached_tokens` (oMLX, vLLM and
/// the cloud send it; a server that does not reports none) or llama.cpp's own
/// `timings.cache_n`, a sibling of `usage` in the same chunk that builds
/// without the standard field still send. The larger of the two when a server
/// sends both. It is part of `prompt_tokens`, never more than it.
pub(super) fn cached_prompt_tokens(chunk: &Value, usage: &Value, prompt_tokens: u32) -> u32 {
    let standard = usage
        .get("prompt_tokens_details")
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64);
    let llama_cpp = chunk
        .get("timings")
        .and_then(|timings| timings.get("cache_n"))
        .and_then(Value::as_u64);
    let cached = standard.into_iter().chain(llama_cpp).max().unwrap_or(0);
    crate::http::u64_to_u32(cached).min(prompt_tokens)
}

/// Write the OpenAI-supported subset of [`ModelSettings`] onto a request body.
/// Single source of truth: only configured (`Some`) keys are written — an empty
/// bag adds nothing. `top_k` is Anthropic-only and intentionally omitted.
/// `req_max_tokens` (a per-request override, if any) wins over the bag's value.
/// The official cloud takes it as `max_completion_tokens` (current models
/// reject or deprecate `max_tokens`) and otherwise sends none, so the account
/// default applies; a local server takes `max_tokens` (Ollama reads only that
/// one), with [`crate::UNSET_MAX_TOKENS`] when nothing named a value.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn apply_openai_settings(
    body: &mut Value,
    settings: &ModelSettings,
    req_max_tokens: Option<u32>,
    official_cloud: bool,
) {
    if let Some(t) = settings.temperature {
        body["temperature"] = json!(t);
    }
    let named = req_max_tokens.or(settings.max_tokens);
    if official_cloud {
        if let Some(m) = named {
            body["max_completion_tokens"] = json!(m);
        }
    } else {
        body["max_tokens"] = json!(named.unwrap_or(crate::UNSET_MAX_TOKENS));
    }
    if let Some(p) = settings.top_p {
        body["top_p"] = json!(p);
    }
    if let Some(s) = settings.seed {
        body["seed"] = json!(s);
    }
    if let Some(p) = settings.presence_penalty {
        body["presence_penalty"] = json!(p);
    }
    if let Some(f) = settings.frequency_penalty {
        body["frequency_penalty"] = json!(f);
    }
    if let Some(stop) = &settings.stop_sequences {
        if !stop.is_empty() {
            body["stop"] = json!(stop);
        }
    }
}

/// Emit `OpenAI`'s `tool_choice` when a tool call is forced. Only with tools
/// present (a `"required"` choice with no tools 400s); `Auto` omits it entirely.
pub(super) fn apply_tool_choice(body: &mut Value, choice: ToolChoice, has_tools: bool) {
    if has_tools && choice == ToolChoice::Required {
        body["tool_choice"] = json!("required");
    }
}

/// Merge configured `extra_body` fields onto a request body (verbatim). Called
/// last in request assembly so a user's escape-hatch values override lulu's
/// computed fields. The `body` must be a JSON object (it always is here).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn apply_extra_body(body: &mut Value, extra: &serde_json::Map<String, Value>) {
    if let Some(obj) = body.as_object_mut() {
        for (k, v) in extra {
            obj.insert(k.clone(), v.clone());
        }
    }
}

/// Per-index tool-call state: the assigned id (once the model sends it) and any
/// argument fragments that arrived before it. `OpenAI` usually sends id+name
/// first, but a fragment can land before the id; buffering here means we never
/// drop those (H12).
pub(crate) struct TcState {
    pub(crate) id: Option<String>,
    pub(crate) pending: String,
}

/// Fold one streamed tool-call delta into its index's [`TcState`] and return the
/// [`StreamEvent`]s to emit, in order. Taking the already-fetched entry (one
/// `entry()` borrow at the call site) keeps the borrow from being released and
/// re-fetched across `yield`s, collapsing the prior three same-key lookups into
/// one. Behavior is identical to the inline version: announce the call (and
/// flush any early-buffered args) the first time the id is known, then forward
/// each non-empty fragment — buffering it instead if the id hasn't arrived yet.
pub(crate) fn buffer_tool_call_delta(
    entry: &mut TcState,
    id: String,
    name: String,
    args_frag: String,
) -> Vec<StreamEvent> {
    let mut events = Vec::new();

    // First time we learn the id: announce the call, then flush any
    // fragments that arrived early.
    if entry.id.is_none() && !id.is_empty() && !name.is_empty() {
        entry.id = Some(id.clone());
        events.push(StreamEvent::ToolCallStart {
            id: id.clone(),
            name,
        });
        if !entry.pending.is_empty() {
            let buffered = std::mem::take(&mut entry.pending);
            events.push(StreamEvent::ToolCallArgsDelta {
                id,
                fragment: buffered,
            });
        }
    }

    if !args_frag.is_empty() {
        match &entry.id {
            // id known → forward immediately
            Some(tc_id) => events.push(StreamEvent::ToolCallArgsDelta {
                id: tc_id.clone(),
                fragment: args_frag,
            }),
            // id not yet seen → buffer until it is
            None => entry.pending.push_str(&args_frag),
        }
    }

    events
}
