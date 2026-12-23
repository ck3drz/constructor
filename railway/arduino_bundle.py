"""Сборка готового ZIP-комплекта Arduino: скетч станции + библиотеки.

Архив содержит:
  * ``README.txt`` — краткую инструкцию по установке библиотек и прошивке;
  * ``station/station.ino`` — сгенерированный скетч станции;
  * ``station/stationLib.h/.cpp`` — библиотеку двигателей стрелок рядом со скетчем;
  * ``libraries/<Lib>/...`` — комплект библиотек stationLib, LayoutSigns,
    Adafruit_PCF8574 и Adafruit_BusIO для установки в Arduino IDE.

Модуль не зависит от Flask и БД: вход — словарь схемы, выход — байты ZIP.
"""

from __future__ import annotations

import io
import zipfile
from pathlib import Path

from . import arduino_gen
from .model import normalize_scheme

LIBS_DIR = Path(__file__).resolve().parent / "arduino_libs"

#: Библиотеки, которые кладутся в ZIP комплекта
LIBRARY_NAMES = (
    "stationLib",
    "LayoutSigns",
    "Adafruit_PCF8574",
    "Adafruit_BusIO",
)

#: Транслитерация для ASCII-имени файла архива
_TRANSLIT = {
    "а": "a", "б": "b", "в": "v", "г": "g", "д": "d", "е": "e", "ё": "e",
    "ж": "zh", "з": "z", "и": "i", "й": "y", "к": "k", "л": "l", "м": "m",
    "н": "n", "о": "o", "п": "p", "р": "r", "с": "s", "т": "t", "у": "u",
    "ф": "f", "х": "h", "ц": "c", "ч": "ch", "ш": "sh", "щ": "sch", "ъ": "",
    "ы": "y", "ь": "", "э": "e", "ю": "yu", "я": "ya",
}


def _slug(text):
    out = []
    for ch in str(text or "").lower():
        if ch in _TRANSLIT:
            out.append(_TRANSLIT[ch])
        elif ch.isascii() and (ch.isalnum() or ch in "-_"):
            out.append(ch)
        elif ch in " .()":
            out.append("-")
        else:
            out.append("-")
    result = "".join(out).strip("-")
    while "--" in result:
        result = result.replace("--", "-")
    return (result[:48].strip("-") or "station")


def _readme(scheme, root):
    meta = scheme.get("meta", {})
    title = meta.get("title") or "Станция"
    station = meta.get("station") or "—"
    return (
        "Arduino-проект станции\n"
        "======================\n\n"
        f"Схема: {title}\n"
        f"Станция: {station}\n\n"
        "СОСТАВ АРХИВА\n"
        "  station/station.ino       — сгенерированный скетч станции (открыть в Arduino IDE)\n"
        "  station/stationLib.h/.cpp — библиотека управления стрелками (уже рядом со скетчем)\n"
        "  libraries/                — библиотеки для установки в Arduino IDE:\n"
        "      stationLib, LayoutSigns, Adafruit_PCF8574, Adafruit_BusIO\n\n"
        "УСТАНОВКА БИБЛИОТЕК\n"
        "  1. Скопируйте папки из libraries/ в папку libraries Arduino IDE\n"
        "     (например: Документы\\Arduino\\libraries\\) или установите их через\n"
        "     Sketch -> Include Library -> Add .ZIP Library (по очереди каждую).\n"
        "  2. Откройте station/station.ino в Arduino IDE.\n"
        "  3. При необходимости подключите board и порт, соберите и прошейте.\n\n"
        "ПЕРВАЯ ПРОШИВКА\n"
        "  Перед первой прошивкой задайте в скетче KEY = INIT_KEY (350), чтобы\n"
        "  записать параметры стрелок arrs[] в EEPROM, затем верните KEY = 340.\n"
        "  Углы сервоприводов и пины можно изменить в свойствах стрелок схемы\n"
        "  либо прямо в скетче.\n\n"
        "ПРИМЕЧАНИЕ\n"
        "  Скетч собран под stationLib.h/.cpp из ArduinoStationBase\n"
        "  (методы begin(), updateAngles(), stop()). Для светофоров используется\n"
        "  LayoutSigns (Svetofor); при наличии PCF8574 подключаются Adafruit_PCF8574\n"
        "  и Adafruit_BusIO. Библиотека Wire входит в состав Arduino IDE.\n"
    )


def build_bundle(scheme, sw_mode="toggle", sw_pin=None, signal_mode="auto"):
    """Возвращает ``{"bytes", "filename", "root", "files"}`` готового ZIP."""
    scheme = normalize_scheme(scheme)
    code = arduino_gen.build_sketch(
        scheme, sw_mode=sw_mode, sw_pin=sw_pin, signal_mode=signal_mode)
    title = scheme["meta"].get("title") or "station"
    slug = _slug(title)
    root = slug + "-arduino"
    files = []

    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as archive:
        def add_text(name, data):
            archive.writestr(name, data)
            files.append(name)

        def add_file(path, name):
            archive.write(path, name)
            files.append(name)

        add_text(root + "/README.txt", _readme(scheme, root))
        add_text(root + "/station/station.ino", code)
        for fname in ("stationLib.h", "stationLib.cpp"):
            src = LIBS_DIR / "stationLib" / fname
            if not src.exists():
                raise FileNotFoundError(
                    "В railway/arduino_libs/stationLib отсутствует %s" % fname)
            add_file(src, root + "/station/" + fname)
        for library in LIBRARY_NAMES:
            lib_dir = LIBS_DIR / library
            if not lib_dir.exists():
                raise FileNotFoundError(
                    "В railway/arduino_libs отсутствует библиотека %s" % library)
            for path in sorted(lib_dir.iterdir()):
                if path.is_file():
                    add_file(path, root + "/libraries/" + library + "/" + path.name)

    return {
        "bytes": buf.getvalue(),
        "filename": slug + "-arduino.zip",
        "root": root,
        "files": files,
        "sketch": code,
    }
