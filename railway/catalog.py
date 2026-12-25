"""Каталог элементов путевой схемы — единый источник истины.

Этот модуль описывает:
  * типы элементов (путь, стрелка, светофор, ...);
  * набор редактируемых свойств каждого типа (схему свойств забирает фронтенд,
    поэтому панель свойств в браузере строится автоматически);
  * порядок отрисовки (``z``) и признак "прилипания" к рельсовой линии.

Модуль не зависит от Flask — его можно использовать как библиотеку.
"""

# Сторона клетки в пикселях при масштабе 1.0. Все координаты элементов
# задаются в клетках (целые числа), а в SVG переводятся умножением на GRID.
GRID = 24

# --------------------------------------------------------------------------
# Вспомогательные конструкторы описаний свойств
# --------------------------------------------------------------------------


def prop(key, label, kind, default, **extra):
    """Описание одного редактируемого свойства элемента."""
    data = {"key": key, "label": label, "type": kind, "default": default}
    data.update(extra)
    return data


def sel(options, default):
    """Список вариантов для выпадающего списка: пары (значение, подпись)."""
    return [{"value": v, "label": t} for v, t in options]


# Общие для нескольких типов свойства
P_LEN = prop("len", "Длина, клеток", "number", 10, min=1, max=240, step=1)
P_RISE = prop("rise", "Смещение, клеток", "number", 1, min=1, max=8, step=1)

TRACK_KINDS = sel(
    [
        ("main", "Главный путь"),
        ("station", "Станционный путь"),
        ("siding", "Соединительный путь"),
        ("access", "Подъездной путь"),
        ("deadend", "Тупик / вытяжной"),
    ],
    "station",
)

#: Показания светофоров по ИСИ (приложение № 1 к ПТЭ, приказ Минтранса РФ
#: от 23.06.2022 № 250): п. 14 — основные значения сигналов, п. 18 —
#: пригласительный сигнал (один лунно-белый мигающий огонь).
SIGNAL_ASPECTS = sel(
    [
        ("green", "Один зелёный огонь"),
        ("yellow_blink", "Один жёлтый мигающий огонь"),
        ("yellow", "Один жёлтый огонь"),
        ("two_yellow_blink", "Два жёлтых огня, верхний мигающий"),
        ("two_yellow", "Два жёлтых огня"),
        ("red", "Один красный огонь"),
        ("lunar", "Один лунно-белый огонь"),
        ("lunar_blink", "Один лунно-белый мигающий огонь (пригласительный)"),
        ("blue", "Один синий огонь"),
        ("green_blink", "Один зелёный мигающий огонь"),
        ("green_yellow", "Один зелёный и один жёлтый огни"),
        ("off", "Погашен"),
    ],
    "green",
)

#: Типы светофоров по назначению (п. 6 ИСИ). Пригласительный сигнал —
#: это показание входного, маршрутного или выходного светофора, а не тип.
SIGNAL_PURPOSES = sel(
    [
        ("входной", "Входной"),
        ("выходной", "Выходной"),
        ("маршрутный", "Маршрутный"),
        ("проходной", "Проходной"),
        ("прикрытия", "Прикрытия"),
        ("заградительный", "Заградительный"),
        ("предупредительный", "Предупредительный"),
        ("повторительный", "Повторительный"),
        ("локомотивный", "Локомотивный"),
        ("маневровый", "Маневровый"),
        ("горочный", "Горочный"),
        ("въездной", "Въездной (выездной)"),
        ("технологический", "Технологический"),
    ],
    "выходной",
)

#: Роли огней (линз) светофора в порядке нумерации огней LayoutSigns:
#: 0 — красный, 1 — жёлтый, 2 — зелёный, 3 — лунно-белый,
#: 4 — второй (верхний) жёлтый, 5 — синий.
LAMP_ROLES = ("red", "yellow", "green", "lunar", "yellow2", "blue")

