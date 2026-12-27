"""Генератор Arduino-скетча станции по JSON путевой схемы.

Формат скетча повторяет прошивку ``stationProgrammer/ArduinoStationBase``:
константы ``ARR_COUNT``/``KEY``/``INIT_KEY``, структура ``arrowInf``, массивы
``arrs[]`` и объекты ``arrow`` строятся по стрелкам схемы. Протокол связи с
программатором (``DEBUG``, ``ARR:<pin>;SET_STR/SET_TRN``) и работа с EEPROM
повторяются без изменений — генератор лишь подставляет число стрелок, их
пины, углы и адреса EEPROM.

Скетч собирается под пару ``ArduinoStationBase.ino`` + ``stationLib.h/.cpp``
из проекта ``stationProgrammer`` (конструктор ``arrow(pin, strPosAddr,
trnPosAddr, eeprom_address)``, методы ``begin()``, ``updateAngles()``,
``stop()``, ``switchStraight()``, ``switchTurning()``).

Модуль не зависит от Flask и БД: вход — словарь схемы (например, после
``model.normalize_scheme``), выход — текст скетча. Пины и углы стрелок в
схеме необязательны: пустые значения заменяются значениями по умолчанию,
порядок стрелок — по номеру (пустые номера — в конце в порядке схемы).
"""

from __future__ import annotations

from .catalog import (SHUNT_PURPOSES, signal_aspect_lamps,
                      signal_closed_lamps, signal_lamp_kinds)
from .model import normalize_scheme

#: Максимальный номер пина платы (Arduino Nano/Uno: D2..D13 + A0..A5)
MAX_PIN = 19

#: Пины, которые нельзя занимать сервоприводами и переключателями
RESERVED_PINS = {0, 1, 13}  # Serial (RX/TX) и встроенный светодиод

#: Пины сервоприводов по умолчанию (порядок = порядок стрелок в скетче).
#: Первые пины совпадают с ArduinoStationBase.ino (WS1_SR_PIN = 9).
DEFAULT_SERVO_PINS = (9, 10, 11, 12, 2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19)

#: Пин общего переключателя (как в ArduinoStationBase.ino)
DEFAULT_SW_PIN = 5

#: Пул пинов для индивидуальных переключателей (режим per-arrow)
DEFAULT_SWITCH_PINS = (5, 6, 7, 8, 11, 12, 14, 15, 16, 17, 18, 19)

#: Углы сервопривода по умолчанию: "+" — по прямому, "−" — по отклонению
DEFAULT_STR_POS = 50
DEFAULT_TRN_POS = 150

#: Максимум стрелок, которые перебирает программатор (MAX_ARROWS в Programmer.ino)
MAX_ARROWS = 64

#: Размер структуры arrowInf (4 байта) — шаг адресов EEPROM
EEPROM_STRIDE = 4

#: Сообщение перехода в режим программирования
ST_MSG = "DEBUG"

#: Библиотека LayoutSigns (Svetofor) хранит не более 6 огней на светофор
MAX_SIGNAL_LAMPS = 6

#: Роли огней (линз) светофора по ИСИ РЖД — порядок соответствует
#: нумерации огней LayoutSigns: 0 — красный, 1 — жёлтый, 2 — зелёный,
#: 3 — лунно-белый, 4 — второй (верхний) жёлтый, 5 — синий.
#: Состав линз конкретного светофора и индексы огней для показания
#: вычисляют функции каталога signal_lamp_kinds / signal_aspect_lamps.
LAMP_ROLES = ("red", "yellow", "green", "lunar", "yellow2", "blue")

#: Пул цифровых пинов для огней светофоров (занятые пинами стрелок пропускаются)
DEFAULT_SIGNAL_PINS = (2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19, 5, 9, 10, 11, 12)

#: I2C-пины Arduino Nano/Uno (A4/A5), нужные для модулей PCF8574
I2C_PINS = {18, 19}

#: Диапазон стандартных I2C-адресов PCF8574 (A0..A2)
PCF_BASE_ADDRESS = 0x20
MAX_PCF_MODULES = 8

#: Кодировка канала PCA9685 в поле pin: 64 + номер канала (0..63)
PCA_PIN_BASE = 64
#: Максимум каналов PCA9685 (4 модуля по 16 каналов, адреса 0x40..0x43)
MAX_PCA_CHANNELS = 64
MAX_PCA_MODULES = 4
PCA_BASE_ADDRESS = 0x40

#: Допустимые режимы сервоприводов: авто, только Arduino-пины, PCA9685
SERVO_MODES = ("auto", "arduino", "pca9685")
MAX_BOARDS = 8

#: Профили плат: допустимые пины, пулы и I2C
BOARDS = {
    "uno": {
        "label": "Arduino Nano/Uno",
        "max_pin": 19,
        "reserved": (0, 1, 13),
        "servo_pins": (9, 10, 11, 12, 2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19),
        "switch_pins": (5, 6, 7, 8, 11, 12, 14, 15, 16, 17, 18, 19),
        "signal_pins": (2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19, 5, 9, 10, 11, 12),
        "i2c": (18, 19),
    },
    "mega": {
        "label": "Arduino Mega 2560",
        "max_pin": 53,
        "reserved": (0, 1, 13),
        "servo_pins": (9, 10, 11, 12, 2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19)
                      + tuple(range(22, 54)),
        "switch_pins": (5, 6, 7, 8, 11, 12, 14, 15, 16, 17, 18, 19)
                       + tuple(range(22, 54)),
        "signal_pins": (2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19, 5, 9, 10, 11, 12)
                       + tuple(range(22, 54)),
        "i2c": (20, 21),
    },
}


def _board_profile(board="uno"):
    if board not in BOARDS:
        raise ArduinoGenError("Неизвестная плата: %s" % board)
    return BOARDS[board]


def _resolve_board(board, switches, signals):
    """Выбирает плату: ``auto`` — Uno, если скетч помещается в ОЗУ, иначе Mega."""
    if board == "auto":
        ram = 400 + len(switches) * 33 + len(signals) * 80
        return "mega" if ram > 1600 else "uno"
    _board_profile(board)
    return board


class ArduinoGenError(ValueError):
    """Ошибка генерации скетча (нет стрелок, конфликт пинов и т. п.)."""


def _clamp_angle(value, default):
    try:
        angle = int(round(float(value)))
    except (TypeError, ValueError):
        return default
    return max(0, min(180, angle))


def _pin_number(value):
    try:
        return int(value)
    except (TypeError, ValueError):
        return 0


#: Направления сигналов устройств на выводах Arduino
SIGNAL_INPUT = "INPUT"
SIGNAL_OUTPUT = "OUTPUT"
SIGNAL_I2C = "I2C"


def _pick_control_pin(used, allow_i2c=True, board="uno"):
    """Свободный пин для управляющего входа (INPUT_PULLUP).

    Сначала перебирается пул переключателей, затем все допустимые пины
    Arduino. Возвращает ``None``, если свободных пинов нет — вызывающий
    код добавляет предупреждение вместо ошибки.
    """
    profile = _board_profile(board)
    candidates = list(profile["switch_pins"])
    candidates.extend(p for p in range(2, profile["max_pin"] + 1)
                      if p not in profile["switch_pins"])
    for candidate in candidates:
        if candidate in profile["reserved"] or candidate in used:
            continue
        if not allow_i2c and candidate in profile["i2c"]:
            continue
        return candidate
    return None


