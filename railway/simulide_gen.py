"""Генератор схемы SimulIDE (``.sim1``) станции по JSON путевой схемы.

Схема строится по тому же плану :func:`railway.arduino_gen.plan_station`,
что и Arduino-скетч, поэтому номера выводов, сервоприводы, переключатели и
светодиоды совпадают с прошивкой.

Для схемы используются стандартные компоненты SimulIDE 1.1.x:
``Subcircuit`` Uno (ATmega328P), ``Servo``, ``Led``, ``Switch``, ``Node`` и
``I2CToParallel``. Огни светофоров подключаются к Arduino-пинам, а при
режиме PCF8574 (``signal_mode="auto"`` при нехватке пинов или
``signal_mode="pcf"``) роль модулей PCF8574 выполняют преобразователи
SimulIDE ``I2CToParallel`` с адресами 0x20…0x27 на шине I2C A4/A5.
Если пинов Arduino не хватает при ``signal_mode="arduino"``, поднимается
:class:`SimulideGenError` с понятным сообщением.

Модуль не зависит от Flask и БД: вход — словарь схемы, выход — текст .sim1.
"""

from __future__ import annotations

import xml.sax.saxutils as saxutils

from . import arduino_gen
from .model import normalize_scheme


class SimulideGenError(ValueError):
    """Ошибка генерации схемы SimulIDE."""


# --------------------------------------------------------------------------
# Геометрия компонентов SimulIDE 1.1.0
# --------------------------------------------------------------------------

#: Положение подцепи Uno-1 на листе
UNO_POS = (-780, -324)

#: X-координаты выводов Uno: левый ряд (D0..D13) и правый (A0..A5 и питание)
_UNO_LEFT_X = UNO_POS[0] + 8       # -772
_UNO_RIGHT_X = UNO_POS[0] + 152    # -628

#: Смещения Y выводов левого ряда Uno относительно Pos (из Uno.package)
_DIGITAL_Y = {
    0: 16, 1: 24, 2: 32, 3: 40, 4: 48, 5: 56, 6: 64, 7: 72,
    8: 88, 9: 96, 10: 104, 11: 112, 12: 120, 13: 128,
}

#: Смещения Y аналоговых выводов A0..A5 (Arduino-пины 14..19)
_ANALOG_Y = {14: 56, 15: 48, 16: 40, 17: 32, 18: 24, 19: 16}
_ANALOG_ID = {14: "A0", 15: "A1", 16: "A2", 17: "A3", 18: "A4", 19: "A5"}

#: Смещения Y питания Uno относительно Pos
_UNO_5V_Y = 96     # 5V0
_UNO_GND_Y = 80    # GND0

#: Параметры размещения сервоприводов
_SERVO_X = -444
_SERVO_Y0 = -284
_SERVO_DY = 120
_SERVO_PIN_DX = -48
_SERVO_PIN_DY0 = -16
_SERVO_PIN_DY1 = 0
_SERVO_PIN_DY2 = 16

#: Параметры размещения светодиодов светофоров
_LED_X0 = -344
_LED_DX = 64
_LED_Y0 = -244
_LED_DY = 68
_LED_PIN_DX = 16

#: Параметры размещения переключателей
_SWITCH_X = -560
_SWITCH_Y0 = -10
_SWITCH_DY = 80
_SWITCH_PIN_DY = 16

#: Параметры размещения I2CToParallel (эмуляция модулей PCF8574)
_I2C_X = 240
_I2C_DY = 140
_I2C_PIN_DX = 24
_I2C_OUT_DY0 = -24
_I2C_OUT_DY = 8
_I2C_IN_DY = {
    "in0": -24,   # SDA
    "in1": -16,   # SCL
    "in2": 16,    # A0
    "in3": 24,    # A1
    "in4": 32,    # A2
}

#: Цвета огней по индексу LayoutSigns: 0-красный, 1-жёлтый, 2-зелёный,
#: 3-лунный; для резервных огней используется жёлтый
_LED_COLORS = ("Red", "Yellow", "Green", "White")


