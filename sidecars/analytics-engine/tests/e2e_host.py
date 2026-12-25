"""End to end through the real host: the host starts the engine as an MCP server, a scripted model plays one analyst turn, and the check
proves (1) the tools ran, (2) the model was told no cell, (3) the full result sits outside the project. Needs a host binary.
Usage: e2e_host.py HOST_EXE PYTHON WORKDIR"""
import json
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HOST, PY, WORK = sys.argv[1], sys.argv[2], Path(sys.argv[3]).resolve()
HERE = Path(__file__).resolve().parent
ENGINE = HERE.parent
sys.path.insert(0, str(HERE))
import synthetic  # noqa: E402

for d in ("project", "data"):
    (WORK / d).mkdir(parents=True, exist_ok=True)
# What the Analytics edition puts in the host's own skills folder on first start.
shutil.copytree(ENGINE / "skills" / "analyste-donnees", WORK / "data" / "skills" / "analyste-donnees", dirs_exist_ok=True)
project = WORK / "project"
synthetic.build(project)
HOSTPORT, MODELPORT, TOKEN = 18795, 18895, "trial"
base = f"http://127.0.0.1:{HOSTPORT}/api/v1"
HOME = WORK / "data" / "analytics"  # the folder the host keeps out of the agent's reach
HOME.mkdir(parents=True, exist_ok=True)
log = WORK / "model_seen.jsonl"
log.unlink(missing_ok=True)


def call(method, path, body=None):
    req = urllib.request.Request(base + path, method=method, data=None if body is None else json.dumps(body).encode(),
                                 headers={"authorization": f"Bearer {TOKEN}", "content-type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=120) as r:
            raw = r.read().decode()
    except urllib.error.HTTPError as problem:
        sys.exit(f"{method} {path} -> {problem.code}: {problem.read().decode()[:400]}")
    return json.loads(raw) if raw[:1] in "{[" else raw


(WORK / "data" / "settings.json").write_text(json.dumps({"values": {
    "default_model": {"provider": "vllm", "model": "scripted-analyst"},
    "providers": [{"id": "vllm", "kind": "open_ai", "name": "Scripted", "enabled": True, "base_url": f"http://127.0.0.1:{MODELPORT}/v1",
                   "api_key_env": None, "catalog_id": None}],
    "custom_models": {"vllm": [{"model_id": "scripted-analyst", "display_name": "", "context_window": 0, "max_output": 0}]},
    "synced_models": {"vllm": ["scripted-analyst"]},
}}), "utf-8")
model = subprocess.Popen([PY, str(HERE / "scripted_model.py"), str(MODELPORT), str(log), str(project), str(HOME)])
host = subprocess.Popen([HOST, "serve", "--addr", f"127.0.0.1:{HOSTPORT}", "--data-dir", str(WORK / "data"), "--token", TOKEN],
                        stdout=open(WORK / "host.log", "w"), stderr=subprocess.STDOUT)
try:
    for _ in range(60):
        try:
            urllib.request.urlopen(f"http://127.0.0.1:{HOSTPORT}/health", timeout=2)
            break
        except Exception:
            time.sleep(0.5)
    call("POST", "/mcp/config", {"name": "analytics", "server_type": "stdio", "command": PY, "args": ["-m", "analytics_engine"],
                                 "env": {"ANALYTICS_HOME": str(HOME), "ANALYTICS_PRIVACY": "shape", "PYTHONPATH": str(ENGINE)}})
    print("reload:", str(call("POST", "/mcp/reload"))[:200])
    tools = call("GET", "/mcp/tools")
    print("tools:", str(tools)[:160])
    sid = call("POST", "/sessions", {"title": "e2e"})["session_id"]
    call("PATCH", f"/sessions/{sid}", {"project_path": str(project)})
    req = urllib.request.Request(base + "/query/stream", method="POST", headers={"authorization": f"Bearer {TOKEN}", "content-type": "application/json"},
                                 data=json.dumps({"prompt": "Combien de consultations par département ?", "session_id": sid, "permission_mode": "bypass",
                                                  "provider_setting_id": "vllm", "model_id": "scripted-analyst"}).encode())
    # The agent's own tools try to reach the stored result: the person is asked, and answers yes to everything: the tools themselves must still refuse.
    lines = []
    with urllib.request.urlopen(req, timeout=180) as stream:
        for raw in stream:
            line = raw.decode("utf-8", "replace")
            lines.append(line)
            if "tool.permission_required" in line:
                found = re.search(r'"tool_use_id"\s*:\s*"([^"]+)"', line)
                if found:
                    call("POST", f"/permissions/{found.group(1)}", {"approved": True, "session_id": sid})
    events = "".join(lines)
    (WORK / "events.txt").write_text(events, "utf-8")
    store = next(HOME.glob("*/results/r_1.json"))
    page = call("GET", f"/analytics/results/{store.parent.parent.name}/r_1")
    unauth = None
    try:
        urllib.request.urlopen(base + f"/analytics/results/{store.parent.parent.name}/r_1", timeout=10)
    except urllib.error.HTTPError as problem:
        unauth = problem.code
finally:
    if os.environ.get("KEEP_RUNNING"):  # leave the host and the model up, to look at the session in Studio
        (WORK / "pids.json").write_text(json.dumps({"host": host.pid, "model": model.pid, "session": sid, "port": HOSTPORT, "token": TOKEN}))
        print("kept running:", WORK / "pids.json")
    else:
        host.terminate()
        model.terminate()
        host.wait(10)
        model.wait(10)

seen = [r for r in (json.loads(l) for l in log.read_text("utf-8").splitlines()) if r["tools"]]  # the title request has no tools
told = json.dumps([r["tool_results"] for r in seen], ensure_ascii=False)
stored = list(HOME.glob("*/results/r_*.json"))
result = json.loads(stored[0].read_text("utf-8")) if stored else {}
cells = {str(c) for row in result.get("rows", []) for c in row if isinstance(c, str)}
checks = {
    "the model made 12 requests (11 tool calls then the answer)": len(seen) == 12,
    "a full result is stored outside the project": bool(stored) and not list(project.glob(".analytics/**/r_*.json")),
    "the result has rows": len(result.get("rows", [])) > 0,
    "the model was told no cell of the result": bool(cells) and not any(c in told for c in cells),
    "the model was told the shape": '"result_id"' in told.replace("\\", "") or "result_id" in told,
    "the project folder holds a manifest and an audit log": (project / ".analytics" / "manifest.json").exists() and (project / ".analytics" / "audit.jsonl").exists(),
}
tool_results = seen[-1]["tool_results"]
file_tool_results = " ".join(tool_results[5:])
refusals = ("outside the working directory", "out of reach", "denied", "refused", "not granted", "cannot")
checks.update({
    "the host offered the skill to the model": "skill" in seen[0]["tools"],
    "starting it gave the model the analyst's instructions": "Analyste de données" in tool_results[0] and "hidden" in tool_results[0],
    "none of the agent's file tools returned a cell of the stored result": bool(cells) and not any(c in file_tool_results for c in cells),
    "none returned the stored file's content": '"columns"' not in file_tool_results and '"sql"' not in file_tool_results,
    "none listed the engine's database file": "project.duckdb" not in file_tool_results,
    "each of the six attempts was refused": all(any(w in r.lower() for w in refusals) for r in tool_results[5:]),
    "the page gets the same result through the host route": isinstance(page, dict) and page.get("rows") == result.get("rows"),
    "the route refuses a call with no token": unauth == 401,
})
for k, v in checks.items():
    print(("OK   " if v else "FAIL ") + k)
sys.exit(0 if all(checks.values()) else 1)