def _plan_toggles(plan):
    """Переключатели/входы управления из готового плана.

    Оставлено для совместимости: полный перечень стрелочных и сигнальных
    переключателей формируется в :func:`plan_station`.
    """
    return list(plan.get("toggles") or [])


def _collect_pin_usage(plan):
    """Все назначения выводов плана: пин -> [(направление, устройство)]."""
    usage = {}
    profile = _board_profile(plan.get("board", "uno"))

    def add(pin, direction, device):
        usage.setdefault(int(pin), []).append((direction, device))

    for arrow in plan.get("arrows") or []:
        number = arrow.get("number") or (arrow.get("index", 0) + 1)
        pin = arrow["servoPin"]
        if pin >= PCA_PIN_BASE:
            continue
        add(pin, SIGNAL_OUTPUT, "сервопривод стрелки %s" % number)
    for toggle in plan.get("toggles") or []:
        add(toggle["pin"], SIGNAL_INPUT,
            toggle.get("name") or toggle.get("id") or "переключатель")
    for signal in plan.get("signals") or []:
        for lamp in signal.get("lamps") or []:
            if lamp.get("mode") == "arduino":
                add(lamp["pin"], SIGNAL_OUTPUT,
                    "огонь %d светофора %s"
                    % (lamp.get("lamp", 0), signal.get("label", "?")))
    if plan.get("pcfModules"):
        add(profile["i2c"][0], SIGNAL_I2C, "I2C SDA (PCF8574)")
        add(profile["i2c"][1], SIGNAL_I2C, "I2C SCL (PCF8574)")
    if plan.get("pcaModules"):
        add(profile["i2c"][0], SIGNAL_I2C, "I2C SDA (PCA9685)")
        add(profile["i2c"][1], SIGNAL_I2C, "I2C SCL (PCA9685)")
    return usage


def _validate_plan_pins(plan):
    """Проверяет все пины плана на конфликты устройств.

    Один и тот же пин не может одновременно использоваться устройствами,
    которым нужны разные типы сигнала (например, INPUT переключателя и
    OUTPUT светодиода/сервопривода), а также несколькими однотипными
    устройствами. Несколько I2C-устройств (PCF8574 и PCA9685) могут
    делить одну шину.
    """
    usage = _collect_pin_usage(plan)
    board = plan.get("board", "uno")
    for pin in sorted(usage):
        items = usage[pin]
        _validate_pin(pin, "назначение пина", board)
        if len(items) <= 1:
            continue
        directions = {direction for direction, _ in items}
        if directions == {SIGNAL_I2C}:
            continue
        details = "; ".join("%s — %s" % (device, direction)
                            for direction, device in items)
        if SIGNAL_INPUT in directions and SIGNAL_OUTPUT in directions:
            raise ArduinoGenError(
                "Конфликт пинов: на пине %d одновременно требуются INPUT и "
                "OUTPUT: %s" % (pin, details))
        raise ArduinoGenError(
            "Пин %d занят несколькими устройствами: %s" % (pin, details))
    return usage


def _validate_pin(pin, label, board="uno"):
    profile = _board_profile(board)
    if pin in profile["reserved"]:
        raise ArduinoGenError(
            "Пин %d (%s) зарезервирован: занят Serial или встроенным "
            "светодиодом" % (pin, label))
    if not 2 <= pin <= profile["max_pin"]:
        raise ArduinoGenError(
            "Пин %d (%s) вне допустимого диапазона 2..%d"
            % (pin, label, profile["max_pin"]))
    return pin


def _clamp_angle_or_str(value, default):
    try:
        angle = int(round(float(value)))
    except (TypeError, ValueError):
        return default
    return max(0, min(180, angle))


def _parse_pin_list(raw):
    """Список явных пинов огней светофора (из строки или массива)."""
    if raw is None:
        return []
    if isinstance(raw, str):
        parts = [p.strip() for p in raw.replace(";", ",").split(",")]
        items = parts
    elif isinstance(raw, (list, tuple)):
        items = list(raw)
    else:
        items = [raw]
    pins = []
    for item in items:
        if item in (None, ""):
            continue
        try:
            pins.append(int(item))
        except (TypeError, ValueError):
            continue
    return pins


def _signal_sort_key(signal):
    label = str(signal.get("label", "") or "").strip()
    return (label.upper(), label, str(signal.get("id", "")))


def collect_signals(scheme):
    """Светофоры схемы в стабильном порядке (по литеру)."""
    elements = scheme.get("elements") if isinstance(scheme, dict) else None
    if not isinstance(elements, list):
        return []
    signals = [el for el in elements
               if isinstance(el, dict) and el.get("type") == "signal"]
    return sorted(signals, key=_signal_sort_key)


def _signal_lamp_count(signal):
    """Сколько огней нужно светофору (по ИСИ РЖД).

    Состав линз: маневровые/горочные — лунно-белая и синяя; остальные —
    красная, жёлтая, зелёная; флаг «Лунно-белый огонь» добавляет лунную
    линзу, показания «два жёлтых» и «синий» — соответствующие линзы.
    """
    return len(signal_lamp_kinds(signal))


def plan_signals(scheme, used_pins, signal_mode="auto", board="uno",
                 i2c_reserved=False):
    """План светофоров для LayoutSigns (Svetofor): пины огней и аспект.

    ``used_pins`` — множество пинов, уже занятых стрелками (сервоприводы,
    переключатели); они исключаются из пула пинов огней.
    ``signal_mode``: ``auto`` — на Arduino-пины, а при нехватке на PCF8574;
    ``arduino`` — только Arduino-пины; ``pcf`` — принудительно PCF8574;
    ``off`` — светофоры не генерировать.
    """
    if signal_mode not in ("auto", "arduino", "pcf", "off"):
        raise ArduinoGenError("Неизвестный режим светофоров: %s" % signal_mode)
    profile = _board_profile(board)
    signals = collect_signals(scheme)
    if not signals or signal_mode == "off":
        return {"signals": [], "pcfModules": [], "warnings": []}

    specs = []
    for index, signal in enumerate(signals):
        label = str(signal.get("label", "") or "").strip() or ("S%d" % (index + 1))
        lamp_count = _signal_lamp_count(signal)
        aspect = str(signal.get("aspect", "green") or "green")
        active, blink_lamp = signal_aspect_lamps(signal)
        # Закрытое состояние по ИСИ: погашенный остаётся погашенным,
        # маневровые/горочные показывают синий огонь, остальные — красный.
        closed_aspect = "off" if aspect == "off" else (
            "blue" if str(signal.get("purpose") or "") in SHUNT_PURPOSES
            else "red")
        closed_lamps = signal_closed_lamps(signal)
        specs.append({
            "index": index,
            "id": str(signal.get("id", "") or ""),
            "label": label,
            "aspect": aspect,
            "lampCount": lamp_count,
            "activeLamps": list(active),
            "blinkLamp": blink_lamp,
            "closedAspect": closed_aspect,
            "closedLamps": list(closed_lamps),
        })

    total = sum(spec["lampCount"] for spec in specs)
    free = [p for p in profile["signal_pins"]
            if p not in used_pins and p not in profile["reserved"]
            and not (i2c_reserved and p in profile["i2c"])]
    use_pcf = (signal_mode == "pcf") or (
        signal_mode != "arduino" and total > len(free))
    if signal_mode == "arduino" and total > len(free):
        raise ArduinoGenError(
            "Не хватило свободных пинов Arduino для огней светофоров: "
            "нужно %d, свободно %d; используйте PCF8574 или режим signal_mode=auto"
            % (total, len(free)))

    pcf_modules = []
    result = []
    if use_pcf:
        if used_pins & set(profile["i2c"]):
            raise ArduinoGenError(
                "Для PCF8574 нужны свободные I2C-пины платы (%d,%d), "
                "но они заняты стрелками/переключателями" % tuple(profile["i2c"]))
        modules_needed = (total + 7) // 8
        if modules_needed > MAX_PCF_MODULES:
            raise ArduinoGenError(
                "Для %d огней светофоров не хватает адресов PCF8574 "
                "(максимум %d модулей по 8 выводов)"
                % (total, MAX_PCF_MODULES))
        pcf_modules = [{"index": i, "address": PCF_BASE_ADDRESS + i}
                       for i in range(modules_needed)]
        slot = 0
        for spec in specs:
            lamps = []
            for lamp in range(spec["lampCount"]):
                module = slot // 8
                pins = slot % 8
                slot += 1
                lamps.append({
                    "lamp": lamp,
                    "mode": "pcf",
                    "pin": pins,
                    "module": module,
                    "address": PCF_BASE_ADDRESS + module,
                })
            result.append(dict(spec, pcf=True, lamps=lamps))
    else:
        cursor = 0
        for spec in specs:
            lamps = []
            for lamp in range(spec["lampCount"]):
                pin = free[cursor]
                cursor += 1
                _validate_pin(pin, "огонь %d светофора %s"
                              % (lamp, spec["label"]), board)
                lamps.append({
                    "lamp": lamp,
                    "mode": "arduino",
                    "pin": pin,
                    "module": None,
                    "address": None,
                })
            result.append(dict(spec, pcf=False, lamps=lamps))
    return {"signals": result, "pcfModules": pcf_modules, "warnings": []}


