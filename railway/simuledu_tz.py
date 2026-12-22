"""Генератор ТЗ примитивных технических устройств для агента SimulEDU.

Модуль сводит путевую схему станции к перечню примитивных технических
устройств, из которых агент строит минимальную схему в SimulEDU:

* стрелочный перевод → сервопривод Arduino (углы ``+``/``−``, пин, EEPROM);
* светофор → набор светодиодов (красный, жёлтый, зелёный, лунный) на
  Arduino-пинах или выводах модуля PCF8574;
* управление стрелками → переключатель/вход Arduino;
* пути, изостыки, пересечения, упоры, предельные столбики → соответствующие
  простые элементы схемы без декоративных объектов.

Модуль не зависит от Flask и БД: вход — словарь схемы (после
``normalize_scheme``), выход — словарь ТЗ. Пины и параметры устройств берутся
из общего плана ``railway.arduino_gen.plan_station``, поэтому ТЗ согласовано
с генерируемым Arduino-скетчем.
"""

from __future__ import annotations

from . import arduino_gen
from .model import normalize_scheme

TZ_VERSION = "2.0"

#: Типы примитивных устройств, которые должны быть в минимальной схеме
PRIMITIVE_TYPES = (
    "arduino",     # контроллер
    "servo",       # сервопривод стрелочного перевода
    "toggle",      # переключатель/вход управления стрелкой
    "led",         # светодиод — огонь светофора
    "pcf8574",     # расширитель выводов I2C для светодиодов
    "track",       # путь (отрезок)
    "insulation",  # изолирующий стык
    "crossing",    # глухое пересечение
    "bumper",      # упор
    "limitpost",   # предельный столбик
)

#: Декоративные элементы схемы — в минимальную схему не включаются
EXCLUDED_TYPES = ("platform", "boundary", "arrow", "text")

#: Огни LayoutSigns/render_svg: 0 — красный, 1 — жёлтый, 2 — зелёный,
#: 3 — лунный (если у светофора включён лунный огонь)
LAMP_COLORS = {
    0: {"key": "red", "label": "красный", "hex": "#e02b2b"},
    1: {"key": "yellow", "label": "жёлтый", "hex": "#f0a92a"},
    2: {"key": "green", "label": "зелёный", "hex": "#1f9d55"},
    3: {"key": "lunar", "label": "лунный", "hex": "#8fc6f0"},
}


class SimulEduTzError(ValueError):
    """Ошибка построения ТЗ (например, конфликт пинов в плане Arduino)."""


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


def _track_names(scheme):
    names = {}
    tracks = [el for el in scheme["elements"] if el.get("type") == "track"]
    for index, track in enumerate(tracks):
        label = str(track.get("label", "") or "").strip()
        names[track.get("id", "")] = label or ("путь %d" % (index + 1))
    return names


def _track_sort_key(element):
    label = str(element.get("label", "") or "").strip()
    if label:
        return (0, label, _as_float(element.get("y")), _as_float(element.get("x")))
    return (1, "", _as_float(element.get("y")), _as_float(element.get("x")))


def _active_lamps_for_aspect(aspect, lamp_count):
    if aspect == "red":
        return [0]
    if aspect == "yellow":
        return [1]
    if aspect == "green":
        return [2]
    if aspect == "lunar":
        return [3] if lamp_count > 3 else [2]
    if aspect == "off":
        return []
    return [2]


def _signal_meta(elements):
    return {el.get("id", ""): el for el in elements
            if el.get("type") == "signal"}


def _plan_devices(scheme, sw_mode):
    try:
        return arduino_gen.plan_station(
            scheme, sw_mode=sw_mode, signal_mode="auto", allow_empty=True)
    except arduino_gen.ArduinoGenError as error:
        raise SimulEduTzError(str(error)) from error


