"""Проверка схемы и ведомости (стрелок, путей, светофоров)."""

from __future__ import annotations

import math
import re

from . import geometry as geo
from . import routes as routes_mod
from .catalog import ELEMENT_BY_TYPE, SIGNAL_ASPECTS

KIND_LABELS = {
    "main": "Главный путь",
    "station": "Станционный путь",
    "siding": "Соединительный путь",
    "access": "Подъездной путь",
    "deadend": "Тупик / вытяжной",
}

#: Подписи показаний — из каталога (единый источник, ИСИ РЖД)
ASPECT_LABELS = {o["value"]: o["label"] for o in SIGNAL_ASPECTS}

RAIL_TYPES = {"track", "switch", "crossing", "bumper"}

#: Типы, участвующие в проверке взаимных пересечений (крестовина пересекается законно)
CROSSING_CHECK_TYPES = {"track", "switch", "bumper"}


def _segment_cross(p1, p2, p3, p4):
    """Параметры точки пересечения двух отрезков (t, u) или None."""
    x1, y1 = p1
    x2, y2 = p2
    x3, y3 = p3
    x4, y4 = p4
    det = (x2 - x1) * (y4 - y3) - (y2 - y1) * (x4 - x3)
    if abs(det) < 1e-9:
        return None
    t = ((x3 - x1) * (y4 - y3) - (y3 - y1) * (x4 - x3)) / det
    u = ((x3 - x1) * (y2 - y1) - (y3 - y1) * (x2 - x1)) / det
    if -1e-9 <= t <= 1 + 1e-9 and -1e-9 <= u <= 1 + 1e-9:
        return (t, u, (x1 + t * (x2 - x1), y1 + t * (y2 - y1)))
    return None


def find_rail_crossings(elements):
    """Пересечения путей «внутри» отрезков — то есть без стрелки и крестовины."""
    segments = []
    for el in elements:
        if el.get("type") not in CROSSING_CHECK_TYPES:
            continue
        for line in geo.rail_lines(el):
            for a, b in zip(line, line[1:]):
                if math.dist(a, b) > 1e-6:
                    segments.append((el, a, b))

    found = []
    for i in range(len(segments)):
        for j in range(i + 1, len(segments)):
            el_a, a1, a2 = segments[i]
            el_b, b1, b2 = segments[j]
            if el_a["id"] == el_b["id"]:
                continue
            hit = _segment_cross(a1, a2, b1, b2)
            if not hit:
                continue
            t, u, point = hit
            eps = 1e-6
            if eps < t < 1 - eps and eps < u < 1 - eps:
                found.append((el_a, el_b, point))
    return found


def _natural_key(value):
    """Естественная сортировка строк с числами: 2 < 10."""
    parts = re.split(r"(\d+)", str(value or ""))
    return [int(p) if p.isdigit() else p.lower() for p in parts]


def _key(x, y):
    return (round(float(x), 3), round(float(y), 3))


def _point_segment_distance(px, py, ax, ay, bx, by):
    dx, dy = bx - ax, by - ay
    length_sq = dx * dx + dy * dy
    if length_sq <= 1e-12:
        return math.hypot(px - ax, py - ay)
    t = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / length_sq))
    return math.hypot(px - (ax + t * dx), py - (ay + t * dy))


def port_index(elements):
    """Карта: координата порта -> список (элемент, имя порта)."""
    index = {}
    for el in elements:
        if el.get("type") not in RAIL_TYPES:
            continue
        for port in geo.ports(el):
            index.setdefault(_key(port["x"], port["y"]), []).append((el, port["name"]))
    return index


