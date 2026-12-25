"""Логическая модель станции: привязка светофоров к путям и маршруты.

Модуль решает три задачи:

1. **Привязка светофора к пути** — по геометрии определяется, на каком пути
   стоит светофор (или берётся значение, указанное вручную).
2. **Трассировка маршрутов** — от каждого светофора в направлении, которое он
   разрешает, по графу путевого развития ищется путь до следующего светофора
   того же направления (или до границы станции). По пути собираются стрелки
   с их положением («+» по прямому, «−» по отклонению).
3. **Враждебность маршрутов** и таблица зависимости стрелок.

Граф строится по портам элементов: пути разрезаются в местах врезки стрелок,
поэтому трассировка корректно работает и при «наложенной» геометрии.
"""

from __future__ import annotations

import math
import re

from . import geometry as geo
from .catalog import ELEMENT_BY_TYPE
from .model import new_id

RAIL_TYPES = {"track", "switch", "crossing", "bumper"}

ON_LINE_TOL = 0.06          # допуск «точка лежит на линии», клеток
ATTACH_TOL = 0.35           # допуск привязки изостыка/светофора к пути
MAX_PATHS_PER_SIGNAL = 64   # ограничение перебора вариантов
MAX_EDGES_PER_PATH = 80
MAX_ROUTES = 400
MAX_SECTIONS = 500

#: Элементы, которые разрезают путь на участки
SECTION_SPLIT_TYPES = ("insulation", "signal")

#: Светофоры, которые сами маршрут не открывают (типы по п. 6 ИСИ:
#: повторительный, заградительный, предупредительный, прикрытия,
#: локомотивный, въездной/выездной, технологический, горочный)
NO_ROUTE_PURPOSES = {
    "повторительный", "заградительный", "предупредительный", "прикрытия",
    "локомотивный", "въездной", "технологический", "горочный",
}

#: Назначение светофора -> (категория маршрута, вид маршрута)
ROUTE_BY_PURPOSE = {
    "входной": ("train", "receive"),
    "выходной": ("train", "departure"),
    "маршрутный": ("train", "through"),
    "проходной": ("train", "through"),
    "маневровый": ("shunting", "shunting"),
    "горочный": ("shunting", "hump"),
    "поездной": ("train", "receive"),
}


def _key(point):
    return (round(float(point[0]), 2), round(float(point[1]), 2))


def _prop(el, name, default=None):
    return geo.prop(el, name, default)


# --------------------------------------------------------------------------
# Граф путевого развития
# --------------------------------------------------------------------------


def legs(element):
    """Внутренние связи портов элемента: [(порт_1, порт_2), ...]."""
    t = element.get("type")
    if t == "track":
        return [("a", "b")]
    if t == "switch":
        return [("point", "straight"), ("point", "branch")]
    if t == "crossing":
        return [("a1", "a2"), ("b1", "b2")]
    return []


def _leg_shape(element, port_a, port_b):
    """Полилиния ноги элемента в клетках."""
    if element.get("type") == "switch" and port_b == "branch":
        return geo.branch_points(element)
    coords = {p["name"]: (p["x"], p["y"]) for p in geo.ports(element)}
    if port_a not in coords or port_b not in coords:
        return []
    return [coords[port_a], coords[port_b]]


def _cumulative(points):
    out = [0.0]
    for a, b in zip(points, points[1:]):
        out.append(out[-1] + math.dist(a, b))
    return out