def _plan_used_pins(plan):
    used = set()
    for arrow in plan.get("arrows", []):
        used.add(arrow["servoPin"])
        if arrow.get("swPin") is not None:
            used.add(arrow["swPin"])
    if plan.get("swPin") is not None:
        used.add(plan["swPin"])
    return used


def _signal_pin_lines(signals):
    lines = []
    for signal in signals:
        n = signal["index"] + 1
        for lamp in signal["lamps"]:
            if lamp["mode"] == "arduino":
                lines.append("#define SV%d_LAMP%d_PIN %d" % (
                    n, lamp["lamp"], lamp["pin"]))
    return lines


def _signal_objects(signals):
    lines = []
    for signal in signals:
        n = signal["index"] + 1
        lines.append("Svetofor svet%d(%s);   // светофор %s, показание %s" % (
            n, "true" if signal["pcf"] else "false",
            signal["label"], signal["aspect"]))
    return lines


def _setup_signals(signals, pcf_modules):
    lines = []
    for module in pcf_modules:
        lines.append("    pcf%d.begin(0x%02X, &Wire);" % (
            module["index"], module["address"]))
    if pcf_modules:
        lines.append("")
    for signal in signals:
        n = signal["index"] + 1
        name = "svet%d" % n
        lines.append("    // Светофор %s (%s)" % (
            signal["label"], signal["aspect"]))
        for lamp in signal["lamps"]:
            lamp_index = lamp["lamp"]
            if lamp["mode"] == "arduino":
                lines.append("    pinMode(SV%d_LAMP%d_PIN, OUTPUT);" % (
                    n, lamp_index))
                lines.append("    %s.set_ard_pin(%d, SV%d_LAMP%d_PIN);" % (
                    name, lamp_index, n, lamp_index))
            else:
                lines.append("    pcf%d.pinMode(%d, OUTPUT);" % (
                    lamp["module"], lamp["pin"]))
                lines.append("    %s.set_pcf_pin(%d, &pcf%d, %d);" % (
                    name, lamp_index, lamp["module"], lamp["pin"]))
        if signal.get("swPin") is not None:
            # Управляемый светофор стартует закрытым (переключатель отпущен)
            lines.extend(_signal_lamps_lines(
                signal, signal.get("closedLamps") or [], "    "))
        else:
            lines.extend(_signal_aspect_lines(signal, "    "))
            if signal.get("blinkLamp") is not None:
                lines.append("    %s.blink_on(%d);" % (
                    name, signal["blinkLamp"]))
        lines.append("    %s.save_as_default();" % name)
        lines.append("")
    return lines


def _signal_lamps_lines(signal, lamps, indent):
    """Выставляет огни светофора по списку активных огней."""
    name = "svet%d" % (signal["index"] + 1)
    active = set(lamps or ())
    lines = []
    for lamp in signal["lamps"]:
        lamp_index = lamp["lamp"]
        state = "LOW" if lamp_index in active else "HIGH"
        lines.append("%s%s.set(%d, %s);" % (indent, name, lamp_index, state))
    return lines


def _signal_aspect_lines(signal, indent):
    """Выставляет огни светофора по его показанию через set()."""
    return _signal_lamps_lines(signal, signal.get("activeLamps") or (), indent)


def _signal_loop_lines(signals):
    lines = []
    for signal in signals:
        n = signal["index"] + 1
        if signal.get("swPin") is not None:
            lines.append("    // Светофор %s: LOW — открыт, HIGH — закрыт"
                         % signal["label"])
            lines.append("    if (digitalRead(SV%d_SW_PIN) == LOW) {" % n)
            lines.extend(_signal_aspect_lines(signal, "        "))
            if signal.get("blinkLamp") is not None:
                lines.append("        svet%d.blink_on(%d);" % (
                    n, signal["blinkLamp"]))
            else:
                lines.append("        svet%d.blink_off();" % n)
            lines.append("    }")
            lines.append("    else {")
            lines.extend(_signal_lamps_lines(
                signal, signal.get("closedLamps") or [], "        "))
            lines.append("        svet%d.blink_off();" % n)
            lines.append("    }")
        lines.append("    svet%d.work();" % n)
    return lines


def switch_number_key(switch):
    """Ключ сортировки стрелок: числовой номер, затем исходный порядок."""
    raw = str(switch.get("number", "")).strip()
    digits = "".join(ch for ch in raw if ch.isdigit())
    if digits:
        return (0, int(digits), raw)
    return (1, 0, raw)


def collect_switches(scheme):
    """Стрелки схемы в порядке номера (пустые номера — последними)."""
    elements = scheme.get("elements") if isinstance(scheme, dict) else None
    if not isinstance(elements, list):
        return []
    switches = [el for el in elements
                if isinstance(el, dict) and el.get("type") == "switch"]
    # Сортировка устойчивая: при совпадении номеров сохраняется порядок схемы
    return sorted(switches, key=switch_number_key)


