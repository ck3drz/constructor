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

#: Максимум стрелок, которые перебирает программатор (Programmer.ino)
MAX_ARROWS = 20

#: Размер структуры arrowInf (4 байта) — шаг адресов EEPROM
EEPROM_STRIDE = 4

#: Сообщение перехода в режим программирования
ST_MSG = "DEBUG"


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


def _validate_pin(pin, label):
    if pin in RESERVED_PINS:
        raise ArduinoGenError(
            "Пин %d (%s) зарезервирован: занят Serial или встроенным "
            "светодиодом" % (pin, label))
    if not 2 <= pin <= MAX_PIN:
        raise ArduinoGenError(
            "Пин %d (%s) вне допустимого диапазона 2..%d"
            % (pin, label, MAX_PIN))
    return pin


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


def plan_station(scheme, sw_mode="toggle", sw_pin=None):
    """План генерации: пины, углы и адреса EEPROM для каждой стрелки.

    ``sw_mode``:
      * ``"toggle"`` — один общий переключатель ``SW_PIN`` на все стрелки
        (как в ArduinoStationBase.ino), пин задаётся ``sw_pin``;
      * ``"per-arrow"`` — у каждой стрелки свой переключатель (``swPin`` в
        свойствах стрелки или свободный пин из пула).
    """
    if sw_mode not in ("toggle", "per-arrow"):
        raise ArduinoGenError("Неизвестный режим переключателей: %s" % sw_mode)

    scheme = normalize_scheme(scheme)
    switches = collect_switches(scheme)
    if not switches:
        raise ArduinoGenError(
            "В схеме нет стрелок — Arduino-скетч станции генерировать не из чего")
    if len(switches) > MAX_ARROWS:
        raise ArduinoGenError(
            "Стрелок в схеме %d, а программатор поддерживает не более %d"
            % (len(switches), MAX_ARROWS))

    warnings = []
    numbers = [str(sw.get("number", "")).strip() for sw in switches]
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
    explicit = {}
    for index, sw in enumerate(switches):
        servo_raw = _pin_number(sw.get("servoPin", 0))
        if servo_raw:
            _validate_pin(servo_raw, "сервопривод стрелки %s"
                          % (numbers[index] or index + 1))
            if servo_raw in used:
                raise ArduinoGenError(
                    "Пин %d занят несколькими устройствами" % servo_raw)
            used.add(servo_raw)
            explicit[(index, "servo")] = servo_raw

        if sw_mode == "toggle":
            if _pin_number(sw.get("swPin", 0)):
                warnings.append(
                    "Стрелка %s: swPin=%s игнорируется в режиме toggle"
                    % (numbers[index] or index + 1, sw.get("swPin")))
            continue

        sw_raw = _pin_number(sw.get("swPin", 0))
        if sw_raw:
            _validate_pin(sw_raw, "переключатель стрелки %s"
                          % (numbers[index] or index + 1))
            if sw_raw in used:
                raise ArduinoGenError(
                    "Пин %d занят несколькими устройствами" % sw_raw)
            used.add(sw_raw)
            explicit[(index, "sw")] = sw_raw

    common_sw_pin = None
    if sw_mode == "toggle":
        common_sw_pin = DEFAULT_SW_PIN if sw_pin is None else _pin_number(sw_pin)
        _validate_pin(common_sw_pin, "общий переключатель")
        if common_sw_pin in used:
            raise ArduinoGenError(
                "Пин %d общего переключателя уже занят сервоприводом"
                % common_sw_pin)
        used.add(common_sw_pin)

    arrows = []
    for index, sw in enumerate(switches):
        servo_pin = explicit.get((index, "servo"))
        if servo_pin is None:
            for candidate in DEFAULT_SERVO_PINS:
                if candidate not in used:
                    servo_pin = candidate
                    used.add(servo_pin)
                    break
        if servo_pin is None:
            raise ArduinoGenError(
                "Не хватило свободных пинов для сервоприводов (стрелок %d)"
                % len(switches))

        arrow_sw_pin = None
        if sw_mode == "per-arrow":
            arrow_sw_pin = explicit.get((index, "sw"))
            if arrow_sw_pin is None:
                for candidate in DEFAULT_SWITCH_PINS:
                    if candidate not in used:
                        arrow_sw_pin = candidate
                        used.add(arrow_sw_pin)
                        break
            if arrow_sw_pin is None:
                raise ArduinoGenError(
                    "Не хватило свободных пинов для переключателей стрелок; "
                    "используйте режим toggle или задайте пины явно")

        arrows.append({
            "index": index,
            "id": sw.get("id", ""),
            "number": numbers[index] or str(index + 1),
            "servoPin": servo_pin,
            "swPin": arrow_sw_pin,
            "strAngle": _clamp_angle(sw.get("strAngle"), DEFAULT_STR_POS),
            "trnAngle": _clamp_angle(sw.get("trnAngle"), DEFAULT_TRN_POS),
            "eepromStr": index * EEPROM_STRIDE + 1,
            "eepromTrn": index * EEPROM_STRIDE + 2,
            "eepromState": index * EEPROM_STRIDE + 3,
        })

    return {
        "swMode": sw_mode,
        "swPin": common_sw_pin,
        "arrows": arrows,
        "warnings": warnings,
    }


