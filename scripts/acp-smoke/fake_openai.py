#!/usr/bin/env python3
"""A tiny OpenAI-compatible server: first turn calls bash, second turn answers."""
import json, os, sys, time
from http.server import BaseHTTPRequestHandler, HTTPServer

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def _json(self, code, body):
        data = json.dumps(body).encode(); self.send_response(code)
        self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(data)))
        self.end_headers(); self.wfile.write(data)
    def do_GET(self):
        if self.path.startswith("/v1/models"):
            return self._json(200, {"object": "list", "data": [{"id": "fake", "object": "model"}]})
        self._json(404, {"error": "nope"})
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0)); req = json.loads(self.rfile.read(n) or b"{}")
        msgs = req.get("messages", [])
        if os.environ.get("FAKE_DUMP"):
            with open(os.environ["FAKE_DUMP"], "w") as fh: json.dump(req, fh)
        has_tool_result = any(m.get("role") == "tool" for m in msgs)
        if has_tool_result:
            delta_seq = [{"content": "The command printed hi."}]; finish = "stop"
        else:
            delta_seq = [{"tool_calls": [{"index": 0, "id": "call_1", "type": "function", "function": {"name": "bash", "arguments": json.dumps({"command": "echo hi"})}}]}]; finish = "tool_calls"
        if req.get("stream"):
            self.send_response(200); self.send_header("Content-Type", "text/event-stream"); self.end_headers()
            for d in delta_seq:
                chunk = {"id": "c", "object": "chat.completion.chunk", "created": int(time.time()), "model": "fake", "choices": [{"index": 0, "delta": d, "finish_reason": None}]}
                self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode())
            end = {"id": "c", "object": "chat.completion.chunk", "created": int(time.time()), "model": "fake", "choices": [{"index": 0, "delta": {}, "finish_reason": finish}], "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}}
            self.wfile.write(f"data: {json.dumps(end)}\n\ndata: [DONE]\n\n".encode()); self.wfile.flush()
        else:
            msg = {"role": "assistant", "content": delta_seq[0].get("content"), "tool_calls": delta_seq[0].get("tool_calls")}
            self._json(200, {"id": "c", "object": "chat.completion", "choices": [{"index": 0, "message": msg, "finish_reason": finish}], "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}})

HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
