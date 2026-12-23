"""Сравнение Python-эталона и Rust-сервера на мини-станции."""
import io
import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PY_ROOT = ROOT.parent
EXE = ROOT / "target" / "debug" / "station-scheme.exe"
PORT = 18096
BASE = f"http://127.0.0.1:{PORT}"


def rust_call(method, path, body=None, raw=False):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(BASE + path, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=30) as resp:
        payload = resp.read()
        return payload if raw else payload.decode("utf-8", "replace")


def main():
    sys.path.insert(0, str(PY_ROOT))
    from railway import arduino_bundle, arduino_gen, demo, reports, routes, simuledu_tz
    from railway.render_svg import render_svg as py_render_svg

    scheme = demo.mini_test_station()
    py_report = reports.full_report(scheme)
    py_routes_scheme = routes.build_routes(scheme)
    py_routes = py_routes_scheme[0] if isinstance(py_routes_scheme, tuple) else py_routes_scheme
    py_sketch = arduino_gen.build_sketch(scheme)
    py_tz = simuledu_tz.generate(scheme)
    py_bundle = arduino_bundle.build_bundle(scheme)
    py_svg = py_render_svg(scheme, grid=True, frame=True, padding=1.5, zoom=1.0)

    tmp = tempfile.mkdtemp(prefix="parity-")
    env = os.environ.copy()
    env["SCHEME_DB"] = str(Path(tmp) / "schemes.db")
    env["PORT"] = str(PORT)
    proc = subprocess.Popen([str(EXE)], cwd=str(ROOT), env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        for _ in range(50):
            try:
                rust_call("GET", "/health")
                break
            except Exception:
                time.sleep(0.2)

        payload = {"scheme": scheme}
        rs_report = json.loads(rust_call("POST", "/api/report", payload))
        rs_routes = json.loads(rust_call("POST", "/api/routes/build", payload))
        rs_arduino = json.loads(rust_call("POST", "/api/arduino", payload))
        rs_tz = json.loads(rust_call("POST", "/api/simuledu-tz", payload))
        rs_bundle = rust_call("POST", "/api/arduino.zip", payload, raw=True)
        created = json.loads(rust_call("POST", "/api/schemes", payload))
        rs_svg = rust_call("GET", f"/api/schemes/{created['id']}/export.svg?grid=1&frame=1&padding=1.5&zoom=1.0")

        py_zip = zipfile.ZipFile(io.BytesIO(py_bundle["bytes"]))
        rs_zip = zipfile.ZipFile(io.BytesIO(rs_bundle))
        py_names = sorted(py_zip.namelist())
        rs_names = sorted(rs_zip.namelist())
        zip_diffs = [n for n in py_names if n in rs_names and py_zip.read(n) != rs_zip.read(n)]

        results = []

        def check(name, py_val, rs_val):
            same = py_val == rs_val
            results.append((name, same, py_val, rs_val))

        check("summary", py_report["summary"], rs_report["summary"])
        check("issues.count", len(py_report["issues"]), len(rs_report["issues"]))
        check("routes.count", len(py_routes), len(rs_routes.get("routes", [])))
        check("sketch", py_sketch, rs_arduino.get("code"))
        check("tz.text", py_tz["text"], rs_tz.get("text"))
        check("zip.names", py_names, rs_names)
        check("zip.content", [], zip_diffs)
        check("svg", py_svg, rs_svg)

        failed = 0
        for name, same, pv, rv in results:
            if same:
                print(f"OK   {name}")
            else:
                failed += 1
                print(f"DIFF {name}")
                if name == "summary":
                    for key in sorted(set(pv) | set(rv or {})):
                        if pv.get(key) != (rv or {}).get(key):
                            print(f"  summary.{key}: py={pv.get(key)!r} rust={(rv or {}).get(key)!r}")
                elif name == "issues.count":
                    print("  py issues:", [i.get("message") for i in py_report["issues"]])
                    print("  rust issues:", [i.get("message") for i in rs_report["issues"]])
                elif name in ("sketch", "tz.text", "svg"):
                    p_lines = (pv or "").splitlines()
                    r_lines = (rv or "").splitlines()
                    print(f"  lines py={len(p_lines)} rust={len(r_lines)}")
                    for idx in range(min(len(p_lines), len(r_lines))):
                        if p_lines[idx] != r_lines[idx]:
                            print(f"  first diff line {idx+1}:")
                            print(f"    py  : {p_lines[idx][:200]}")
                            print(f"    rust: {r_lines[idx][:200]}")
                            break
                else:
                    print(f"  py={pv!r}")
                    print(f"  rust={rv!r}")
        return 1 if failed else 0
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()


if __name__ == "__main__":
    sys.exit(main())
