"""Генератор технического задания (ТЗ) для агента SimulEDU.

Модуль превращает JSON путевой схемы станции в структурированное ТЗ на
``simuledu_tz``: перечень основного оборудования (пути, стрелочные переводы,
светофоры, изолирующие стыки, маршруты и участки), достаточный для того,
чтобы агент построил минимальную схему в SimulEDU, повторяющую основное
оборудование станции.

Формат ТЗ — словарь (JSON) с версией, заказом, оборудованием, связями и
требованиями к минимальной схеме. Отдельно :func:`to_text` строит
человекочитаемую запись ТЗ для окна просмотра / передачи агенту.

Модуль не зависит от Flask и БД: вход — словарь схемы (после
``model.normalize_scheme``), выход — словарь ТЗ. Если формат проекта
SimulEDU не известен, агент получает нейтральные ключи и русские подписи.
"""

from __future__ import annotations

from .model import normalize_scheme

TZ_VERSION = "1.0"

#: Типы элементов схемы, входящие в ТЗ, и их роль
EQUIPMENT_SCOPE = (
    "track",
    "switch",
    "signal",
    "insulation",
    "limitpost",
    "crossing",
    "bumper",
)

#: Оформление и прочие сооружения, не входящие в основное оборудование
SECONDARY_TYPES = ("platform", "boundary")

#: Полная запись типов (для отчёта о пропущенных элементах)
TEXT_TYPES = ("arrow", "text")


def _as_float(value, default=0.0):
    try:
        return float(value)
    except (TypeError, ValueError):
        return default


def _as_int(value, default=0):
    try:
        return int(round(float(value)))
    except (TypeError, ValueError):
        return default


def _number_key(raw):
    text = str(raw or "").strip()
    digits = "".join(ch for ch in text if ch.isdigit())
    if digits:
        return (0, int(digits), text)
    return (1, 0, text)


def _signal_sort_key(element):
    label = str(element.get("label", "") or "").strip()
    return (label.upper(), label, str(element.get("id", "")))


def _switch_key(element):
    return _number_key(element.get("number", ""))


def _track_sort_key(element):
    label = str(element.get("label", "") or "").strip()
    if label:
        return (0, label, _as_float(element.get("y")), _as_float(element.get("x")))
    return (1, "", _as_float(element.get("y")), _as_float(element.get("x")))


def _track_names(scheme):
    """Имена путей: по номеру (label), иначе по индексу."""
    names = {}
    tracks = [el for el in scheme["elements"] if el.get("type") == "track"]
    for index, track in enumerate(tracks):
        label = str(track.get("label", "") or "").strip()
        names[track.get("id", "")] = label or ("путь %d" % (index + 1))
    return names


def _element_name(element):
    t = element.get("type")
    if t == "switch":
        number = str(element.get("number", "") or "").strip()
        return number or "стрелка"
    if t == "signal":
        label = str(element.get("label", "") or "").strip()
        return label or "светофор"
    return str(element.get("id", "") or "")


def _route_sections(route, section_names):
    names = []
    for key in (route.get("sections") or []):
        key_text = str(key)
        names.append(section_names.get(key_text, key_text))
    return names


