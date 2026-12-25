# Инструкции для агента: сигнализация по ИСИ РЖД

## Источник норм
- ИСИ — «Инструкция по сигнализации на железнодорожном транспорте Российской
  Федерации», приложение № 1 к Правилам технической эксплуатации железных
  дорог РФ, утв. приказом Минтранса России от 23.06.2022 № 250.
- Ключевые пункты: п. 6 — типы светофоров по назначению (13); п. 7 —
  конструкция и нормально негорящий режим; п. 8 — установка с правой стороны
  или над осью пути; п. 10 — нормальные показания; п. 14 — значения сигналов
  (закрыт — красный или синий огонь; открыт — зелёный, жёлтый, лунно-белый
  огонь или их сочетание); п. 18 — пригласительный сигнал (один лунно-белый
  мигающий огонь на входных, маршрутных и выходных, кроме групповых);
  п. 19–39 — показания светофоров по назначению.
- Нормы не выдумывать: при расхождении кода с ИСИ приоритет у ИСИ; если
  первоисточник недоступен, прямо сказать, что не проверено.

## Где модель в коде
Единый источник истины — `railway/catalog.py`:
- `SIGNAL_ASPECTS` — 12 показаний, `SIGNAL_PURPOSES` — 13 назначений;
- `LAMP_ROLES = ("red", "yellow", "green", "lunar", "yellow2", "blue")`;
- `ASPECT_LAMPS` — показание → (горящие роли, мигающая роль или `None`);
- `SHUNT_PURPOSES = ("маневровый", "горочный")`, `LEGACY_PURPOSES`;
- функции `signal_lamp_kinds(el)`, `signal_aspect_lamps(el)`,
  `signal_closed_lamps(el)`.

Зеркала (обязаны совпадать с эталоном):
- Rust: `rust/src/catalog.rs` (`signal_lamp_kinds`, `signal_aspect_lamps`,
  `signal_closed_lamps`, `aspect_lamps`, `legacy_purpose`);
  `rust/data/catalog.json` — дамп `railway.catalog.catalog()` (встраивается
  через `include_str!`).
- JS: `static/js/geometry.js` (`Rail.signalLampKinds`,
  `Rail.signalAspectLamps`, `Rail.signalMetrics`), `static/js/render.js`
  (`drawSignal`), `static/js/tables.js` (`ASPECT_LABELS`, `PURPOSE_LABELS`).

Потребители модели (менять согласованно):
- Python: `railway/geometry.py` (`signal_metrics`), `render_svg.py`,
  `model.py` (`_migrate_signal`), `arduino_gen.py` (LayoutSigns,
  `closedAspect`, `SV{n}_SW_PIN`, переключатели `toggle_signal_N`),
  `simuledu_tz.py` (`lampRoles`, `lampCount`, `activeLamps`), `reports.py`,
  `routes.py`.
- Rust: `geometry.rs`, `render_svg.rs`, `model.rs`, `arduino_gen.rs`,
  `simuledu_tz.rs`, `reports.rs`, `routes.rs`.

## Канон модели
- Порядок ролей = порядок огней LayoutSigns (`linz`): red, yellow, green,
  lunar, yellow2 (верхний жёлтый), blue.
- Маневровые и горочные — только `lunar` и `blue`. Остальные — `red`,
  `yellow`, `green`; флаг `lunar` добавляет `lunar`, показания «два жёлтых»
  и «синий» — `yellow2` и `blue`.
- Фолбэки: `lunar` без лунной линзы горит на `green`; `yellow2` без второй
  жёлтой — на `yellow`.
- Закрытое (запрещающее) показание: маневровые/горочные — `blue`, остальные —
  `red`; `off` — без огней.
- `blink` — устаревший флаг совместимости: мигает первый активный огонь.
- Пригласительный сигнал — показание `lunar_blink` (лунно-белый мигающий),
  а не тип светофора. Старое `purpose: "пригласительный"` мигрирует в
  `входной` + `lunar_blink` (`_migrate_signal` / `LEGACY_PURPOSES`).
- Высота головки: `head_h = max(базовая, round(lens * 2.6 * count, 3))` —
  одинаково в Python, Rust и JS. Мигание в SVG — `animate` с
  `values="1;0.15;1"`, `dur="1s"`.
- Показания: green, yellow_blink, yellow, two_yellow_blink, two_yellow, red,
  lunar, lunar_blink, blue, green_blink, green_yellow, off.

## Как менять
1. Сначала `railway/catalog.py`, затем зеркала: `rust/src/catalog.rs`,
   `rust/data/catalog.json` (проверить равенство `railway.catalog.catalog()`),
   `static/js/geometry.js`.
2. Обновить потребителей модели в Python и Rust, подписи в `static/js/tables.js`.
3. Обновить README (назначения и «Светофоры и LayoutSigns»).
4. Тесты не ослаблять: ожидания осмысленно обновлять под новую модель
   (демо — 30 огней и 5 переключателей; мини-станция toggle — 4 переключателя;
   per-arrow — 4).
5. К новой норме в комментарии — ссылка на пункт ИСИ.
6. Не менять только одну из реализаций (Python/Rust/JS) — это рассинхрон.

## Проверки
- Python: `.\.venv\Scripts\python.exe -m unittest discover -s tests -t .` — 114 тестов.
- Rust: `cargo test --manifest-path rust/Cargo.toml` — 9 core + 5 smoke, без предупреждений.
- JS: `node --check static/js/geometry.js`, `render.js`, `tables.js`.
- Паритет: `rust/tests/parity.py`, `rust/tests/parity_demo.py` (Python↔Rust);
  JS↔Python сверять на показаниях и `signal_metrics`.
