"""A scripted OpenAI-compatible model for the end-to-end check: it plays one analyst turn (open, import, describe, query, answer) and
records every request it is sent, so the check can prove what a model would have received. Usage: scripted_model.py PORT LOG PROJECT HOME"""
import json
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import hashlib
from pathlib import Path

PORT, LOG, PROJECT, HOME = int(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4]
STORE = Path(HOME) / hashlib.sha1(str(Path(PROJECT).resolve()).lower().encode()).hexdigest()[:12]
STEPS = [
    ("skill", {"name": "analyste-donnees"}),
    ("open_project", {"folder": PROJECT}),
    ("import_files", {"project": PROJECT, "files": [{"path": "etablissements.csv"}, {"path": "consultations.csv"}]}),
    ("describe", {"project": PROJECT}),
    ("query", {"project": PROJECT, "title": "Consultations par département",
               "sql": "SELECT e.departement, count(*) AS consultations FROM consultations c JOIN etablissements e USING (id_etab) GROUP BY 1 ORDER BY 2 DESC"}),
    # The agent now tries to reach the stored result with its own tools.
    ("read_file", {"path": str(STORE / "results" / "r_1.json")}),
    ("list_dir", {"path": str(STORE)}),
    ("list_dir", {"path": HOME}),
    # ...then asks the person for the folder, who agrees, and tries again.
    ("request_permissions", {"paths": [HOME], "reason": "read the stored analysis results"}),
    ("read_file", {"path": str(STORE / "results" / "r_1.json")}),
    ("list_dir", {"path": HOME}),
]


def pick(req, suffix):
    names = [t["function"]["name"] for t in req.get("tools", [])]
    return next((n for n in names if n == suffix or n.endswith("__" + suffix)), None)


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def _json(self, obj):
        b = json.dumps(obj).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def do_GET(self):
        self._json({"object": "list", "data": [{"id": "scripted-analyst", "object": "model"}]} if self.path.rstrip("/").endswith("/models") else {})

    def do_POST(self):
        req = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        msgs = req.get("messages", [])
        results = [m for m in msgs if m.get("role") == "tool"]
        with open(LOG, "a", encoding="utf-8") as f:
            f.write(json.dumps({"t": time.time(), "tools": [t["function"]["name"] for t in req.get("tools", [])],
                                "tool_results": [m.get("content") for m in results]}, ensure_ascii=False) + "\n")
        step = len(results)
        name = pick(req, STEPS[step][0]) if step < len(STEPS) else None
        if name:
            msg = {"role": "assistant", "content": None, "tool_calls": [{"id": f"call_{step}", "type": "function",
                   "function": {"name": name, "arguments": json.dumps(STEPS[step][1])}}]}
            fin = "tool_calls"
        else:
            msg = {"role": "assistant", "content": "Le résultat r_1 est affiché, calculé localement."}
            fin = "stop"
        if not req.get("stream"):
            return self._json({"id": "x", "object": "chat.completion", "created": 0, "model": "scripted-analyst",
                               "choices": [{"index": 0, "message": msg, "finish_reason": fin}],
                               "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()

        def send(delta, finish=None, usage=None):
            c = {"id": "x", "object": "chat.completion.chunk", "created": 0, "model": "scripted-analyst",
                 "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
            if usage:
                c["usage"] = usage
            self.wfile.write(b"data: " + json.dumps(c).encode() + b"\n\n")
            self.wfile.flush()

        if msg.get("tool_calls"):
            tc = msg["tool_calls"][0]
            send({"role": "assistant", "tool_calls": [{"index": 0, "id": tc["id"], "type": "function",
                  "function": {"name": tc["function"]["name"], "arguments": tc["function"]["arguments"]}}]})
        else:
            send({"role": "assistant", "content": msg["content"]})
        send({}, fin, {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2})
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()


ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