#: Показание ИСИ -> (горящие роли огней, мигающая роль или None).
ASPECT_LAMPS = {
    "green": (("green",), None),
    "yellow_blink": (("yellow",), "yellow"),
    "yellow": (("yellow",), None),
    "two_yellow_blink": (("yellow", "yellow2"), "yellow2"),
    "two_yellow": (("yellow", "yellow2"), None),
    "red": (("red",), None),
    "lunar": (("lunar",), None),
    "lunar_blink": (("lunar",), "lunar"),
    "blue": (("blue",), None),
    "green_blink": (("green",), "green"),
    "green_yellow": (("green", "yellow"), None),
    "off": ((), None),
}

#: Назначения светофоров с маневровой сигнализацией (лунно-белый и синий).
SHUNT_PURPOSES = ("маневровый", "горочный")

#: Устаревшее назначение «пригласительный» (до приведения к ИСИ):
#: пригласительный сигнал — показание, а не тип светофора.
LEGACY_PURPOSES = {"пригласительный": ("входной", "lunar_blink")}


def signal_lamp_kinds(el):
    """Набор линз (ролей огней) светофора по ИСИ.

    Маневровые и горочные светофоры имеют лунно-белую и синюю линзы
    (п. 14 ИСИ: лунно-белый огонь — разрешается, синий — запрещается).
    Остальные — красную, жёлтую и зелёную; флаг «Лунно-белый огонь»
    добавляет лунно-белую линзу, а показания «два жёлтых» и «синий»
    добавляют соответствующие линзы.
    """
    purpose = str(el.get("purpose") or "выходной")
    if purpose in SHUNT_PURPOSES:
        lamps = ["lunar", "blue"]
    else:
        lamps = ["red", "yellow", "green"]
        if el.get("lunar"):
            lamps.append("lunar")
    aspect = str(el.get("aspect") or "green")
    roles, _ = ASPECT_LAMPS.get(aspect, ASPECT_LAMPS["green"])
    for role in roles:
        if role in lamps:
            continue
        if role == "lunar":
            # Без отдельного лунного огня лунно-белое показание
            # отображается зелёной линзой (как и раньше)
            continue
        lamps.append(role)
    return lamps


def _role_index(lamps, role):
    if role in lamps:
        return lamps.index(role)
    # Лунно-белое показание без отдельной линзы — на зелёной;
    # «верхний жёлтый» без второй жёлтой линзы — на жёлтой.
    fallback = {"lunar": "green", "yellow2": "yellow"}.get(role)
    if fallback and fallback in lamps:
        return lamps.index(fallback)
    return None


def signal_aspect_lamps(el):
    """Активные и мигающий огни светофора для его показания.

    Возвращает ``(active, blink)`` — список индексов горящих огней и
    индекс мигающего огня (или ``None``). Флаг «blink» оставлен для
    совместимости со старыми схемами и включает мигание первого огня.
    """
    lamps = signal_lamp_kinds(el)
    aspect = str(el.get("aspect") or "green")
    roles, blink_role = ASPECT_LAMPS.get(aspect, ASPECT_LAMPS["green"])
    active = []
    for role in roles:
        index = _role_index(lamps, role)
        if index is not None and index not in active:
            active.append(index)
    blink = None
    if blink_role is not None:
        blink = _role_index(lamps, blink_role)
    if el.get("blink") and aspect != "off" and active and blink is None:
        blink = active[0]
    return active, blink


def signal_closed_lamps(el):
    """Запрещающее (закрытое) показание светофора.

    Для маневровых и горочных светофоров это синий огонь, для остальных —
    красный; погашенный светофор остаётся погашенным.
    """
    aspect = str(el.get("aspect") or "green")
    if aspect == "off":
        return []
    lamps = signal_lamp_kinds(el)
    role = "blue" if str(el.get("purpose") or "") in SHUNT_PURPOSES else "red"
    index = _role_index(lamps, role)
    return [] if index is None else [index]

#: Категории маршрутов
ROUTE_KINDS = sel([("train", "Поездной"), ("shunting", "Маневровый")], "train")

