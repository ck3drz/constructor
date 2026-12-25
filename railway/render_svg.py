"""Серверный рендерер путевой схемы в SVG (для экспорта и печати).

Рисует те же элементы, что и браузерный редактор (``static/js/render.js``),
по тем же правилам геометрии из :mod:`railway.geometry`.
"""

from __future__ import annotations

from xml.sax.saxutils import escape

from . import geometry as geo
from .catalog import (GRID, ELEMENT_BY_TYPE, signal_aspect_lamps,
                      signal_lamp_kinds)
from .geometry import signal_metrics

RAIL = "#1f2933"
TEXT = "#10202e"
MUTED = "#5b6b7c"
ACCENT = "#b45309"
PLATFORM_FILL = "#e8eef5"
PLATFORM_STROKE = "#8fa3b8"

FONT = "'Segoe UI', Roboto, 'Helvetica Neue', Arial, sans-serif"

#: Толщина и штрих осевой линии по назначению пути
TRACK_STYLE = {
    "main": (3.4, None, RAIL),
    "station": (2.2, None, RAIL),
    "siding": (1.8, None, RAIL),
    "access": (1.8, "8 5", RAIL),
    "deadend": (2.2, "3 3", RAIL),
}

#: Цвета линз: (горит, не горит). Роли — как в каталоге (ИСИ РЖД)
LENS_COLORS = {
    "red": ("#e02b2b", "#f6b0b0"),
    "yellow": ("#f0a92a", "#f8dda6"),
    "yellow2": ("#f0a92a", "#f8dda6"),
    "green": ("#1f9d55", "#a8dcbd"),
    "lunar": ("#8fc6f0", "#cfe6fa"),
    "blue": ("#2f6fe0", "#b9cdf5"),
}


def _f(value):
    """Компактная запись числа для атрибутов SVG."""
    out = f"{float(value):.2f}".rstrip("0").rstrip(".")
    return out or "0"


class Frame:
    """Преобразование координат: клетки схемы -> пиксели SVG."""

    def __init__(self, x0, y0, zoom=1.0):
        self.x0 = x0
        self.y0 = y0
        self.k = GRID * zoom

    def px(self, x):
        return (float(x) - self.x0) * self.k

    def py(self, y):
        return (float(y) - self.y0) * self.k

    def point(self, p):
        return f"{_f(self.px(p[0]))},{_f(self.py(p[1]))}"

    def path(self, pts):
        return "M " + " L ".join(self.point(p) for p in pts)


def _text(x, y, value, size=12, *, anchor="middle", fill=TEXT, weight="400",
          halo=True, rotate=None, opacity=None, extra=""):
    attrs = [
        f'x="{_f(x)}"', f'y="{_f(y)}"',
        f'font-family="{FONT}"', f'font-size="{_f(size)}"',
        f'text-anchor="{anchor}"', f'fill="{fill}"',
    ]
    if weight != "400":
        attrs.append(f'font-weight="{weight}"')
    if halo:
        attrs.append('stroke="#ffffff" stroke-width="3.5" '
                     'stroke-linejoin="round" paint-order="stroke"')
    if rotate is not None:
        attrs.append(f'transform="rotate({_f(rotate)} {_f(x)} {_f(y)})"')
    if opacity is not None:
        attrs.append(f'opacity="{_f(opacity)}"')
    if extra:
        attrs.append(extra)
    body = escape(str(value)).replace("\n", "</tspan><tspan>")
    return f'<text {" ".join(attrs)}><tspan>{body}</tspan></text>'


def _line(frame, a, b, width=2.0, color=RAIL, dash=None, cap="round",
          opacity=None):
    attrs = [
        f'x1="{_f(frame.px(a[0]))}"', f'y1="{_f(frame.py(a[1]))}"',
        f'x2="{_f(frame.px(b[0]))}"', f'y2="{_f(frame.py(b[1]))}"',
        f'stroke="{color}"', f'stroke-width="{_f(width)}"',
        f'stroke-linecap="{cap}"',
    ]
    if dash:
        attrs.append(f'stroke-dasharray="{dash}"')
    if opacity is not None:
        attrs.append(f'opacity="{_f(opacity)}"')
    return f'<line {" ".join(attrs)}/>'


def _poly(frame, pts, width=2.0, color=RAIL, dash=None):
    attrs = [
        f'd="{frame.path(pts)}"', 'fill="none"', f'stroke="{color}"',
        f'stroke-width="{_f(width)}"', 'stroke-linecap="round"',
        'stroke-linejoin="round"',
    ]
    if dash:
        attrs.append(f'stroke-dasharray="{dash}"')
    return f'<path {" ".join(attrs)}/>'