def _topology(elements, track_names):
    """Связи путевого развития: пути, стрелки, стыки и привязка друг к другу."""
    tracks = []
    for el in sorted(
        [e for e in elements if e.get("type") == "track"],
        key=_track_sort_key,
    ):
        tracks.append({
            "id": el.get("id", ""),
            "name": track_names.get(el.get("id", ""), ""),
            "kind": el.get("kind", "station"),
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
            "lengthCells": _as_int(el.get("len", 10), 10),
            "dashed": bool(el.get("dashed", False)),
        })

    switches = []
    for el in sorted(
        [e for e in elements if e.get("type") == "switch"],
        key=_switch_key,
    ):
        switches.append({
            "id": el.get("id", ""),
            "number": str(el.get("number", "") or "").strip() or "без номера",
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
            "hand": el.get("hand", "right"),
            "branch": el.get("branch", "down"),
            "position": el.get("pos", "plus"),
            "kind": el.get("kind", "ordinary"),
            "mark": el.get("mark", "1/9"),
            "lenCells": _as_int(el.get("len", 3), 3),
            "riseCells": _as_int(el.get("rise", 1), 1),
        })

    signals = []
    for el in sorted(
        [e for e in elements if e.get("type") == "signal"],
        key=_signal_sort_key,
    ):
        signals.append({
            "id": el.get("id", ""),
            "label": str(el.get("label", "") or "").strip() or "С",
            "purpose": el.get("purpose", "выходной"),
            "kind": el.get("kind", "mast"),
            "face": el.get("face", "left"),
            "aspect": el.get("aspect", "green"),
            "lunar": bool(el.get("lunar", False)),
            "blink": bool(el.get("blink", False)),
            "track": str(el.get("track", "") or "").strip(),
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
        })

    insulation = []
    for index, el in enumerate(elements):
        if el.get("type") != "insulation":
            continue
        insulation.append({
            "id": el.get("id", ""),
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
            "index": index + 1,
        })

    crossings = []
    for el in elements:
        if el.get("type") != "crossing":
            continue
        crossings.append({
            "id": el.get("id", ""),
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
            "lenCells": _as_int(el.get("len", 3), 3),
            "riseCells": _as_int(el.get("rise", 1), 1),
            "dir": el.get("dir", "down"),
        })

    bumpers = []
    for el in elements:
        if el.get("type") != "bumper":
            continue
        bumpers.append({
            "id": el.get("id", ""),
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
            "dir": el.get("dir", "right"),
            "label": str(el.get("label", "") or "").strip(),
        })

    limitposts = []
    for el in elements:
        if el.get("type") != "limitpost":
            continue
        limitposts.append({
            "id": el.get("id", ""),
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
            "side": el.get("side", "up"),
            "label": str(el.get("label", "") or "").strip(),
        })

    return {
        "tracks": tracks,
        "switches": switches,
        "signals": signals,
        "insulation": insulation,
        "crossings": crossings,
        "bumpers": bumpers,
        "limitposts": limitposts,
    }


def _routes_info(scheme, section_names, track_names):
    routes = []
    for route in sorted(
        scheme.get("routes") or [],
        key=lambda item: _number_key(item.get("number") or item.get("name", "")),
    ):
        from_track = str(route.get("fromTrack", "") or "").strip()
        to_track = str(route.get("toTrack", "") or "").strip()
        switches = []
        for item in (route.get("switches") or []):
            if not isinstance(item, dict):
                continue
            switches.append({
                "id": str(item.get("id", "") or ""),
                "position": "minus" if item.get("pos") == "minus" else "plus",
            })
        routes.append({
            "id": route.get("id", ""),
            "number": str(route.get("number", "") or "").strip(),
            "name": str(route.get("name", "") or "").strip(),
            "kind": route.get("kind", "train"),
            "type": route.get("type", "receive"),
            "direction": route.get("direction", "odd"),
            "aspect": route.get("aspect", "green"),
            "signal": str(route.get("signal", "") or ""),
            "toSignal": str(route.get("toSignal", "") or ""),
            "fromTrack": from_track,
            "toTrack": to_track,
            "switches": switches,
            "sections": _route_sections(route, section_names),
            "hostile": list(route.get("hostile") or []),
            "note": str(route.get("note", "") or "").strip(),
        })
    return routes