def _servos_and_toggles(plan):
    servos = []
    ids = []
    for arrow in plan["arrows"]:
        sid = "servo_%d" % (arrow["index"] + 1)
        ids.append(sid)
        servos.append({
            "id": sid,
            "type": "servo",
            "name": "Сервопривод стрелки №%s" % arrow["number"],
            "railwayDevice": {
                "type": "switch",
                "id": arrow["id"],
                "number": arrow["number"],
            },
            "controller": "arduino_1",
            "pin": arrow["servoPin"],
            "straightAngle": arrow["strAngle"],
            "turningAngle": arrow["trnAngle"],
            "eepromStateAddress": arrow["eepromState"],
            "eepromStraightAddress": arrow["eepromStr"],
            "eepromTurningAddress": arrow["eepromTrn"],
            "commands": {
                "plus": {"position": "plus", "angle": arrow["strAngle"]},
                "minus": {"position": "minus", "angle": arrow["trnAngle"]},
            },
        })

    toggles = []
    if servos:
        if plan["swMode"] == "toggle":
            toggles.append({
                "id": "toggle_1",
                "type": "toggle",
                "name": "Общий переключатель стрелок",
                "controller": "arduino_1",
                "pin": plan["swPin"],
                "mode": "INPUT_PULLUP",
                "levels": {"HIGH": "plus", "LOW": "minus"},
                "controls": ids,
            })
        else:
            for arrow in plan["arrows"]:
                toggles.append({
                    "id": "toggle_%d" % (arrow["index"] + 1),
                    "type": "toggle",
                    "name": "Переключатель стрелки №%s" % arrow["number"],
                    "controller": "arduino_1",
                    "pin": arrow["swPin"],
                    "mode": "INPUT_PULLUP",
                    "levels": {"HIGH": "plus", "LOW": "minus"},
                    "controls": ["servo_%d" % (arrow["index"] + 1)],
                })
    return servos, toggles


def _pcf_devices(plan):
    modules = []
    for module in plan["pcfModules"]:
        modules.append({
            "id": "pcf%d" % module["index"],
            "type": "pcf8574",
            "name": "Модуль расширения PCF8574 #%d" % module["index"],
            "address": "0x%02X" % module["address"],
            "addressValue": module["address"],
            "controller": "arduino_1",
            "i2c": {"sda": 18, "scl": 19},
            "outputs": 8,
        })
    return modules


def _leds_and_signals(plan, elements):
    signal_meta = _signal_meta(elements)
    leds = []
    signal_groups = []
    by_signal_id = {}
    for signal in plan["signals"]:
        group_id = "signal_%d" % (signal["index"] + 1)
        source = signal_meta.get(signal.get("id", ""), {})
        active = set(signal.get("activeLamps") or [])
        led_ids = []
        for lamp in signal["lamps"]:
            lamp_index = lamp["lamp"]
            color = LAMP_COLORS.get(
                lamp_index, {"key": "lamp%d" % lamp_index,
                             "label": "огонь %d" % lamp_index, "hex": "#ffffff"})
            led_id = "led_%d_%d" % (signal["index"] + 1, lamp_index)
            led_ids.append(led_id)
            led = {
                "id": led_id,
                "type": "led",
                "name": "Светодиод: светофор %s, %s огонь" % (
                    signal["label"], color["label"]),
                "railwayDevice": {
                    "type": "signal",
                    "id": signal.get("id", ""),
                    "label": signal["label"],
                    "purpose": source.get("purpose", ""),
                },
                "signalId": group_id,
                "lampIndex": lamp_index,
                "color": color["key"],
                "colorLabel": color["label"],
                "colorHex": color["hex"],
                "activeLow": True,
                "initialState": "on" if lamp_index in active else "off",
                "controller": "arduino_1" if lamp["mode"] == "arduino" else "pcf%d" % lamp["module"],
                "pin": lamp["pin"],
            }
            if lamp["mode"] == "arduino":
                led["arduinoPin"] = lamp["pin"]
            else:
                led["pcfModule"] = "pcf%d" % lamp["module"]
                led["pcfAddress"] = "0x%02X" % lamp["address"]
                led["pcfPin"] = lamp["pin"]
            leds.append(led)
        group = {
            "id": group_id,
            "type": "signal_group",
            "name": "Светофор %s" % signal["label"],
            "railwayDevice": {"type": "signal", "id": signal.get("id", ""),
                              "label": signal["label"]},
            "label": signal["label"],
            "purpose": source.get("purpose", ""),
            "kind": source.get("kind", ""),
            "face": source.get("face", ""),
            "aspect": signal["aspect"],
            "lampCount": signal["lampCount"],
            "activeLamps": list(active),
            "ledIds": led_ids,
            "controller": "Svetofor (LayoutSigns)",
        }
        signal_groups.append(group)
        by_signal_id[signal.get("id", "")] = group
    return leds, signal_groups, by_signal_id


