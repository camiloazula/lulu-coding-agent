use model::{ModelSettings, StreamEvent, ToolChoice};
use serde_json::{json, Value};

/// The terminal usage object of a streaming chunk, if this chunk carries one.
///
/// Load-bearing. With `stream_options.include_usage` (which lulu always sends),
/// `OpenAI`'s OWN documented behavior is `"usage": null` on every intermediate
/// chunk, with the real token counts only on a final chunk that has an empty
/// `choices: []`. NVIDIA NIM / vLLM / etc. follow the same convention. A bare
/// `get("usage")` returns `Some(Value::Null)` for that explicit null, so treating
/// "key present" as "terminal chunk" emits a premature `Done` and skips
/// `delta.content` on every content chunk — dropping the whole answer (H13). This
/// hit `OpenAI` proper too, not just compatible servers; it was just never
/// exercised. Only a non-null value is the real end-of-stream usage. (`get`
/// returning `None` for an omitted key is also handled — also not terminal.)
pub(super) fn terminal_usage(chunk: &Value) -> Option<&Value> {
    chunk.get("usage").filter(|u| !u.is_null())
}

/// Write the OpenAI-supported subset of [`ModelSettings`] onto a request body.
/// Single source of truth: only configured (`Some`) keys are written — an empty
/// bag adds nothing. `top_k` is Anthropic-only and intentionally omitted.
/// `req_max_tokens` (a per-request override, if any) wins over the bag's value.
pub(super) fn apply_openai_settings(
    body: &mut Value,
    settings: &ModelSettings,
    req_max_tokens: Option<u32>,
) {
    if let Some(t) = settings.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(m) = req_max_tokens.or(settings.max_tokens) {
        body["max_tokens"] = json!(m);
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
pub(super) struct TcState {
    pub(super) id: Option<String>,
    pub(super) pending: String,
}

/// Fold one streamed tool-call delta into its index's [`TcState`] and return the
/// [`StreamEvent`]s to emit, in order. Taking the already-fetched entry (one
/// `entry()` borrow at the call site) keeps the borrow from being released and
/// re-fetched across `yield`s, collapsing the prior three same-key lookups into
/// one. Behavior is identical to the inline version: announce the call (and
/// flush any early-buffered args) the first time the id is known, then forward
/// each non-empty fragment — buffering it instead if the id hasn't arrived yet.
pub(super) fn buffer_tool_call_delta(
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
