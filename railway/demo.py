"""Демонстрационная схема промежуточной станции (загружается при первом запуске).

Схема собрана из реально стыкующихся элементов: порты стрелок совпадают с
концами путей, поэтому проверка схемы не выдаёт ошибок.
"""

from __future__ import annotations

from .catalog import SHUNT_PURPOSES
from .model import make_element, normalize_scheme

LEN = 6      # длина стрелочного перевода, клеток
RISE = 2     # смещение на соседний путь, клеток


def _apply_isy_aspects(scheme):
    """Показания маршрутов примера по ИСИ РЖД (п. 14, 16, 19).

    * приём без отклонения по стрелочному переводу — один зелёный огонь
      (следующий светофор открыт, п. 16.1) или один жёлтый (закрыт, п. 16.3);
    * приём с отклонением на боковой путь — два жёлтых огня (п. 16.5),
      с верхним мигающим при открытом следующем светофоре (п. 16.4);
    * отправление — один зелёный огонь (п. 19.1); с главного пути с
      отклонением по стрелочному переводу — два жёлтых огня (п. 19.3, 19.4);
    * маневровый маршрут — один лунно-белый огонь (п. 14 п. 7).
    """
    elements = scheme.get("elements") or []
    by_id = {el.get("id"): el for el in elements}
    main_tracks = {
        str(el.get("label") or "") for el in elements
        if el.get("type") == "track" and el.get("kind") == "main"
    }

    def next_open(route):
        nxt = by_id.get(route.get("toSignal"))
        if not nxt or nxt.get("type") != "signal":
            return False
        if str(nxt.get("purpose") or "") in SHUNT_PURPOSES:
            return False
        return str(nxt.get("aspect") or "") not in ("", "red", "blue", "off")

    for route in scheme.get("routes") or []:
        signal = by_id.get(route.get("signal")) or {}
        purpose = str(signal.get("purpose") or "выходной")
        if route.get("kind") == "shunting" or purpose in SHUNT_PURPOSES:
            route["aspect"] = "lunar"
            continue
        deviation = any(
            str(item.get("pos") or "") == "minus"
            for item in (route.get("switches") or []))
        route_type = route.get("type")
        if route_type in ("receive", "through"):
            if deviation:
                route["aspect"] = ("two_yellow_blink" if next_open(route)
                                   else "two_yellow")
            else:
                route["aspect"] = "green" if next_open(route) else "yellow"
        elif route_type == "departure":
            from_track = str(route.get("fromTrack") or "")
            if from_track in main_tracks and deviation:
                route["aspect"] = ("two_yellow_blink" if next_open(route)
                                   else "two_yellow")
            else:
                route["aspect"] = "green"
        else:
            route["aspect"] = "green"


def _switch(x, y, number, hand="right", branch="down", mark="1/9"):
    return make_element("switch", x, y, number=number, hand=hand, branch=branch,
                        len=LEN, rise=RISE, mark=mark, kind="ordinary",
                        labelPos="above")