def _track_devices(scheme):
    names = _track_names(scheme)
    scale = _as_float(scheme["meta"].get("scale"), 5.0)
    tracks = []
    for index, el in enumerate(sorted(
        [e for e in scheme["elements"] if e.get("type") == "track"],
        key=_track_sort_key,
    )):
        length_cells = _as_int(el.get("len", 10), 10)
        tracks.append({
            "id": "track_%d" % (index + 1),
            "type": "track",
            "name": "Путь %s" % names.get(el.get("id", ""), index + 1),
            "railwayDevice": {"type": "track", "id": el.get("id", "")},
            "kind": el.get("kind", "station"),
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
            "lengthCells": length_cells,
            "lengthMeters": round(length_cells * scale, 2),
        })
    return tracks


def _simple_devices(scheme):
    elements = scheme["elements"]
    insulation = []
    for index, el in enumerate(elements):
        if el.get("type") != "insulation":
            continue
        insulation.append({
            "id": "insulation_%d" % (len(insulation) + 1),
            "type": "insulation",
            "name": "Изолирующий стык #%d" % (len(insulation) + 1),
            "railwayDevice": {"type": "insulation", "id": el.get("id", "")},
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
            "order": index + 1,
        })
    crossings = []
    for el in elements:
        if el.get("type") != "crossing":
            continue
        crossings.append({
            "id": "crossing_%d" % (len(crossings) + 1),
            "type": "crossing",
            "name": "Пересечение #%d" % (len(crossings) + 1),
            "railwayDevice": {"type": "crossing", "id": el.get("id", "")},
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
            "id": "bumper_%d" % (len(bumpers) + 1),
            "type": "bumper",
            "name": "Упор #%d" % (len(bumpers) + 1),
            "railwayDevice": {"type": "bumper", "id": el.get("id", "")},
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
            "id": "limitpost_%d" % (len(limitposts) + 1),
            "type": "limitpost",
            "name": "Предельный столбик #%d" % (len(limitposts) + 1),
            "railwayDevice": {"type": "limitpost", "id": el.get("id", "")},
            "x": _as_float(el.get("x")),
            "y": _as_float(el.get("y")),
            "side": el.get("side", "up"),
            "label": str(el.get("label", "") or "").strip(),
        })
    return insulation, crossings, bumpers, limitposts


def _route_actions(route, arrows_by_id, signal_groups_by_source_id,
                   signal_groups_by_id, leds_by_id):
    actions = []
    for item in (route.get("switches") or []):
        if not isinstance(item, dict):
            continue
        arrow = arrows_by_id.get(str(item.get("id", "")))
        if not arrow:
            continue
        position = "minus" if item.get("pos") == "minus" else "plus"
        angle = arrow["trnAngle"] if position == "minus" else arrow["strAngle"]
        actions.append({
            "device": "servo_%d" % (arrow["index"] + 1),
            "type": "servo",
            "command": "setAngle",
            "position": position,
            "value": angle,
        })
    group = signal_groups_by_source_id.get(str(route.get("signal", "")))
    if group is None:
        group = signal_groups_by_id.get(str(route.get("signal", "")))
    if group:
        active = set(_active_lamps_for_aspect(route.get("aspect", "green"),
                                              group["lampCount"]))
        for led_id in group["ledIds"]:
            led = leds_by_id.get(led_id)
            if not led:
                continue
            actions.append({
                "device": led_id,
                "type": "led",
                "command": "setState",
                "state": "on" if led["lampIndex"] in active else "off",
            })
    return actions