def connected_ports(elements):
    """Координаты портов, которые стыкуются с другим элементом.

    Порт считается подключённым, если он совпадает с портом другого элемента
    или лежит на его рельсовой линии (стрелка, врезанная в середину пути).
    """
    index = port_index(elements)
    connected = set()
    for coord, items in index.items():
        if len({el["id"] for el, _ in items}) > 1:
            connected.add(coord)

    # Врезание в середину линии — только для схем разумного размера
    if len(elements) <= 600:
        lines = []
        for el in elements:
            if el.get("type") not in RAIL_TYPES:
                continue
            for line in geo.rail_lines(el):
                if len(line) >= 2:
                    lines.append((el["id"], line))
        for coord, items in index.items():
            if coord in connected:
                continue
            ids = {el["id"] for el, _ in items}
            for el_id, line in lines:
                if el_id in ids:
                    continue
                if any(_point_segment_distance(coord[0], coord[1], a[0], a[1], b[0], b[1])
                       < 0.05 for a, b in zip(line, line[1:])):
                    connected.add(coord)
                    break
    return connected


# --------------------------------------------------------------------------
# Проверка схемы
# --------------------------------------------------------------------------


def validate(scheme):
    """Возвращает список замечаний: {level, message, ids}."""
    elements = scheme.get("elements") or []
    issues = []

    if not elements:
        return [{"level": "info", "message": "Схема пуста — добавьте пути и стрелки.",
                 "ids": []}]

    switches = [e for e in elements if e["type"] == "switch"]
    tracks = [e for e in elements if e["type"] == "track"]
    signals = [e for e in elements if e["type"] == "signal"]

    # --- стрелочные переводы ---
    numbers = {}
    for el in switches:
        num = str(el.get("number") or "").strip()
        if not num:
            issues.append({"level": "warning",
                           "message": f"У стрелки в точке ({el['x']:g}; {el['y']:g}) "
                                      f"не указан номер.",
                           "ids": [el["id"]]})
        else:
            numbers.setdefault(num, []).append(el)
    for num, group in numbers.items():
        if len(group) > 1:
            issues.append({"level": "error",
                           "message": f"Номер стрелки «{num}» повторяется "
                                      f"({len(group)} раза).",
                           "ids": [e["id"] for e in group]})

    # --- номера путей ---
    labels = {}
    for el in tracks:
        label = str(el.get("label") or "").strip()
        if label:
            labels.setdefault(label, []).append(el)
    for label, group in labels.items():
        if len(group) > 1:
            issues.append({"level": "warning",
                           "message": f"Номер пути «{label}» указан у {len(group)} "
                                      f"отрезков — проверьте, что это один путь.",
                           "ids": [e["id"] for e in group]})
    unnamed_tracks = [e for e in tracks if not str(e.get("label") or "").strip()]
    if unnamed_tracks:
        issues.append({"level": "info",
                       "message": f"Без номера: {len(unnamed_tracks)} отрезков пути.",
                       "ids": [e["id"] for e in unnamed_tracks[:20]]})

    if not any(e.get("kind") == "main" for e in tracks):
        issues.append({"level": "warning",
                       "message": "На схеме нет ни одного главного пути.",
                       "ids": []})

    # --- связность путевого развития ---
    connected = connected_ports(elements)
    hanging = []
    for el in elements:
        if el["type"] not in RAIL_TYPES:
            continue
        for port in geo.ports(el):
            if _key(port["x"], port["y"]) not in connected:
                hanging.append((el, port["name"]))
    if hanging:
        by_element = {}
        for el, name in hanging:
            by_element.setdefault(el["id"], []).append(name)
        types = {e["id"]: e["type"] for e in elements}
        broken_switches = [eid for eid in by_element
                           if types.get(eid) == "switch"]
        if broken_switches:
            issues.append({
                "level": "warning",
                "message": f"У {len(broken_switches)} стрелок есть неподключённые концы — "
                           f"пути не сходятся в узлах.",
                "ids": broken_switches,
            })
        others = [eid for eid in by_element if eid not in broken_switches]
        free_ends = sum(len(by_element[eid]) for eid in others)
        if free_ends:
            issues.append({
                "level": "info",
                "message": f"Свободных (неподключённых) концов путей: {free_ends}. "
                           f"Это нормально для перегона и тупиков.",
                "ids": others[:30],
            })

    # --- пересечения путей без крестовины ---
    if len(elements) <= 400:
        crossings = find_rail_crossings(elements)
        if crossings:
            ids = []
            for el_a, el_b, _ in crossings:
                for el in (el_a, el_b):
                    if el["id"] not in ids:
                        ids.append(el["id"])
            issues.append({
                "level": "warning",
                "message": f"Пути пересекаются в {len(crossings)} месте без глухого "
                           f"пересечения — поставьте «Глухое пересечение» или разведите "
                           f"стрелки по горизонтали.",
                "ids": ids,
            })

    # --- светофоры ---
    liters = {}
    for el in signals:
        liter = str(el.get("label") or "").strip()
        if not liter:
            issues.append({"level": "warning",
                           "message": f"У светофора в точке ({el['x']:g}; {el['y']:g}) "
                                      f"не указан литер.",
                           "ids": [el["id"]]})
        else:
            liters.setdefault(liter, []).append(el)
    for liter, group in liters.items():
        if len(group) > 1:
            issues.append({"level": "error",
                           "message": f"Литер светофора «{liter}» повторяется "
                                      f"({len(group)} раза).",
                           "ids": [e["id"] for e in group]})

    if not signals:
        issues.append({"level": "info",
                       "message": "На схеме нет светофоров — расставьте входные, "
                                  "выходные и маневровые.",
                       "ids": []})

    # --- логическая модель: привязка светофоров и маршруты ---
    issues.extend(routes_mod.validate_routes(scheme))
    issues.extend(routes_mod.validate_sections(scheme))

    order = {"error": 0, "warning": 1, "info": 2}
    issues.sort(key=lambda i: order.get(i["level"], 3))
    return issues


