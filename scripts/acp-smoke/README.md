# ACP permission smoke test

Drives `lulu acp` over stdio the way an editor does, through a tool call
that needs approval, and answers the permission request. It exists because
the client's Allow/Reject answer travels back through the connection's
fallback dispatcher, a path no unit test covers, and a regression there
turned every decision into "unhandled message" in Zed.

`fake_openai.py` is an OpenAI-compatible server whose first reply is a
`bash` tool call and whose second is a sentence. `client.py` runs lulu with
a throwaway home, sends a prompt, answers the permission request with the
given decision, and prints the tool status and the prompt's outcome.

```bash
cargo build -p lulu
python3 scripts/acp-smoke/fake_openai.py 9797 &
T=$(mktemp -d); mkdir -p $T/.lulu; cat > $T/.lulu/config.yaml <<CFG
model: {provider: openai, id: fake}
providers: {openai: {api_key: x, base_url: http://127.0.0.1:9797/v1, models: {}}}
capabilities: {permission: {enabled: true, configurations: {mode: default}}}
CFG
python3 scripts/acp-smoke/client.py $T target/debug/lulu allow
python3 scripts/acp-smoke/client.py $T target/debug/lulu reject
```

Expected: `permission requested: True`, a `completed` tool update for
allow and a `failed` one for reject, and `{'stopReason': 'end_turn'}` both
times.

A fourth argument mentions a file the way Zed's `@file` does (a resource
block with no text); with `FAKE_DUMP=/path/req.json` the server writes the
last request it received, so you can check the file's contents reached the
model under its path.