def build_tz(scheme, sw_mode="toggle"):
    """Собирает ТЗ примитивных устройств для агента SimulEDU."""
    scheme = normalize_scheme(scheme)
    elements = scheme["elements"]
    meta = scheme["meta"]
    plan = _plan_devices(scheme, sw_mode)

    servos, toggles = _servos_and_toggles(plan)
    pcf_modules = _pcf_devices(plan)
    leds, signal_groups, groups_by_source = _leds_and_signals(plan, elements)
    tracks = _track_devices(scheme)
    insulation, crossings, bumpers, limitposts = _simple_devices(scheme)

    controller = {
        "id": "arduino_1",
        "type": "arduino",
        "name": "Контроллер Arduino",
        "board": "Arduino Nano/Uno (ATmega328P)",
        "swMode": plan["swMode"],
        "swPin": plan["swPin"],
        "eepromInitKey": 340,
        "eepromInitValue": 350,
    }
    if pcf_modules:
        controller["i2c"] = {"sda": 18, "scl": 19}

    leds_by_id = {led["id"]: led for led in leds}
    groups_by_id = {group["id"]: group for group in signal_groups}
    arrows_by_id = {arrow["id"]: arrow for arrow in plan["arrows"]}

    routes = []
    for route in sorted(
        scheme.get("routes") or [],
        key=lambda item: _number_key(item.get("number") or item.get("name", "")),
    ):
        group = groups_by_source.get(str(route.get("signal", "")))
        routes.append({
            "id": route.get("id", ""),
            "number": str(route.get("number", "") or "").strip(),
            "name": str(route.get("name", "") or "").strip(),
            "kind": route.get("kind", "train"),
            "type": route.get("type", "receive"),
            "direction": route.get("direction", "odd"),
            "aspect": route.get("aspect", "green"),
            "signalGroupId": group["id"] if group else "",
            "signalLabel": group["label"] if group else "",
            "fromTrack": str(route.get("fromTrack", "") or "").strip(),
            "toTrack": str(route.get("toTrack", "") or "").strip(),
            "sections": [str(s) for s in (route.get("sections") or [])],
            "hostile": list(route.get("hostile") or []),
            "actions": _route_actions(
                route, arrows_by_id, groups_by_source, groups_by_id, leds_by_id),
        })

    excluded = {name: 0 for name in EXCLUDED_TYPES}
    for el in elements:
        t = el.get("type")
        if t in excluded:
            excluded[t] += 1

    counts = {
        "devices": 0,
        "servos": len(servos),
        "toggles": len(toggles),
        "leds": len(leds),
        "pcfModules": len(pcf_modules),
        "signalControllers": len(signal_groups),
        "tracks": len(tracks),
        "insulation": len(insulation),
        "crossings": len(crossings),
        "bumpers": len(bumpers),
        "limitposts": len(limitposts),
        "routes": len(routes),
        # совместимость с прежними ключами
        "switches": len(servos),
        "signals": len(signal_groups),
    }
    devices = ([controller] + servos + toggles + pcf_modules + leds
               + tracks + insulation + crossings + bumpers + limitposts)
    counts["devices"] = len(devices)

    warnings = []
    if not servos:
        warnings.append("В схеме нет стрелочных переводов — сервоприводы не требуются")
    if not leds:
        warnings.append("В схеме нет светофоров — светодиоды не требуются")
    if not routes:
        warnings.append("В схеме нет маршрутов — агенту нужно задать маршруты вручную")
    if not meta.get("station"):
        warnings.append("Не указано название станции в карточке схемы")

    primitives = {
        "controller": controller,
        "servos": servos,
        "toggles": toggles,
        "pcfModules": pcf_modules,
        "leds": leds,
        "signalGroups": signal_groups,
        "tracks": tracks,
        "insulation": insulation,
        "crossings": crossings,
        "bumpers": bumpers,
        "limitposts": limitposts,
    }

    return {
        "version": TZ_VERSION,
        "kind": "simuledu_primitive_devices_tz",
        "purpose": (
            "Минимальная схема станции в SimulEDU, собранная из примитивных "
            "технических устройств: сервоприводы стрелок, светодиоды огней "
            "светофоров, переключатели, модули PCF8574 и простые элементы пути"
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
            "include": list(PRIMITIVE_TYPES),
            "exclude": list(EXCLUDED_TYPES),
            "minimal": True,
            "comment": (
                "ТЗ сведено к примитивным устройствам: стрелка — сервопривод "
                "Arduino, светофор — светодиоды (Arduino или PCF8574), "
                "декоративные элементы не включаются."
            ),
        },
        "controller": controller,
        "primitives": primitives,
        "devices": devices,
        "routes": routes,
        "counts": counts,
        "warnings": warnings,
        "excluded": excluded,
        "metadata": {
            "elementCount": len(elements),
            "routeCount": len(routes),
        },
    }