def _project(points, cumulative, point):
    """Ближайшая точка полилинии: (длина_вдоль, расстояние)."""
    best = (0.0, float("inf"))
    for i in range(len(points) - 1):
        a, b = points[i], points[i + 1]
        dx, dy = b[0] - a[0], b[1] - a[1]
        length_sq = dx * dx + dy * dy
        t = 0.0 if length_sq <= 1e-12 else \
            ((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / length_sq
        t = max(0.0, min(1.0, t))
        q = (a[0] + t * dx, a[1] + t * dy)
        d = math.hypot(point[0] - q[0], point[1] - q[1])
        if d < best[1]:
            best = (cumulative[i] + t * math.sqrt(length_sq), d)
    return best


def _slice(points, cumulative, start, end):
    """Часть полилинии между длинами start и end."""
    out = []
    for i in range(len(points) - 1):
        a, b = points[i], points[i + 1]
        segment = cumulative[i + 1] - cumulative[i]
        if segment <= 1e-9:
            continue
        ta = (start - cumulative[i]) / segment
        tb = (end - cumulative[i]) / segment
        if tb <= 0.0 or ta >= 1.0:
            continue
        ta = max(0.0, ta)
        tb = min(1.0, tb)
        pa = (a[0] + ta * (b[0] - a[0]), a[1] + ta * (b[1] - a[1]))
        pb = (a[0] + tb * (b[0] - a[0]), a[1] + tb * (b[1] - a[1]))
        for candidate in (pa, pb):
            if not out or math.dist(out[-1], candidate) > 1e-9:
                out.append(candidate)
    return out


def build_graph(elements, split_points=None):
    """Граф путей: рёбра (участки между узлами) и смежность по узлам.

    ``split_points`` — дополнительные точки разреза (изостыки, светофоры):
    они тоже становятся узлами, но с более широким допуском.
    """
    rail = [el for el in elements if el.get("type") in RAIL_TYPES]
    port_points = []
    for el in rail:
        for port in geo.ports(el):
            port_points.append((port["x"], port["y"]))
    extra_points = list(split_points or [])

    edges = []
    for el in rail:
        for index, (port_a, port_b) in enumerate(legs(el)):
            shape = _leg_shape(el, port_a, port_b)
            if len(shape) < 2:
                continue
            cumulative = _cumulative(shape)
            total = cumulative[-1]
            if total <= 1e-9:
                continue

            # точки врезки: порты других элементов, лежащие внутри ноги
            cuts = set()
            for point in port_points:
                along, distance = _project(shape, cumulative, point)
                if distance < 0.02 and 0.05 < along < total - 0.05:
                    cuts.add(round(along, 3))
            # изостыки и светофоры разрезают путь на участки
            for point in extra_points:
                along, distance = _project(shape, cumulative, point)
                if distance < ATTACH_TOL and 0.05 < along < total - 0.05:
                    cuts.add(round(along, 3))
            bounds = [0.0] + sorted(cuts) + [total]

            for i in range(len(bounds) - 1):
                piece = _slice(shape, cumulative, bounds[i], bounds[i + 1])
                if len(piece) < 2:
                    continue
                edges.append({
                    "id": len(edges),
                    "element": el["id"],
                    "type": el["type"],
                    "leg": index,
                    "branch_leg": bool(el["type"] == "switch" and index == 1),
                    "pts": [(round(p[0], 3), round(p[1], 3)) for p in piece],
                    "a": _key(piece[0]),
                    "b": _key(piece[-1]),
                    "length": round(sum(math.dist(x, y)
                                        for x, y in zip(piece, piece[1:])), 3),
                })

    # Склейка геометрически совпадающих рёбер: прямой участок стрелки и путь,
    # в который она врезана, — это одна и та же рельсовая нить.
    kinds = {el["id"]: el.get("type") for el in rail}
    merged = {}
    unique = []
    for edge in edges:
        key = (tuple(sorted((edge["a"], edge["b"]))), round(edge["length"], 2),
               edge["pts"][len(edge["pts"]) // 2], edge["branch_leg"])
        if key in merged:
            merged[key]["elements"].append(edge["element"])
            continue
        edge["elements"] = [edge["element"]]
        merged[key] = edge
        unique.append(edge)
    for edge in unique:
        track_id = next((eid for eid in edge["elements"]
                         if kinds.get(eid) == "track"), None)
        edge["element"] = track_id or edge["elements"][0]
        edge["type"] = kinds.get(edge["element"], edge["type"])

    adjacency = {}
    for edge in unique:
        adjacency.setdefault(edge["a"], []).append(edge["id"])
        adjacency.setdefault(edge["b"], []).append(edge["id"])

    return unique, adjacency


# --------------------------------------------------------------------------
# Привязка светофора к пути
# --------------------------------------------------------------------------


def resolve_signal_track(elements, signal):
    """Определяет путь, к которому логически относится светофор.

    Возвращает ``{"label", "elementId", "manual", "distance"}``. Если у
    светофора заполнено свойство ``track`` — оно имеет приоритет.
    """
    point = (float(signal["x"]), float(signal["y"]))
    manual = str(_prop(signal, "track", "") or "").strip()
    best = None
    for el in elements:
        if el.get("type") != "track":
            continue
        distance = float("inf")
        for line in geo.rail_lines(el):
            if len(line) < 2:
                continue
            along, d = _project(line, _cumulative(line), point)
            distance = min(distance, d)
        if best is None or distance < best[0]:
            best = (distance, el)

    if manual:
        return {"label": manual, "elementId": best[1]["id"] if best else "",
                "manual": True, "distance": round(best[0], 3) if best else None,
                "autoLabel": _track_label(best[1]) if best else ""}
    if best:
        return {"label": _track_label(best[1]), "elementId": best[1]["id"],
                "manual": False, "distance": round(best[0], 3),
                "autoLabel": _track_label(best[1])}
    return {"label": "", "elementId": "", "manual": False, "distance": None,
            "autoLabel": ""}


def _track_label(element):
    if not element:
        return ""
    label = str(_prop(element, "label", "") or "").strip()
    return label or "без номера"


def track_at(elements, point, tolerance=0.35):
    """Путь (элемент ``track``), на котором лежит точка."""
    best = None
    for el in elements:
        if el.get("type") != "track":
            continue
        for line in geo.rail_lines(el):
            if len(line) < 2:
                continue
            _, distance = _project(line, _cumulative(line), point)
            if distance <= tolerance and (best is None or distance < best[0]):
                best = (distance, el)
    return best[1] if best else None


def signal_binding_table(scheme):
    """Таблица «светофор — путь — назначение»."""
    elements = scheme.get("elements") or []
    routes = scheme.get("routes") or []
    rows = []
    for el in elements:
        if el.get("type") != "signal":
            continue
        binding = resolve_signal_track(elements, el)
        used = [r for r in routes if r.get("signal") == el["id"]]
        rows.append({
            "id": el["id"],
            "label": str(_prop(el, "label", "") or "—"),
            "purpose": _prop(el, "purpose", "выходной"),
            "track": binding["label"] or "—",
            "trackManual": binding["manual"],
            "trackDistance": binding["distance"],
            "face": "вправо" if _prop(el, "face", "left") == "right" else "влево",
            "kind": "Мачтовый" if _prop(el, "kind", "mast") == "mast" else "Карликовый",
            "aspect": _prop(el, "aspect", "green"),
            "x": el["x"],
            "y": el["y"],
            "routes": [str(r.get("number") or "") for r in used],
            "routeCount": len(used),
        })
    rows.sort(key=lambda r: (r["track"], r["x"]))
    return rows


# --------------------------------------------------------------------------
# Трассировка маршрутов
# --------------------------------------------------------------------------


def _edge_from_node(edge, node_key):
    """Путь по ребру, начиная от узла node_key: (точки, ключ выхода)."""
    if edge["a"] == node_key:
        return list(edge["pts"]), edge["b"]
    return list(reversed(edge["pts"])), edge["a"]


def _normalize(vector):
    length = math.hypot(vector[0], vector[1])
    if length <= 1e-9:
        return (1.0, 0.0)
    return (vector[0] / length, vector[1] / length)


def _trace_paths(signal, edges, adjacency, by_id):
    """Все варианты пути от светофора в разрешённом им направлении."""
    face = _prop(signal, "face", "left")
    travel = (1.0, 0.0) if face == "right" else (-1.0, 0.0)
    point = (float(signal["x"]), float(signal["y"]))

    starts = []
    for edge in edges:
        cumulative = _cumulative(edge["pts"])
        along, distance = _project(edge["pts"], cumulative, point)
        if distance < ON_LINE_TOL:
            starts.append((distance, along, edge["id"]))
    if not starts:
        return []
    starts.sort(key=lambda item: (item[0], item[1]))

    results = []
    best_distance = starts[0][0]

    for distance, start_along, edge_id in starts:
        if distance > best_distance + 0.02:
            break
        edge = by_id[edge_id]
        cumulative = _cumulative(edge["pts"])
        total = cumulative[-1]
        forward = (edge["b"][0] - edge["a"][0]) * travel[0] \
            + (edge["b"][1] - edge["a"][1]) * travel[1] > 0
        pts = list(edge["pts"]) if forward else list(reversed(edge["pts"]))
        along = start_along if forward else total - start_along
        head = _slice(pts, _cumulative(pts), along, total)
        if len(head) < 2:
            continue
        head_direction = _normalize((head[-1][0] - head[0][0],
                                     head[-1][1] - head[0][1]))
        if head_direction[0] * travel[0] + head_direction[1] * travel[1] < 0.05:
            continue                      # ребро уходит против направления светофора
        exit_key = edge["b"] if forward else edge["a"]

        def walk(node_key, direction, visited, parts, depth):
            if len(results) >= MAX_PATHS_PER_SIGNAL:
                return
            if depth > MAX_EDGES_PER_PATH:
                results.append({"parts": parts})
                return
            candidates = []
            for candidate_id in adjacency.get(node_key, []):
                if candidate_id in visited:
                    continue
                candidate = by_id[candidate_id]
                other = candidate["b"] if candidate["a"] == node_key else candidate["a"]
                step = (other[0] - node_key[0], other[1] - node_key[1])
                step_len = math.hypot(step[0], step[1])
                if step_len <= 1e-9:
                    continue
                if (step[0] * direction[0] + step[1] * direction[1]) / step_len < 0.05:
                    continue
                candidates.append(candidate_id)

            if not candidates:
                results.append({"parts": parts})
                return

            for candidate_id in candidates:
                candidate = by_id[candidate_id]
                piece, next_key = _edge_from_node(candidate, node_key)
                if len(piece) < 2:
                    continue
                new_direction = _normalize((piece[-1][0] - piece[-2][0],
                                            piece[-1][1] - piece[-2][1]))
                walk(next_key, new_direction, visited | {candidate_id},
                     parts + [{"edge": candidate_id, "pts": piece}], depth + 1)
                if len(results) >= MAX_PATHS_PER_SIGNAL:
                    return

        walk(exit_key, _normalize((head[-1][0] - head[-2][0],
                                   head[-1][1] - head[-2][1])),
             {edge_id}, [{"edge": edge_id, "pts": head}], 1)

    return results


def _parts_path(parts):
    """Склейка точек частей трассы в одну ломаную."""
    points = []
    for part in parts:
        for point in part["pts"]:
            if points and math.dist(points[-1], point) < 1e-9:
                continue
            points.append(point)
    return points


def _truncate_parts(parts, limit):
    """Обрезает трассу по длине, сохраняя соответствие «точка — ребро»."""
    if limit is None:
        return parts
    out = []
    covered = 0.0
    for part in parts:
        lengths = [math.dist(a, b) for a, b in zip(part["pts"], part["pts"][1:])]
        total = sum(lengths)
        if covered + total <= limit + 1e-9:
            out.append(part)
            covered += total
            continue
        need = limit - covered
        if need > 1e-6:
            cumulative = _cumulative(part["pts"])
            cut = _slice(part["pts"], cumulative, 0.0, need)
            if len(cut) >= 2:
                out.append({"edge": part["edge"], "pts": cut})
        break
    return out or parts


def _boundary_signal(signal, face, path, signals):
    """Первый светофор того же направления на пути — граница маршрута."""
    if len(path) < 2:
        return None, None
    cumulative = _cumulative(path)
    best = None
    for other in signals:
        if other["id"] == signal["id"]:
            continue
        if _prop(other, "face", "left") != face:
            continue
        along, distance = _project(path, cumulative, (other["x"], other["y"]))
        if distance > 0.25 or along < 0.4:
            continue
        if best is None or along < best[0]:
            best = (along, other)
    if not best:
        return None, None
    return best[1], best[0]


def _truncate(path, limit):
    if limit is None:
        return path
    cumulative = _cumulative(path)
    if limit >= cumulative[-1] - 1e-9:
        return path
    cut = _slice(path, cumulative, 0.0, limit)
    return cut if len(cut) >= 2 else path


def _switches_of_path(path, chain, by_id, elements):
    """Стрелки, через которые проходит путь, и их положение.

    Стрелка считается использованной, если трасса проходит через её точку
    (остряки). Положение «−» — если пройдена именно отклонённая ветвь
    (по составу рёбер), иначе «+» (по прямому).
    """
    points = [_key(p) for p in path]
    branch_legs = set()
    for edge_id in chain or []:
        edge = by_id.get(edge_id)
        if edge and edge.get("branch_leg"):
            branch_legs.add(edge["element"])

    used = []
    for el in elements:
        if el.get("type") != "switch":
            continue
        point = _key((el["x"], el["y"]))
        touched = point in points
        if not touched and el["id"] not in branch_legs:
            continue
        used.append({
            "id": el["id"],
            "pos": "minus" if el["id"] in branch_legs else "plus",
            "at": points.index(point) if touched else len(points),
            "number": str(_prop(el, "number", "") or ""),
        })
    used.sort(key=lambda item: item["at"])
    for item in used:
        item.pop("at", None)
    return used


def _has_loop(chain, by_id):
    """Трасса не должна возвращаться на уже пройденный элемент."""
    seen = []
    for edge_id in chain or []:
        element = by_id[edge_id]["element"]
        if seen and seen[-1] == element:
            continue
        if element in seen:
            return True
        seen.append(element)
    return False


def _make_route(signal, trace, elements, signals, by_id, sections=None):
    return _assemble_route(signal, trace["parts"], elements, signals, by_id,
                           sections=sections)


def _assemble_route(signal, parts, elements, signals, by_id, sections=None):
    """Собирает маршрут из готовой цепочки частей трассы."""
    face = _prop(signal, "face", "left")
    full_path = _parts_path(parts)
    boundary, limit = _boundary_signal(signal, face, full_path, signals)
    parts = _truncate_parts(parts, limit)
    path = _parts_path(parts)
    chain = [part["edge"] for part in parts]
    switches = _switches_of_path(path, chain, by_id, elements)

    purpose = str(_prop(signal, "purpose", "выходной") or "выходной")
    kind, route_type = ROUTE_BY_PURPOSE.get(purpose, ("train", "departure"))

    own = resolve_signal_track(elements, signal)
    from_track = own["label"]
    if boundary:
        target = track_at(elements, (boundary["x"], boundary["y"]))
        to_track = _track_label(target) if target else ""
    else:
        last = path[-1] if path else (signal["x"], signal["y"])
        target = track_at(elements, last, tolerance=0.6)
        to_track = _track_label(target) if target else "перегон"

    label = str(_prop(signal, "label", "") or "")
    name = _route_name(route_type, kind, from_track, to_track, boundary, label)
    if sections is None:
        sections = build_sections({"elements": elements})

    route = {
        "id": new_id(),
        "number": "",
        "name": name,
        "kind": kind,
        "type": route_type,
        "signal": signal["id"],
        "signalLabel": label,
        "aspect": _prop(signal, "aspect", "green"),
        "direction": "even" if face == "right" else "odd",
        "fromTrack": from_track,
        "toTrack": to_track,
        "toSignal": boundary["id"] if boundary else "",
        "switches": switches,
        "sections": sections_of_path(path, sections),
        "hostile": [],
        "note": "",
        "auto": True,
        "length": round(sum(math.dist(a, b) for a, b in zip(path, path[1:])), 2),
        "path": [[round(p[0], 2), round(p[1], 2)] for p in path],
    }
    return route, chain


def _route_name(route_type, kind, from_track, to_track, boundary, signal_label):
    if route_type == "receive":
        return f"Приём на путь {to_track}" if to_track else "Приём"
    if route_type == "departure":
        tail = "" if boundary else " на перегон"
        return f"Отправление с пути {from_track}{tail}"
    if route_type == "through":
        return "Безостановочный пропуск"
    if route_type == "hump":
        return f"Горочный: {from_track} → {to_track}"
    if kind == "shunting":
        return f"Маневровый: {from_track} → {to_track}"
    return f"Маршрут {signal_label}: {from_track} → {to_track}"


def _route_key(route):
    """Ключ маршрута: светофор + куда ведёт. Маршрут с таким ключом один."""
    return (route.get("signal"), route.get("toSignal") or "",
            route.get("toTrack") or "")


def route_key_string(route):
    """Строковая подпись маршрута — для списка скрытых при пересборке."""
    return "|".join(str(part or "") for part in _route_key(route))


def _first_touch_length(path, elements, label):
    """Длина трассы до первого попадания на путь приёма."""
    if not path or not label:
        return 0.0
    cumulative = _cumulative(path)
    for index, point in enumerate(path):
        track = track_at(elements, point, tolerance=0.3)
        if track and _track_label(track) == label:
            return cumulative[index]
    return cumulative[-1]


def _route_score(route, elements):
    """Чем раньше поезд попадает на свой путь, тем рациональнее трасса."""
    return (_first_touch_length(route.get("path") or [], elements,
                                route.get("toTrack") or ""),
            len(route.get("switches") or []),
            route.get("length") or 0.0)


def build_routes(scheme, keep_manual=True):
    """Собирает маршруты по геометрии схемы.

    Возвращает ``(routes, stats)``. Существующие маршруты с ``auto = False``
    сохраняются, номера ранее собранных маршрутов переносятся по совпадению
    подписи (светофор, конечный светофор, набор стрелок).
    """
    elements = scheme.get("elements") or []
    signals = [el for el in elements if el.get("type") == "signal"]
    graph = build_graph(elements, split_points=_attach_points(elements))
    edges, adjacency = graph
    by_id = {edge["id"]: edge for edge in edges}
    sections = build_sections(scheme, graph=graph)

    previous = {}
    for route in scheme.get("routes") or []:
        previous.setdefault(_route_key(route), route)
    hidden = {str(item) for item in (scheme.get("hiddenRoutes") or [])}

    generated = []
    stats = {"generated": 0, "manual": 0, "skippedSignals": [], "truncated": False,
             "dropped": 0}

    for signal in sorted(signals, key=lambda s: (float(s["x"]), float(s["y"]))):
        purpose = str(_prop(signal, "purpose", "выходной") or "выходной")
        if purpose in NO_ROUTE_PURPOSES:
            continue
        traces = _trace_paths(signal, edges, adjacency, by_id)
        if not traces:
            stats["skippedSignals"].append(str(_prop(signal, "label", "") or signal["id"]))
            continue
        best = {}
        for trace in traces:
            route, chain = _make_route(signal, trace, elements, signals, by_id,
                                       sections)
            if _has_loop(chain, by_id):
                continue
            key = _route_key(route)
            if route_key_string(route) in hidden:
                continue
            score = _route_score(route, elements)
            if key in best:
                stats["dropped"] += 1
            if key not in best or score < best[key][0]:
                best[key] = (score, route)
        for _, route in best.values():
            old = previous.get(_route_key(route))
            if old:
                route["number"] = old.get("number", "")
                route["note"] = old.get("note", "")
                route["name"] = old.get("name") or route["name"]
                route["aspect"] = old.get("aspect", route["aspect"])
                route["kind"] = old.get("kind", route["kind"])
                route["type"] = old.get("type", route["type"])
            generated.append(route)
            if len(generated) >= MAX_ROUTES:
                stats["truncated"] = True
                break
        if stats["truncated"]:
            break

    generated.sort(key=lambda r: (r["direction"] == "even", r["fromTrack"],
                                  r["toTrack"], r["signalLabel"]))

    # нумерация: сохраняем занятые номера, новым выдаём следующие свободные
    used_numbers = set()
    for route in generated:
        number = str(route.get("number") or "").strip()
        if number and number not in used_numbers:
            used_numbers.add(number)
        else:
            route["number"] = ""
    counter = 1
    for route in generated:
        if route["number"]:
            continue
        while str(counter) in used_numbers:
            counter += 1
        route["number"] = str(counter)
        used_numbers.add(str(counter))

    routes = list(generated)
    if keep_manual:
        auto_keys = {_route_key(r) for r in generated}
        for route in scheme.get("routes") or []:
            if route.get("auto"):
                continue
            if _route_key(route) in auto_keys:
                continue
            routes.append(route)
            stats["manual"] += 1

    routes = routes[:MAX_ROUTES]
    stats["generated"] = len(generated)
    recompute_hostility(routes)
    return routes, stats


# --------------------------------------------------------------------------
# Участки пути (рельсовые цепи)
# --------------------------------------------------------------------------


def _attach_points(elements):
    """Точки изостыков и светофоров — дополнительные границы участков."""
    points = []
    for el in elements:
        if el.get("type") in SECTION_SPLIT_TYPES:
            points.append((float(el["x"]), float(el["y"])))
    return points


def _near_any(point, targets, tolerance):
    for target in targets:
        if math.dist(point, target) < tolerance:
            return True
    return False


def build_sections(scheme, graph=None):
    """Разбивает путь на участки (рельсовые цепи).

    Границы участков: изолирующие стыки, остряки стрелок и примыкание
    отклонённой ветви, светофоры, порты глухого пересечения, упоры, концы
    путей и места стыка путей с разными номерами. Участок получает
    устойчивый ключ (``id``), автоматическое имя и данные для таблиц.
    """
    elements = scheme.get("elements") or []
    if not elements:
        return []
    if graph is None:
        graph = build_graph(elements, split_points=_attach_points(elements))
    edges, _ = graph
    if not edges:
        return []
    by_id = {edge["id"]: edge for edge in edges}
    element_by_id = {el["id"]: el for el in elements}

    signal_points = [(float(el["x"]), float(el["y"])) for el in elements
                     if el.get("type") == "signal"]
    insulation_points = [(float(el["x"]), float(el["y"])) for el in elements
                         if el.get("type") == "insulation"]
    switch_ends = set()
    crossing_points = set()
    for el in elements:
        if el.get("type") == "switch":
            coords = {p["name"]: _key((p["x"], p["y"])) for p in geo.ports(el)}
            # остряки (point) остаются внутри участка, рамные рельсы — границы
            for name in ("straight", "branch"):
                if name in coords:
                    switch_ends.add(coords[name])
        elif el.get("type") == "crossing":
            for port in geo.ports(el):
                crossing_points.add(_key((port["x"], port["y"])))

    node_edges = {}
    for edge in edges:
        node_edges.setdefault(edge["a"], []).append(edge["id"])
        node_edges.setdefault(edge["b"], []).append(edge["id"])

    def track_label_of(edge):
        for element_id in edge.get("elements", [edge["element"]]):
            element = element_by_id[element_id]
            if element.get("type") != "track":
                continue
            label = str(_prop(element, "label", "") or "").strip()
            if label:
                return label
        return ""

    def is_boundary(node):
        incident = node_edges[node]
        if len(incident) == 1:
            return True                                    # конец пути или упор
        if node in switch_ends:
            return True                                    # рамный рельс стрелки
        if node in crossing_points:
            return True
        if _near_any(node, signal_points, ATTACH_TOL):
            return True                                    # светофор — граница участка
        if _near_any(node, insulation_points, ATTACH_TOL):
            return True                                    # изолирующий стык
        labels = {label for label in (track_label_of(by_id[e]) for e in incident)
                  if label}
        return len(labels) > 1                             # стык разных путей

    parent = list(range(len(edges)))
    index_of = {edge["id"]: position for position, edge in enumerate(edges)}

    def find(x):
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    def union(a, b):
        ra, rb = find(a), find(b)
        if ra != rb:
            parent[rb] = ra

    for node, incident in node_edges.items():
        if is_boundary(node):
            continue
        first = index_of[incident[0]]
        for edge_id in incident[1:]:
            union(first, index_of[edge_id])

    groups = {}
    for edge in edges:
        groups.setdefault(find(index_of[edge["id"]]), []).append(edge)

    overrides = scheme.get("sectionNames") or {}
    sections = []
    for group in groups.values():
        nodes = sorted({e["a"] for e in group} | {e["b"] for e in group})
        boundaries = sorted(node for node in nodes if is_boundary(node))
        labels = [track_label_of(edge) for edge in group if track_label_of(edge)]
        track = max(set(labels), key=labels.count) if labels else ""
        # стрелка относится к участку, в котором находятся её остряки
        switches = []
        for element in elements:
            if element.get("type") != "switch":
                continue
            if _key((element["x"], element["y"])) in nodes \
                    and element["id"] not in switches:
                switches.append(element["id"])
        points = [point for edge in group for point in edge["pts"]]
        center = (round(sum(p[0] for p in points) / len(points), 2),
                  round(sum(p[1] for p in points) / len(points), 2))
        key = (track or "—") + "|" + ";".join(f"{n[0]},{n[1]}" for n in boundaries) \
            + "|" + f"{center[0]},{center[1]}"
        sections.append({
            "id": key,
            "key": key,
            "track": track,
            "center": list(center),
            "bounds": [list(node) for node in boundaries],
            "nodes": [list(node) for node in nodes],
            "switches": switches,
            "signals": [],
            "length": round(sum(edge["length"] for edge in group), 2),
            "edges": [edge["id"] for edge in group],
            "segments": [edge["pts"] for edge in group],
            "name": "",
            "manual": False,
            "custom": bool(str(overrides.get(key, "")).strip()),
        })

    sections.sort(key=lambda s: (s["track"], s["center"][1], s["center"][0]))
    _assign_signals_to_sections(sections, elements)
    _assign_section_names(sections, elements, overrides)
    return sections


def _assign_signals_to_sections(sections, elements):
    """Светофор относится к участку, в который он открывает движение."""
    for section in sections:
        section["signals"] = []
    for element in elements:
        if element.get("type") != "signal":
            continue
        point = (float(element["x"]), float(element["y"]))
        direction = (1.0, 0.0) if _prop(element, "face", "left") == "right" \
            else (-1.0, 0.0)
        best = None
        for section in sections:
            if not _near_any(point, [tuple(node) for node in section["nodes"]],
                             ATTACH_TOL):
                continue
            step = (section["center"][0] - point[0], section["center"][1] - point[1])
            length = math.hypot(step[0], step[1])
            if length < 1e-6:
                continue
            score = (step[0] * direction[0] + step[1] * direction[1]) / length
            if best is None or score > best[0]:
                best = (score, section)
        if best:
            best[1]["signals"].append(element["id"])


def _assign_section_names(sections, elements, overrides):
    """Автоматические имена участков: «1СП» для стрелочных, «3П» для путевых."""
    switch_numbers = {el["id"]: str(_prop(el, "number", "") or "").strip()
                      for el in elements if el.get("type") == "switch"}
    used = set()
    for section in sections:
        custom = str(overrides.get(section["id"], "") or "").strip()
        if custom:
            section["name"] = custom[:40]
            section["manual"] = True
            used.add(section["name"])
    for section in sections:
        if section["name"]:
            continue
        base = _auto_section_name(section, switch_numbers)
        name = base
        index = 2
        while name in used:
            name = f"{base}-{index}"
            index += 1
        used.add(name)
        section["name"] = name


def _auto_section_name(section, switch_numbers):
    if section["switches"]:
        numbers = []
        for switch_id in section["switches"]:
            value = switch_numbers.get(switch_id, "")
            if value.isdigit():
                numbers.append(int(value))
        if numbers:
            return f"{min(numbers)}СП"
        return "СП"
    track = section["track"]
    if track:
        return f"{track}П"
    return "УЧ"


def section_index(sections):
    """Карта: точка -> участок (для быстрого поиска)."""
    return {section["id"]: section for section in sections}


def section_at(sections, point, tolerance=0.08):
    """Участок, на котором лежит точка."""
    best = None
    for section in sections:
        for segment in section["segments"]:
            if len(segment) < 2:
                continue
            _, distance = _project(segment, _cumulative(segment), point)
            if distance <= tolerance and (best is None or distance < best[0]):
                best = (distance, section)
    return best[1] if best else None


def sections_of_path(path, sections):
    """Упорядоченный список участков, которые проходит трасса.

    Берутся середины отрезков трассы: узлы принадлежат сразу двум участкам,
    а внутренность отрезка — ровно одному.
    """
    keys = []
    for a, b in zip(path, path[1:]):
        middle = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0)
        section = section_at(sections, middle)
        if section and (not keys or keys[-1] != section["id"]):
            keys.append(section["id"])
    return keys


def section_table(scheme):
    """Ведомость участков пути."""
    sections = build_sections(scheme)
    routes = scheme.get("routes") or []
    elements = {el["id"]: el for el in scheme.get("elements") or []}

    def name_of(element_id):
        element = elements.get(element_id)
        if not element:
            return "?"
        if element.get("type") == "switch":
            return "№" + (str(_prop(element, "number", "") or "").strip() or "?")
        return str(_prop(element, "label", "") or "").strip() or "?"

    rows = []
    for section in sections:
        used = [r for r in routes if section["id"] in (r.get("sections") or [])]
        rows.append({
            "id": section["id"],
            "name": section["name"],
            "manual": section["manual"],
            "track": section["track"] or "—",
            "bounds": "; ".join(f"{n[0]}; {n[1]}" for n in section["bounds"]) or "—",
            "length": section["length"],
            "switches": ", ".join(name_of(sid) for sid in section["switches"]) or "—",
            "signals": ", ".join(name_of(sid) for sid in section["signals"]) or "—",
            "routes": [str(r.get("number") or "") for r in used],
            "routeCount": len(used),
            "center": section["center"],
        })
    return rows


def route_section_matrix(scheme):
    """Таблица зависимости маршрутов и участков: номер участка в маршруте."""
    sections = {s["id"]: s for s in build_sections(scheme)}
    routes = sorted(scheme.get("routes") or [],
                    key=lambda r: _natural(str(r.get("number") or "")))
    columns = [{"id": r["id"], "number": str(r.get("number") or ""),
                "name": r.get("name", "")} for r in routes]
    order = {}
    for section in sections.values():
        order[section["name"]] = section["id"]
    rows = []
    for section in sorted(sections.values(),
                          key=lambda s: (s["track"], s["center"][1], s["center"][0])):
        cells = {}
        for route in routes:
            chain = route.get("sections") or []
            if section["id"] in chain:
                cells[route["id"]] = chain.index(section["id"]) + 1
        rows.append({
            "id": section["id"],
            "name": section["name"],
            "track": section["track"] or "—",
            "length": section["length"],
            "cells": cells,
        })
    return {"columns": columns, "rows": rows}


def validate_sections(scheme):
    """Замечания по участкам и по маршрутам, заданным через участки."""
    sections = {s["id"]: s for s in build_sections(scheme)}
    issues = []
    if not sections:
        return issues

    for route in scheme.get("routes") or []:
        chain = list(route.get("sections") or [])
        number = str(route.get("number") or "—")
        missing = [key for key in chain if key not in sections]
        if missing:
            issues.append({
                "level": "error",
                "message": f"Маршрут {number}: участки не найдены — "
                           f"пересоберите маршрут по секциям.",
                "ids": [],
            })
            continue
        for first, second in zip(chain, chain[1:]):
            shared = set(map(tuple, sections[first]["bounds"])) & \
                set(map(tuple, sections[second]["bounds"]))
            if not shared:
                issues.append({
                    "level": "warning",
                    "message": f"Маршрут {number}: участки «{sections[first]['name']}» "
                               f"и «{sections[second]['name']}» не имеют общей границы.",
                    "ids": [],
                })
                break
        if chain:
            signal = next((el for el in scheme.get("elements") or []
                           if el["id"] == route.get("signal")), None)
            if signal and signal["id"]:
                first = sections[chain[0]]
                if not _near_any((float(signal["x"]), float(signal["y"])),
                                 [tuple(p) for p in first["nodes"]], 1.2) \
                        and section_at([first], (float(signal["x"]), float(signal["y"])),
                                       tolerance=0.4) is None:
                    issues.append({
                        "level": "warning",
                        "message": f"Маршрут {number}: светофор "
                                   f"{route.get('signalLabel') or ''} не стоит "
                                   f"в начале цепочки участков.",
                        "ids": [],
                    })

    for section in sections.values():
        if not section["bounds"]:
            issues.append({
                "level": "warning",
                "message": f"Участок «{section['name']}» не имеет границ "
                           f"(нет изостыков, стрелок или светофоров).",
                "ids": [],
            })
    return issues


# --------------------------------------------------------------------------
# Маршрут, заданный через участки
# --------------------------------------------------------------------------


def build_route_from_sections(scheme, keys, signal_id):
    """Строит маршрут по заданной цепочке участков.

    Возвращает ``(route, error)``: маршрут с трассой и положениями стрелок
    либо текст ошибки, если цепочка несвязна.
    """
    elements = scheme.get("elements") or []
    sections = build_sections(scheme)
    index = section_index(sections)
    chain = [index[key] for key in keys if key in index]
    if not chain:
        return None, "Участки не выбраны."
    if len(chain) != len(keys):
        return None, "Часть участков не найдена — обновите список участков."

    signals = [el for el in elements if el.get("type") == "signal"]
    signal = next((el for el in signals if el["id"] == signal_id), None)
    if not signal:
        return None, "Не указан светофор маршрута."

    edges, adjacency = build_graph(elements, split_points=_attach_points(elements))
    by_id = {edge["id"]: edge for edge in edges}
    adjacency = {}
    for edge in edges:
        adjacency.setdefault(edge["a"], []).append(edge["id"])
        adjacency.setdefault(edge["b"], []).append(edge["id"])

    face = _prop(signal, "face", "left")
    travel = (1.0, 0.0) if face == "right" else (-1.0, 0.0)
    start_point = (float(signal["x"]), float(signal["y"]))

    parts = []
    cursor = start_point
    for position, section in enumerate(chain):
        allowed = set(section["edges"])
        entry_key = _key(cursor)
        # выход из участка: общая граница со следующим или дальний конец
        if position + 1 < len(chain):
            shared = set(map(tuple, section["bounds"])) & \
                set(map(tuple, chain[position + 1]["bounds"]))
            if not shared:
                return None, (f"Участки «{section['name']}» и "
                              f"«{chain[position + 1]['name']}» не граничат.")
            targets = [tuple(item) for item in shared]
        else:
            targets = [tuple(item) for item in section["bounds"]] or \
                [tuple(item) for item in section["nodes"]]

        piece = _walk_section(by_id, adjacency, allowed, cursor, entry_key,
                              targets, travel)
        if piece is None:
            return None, f"Не удалось пройти участок «{section['name']}»."
        parts.extend(piece["parts"])
        cursor = piece["end"]
        travel = piece["direction"]

    route, _ = _assemble_route(signal, parts, elements, signals, by_id,
                               sections=sections)
    route["auto"] = False
    return route, None


def _walk_section(by_id, adjacency, allowed, cursor, entry_key, targets, travel):
    """Проход по участку: кратчайший путь от точки cursor до одной из границ.

    Участок мал (несколько рёбер), поэтому перебираются все простые пути —
    так корректно выбирается прямой или отклонённый путь на стрелке.
    """
    target_keys = {_key(item) for item in targets}
    best = {"cost": None}

    def search(node, direction, visited, parts, cost):
        if best["cost"] is not None and cost >= best["cost"]:
            return
        if node in target_keys:
            best.update({"cost": cost, "parts": parts, "end": node,
                         "direction": direction})
            return
        for candidate_id in adjacency.get(node, []):
            if candidate_id not in allowed or candidate_id in visited:
                continue
            candidate = by_id[candidate_id]
            piece, next_node = _edge_from_node(candidate, node)
            if len(piece) < 2:
                continue
            step = _normalize((piece[-1][0] - piece[-2][0],
                               piece[-1][1] - piece[-2][1]))
            if step[0] * direction[0] + step[1] * direction[1] < -0.5:
                continue                        # разворот назад
            extra = sum(math.dist(a, b) for a, b in zip(piece, piece[1:]))
            search(_key(next_node), step, visited | {candidate_id},
                   parts + [{"edge": candidate_id, "pts": piece}], cost + extra)

    for edge_id in allowed:
        edge = by_id[edge_id]
        cumulative = _cumulative(edge["pts"])
        along, distance = _project(edge["pts"], cumulative, cursor)
        if distance >= ATTACH_TOL:
            continue
        total = cumulative[-1]
        for forward in (True, False):
            pts = list(edge["pts"]) if forward else list(reversed(edge["pts"]))
            oriented = _cumulative(pts)
            start = along if forward else total - along
            head = _slice(pts, oriented, start, total)
            if len(head) < 2:
                continue
            head_cost = sum(math.dist(a, b) for a, b in zip(head, head[1:]))
            direction = _normalize((head[-1][0] - head[0][0],
                                    head[-1][1] - head[0][1]))
            if direction[0] * travel[0] + direction[1] * travel[1] < 0.03:
                continue                        # ребро уходит против движения
            search(_key(head[-1]), direction, {edge_id},
                   [{"edge": edge_id, "pts": head}], head_cost)

    if best["cost"] is None:
        return None
    return {"parts": best["parts"], "end": best["end"],
            "direction": best["direction"]}


# --------------------------------------------------------------------------
# Враждебность маршрутов
# --------------------------------------------------------------------------


def _directed_segments(path):
    """Направленные отрезки трассы: {отрезок: направление}."""
    segments = {}
    for a, b in zip(path, path[1:]):
        key_a, key_b = _key(a), _key(b)
        if key_a == key_b:
            continue
        segment = (key_a, key_b) if key_a <= key_b else (key_b, key_a)
        direction = 1 if key_a <= key_b else -1
        segments[segment] = direction
    return segments


def recompute_hostility(routes):
    """Проставляет взаимно враждебные маршруты (по стрелкам и встречным участкам)."""
    prepared = []
    for route in routes:
        switches = {}
        for item in route.get("switches") or []:
            if item.get("id"):
                switches[item["id"]] = item.get("pos", "plus")
        prepared.append({
            "route": route,
            "switches": switches,
            "segments": _directed_segments(route.get("path") or []),
        })

    for item in prepared:
        item["route"]["hostile"] = []

    for i in range(len(prepared)):
        for j in range(i + 1, len(prepared)):
            a, b = prepared[i], prepared[j]
            reasons = []
            for switch_id, position in a["switches"].items():
                other = b["switches"].get(switch_id)
                if other and other != position:
                    reasons.append("switch")
                    break
            for segment, direction in a["segments"].items():
                other = b["segments"].get(segment)
                if other is not None and other != direction:
                    reasons.append("head-on")
                    break
            if reasons:
                a["route"]["hostile"].append(b["route"]["id"])
                b["route"]["hostile"].append(a["route"]["id"])
    return routes


def hostility_pairs(scheme):
    """Список враждебных пар для таблицы."""
    routes = {r["id"]: r for r in scheme.get("routes") or []}
    seen = set()
    rows = []
    for route in routes.values():
        for other_id in route.get("hostile") or []:
            pair = tuple(sorted((route["id"], other_id)))
            if pair in seen or other_id not in routes:
                continue
            seen.add(pair)
            other = routes[other_id]
            mine = {s["id"]: s["pos"] for s in route.get("switches") or []}
            theirs = {s["id"]: s["pos"] for s in other.get("switches") or []}
            common = [sid for sid in mine if sid in theirs and mine[sid] != theirs[sid]]
            if common:
                numbers = ", ".join(f"№{_switch_number(scheme, sid)}" for sid in common)
                reason = f"враждебные положения стрелок: {numbers}"
            else:
                reason = "встречные маршруты по общему участку"
            rows.append({
                "a": route.get("number") or route["id"],
                "b": other.get("number") or other["id"],
                "aName": route.get("name", ""),
                "bName": other.get("name", ""),
                "reason": reason,
            })
    return rows


# --------------------------------------------------------------------------
# Таблицы
# --------------------------------------------------------------------------


def route_table(scheme):
    """Ведомость маршрутов."""
    routes = scheme.get("routes") or []
    names = {s["id"]: s["name"] for s in build_sections(scheme)}
    rows = []
    for route in routes:
        switches = route.get("switches") or []
        sections = [names.get(key, "?") for key in (route.get("sections") or [])]
        rows.append({
            "id": route["id"],
            "number": str(route.get("number") or ""),
            "name": route.get("name", ""),
            "kind": route.get("kind", "train"),
            "type": route.get("type", "receive"),
            "signal": route.get("signalLabel", ""),
            "signalId": route.get("signal", ""),
            "aspect": route.get("aspect", ""),
            "direction": route.get("direction", "odd"),
            "fromTrack": route.get("fromTrack", ""),
            "toTrack": route.get("toTrack", ""),
            "switches": ", ".join(
                f"{_switch_number(scheme, item['id'])}"
                f"{'+' if item['pos'] == 'plus' else '−'}" for item in switches),
            "switchCount": len(switches),
            "sections": sections,
            "sectionsText": " → ".join(sections),
            "sectionCount": len(sections),
            "length": route.get("length", 0),
            "note": route.get("note", ""),
            "auto": bool(route.get("auto")),
            "hostile": [str(r.get("number") or "") for r in routes
                        if r["id"] in (route.get("hostile") or [])],
        })
    rows.sort(key=lambda r: _natural(r["number"]))
    return rows


def _switch_number(scheme, element_id):
    for el in scheme.get("elements") or []:
        if el.get("id") == element_id and el.get("type") == "switch":
            number = str(_prop(el, "number", "") or "").strip()
            return number or "?"
    return "?"


#: Порядок видов маршрутов в таблице
ROUTE_TYPE_ORDER = ["receive", "departure", "through", "transmission", "hump",
                    "shunting"]
ROUTE_TYPE_LABELS = {
    "receive": "Приём",
    "departure": "Отправление",
    "through": "Безостановочный пропуск",
    "transmission": "Передача",
    "hump": "Горочный",
    "shunting": "Маневровые",
}
DIRECTION_ORDER = {"odd": 0, "even": 1}
DIRECTION_LABELS = {"odd": "Нечётное направление", "even": "Чётное направление"}


def route_short_name(route, chain, names):
    """Короткое наименование маршрута по участкам, как в ТРА.

    Приём — «На 3П», отправление и маневровый — «С 3П на IП».
    """
    route_type = str(route.get("type") or "receive")
    first = names.get(chain[0], "") if chain else ""
    last = names.get(chain[-1], "") if chain else ""
    if route_type == "receive":
        return f"На {last}" if last else "Приём"
    if first and last and first == last:
        return f"По {first}"
    if first and last:
        return f"С {first} на {last}"
    if first:
        return f"С {first}"
    return str(route.get("name") or "")


def route_dependency_table(scheme):
    """Таблица основных маршрутов: состояние всех стрелок и участков.

    Строки — маршруты, сгруппированные по направлению и виду; столбцы —
    стрелочные переводы (сгруппированные, если положения всегда совпадают)
    и участки пути. В клетке стрелки «+» или «−», в клетке участка —
    номер участка по порядку движения в маршруте.
    """
    elements = scheme.get("elements") or []
    sections = build_sections(scheme)
    names = {section["id"]: section["name"] for section in sections}
    routes = list(scheme.get("routes") or [])

    def sort_key(route):
        return (DIRECTION_ORDER.get(str(route.get("direction")), 9),
                ROUTE_TYPE_ORDER.index(str(route.get("type")))
                if str(route.get("type")) in ROUTE_TYPE_ORDER else 9,
                _natural(str(route.get("number") or "")))

    routes.sort(key=sort_key)

    # --- столбцы стрелок: одинаковые положения объединяются в один столбец ---
    switches = [el for el in elements if el.get("type") == "switch"]

    def switch_state(route, switch_id):
        for item in route.get("switches") or []:
            if item["id"] == switch_id:
                return "+" if item["pos"] == "plus" else "−"
        return None

    states = {el["id"]: tuple(switch_state(route, el["id"]) for route in routes)
              for el in switches}
    grouped = {}
    for el in switches:
        key = states[el["id"]]
        if all(value is None for value in key):
            continue                        # стрелка не входит ни в один маршрут
        grouped.setdefault(key, []).append(el)

    switch_columns = []
    for key, items in grouped.items():
        items.sort(key=lambda e: _natural(str(_prop(e, "number", "") or "")))
        switch_columns.append({
            "id": "+".join(item["id"] for item in items),
            "ids": [item["id"] for item in items],
            "label": "/".join(str(_prop(item, "number", "") or "?").strip() or "?"
                              for item in items),
            "numbers": [str(_prop(item, "number", "") or "?").strip() or "?"
                        for item in items],
            "states": list(key),
        })
    switch_columns.sort(key=lambda column: _natural(column["numbers"][0]))

    # --- столбцы участков: только те, что входят хотя бы в один маршрут ---
    used = set()
    for route in routes:
        used.update(route.get("sections") or [])
    section_columns = [{"id": section["id"], "name": section["name"],
                        "track": section["track"] or "—"}
                       for section in sections if section["id"] in used]

    # --- строки и группировка ---
    rows = []
    groups = []
    type_order = ROUTE_TYPE_ORDER + sorted(
        {str(route.get("type")) for route in routes
         if str(route.get("type")) not in ROUTE_TYPE_ORDER})
    for direction in sorted(DIRECTION_ORDER, key=lambda d: DIRECTION_ORDER[d]):
        direction_routes = [route for route in routes
                            if str(route.get("direction")) == direction]
        if not direction_routes:
            continue
        types = []
        direction_start = True
        for type_name in type_order:
            type_routes = [route for route in direction_routes
                           if str(route.get("type")) == type_name]
            if not type_routes:
                continue
            types.append({"type": type_name,
                          "label": ROUTE_TYPE_LABELS.get(type_name, type_name),
                          "count": len(type_routes)})
            for position, route in enumerate(type_routes):
                chain = list(route.get("sections") or [])
                switches_cells = {}
                for column in switch_columns:
                    value = column["states"][len(rows)]
                    if value:
                        switches_cells[column["id"]] = value
                sections_cells = {}
                for column in section_columns:
                    if column["id"] in chain:
                        sections_cells[column["id"]] = chain.index(column["id"]) + 1
                rows.append({
                    "id": route["id"],
                    "number": str(route.get("number") or ""),
                    "name": route.get("name", ""),
                    "shortName": route_short_name(route, chain, names),
                    "signal": route.get("signalLabel", ""),
                    "kind": route.get("kind", "train"),
                    "type": type_name,
                    "typeLabel": ROUTE_TYPE_LABELS.get(type_name, type_name),
                    "direction": direction,
                    "directionStart": direction_start,
                    "typeStart": position == 0,
                    "switches": switches_cells,
                    "sections": sections_cells,
                })
                direction_start = False
        groups.append({"direction": direction,
                       "label": DIRECTION_LABELS.get(direction, direction),
                       "count": len(direction_routes), "types": types})

    return {
        "rows": rows,
        "groups": groups,
        "switchColumns": switch_columns,
        "sectionColumns": section_columns,
        "comment": "Таблица основных маршрутов: «+» — стрелка в плюсовом "
                   "положении, «−» — в минусовом, пусто — стрелка в маршрут "
                   "не входит. В клетке участка — его номер по порядку "
                   "движения в маршруте.",
    }


def dependency_table(scheme):
    """Таблица зависимости: строки — стрелки, столбцы — маршруты."""
    routes = scheme.get("routes") or []
    ordered = sorted(routes, key=lambda r: _natural(str(r.get("number") or "")))
    columns = [{"id": r["id"], "number": str(r.get("number") or ""),
                "name": r.get("name", "")} for r in ordered]

    rows = []
    for el in scheme.get("elements") or []:
        if el.get("type") != "switch":
            continue
        cells = {}
        for route in ordered:
            for item in route.get("switches") or []:
                if item["id"] == el["id"]:
                    cells[route["id"]] = "+" if item["pos"] == "plus" else "−"
                    break
        rows.append({
            "id": el["id"],
            "number": str(_prop(el, "number", "") or "—"),
            "mark": str(_prop(el, "mark", "") or ""),
            "hand": "правая" if geo.hand_sign(el) > 0 else "левая",
            "x": el["x"],
            "y": el["y"],
            "cells": cells,
            "routeCount": len(cells),
        })
    rows.sort(key=lambda r: _natural(r["number"]))
    return {"columns": columns, "rows": rows}


def _natural(value):
    return [int(part) if part.isdigit() else part.lower()
            for part in re.split(r"(\d+)", str(value or ""))]


# --------------------------------------------------------------------------
# Проверка логической модели
# --------------------------------------------------------------------------


def validate_routes(scheme):
    """Замечания по привязке светофоров и маршрутам."""
    elements = scheme.get("elements") or []
    routes = scheme.get("routes") or []
    signals = {el["id"]: el for el in elements if el.get("type") == "signal"}
    switches = {el["id"]: el for el in elements if el.get("type") == "switch"}
    issues = []

    # --- привязка светофоров ---
    for el in elements:
        if el.get("type") != "signal":
            continue
        binding = resolve_signal_track(elements, el)
        label = str(_prop(el, "label", "") or "")
        title = f"светофор {label}" if label else f"светофор ({el['x']:g}; {el['y']:g})"
        if binding["manual"]:
            labels = {_track_label(e) for e in elements if e.get("type") == "track"}
            if binding["label"] not in labels:
                issues.append({
                    "level": "warning",
                    "message": f"{title.capitalize()}: задан путь «{binding['label']}», "
                               f"но такого пути на схеме нет.",
                    "ids": [el["id"]],
                })
        elif binding["distance"] is None or binding["distance"] > 0.5:
            issues.append({
                "level": "warning",
                "message": f"{title.capitalize()} не привязан к пути — "
                           f"поставьте его на путь или укажите путь вручную.",
                "ids": [el["id"]],
            })
        for switch in switches.values():
            if abs(float(switch["x"]) - float(el["x"])) < 1e-6 \
                    and abs(float(switch["y"]) - float(el["y"])) < 1e-6:
                issues.append({
                    "level": "warning",
                    "message": f"{title.capitalize()} совмещён с точкой стрелки "
                               f"№{_prop(switch, 'number', '') or '?'}.",
                    "ids": [el["id"], switch["id"]],
                })

    # --- маршруты ---
    numbers = {}
    for route in routes:
        number = str(route.get("number") or "").strip()
        if not number:
            issues.append({"level": "warning", "message": "У маршрута не указан номер.",
                           "ids": []})
        else:
            numbers.setdefault(number, []).append(route)
        signal_id = route.get("signal")
        if not signal_id or signal_id not in signals:
            issues.append({
                "level": "error",
                "message": f"Маршрут {number or '—'}: светофор не найден — "
                           f"пересоберите маршруты.",
                "ids": [],
            })
        for item in route.get("switches") or []:
            if item.get("id") not in switches:
                issues.append({
                    "level": "warning",
                    "message": f"Маршрут {number or '—'}: стрелка из маршрута "
                               f"больше не существует.",
                    "ids": [],
                })
                break
    for number, group in numbers.items():
        if len(group) > 1:
            issues.append({"level": "warning",
                           "message": f"Номер маршрута «{number}» повторяется "
                                      f"({len(group)} раза).",
                           "ids": []})

    for switch in switches.values():
        used = [r for r in routes
                if any(item["id"] == switch["id"] for item in r.get("switches") or [])]
        if not used:
            issues.append({
                "level": "info",
                "message": f"Стрелка №{_prop(switch, 'number', '') or '?'} "
                           f"не входит ни в один маршрут.",
                "ids": [switch["id"]],
            })

    hostile = hostility_pairs(scheme)
    if hostile:
        issues.append({
            "level": "info",
            "message": f"Враждебных маршрутов: {len(hostile)} пар — "
                       f"они не могут быть установлены одновременно.",
            "ids": [],
        })

    if not routes and signals:
        issues.append({"level": "info",
                       "message": "Маршруты не заданы — нажмите «Собрать маршруты» "
                                  "во вкладке «Маршруты».",
                       "ids": []})
    return issues
