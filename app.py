"""Конструктор путевой схемы железнодорожной станции.

Веб-приложение на Flask: редактор схемы в браузере + серверный экспорт SVG,
проверка схемы и ведомости (стрелок, путей, светофоров).

Запуск:
    python app.py                 # http://127.0.0.1:5000
    python app.py --port 8000     # другой порт
"""

from __future__ import annotations

import argparse
import json
import os

from flask import (Flask, Response, abort, jsonify, redirect, render_template,
                   request, url_for)

from railway import arduino_bundle, arduino_gen, catalog as catalog_mod
from railway import db, model, render_svg, reports, routes, simuledu_tz
from railway import simulide_gen
from railway.model import blank_scheme, normalize_scheme
from railway.demo import mini_test_station

BASE_DIR = os.path.dirname(os.path.abspath(__file__))

app = Flask(__name__)
app.config.update(
    JSON_AS_ASCII=False,
    MAX_CONTENT_LENGTH=16 * 1024 * 1024,
    TEMPLATES_AUTO_RELOAD=True,
)
app.json.ensure_ascii = False


# --------------------------------------------------------------------------
# Страницы
# --------------------------------------------------------------------------


@app.route("/")
def index():
    """Открывает последнюю изменённую схему, иначе — список схем."""
    items = db.list_schemes()
    if len(items) == 1:
        return redirect(url_for("editor", scheme_id=items[0]["id"]))
    return redirect(url_for("schemes_page"))


@app.route("/schemes")
def schemes_page():
    return render_template("schemes.html", schemes=db.list_schemes(),
                           catalog=catalog_mod.catalog())


@app.route("/editor/<scheme_id>")
def editor(scheme_id):
    record = db.get_scheme(scheme_id)
    if not record:
        abort(404)
    return render_template("editor.html", record=record, schemes=db.list_schemes())


@app.route("/print/<scheme_id>")
def print_page(scheme_id):
    """Печатная форма, отрисованная на сервере (не зависит от браузера)."""
    record = db.get_scheme(scheme_id)
    if not record:
        abort(404)
    svg = render_svg.render_svg(record["scheme"], frame=True, padding=2.0)
    report = reports.full_report(record["scheme"])
    return render_template("print.html", record=record, svg=svg, report=report)


@app.route("/tables/<scheme_id>")
def tables_page(scheme_id):
    """Таблицы зависимости маршрутов, светофоров и стрелок (с редактированием)."""
    record = db.get_scheme(scheme_id)
    if not record:
        abort(404)
    report = reports.full_report(record["scheme"])
    return render_template("tables.html", record=record, report=report,
                           schemes=db.list_schemes())


# --------------------------------------------------------------------------
# API: каталог
# --------------------------------------------------------------------------


@app.get("/api/catalog")
def api_catalog():
    return jsonify(catalog_mod.catalog())


@app.get("/health")
def health():
    return jsonify({"status": "ok", "schemes": db.count_schemes()})


# --------------------------------------------------------------------------
# API: схемы
# --------------------------------------------------------------------------


@app.get("/api/schemes")
def api_list_schemes():
    return jsonify({"schemes": db.list_schemes()})


@app.post("/api/schemes")
def api_create_scheme():
    payload = request.get_json(silent=True) or {}
    scheme = payload.get("scheme") if isinstance(payload, dict) else None
    if scheme is None and payload:
        scheme = payload
    record = db.create_scheme(scheme if scheme else blank_scheme())
    return jsonify(record), 201


@app.post("/api/schemes/test")
def api_create_test_station():
    """Создаёт тестовую мини-станцию: 3 пути, 3 стрелки, 3 светофора."""
    record = db.create_scheme(mini_test_station())
    return jsonify(record), 201


@app.get("/api/schemes/<scheme_id>")
def api_get_scheme(scheme_id):
    record = db.get_scheme(scheme_id)
    if not record:
        return jsonify({"error": "Схема не найдена"}), 404
    return jsonify(record)


@app.put("/api/schemes/<scheme_id>")
def api_update_scheme(scheme_id):
    payload = request.get_json(silent=True)
    if payload is None:
        return jsonify({"error": "Ожидается JSON"}), 400
    scheme = payload.get("scheme") if isinstance(payload, dict) and "scheme" in payload \
        else payload
    record = db.update_scheme(scheme_id, scheme)
    if not record:
        return jsonify({"error": "Схема не найдена"}), 404
    return jsonify(record)