# --------------------------------------------------------------------------
# Ведомости
# --------------------------------------------------------------------------


def switch_table(scheme):
    """Ведомость стрелочных переводов."""
    rows = []
    for el in scheme.get("elements") or []:
        if el["type"] != "switch":
            continue
        rows.append({
            "number": str(el.get("number") or "—"),
            "kind": {"ordinary": "Обыкновенный", "symmetric": "Симметричный",
                     "cross": "Перекрёстный"}.get(el.get("kind"), "Обыкновенный"),
            "mark": el.get("mark", ""),
            "hand": "Правая" if el.get("hand") == "right" else "Левая",
            "branch": "Вниз" if el.get("branch") == "down" else "Вверх",
            "x": el["x"],
            "y": el["y"],
        })
    rows.sort(key=lambda r: _natural_key(r["number"]))
    return rows


def track_table(scheme):
    """Ведомость путей с длиной в клетках и метрах."""
    scale = float((scheme.get("meta") or {}).get("scale", 5) or 5)
    rows = []
    for el in scheme.get("elements") or []:
        if el["type"] != "track":
            continue
        length = float(el.get("len", 0))
        rows.append({
            "label": str(el.get("label") or "—"),
            "kind": KIND_LABELS.get(el.get("kind"), "—"),
            "cells": round(length, 1),
            "meters": round(length * scale, 1),
            "x": el["x"],
            "y": el["y"],
        })
    rows.sort(key=lambda r: (r["y"], r["x"]))
    return rows