def plan_station(scheme, sw_mode="toggle", sw_pin=None, signal_mode="auto",
                 allow_empty=False, board="uno", servo_mode="auto"):
    if sw_mode not in ("toggle", "per-arrow"):
        raise ArduinoGenError("Неизвестный режим переключателей: %s" % sw_mode)
    if servo_mode not in SERVO_MODES:
        raise ArduinoGenError("Неизвестный режим сервоприводов: %s" % servo_mode)

    scheme = normalize_scheme(scheme)
    switches = collect_switches(scheme)
    board = _resolve_board(board, switches, collect_signals(scheme))
    profile = _board_profile(board)
    if not switches and not allow_empty:
        raise ArduinoGenError(
            "В схеме нет стрелок — Arduino-скетч станции генерировать не из чего")
    """План генерации: стрелки, светофоры (LayoutSigns), пины и EEPROM.

    ``sw_mode``:
      * ``"toggle"`` — один общий переключатель ``SW_PIN`` на все стрелки
        (как в ArduinoStationBase.ino), пин задаётся ``sw_pin``;
      * ``"per-arrow"`` — одиночная стрелка получает свой переключатель,
        а стрелки с одинаковым непустым ``pair`` — один общий переключатель
        на группу; каждый сервопривод остаётся отдельным.
    Каждый светофор получает управляющий переключатель «открыт/закрыт»:
    нажатие открывает сигнал с показанием ``aspect`` из схемы, отпускание
    возвращает закрытое показание по настройкам светофора. При нехватке
    свободных пинов переключатель не создаётся и добавляется предупреждение.
    ``signal_mode``: ``auto`` / ``arduino`` / ``pcf`` / ``off``.
    ``allow_empty`` разрешает план без стрелок (для ТЗ SimulEDU).
    """
    if not switches and not allow_empty:
        raise ArduinoGenError(
            "В схеме нет стрелок — Arduino-скетч станции генерировать не из чего")
    if len(switches) > MAX_ARROWS:
        raise ArduinoGenError(
            "Стрелок в схеме %d, а программатор поддерживает не более %d"
            % (len(switches), MAX_ARROWS))

    warnings = []
    if board == "uno":
        ram = 400 + len(switches) * 33 + len(collect_signals(scheme)) * 80
        if ram > 1600:
            warnings.append(
                "Оценка ОЗУ Arduino Nano/Uno: %d байт — скетч может не "
                "поместиться; выберите плату Mega или несколько плат" % ram)
    numbers = [str(sw.get("number", "")).strip() for sw in switches]
    pairs = [str(sw.get("pair", "") or "").strip() for sw in switches]
    empty = sum(1 for n in numbers if not n)
    if empty:
        warnings.append("У %d стрелок не указан номер — им назначены "
                        "порядковые номера" % empty)
    seen = set()
    duplicates = sorted({n for n in numbers if n and (n in seen or seen.add(n))})
    if duplicates:
        warnings.append("Повторяются номера стрелок: %s" % ", ".join(duplicates))

    # Явные пины: проверяем и резервируем до автоматического распределения
    used = set()
    explicit_servo = {}
    used_pca = set()
    for index, sw in enumerate(switches):
        servo_raw = _pin_number(sw.get("servoPin", 0))
        if servo_raw:
            if servo_raw >= PCA_PIN_BASE:
                channel = servo_raw - PCA_PIN_BASE
                if servo_mode == "arduino":
                    raise ArduinoGenError(
                        "Стрелка %s: задан канал PCA9685 (%d), но выбран "
                        "режим servo_mode=arduino" % (
                            numbers[index] or index + 1, channel))
                if not 0 <= channel < MAX_PCA_CHANNELS:
                    raise ArduinoGenError(
                        "Канал PCA9685 %d вне диапазона 0..%d"
                        % (channel, MAX_PCA_CHANNELS - 1))
                if servo_raw in used_pca:
                    raise ArduinoGenError(
                        "Канал PCA9685 %d занят несколькими устройствами"
                        % channel)
                used_pca.add(servo_raw)
            else:
                _validate_pin(servo_raw, "сервопривод стрелки %s"
                              % (numbers[index] or index + 1), board)
                if servo_raw in used:
                    raise ArduinoGenError(
                        "Пин %d занят несколькими устройствами" % servo_raw)
                used.add(servo_raw)
            explicit_servo[index] = servo_raw

    # Группы стрелок для режима per-arrow: pair объединяет стрелки под один
    # переключатель, но сервоприводы и их пины остаются отдельными.
    groups = []
    arrow_group = {}
    if sw_mode == "per-arrow":
        pair_map = {}
        for index, pair in enumerate(pairs):
            if pair and pair in pair_map:
                gi = pair_map[pair]
                groups[gi]["indices"].append(index)
                arrow_group[index] = gi
                continue
            if pair:
                pair_map[pair] = len(groups)
            gi = len(groups)
            groups.append({"pair": pair, "indices": [index],
                           "explicit": None, "pin": None})
            arrow_group[index] = gi

        for group in groups:
            explicit_pins = []
            for index in group["indices"]:
                raw = _pin_number(switches[index].get("swPin", 0))
                if raw:
                    explicit_pins.append(raw)
            if not explicit_pins:
                continue
            unique = sorted(set(explicit_pins))
            nums = [numbers[i] or str(i + 1) for i in group["indices"]]
            if len(unique) > 1:
                if group["pair"] and len(group["indices"]) > 1:
                    raise ArduinoGenError(
                        "Стрелки %s объединены в пару %r, но им заданы разные "
                        "swPin: %s" % (
                            ", ".join("№" + n for n in nums),
                            group["pair"],
                            ", ".join(str(p) for p in unique)))
                raise ArduinoGenError(
                    "Стрелки %s: заданы разные swPin: %s" % (
                        ", ".join("№" + n for n in nums),
                        ", ".join(str(p) for p in unique)))
            pin = unique[0]
            _validate_pin(pin, "переключатель стрелки %s" % nums[0], board)
            if pin in used:
                raise ArduinoGenError(
                    "Пин %d занят несколькими устройствами" % pin)
            used.add(pin)
            group["explicit"] = pin
            group["pin"] = pin
    else:
        for index, sw in enumerate(switches):
            if _pin_number(sw.get("swPin", 0)):
                warnings.append(
                    "Стрелка %s: swPin=%s игнорируется в режиме toggle"
                    % (numbers[index] or index + 1, sw.get("swPin")))

    common_sw_pin = None
    if sw_mode == "toggle":
        common_sw_pin = DEFAULT_SW_PIN if sw_pin is None else _pin_number(sw_pin)
        _validate_pin(common_sw_pin, "общий переключатель", board)
        if common_sw_pin in used:
            raise ArduinoGenError(
                "Пин %d общего переключателя уже занят сервоприводом"
                % common_sw_pin)
        used.add(common_sw_pin)

    has_signals = bool(collect_signals(scheme)) and signal_mode != "off"
    # I2C-пины платы могут понадобиться для PCF8574 (огни) и PCA9685
    # (сервоприводы): не занимаем их автоматическим распределением.
    i2c_pins = tuple(profile["i2c"])
    avoid_i2c = (has_signals and signal_mode in ("auto", "pcf")) or (
        servo_mode in ("auto", "pca9685"))

    if servo_mode == "pca9685":
        direct_pool = []
    elif servo_mode == "arduino":
        direct_pool = list(profile["servo_pins"])
    else:
        direct_pool = [p for p in profile["servo_pins"] if p not in i2c_pins]

    pca_cursor = 0
    arrows = []
    for index, sw in enumerate(switches):
        servo_pin = explicit_servo.get(index)
        if servo_pin is None:
            for candidate in direct_pool:
                if candidate not in used:
                    servo_pin = candidate
                    used.add(servo_pin)
                    break
        if servo_pin is None:
            if servo_mode == "arduino":
                raise ArduinoGenError(
                    "Не хватило свободных пинов для сервоприводов (стрелок %d)"
                    % len(switches))
            while (pca_cursor < MAX_PCA_CHANNELS and
                   (PCA_PIN_BASE + pca_cursor) in used_pca):
                pca_cursor += 1
            if pca_cursor >= MAX_PCA_CHANNELS:
                raise ArduinoGenError(
                    "Не хватило каналов PCA9685 (максимум %d) для "
                    "сервоприводов (стрелок %d)"
                    % (MAX_PCA_CHANNELS, len(switches)))
            servo_pin = PCA_PIN_BASE + pca_cursor
            used_pca.add(servo_pin)
            pca_cursor += 1

        arrow_sw_pin = None
        if sw_mode == "per-arrow":
            group = groups[arrow_group[index]]
            if group["pin"] is None:
                group["pin"] = _pick_control_pin(
                    used, allow_i2c=not avoid_i2c, board=board)
                if group["pin"] is not None:
                    used.add(group["pin"])
            arrow_sw_pin = group["pin"]

        arrows.append({
            "index": index,
            "id": sw.get("id", ""),
            "number": numbers[index] or str(index + 1),
            "pair": pairs[index],
            "servoPin": servo_pin,
            "pca": servo_pin >= PCA_PIN_BASE,
            "swPin": arrow_sw_pin,
            "strAngle": _clamp_angle(sw.get("strAngle"), DEFAULT_STR_POS),
            "trnAngle": _clamp_angle(sw.get("trnAngle"), DEFAULT_TRN_POS),
            "eepromStr": index * EEPROM_STRIDE + 1,
            "eepromTrn": index * EEPROM_STRIDE + 2,
            "eepromState": index * EEPROM_STRIDE + 3,
        })

    pca_pins = sorted({a["servoPin"] for a in arrows
                       if a["servoPin"] >= PCA_PIN_BASE})
    pca_modules = []
    if pca_pins:
        modules_count = (max(pca_pins) - PCA_PIN_BASE) // 16 + 1
        if modules_count > MAX_PCA_MODULES:
            raise ArduinoGenError(
                "Для сервоприводов не хватает модулей PCA9685 (максимум %d "
                "по 16 каналов)" % MAX_PCA_MODULES)
        pca_modules = [{"index": i, "address": PCA_BASE_ADDRESS + i}
                       for i in range(modules_count)]

    if sw_mode == "per-arrow":
        missing_arrow_numbers = []
        for group in groups:
            if group["pin"] is None:
                for index in group["indices"]:
                    missing_arrow_numbers.append(
                        "№" + (numbers[index] or str(index + 1)))
        if missing_arrow_numbers:
            warnings.append(
                "Не хватило свободных пинов Arduino для переключателей "
                "стрелок: без переключателей остались стрелки %s; "
                "используйте режим toggle или задайте пины явно"
                % ", ".join(missing_arrow_numbers))

    signal_plan = plan_signals(scheme, used, signal_mode=signal_mode,
                               board=board, i2c_reserved=bool(pca_modules))
    signals = signal_plan["signals"]
    pcf_modules = signal_plan["pcfModules"]
    warnings.extend(signal_plan["warnings"])

    # Управляющие переключатели светофоров: свободные пины после огней и I2C.
    used_after = set(used)
    for signal in signals:
        for lamp in signal.get("lamps") or []:
            if lamp.get("mode") == "arduino":
                used_after.add(lamp["pin"])
    if pcf_modules or pca_modules:
        used_after.add(i2c_pins[0])
        used_after.add(i2c_pins[1])
    missing_signal_labels = []
    signal_toggles = []
    for signal in signals:
        pin = _pick_control_pin(
            used_after, allow_i2c=not (pcf_modules or pca_modules), board=board)
        if pin is None:
            signal["swPin"] = None
            missing_signal_labels.append(signal["label"])
            continue
        used_after.add(pin)
        signal["swPin"] = pin
        n = signal["index"] + 1
        signal_toggles.append({
            "id": "toggle_signal_%d" % n,
            "type": "toggle",
            "kind": "signal",
            "name": "Переключатель светофора %s" % signal["label"],
            "label": "Светофор %s" % signal["label"],
            "controller": "arduino_1",
            "pin": pin,
            "mode": "INPUT_PULLUP",
            "levels": {"HIGH": "closed", "LOW": "open"},
            "controls": ["signal_%d" % n],
            "signalId": signal.get("id", ""),
            "aspect": signal.get("aspect", "green"),
            "closedAspect": signal.get("closedAspect") or "red",
        })
    if missing_signal_labels:
        warnings.append(
            "Не хватило свободных пинов Arduino для переключателей "
            "светофоров: без переключателей остались светофоры %s. "
            "Выберите один из вариантов: плата Arduino Mega 2560 "
            "(board=mega), сервоприводы на PCA9685 (servo_mode=pca9685) "
            "или несколько плат (boards=2…8)"
            % ", ".join(missing_signal_labels))

    toggles = []
    if sw_mode == "toggle":
        if arrows and common_sw_pin is not None:
            toggles.append({
                "id": "toggle_1",
                "type": "toggle",
                "kind": "arrow",
                "name": "Общий переключатель стрелок",
                "label": "SW_PIN",
                "controller": "arduino_1",
                "pin": common_sw_pin,
                "mode": "INPUT_PULLUP",
                "levels": {"HIGH": "plus", "LOW": "minus"},
                "controls": ["servo_%d" % (arrow["index"] + 1)
                             for arrow in arrows],
                "pair": "",
            })
    else:
        for group in groups:
            if group["pin"] is None:
                continue
            indices = group["indices"]
            nums = [numbers[i] or str(i + 1) for i in indices]
            controls = ["servo_%d" % (i + 1) for i in indices]
            first = indices[0]
            if group["pair"] and len(indices) > 1:
                tid = "toggle_pair_%d" % (first + 1)
                name = "Переключатель спаренных стрелок %s" % "/".join(
                    "№" + n for n in nums)
                label = "Стрелка %s" % "/".join(nums)
                kind = "arrow_pair"
            else:
                tid = "toggle_%d" % (first + 1)
                name = "Переключатель стрелки №%s" % nums[0]
                label = "Стрелка %s" % nums[0]
                kind = "arrow"
            toggles.append({
                "id": tid,
                "type": "toggle",
                "kind": kind,
                "name": name,
                "label": label,
                "controller": "arduino_1",
                "pin": group["pin"],
                "mode": "INPUT_PULLUP",
                "levels": {"HIGH": "plus", "LOW": "minus"},
                "controls": controls,
                "pair": group["pair"],
            })
    toggles.extend(signal_toggles)

    plan = {
        "swMode": sw_mode,
        "swPin": common_sw_pin,
        "signalMode": signal_mode,
        "board": board,
        "servoMode": servo_mode,
        "signals": signals,
        "pcfModules": pcf_modules,
        "pcaModules": pca_modules,
        "arrows": arrows,
        "toggles": toggles,
        "warnings": warnings,
    }
    _validate_plan_pins(plan)
    return plan