#: Виды маршрутов
ROUTE_TYPES = sel(
    [
        ("receive", "Приём"),
        ("departure", "Отправление"),
        ("through", "Безостановочный пропуск"),
        ("shunting", "Маневровый"),
        ("transmission", "Передача"),
        ("hump", "Горочный"),
    ],
    "receive",
)

#: Направление маршрута
ROUTE_DIRECTIONS = sel(
    [("odd", "Нечётное (влево)"), ("even", "Чётное (вправо)")], "odd")


# --------------------------------------------------------------------------
# Описание типов элементов
# --------------------------------------------------------------------------

ELEMENT_TYPES = [
    {
        "type": "track",
        "label": "Путь",
        "short": "Путь",
        "group": "Путевое развитие",
        "hint": "Прямой горизонтальный путь. Поставьте два пути вплотную, "
                "чтобы получить непрерывную нитку.",
        "z": 20,
        "rail": True,
        "props": [
            P_LEN,
            prop("kind", "Назначение", "select", "station", options=TRACK_KINDS),
            prop("label", "Номер пути", "text", ""),
            prop("labelPos", "Подпись", "select", "above",
                 options=sel([("above", "Сверху"), ("below", "Снизу")], "above")),
            prop("dashed", "Штриховая линия", "bool", False),
        ],
    },
    {
        "type": "switch",
        "label": "Стрелочный перевод",
        "short": "Стрелка",
        "group": "Путевое развитие",
        "hint": "Точка (остряки) — в узле привязки, прямой и отклонённый пути — "
                "в сторону «руки» стрелки.",
        "z": 22,
        "rail": True,
        "props": [
            prop("number", "Номер стрелки", "text", ""),
            prop("hand", "Направление", "select", "right",
                 options=sel([("right", "Вправо →"), ("left", "Влево ←")], "right")),
            prop("branch", "Отклонение", "select", "down",
                 options=sel([("down", "Вниз ↓"), ("up", "Вверх ↑")], "down")),
            prop("pos", "Положение на схеме", "select", "plus",
                 options=sel([("plus", "Плюсовое (по прямому)"),
                              ("minus", "Минусовое (по отклонению)")], "plus")),
            prop("len", "Длина перевода, клеток", "number", 3, min=2, max=16, step=1),
            P_RISE,
            prop("mark", "Марка крестовины", "select", "1/9",
                 options=sel([("1/6", "1/6"), ("1/9", "1/9"), ("1/11", "1/11"),
                              ("1/18", "1/18"), ("1/22", "1/22")], "1/9")),
            prop("kind", "Тип перевода", "select", "ordinary",
                 options=sel([("ordinary", "Обыкновенный"),
                              ("symmetric", "Симметричный"),
                              ("cross", "Перекрёстный")], "ordinary")),
            prop("labelPos", "Номер стрелки", "select", "above",
                 options=sel([("above", "Сверху"), ("below", "Снизу")], "above")),
            prop("servoPin", "Пин сервопривода (Arduino)", "number", 0,
                 min=0, max=19, step=1,
                 hint="0 — взять следующий свободный пин из пула генератора"),
            prop("swPin", "Пин переключателя (Arduino)", "number", 0,
                 min=0, max=19, step=1,
                 hint="0 — общий переключатель SW_PIN (режим toggle)"),
            prop("pair", "Спаренная стрелка (группа)", "text", "",
                 hint="Стрелки с одинаковым непустым значением переключаются "
                      "одним общим переключателем"),
            prop("strAngle", "Угол \"+\", градусов", "number", 50, min=0, max=180, step=1),
            prop("trnAngle", "Угол \"-\", градусов", "number", 150, min=0, max=180, step=1),
        ],
    },
    {
        "type": "crossing",
        "label": "Глухое пересечение",
        "short": "Крестовина",
        "group": "Путевое развитие",
        "hint": "Пересечение двух путей без перевода (ромб).",
        "z": 21,
        "rail": True,
        "props": [
            P_LEN,
            P_RISE,
            prop("number", "Номер", "text", ""),
            prop("dir", "Наклон", "select", "down",
                 options=sel([("down", "Сверху слева — вниз вправо"),
                              ("up", "Снизу слева — вверх вправо")], "down")),
        ],
    },
    {
        "type": "bumper",
        "label": "Упор (тупиковый брус)",
        "short": "Упор",
        "group": "Путевое развитие",
        "hint": "Ставится в конце тупикового пути.",
        "z": 23,
        "rail": True,
        "props": [
            prop("dir", "Путь подходит", "select", "right",
                 options=sel([("right", "Справа →"), ("left", "Слева ←")], "right")),
            prop("label", "Подпись", "text", ""),
        ],
    },
    {
        "type": "signal",
        "label": "Светофор",
        "short": "Светофор",
        "group": "Сигнализация и габариты",
        "hint": "Мачтовый или карликовый светофор с литером (Н, Ч, Н1, М2…). "
                "«Разрешает движение» — направление, в котором светофор открывает "
                "маршрут: по нему строятся маршруты.",
        "z": 40,
        "attach": True,
        "props": [
            prop("label", "Литер", "text", "Н"),
            prop("purpose", "Назначение", "select", "выходной",
                 options=SIGNAL_PURPOSES),
            prop("kind", "Тип", "select", "mast",
                 options=sel([("mast", "Мачтовый"), ("dwarf", "Карликовый")], "mast")),
            prop("face", "Разрешает движение", "select", "left",
                 options=sel([("left", "Влево ← (нечётное)"),
                              ("right", "Вправо → (чётное)")], "left")),
            prop("track", "Путь (пусто — по геометрии)", "text", ""),
            prop("aspect", "Показание", "select", "green", options=SIGNAL_ASPECTS),
            prop("side", "Мачта", "select", "up",
                 options=sel([("up", "Вверх от пути"), ("down", "Вниз от пути")], "up")),
            prop("lunar", "Лунно-белый огонь", "bool", False),
            prop("labelSide", "Литер", "select", "left",
                 options=sel([("left", "Слева"), ("right", "Справа")], "left")),
            prop("blink", "Мигание (LayoutSigns)", "bool", False),
        ],
    },
    {
        "type": "limitpost",
        "label": "Предельный столбик",
        "short": "Предельный столбик",
        "group": "Сигнализация и габариты",
        "hint": "Отмечает место, где сходятся два смежных пути.",
        "z": 38,
        "attach": True,
        "props": [
            prop("label", "Подпись", "text", ""),
            prop("side", "Сторона", "select", "up",
                 options=sel([("up", "Вверх от пути"), ("down", "Вниз от пути")], "up")),
        ],
    },
    {
        "type": "insulation",
        "label": "Изолирующий стык",
        "short": "Изостык",
        "group": "Сигнализация и габариты",
        "hint": "Разделяет рельсовые цепи.",
        "z": 36,
        "attach": True,
        "props": [
            prop("label", "Подпись", "text", ""),
        ],
    },
    {
        "type": "platform",
        "label": "Платформа",
        "short": "Платформа",
        "group": "Сооружения",
        "hint": "Пассажирская или грузовая платформа у пути.",
        "z": 10,
        "props": [
            prop("label", "Название", "text", "Платформа"),
            prop("w", "Длина, клеток", "number", 10, min=2, max=120, step=1),
            prop("h", "Ширина, клеток", "number", 0.8, min=0.2, max=4, step=0.1),
            prop("kind", "Тип", "select", "passenger",
                 options=sel([("passenger", "Пассажирская"),
                              ("freight", "Грузовая"),
                              ("cargo", "Грузовой фронт")], "passenger")),
        ],
    },
    {
        "type": "boundary",
        "label": "Граница станции",
        "short": "Граница",
        "group": "Сооружения",
        "hint": "Штриховая линия, отделяющая станцию от перегона.",
        "z": 12,
        "props": [
            prop("label", "Подпись", "text", "Граница станции"),
            prop("h", "Высота, клеток", "number", 6, min=1, max=30, step=1),
        ],
    },
    {
        "type": "arrow",
        "label": "Направление движения",
        "short": "Стрелка",
        "group": "Оформление",
        "hint": "Стрелка «на Москву», «на сортировку» и т. п.",
        "z": 14,
        "props": [
            prop("label", "Подпись", "text", "На Москву"),
            prop("len", "Длина, клеток", "number", 6, min=2, max=60, step=1),
            prop("dir", "Направление", "select", "right",
                 options=sel([("right", "Вправо →"), ("left", "Влево ←")], "right")),
            prop("labelPos", "Подпись", "select", "above",
                 options=sel([("above", "Сверху"), ("below", "Снизу")], "above")),
        ],
    },
    {
        "type": "text",
        "label": "Надпись",
        "short": "Текст",
        "group": "Оформление",
        "hint": "Название станции, примечания, номера путей.",
        "z": 60,
        "props": [
            prop("text", "Текст", "textarea", "Станция"),
            prop("size", "Размер, px", "number", 14, min=6, max=72, step=1),
            prop("color", "Цвет", "color", "#10202e"),
            prop("bold", "Полужирный", "bool", False),
            prop("align", "Выравнивание", "select", "center",
                 options=sel([("left", "По левому краю"),
                              ("center", "По центру"),
                              ("right", "По правому краю")], "center")),
        ],
    },
]

