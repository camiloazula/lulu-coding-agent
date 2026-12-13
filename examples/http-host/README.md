# http-host

A minimal HTTP host for lulu's agent that keeps no session in its process.
It shows that a third frontend can be written against the `agent` crate
alone. Its only other lulu dependencies are the two
capabilities it registers: local file and shell tools, and the permission
gate.

Each request carries the conversation so far. The host runs one turn, streams
the run as server-sent events, and ends with the model's answer or with the
tool calls that need your decision. Your next request brings the decisions
and the same conversation back, and the run resumes. It works even if that
request reaches a host process that was just started.

## Run it

```sh
# serves http://127.0.0.1:8787/turn with a local OpenAI-compatible server
cargo run -p http-host -- --model openai:my-model --base-url http://localhost:8000/v1
cargo run -p http-host -- --model openai:my-model --base-url http://localhost:8000/v1 '[::1]:9000'
cargo run -p http-host -- --model anthropic:claude-model --storage ./host-data
# a provider under a name of your own: it says its protocol
cargo run -p http-host -- --model "Local Llama:my-model" --protocol openai-compatible --base-url http://localhost:8000/v1
```

The address must be a loopback IP. The host refuses to listen on anything
else, such as `0.0.0.0`, because it has no authentication.

The agent is built in code (`Agent::builder()` in `src/main.rs`), so the host
reads no configuration file and writes nothing to `~/.lulu`.

- **Model:** `--model provider:id`, with `--base-url` for a local server. A
  cloud provider's key comes from `OPENAI_API_KEY` or `ANTHROPIC_API_KEY`,
  for the providers named `openai` and `anthropic` only.
- **Storage:** what the agent stores goes under `--storage`, or a temporary
  directory removed when the host exits.
- **Workspace:** the tools work in the directory you start the host from.
- **Approvals:** each turn runs in the `manual` permission mode: a call
  that reads runs straight away and a call that writes ends the run as
  `deferred`.

## The wire

`POST /turn` with `content-type: application/json` and a JSON body, in one
of two shapes:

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

