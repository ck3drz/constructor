"""Паритет Python и Rust на демо-схеме «Кузнецово»."""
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
PY_ROOT = ROOT.parent
EXE = ROOT / "target" / "debug" / "station-scheme.exe"
PORT = 18102
BASE = f"http://127.0.0.1:{PORT}"


def call(method, path, body=None, raw=False):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(BASE + path, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            payload = resp.read()
            return resp.status, (payload if raw else payload.decode("utf-8", "replace"))
    except urllib.error.HTTPError as exc:
        return exc.code, exc.read().decode("utf-8", "replace")


def norm_routes(routes):
    out = []
    for route in routes:
        item = {k: v for k, v in route.items() if k not in ("id", "hostile")}
        if "switches" in item and isinstance(item["switches"], list):
            item["switches"] = sorted(item["switches"], key=lambda x: json.dumps(x, sort_keys=True, ensure_ascii=False))
        if "sections" in item and isinstance(item["sections"], list):
            item["sections"] = sorted(item["sections"])
        out.append(item)
    out.sort(key=lambda x: (str(x.get("number", "")), str(x.get("name", "")), str(x.get("signalLabel", ""))))
    return out


def main():
    sys.path.insert(0, str(PY_ROOT))
    from railway import arduino_gen, demo, reports, routes, simuledu_tz
    from railway.render_svg import render_svg as py_render_svg

    scheme = demo.demo_scheme()
    py_report = reports.full_report(scheme)
    py_routes_raw = routes.build_routes(scheme)
    py_routes = py_routes_raw[0] if isinstance(py_routes_raw, tuple) else py_routes_raw
    py_sketch = arduino_gen.build_sketch(scheme)
    py_tz = simuledu_tz.generate(scheme)
    py_svg = py_render_svg(scheme, grid=True, frame=True, padding=1.5, zoom=1.0)

    tmp = tempfile.mkdtemp(prefix="parity-demo-")
    env = os.environ.copy()
    env["SCHEME_DB"] = str(Path(tmp) / "s.db")
    env["PORT"] = str(PORT)
    proc = subprocess.Popen([str(EXE)], cwd=str(ROOT), env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    failures = []
    try:
        for _ in range(60):
            try:
                if call("GET", "/health")[0] == 200:
                    break
            except Exception:
                time.sleep(0.2)
        payload = {"scheme": scheme}
        _, rs_report_text = call("POST", "/api/report", payload)
        _, rs_routes_text = call("POST", "/api/routes/build", payload)
        _, rs_arduino_text = call("POST", "/api/arduino", payload)
        _, rs_tz_text = call("POST", "/api/simuledu-tz", payload)
        rs_report = json.loads(rs_report_text)
        rs_routes = json.loads(rs_routes_text)
        rs_arduino = json.loads(rs_arduino_text)
        rs_tz = json.loads(rs_tz_text)
        _, created_text = call("POST", "/api/schemes", payload)
        created = json.loads(created_text)
        _, rs_svg = call("GET", f"/api/schemes/{created['id']}/export.svg?grid=1&frame=1&padding=1.5&zoom=1.0")

        checks = [
            ("summary", py_report["summary"], rs_report["summary"]),
            ("issues.count", len(py_report["issues"]), len(rs_report["issues"])),
            ("routes.count", len(py_routes), len(rs_routes.get("routes", []))),
            ("routes.normalized", norm_routes(py_routes), norm_routes(rs_routes.get("routes", []))),
            ("sketch", py_sketch, rs_arduino.get("code")),
            ("tz.text", py_tz["text"], rs_tz.get("text")),
            ("svg", py_svg, rs_svg),
        ]
        for name, pv, rv in checks:
            if pv == rv:
                print(f"OK   {name}")
            else:
                failures.append(name)
                print(f"DIFF {name}")
                if name == "routes.normalized":
                    for i, (a, b) in enumerate(zip(pv, rv)):
                        if a != b:
                            print(f"  first route diff at {i}")
                            for k in sorted(set(a) | set(b)):
                                if a.get(k) != b.get(k):
                                    print(f"    {k}: py={a.get(k)!r} rust={b.get(k)!r}"[:600])
                            break
                elif name in ("sketch", "tz.text", "svg"):
                    pl = (pv or "").splitlines()
                    rl = (rv or "").splitlines()
                    print(f"  lines py={len(pl)} rust={len(rl)}")
                    for i in range(min(len(pl), len(rl))):
                        if pl[i] != rl[i]:
                            print(f"  first diff line {i+1}")
                            print("   py  :", pl[i][:240])
                            print("   rust:", rl[i][:240])
                            break
                else:
                    print("  py=", str(pv)[:500])
                    print("  rust=", str(rv)[:500])
        return 1 if failures else 0
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()


if __name__ == "__main__":
    sys.exit(main())