def _pin_lines(plan):
    lines = []
    for arrow in plan["arrows"]:
        lines.append("#define WS%d_SR_PIN %d" % (arrow["index"] + 1,
                                                 arrow["servoPin"]))
    lines.append("")
    if plan["swMode"] == "toggle":
        if plan.get("swPin") is not None:
            lines.append("#define SW_PIN %d" % plan["swPin"])
    else:
        for arrow in plan["arrows"]:
            if arrow.get("swPin") is not None:
                lines.append("#define SW_PIN_%d %d" % (
                    arrow["index"] + 1, arrow["swPin"]))
    signal_pins = [signal for signal in (plan.get("signals") or [])
                   if signal.get("swPin") is not None]
    if signal_pins:
        lines.append("")
        lines.append("// Переключатели светофоров: LOW — открыт, HIGH — закрыт")
        for signal in signal_pins:
            lines.append("#define SV%d_SW_PIN %d" % (
                signal["index"] + 1, signal["swPin"]))
    return lines


def _arrow_objects(plan):
    lines = []
    for arrow in plan["arrows"]:
        # Адреса EEPROM: смещение + 1 (strPos), + 2 (trnPos), + 3 (curPos)
        lines.append("arrow ws%d(arrs[%d].pin, %d, %d, %d);" % (
            arrow["index"] + 1, arrow["index"], arrow["eepromStr"],
            arrow["eepromTrn"], arrow["eepromState"]))
    return lines


