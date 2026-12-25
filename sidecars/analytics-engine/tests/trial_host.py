"""A throwaway host for trying the analyst by hand with a real model: the engine and the skill are in place, a project holds the
synthetic data, an empty conversation is bound to it. The person enters their own model key in Studio's settings.
Usage: trial_host.py HOST_EXE PYTHON WORKDIR   (leaves the host running; its pid is in WORKDIR/pids.json)"""
import json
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

PORT, TOKEN = 18795, "trial"
project, data = WORK / "projet-sante", WORK / "data"
for d in (project, data):
    d.mkdir(parents=True, exist_ok=True)
synthetic.build(project)
shutil.copytree(ENGINE / "skills" / "analyste-donnees", data / "skills" / "analyste-donnees", dirs_exist_ok=True)
base = f"http://127.0.0.1:{PORT}/api/v1"


def call(method, path, body=None):
    req = urllib.request.Request(base + path, method=method, data=None if body is None else json.dumps(body).encode(),
                                 headers={"authorization": f"Bearer {TOKEN}", "content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as r:
        raw = r.read().decode()
    return json.loads(raw) if raw[:1] in "{[" else raw


host = subprocess.Popen([HOST, "serve", "--addr", f"127.0.0.1:{PORT}", "--data-dir", str(data), "--token", TOKEN],
                        stdout=open(WORK / "host.log", "w"), stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
for _ in range(60):
    try:
        urllib.request.urlopen(f"http://127.0.0.1:{PORT}/health", timeout=2)
        break
    except Exception:
        time.sleep(0.5)
call("POST", "/mcp/config", {"name": "analytics", "server_type": "stdio", "command": PY, "args": ["-m", "analytics_engine"],
                             "env": {"ANALYTICS_HOME": str(data / "analytics"), "ANALYTICS_PRIVACY": "shape", "PYTHONPATH": str(ENGINE)}})
print("mcp:", str(call("POST", "/mcp/reload"))[:160])
sid = call("POST", "/sessions", {"title": "Analyse des données de santé"})["session_id"]
call("PATCH", f"/sessions/{sid}", {"project_path": str(project)})
(WORK / "pids.json").write_text(json.dumps({"host": host.pid, "session": sid, "port": PORT, "token": TOKEN, "project": str(project)}))
print("session:", sid, "project:", project)