def _pin_lines(plan):
    lines = []
    for arrow in plan["arrows"]:
        lines.append("#define WS%d_SR_PIN %d" % (arrow["index"] + 1,
                                                 arrow["servoPin"]))
    lines.append("")
    if plan["swMode"] == "toggle":
        lines.append("#define SW_PIN %d" % plan["swPin"])
    else:
        for arrow in plan["arrows"]:
            lines.append("#define SW_PIN_%d %d" % (arrow["index"] + 1,
                                                   arrow["swPin"]))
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
        lines.append("    pinMode(SW_PIN, INPUT_PULLUP);")
    else:
        for arrow in plan["arrows"]:
            lines.append("    pinMode(SW_PIN_%d, INPUT_PULLUP);"
                         % (arrow["index"] + 1))
    return lines


def _process_arrows(plan):
    lines = []
    arrows = plan["arrows"]
    if plan["swMode"] == "toggle":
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
            n = arrow["index"] + 1
            lines.append("    if (digitalRead(SW_PIN_%d) == HIGH) {" % n)
            lines.append("        ws%d.switchStraight();" % n)
            lines.append("    }")
            lines.append("    else {")
            lines.append("        ws%d.switchTurning();" % n)
            lines.append("    }")
    return lines


def build_sketch(scheme, sw_mode="toggle", sw_pin=None):
    """Возвращает текст Arduino-скетча станции для схемы.

    Исключение :class:`ArduinoGenError` — если стрелок нет, пины конфликтуют
    или не хватает доступных пинов.
    """
    plan = plan_station(scheme, sw_mode=sw_mode, sw_pin=sw_pin)
    arrows = plan["arrows"]
    count = len(arrows)
    meta = scheme.get("meta") if isinstance(scheme, dict) else None
    title = (meta or {}).get("title") or "без названия"

    lines = []
    lines.append("/*")
    lines.append(" * Автоматически сгенерированный скетч станции.")
    lines.append(" * Источник: конструктор путевой схемы, схема: %s" % title)
    lines.append(" * Совместим с ArduinoStationBase.ino и stationLib.h/.cpp")
    lines.append(" * из проекта stationProgrammer (протокол программатора DEBUG).")
    lines.append(" * Стрелок: %d" % count)
    lines.append(" *")
    lines.append(" * Первичная инициализация: задайте KEY = INIT_KEY (350), прошейте")
    lines.append(" * плату — значения arrs[] запишутся в EEPROM; затем верните KEY = 340.")
    lines.append(" * Сгенерировано railway/arduino_gen.py — правьте схему, а не файл.")
    lines.append(" */")
    lines.append("")
    lines.append('#include "stationLib.h"')
    lines.append("#include <EEPROM.h>")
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
    lines.append("// Пины сервоприводов и переключателей (по схеме)")
    lines.extend(_pin_lines(plan))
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
    lines.append("int assocArray[40];")
    lines.append("")
    lines.append("void send(const arrowInf* sheet);")
    lines.append("bool receive(arrowInf* sheet);")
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
    lines.append("}")
    lines.append("")
    lines.append("")
    lines.append("void processArrows() {")
    lines.extend(_process_arrows(plan))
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
    lines.append("    for (int i = 0; i < 40; i++) {")
    lines.append("        assocArray[i] = -1;")
    lines.append("    }")
    lines.append("")
    lines.append("    for (int i = 0; i < ARR_COUNT; i++) {")
    lines.append("        int pin = arrs[i].pin;")
    lines.append("        if (pin >= 0 && pin < 40) {")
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
    lines.append("    if (pin < 0 || pin >= 40) {")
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


def generate(scheme, sw_mode="toggle", sw_pin=None):
    """Генерирует скетч и возвращает словарь для HTTP-ответа."""
    plan = plan_station(scheme, sw_mode=sw_mode, sw_pin=sw_pin)
    scheme = normalize_scheme(scheme)
    title = scheme["meta"].get("title") or "station"
    return {
        "code": build_sketch(scheme, sw_mode=sw_mode, sw_pin=sw_pin),
        "swMode": plan["swMode"],
        "swPin": plan["swPin"],
        "arrows": plan["arrows"],
        "warnings": plan["warnings"],
        "filename": title + ".ino",
    }