def demo_scheme():
    """Возвращает JSON демонстрационной схемы."""
    elements = []

    # ---------------- Пути ----------------
    # Сверху вниз: I (нечётный главный), 3, 4 (станционные), II (чётный главный)
    elements += [
        make_element("track", -30, 0, len=88, kind="main", label="I", labelPos="above"),
        make_element("track", -16, 2, len=62, kind="station", label="3", labelPos="above"),
        make_element("track", -10, 4, len=48, kind="station", label="4", labelPos="above"),
        make_element("track", -30, 6, len=88, kind="main", label="II", labelPos="above"),
        make_element("track", 32, 8, len=12, kind="access", label="6", labelPos="below"),
    ]

    # ---------------- Стрелочные переводы ----------------
    # Нечётная (левая) горловина: №1, №3, №5, №7, №9
    elements += [
        _switch(-22, 0, "1", "right", "down"),   # I -> 3
        _switch(-16, 6, "3", "right", "up"),     # II -> 4
        _switch(-10, 2, "5", "right", "down"),   # 3 -> 4
        _switch(-2, 4, "7", "right", "up"),      # 4 -> 3
        _switch(8, 4, "9", "right", "down"),     # 4 -> II
    ]
    # Чётная (правая) горловина: №2, №4, №6, №8, №10
    elements += [
        _switch(52, 0, "2", "left", "down", mark="1/11"),   # I -> 3
        _switch(26, 2, "4", "right", "down"),               # 3 -> 4
        _switch(40, 2, "6", "left", "down"),                # 3 -> 4
        _switch(44, 6, "8", "left", "up", mark="1/11"),     # 4 -> II
        _switch(26, 6, "10", "right", "down"),              # II -> 6 (подъездной)
    ]
    # ---------------- Светофоры ----------------
    # Свойство face — направление, в котором светофор открывает маршрут
    # (left — нечётное, влево; right — чётное, вправо).
    # Сторона мачты — с правой стороны по направлению движения (п. 8 ИСИ):
    # при движении влево это «up», при движении вправо — «down».
    # Входные показывают «два жёлтых огня» — приём на боковой путь с
    # отклонением по стрелочному переводу (п. 16.5 ИСИ).
    elements += [
        # Входные
        make_element("signal", 56, 0, label="Н", purpose="входной", kind="mast",
                     face="left", aspect="two_yellow", side="up", labelSide="left"),
        make_element("signal", -26, 6, label="Ч", purpose="входной", kind="mast",
                     face="right", aspect="two_yellow", side="down", labelSide="right"),
        # Выходные нечётные (отправление влево)
        make_element("signal", -18, 0, label="Н1", purpose="выходной", kind="mast",
                     face="left", aspect="red", side="up", labelSide="left"),
        make_element("signal", -14, 2, label="Н3", purpose="выходной", kind="mast",
                     face="left", aspect="red", side="up", labelSide="left"),
        make_element("signal", -6, 4, label="Н5", purpose="выходной", kind="mast",
                     face="left", aspect="red", side="up", labelSide="left"),
        # Выходные чётные (отправление вправо)
        make_element("signal", 36, 6, label="Ч2", purpose="выходной", kind="mast",
                     face="right", aspect="green", side="down", labelSide="right"),
        make_element("signal", 36, 4, label="Ч4", purpose="выходной", kind="mast",
                     face="right", aspect="red", side="down", labelSide="right"),
        make_element("signal", 22, 2, label="Ч6", purpose="выходной", kind="mast",
                     face="right", aspect="red", side="down", labelSide="right"),
        # Маневровые (один лунно-белый огонь — разрешается маневровому
        # составу, п. 14 п. 7 ИСИ)
        make_element("signal", 20, 4, label="М2", purpose="маневровый", kind="dwarf",
                     face="right", aspect="lunar", side="down", labelSide="left"),
        make_element("signal", 40, 8, label="М4", purpose="маневровый", kind="dwarf",
                     face="left", aspect="lunar", side="up", labelSide="left"),
    ]

    # ---------------- Габариты и сооружения ----------------
    elements += [
        make_element("limitpost", -13, 1, side="up"),
        make_element("limitpost", 0, 3, side="up"),
        make_element("limitpost", 34, 5, side="up"),
        make_element("insulation", -28, 0),
        make_element("insulation", -28, 6),
        make_element("insulation", 54, 0),
        make_element("insulation", 54, 6),
        make_element("platform", -6, 0.55, w=22, h=0.75,
                     label="Пассажирская платформа", kind="passenger"),
        make_element("platform", 20, 4.3, w=12, h=0.8,
                     label="Грузовая платформа", kind="freight"),
        make_element("bumper", 44, 8, dir="left", label="Упор"),
        make_element("boundary", -30, 3, h=10, label="Граница станции"),
        make_element("boundary", 58, 3, h=10, label="Граница станции"),
        make_element("arrow", -30, -1.5, len=6, dir="left", label="На Москву",
                     labelPos="above"),
        make_element("arrow", 58, -1.5, len=6, dir="right", label="На Санкт-Петербург",
                     labelPos="above"),
        make_element("text", 14, -3.6, text="СТАНЦИЯ КУЗНЕЦОВО", size=18, bold=True,
                     align="center", color="#10202e"),
    ]

    scheme = normalize_scheme({
        "meta": {
            "title": "Путевая схема станции Кузнецово",
            "station": "Кузнецово",
            "code": "",
            "scale": 5.0,
            "author": "Демонстрационная схема",
            "notes": "Промежуточная станция, поперечная схема путевого развития: "
                     "два главных пути (I, II), два станционных (3, 4) "
                     "и подъездной путь 6.",
        },
        "view": {"grid": True, "x": 0, "y": 0, "zoom": 1},
        "elements": elements,
        "routes": [],
    })

    # Маршруты собираются сразу, чтобы демонстрация была «живой»
    from .routes import build_routes  # локальный импорт во избежание цикла

    scheme["routes"], _ = build_routes(scheme, keep_manual=False)
    _apply_isy_aspects(scheme)
    return scheme