@app.delete("/api/schemes/<scheme_id>")
def api_delete_scheme(scheme_id):
    if not db.delete_scheme(scheme_id):
        return jsonify({"error": "Схема не найдена"}), 404
    return jsonify({"deleted": scheme_id})


@app.post("/api/schemes/<scheme_id>/duplicate")
def api_duplicate_scheme(scheme_id):
    record = db.duplicate_scheme(scheme_id)
    if not record:
        return jsonify({"error": "Схема не найдена"}), 404
    return jsonify(record), 201


# --------------------------------------------------------------------------
# API: анализ и экспорт
# --------------------------------------------------------------------------


def _current_scheme(scheme_id):
    record = db.get_scheme(scheme_id)
    if not record:
        abort(404)
    return record


@app.post("/api/validate")
def api_validate_payload():
    """Проверка схемы, присланной из редактора (без сохранения)."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    return jsonify({"issues": reports.validate(scheme),
                    "summary": reports.summary(scheme)})


@app.post("/api/report")
def api_report_payload():
    """Ведомости по схеме, присланной из редактора (без сохранения)."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    return jsonify(reports.full_report(scheme))


@app.post("/api/routes/build")
def api_build_routes():
    """Собирает маршруты по геометрии схемы, присланной из редактора."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    keep_manual = bool(payload.get("keepManual", True))
    built, stats = routes.build_routes(scheme, keep_manual=keep_manual)
    scheme["routes"] = built
    sections = routes.build_sections(scheme)
    scheme["routes"] = routes.recompute_hostility(scheme["routes"])
    return jsonify({
        "routes": scheme["routes"],
        "sections": sections,
        "stats": stats,
        "summary": reports.route_summary(scheme),
        "issues": routes.validate_routes(scheme) + routes.validate_sections(scheme),
        "bindings": routes.signal_binding_table(scheme),
    })


@app.post("/api/routes/refresh")
def api_refresh_routes():
    """Пересчитывает враждебность уже заданных маршрутов."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    scheme["routes"] = routes.recompute_hostility(scheme.get("routes") or [])
    return jsonify({
        "routes": scheme["routes"],
        "hostility": routes.hostility_pairs(scheme),
        "summary": reports.route_summary(scheme),
    })


@app.post("/api/sections")
def api_sections():
    """Разбивает пути схемы на участки (рельсовые цепи)."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    sections = routes.build_sections(scheme)
    return jsonify({
        "sections": sections,
        "table": routes.section_table(scheme),
        "matrix": routes.route_section_matrix(scheme),
        "issues": routes.validate_sections(scheme),
    })


@app.post("/api/routes/from-sections")
def api_route_from_sections():
    """Строит маршрут по заданной цепочке участков."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    keys = [str(item) for item in (payload.get("sections") or [])][:model.MAX_SECTIONS]
    signal_id = str(payload.get("signal") or "")
    route, error = routes.build_route_from_sections(scheme, keys, signal_id)
    if error:
        return jsonify({"error": error}), 422
    route["id"] = str(payload.get("routeId") or route["id"])
    return jsonify({"route": route})


@app.get("/api/schemes/<scheme_id>/report")
def api_report(scheme_id):
    record = _current_scheme(scheme_id)
    return jsonify(reports.full_report(record["scheme"]))


@app.get("/api/schemes/<scheme_id>/export.json")
def api_export_json(scheme_id):
    record = _current_scheme(scheme_id)
    body = json.dumps(record["scheme"], ensure_ascii=False, indent=2)
    title = record["scheme"]["meta"].get("title") or "scheme"
    return Response(
        body,
        mimetype="application/json; charset=utf-8",
        headers={"Content-Disposition": _attachment(title, "json")},
    )