def signal_table(scheme):
    """Ведомость светофоров с логической привязкой к путям."""
    rows = []
    routes_by_signal = {}
    for route in scheme.get("routes") or []:
        routes_by_signal.setdefault(route.get("signal"), []).append(route)

    for el in scheme.get("elements") or []:
        if el["type"] != "signal":
            continue
        binding = routes_mod.resolve_signal_track(scheme.get("elements") or [], el)
        used = routes_by_signal.get(el["id"], [])
        rows.append({
            "id": el["id"],
            "label": str(el.get("label") or "—"),
            "purpose": str(el.get("purpose") or "выходной"),
            "kind": "Мачтовый" if el.get("kind") == "mast" else "Карликовый",
            "aspect": ASPECT_LABELS.get(el.get("aspect"), "—"),
            "face": "Влево" if el.get("face") == "left" else "Вправо",
            "track": binding["label"] or "—",
            "trackAuto": not binding["manual"],
            "routes": ", ".join(sorted((str(r.get("number") or "") for r in used),
                                       key=lambda s: (len(s), s))),
            "x": el["x"],
            "y": el["y"],
        })
    rows.sort(key=lambda r: (r["track"], r["x"]))
    return rows


def summary(scheme):
    """Сводка по схеме для верхней панели и отчёта."""
    elements = scheme.get("elements") or []
    by_type = {}
    for el in elements:
        by_type[el["type"]] = by_type.get(el["type"], 0) + 1

    scale = float((scheme.get("meta") or {}).get("scale", 5) or 5)
    main_tracks = [e for e in elements if e["type"] == "track" and e.get("kind") == "main"]
    station_tracks = [e for e in elements
                      if e["type"] == "track" and e.get("kind") == "station"]

    classes = {
        "glavnyh": len({e.get("label") or e["id"] for e in main_tracks}),
        "stationnyh": len({e.get("label") or e["id"] for e in station_tracks}),
    }

    issues = validate(scheme)
    return {
        "total": len(elements),
        "byType": by_type,
        "byTypeLabel": {ELEMENT_BY_TYPE[t]["label"]: n for t, n in by_type.items()
                        if t in ELEMENT_BY_TYPE},
        "switches": by_type.get("switch", 0),
        "signals": by_type.get("signal", 0),
        "mainTracks": classes["glavnyh"],
        "stationTracks": classes["stationnyh"],
        "totalCells": round(geo.total_length_units(elements), 1),
        "totalMeters": round(geo.total_length_units(elements) * scale, 1),
        "routes": len(scheme.get("routes") or []),
        "errors": sum(1 for i in issues if i["level"] == "error"),
        "warnings": sum(1 for i in issues if i["level"] == "warning"),
    }


def route_summary(scheme):
    """Сводка по маршрутам: поездные/маневровые, приём/отправление."""
    routes = scheme.get("routes") or []
    by_kind = {}
    by_type = {}
    for route in routes:
        by_kind[route.get("kind", "train")] = by_kind.get(route.get("kind", "train"), 0) + 1
        by_type[route.get("type", "receive")] = \
            by_type.get(route.get("type", "receive"), 0) + 1
    sections = routes_mod.build_sections(scheme)
    return {
        "total": len(routes),
        "train": by_kind.get("train", 0),
        "shunting": by_kind.get("shunting", 0),
        "byType": by_type,
        "hostilePairs": len(routes_mod.hostility_pairs(scheme)),
        "switchesInRoutes": len({item["id"] for route in routes
                                 for item in route.get("switches") or []}),
        "sections": len(sections),
        "sectionsInRoutes": len({key for route in routes
                                 for key in route.get("sections") or []}),
    }


def full_report(scheme):
    """Полный отчёт: сводка, замечания, ведомости и таблицы зависимости."""
    return {
        "meta": scheme.get("meta") or {},
        "summary": summary(scheme),
        "routeSummary": route_summary(scheme),
        "issues": validate(scheme),
        "switches": switch_table(scheme),
        "tracks": track_table(scheme),
        "signals": signal_table(scheme),
        "routes": routes_mod.route_table(scheme),
        "sections": routes_mod.section_table(scheme),
        "dependency": routes_mod.dependency_table(scheme),
        "dependencyTable": routes_mod.route_dependency_table(scheme),
        "sectionMatrix": routes_mod.route_section_matrix(scheme),
        "bindings": routes_mod.signal_binding_table(scheme),
        "hostility": routes_mod.hostility_pairs(scheme),
    }