def mini_test_station():
    """Маленькая станция для теста функционала: 3 пути, 3 стрелки, 3 светофора."""
    elements = [
        # Три пути: главный I и станционные 2, 3
        make_element("track", -4, 0, len=48, kind="main", label="I",
                     labelPos="above"),
        make_element("track", 12, 2, len=32, kind="station", label="2",
                     labelPos="above"),
        make_element("track", 18, 4, len=26, kind="station", label="3",
                     labelPos="below"),
        # Три стрелочных перевода: левая горловина (1, 2) и съезд справа (3)
        make_element("switch", 6, 0, number="1", hand="right", branch="down",
                     len=LEN, rise=RISE, mark="1/9", kind="ordinary",
                     labelPos="above"),
        make_element("switch", 12, 2, number="2", hand="right", branch="down",
                     len=LEN, rise=RISE, mark="1/9", kind="ordinary",
                     labelPos="above"),
        make_element("switch", 38, 2, number="3", hand="left", branch="up",
                     len=LEN, rise=RISE, mark="1/9", kind="ordinary",
                     labelPos="above"),
        # Три светофора: входной Н и выходные Ч1, Ч2. Движение вправо —
        # мачты с правой стороны по направлению движения (side="down", п. 8 ИСИ).
        make_element("signal", -2, 0, label="Н", purpose="входной",
                     kind="mast", face="right", aspect="two_yellow", side="down",
                     labelSide="left"),
        make_element("signal", 42, 0, label="Ч1", purpose="выходной",
                     kind="mast", face="right", aspect="red", side="down",
                     labelSide="right"),
        make_element("signal", 42, 2, label="Ч2", purpose="выходной",
                     kind="mast", face="right", aspect="red", side="down",
                     labelSide="right"),
        # Изолирующие стыки на концах путей
        make_element("insulation", -4, 0),
        make_element("insulation", 44, 0),
        make_element("insulation", 44, 2),
        make_element("insulation", 44, 4),
    ]
    scheme = normalize_scheme({
        "meta": {
            "title": "Мини-станция для теста (3 пути, 3 стрелки, 3 светофора)",
            "station": "Мини-станция",
            "code": "",
            "scale": 5.0,
            "author": "Тестовая схема",
            "notes": "Три пути (I, 2, 3), три стрелочных перевода (1–3), "
                     "три светофора (Н, Ч1, Ч2).",
        },
        "view": {"grid": True, "x": 0, "y": 0, "zoom": 1},
        "elements": elements,
        "routes": [],
    })
    from .routes import build_routes  # локальный импорт во избежание цикла
    scheme["routes"], _ = build_routes(scheme, keep_manual=False)
    _apply_isy_aspects(scheme)
    return scheme