@app.get("/api/schemes/<scheme_id>/export.svg")
def api_export_svg(scheme_id):
    record = _current_scheme(scheme_id)
    options = {
        "grid": request.args.get("grid") in ("1", "true", "yes"),
        "frame": request.args.get("frame") in ("1", "true", "yes"),
        "padding": float(request.args.get("padding", 1.5)),
        "zoom": float(request.args.get("zoom", 1.0)),
    }
    svg = render_svg.render_svg(record["scheme"], **options)
    title = record["scheme"]["meta"].get("title") or "scheme"
    if request.args.get("download") in ("1", "true", "yes"):
        return Response(
            svg,
            mimetype="image/svg+xml; charset=utf-8",
            headers={"Content-Disposition": _attachment(title, "svg")},
        )
    return Response(svg, mimetype="image/svg+xml; charset=utf-8")


@app.get("/api/export/all")
def api_export_all():
    """Резервная выгрузка всех схем одним JSON-файлом."""
    bundle = []
    for item in db.list_schemes():
        record = db.get_scheme(item["id"])
        if record:
            bundle.append({"id": record["id"],
                           "created_at": record["created_at"],
                           "updated_at": record["updated_at"],
                           "scheme": record["scheme"]})
    body = json.dumps({"exported_at": db.now(), "count": len(bundle),
                       "schemes": bundle}, ensure_ascii=False, indent=2)
    stamp = db.now()[:10]
    return Response(
        body,
        mimetype="application/json; charset=utf-8",
        headers={"Content-Disposition": _attachment(f"shemy-stanciy-{stamp}", "json")},
    )


@app.get("/api/schemes/<scheme_id>/arduino.ino")
def api_export_arduino(scheme_id):
    """Arduino-скетч станции по сохранённой схеме (совместим с stationLib)."""
    record = _current_scheme(scheme_id)
    sw_mode = request.args.get("sw_mode", "toggle")
    signal_mode = request.args.get("signal_mode", "auto")
    board = request.args.get("board", "auto")
    servo_mode = request.args.get("servo_mode", "auto")
    try:
        boards = int(request.args.get("boards", "1"))
        if boards > 1:
            raise arduino_gen.ArduinoGenError(
                "Для нескольких плат скачайте ZIP-архив (/arduino.zip?boards=%d)" % boards)
        code = arduino_gen.build_sketch(
            record["scheme"], sw_mode=sw_mode, signal_mode=signal_mode,
            board=board, servo_mode=servo_mode)
    except (arduino_gen.ArduinoGenError, ValueError) as error:
        return jsonify({"error": str(error)}), 422
    title = record["scheme"]["meta"].get("title") or "station"
    if request.args.get("download") in ("1", "true", "yes"):
        return Response(
            code,
            mimetype="text/plain; charset=utf-8",
            headers={"Content-Disposition": _attachment(title, "ino")},
        )
    return Response(code, mimetype="text/plain; charset=utf-8")


@app.get("/api/schemes/<scheme_id>/arduino.zip")
def api_export_arduino_zip(scheme_id):
    """ZIP-комплект: скетч станции + библиотеки Arduino по сохранённой схеме."""
    record = _current_scheme(scheme_id)
    sw_mode = request.args.get("sw_mode", "toggle")
    signal_mode = request.args.get("signal_mode", "auto")
    board = request.args.get("board", "auto")
    servo_mode = request.args.get("servo_mode", "auto")
    boards = request.args.get("boards", "1")
    try:
        bundle = arduino_bundle.build_bundle(
            record["scheme"], sw_mode=sw_mode, signal_mode=signal_mode,
            board=board, servo_mode=servo_mode, boards=boards)
    except (arduino_gen.ArduinoGenError, FileNotFoundError) as error:
        return jsonify({"error": str(error)}), 422
    title = record["scheme"]["meta"].get("title") or "station"
    return Response(
        bundle["bytes"],
        mimetype="application/zip",
        headers={"Content-Disposition": _attachment(title + "-arduino", "zip")},
    )


