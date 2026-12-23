"""Smoke-проверка запущенного Rust-сервера через HTTP."""
import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = ROOT / "target" / "debug" / "station-scheme.exe"
PORT = 18095
BASE = f"http://127.0.0.1:{PORT}"


def call(method, path, body=None, raw=False):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(BASE + path, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:
            payload = resp.read()
            return resp.status, resp.headers, (payload if raw else payload.decode("utf-8", "replace"))
    except urllib.error.HTTPError as exc:
        payload = exc.read()
        return exc.code, exc.headers, payload.decode("utf-8", "replace")


def main():
    if not EXE.exists():
        print("exe not found:", EXE)
        return 1
    tmp = tempfile.mkdtemp(prefix="station-rust-")
    env = os.environ.copy()
    env["SCHEME_DB"] = str(Path(tmp) / "schemes.db")
    env["PORT"] = str(PORT)
    proc = subprocess.Popen([str(EXE)], cwd=str(ROOT), env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    failures = []
    try:
        for _ in range(50):
            try:
                status, _, _ = call("GET", "/health")
                if status == 200:
                    break
            except Exception:
                time.sleep(0.2)
        else:
            print("server did not start")
            return 2
        checks = [
            ("GET", "/health", None, False),
            ("GET", "/api/catalog", None, False),
            ("GET", "/schemes", None, False),
            ("POST", "/api/schemes/test", None, False),
        ]
        scheme = None
        for method, path, body, raw in checks:
            status, headers, text = call(method, path, body, raw)
            ctype = headers.get("Content-Type", "")
            print(f"{method} {path}: {status} {ctype} {len(text)} bytes")
            if method == "POST" and path == "/api/schemes/test" and status == 201:
                scheme = json.loads(text)
            elif status != 200:
                failures.append((path, status, text[:300]))

        if scheme:
            sid = scheme["id"]
            page_checks = [
                f"/editor/{sid}",
                f"/print/{sid}",
                f"/tables/{sid}",
                f"/api/schemes/{sid}",
                f"/api/schemes/{sid}/report",
                f"/api/schemes/{sid}/export.svg",
                f"/api/schemes/{sid}/export.json",
                f"/api/schemes/{sid}/arduino.ino",
                f"/api/schemes/{sid}/simuledu-tz",
            ]
            for path in page_checks:
                status, headers, text = call("GET", path)
                print(f"GET {path}: {status} {headers.get('Content-Type','')} {len(text)} bytes")
                if status != 200:
                    failures.append((path, status, text[:300]))
            s_text = call("GET", f"/api/schemes/{sid}")[2]
            payload_scheme = json.loads(s_text)["scheme"]
            posts = [
                ("/api/validate", {"scheme": payload_scheme}),
                ("/api/report", {"scheme": payload_scheme}),
                ("/api/routes/build", {"scheme": payload_scheme}),
                ("/api/sections", {"scheme": payload_scheme}),
                ("/api/arduino", {"scheme": payload_scheme}),
                ("/api/simuledu-tz", {"scheme": payload_scheme}),
            ]
            for path, body in posts:
                status, headers, text = call("POST", path, body)
                print(f"POST {path}: {status} {len(text)} bytes")
                if status != 200:
                    failures.append((path, status, text[:300]))
            status, headers, blob = call("POST", "/api/arduino.zip", {"scheme": payload_scheme}, raw=True)
            print(f"POST /api/arduino.zip: {status} {headers.get('Content-Type','')} {len(blob)} bytes")
            if status != 200 or blob[:2] != b"PK":
                failures.append(("/api/arduino.zip", status, str(blob[:60])))

        if failures:
            print("\nFAILURES:")
            for item in failures:
                print(item)
            return 1
        print("\nALL OK")
        return 0
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()


if __name__ == "__main__":
    sys.exit(main())
