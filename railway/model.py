"""Нормализация и валидация JSON путевой схемы."""

from __future__ import annotations

import re
import uuid

from .catalog import (ELEMENT_BY_TYPE, LEGACY_PURPOSES, ROUTE_DEFAULTS,
                      ROUTE_FIELDS, SCHEME_DEFAULTS, SCHEME_FIELDS)

SCHEME_VERSION = 1
MAX_ELEMENTS = 4000
MAX_ROUTES = 400
MAX_PATH_POINTS = 2000
MAX_SECTIONS = 500

_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,40}$")
_HEX_RE = re.compile(r"^#[0-9a-fA-F]{3,8}$")


def new_id():
    """Короткий уникальный идентификатор элемента."""
    return uuid.uuid4().hex[:10]


def _as_bool(value):
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)):
        return bool(value)
    return str(value).strip().lower() in ("1", "true", "yes", "on", "да")


def _clamp(value, spec, fallback):
    try:
        num = float(value)
    except (TypeError, ValueError):
        return float(fallback)
    if "min" in spec and num < spec["min"]:
        num = spec["min"]
    if "max" in spec and num > spec["max"]:
        num = spec["max"]
    if isinstance(spec.get("default"), int) and float(spec["default"]).is_integer():
        return int(round(num))
    return round(num, 3)


def coerce_props(type_name, raw):
    """Приводит свойства элемента к схеме каталога (типы, диапазоны, варианты)."""
    spec = ELEMENT_BY_TYPE[type_name]
    raw = raw if isinstance(raw, dict) else {}
    out = {}
    for p in spec["props"]:
        key = p["key"]
        value = raw.get(key, p["default"])
        kind = p["type"]
        if kind == "number":
            out[key] = _clamp(value, p, p["default"])
        elif kind == "bool":
            out[key] = _as_bool(value)
        elif kind == "select":
            allowed = [o["value"] for o in p["options"]]
            value = str(value)
            out[key] = value if value in allowed else p["default"]
        elif kind == "color":
            value = str(value)
            out[key] = value if _HEX_RE.match(value) else p["default"]
        else:
            out[key] = str(value)[:400] if value is not None else ""
    return out


def normalize_element(raw, seen_ids):
    """Проверяет и приводит к канону один элемент схемы."""
    if not isinstance(raw, dict):
        return None
    type_name = raw.get("type")
    if type_name not in ELEMENT_BY_TYPE:
        return None

    el_id = str(raw.get("id") or "")
    if not _ID_RE.match(el_id) or el_id in seen_ids:
        el_id = new_id()
        while el_id in seen_ids:
            el_id = new_id()
    seen_ids.add(el_id)

    try:
        x = float(raw.get("x", 0))
        y = float(raw.get("y", 0))
    except (TypeError, ValueError):
        x = y = 0.0

    element = {
        "id": el_id,
        "type": type_name,
        "x": round(max(-20000.0, min(20000.0, x)), 3),
        "y": round(max(-20000.0, min(20000.0, y)), 3),
    }
    element.update(coerce_props(type_name, raw))
    if type_name == "signal":
        _migrate_signal(element, raw)
    return element


def _migrate_signal(element, raw):
    """Переносит старую сигнализацию схем к типам и показаниям ИСИ.

    До приведения к ИСИ «пригласительным» называли назначение светофора;
    по ИСИ пригласительный сигнал (лунно-белый мигающий огонь, п. 18) —
    это показание входного, маршрутного или выходного светофора.
    """
    legacy = str(raw.get("purpose") or "")
    if legacy in LEGACY_PURPOSES:
        purpose, aspect = LEGACY_PURPOSES[legacy]
        element["purpose"] = purpose
        raw_aspect = str(raw.get("aspect") or "")
        if raw_aspect in ("lunar", "off", ""):
            element["aspect"] = aspect