@app.post("/api/arduino.zip")
def api_arduino_zip_payload():
    """ZIP-комплект: скетч станции + библиотеки по схеме из редактора."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    sw_mode = payload.get("sw_mode") or request.args.get("sw_mode", "toggle")
    sw_pin = payload.get("sw_pin") or request.args.get("sw_pin")
    signal_mode = (payload.get("signal_mode")
                   or request.args.get("signal_mode", "auto"))
    board = payload.get("board") or request.args.get("board", "auto")
    servo_mode = payload.get("servo_mode") or request.args.get("servo_mode", "auto")
    boards = payload.get("boards") or request.args.get("boards", 1)
    try:
        bundle = arduino_bundle.build_bundle(
            scheme, sw_mode=sw_mode, sw_pin=sw_pin, signal_mode=signal_mode,
            board=board, servo_mode=servo_mode, boards=boards)
    except (arduino_gen.ArduinoGenError, FileNotFoundError) as error:
        return jsonify({"error": str(error)}), 422
    title = scheme["meta"].get("title") or "station"
    return Response(
        bundle["bytes"],
        mimetype="application/zip",
        headers={"Content-Disposition": _attachment(title + "-arduino", "zip")},
    )


@app.post("/api/arduino")
def api_arduino_payload():
    """Скетч по схеме из редактора (без сохранения)."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    sw_mode = payload.get("sw_mode") or request.args.get("sw_mode", "toggle")
    sw_pin = payload.get("sw_pin") or request.args.get("sw_pin")
    signal_mode = (payload.get("signal_mode")
                   or request.args.get("signal_mode", "auto"))
    board = payload.get("board") or request.args.get("board", "auto")
    servo_mode = payload.get("servo_mode") or request.args.get("servo_mode", "auto")
    boards = payload.get("boards") or request.args.get("boards", 1)
    try:
        result = arduino_gen.generate(
            scheme, sw_mode=sw_mode, sw_pin=sw_pin, signal_mode=signal_mode,
            board=board, servo_mode=servo_mode, boards=boards)
    except arduino_gen.ArduinoGenError as error:
        return jsonify({"error": str(error)}), 422
    return jsonify(result)


@app.get("/api/schemes/<scheme_id>/simuledu-tz")
def api_simuledu_tz(scheme_id):
    """ТЗ примитивных устройств для агента SimulEDU по схеме."""
    record = _current_scheme(scheme_id)
    sw_mode = request.args.get("sw_mode", "toggle")
    try:
        result = simuledu_tz.generate(record["scheme"], sw_mode=sw_mode)
    except simuledu_tz.SimulEduTzError as error:
        return jsonify({"error": str(error)}), 422
    title = record["scheme"]["meta"].get("title") or "station"
    if request.args.get("download") in ("1", "true", "yes"):
        return Response(
            json.dumps(result["tz"], ensure_ascii=False, indent=2),
            mimetype="application/json; charset=utf-8",
            headers={"Content-Disposition": _attachment(
                "tz-simuledu-" + title, "json")},
        )
    if request.args.get("format") == "text":
        return Response(result["text"], mimetype="text/plain; charset=utf-8")
    return jsonify(result)


@app.post("/api/simuledu-tz")
def api_simuledu_tz_payload():
    """ТЗ примитивных устройств по схеме из редактора (без сохранения)."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    sw_mode = payload.get("sw_mode") or request.args.get("sw_mode", "toggle")
    try:
        result = simuledu_tz.generate(scheme, sw_mode=sw_mode)
    except simuledu_tz.SimulEduTzError as error:
        return jsonify({"error": str(error)}), 422
    if payload.get("format") == "text":
        return Response(result["text"], mimetype="text/plain; charset=utf-8")
    return jsonify(result)


@app.get("/api/schemes/<scheme_id>/simulide.sim1")
def api_export_simulide(scheme_id):
    """Схема SimulIDE (.sim1) по сохранённой схеме станции."""
    record = _current_scheme(scheme_id)
    sw_mode = request.args.get("sw_mode", "toggle")
    sw_pin = request.args.get("sw_pin")
    signal_mode = request.args.get("signal_mode", "auto")
    try:
        result = simulide_gen.generate(record["scheme"], sw_mode=sw_mode,
                                       sw_pin=sw_pin,
                                       signal_mode=signal_mode)
    except simulide_gen.SimulideGenError as error:
        return jsonify({"error": str(error)}), 422
    title = record["scheme"]["meta"].get("title") or "station"
    if request.args.get("download") in ("1", "true", "yes"):
        return Response(
            result["sim1"],
            mimetype="text/plain; charset=utf-8",
            headers={"Content-Disposition": _attachment(title, "sim1")},
        )
    return Response(result["sim1"], mimetype="text/plain; charset=utf-8")


@app.post("/api/simulide.sim1")
def api_simulide_sim1_payload():
    """Схема SimulIDE (.sim1) по схеме из редактора (без сохранения)."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    sw_mode = payload.get("sw_mode") or request.args.get("sw_mode", "toggle")
    sw_pin = payload.get("sw_pin") or request.args.get("sw_pin")
    signal_mode = (payload.get("signal_mode")
                   or request.args.get("signal_mode", "auto"))
    try:
        result = simulide_gen.generate(scheme, sw_mode=sw_mode,
                                       sw_pin=sw_pin,
                                       signal_mode=signal_mode)
    except simulide_gen.SimulideGenError as error:
        return jsonify({"error": str(error)}), 422
    return Response(result["sim1"], mimetype="text/plain; charset=utf-8")