ELEMENT_BY_TYPE = {t["type"]: t for t in ELEMENT_TYPES}

#: Группы палитры в порядке вывода
GROUPS = [
    "Путевое развитие",
    "Сигнализация и габариты",
    "Сооружения",
    "Оформление",
]


def defaults_for(type_name):
    """Словарь свойств по умолчанию для типа элемента."""
    return {p["key"]: p["default"] for p in ELEMENT_BY_TYPE[type_name]["props"]}


# --------------------------------------------------------------------------
# Поля самой схемы (карточка станции)
# --------------------------------------------------------------------------

SCHEME_FIELDS = [
    prop("title", "Название схемы", "text", "Путевая схема станции"),
    prop("station", "Станция", "text", ""),
    prop("code", "Код ЕСР", "text", "", hint="Единая сетевая разметка, 6 знаков"),
    prop("scale", "Масштаб, м в клетке", "number", 5.0, min=0.1, max=100, step=0.1),
    prop("author", "Составил", "text", ""),
    prop("notes", "Примечания", "textarea", ""),
]

SCHEME_DEFAULTS = {p["key"]: p["default"] for p in SCHEME_FIELDS}


# --------------------------------------------------------------------------
# Поля маршрута (логическая модель)
# --------------------------------------------------------------------------

ROUTE_FIELDS = [
    prop("number", "Номер маршрута", "text", ""),
    prop("name", "Название", "text", ""),
    prop("kind", "Категория", "select", "train", options=ROUTE_KINDS),
    prop("type", "Вид маршрута", "select", "receive", options=ROUTE_TYPES),
    prop("direction", "Направление", "select", "odd", options=ROUTE_DIRECTIONS),
    prop("aspect", "Показание светофора", "select", "green", options=SIGNAL_ASPECTS),
    prop("fromTrack", "Путь отправления", "text", ""),
    prop("toTrack", "Путь приёма", "text", ""),
    prop("note", "Примечание", "text", ""),
]

ROUTE_DEFAULTS = {p["key"]: p["default"] for p in ROUTE_FIELDS}


def catalog():
    """Полный каталог для передачи на фронтенд."""
    return {
        "grid": GRID,
        "groups": GROUPS,
        "types": ELEMENT_TYPES,
        "schemeFields": SCHEME_FIELDS,
        "schemeDefaults": SCHEME_DEFAULTS,
        "routeFields": ROUTE_FIELDS,
        "routeDefaults": ROUTE_DEFAULTS,
        "routeKinds": {o["value"]: o["label"] for o in ROUTE_KINDS},
        "routeTypes": {o["value"]: o["label"] for o in ROUTE_TYPES},
        "signalPurposes": {o["value"]: o["label"] for o in SIGNAL_PURPOSES},
        "trackKinds": {o["value"]: o["label"] for o in TRACK_KINDS},
        "aspects": {o["value"]: o["label"] for o in SIGNAL_ASPECTS},
    }