def normalize_route(raw, seen_ids):
    """Проверяет и приводит к канону один маршрут."""
    if not isinstance(raw, dict):
        return None

    route_id = str(raw.get("id") or "")
    if not _ID_RE.match(route_id) or route_id in seen_ids:
        route_id = new_id()
        while route_id in seen_ids:
            route_id = new_id()
    seen_ids.add(route_id)

    route = {"id": route_id, "auto": _as_bool(raw.get("auto", False))}
    for field in ROUTE_FIELDS:
        value = raw.get(field["key"], field["default"])
        if field["type"] == "select":
            allowed = [o["value"] for o in field["options"]]
            value = str(value)
            route[field["key"]] = value if value in allowed else field["default"]
        else:
            route[field["key"]] = str(value)[:400] if value is not None else ""

    for key in ("signal", "toSignal", "signalLabel"):
        value = str(raw.get(key) or "")
        route[key] = value if _ID_RE.match(value) or key == "signalLabel" else ""
    route["signalLabel"] = route["signalLabel"][:40]

    switches = []
    for item in (raw.get("switches") or [])[:200]:
        if not isinstance(item, dict):
            continue
        element_id = str(item.get("id") or "")
        if not _ID_RE.match(element_id):
            continue
        switches.append({
            "id": element_id,
            "pos": "minus" if item.get("pos") == "minus" else "plus",
        })
    route["switches"] = switches

    hostile = []
    for item in (raw.get("hostile") or [])[:200]:
        item = str(item)
        if _ID_RE.match(item) and item != route_id and item not in hostile:
            hostile.append(item)
    route["hostile"] = hostile

    sections = []
    for item in (raw.get("sections") or [])[:MAX_SECTIONS]:
        item = str(item)[:300]
        if item and item not in sections:
            sections.append(item)
    route["sections"] = sections

    path = []
    for point in (raw.get("path") or [])[:MAX_PATH_POINTS]:
        if isinstance(point, (list, tuple)) and len(point) >= 2:
            try:
                path.append([round(float(point[0]), 2), round(float(point[1]), 2)])
            except (TypeError, ValueError):
                continue
    route["path"] = path
    try:
        route["length"] = round(float(raw.get("length") or 0), 2)
    except (TypeError, ValueError):
        route["length"] = 0.0
    return route


def normalize_scheme(raw):
    """Приводит произвольный словарь к корректной схеме."""
    if not isinstance(raw, dict):
        raw = {}

    raw_meta = raw.get("meta") if isinstance(raw.get("meta"), dict) else {}
    meta = {}
    for field in SCHEME_FIELDS:
        value = raw_meta.get(field["key"], field["default"])
        if field["type"] == "number":
            meta[field["key"]] = _clamp(value, field, field["default"])
        else:
            meta[field["key"]] = str(value)[:400] if value is not None else ""
    if not meta.get("title"):
        meta["title"] = SCHEME_DEFAULTS["title"]

    elements = []
    seen = set()
    raw_elements = raw.get("elements")
    if isinstance(raw_elements, list):
        for item in raw_elements[:MAX_ELEMENTS]:
            element = normalize_element(item, seen)
            if element:
                elements.append(element)

    view = raw.get("view") if isinstance(raw.get("view"), dict) else {}

    routes = []
    seen_routes = set()
    raw_routes = raw.get("routes")
    if isinstance(raw_routes, list):
        for item in raw_routes[:MAX_ROUTES]:
            route = normalize_route(item, seen_routes)
            if route:
                routes.append(route)

    hidden = []
    for item in (raw.get("hiddenRoutes") or [])[:400]:
        item = str(item)[:200]
        if item and item not in hidden:
            hidden.append(item)

    section_names = {}
    raw_names = raw.get("sectionNames")
    if isinstance(raw_names, dict):
        for key, value in list(raw_names.items())[:MAX_SECTIONS]:
            name = str(value or "").strip()[:40]
            if name:
                section_names[str(key)[:300]] = name

    return {
        "version": SCHEME_VERSION,
        "meta": meta,
        "view": {
            "grid": _as_bool(view.get("grid", True)),
            "x": round(float(view.get("x", 0) or 0), 2),
            "y": round(float(view.get("y", 0) or 0), 2),
            "zoom": round(max(0.2, min(4.0, float(view.get("zoom", 1) or 1))), 3),
        },
        "elements": elements,
        "routes": routes,
        "hiddenRoutes": hidden,
        "sectionNames": section_names,
    }


def blank_scheme(title="Новая схема станции"):
    """Пустая схема с заполненной карточкой."""
    meta = dict(SCHEME_DEFAULTS)
    meta["title"] = title
    return normalize_scheme({"meta": meta, "elements": [], "routes": [],
                             "hiddenRoutes": [], "sectionNames": {}})


def make_element(type_name, x=0, y=0, **props):
    """Создаёт новый элемент заданного типа (для серверных сценариев)."""
    element = {"id": new_id(), "type": type_name, "x": x, "y": y}
    element.update(coerce_props(type_name, props))
    return element