@app.post("/api/simulide")
def api_simulide_payload():
    """Схема SimulIDE (.sim1) и метаданные по схеме из редактора."""
    payload = request.get_json(silent=True) or {}
    scheme = normalize_scheme(payload.get("scheme") or payload)
    sw_mode = payload.get("sw_mode") or request.args.get("sw_mode", "toggle")
    sw_pin = payload.get("sw_pin") or request.args.get("sw_pin")
    signal_mode = (payload.get("signal_mode")
                   or request.args.get("signal_mode", "auto"))
    try:
        result = simulide_gen.generate(scheme, sw_mode=sw_mode,
                                       sw_pin=sw_pin,
                                       signal_mode=signal_mode)
    except simulide_gen.SimulideGenError as error:
        return jsonify({"error": str(error)}), 422
    return jsonify(result)


def _safe_name(value):
    """ASCII-имя файла (транслитерация кириллицы) без запрещённых символов."""
    table = {
        "а": "a", "б": "b", "в": "v", "г": "g", "д": "d", "е": "e", "ё": "e",
        "ж": "zh", "з": "z", "и": "i", "й": "y", "к": "k", "л": "l", "м": "m",
        "н": "n", "о": "o", "п": "p", "р": "r", "с": "s", "т": "t", "у": "u",
        "ф": "f", "х": "h", "ц": "c", "ч": "ch", "ш": "sh", "щ": "sch", "ъ": "",
        "ы": "y", "ь": "", "э": "e", "ю": "yu", "я": "ya",
    }
    out = []
    for ch in str(value):
        low = ch.lower()
        if low in table:
            out.append(table[low])
        elif ch.isascii() and (ch.isalnum() or ch in " -_()"):
            out.append(ch)
        else:
            out.append("_")
    cleaned = "".join(out).strip().replace(" ", "_")
    cleaned = "".join(ch for ch in cleaned if ch not in '\\/:*?"<>|')
    return (cleaned or "scheme")[:80]


def _attachment(name, extension):
    """Заголовок Content-Disposition с поддержкой кириллицы (RFC 5987)."""
    from urllib.parse import quote

    ascii_name = f"{_safe_name(name)}.{extension}"
    utf8_name = quote(f"{name}.{extension}", safe="")
    return (f'attachment; filename="{ascii_name}"; '
            f"filename*=UTF-8''{utf8_name}")


# --------------------------------------------------------------------------
# Ошибки
# --------------------------------------------------------------------------


@app.errorhandler(404)
def not_found(error):
    if request.path.startswith("/api/"):
        return jsonify({"error": "Не найдено"}), 404
    return render_template("error.html", code=404,
                           message="Страница или схема не найдена"), 404


@app.errorhandler(413)
def too_large(error):
    return jsonify({"error": "Схема слишком большая"}), 413


@app.errorhandler(500)
def server_error(error):
    if request.path.startswith("/api/"):
        return jsonify({"error": "Внутренняя ошибка сервера"}), 500
    return render_template("error.html", code=500,
                           message="Внутренняя ошибка сервера"), 500


def main():
    parser = argparse.ArgumentParser(description="Конструктор путевых схем станции")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=5000)
    parser.add_argument("--debug", action="store_true")
    parser.add_argument("--no-seed", action="store_true",
                        help="не создавать демонстрационную схему")
    args = parser.parse_args()

    if not args.no_seed:
        db.seed_if_empty()
    else:
        db.init_db()

    print(f"Конструктор путевых схем: http://{args.host}:{args.port}/")
    app.run(host=args.host, port=args.port, debug=args.debug, threaded=True)


if __name__ == "__main__":
    main()
