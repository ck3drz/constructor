"""Геометрия элементов схемы: порты привязки, рельсовые линии, габариты.

Все координаты — в клетках сетки (как и в JSON схемы). Модуль намеренно
повторяет один в один логику ``static/js/geometry.js``: серверный экспорт SVG
и браузерный редактор должны рисовать одинаково.
"""

from __future__ import annotations

import math

from .catalog import ELEMENT_BY_TYPE, GRID, signal_lamp_kinds


def _num(value, default=0.0):
    try:
        return float(value)
    except (TypeError, ValueError):
        return float(default)


def prop(el, key, default=None):
    """Значение свойства элемента с подстановкой значения по умолчанию."""
    if key in el and el[key] is not None:
        return el[key]
    spec = ELEMENT_BY_TYPE.get(el.get("type"))
    if spec:
        for p in spec["props"]:
            if p["key"] == key:
                return p["default"]
    return default


def hand_sign(el):
    return 1.0 if prop(el, "hand", "right") == "right" else -1.0


def branch_sign(el):
    """Знак вертикального отклонения: +1 — вниз (SVG), -1 — вверх."""
    return 1.0 if prop(el, "branch", "down") == "down" else -1.0


def sample_quad(p0, p1, p2, steps=14):
    """Точки квадратичной кривой Безье."""
    pts = []
    for i in range(steps + 1):
        t = i / steps
        u = 1.0 - t
        pts.append((
            u * u * p0[0] + 2 * u * t * p1[0] + t * t * p2[0],
            u * u * p0[1] + 2 * u * t * p1[1] + t * t * p2[1],
        ))
    return pts


#: Длина чёрточки положения — доля длины стрелочного перевода
DASH_LENGTH_RATIO = 0.45
#: Смещение чёрточки от пути, клеток
DASH_OFFSET = 0.5
#: Толщина чёрточки, «эталонных» пикселей
DASH_WIDTH = 2.2


def branch_points(element):
    """Отклонённая ветвь стрелки — прямой отрезок (как в АПК ДК, без кривых)."""
    x, y = float(element["x"]), float(element["y"])
    s = hand_sign(element)
    length = _num(prop(element, "len", 3), 3)
    dy = branch_sign(element) * _num(prop(element, "rise", 1), 1)
    return [(x, y), (x + s * length, y + dy)]


def position_dash(element):
    """Чёрточка положения стрелки — короткая линия рядом с переводом.

    Идёт **параллельно** тому пути, в который установлена стрелка, смещена
    в сторону от другого пути и расположена посередине этого пути:
    при плюсовом положении — вдоль прямого пути (в сторону от ветви),
    при минусовом — вдоль отклонённой ветви (в сторону от прямого пути).
    Возвращает отрезок ``(a, b)`` в клетках.
    """
    x, y = float(element["x"]), float(element["y"])
    s = hand_sign(element)
    length = _num(prop(element, "len", 3), 3)
    dy = branch_sign(element) * _num(prop(element, "rise", 1), 1)

    point = (x, y)
    straight = (x + s * length, y)
    branch = (x + s * length, y + dy)
    if prop(element, "pos", "plus") == "plus":
        start, end, other = point, straight, branch
    else:
        start, end, other = point, branch, straight

    direction = (end[0] - start[0], end[1] - start[1])
    other_direction = (other[0] - point[0], other[1] - point[1])
    norm = math.hypot(direction[0], direction[1]) or 1.0
    along = (direction[0] / norm, direction[1] / norm)
    normal = (-along[1], along[0])
    if normal[0] * other_direction[0] + normal[1] * other_direction[1] > 0:
        normal = (-normal[0], -normal[1])

    middle = ((start[0] + end[0]) / 2.0 + normal[0] * DASH_OFFSET,
              (start[1] + end[1]) / 2.0 + normal[1] * DASH_OFFSET)
    half = length * DASH_LENGTH_RATIO / 2.0
    return ((middle[0] - along[0] * half, middle[1] - along[1] * half),
            (middle[0] + along[0] * half, middle[1] + along[1] * half))


def ports(el):
    """Точки привязки элемента: список словарей ``{name, x, y}``."""
    t = el.get("type")
    x, y = _num(el.get("x")), _num(el.get("y"))

    if t == "track":
        ln = _num(prop(el, "len", 10), 10)
        return [{"name": "a", "x": x, "y": y}, {"name": "b", "x": x + ln, "y": y}]

    if t == "switch":
        s = hand_sign(el)
        ln = _num(prop(el, "len", 3), 3)
        dy = branch_sign(el) * _num(prop(el, "rise", 1), 1)
        return [
            {"name": "point", "x": x, "y": y},
            {"name": "straight", "x": x + s * ln, "y": y},
            {"name": "branch", "x": x + s * ln, "y": y + dy},
        ]

    if t == "crossing":
        ln = _num(prop(el, "len", 3), 3)
        dy = _num(prop(el, "rise", 1), 1)
        if prop(el, "dir", "down") == "up":
            dy = -dy
        return [
            {"name": "a1", "x": x, "y": y},
            {"name": "a2", "x": x + ln, "y": y + dy},
            {"name": "b1", "x": x, "y": y + dy},
            {"name": "b2", "x": x + ln, "y": y},
        ]

    if t == "bumper":
        return [{"name": "track", "x": x, "y": y}]

    return [{"name": "at", "x": x, "y": y}]