def _action_text(action):
    if action.get("type") == "servo":
        return "%s=%s(%s°)" % (
            action.get("device"), action.get("position"), action.get("value"))
    return "%s=%s" % (action.get("device"), action.get("state"))


def to_text(tz):
    """Человекочитаемая запись ТЗ примитивных устройств."""
    station = tz.get("station", {})
    counts = tz.get("counts", {})
    prim = tz.get("primitives", {})
    lines = []
    lines.append("ТЕХНИЧЕСКОЕ ЗАДАНИЕ (SimulEDU): ПРИМИТИВНЫЕ УСТРОЙСТВА")
    lines.append("=" * 52)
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
    lines.append("  Построить в SimulEDU минимальную схему из примитивных "
                 "технических устройств, повторяющую основное оборудование станции.")
    lines.append("  Устройств: всего %d (сервоприводов %d, светодиодов %d, "
                 "переключателей %d, PCF8574 %d, маршрутов %d)." % (
                     counts.get("devices", 0), counts.get("servos", 0),
                     counts.get("leds", 0), counts.get("toggles", 0),
                     counts.get("pcfModules", 0), counts.get("routes", 0)))
    controller = tz.get("controller", {})
    lines.append("")
    lines.append("КОНТРОЛЛЕР")
    lines.append("  - %s: %s, тип %s" % (
        controller.get("id"), controller.get("name"),
        controller.get("board")))
    lines.append("    переключатели стрелок: режим %s, SW_PIN=%s" % (
        controller.get("swMode"), controller.get("swPin")))
    if controller.get("i2c"):
        lines.append("    I2C: SDA=%s, SCL=%s" % (
            controller["i2c"].get("sda"), controller["i2c"].get("scl")))
    lines.append("")

    servos = prim.get("servos", [])
    lines.append("СЕРВОПРИВОДЫ СТРЕЛОК (%d)" % len(servos))
    for servo in servos:
        lines.append("  - %s: %s; пин=%s, «+»=%s°, «−»=%s°, EEPROM=%s" % (
            servo.get("id"), servo.get("name"), servo.get("pin"),
            servo.get("straightAngle"), servo.get("turningAngle"),
            servo.get("eepromStateAddress")))
    lines.append("")
    toggles = prim.get("toggles", [])
    lines.append("ПЕРЕКЛЮЧАТЕЛИ / ВХОДЫ УПРАВЛЕНИЯ (%d)" % len(toggles))
    for toggle in toggles:
        lines.append("  - %s: %s; пин=%s, %s, управляет [%s]" % (
            toggle.get("id"), toggle.get("name"), toggle.get("pin"),
            toggle.get("mode"), ", ".join(toggle.get("controls", []))))
    lines.append("")
    pcf = prim.get("pcfModules", [])
    if pcf:
        lines.append("МОДУЛИ PCF8574 (%d)" % len(pcf))
        for module in pcf:
            lines.append("  - %s: адрес %s, выводов %s" % (
                module.get("id"), module.get("address"),
                module.get("outputs")))
        lines.append("")
    leds = prim.get("leds", [])
    lines.append("СВЕТОДИОДЫ СВЕТОФОРОВ (%d)" % len(leds))
    for led in leds:
        where = ("Arduino pin %s" % led.get("arduinoPin")
                 if led.get("arduinoPin") is not None
                 else "%s (%s) pin %s" % (
                     led.get("pcfModule"), led.get("pcfAddress"),
                     led.get("pcfPin")))
        lines.append("  - %s: %s; %s; начальное состояние=%s; контроллер=%s" % (
            led.get("id"), led.get("name"), where,
            led.get("initialState"), led.get("controller")))
    lines.append("")
    tracks = prim.get("tracks", [])
    lines.append("ПУТИ (%d)" % len(tracks))
    for track in tracks:
        lines.append("  - %s: %s [%s], %s клеток (%s м), x=%s, y=%s" % (
            track.get("id"), track.get("name"), track.get("kind"),
            track.get("lengthCells"), track.get("lengthMeters"),
            track.get("x"), track.get("y")))
    lines.append("")
    lines.append("ИЗОЛИРУЮЩИЕ СТЫКИ (%d)" % len(prim.get("insulation", [])))
    for item in prim.get("insulation", []):
        lines.append("  - %s: x=%s, y=%s" % (
            item.get("id"), item.get("x"), item.get("y")))
    lines.append("")
    if prim.get("crossings"):
        lines.append("ПЕРЕСЕЧЕНИЯ (%d)" % len(prim["crossings"]))
        for item in prim["crossings"]:
            lines.append("  - %s: x=%s, y=%s, len=%s, rise=%s" % (
                item.get("id"), item.get("x"), item.get("y"),
                item.get("lenCells"), item.get("riseCells")))
        lines.append("")
    if prim.get("bumpers"):
        lines.append("УПОРЫ (%d)" % len(prim["bumpers"]))
        for item in prim["bumpers"]:
            lines.append("  - %s: x=%s, y=%s, dir=%s" % (
                item.get("id"), item.get("x"), item.get("y"),
                item.get("dir")))
        lines.append("")
    if prim.get("limitposts"):
        lines.append("ПРЕДЕЛЬНЫЕ СТОЛБИКИ (%d)" % len(prim["limitposts"]))
        for item in prim["limitposts"]:
            lines.append("  - %s: x=%s, y=%s, сторона=%s" % (
                item.get("id"), item.get("x"), item.get("y"),
                item.get("side")))
        lines.append("")
    routes = tz.get("routes", [])
    lines.append("МАРШРУТЫ И ДЕЙСТВИЯ НА ПРИМИТИВНЫХ УСТРОЙСТВАХ (%d)" % len(routes))
    for route in routes:
        actions = ", ".join(_action_text(a) for a in route.get("actions", []))
        lines.append("  - %s %s: светофор %s, %s -> %s; действия: %s" % (
            route.get("number"), route.get("name"),
            route.get("signalLabel") or "—",
            route.get("fromTrack") or "—", route.get("toTrack") or "—",
            actions or "нет"))
    lines.append("")
    excluded = tz.get("excluded", {})
    if excluded:
        lines.append("ЧТО НЕ ВКЛЮЧАТЬ (декоративные элементы)")
        for name, count in excluded.items():
            if count:
                lines.append("  - %s: %d" % (name, count))
        lines.append("")
    warnings = tz.get("warnings", [])
    if warnings:
        lines.append("ПРЕДУПРЕЖДЕНИЯ")
        for warning in warnings:
            lines.append("  ! %s" % warning)
        lines.append("")
    lines.append("ДАННЫЕ")
    lines.append("  Полное ТЗ в JSON доступно рядом (кнопка «Скачать ТЗ (JSON)»).")
    return "\n".join(lines) + "\n"


def generate(scheme, sw_mode="toggle"):
    """Возвращает словарь для HTTP-ответа с ТЗ и его текстовой проекцией."""
    tz = build_tz(scheme, sw_mode=sw_mode)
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