def build_tz(scheme):
    """Собирает словарь ТЗ оборудования для агента SimulEDU."""
    scheme = normalize_scheme(scheme)
    elements = scheme["elements"]
    meta = scheme["meta"]
    section_names = scheme.get("sectionNames") or {}
    track_names = _track_names(scheme)

    topology = _topology(elements, track_names)
    routes = _routes_info(scheme, section_names, track_names)
    counts = {
        "tracks": len(topology["tracks"]),
        "switches": len(topology["switches"]),
        "signals": len(topology["signals"]),
        "insulation": len(topology["insulation"]),
        "crossings": len(topology["crossings"]),
        "bumpers": len(topology["bumpers"]),
        "limitposts": len(topology["limitposts"]),
        "routes": len(routes),
    }
    other = {}
    for el in elements:
        t = el.get("type")
        if t not in EQUIPMENT_SCOPE and t not in SECONDARY_TYPES and t not in TEXT_TYPES:
            other[t] = other.get(t, 0) + 1

    warnings = []
    if not topology["switches"]:
        warnings.append("В схеме нет стрелочных переводов — минимальная схема будет "
                        "состоять только из путей и светофоров")
    if not routes:
        warnings.append("В схеме нет маршрутов — агенту нужно задать маршруты вручную "
                        "или пересчитать их в редакторе")
    if not meta.get("station"):
        warnings.append("Не указано название станции в карточке схемы")
    if not meta.get("scale"):
        warnings.append("Не указан масштаб схемы (метров в клетке)")

    return {
        "version": TZ_VERSION,
        "kind": "simuledu_equipment_tz",
        "purpose": (
            "Минимальная схема станции в SimulEDU, повторяющая основное "
            "оборудование: пути, стрелочные переводы, светофоры, изолирующие "
            "стыки и маршруты"
        ),
        "station": {
            "title": meta.get("title", ""),
            "station": meta.get("station", ""),
            "code": meta.get("code", ""),
            "scale": meta.get("scale", 5.0),
            "author": meta.get("author", ""),
            "notes": meta.get("notes", ""),
            "grid": scheme.get("view", {}).get("grid", True),
        },
        "scope": {
            "include": list(EQUIPMENT_SCOPE),
            "exclude": list(SECONDARY_TYPES) + list(TEXT_TYPES),
            "minimal": True,
            "comment": (
                "В ТЗ входит только основное оборудование. Декоративные "
                "элементы (платформы, границы станции, стрелки направления, "
                "надписи) в минимальную схему не включаются."
            ),
        },
        "equipment": {
            "tracks": topology["tracks"],
            "switches": topology["switches"],
            "signals": topology["signals"],
            "insulation": topology["insulation"],
            "crossings": topology["crossings"],
            "bumpers": topology["bumpers"],
            "limitposts": topology["limitposts"],
        },
        "routes": routes,
        "counts": counts,
        "warnings": warnings,
        "sections": dict(section_names),
        "metadata": {
            "elementCount": len(elements),
            "unknownTypes": other,
            "routeCount": len(routes),
        },
    }