def _setup_pins(plan):
    lines = []
    if plan["swMode"] == "toggle":
        if plan.get("swPin") is not None:
            lines.append("    pinMode(SW_PIN, INPUT_PULLUP);")
    else:
        seen = set()
        for arrow in plan["arrows"]:
            pin = arrow.get("swPin")
            if pin is None or pin in seen:
                continue
            seen.add(pin)
            lines.append("    pinMode(SW_PIN_%d, INPUT_PULLUP);"
                         % (arrow["index"] + 1))
    for signal in plan.get("signals") or []:
        if signal.get("swPin") is not None:
            lines.append("    pinMode(SV%d_SW_PIN, INPUT_PULLUP);"
                         % (signal["index"] + 1))
    return lines


def _process_arrows(plan):
    lines = []
    arrows = plan["arrows"]
    if plan["swMode"] == "toggle":
        if not arrows or plan.get("swPin") is None:
            return lines
        lines.append("    // HIGH переключателя — положение \"+\", LOW — \"-\"")
        lines.append("    bool plus = (digitalRead(SW_PIN) == HIGH);")
        lines.append("    if (plus) {")
        for arrow in arrows:
            lines.append("        ws%d.switchStraight();" % (arrow["index"] + 1))
        lines.append("    }")
        lines.append("    else {")
        for arrow in arrows:
            lines.append("        ws%d.switchTurning();" % (arrow["index"] + 1))
        lines.append("    }")
    else:
        lines.append("    // У каждой стрелки свой переключатель: HIGH — \"+\", LOW — \"-\"")
        for arrow in arrows:
            if arrow.get("swPin") is None:
                continue
            n = arrow["index"] + 1
            lines.append("    if (digitalRead(SW_PIN_%d) == HIGH) {" % n)
            lines.append("        ws%d.switchStraight();" % n)
            lines.append("    }")
            lines.append("    else {")
            lines.append("        ws%d.switchTurning();" % n)
            lines.append("    }")
    return lines