def _uno_pin(pin):
    """Возвращает ``(pin_id, x, y)`` вывода Uno для номера Arduino-пина."""
    try:
        pin = int(pin)
    except (TypeError, ValueError):
        raise SimulideGenError("Некорректный номер пина Arduino: %r" % (pin,))
    if pin in _DIGITAL_Y:
        return ("Uno-1-%d" % pin,
                _UNO_LEFT_X, UNO_POS[1] + _DIGITAL_Y[pin])
    if pin in _ANALOG_Y:
        return ("Uno-1-%s" % _ANALOG_ID[pin],
                _UNO_RIGHT_X, UNO_POS[1] + _ANALOG_Y[pin])
    raise SimulideGenError("Пин %d не поддерживается схемой Uno" % pin)


def _servo_pos(index):
    return (_SERVO_X, _SERVO_Y0 + index * _SERVO_DY)


def _servo_pin(index, pin_name):
    x, y = _servo_pos(index)
    dx = _SERVO_PIN_DX
    if pin_name == "in0":
        dy = _SERVO_PIN_DY0
    elif pin_name == "in1":
        dy = _SERVO_PIN_DY1
    elif pin_name == "in2":
        dy = _SERVO_PIN_DY2
    else:
        raise SimulideGenError("Неизвестный вывод сервопривода %s" % pin_name)
    return ("Servo-%d-%s" % (index + 1, pin_name), x + dx, y + dy)


def _led_pos(row, col):
    return (_LED_X0 + col * _LED_DX, _LED_Y0 + row * _LED_DY)


def _led_pin(led_index, pos, pin_name):
    x, y = pos
    dx = -_LED_PIN_DX if pin_name == "lPin" else _LED_PIN_DX
    return ("Led-%d-%s" % (led_index, pin_name), x + dx, y)


def _switch_pos(index):
    return (_SWITCH_X, _SWITCH_Y0 + index * _SWITCH_DY)


def _switch_pin(index, pin_name):
    x, y = _switch_pos(index)
    if pin_name == "pinP0":
        return ("Switch-%d-pinP0" % (index + 1), x, y - _SWITCH_PIN_DY)
    if pin_name == "switch0pinN":
        return ("Switch-%d-switch0pinN" % (index + 1), x, y + _SWITCH_PIN_DY)
    raise SimulideGenError("Неизвестный вывод переключателя %s" % pin_name)


def _i2c_pos(index, y0):
    return (_I2C_X, y0 + index * _I2C_DY)


def _i2c_pin(index, pin_name, y0):
    """Возвращает ``(pin_id, x, y)`` вывода I2CToParallel."""
    x, y = _i2c_pos(index, y0)
    if pin_name in _I2C_IN_DY:
        return ("I2CToParallel-%d-%s" % (index + 1, pin_name),
                x - _I2C_PIN_DX, y + _I2C_IN_DY[pin_name])
    if pin_name.startswith("out"):
        try:
            bit = int(pin_name[3:])
        except ValueError:
            bit = -1
        if 0 <= bit <= 7:
            return ("I2CToParallel-%d-out%d" % (index + 1, bit),
                    x + _I2C_PIN_DX,
                    y + _I2C_OUT_DY0 + bit * _I2C_OUT_DY)
    raise SimulideGenError("Неизвестный вывод I2CToParallel %s" % pin_name)


def _poly(points):
    """Собирает pointList внутри XML-атрибута Connector."""
    out = []
    for point in points:
        x, y = int(round(point[0])), int(round(point[1]))
        out.append("%d,%d" % (x, y))
    return ",".join(out)