def to_text(tz):
    """Человекочитаемая запись ТЗ для окна просмотра / передачи агенту."""
    station = tz.get("station", {})
    counts = tz.get("counts", {})
    lines = []
    lines.append("ТЕХНИЧЕСКОЕ ЗАДАНИЕ (SimulEDU)")
    lines.append("=" * 40)
    lines.append("Схема: %s" % (station.get("title") or "—"))
    lines.append("Станция: %s%s" % (
        station.get("station") or "—",
        (" (код ЕСР %s)" % station["code"]) if station.get("code") else ""))
    lines.append("Масштаб: %s м/клетка" % station.get("scale", 5.0))
    lines.append("Составил: %s" % (station.get("author") or "—"))
    if station.get("notes"):
        lines.append("Примечания: %s" % station["notes"])
    lines.append("")
    lines.append("НАЗНАЧЕНИЕ")
    lines.append("  Построить в SimulEDU минимальную схему станции, повторяющую "
                 "основное оборудование схемы.")
    lines.append("  Состав: пути (%d), стрелки (%d), светофоры (%d), "
                 "изостыки (%d), переезды (%d), упоры (%d), предельные "
                 "столбики (%d), маршруты (%d)." % (
                     counts.get("tracks", 0), counts.get("switches", 0),
                     counts.get("signals", 0), counts.get("insulation", 0),
                     counts.get("crossings", 0), counts.get("bumpers", 0),
                     counts.get("limitposts", 0), counts.get("routes", 0)))
    lines.append("")
    lines.append("ЧТО ВКЛЮЧИТЬ")
    for item in tz.get("scope", {}).get("include", []):
        lines.append("  - %s" % item)
    lines.append("ЧТО НЕ ВКЛЮЧАТЬ")
    for item in tz.get("scope", {}).get("exclude", []):
        lines.append("  - %s" % item)
    lines.append("")
    equipment = tz.get("equipment", {})
    lines.append("ПУТИ (%d)" % len(equipment.get("tracks", [])))
    for track in equipment.get("tracks", []):
        lines.append("  - %s [%s]: x=%s, y=%s, длина=%s клеток" % (
            track.get("name") or track.get("id"),
            track.get("kind", ""),
            track.get("x"), track.get("y"), track.get("lengthCells")))
    lines.append("")
    lines.append("СТРЕЛОЧНЫЕ ПЕРЕВОДЫ (%d)" % len(equipment.get("switches", [])))
    for sw in equipment.get("switches", []):
        lines.append("  - №%s: направление %s, отклонение %s, положение %s, "
                     "марка %s, len=%s, rise=%s" % (
                         sw.get("number"), sw.get("hand"), sw.get("branch"),
                         sw.get("position"), sw.get("mark"),
                         sw.get("lenCells"), sw.get("riseCells")))
    lines.append("")
    lines.append("СВЕТОФОРЫ (%d)" % len(equipment.get("signals", [])))
    for signal in equipment.get("signals", []):
        extra = []
        if signal.get("lunar"):
            extra.append("лунный огонь")
        if signal.get("blink"):
            extra.append("мигание")
        lines.append("  - %s: назначение %s, тип %s, сторона %s, показание %s%s" % (
            signal.get("label"), signal.get("purpose"), signal.get("kind"),
            signal.get("face"), signal.get("aspect"),
            (" (%s)" % ", ".join(extra)) if extra else ""))
    lines.append("")
    lines.append("ИЗОЛИРУЮЩИЕ СТЫКИ (%d)" % len(equipment.get("insulation", [])))
    for item in equipment.get("insulation", []):
        lines.append("  - #%d: x=%s, y=%s" % (
            item.get("index"), item.get("x"), item.get("y")))
    lines.append("")
    if equipment.get("crossings"):
        lines.append("ПЕРЕСЕЧЕНИЯ (%d)" % len(equipment["crossings"]))
        for item in equipment["crossings"]:
            lines.append("  - x=%s, y=%s, len=%s, rise=%s, dir=%s" % (
                item.get("x"), item.get("y"), item.get("lenCells"),
                item.get("riseCells"), item.get("dir")))
        lines.append("")
    if equipment.get("bumpers"):
        lines.append("УПОРЫ (%d)" % len(equipment["bumpers"]))
        for item in equipment["bumpers"]:
            lines.append("  - x=%s, y=%s, dir=%s%s" % (
                item.get("x"), item.get("y"), item.get("dir"),
                (" (%s)" % item["label"]) if item.get("label") else ""))
        lines.append("")
    if equipment.get("limitposts"):
        lines.append("ПРЕДЕЛЬНЫЕ СТОЛБИКИ (%d)" % len(equipment["limitposts"]))
        for item in equipment["limitposts"]:
            lines.append("  - x=%s, y=%s, сторона=%s%s" % (
                item.get("x"), item.get("y"), item.get("side"),
                (" (%s)" % item["label"]) if item.get("label") else ""))
        lines.append("")
    lines.append("МАРШРУТЫ (%d)" % len(tz.get("routes", [])))
    for route in tz.get("routes", []):
        switches = ", ".join("%s:%s" % (s.get("id"), s.get("position"))
                             for s in route.get("switches", []))
        lines.append("  - %s %s: светофор %s -> %s, пути %s -> %s, "
                     "стрелки [%s], участки [%s]" % (
                         route.get("number"), route.get("name"),
                         route.get("signal"), route.get("toSignal") or "—",
                         route.get("fromTrack") or "—",
                         route.get("toTrack") or "—",
                         switches,
                         ", ".join(route.get("sections", []))))
    warnings = tz.get("warnings", [])
    if warnings:
        lines.append("")
        lines.append("ПРЕДУПРЕЖДЕНИЯ")
        for warning in warnings:
            lines.append("  ! %s" % warning)
    lines.append("")
    lines.append("ДАННЫЕ")
    lines.append("  Полное ТЗ в JSON доступно рядом (кнопка «Скачать ТЗ (JSON)»).")
    return "\n".join(lines) + "\n"


def generate(scheme):
    """Возвращает словарь для HTTP-ответа с ТЗ и его текстовой проекцией."""
    tz = build_tz(scheme)
    scheme = normalize_scheme(scheme)
    title = (scheme["meta"].get("title") or "station")
    return {
        "tz": tz,
        "text": to_text(tz),
        "filename": "tz-simuledu-%s.json" % _safe_slug(title),
        "counts": tz["counts"],
        "warnings": tz["warnings"],
    }


def _safe_slug(text):
    out = []
    for ch in str(text):
        if ch.isascii() and (ch.isalnum() or ch in "-_"):
            out.append(ch)
        elif ch.isalnum():
            out.append(ch)
        else:
            out.append("-")
    slug = "".join(out).strip("-")[:60]
    return slug or "station"