def build_sketch(scheme, sw_mode="toggle", sw_pin=None, signal_mode="auto",
                 board="uno", servo_mode="auto",
                 board_index=None, board_total=None):
    """Возвращает текст Arduino-скетча станции для схемы.

    Исключение :class:`ArduinoGenError` — если стрелок нет, пины конфликтуют
    или не хватает доступных пинов.
    """
    plan = plan_station(scheme, sw_mode=sw_mode, sw_pin=sw_pin,
                        signal_mode=signal_mode, board=board,
                        servo_mode=servo_mode)
    board = plan["board"]
    profile = _board_profile(board)
    arrows = plan["arrows"]
    signals = plan["signals"]
    pcf_modules = plan["pcfModules"]
    pca_modules = plan.get("pcaModules") or []
    count = len(arrows)
    meta = scheme.get("meta") if isinstance(scheme, dict) else None
    title = (meta or {}).get("title") or "без названия"

    lines = []
    lines.append("/*")
    lines.append(" * Автоматически сгенерированный скетч станции.")
    lines.append(" * Источник: конструктор путевой схемы, схема: %s" % title)
    lines.append(" * Совместим с ArduinoStationBase.ino и stationLib.h/.cpp")
    lines.append(" * из проекта stationProgrammer (протокол программатора DEBUG).")
    if board != "uno":
        lines.append(" * Плата: %s" % profile["label"])
    if board_index and board_total and board_total > 1:
        lines.append(" * Плата %d из %d" % (board_index, board_total))
    if signals:
        lines.append(" * Стрелок: %d, светофоров: %d (%s)" % (
            count, len(signals),
            "PCF8574" if pcf_modules else "Arduino-пины"))
    else:
        lines.append(" * Стрелок: %d" % count)
    if pca_modules:
        lines.append(" * Сервоприводы: PCA9685, модулей: %d (виртуальный пин = 64 + канал)"
                     % len(pca_modules))
    lines.append(" *")
    lines.append(" * Первичная инициализация: задайте KEY = INIT_KEY (350), прошейте")
    lines.append(" * плату — значения arrs[] запишутся в EEPROM; затем верните KEY = 340.")
    lines.append(" * Сгенерировано railway/arduino_gen.py — правьте схему, а не файл.")
    lines.append(" */")
    lines.append("")
    lines.append('#include "stationLib.h"')
    lines.append("#include <EEPROM.h>")
    if signals:
        lines.append('#include "LayoutSigns.h"')
        if pcf_modules:
            lines.append("#include <Wire.h>")
            lines.append("#include <Adafruit_PCF8574.h>")
    if pca_modules and not pcf_modules:
        lines.append("#include <Wire.h>")
    lines.append("")
    lines.append("// Режимы работы станции")
    lines.append("#define STATION 1")
    lines.append("#define DEBUG 0")
    lines.append("")
    lines.append("// Количество стрелок на станции")
    lines.append("#define ARR_COUNT %d" % count)
    lines.append("")
    lines.append("// Первичная инициализация EEPROM")
    lines.append("#define KEY 340")
    lines.append("#define INIT_KEY 350")
    lines.append("")
    lines.append('#define ST_MSG "%s"' % ST_MSG)
    lines.append("")
    if pca_modules:
        lines.append("// PCA9685: виртуальный пин сервопривода = 64 + канал "
                     "(модуль = канал / 16, адрес 0x40 + модуль)")
    lines.append("// Пины сервоприводов и переключателей (по схеме)")
    lines.extend(_pin_lines(plan))
    lines.append("")
    if signals:
        lines.append("// --- LayoutSigns: светофоры ---")
        lines.append("// Индексы огней: 0 - красный, 1 - жёлтый, 2 - зелёный, 3 - лунный")
        lines.append("#define LAMP_RED 0")
        lines.append("#define LAMP_YELLOW 1")
        lines.append("#define LAMP_GREEN 2")
        lines.append("#define LAMP_LUNAR 3")
        lines.append("")
        if pcf_modules:
            if board == "uno":
                lines.append("// PCF8574: I2C-шина A4/A5 (пины 18/19)")
            else:
                lines.append("// PCF8574: I2C-шина (пины %d/%d)" % tuple(profile["i2c"]))
        else:
            lines.append("// Пины огней светофоров (Arduino)")
            lines.extend(_signal_pin_lines(signals))
        lines.append("")
    lines.append("int work_mode = STATION;")
    lines.append("")
    lines.append("struct arrowInf {")
    lines.append("    uint8_t pin;       // 1 byte")
    lines.append("    uint8_t strPos;    // 1 byte")
    lines.append("    uint8_t trnPos;    // 1 byte")
    lines.append("    bool curPos;       // 1 byte")
    lines.append("};")
    lines.append("")
    lines.append("const int sizeArrow = sizeof(arrowInf);")
    lines.append("")
    lines.append("// Таблица стрелок: пин сервопривода, угол \"+\", угол \"-\", положение")
    lines.append("arrowInf arrs[ARR_COUNT] {")
    for arrow in arrows:
        comma = "," if arrow["index"] < count - 1 else ""
        lines.append("    { WS%d_SR_PIN, %d, %d, 1 }%s   // стрелка %s" % (
            arrow["index"] + 1, arrow["strAngle"], arrow["trnAngle"],
            comma, arrow["number"]))
    lines.append("};")
    lines.append("")
    lines.append("// Объекты стрелок; адреса EEPROM: strPos, trnPos, curPos")
    lines.extend(_arrow_objects(plan))
    lines.append("")
    if signals:
        lines.append("// --- Светофоры (LayoutSigns) ---")
        for module in pcf_modules:
            lines.append("Adafruit_PCF8574 pcf%d;" % module["index"])
        if pcf_modules:
            lines.append("")
        lines.extend(_signal_objects(signals))
        lines.append("")
    lines.append("int8_t assocArray[128];")
    lines.append("")
    lines.append("void send(const arrowInf* sheet);")
    lines.append("bool receive(arrowInf* sheet);")
    if signals:
        lines.append("void setupSignals();")
        lines.append("void processSignals();")
    lines.append("")
    lines.append("void setup() {")
    lines.append("    Serial.begin(115200);")
    lines.append("")
    lines.append("    pinMode(LED_BUILTIN, OUTPUT);")
    lines.extend(_setup_pins(plan))
    lines.append("")
    lines.append("    if (KEY == INIT_KEY) {")
    lines.append("        configureEEPROM();")
    lines.append("    }")
    lines.append("    else {")
    lines.append("        int eepromAddress = 0;")
    lines.append("        for (int i = 0; i < ARR_COUNT; i++) {")
    lines.append("            dumpEEPROM(&arrs[i], &eepromAddress);")
    lines.append("        }")
    lines.append("    }")
    lines.append("")
    for arrow in arrows:
        lines.append("    ws%d.begin();" % (arrow["index"] + 1))
    lines.append("    makeAssocArray();")
    if signals:
        lines.append("    setupSignals();")
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("void loop() {")
    lines.append("    if (work_mode == STATION) {")
    lines.append("        processArrows();")
    lines.append("        if (Serial.available()) {")
    lines.append("            connectionToProgrammer();")
    lines.append("        }")
    lines.append("    }")
    lines.append("    //work_mode == DEBUG: стрелки не опрашиваются")
    lines.append("    else {")
    lines.append("        if (Serial.available()) {")
    lines.append("            String cmd = Serial.readStringUntil('\\n');")
    lines.append("            processCommand(cmd);")
    lines.append("        }")
    lines.append("    }")
    if signals:
        lines.append("    processSignals();")
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("void processArrows() {")
    lines.extend(_process_arrows(plan))
    lines.append("}")
    lines.append("")
    lines.append("")
    if signals:
        lines.append("void setupSignals() {")
        lines.extend(_setup_signals(signals, pcf_modules))
        lines.append("}")
        lines.append("")
        lines.append("")
        lines.append("void processSignals() {")
        lines.extend(_signal_loop_lines(signals))
        lines.append("}")
        lines.append("")
        lines.append("")
    lines.append("void send(const arrowInf* sheet) {")
    lines.append("  Serial.write((const char*) sheet, sizeArrow);")
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("bool receive(arrowInf* sheet) {")
    lines.append("  return (Serial.readBytes((char*) sheet, sizeArrow) == sizeArrow);")
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("/*")
    lines.append("    Receive \"DEBUG\"-connection message from programmer")
    lines.append("    and send information about arrows from arrs as bytes")
    lines.append("    of arrowInf struct")
    lines.append("*/")
    lines.append("void connectionToProgrammer() {")
    lines.append("    String cmd = Serial.readStringUntil('\\n');")
    lines.append("    if (cmd.indexOf(ST_MSG) != -1) {")
    for arrow in arrows:
        lines.append("        ws%d.stop();" % (arrow["index"] + 1))
    lines.append("        work_mode = DEBUG;")
    lines.append("        digitalWrite(LED_BUILTIN, HIGH);")
    lines.append("        Serial.println(ARR_COUNT);")
    lines.append("        delay(300);")
    lines.append("")
    lines.append("        for (int i = 0; i < ARR_COUNT; i++) {")
    lines.append("            send(&arrs[i]);")
    lines.append("            delay(300);")
    lines.append("        }")
    lines.append("    }")
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("void configureEEPROM() {")
    lines.append("    int eepromAddress = 0;")
    lines.append("    for (int i = 0; i < ARR_COUNT; i++) {")
    lines.append("        EEPROM.put(eepromAddress, arrs[i]);")
    lines.append("        eepromAddress += sizeArrow;")
    lines.append("    }")
    lines.append("")
    lines.append("    // blink")
    lines.append("    digitalWrite(LED_BUILTIN, HIGH);")
    lines.append("    delay(100);")
    lines.append("    digitalWrite(LED_BUILTIN, LOW);")
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("void dumpEEPROM(arrowInf* oneArrInf, int* eepromAddress) {")
    lines.append("    EEPROM.get(*eepromAddress, *oneArrInf);")
    lines.append("    *eepromAddress += sizeArrow;")
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("void makeAssocArray() {")
    lines.append("    for (int i = 0; i < 128; i++) {")
    lines.append("        assocArray[i] = -1;")
    lines.append("    }")
    lines.append("")
    lines.append("    for (int i = 0; i < ARR_COUNT; i++) {")
    lines.append("        int pin = arrs[i].pin;")
    lines.append("        if (pin >= 0 && pin < 128) {")
    lines.append("            assocArray[pin] = i;")
    lines.append("        }")
    lines.append("    }")
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("void updateArrowAngles(int index) {")
    lines.append("    // Перечитать углы из EEPROM после изменения программатором")
    lines.append("    switch (index) {")
    for arrow in arrows:
        lines.append("        case %d: ws%d.updateAngles(); break;"
                     % (arrow["index"], arrow["index"] + 1))
    lines.append("        default: break;")
    lines.append("    }")
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("void processCommand(String cmd) {")
    lines.append("    // Формат: ARR:1;SET_STR:259.")
    lines.append("    int indexOfColon = cmd.indexOf(':');")
    lines.append("    int indexOfSemiColon = cmd.indexOf(';');")
    lines.append("    int actionColon = cmd.indexOf(':', indexOfSemiColon + 1);")
    lines.append("    int indexOfPoint = cmd.indexOf('.', indexOfSemiColon + 1);")
    lines.append("")
    lines.append("    if (indexOfColon < 0 || indexOfSemiColon < 0 || actionColon < 0 || "
                 "indexOfPoint < 0 ||")
    lines.append("        indexOfSemiColon < indexOfColon || indexOfPoint < actionColon) {")
    lines.append("        return;")
    lines.append("    }")
    lines.append("")
    lines.append("    String device = cmd.substring(0, indexOfColon);")
    lines.append("    if (device != \"ARR\") {")
    lines.append("        return;")
    lines.append("    }")
    lines.append("")
    lines.append("    int pin = cmd.substring(indexOfColon + 1, indexOfSemiColon).toInt();")
    lines.append("    String action = cmd.substring(indexOfSemiColon + 1, actionColon);")
    lines.append("    int value = cmd.substring(actionColon + 1, indexOfPoint).toInt();")
    lines.append("")
    lines.append("    if (pin < 0 || pin >= 128) {")
    lines.append("        return;")
    lines.append("    }")
    lines.append("")
    lines.append("    int arr_inf_assoc = assocArray[pin];")
    lines.append("    if (arr_inf_assoc < 0 || arr_inf_assoc >= ARR_COUNT) {")
    lines.append("        return;")
    lines.append("    }")
    lines.append("")
    lines.append("    if (value < 0) {")
    lines.append("        value = 0;")
    lines.append("    }")
    lines.append("    if (value > 180) {")
    lines.append("        value = 180;")
    lines.append("    }")
    lines.append("")
    lines.append("    if (action == \"SET_STR\") {")
    lines.append("        int new_eeprom_address = 1 + arr_inf_assoc * sizeArrow;")
    lines.append("        EEPROM.update(new_eeprom_address, (uint8_t)value);")
    lines.append("        arrs[arr_inf_assoc].strPos = (uint8_t)value;")
    lines.append("        updateArrowAngles(arr_inf_assoc);")
    lines.append("    }")
    lines.append("    else if (action == \"SET_TRN\") {")
    lines.append("        int new_eeprom_address = 2 + arr_inf_assoc * sizeArrow;")
    lines.append("        EEPROM.update(new_eeprom_address, (uint8_t)value);")
    lines.append("        arrs[arr_inf_assoc].trnPos = (uint8_t)value;")
    lines.append("        updateArrowAngles(arr_inf_assoc);")
    lines.append("    }")
    lines.append("    else if (action == \"MANUAL\") {")
    lines.append("        ;")
    lines.append("    }")
    lines.append("}")
    lines.append("")
    return "\n".join(lines) + "\n"


