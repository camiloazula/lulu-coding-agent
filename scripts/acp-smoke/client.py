#!/usr/bin/env python3
"""Drive lulu acp: prompt that triggers a bash tool call, answer the permission request, report the outcome."""
import json, os, subprocess, sys, threading, queue, time
home, lulu, decision = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3]
p = subprocess.Popen([lulu, "acp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=dict(os.environ, HOME=home), cwd=home, text=True, bufsize=1)
q = queue.Queue()
threading.Thread(target=lambda: [q.put(l) for l in p.stdout], daemon=True).start()
def send(m): p.stdin.write(json.dumps(m) + "\n"); p.stdin.flush()
send({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": False, "writeTextFile": False}, "terminal": False}}})
send({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": home, "mcpServers": []}})
sid = None; permission_seen = False; tool_updates = []; outcome = None; deadline = time.time() + 60
while time.time() < deadline:
    try: line = q.get(timeout=1)
    except queue.Empty: continue
    try: m = json.loads(line)
    except Exception: continue
    if m.get("id") == 2 and "result" in m:
        sid = m["result"]["sessionId"]
        blocks = [{"type": "text", "text": "run echo hi"}]
        if len(sys.argv) > 4:  # a file to mention the way Zed does: a resource block with no text
            blocks.insert(0, {"type": "resource", "resource": {"uri": "file://" + sys.argv[4], "text": ""}})
        send({"jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {"sessionId": sid, "prompt": blocks}})
    elif m.get("method") == "session/request_permission":
        permission_seen = True
        send({"jsonrpc": "2.0", "id": m["id"], "result": {"outcome": {"outcome": "selected", "optionId": decision}}})
    elif m.get("method") == "session/update":
        u = m["params"]["update"]
        if u.get("sessionUpdate") in ("tool_call", "tool_call_update"): tool_updates.append((u["sessionUpdate"], u.get("status")))
    elif m.get("id") == 3:
        outcome = m.get("result") or m.get("error"); break
print("permission requested:", permission_seen); print("tool updates:", tool_updates); print("prompt outcome:", outcome)
p.kill()
