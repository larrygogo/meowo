"""用本地模型驱动隔离的 OpenCode CLI，保留运行和完成两个瞬间的原始会话库供 Rust 探测。"""
import http.server
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import threading


def binary():
    if os.environ.get("MEOWO_TEST_OPENCODE"):
        return Path(os.environ["MEOWO_TEST_OPENCODE"])
    found = Path(shutil.which("opencode") or "opencode")
    if os.name == "nt" and found.suffix.lower() != ".exe":
        return found.parent / "node_modules/opencode-ai/bin/opencode.exe"
    return found


root = Path(sys.argv[1]).resolve()
root.mkdir(exist_ok=False)
home = root / "home"
db = home / "data/opencode/opencode.db"
snapshots = {}


def snapshot(phase):
    path = root / phase / "data/opencode/opencode.db"
    path.parent.mkdir(exist_ok=True, parents=True)
    source = sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)
    target = sqlite3.connect(path)
    try:
        source.backup(target)
        row = target.execute("""
            SELECT p.session_id, p.data, s.id
            FROM part p JOIN session s ON s.parent_id=p.session_id
            WHERE json_extract(p.data, '$.tool')='task'
        """).fetchone()
        if row:
            parent, data, child = row
            part = json.loads(data)
            state = part["state"]
            metadata = state.get("metadata", {})
            snapshots[phase] = {
                "parent": parent, "child": child, "call": part.get("callID"),
                "state": state["status"], "fields": list(metadata),
                "bound": child in [metadata.get("sessionId"), metadata.get("sessionID")],
            }
    finally:
        target.close()
        source.close()


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        last = request["messages"][-1]
        tools = {t["function"]["name"] for t in request.get("tools", [])}
        call = None
        reply = "probe_title"
        if tools and last["role"] == "user" and "CHILD_PARITY" in str(last):
            call = {
                "id": "call_read", "index": 0, "type": "function",
                "function": {"name": "read", "arguments": json.dumps({"filePath": str(work / "probe.txt")})},
            }
        elif last["role"] == "tool" and "CHILD_FILE" in str(last):
            snapshot("running")
            reply = "CHILD_DONE"
        elif "task" in tools and last["role"] == "user" and "PARENT_PARITY" in str(last):
            call = {
                "id": "call_probe", "index": 0, "type": "function",
                "function": {"name": "task", "arguments": json.dumps({
                    "description": "Inspect isolated test", "prompt": "CHILD_PARITY",
                    "subagent_type": "explore",
                })},
            }
        elif tools:
            reply = "PARENT_DONE"
        delta = {"role": "assistant", "content": reply}
        if call:
            delta.update(content=None, tool_calls=[call])
        response = {"id": "probe", "object": "chat.completion.chunk", "created": 1, "model": request["model"]}
        chunks = [
            {**response, "choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
            {**response, "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls" if call else "stop"}]},
            {**response, "choices": [], "usage": {"prompt_tokens": 2, "completion_tokens": 1, "total_tokens": 3}},
        ]
        text = "".join("data: " + json.dumps(chunk) + "\n\n" for chunk in chunks) + "data: [DONE]\n\n"
        data = text.encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


# 不继承用户账号、配置目录、凭据和代理。只保留寻找程序和启动 OS 需要的环境变量。
env = {k: v for k, v in os.environ.items() if k.upper() in {
    "PATH", "PATHEXT", "SYSTEMROOT", "WINDIR", "COMSPEC", "SYSTEMDRIVE", "NUMBER_OF_PROCESSORS"
}}
for name, subdir in {
    "HOME": ".", "USERPROFILE": ".", "XDG_CONFIG_HOME": "config", "XDG_DATA_HOME": "data",
    "XDG_STATE_HOME": "state", "XDG_CACHE_HOME": "cache", "OPENCODE_CONFIG_DIR": "opencode",
    "APPDATA": "appdata", "LOCALAPPDATA": "local", "TEMP": "tmp", "TMP": "tmp",
}.items():
    folder = home / subdir
    folder.mkdir(parents=True, exist_ok=True)
    env[name] = str(folder)
for flag in ["AUTOUPDATE", "MODELS_FETCH", "CLAUDE_CODE", "LSP_DOWNLOAD", "DEFAULT_PLUGINS"]:
    env["OPENCODE_DISABLE_" + flag] = "1"
env["MEOWO_DB"] = str(home / "board.db")
env["HTTP_PROXY"] = env["HTTPS_PROXY"] = "http://127.0.0.1:1"
env["NO_PROXY"] = "127.0.0.1,localhost"
work = home / "work"
work.mkdir()
(work / "probe.txt").write_text("CHILD_FILE", encoding="utf-8")
with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    provider = {
        "npm": "@ai-sdk/openai-compatible", "name": "Probe",
        "options": {"baseURL": f"http://127.0.0.1:{server.server_port}/v1", "apiKey": "local-only"},
        "models": {"probe": {"name": "Probe"}},
    }
    config = {
        "model": "probe/probe", "small_model": "probe/probe", "autoupdate": False,
        "enabled_providers": ["probe"], "share": "disabled", "provider": {"probe": provider},
        "permission": {"task": "allow", "read": "allow", "edit": "deny", "webfetch": "deny", "bash": "deny"},
    }
    (home / "opencode/opencode.json").write_text(json.dumps(config), encoding="utf-8")
    cli = binary()
    version = subprocess.check_output([cli, "--version"], env=env, cwd=work, timeout=10).decode().strip()
    result = subprocess.run([cli, "run", "--format", "json", "PARENT_PARITY"],
                            cwd=work, env=env, timeout=45, capture_output=True)
    server.shutdown()
    if result.returncode or not snapshots:
        print(result.stderr.decode(errors="replace")[-1500:], file=sys.stderr)
        print(result.stdout.decode(errors="replace")[-1500:], file=sys.stderr)
    result.check_returncode()
    snapshot("completed")
print(json.dumps({"version": version, **snapshots}))