- **Progress frames:** `text_delta`, `thinking_delta`, `tool_start` (its
  `title` is the call as a person reads it: `Read src/main.rs`),
  `tool_end` (`held`, only when a guard of the run refused to run the call:
  `no_progress`, `gathering_stopped`, `repeated` or `edit_retry`; the
  `result` is then the guard's text for the model, no failure of the tool),
  `usage`, and `finish_rejected` (`capability`, `reason`): the
  text streamed since the last tool call was a rejected draft, and the model
  is trying again. It also comes with `capability` = `lulu` when the stream
  broke during a tool call or was stopped while thinking (`thinking_cut` or
  `thinking_repeat` follows) and the request is being sent again; then `draft_bytes` says the
  draft is only the last that many UTF-8 bytes of the text sent (the one stream's),
  and what came before it is an earlier part of the reply, which is kept (a later
  `finish_rejected` without `draft_bytes` takes it back with the rest). `context`
  (`tokens`, `window`) follows every model response: the request it answered,
  counted, for a context gauge (`window` 0 = unknown). `prompt_cut`
  (`expected`, `reported`, `notice`): the server read far less than was sent
  and dropped the rest; `notice` is the line to show the user. `thinking_cut`
  (`thought`, `limit`, `notice`): the model thought `thought` tokens, past
  the limit `limit`; the stream was stopped and the request is asked again
  at a lower effort or without reasoning for the rest of the turn, or, where
  nothing can be lowered, the same request goes again with a note that its
  thinking was stopped.
  Text before it was already marked by `finish_rejected`; `notice` is the line
  to show the user, and says which. `thinking_repeat` (`thought`, `looped`,
  `notice`): the model's thinking began to repeat itself after `thought`
  tokens, `looped` of them the loop; the stream was stopped and the request
  goes again as after `thinking_cut`.
  `repeat_cut` (`dropped`, `bytes`,
  `notice`): the reply began to repeat itself and the stream was stopped; the
  text frames already sent include the loop, the saved reply ends where it
  began, the last `bytes` of the text sent are the loop and `dropped` is its
  size in tokens, estimated. `compacting`
  (`notice`): the run started compacting the saved conversation inside the
  turn, a model call; `compacted` or the error follows. `compacted`
  (`before`, `after`, `notice`): the saved conversation was compacted inside
  the turn to make room for a request (only with a history maintainer on the
  run's context); `notice` is the line to show the user.
- **Terminal frame:** the last frame is always one of these four:
  - `{"type": "output", "text": ..., "history": [...], "usage": {...}}`
  - `{"type": "incomplete", "reason": "stalled|max_tokens|truncated", "promised": ..., "notice": ..., "history": [...], "usage": {...}}`:
    the model stopped before it finished, so there is no answer; `notice`
    is the line to show the user.
  - `{"type": "deferred", "calls": [{"call_id", "tool_name", "args"}], "history": [...], "usage": {...}}`
  - `{"type": "error", "message": ...}`

Send `history` from `output`, `incomplete` or `deferred` back unchanged with
your next request. After an `error`, the history you sent is still the one
to use.

A request the host refuses gets a plain-text status and a line saying why:

- `400`: a malformed head, a bad or repeated header, a body shorter than
  its `Content-Length`, or a body that is not a valid turn request.
- `403`: an `Origin` header, or a `Host` other than `localhost`,
  `127.0.0.1`, or `[::1]` (each with an optional port).
- `404`: any path other than `/turn`.
- `405`: any method other than `POST`.
- `408`: the head took over 10 s to arrive, or the body over 30 s.
- `413`: a head over 16 KiB or a body over 8 MiB.
- `415`: a `POST /turn` whose `Content-Type` is not `application/json`.
- `501`: a `Transfer-Encoding` header; send `Content-Length` instead.
- `503`: the host is already serving 64 connections.

`serve_with` takes the timeouts and the connection bound as `Limits`.

### Why web pages are refused

A resume request carries its own decisions, so whoever can send one can
approve a shell command. Listening on localhost does not keep web pages
out, so the host refuses what only a browser would send:

- **`Origin`.** A page can send a cross-site POST without asking the server
  first when the body is `text/plain` or a form. The browser still labels
  the request with `Origin`, so any request carrying one is refused.
- **`Content-Type`.** Requiring `application/json` means a page cannot
  send a turn at all without a preflight, which the host never answers.
- **`Host`.** A page can rebind its own DNS name to 127.0.0.1 and then
  reach the host as if it were same-origin. Its requests still name that
  DNS name in `Host`, so only loopback names are accepted.

`curl` and other programs send `Host` as the address you typed and no
`Origin`, so they are unaffected.

## A round trip

```sh
curl -N http://127.0.0.1:8787/turn -H 'content-type: application/json' \
  -d '{"message": "create hello.txt containing hi"}'
# ... data: {"type":"deferred","calls":[{"call_id":"<id>","tool_name":"write",...}],"history":[...]}

curl -N http://127.0.0.1:8787/turn -H 'content-type: application/json' \
  -d '{"history": <history from above>, "decisions": [{"call_id": "<id>", "decision": "approve"}]}'
# ... data: {"type":"output","text":"Created hello.txt.","history":[...]}
```

## What it leaves out

This is an example, not a server to deploy.

- **No authentication.** It listens on a loopback address only and refuses
  requests from web pages, but any local program that connects makes the
  approval decisions.
- **One request per connection.**
- **Disconnects lose the result.** If a client disconnects mid-run, the run
  finishes and its result is dropped. The client still has the history it
  sent and can retry.
- **Hand-written HTTP.** The HTTP layer (`src/http.rs`) is just enough to
  show the flow; a real host would use a server library. The part worth
  reading is `src/lib.rs`: one `AgentBundle`, a fresh
  `AgentBundle::stateless_context` per run, `Runner::run_request` with a
  `RunRequest::prompt` or `RunRequest::resume`, and the `AgentResult`
  turned into the terminal frame.