def _circle(cx, cy, r, fill, stroke=None, width=1.0):
    attrs = [f'cx="{_f(cx)}"', f'cy="{_f(cy)}"', f'r="{_f(r)}"', f'fill="{fill}"']
    if stroke:
        attrs += [f'stroke="{stroke}"', f'stroke-width="{_f(width)}"']
    return f'<circle {" ".join(attrs)}/>'


def _rect(x, y, w, h, fill, stroke=None, width=1.0, rx=0):
    attrs = [f'x="{_f(x)}"', f'y="{_f(y)}"', f'width="{_f(w)}"', f'height="{_f(h)}"',
             f'fill="{fill}"']
    if stroke:
        attrs += [f'stroke="{stroke}"', f'stroke-width="{_f(width)}"']
    if rx:
        attrs.append(f'rx="{_f(rx)}"')
    return f'<rect {" ".join(attrs)}/>'


# --------------------------------------------------------------------------
# Отрисовка отдельных типов элементов
# --------------------------------------------------------------------------


def _draw_track(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    length = float(el.get("len", 10))
    kind = el.get("kind", "station")
    width, dash, color = TRACK_STYLE.get(kind, TRACK_STYLE["station"])
    if el.get("dashed"):
        dash = "8 5"
    out.append(_line(fr, (x, y), (x + length, y), width, color, dash))

    label = str(el.get("label") or "")
    if label:
        above = el.get("labelPos", "above") == "above"
        ly = fr.py(y) + (-11 if above else 17)
        out.append(_text(fr.px(x + length / 2), ly, label, 12.5,
                         weight="700", fill=TEXT))


def _draw_switch(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    s = geo.hand_sign(el)
    length = float(el.get("len", 3))
    dy = geo.branch_sign(el) * float(el.get("rise", 1))

    # Прямой и отклонённый пути — прямые отрезки с чёткими углами (как в АПК ДК)
    out.append(_line(fr, (x, y), (x + s * length, y), 2.4, RAIL))
    branch = geo.branch_points(el)
    out.append(_poly(fr, branch, 2.4, RAIL))

    # Чёрточка положения: перечёркивает закрытый путь
    dash = geo.position_dash(el)
    out.append(_line(fr, dash[0], dash[1], geo.DASH_WIDTH, RAIL))
    out.append(_circle(fr.px(x), fr.py(y), 1.7, RAIL))

    number = str(el.get("number") or "")
    if number:
        above = el.get("labelPos", "above") == "above"
        lx = fr.px(x + s * length * 0.55)
        ly = fr.py(y) + (-8 if above else 18)
        out.append(_text(lx, ly, number, 11, weight="700", fill=ACCENT))


def _draw_crossing(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    length = float(el.get("len", 3))
    dy = float(el.get("rise", 1)) * (-1 if el.get("dir", "down") == "up" else 1)
    out.append(_line(fr, (x, y), (x + length, y + dy), 2.4, RAIL))
    out.append(_line(fr, (x, y + dy), (x + length, y), 2.4, RAIL))
    number = str(el.get("number") or "")
    if number:
        out.append(_text(fr.px(x + length / 2), fr.py(y + dy / 2) + 4, number, 11,
                         weight="700", fill=ACCENT))


def _draw_bumper(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    toward = 1.0 if el.get("dir", "right") == "right" else -1.0
    half = 0.45
    out.append(_line(fr, (x, y - half), (x, y + half), 4.0, RAIL))
    for side in (-1, 1):
        out.append(_line(fr, (x, y + side * half), (x + toward * 0.55, y + side * half),
                         2.4, RAIL))
    label = str(el.get("label") or "")
    if label:
        out.append(_text(fr.px(x), fr.py(y) - 14, label, 11, fill=MUTED))


def _draw_signal(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    side = -1.0 if el.get("side", "up") == "up" else 1.0
    dwarf = el.get("kind", "mast") == "dwarf"
    lamps = signal_lamp_kinds(el)          # роли линз по ИСИ РЖД
    active, blink = signal_aspect_lamps(el)  # горящие и мигающий огни
    m = signal_metrics(el)
    head_w, head_h, lens, mast_h = m["head_w"], m["head_h"], m["lens"], m["mast_h"]
    lens *= fr.k

    if dwarf:
        center_y = y + side * (0.1 + head_h / 2)
    else:
        out.append(_line(fr, (x, y), (x, y + side * mast_h), 2.0, "#33475b"))
        center_y = y + side * (mast_h + head_h / 2)

    top = center_y - head_h / 2
    out.append(_rect(fr.px(x - head_w / 2), fr.py(top), head_w * fr.k, head_h * fr.k,
                     "#22303d", "#0d151c", 1.0, rx=2))

    count = max(len(lamps), 1)
    for i, role in enumerate(lamps):
        cy = top + head_h * (i + 0.5) / count
        bright, dim = LENS_COLORS.get(role, LENS_COLORS["green"])
        is_lit = i in active
        if is_lit:
            out.append(f'<circle cx="{_f(fr.px(x))}" cy="{_f(fr.py(cy))}" '
                       f'r="{_f(lens * 2.4)}" fill="{bright}" opacity="0.2"/>')
        if is_lit and i == blink:
            # Мигающий огонь (жёлтый мигающий, верхний мигающий жёлтый,
            # зелёный мигающий, пригласительный лунно-белый мигающий)
            out.append(
                f'<circle cx="{_f(fr.px(x))}" cy="{_f(fr.py(cy))}" '
                f'r="{_f(lens)}" fill="{bright}" stroke="#0d151c" '
                f'stroke-width="0.7"><animate attributeName="opacity" '
                f'values="1;0.15;1" dur="1s" repeatCount="indefinite"/>'
                f'</circle>')
        else:
            out.append(_circle(fr.px(x), fr.py(cy), lens,
                               bright if is_lit else dim, "#0d151c", 0.7))

    # Козырёк — показывает, в какую сторону обращён светофор
    face = -1.0 if el.get("face", "left") == "left" else 1.0
    out.append(_line(fr, (x + face * head_w / 2, center_y),
                     (x + face * (head_w / 2 + 0.26), center_y), 1.8, "#33475b"))
    if not dwarf:
        out.append(_circle(fr.px(x), fr.py(y), 1.7, "#33475b"))

    label = str(el.get("label") or "")
    if label:
        anchor_left = el.get("labelSide", "left") == "left"
        lx = fr.px(x + (-1 if anchor_left else 1) * (head_w / 2 + 0.18))
        out.append(_text(lx, fr.py(center_y) + 4, label, 11, weight="700",
                         anchor="end" if anchor_left else "start", fill=TEXT))


def _draw_limitpost(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    side = -1.0 if el.get("side", "up") == "up" else 1.0
    top = y + side * 0.85
    out.append(_line(fr, (x, y), (x, top), 2.2, "#33475b"))
    out.append(_circle(fr.px(x), fr.py(top), 3.2, "#33475b"))
    label = str(el.get("label") or "")
    if label:
        out.append(_text(fr.px(x), fr.py(top) + (14 if side > 0 else -8), label, 10.5,
                         fill=MUTED))


def _draw_insulation(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    out.append(_line(fr, (x, y - 0.34), (x, y + 0.34), 3.4, "#b23a48"))
    out.append(_circle(fr.px(x - 0.26), fr.py(y), 1.8, "#ffffff", "#b23a48", 1.4))
    out.append(_circle(fr.px(x + 0.26), fr.py(y), 1.8, "#ffffff", "#b23a48", 1.4))
    label = str(el.get("label") or "")
    if label:
        out.append(_text(fr.px(x), fr.py(y) - 12, label, 10.5, fill=MUTED))


def _draw_platform(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    w = float(el.get("w", 10))
    h = float(el.get("h", 0.8))
    freight = el.get("kind", "passenger") != "passenger"
    fill = "#eef1e6" if freight else PLATFORM_FILL
    stroke = "#a8a67f" if freight else PLATFORM_STROKE
    out.append(_rect(fr.px(x), fr.py(y), w * fr.k, h * fr.k, fill, stroke, 1.4, rx=3))
    label = str(el.get("label") or "")
    if label:
        out.append(_text(fr.px(x + w / 2), fr.py(y + h / 2) + 4, label, 11, fill=MUTED))


def _draw_boundary(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    h = float(el.get("h", 6))
    out.append(_line(fr, (x, y - h / 2), (x, y + h / 2), 1.8, "#8b6cc1", "7 5"))
    label = str(el.get("label") or "")
    if label:
        out.append(_text(fr.px(x) + 6, fr.py(y + h / 2) + 15, label, 10.5,
                         anchor="start", fill="#7b5bb5"))


def _draw_arrow(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    length = float(el.get("len", 6))
    sign = 1.0 if el.get("dir", "right") == "right" else -1.0
    tip = (x + sign * length, y)
    out.append(_line(fr, (x, y), tip, 2.2, "#5b6b7c"))
    head = 0.42
    out.append(_poly(fr, [(tip[0] - sign * head, y - head * 0.55),
                          tip,
                          (tip[0] - sign * head, y + head * 0.55)], 2.2, "#5b6b7c"))
    label = str(el.get("label") or "")
    if label:
        above = el.get("labelPos", "above") == "above"
        out.append(_text(fr.px(x + sign * length / 2), fr.py(y) + (-8 if above else 16),
                         label, 11.5, fill=MUTED))


def _draw_text(el, fr, out):
    x, y = float(el["x"]), float(el["y"])
    align = el.get("align", "center")
    anchor = {"left": "start", "center": "middle", "right": "end"}[align]
    value = str(el.get("text") or "")
    lines = value.split("\n") or [""]
    size = float(el.get("size", 14))
    for i, line in enumerate(lines):
        out.append(_text(fr.px(x), fr.py(y) + i * size * 1.35, line, size,
                         anchor=anchor, fill=el.get("color", TEXT),
                         weight="700" if el.get("bold") else "400"))


RENDERERS = {
    "track": _draw_track,
    "switch": _draw_switch,
    "crossing": _draw_crossing,
    "bumper": _draw_bumper,
    "signal": _draw_signal,
    "limitpost": _draw_limitpost,
    "insulation": _draw_insulation,
    "platform": _draw_platform,
    "boundary": _draw_boundary,
    "arrow": _draw_arrow,
    "text": _draw_text,
}


def render_svg(scheme, *, grid=False, frame=False, padding=1.5, zoom=1.0):
    """Собирает SVG-документ по схеме.

    :param grid: рисовать ли сетку подложки
    :param frame: рисовать ли рамку с штампом (название, масштаб, составитель)
    """
    elements = list(scheme.get("elements") or [])
    x0, y0, x1, y1 = geo.scheme_bbox(elements, pad=padding)
    fr = Frame(x0, y0, zoom)
    width = max(80.0, (x1 - x0) * fr.k)
    height = max(60.0, (y1 - y0) * fr.k)
    footer = 54.0 if frame else 0.0

    body = []
    if grid:
        step = fr.k
        gx = x0
        lines = []
        while gx <= x1:
            lines.append(_line(fr, (gx, y0), (gx, y1), 1.0, "#eef2f7"))
            gx += 1
        gy = y0
        while gy <= y1:
            lines.append(_line(fr, (x0, gy), (x1, gy), 1.0, "#eef2f7"))
            gy += 1
        body.append('<g class="grid">' + "".join(lines) + "</g>")

    ordered = sorted(
        enumerate(elements),
        key=lambda pair: (ELEMENT_BY_TYPE.get(pair[1].get("type"), {}).get("z", 50),
                          pair[0]),
    )
    for _, el in ordered:
        drawer = RENDERERS.get(el.get("type"))
        if drawer:
            group = []
            drawer(el, fr, group)
            if group:
                body.append(f'<g data-id="{escape(str(el.get("id", "")))}">'
                            + "".join(group) + "</g>")

    footer_svg = ""
    if frame:
        meta = scheme.get("meta") or {}
        fy = height + 8
        split = fy + footer - 8 - 26
        footer_svg = (
            _rect(0, fy, width, footer - 8, "#ffffff", "#c8d2dc", 1.2)
            + f'<line x1="0" y1="{_f(split)}" x2="{_f(width)}" y2="{_f(split)}" '
              'stroke="#e2e8ef" stroke-width="1"/>'
            + _text(12, fy + 22, meta.get("title", ""), 15, anchor="start", weight="700")
            + _text(width - 12, fy + 22,
                    f"Масштаб: 1 клетка = {_f(meta.get('scale', 5))} м", 11.5,
                    anchor="end", fill=MUTED)
            + _text(12, fy + 42, f"Станция: {meta.get('station') or '—'}    "
                                 f"Код ЕСР: {meta.get('code') or '—'}    "
                                 f"Составил: {meta.get('author') or '—'}",
                    11, anchor="start", fill=MUTED)
        )

    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{_f(width)}" '
        f'height="{_f(height + footer)}" viewBox="0 0 {_f(width)} {_f(height + footer)}">'
        '<style>text{white-space:pre}</style>'
        f'<rect width="100%" height="100%" fill="#ffffff"/>'
        + "".join(body) + footer_svg + "</svg>"
    )