class _Builder:
    """Сборка XML-элементов схемы и нумерация идентификаторов."""

    def __init__(self):
        self.components = []
        self.nodes = []
        self.connectors = []
        self._node_seq = 0
        self._conn_seq = 0
        self._lane_seq = 0
        self._left_approach = 0
        self._right_approach = 0
        self._rail_channel = 0
        self._i2c_channel = 0

    def add_connector(self, start_pin, start_xy, end_pin, end_xy, points):
        self._conn_seq += 1
        if not points or points[0] != start_xy:
            points = [start_xy] + list(points or [])
        if points[-1] != end_xy:
            points = list(points) + [end_xy]
        self.connectors.append(
            '<item itemtype="Connector" uid="Connector-%d" '
            'startpinid="%s" endpinid="%s" pointList="%s" />'
            % (self._conn_seq, saxutils.quoteattr(start_pin)[1:-1],
               saxutils.quoteattr(end_pin)[1:-1], _poly(points)))

    def add_node(self, pos):
        self._node_seq += 1
        node_id = "Node-%d" % self._node_seq
        self.nodes.append(
            '<item itemtype="Node" CircId="%s" mainComp="false" '
            'Pos="%d,%d" />' % (node_id, pos[0], pos[1]))
        return node_id, pos

    def route_signal(self, start_pin, start_xy, end_pin, end_xy,
                     source_kind, source_index, row=0):
        """Ортогональная трасса от вывода устройства к пину Uno."""
        x1, y1 = start_xy
        x2, y2 = end_xy
        if source_kind == "servo":
            exit_x = x1 - 12 - source_index * 4
        elif source_kind == "led":
            exit_x = x1 + 8 + row * 3
        elif source_kind == "switch":
            exit_x = x1 - 12 - source_index * 4
        else:
            exit_x = x1
        lane_y = -360 - self._lane_seq * 8
        self._lane_seq += 1
        if x2 == _UNO_LEFT_X:
            approach_x = -810 - self._left_approach * 8
            self._left_approach += 1
        else:
            approach_x = -612 + self._right_approach * 6
            self._right_approach += 1
        points = [
            (x1, y1), (exit_x, y1), (exit_x, lane_y),
            (approach_x, lane_y), (approach_x, y2), (x2, y2),
        ]
        self.add_connector(start_pin, start_xy, end_pin, end_xy, points)

    def route_rail_path(self, start_xy, end_xy):
        """Трасса от узла питания/GND к выводу нагрузки (заход слева)."""
        x1, y1 = start_xy
        x2, y2 = end_xy
        channel_x = x2 - 16 - (self._rail_channel % 24) * 4
        self._rail_channel += 1
        return [(x1, y1), (channel_x, y1), (channel_x, y2), (x2, y2)]

    def route_source_to_node(self, source_xy, node_xy):
        x1, y1 = source_xy
        x2, y2 = node_xy
        # Uno 5V/GND находятся справа, узел — ещё правее: выходим вправо,
        # затем спускаемся/поднимаемся по колонке узлов.
        return [(x1, y1), (x2, y1), (x2, y2)]

    def route_led_to_i2c(self, start_pin, start_xy, end_pin, end_xy):
        """Трасса от катода светодиода к выходу I2CToParallel."""
        x1, y1 = start_xy
        x2, y2 = end_xy
        channel_x = x2 + 12 + (self._i2c_channel % 32) * 4
        self._i2c_channel += 1
        return [(x1, y1), (channel_x, y1), (channel_x, y2), (x2, y2)]

    def add_rail_net(self, source_pin, source_xy, loads, node_x, node_y0):
        """Подключает источник питания/земли к списку нагрузок через Node."""
        if not loads:
            return
        if len(loads) == 1:
            load_pin, load_xy = loads[0]
            self.add_connector(source_pin, source_xy, load_pin, load_xy,
                               self.route_rail_path(source_xy, load_xy))
            return
        nodes = []
        for index in range(len(loads) - 1):
            nodes.append(self.add_node((node_x, node_y0 + index * 24)))
        # источник -> Node-1 (pin 0)
        first_id, first_pos = nodes[0]
        self.add_connector(source_pin, source_xy, first_id + "-0",
                           first_pos,
                           self.route_source_to_node(source_xy, first_pos))
        for index, (node_id, node_pos) in enumerate(nodes):
            load_pin, load_xy = loads[index]
            self.add_connector(node_id + "-1", node_pos, load_pin, load_xy,
                               self.route_rail_path(node_pos, load_xy))
            if index < len(nodes) - 1:
                next_id, next_pos = nodes[index + 1]
                self.add_connector(node_id + "-2", node_pos,
                                   next_id + "-0", next_pos,
                                   [node_pos, next_pos])
            else:
                last_pin, last_xy = loads[-1]
                self.add_connector(node_id + "-2", node_pos,
                                   last_pin, last_xy,
                                   self.route_rail_path(node_pos, last_xy))