def _split_even(items, parts):
    q, r = divmod(len(items), parts)
    out = []
    pos = 0
    for i in range(parts):
        size = q + (1 if i < r else 0)
        out.append(items[pos:pos + size])
        pos += size
    return out


def _subset_scheme(scheme, switch_list, signal_list):
    out = dict(scheme)
    elements = []
    for el in scheme.get("elements") or []:
        if not isinstance(el, dict):
            continue
        if el.get("type") in ("switch", "signal"):
            continue
        elements.append(el)
    elements.extend(switch_list)
    elements.extend(signal_list)
    out["elements"] = elements
    return out


def generate(scheme, sw_mode="toggle", sw_pin=None, signal_mode="auto",
             board="uno", servo_mode="auto", boards=1):
    """Генерирует скетч и возвращает словарь для HTTP-ответа."""
    if servo_mode not in SERVO_MODES:
        raise ArduinoGenError("Неизвестный режим сервоприводов: %s" % servo_mode)
    try:
        boards = int(boards)
    except (TypeError, ValueError):
        boards = 1
    if not 1 <= boards <= MAX_BOARDS:
        raise ArduinoGenError("Число плат должно быть от 1 до %d" % MAX_BOARDS)

    normalized = normalize_scheme(scheme)
    title = normalized["meta"].get("title") or "station"
    switches = collect_switches(normalized)
    signals = collect_signals(normalized)
    if board == "auto":
        if boards > 1:
            sw_parts = _split_even(switches, boards)
            sig_parts = _split_even(signals, boards)
            fits_uno = all(
                400 + len(g) * 33 + len(sg) * 80 <= 1600
                for g, sg in zip(sw_parts, sig_parts))
            board = "uno" if fits_uno else "mega"
        else:
            board = _resolve_board("auto", switches, signals)
    else:
        _board_profile(board)

    if boards == 1:
        plan = plan_station(normalized, sw_mode=sw_mode, sw_pin=sw_pin,
                            signal_mode=signal_mode, board=board,
                            servo_mode=servo_mode)
        code = build_sketch(normalized, sw_mode=sw_mode, sw_pin=sw_pin,
                            signal_mode=signal_mode, board=board,
                            servo_mode=servo_mode)
        return {
            "code": code,
            "swMode": plan["swMode"],
            "swPin": plan["swPin"],
            "signalMode": plan["signalMode"],
            "board": plan["board"],
            "servoMode": plan["servoMode"],
            "boards": 1,
            "signals": plan["signals"],
            "pcfModules": plan["pcfModules"],
            "pcaModules": plan["pcaModules"],
            "arrows": plan["arrows"],
            "toggles": plan.get("toggles", []),
            "warnings": plan["warnings"],
            "filename": title + ".ino",
        }

    if len(switches) < boards:
        raise ArduinoGenError(
            "Плат %d, а стрелок в схеме только %d" % (boards, len(switches)))
    groups = _split_even(switches, boards)
    signal_groups = _split_even(signals, boards)
    board_plans = []
    all_arrows = []
    all_signals = []
    all_toggles = []
    all_warnings = []
    code_parts = []
    for bi, group in enumerate(groups):
        sub = _subset_scheme(normalized, group, signal_groups[bi])
        plan = plan_station(sub, sw_mode=sw_mode, sw_pin=sw_pin,
                            signal_mode=signal_mode, board=board,
                            servo_mode=servo_mode)
        code = build_sketch(sub, sw_mode=sw_mode, sw_pin=sw_pin,
                            signal_mode=signal_mode, board=board,
                            servo_mode=servo_mode,
                            board_index=bi + 1, board_total=boards)
        arrows = [dict(a, board=bi + 1) for a in plan["arrows"]]
        all_arrows.extend(arrows)
        all_signals.extend(dict(s, board=bi + 1) for s in plan["signals"])
        all_toggles.extend(dict(t, board=bi + 1)
                           for t in plan.get("toggles", []))
        for w in plan["warnings"]:
            if w not in all_warnings:
                all_warnings.append(w)
        board_plans.append({
            "board": bi + 1,
            "totalBoards": boards,
            "code": code,
            "swMode": plan["swMode"],
            "swPin": plan["swPin"],
            "signalMode": plan["signalMode"],
            "signals": plan["signals"],
            "pcfModules": plan["pcfModules"],
            "pcaModules": plan["pcaModules"],
            "arrows": plan["arrows"],
            "toggles": plan.get("toggles", []),
            "warnings": plan["warnings"],
            "filename": "%s-plata-%d.ino" % (title, bi + 1),
        })
        code_parts.append(code)
    first = board_plans[0]
    pca_all = []
    pcf_all = []
    for bp in board_plans:
        for mod in bp["pcaModules"]:
            pca_all.append(dict(mod, board=bp["board"]))
        for mod in bp["pcfModules"]:
            pcf_all.append(dict(mod, board=bp["board"]))
    return {
        "code": "\n".join(code_parts),
        "swMode": first["swMode"],
        "swPin": first["swPin"],
        "signalMode": signal_mode,
        "board": board,
        "servoMode": servo_mode,
        "boards": boards,
        "signals": all_signals,
        "pcfModules": pcf_all,
        "pcaModules": pca_all,
        "arrows": all_arrows,
        "toggles": all_toggles,
        "warnings": all_warnings,
        "boardPlans": board_plans,
        "filename": title + ".ino",
    }
