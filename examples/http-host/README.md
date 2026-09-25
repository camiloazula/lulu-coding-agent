# http-host

A minimal HTTP host for lulu's agent that keeps no session in its process.
It is the proof for the roadmap's first check: a third frontend written
against the `agent` crate alone. Its only other lulu dependencies are the two
capabilities it registers: local file and shell tools, and the permission
gate.

Each request carries the conversation so far. The host runs one turn, streams
the run as server-sent events, and ends with the model's answer or with the
tool calls that need your decision. Your next request brings the decisions
and the same conversation back, and the run resumes. It works even if that
request reaches a host process that was just started.

## Run it

```sh
cargo run -p http-host              # serves http://127.0.0.1:8787/turn
cargo run -p http-host 127.0.0.1:9000
```

- **Model:** the model and provider settings come from lulu's configuration
  (`~/.lulu/config.yaml`), so select a model in `lulu` first.
- **Workspace:** the tools work in the directory you start the host from.
- **Approvals:** the permission mode is the default. A call that reads runs
  straight away. A call that writes ends the run as `deferred`.

## The wire

`POST /turn` with a JSON body, in one of two shapes:

```json
{"history": [], "message": "create hello.txt containing hi"}
{"history": [...], "decisions": [{"call_id": "c1", "decision": "approve"}]}
```

`history` is optional for a new conversation. Every decision takes one of
these forms:

- `{"call_id": "c1", "decision": "approve"}`
- `{"call_id": "c1", "decision": "approve_with", "args": {...}}` runs the
  call with arguments you edited.
- `{"call_id": "c1", "decision": "deny", "reason": "..."}` refuses the call;
  the model sees the reason.

The response is `text/event-stream`, one JSON object per `data:` line.

- **Progress frames:** `text_delta`, `thinking_delta`, `tool_start`,
  `tool_end`, and `usage`.
- **Terminal frame:** the last frame is always one of these three:
  - `{"type": "output", "text": ..., "history": [...], "usage": {...}}`
  - `{"type": "deferred", "calls": [{"call_id", "tool_name", "args"}], "history": [...], "usage": {...}}`
  - `{"type": "error", "message": ...}`

Send `history` from `output` or `deferred` back unchanged with your next
request. After an `error`, the history you sent is still the one to use.
Malformed requests get a plain `400`, `404`, `405`, or `413`.

## A round trip

```sh
curl -N http://127.0.0.1:8787/turn \
  -d '{"message": "create hello.txt containing hi"}'
# ... data: {"type":"deferred","calls":[{"call_id":"<id>","tool_name":"write",...}],"history":[...]}

curl -N http://127.0.0.1:8787/turn \
  -d '{"history": <history from above>, "decisions": [{"call_id": "<id>", "decision": "approve"}]}'
# ... data: {"type":"output","text":"Created hello.txt.","history":[...]}
```

## What it leaves out

This is an example, not a server to deploy.

- **No authentication.** It listens on localhost only, and whoever holds a
  connection makes the approval decisions.
- **One request per connection.**
- **Disconnects lose the result.** If a client disconnects mid-run, the run
  finishes and its result is dropped. The client still has the history it
  sent and can retry.
- **Hand-written HTTP.** The HTTP layer (`src/http.rs`) is just enough to
  show the flow; a real host would use a server library. The part worth
  reading is `src/lib.rs`: one `AgentBundle`, a fresh
  `AgentBundle::stateless_context` per run, `Runner::run_with_events` or
  `Runner::resume_with_events`, and the `AgentResult` turned into the
  terminal frame.