def _component_svg(itemtype, attrs):
    parts = ['<item itemtype="%s"' % itemtype]
    for key, value in attrs.items():
        parts.append(' %s="%s"' % (key, saxutils.escape(str(value),
                                                         {'"': "&quot;"})))
    parts.append(" />")
    return "".join(parts)


def _build_plan(scheme, sw_mode, sw_pin, signal_mode="auto"):
    normalized = normalize_scheme(scheme)
    try:
        plan = arduino_gen.plan_station(normalized, sw_mode=sw_mode, servo_mode="arduino",
                                        sw_pin=sw_pin,
                                        signal_mode=signal_mode)
    except arduino_gen.ArduinoGenError as error:
        raise SimulideGenError(str(error)) from error
    return normalized, plan


def build_sim1(scheme, sw_mode="toggle", sw_pin=None, signal_mode="auto"):
    """Возвращает текст схемы SimulIDE (.sim1) по словарю схемы станции."""
    normalized, plan = _build_plan(scheme, sw_mode, sw_pin, signal_mode)
    arrows = plan["arrows"]
    signals = plan["signals"]
    toggles = plan.get("toggles") or []
    pcf_modules = plan.get("pcfModules") or []

    builder = _Builder()
    # Модули I2CToParallel размещаем ниже сетки светодиодов
    i2c_y0 = (_LED_Y0 + max(0, len(signals) - 1) * _LED_DY + 120
              if pcf_modules else 0)

    # --- Uno-1 ---------------------------------------------------------
    builder.components.append(
        '<item itemtype="Subcircuit" CircId="Uno-1" mainComp="false" '
        'Show_id="true" Show_Val="false" Pos="%d,%d" rotation="0" '
        'hflip="1" vflip="1" label="Uno-1" idLabPos="0,-20" labelrot="0" '
        'valLabPos="-16,20" valLabRot="0" Logic_Symbol="false">\n'
        '<mainCompProps MainCompId="mega328-109" Frequency="16 MHz" '
        'Auto_Load="false" saveEepr="true" MainMcu="true" '
        'SerialMon="-1" />\n</item>'
        % (UNO_POS[0], UNO_POS[1]))

    # --- Сервоприводы --------------------------------------------------
    servo_devices = []
    for index, arrow in enumerate(arrows):
        pos = _servo_pos(index)
        servo_id = "Servo-%d" % (index + 1)
        builder.components.append(_component_svg("Servo", {
            "CircId": servo_id, "mainComp": "false", "Show_id": "true",
            "Show_Val": "false", "Pos": "%d,%d" % pos, "rotation": "0",
            "hflip": "1", "vflip": "1", "label": servo_id,
            "idLabPos": "-16,-40", "labelrot": "0", "valLabPos": "-16,20",
            "valLabRot": "0", "Speed": "0.2 _s/60º",
            "MinPulse": "1000 _µs", "MaxPulse": "2000 _µs",
            "Input_High_V": "2.5 V", "Input_Low_V": "2.5 V",
            "Input_Imped": "1000 MΩ",
        }))
        servo_devices.append((index, arrow, pos))

    # --- Светодиоды светофоров ----------------------------------------
    led_devices = []
    led_index = 0
    for row, signal in enumerate(signals):
        for col, lamp in enumerate(signal.get("lamps") or []):
            mode = lamp.get("mode")
            if mode not in ("arduino", "pcf"):
                raise SimulideGenError(
                    "Светофор %s: неизвестный режим вывода огня %r"
                    % (signal.get("label", "?"), mode))
            led_index += 1
            pos = _led_pos(row, col)
            led_id = "Led-%d" % led_index
            color = _LED_COLORS[min(int(lamp.get("lamp", 0)),
                                    len(_LED_COLORS) - 1)]
            builder.components.append(_component_svg("Led", {
                "CircId": led_id, "mainComp": "false", "Show_id": "false",
                "Show_Val": "false", "Pos": "%d,%d" % pos,
                "rotation": "0", "hflip": "1", "vflip": "1",
                "label": led_id, "idLabPos": "-16,-24", "labelrot": "0",
                "valLabPos": "-16,20", "valLabRot": "0", "Color": color,
                "Grounded": "false", "Threshold": "2.4 V",
                "MaxCurrent": "30 mA", "Resistance": "100 Ω",
            }))
            led_devices.append((led_index, row, col, signal, lamp, pos))

    # --- Переключатели -------------------------------------------------
    switch_devices = []
    for index, toggle in enumerate(toggles):
        pos = _switch_pos(index)
        switch_id = "Switch-%d" % (index + 1)
        if plan.get("swMode") == "toggle" and len(toggles) == 1:
            label = "SW_PIN"
        else:
            label = "SW_PIN_%d" % (index + 1)
        builder.components.append(_component_svg("Switch", {
            "CircId": switch_id, "mainComp": "false", "Show_id": "true",
            "Show_Val": "false", "Pos": "%d,%d" % pos,
            "rotation": "90", "hflip": "1", "vflip": "1",
            "label": label, "idLabPos": "-12,-24", "labelrot": "0",
            "valLabPos": "-16,20", "valLabRot": "0",
            "Norm_Close": "false", "DT": "false", "Poles": "1",
        }))
        switch_devices.append((index, toggle, pos))

    # --- Преобразователи I2CToParallel (эмуляция модулей PCF8574) -------
    i2c_devices = []
    for module in pcf_modules:
        index = int(module.get("index", len(i2c_devices)))
        pos = _i2c_pos(index, i2c_y0)
        device_id = "I2CToParallel-%d" % (index + 1)
        address = int(module.get("address", 32 + index))
        builder.components.append(_component_svg("I2CToParallel", {
            "CircId": device_id, "mainComp": "false", "Show_id": "true",
            "Show_Val": "false", "Pos": "%d,%d" % pos, "rotation": "0",
            "hflip": "1", "vflip": "1", "label": device_id,
            "idLabPos": "-16,-24", "labelrot": "0", "valLabPos": "0,0",
            "valLabRot": "0", "Control_Code": str(address),
            "Frequency": "100 _KHz",
        }))
        i2c_devices.append((index, module, pos))

    # --- Сигнальные цепи ----------------------------------------------
    for index, arrow, pos in servo_devices:
        pin_id, px, py = _servo_pin(index, "in2")
        uno_id, ux, uy = _uno_pin(arrow["servoPin"])
        builder.route_signal(pin_id, (px, py), uno_id, (ux, uy),
                             "servo", index)

    for led_idx, row, col, signal, lamp, pos in led_devices:
        pin_id, px, py = _led_pin(led_idx, pos, "rPin")
        if lamp.get("mode") == "pcf":
            module_index = int(lamp.get("module", 0))
            out_name = "out%d" % int(lamp.get("pin", 0))
            out_id, ox, oy = _i2c_pin(module_index, out_name, i2c_y0)
            points = builder.route_led_to_i2c(pin_id, (px, py), out_id,
                                              (ox, oy))
            builder.add_connector(pin_id, (px, py), out_id, (ox, oy), points)
        else:
            uno_id, ux, uy = _uno_pin(lamp["pin"])
            # row — номер светофора; для выхода из строки используем его
            builder.route_signal(pin_id, (px, py), uno_id, (ux, uy),
                                 "led", led_idx, row=row)

    for index, toggle, pos in switch_devices:
        pin_id, px, py = _switch_pin(index, "pinP0")
        uno_id, ux, uy = _uno_pin(toggle["pin"])
        builder.route_signal(pin_id, (px, py), uno_id, (ux, uy),
                             "switch", index)

    # --- Питание +5V и земля ------------------------------------------
    # В LayoutSigns светодиоды активны низким уровнем: их аноды (lPin)
    # подключены к +5V, катоды (rPin) — к пинам Arduino.
    supply_loads = []
    for index, arrow, pos in servo_devices:
        pin_id, px, py = _servo_pin(index, "in0")
        supply_loads.append((pin_id, (px, py)))
    for led_idx, row, col, signal, lamp, pos in led_devices:
        pin_id, px, py = _led_pin(led_idx, pos, "lPin")
        supply_loads.append((pin_id, (px, py)))

    ground_loads = []
    for index, arrow, pos in servo_devices:
        pin_id, px, py = _servo_pin(index, "in1")
        ground_loads.append((pin_id, (px, py)))
    for index, toggle, pos in switch_devices:
        pin_id, px, py = _switch_pin(index, "switch0pinN")
        ground_loads.append((pin_id, (px, py)))
    for index, module, pos in i2c_devices:
        # A0..A2 притянуты к земле: адрес задаётся Control_Code
        for pin_name in ("in2", "in3", "in4"):
            pin_id, px, py = _i2c_pin(index, pin_name, i2c_y0)
            ground_loads.append((pin_id, (px, py)))

    # Узлы питания размещаются справа от всех светодиодов
    right_edge = max((pos[0] + _LED_PIN_DX for *_, pos in led_devices),
                     default=_LED_X0 + 48)
    node_x_5v = right_edge + 96
    node_x_gnd = node_x_5v + 48
    source_5v = ("Uno-1-5V0", _UNO_RIGHT_X, UNO_POS[1] + _UNO_5V_Y)
    source_gnd = ("Uno-1-GND0", _UNO_RIGHT_X, UNO_POS[1] + _UNO_GND_Y)
    builder.add_rail_net(source_5v[0], (source_5v[1], source_5v[2]),
                         supply_loads, node_x_5v, 80)
    builder.add_rail_net(source_gnd[0], (source_gnd[1], source_gnd[2]),
                         ground_loads, node_x_gnd, 80)

    # --- Шина I2C: Uno A4/A5 (SDA/SCL) -> I2CToParallel in0/in1 ----------
    if i2c_devices:
        sda_loads = []
        scl_loads = []
        for index, module, pos in i2c_devices:
            pin_id, px, py = _i2c_pin(index, "in0", i2c_y0)
            sda_loads.append((pin_id, (px, py)))
            pin_id, px, py = _i2c_pin(index, "in1", i2c_y0)
            scl_loads.append((pin_id, (px, py)))
        source_sda = ("Uno-1-A4", _UNO_RIGHT_X,
                      UNO_POS[1] + _ANALOG_Y[18])
        source_scl = ("Uno-1-A5", _UNO_RIGHT_X,
                      UNO_POS[1] + _ANALOG_Y[19])
        builder.add_rail_net(source_sda[0], (source_sda[1], source_sda[2]),
                             sda_loads, 48, 80)
        builder.add_rail_net(source_scl[0], (source_scl[1], source_scl[2]),
                             scl_loads, 80, 80)

    lines = [
        '<circuit version="1.1.0-SR2" rev="260312" stepSize="1000000" '
        'stepsPS="1000000" NLsteps="100000" reaStep="1000000" animate="0" >',
        "",
    ]
    for line in builder.components:
        lines.append(line)
        lines.append("")
    for line in builder.nodes:
        lines.append(line)
        lines.append("")
    for line in builder.connectors:
        lines.append(line)
        lines.append("")
    lines.append("</circuit>")
    lines.append("")
    return "\n".join(lines)


def generate(scheme, sw_mode="toggle", sw_pin=None, signal_mode="auto"):
    """Возвращает словарь для HTTP-ответа с .sim1 и метаданными."""
    normalized, plan = _build_plan(scheme, sw_mode, sw_pin, signal_mode)
    text = build_sim1(normalized, sw_mode=sw_mode, sw_pin=sw_pin,
                      signal_mode=signal_mode)
    title = normalized["meta"].get("title") or "station"
    return {
        "sim1": text,
        "code": text,
        "filename": title + ".sim1",
        "signalMode": plan.get("signalMode", signal_mode),
        "pcfModules": plan.get("pcfModules", []),
        "swMode": plan["swMode"],
        "swPin": plan["swPin"],
        "arrows": plan["arrows"],
        "signals": plan["signals"],
        "toggles": plan.get("toggles", []),
        "warnings": plan.get("warnings", []),
    }