def rail_lines(el):
    """Осевые линии элемента в клетках — список ломаных (для привязки и bbox)."""
    t = el.get("type")
    x, y = _num(el.get("x")), _num(el.get("y"))

    if t == "track":
        ln = _num(prop(el, "len", 10), 10)
        return [[(x, y), (x + ln, y)]]

    if t == "switch":
        s = hand_sign(el)
        ln = _num(prop(el, "len", 3), 3)
        dy = branch_sign(el) * _num(prop(el, "rise", 1), 1)
        return [
            [(x, y), (x + s * ln, y)],
            branch_points(el),
        ]

    if t == "crossing":
        p = ports(el)
        by = {q["name"]: (q["x"], q["y"]) for q in p}
        return [[by["a1"], by["a2"]], [by["b1"], by["b2"]]]

    if t == "bumper":
        return [[(x, y), (x, y)]]

    return []


def bbox(el):
    """Габаритный прямоугольник элемента (x0, y0, x1, y1) в клетках."""
    t = el.get("type")
    x, y = _num(el.get("x")), _num(el.get("y"))

    if t == "platform":
        w = _num(prop(el, "w", 10), 10)
        h = _num(prop(el, "h", 0.8), 0.8)
        return (x, y, x + w, y + h)

    if t == "boundary":
        h = _num(prop(el, "h", 6), 6)
        label = str(prop(el, "label", "") or "")
        lw = len(label) * 10.5 * 0.58 / GRID
        return (x - 0.2, y - h / 2, x + max(0.3, 0.3 + lw), y + h / 2 + 0.9)

    if t == "text":
        txt = str(prop(el, "text", "") or "")
        size = _num(prop(el, "size", 14), 14)
        lines = txt.split("\n")
        width = max((len(s) for s in lines), default=1) * size * 0.58 / GRID
        height = len(lines) * size * 1.35 / GRID
        align = prop(el, "align", "center")
        if align == "left":
            x0 = x
        elif align == "right":
            x0 = x - width
        else:
            x0 = x - width / 2
        return (x0, y - height * 0.8, x0 + width, y + height * 0.35)

    if t == "arrow":
        ln = _num(prop(el, "len", 6), 6)
        sign = 1.0 if prop(el, "dir", "right") == "right" else -1.0
        tip = x + sign * ln
        label = str(prop(el, "label", "") or "")
        half = len(label) * 11.5 * 0.58 / GRID / 2
        return (min(x, tip) - half, y - 1.4, max(x, tip) + half, y + 2.2)

    if t == "signal":
        h = signal_height(el)
        sign = -1.0 if prop(el, "side", "up") == "up" else 1.0
        y0, y1 = min(y, y + sign * h), max(y, y + sign * h)
        return (x - 1.0, y0 - 0.4, x + 1.0, y1 + 0.4)

    if t == "limitpost":
        sign = -1.0 if prop(el, "side", "up") == "up" else 1.0
        return (x - 0.8, min(y, y + sign * 1.2) - 0.4, x + 0.8, max(y, y + sign * 1.2) + 0.4)

    if t == "insulation":
        return (x - 0.8, y - 0.6, x + 0.8, y + 0.6)

    if t == "switch":
        ln = _num(prop(el, "len", 3), 3)
        dy = _num(prop(el, "rise", 1), 1)
        s = hand_sign(el)
        return (min(x, x + s * ln) - 0.6, y - 0.8, max(x, x + s * ln) + 0.6, y + dy + 0.8)

    pts = [p for line in rail_lines(el) for p in line]
    if not pts:
        return (x - 1, y - 1, x + 1, y + 1)
    xs = [p[0] for p in pts]
    ys = [p[1] for p in pts]
    return (min(xs), min(ys), max(xs), max(ys))


def signal_metrics(el):
    """Размеры головки светофора в клетках (общие для рендерера и bbox).

    Высота головки растёт, если линз больше трёх (два жёлтых огня,
    лунно-белая линза у мачтового или синий огонь): шаг между линзами —
    2.6 радиуса.
    """
    if prop(el, "kind", "mast") == "dwarf":
        head_w, head_h, lens, mast_h = 0.72, 0.80, 0.125, 0.10
    else:
        head_w, head_h, lens, mast_h = 0.56, 1.05, 0.115, 0.75
    if el.get("type") == "signal":
        count = len(signal_lamp_kinds(el))
    else:
        count = 3
    min_h = lens * 2.6 * max(count, 1)
    if min_h > head_h:
        head_h = round(min_h, 3)
    return {"head_w": head_w, "head_h": head_h, "lens": lens, "mast_h": mast_h}


def signal_height(el):
    """Высота светофора от пути до верха головки, в клетках."""
    m = signal_metrics(el)
    return m["mast_h"] + m["head_h"]


def scheme_bbox(elements, pad=2.0):
    """Общий габарит схемы с отступом, в клетках."""
    if not elements:
        return (-10.0, -6.0, 30.0, 6.0)
    boxes = [bbox(el) for el in elements]
    x0 = min(b[0] for b in boxes) - pad
    y0 = min(b[1] for b in boxes) - pad
    x1 = max(b[2] for b in boxes) + pad
    y1 = max(b[3] for b in boxes) + pad
    return (x0, y0, x1, y1)


def total_length_units(elements):
    """Суммарная длина путевых элементов в клетках (для ведомости)."""
    total = 0.0
    for el in elements:
        if el.get("type") in ("track", "switch", "crossing"):
            for line in rail_lines(el):
                for a, b in zip(line, line[1:]):
                    total += math.dist(a, b)
    return total
