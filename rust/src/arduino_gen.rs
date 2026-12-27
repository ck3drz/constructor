//! Генератор Arduino-скетча станции по JSON путевой схемы.
//!
//! Перенос `railway/arduino_gen.py`: формат скетча повторяет прошивку
//! `stationProgrammer/ArduinoStationBase` (константы `ARR_COUNT`/`KEY`/`INIT_KEY`,
//! структура `arrowInf`, массивы `arrs[]` и объекты `arrow`).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Value};

use crate::catalog::{self, SHUNT_PURPOSES};
use crate::model::normalize_scheme;

/// Максимальный номер пина платы (Arduino Nano/Uno: D2..D13 + A0..A5)
pub const MAX_PIN: i32 = 19;

/// Пины, которые нельзя занимать сервоприводами и переключателями
pub const RESERVED_PINS: [i32; 3] = [0, 1, 13];

/// Пины сервоприводов по умолчанию (порядок = порядок стрелок в скетче)
pub const DEFAULT_SERVO_PINS: [i32; 16] =
    [9, 10, 11, 12, 2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19];

/// Пин общего переключателя
pub const DEFAULT_SW_PIN: i32 = 5;

/// Пул пинов для индивидуальных переключателей (режим per-arrow)
pub const DEFAULT_SWITCH_PINS: [i32; 12] = [5, 6, 7, 8, 11, 12, 14, 15, 16, 17, 18, 19];

/// Углы сервопривода по умолчанию: "+" — по прямому, "−" — по отклонению
pub const DEFAULT_STR_POS: i32 = 50;
pub const DEFAULT_TRN_POS: i32 = 150;

/// Максимум стрелок, которые перебирает программатор
/// (соответствует `#define MAX_ARROWS` в `Programmer.ino` проекта stationProgrammer)
pub const MAX_ARROWS: usize = 64;

/// Размер структуры arrowInf (4 байта) — шаг адресов EEPROM
pub const EEPROM_STRIDE: i64 = 4;

/// Сообщение перехода в режим программирования
pub const ST_MSG: &str = "DEBUG";

/// Библиотека LayoutSigns (Svetofor) хранит не более 6 огней на светофор
pub const MAX_SIGNAL_LAMPS: usize = 6;

/// Роли огней (линз) светофора по ИСИ РЖД — порядок соответствует
/// нумерации огней LayoutSigns: 0 — красный, 1 — жёлтый, 2 — зелёный,
/// 3 — лунно-белый, 4 — второй (верхний) жёлтый, 5 — синий.
/// Состав линз конкретного светофора и индексы огней для показания
/// вычисляют функции каталога signal_lamp_kinds / signal_aspect_lamps.
pub const LAMP_ROLES: [&str; 6] = ["red", "yellow", "green", "lunar", "yellow2", "blue"];

/// Пул цифровых пинов для огней светофоров
pub const DEFAULT_SIGNAL_PINS: [i32; 17] =
    [2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19, 5, 9, 10, 11, 12];

/// I2C-пины Arduino Nano/Uno (A4/A5), нужные для модулей PCF8574
pub const I2C_PINS: [i32; 2] = [18, 19];

/// Диапазон стандартных I2C-адресов PCF8574 (A0..A2)
pub const PCF_BASE_ADDRESS: i64 = 0x20;
pub const MAX_PCF_MODULES: i64 = 8;

/// Кодировка канала PCA9685 в поле pin: 64 + номер канала (0..63)
pub const PCA_PIN_BASE: i32 = 64;
/// Максимум каналов PCA9685 (4 модуля по 16 каналов, адреса 0x40..0x43)
pub const MAX_PCA_CHANNELS: usize = 64;
pub const MAX_PCA_MODULES: usize = 4;
pub const PCA_BASE_ADDRESS: i64 = 0x40;
/// Максимум плат в многоплатном режиме
pub const MAX_BOARDS: usize = 8;

/// Профиль платы Arduino: допустимые пины, пулы и I2C
pub struct BoardProfile {
    pub id: &'static str,
    pub label: &'static str,
    pub max_pin: i32,
    pub reserved: &'static [i32],
    pub servo_pins: &'static [i32],
    pub switch_pins: &'static [i32],
    pub signal_pins: &'static [i32],
    pub i2c: [i32; 2],
}

pub const MEGA_SERVO_PINS: [i32; 48] = [
    9, 10, 11, 12, 2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19,
    22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37,
    38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53,
];
pub const MEGA_SWITCH_PINS: [i32; 44] = [
    5, 6, 7, 8, 11, 12, 14, 15, 16, 17, 18, 19,
    22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37,
    38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53,
];
pub const MEGA_SIGNAL_PINS: [i32; 49] = [
    2, 3, 4, 6, 7, 8, 14, 15, 16, 17, 18, 19, 5, 9, 10, 11, 12,
    22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37,
    38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53,
];

/// Выбирает плату: `auto` — Uno, если скетч помещается в ОЗУ, иначе Mega.
pub fn resolve_board(board: &str, scheme: &Value) -> Result<String, String> {
    if board == "auto" {
        let switches = collect_switches(scheme).len();
        let signals = collect_signals(scheme).len();
        let ram = 400 + switches * 33 + signals * 80;
        return Ok(if ram > 1600 {
            "mega".to_string()
        } else {
            "uno".to_string()
        });
    }
    board_profile(board)?;
    Ok(board.to_string())
}

/// Профиль платы по идентификатору: `uno` (Nano/Uno) или `mega` (Mega 2560).
pub fn board_profile(name: &str) -> Result<BoardProfile, String> {
    match name {
        "uno" => Ok(BoardProfile {
            id: "uno",
            label: "Arduino Nano/Uno",
            max_pin: MAX_PIN,
            reserved: &RESERVED_PINS,
            servo_pins: &DEFAULT_SERVO_PINS,
            switch_pins: &DEFAULT_SWITCH_PINS,
            signal_pins: &DEFAULT_SIGNAL_PINS,
            i2c: I2C_PINS,
        }),
        "mega" => Ok(BoardProfile {
            id: "mega",
            label: "Arduino Mega 2560",
            max_pin: 53,
            reserved: &RESERVED_PINS,
            servo_pins: &MEGA_SERVO_PINS,
            switch_pins: &MEGA_SWITCH_PINS,
            signal_pins: &MEGA_SIGNAL_PINS,
            i2c: [20, 21],
        }),
        other => Err(format!("Неизвестная плата: {}", other)),
    }
}

/// Python-подобная истинность значения JSON.
pub fn py_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|v| v != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Python-подобное `str(value)` для значений JSON.
pub fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// Значение поля как Python `str(x.get(key, default))`.
pub fn field_py_str(value: &Value, key: &str, default: &str) -> String {
    match value.get(key) {
        Some(v) => py_str(v),
        None => default.to_string(),
    }
}

/// Значение поля как Python `str(x.get(key, default) or "")`, обрезанное пробелами.
pub fn field_stripped(value: &Value, key: &str, default: &str) -> String {
    match value.get(key) {
        Some(v) if py_truthy(Some(v)) => py_str(v).trim().to_string(),
        _ => default.trim().to_string(),
    }
}

fn clamp_angle(value: Option<&Value>, default: i32) -> i32 {
    let parsed = match value {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    };
    match parsed {
        Some(v) => (v.round() as i32).clamp(0, 180),
        None => default,
    }
}

fn pin_number(value: Option<&Value>) -> i32 {
    match value {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|v| v as i64))
            .map(|v| v as i32)
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i32>().unwrap_or(0),
        Some(Value::Bool(b)) => {
            if *b {
                1
            } else {
                0
            }
        }
        _ => 0,
    }
}

fn validate_pin(profile: &BoardProfile, pin: i32, label: &str) -> Result<i32, String> {
    if profile.reserved.contains(&pin) {
        return Err(format!(
            "Пин {} ({}) зарезервирован: занят Serial или встроенным светодиодом",
            pin, label
        ));
    }
    if !(2..=profile.max_pin).contains(&pin) {
        return Err(format!(
            "Пин {} ({}) вне допустимого диапазона 2..{}",
            pin, label, profile.max_pin
        ));
    }
    Ok(pin)
}

fn signal_sort_key(signal: &Value) -> (String, String, String) {
    let label = match signal.get("label") {
        Some(v) if py_truthy(Some(v)) => py_str(v).trim().to_string(),
        _ => String::new(),
    };
    let id = field_py_str(signal, "id", "");
    (label.to_uppercase(), label, id)
}

/// Светофоры схемы в стабильном порядке (по литеру).
pub fn collect_signals(scheme: &Value) -> Vec<Value> {
    let mut signals: Vec<Value> = scheme
        .get("elements")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|el| {
                    el.is_object() && el.get("type").and_then(Value::as_str) == Some("signal")
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    signals.sort_by(|a, b| signal_sort_key(a).cmp(&signal_sort_key(b)));
    signals
}

/// Ключ сортировки стрелок: числовой номер, затем исходный порядок.
pub fn switch_number_key(switch: &Value) -> (u8, i64, String) {
    let raw = field_py_str(switch, "number", "").trim().to_string();
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        return (0, digits.parse::<i64>().unwrap_or(0), raw);
    }
    (1, 0, raw)
}

/// Стрелки схемы в порядке номера (пустые номера — последними).
pub fn collect_switches(scheme: &Value) -> Vec<Value> {
    let mut switches: Vec<Value> = scheme
        .get("elements")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|el| {
                    el.is_object() && el.get("type").and_then(Value::as_str) == Some("switch")
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    switches.sort_by(|a, b| switch_number_key(a).cmp(&switch_number_key(b)));
    switches
}

fn signal_lamp_count(signal: &Value) -> i64 {
    catalog::signal_lamp_kinds(signal).len() as i64
}

/// План светофоров для LayoutSigns (Svetofor): пины огней и аспект.
///
/// `used_pins` — множество пинов, уже занятых стрелками.
/// `signal_mode`: `auto` / `arduino` / `pcf` / `off`.
pub fn plan_signals(
    scheme: &Value,
    used_pins: &HashSet<i32>,
    signal_mode: &str,
    board: &str,
    i2c_reserved: bool,
) -> Result<Value, String> {
    if !matches!(signal_mode, "auto" | "arduino" | "pcf" | "off") {
        return Err(format!("Неизвестный режим светофоров: {}", signal_mode));
    }
    let profile = board_profile(board)?;
    let signals = collect_signals(scheme);
    if signals.is_empty() || signal_mode == "off" {
        return Ok(json!({"signals": [], "pcfModules": [], "warnings": []}));
    }

    let mut specs: Vec<Value> = Vec::new();
    for (index, signal) in signals.iter().enumerate() {
        let label_raw = field_stripped(signal, "label", "");
        let label = if label_raw.is_empty() {
            format!("S{}", index + 1)
        } else {
            label_raw
        };
        let lamp_count = signal_lamp_count(signal);
        let aspect_val = signal
            .get("aspect")
            .cloned()
            .unwrap_or_else(|| Value::String("green".to_string()));
        let aspect = if py_truthy(Some(&aspect_val)) {
            py_str(&aspect_val)
        } else {
            "green".to_string()
        };
        let (active, blink_lamp) = catalog::signal_aspect_lamps(signal);
        let active: Vec<i64> = active.into_iter().map(|i| i as i64).collect();
        let blink_lamp: Option<i64> = blink_lamp.map(|i| i as i64);
        // Закрытое состояние по ИСИ: погашенный остаётся погашенным,
        // маневровые/горочные показывают синий огонь, остальные — красный.
        let purpose = match signal.get("purpose") {
            Some(v) if py_truthy(Some(v)) => py_str(v),
            _ => String::new(),
        };
        let closed_aspect = if aspect == "off" {
            "off"
        } else if SHUNT_PURPOSES.contains(&purpose.as_str()) {
            "blue"
        } else {
            "red"
        };
        let closed_lamps: Vec<i64> = catalog::signal_closed_lamps(signal)
            .into_iter()
            .map(|i| i as i64)
            .collect();
        specs.push(json!({
            "index": index,
            "id": field_py_str(signal, "id", ""),
            "label": label,
            "aspect": aspect,
            "lampCount": lamp_count,
            "activeLamps": active,
            "blinkLamp": blink_lamp,
            "closedAspect": closed_aspect,
            "closedLamps": closed_lamps,
        }));
    }

    let total: i64 = specs
        .iter()
        .map(|s| s.get("lampCount").and_then(Value::as_i64).unwrap_or(0))
        .sum();
    let free: Vec<i32> = profile
        .signal_pins
        .iter()
        .copied()
        .filter(|p| {
            !used_pins.contains(p)
                && !profile.reserved.contains(p)
                && !(i2c_reserved && profile.i2c.contains(p))
        })
        .collect();
    let use_pcf = signal_mode == "pcf"
        || (signal_mode != "arduino" && total as usize > free.len());
    if signal_mode == "arduino" && total as usize > free.len() {
        return Err(format!(
            "Не хватило свободных пинов Arduino для огней светофоров: нужно {}, свободно {}; используйте PCF8574 или режим signal_mode=auto",
            total,
            free.len()
        ));
    }

    let mut pcf_modules: Vec<Value> = Vec::new();
    let mut result: Vec<Value> = Vec::new();
    if use_pcf {
        if used_pins.iter().any(|p| profile.i2c.contains(p)) {
            return Err(format!(
                "Для PCF8574 нужны свободные I2C-пины платы ({},{}), но они заняты стрелками/переключателями",
                profile.i2c[0], profile.i2c[1]
            ));
        }
        let modules_needed = (total + 7) / 8;
        if modules_needed > MAX_PCF_MODULES {
            return Err(format!(
                "Для {} огней светофоров не хватает адресов PCF8574 (максимум {} модулей по 8 выводов)",
                total, MAX_PCF_MODULES
            ));
        }
        pcf_modules = (0..modules_needed)
            .map(|i| json!({"index": i, "address": PCF_BASE_ADDRESS + i}))
            .collect();
        let mut slot: i64 = 0;
        for spec in &specs {
            let lamp_count = spec.get("lampCount").and_then(Value::as_i64).unwrap_or(0);
            let label = spec.get("label").and_then(Value::as_str).unwrap_or("");
            let mut lamps = Vec::new();
            for lamp in 0..lamp_count {
                let module = slot / 8;
                let pin = slot % 8;
                slot += 1;
                lamps.push(json!({
                    "lamp": lamp,
                    "mode": "pcf",
                    "pin": pin,
                    "module": module,
                    "address": PCF_BASE_ADDRESS + module,
                }));
            }
            let _ = label;
            let mut obj = spec.as_object().cloned().unwrap_or_default();
            obj.insert("pcf".into(), Value::Bool(true));
            obj.insert("lamps".into(), Value::Array(lamps));
            result.push(Value::Object(obj));
        }
    } else {
        let mut cursor: usize = 0;
        for spec in &specs {
            let lamp_count = spec.get("lampCount").and_then(Value::as_i64).unwrap_or(0);
            let label = spec
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut lamps = Vec::new();
            for lamp in 0..lamp_count {
                let pin = free[cursor];
                cursor += 1;
                validate_pin(&profile, pin, &format!("огонь {} светофора {}", lamp, label))?;
                lamps.push(json!({
                    "lamp": lamp,
                    "mode": "arduino",
                    "pin": pin,
                    "module": null,
                    "address": null,
                }));
            }
            let mut obj = spec.as_object().cloned().unwrap_or_default();
            obj.insert("pcf".into(), Value::Bool(false));
            obj.insert("lamps".into(), Value::Array(lamps));
            result.push(Value::Object(obj));
        }
    }
    Ok(json!({
        "signals": result,
        "pcfModules": pcf_modules,
        "warnings": [],
    }))
}
fn disp_number(numbers: &[String], index: usize) -> String {
    if numbers[index].is_empty() {
        (index + 1).to_string()
    } else {
        numbers[index].clone()
    }
}

/// Направления сигналов устройств на выводах Arduino
const SIGNAL_INPUT: &str = "INPUT";
const SIGNAL_OUTPUT: &str = "OUTPUT";
const SIGNAL_I2C: &str = "I2C";

/// Свободный пин для управляющего входа (INPUT_PULLUP).
///
/// Сначала перебирается пул переключателей, затем все допустимые пины
/// Arduino. Возвращает `None`, если свободных пинов нет — вызывающий
/// код добавляет предупреждение вместо ошибки.
fn pick_control_pin(profile: &BoardProfile, used: &HashSet<i32>, allow_i2c: bool) -> Option<i32> {
    let mut candidates: Vec<i32> = profile.switch_pins.to_vec();
    for candidate in 2..=profile.max_pin {
        if !profile.switch_pins.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    for candidate in candidates {
        if profile.reserved.contains(&candidate) || used.contains(&candidate) {
            continue;
        }
        if !allow_i2c && profile.i2c.contains(&candidate) {
            continue;
        }
        return Some(candidate);
    }
    None
}

/// Переключатели/входы управления из готового плана.
///
/// Оставлено для совместимости: полный перечень стрелочных и сигнальных
/// переключателей формируется в [`plan_station`].
#[allow(dead_code)]
fn plan_toggles(plan: &Value) -> Vec<Value> {
    plan.get("toggles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Python-подобное `repr()` для строки (для сообщений об ошибках).
fn py_repr_str(text: &str) -> String {
    let escaped = text.replace('\\', "\\\\").replace('\'', "\\'");
    format!("'{}'", escaped)
}

/// Проверяет все пины плана на конфликты устройств.
///
/// Один пин не может одновременно обслуживать устройства с разными типами
/// сигнала (например, INPUT переключателя и OUTPUT светодиода/сервопривода),
/// а также несколько однотипных устройств.
fn validate_plan_pins(plan: &Value) -> Result<(), String> {
    let board = plan.get("board").and_then(Value::as_str).unwrap_or("uno");
    let profile = board_profile(board)?;
    let mut usage: BTreeMap<i32, Vec<(&'static str, String)>> = BTreeMap::new();

    let mut add = |pin: i32, direction: &'static str, device: String| {
        usage.entry(pin).or_default().push((direction, device));
    };

    for arrow in arr(plan, "arrows") {
        let number = field_py_str(arrow, "number", "");
        let number = if number.is_empty() {
            (iv(arrow, "index") + 1).to_string()
        } else {
            number
        };
        let servo_pin = iv(arrow, "servoPin") as i32;
        if servo_pin >= PCA_PIN_BASE {
            continue;
        }
        add(
            servo_pin,
            SIGNAL_OUTPUT,
            format!("сервопривод стрелки {}", number),
        );
    }
    for toggle in arr(plan, "toggles") {
        let device = match toggle.get("name") {
            Some(v) if py_truthy(Some(v)) => py_str(v),
            _ => match toggle.get("id") {
                Some(v) if py_truthy(Some(v)) => py_str(v),
                _ => "переключатель".to_string(),
            },
        };
        add(iv(toggle, "pin") as i32, SIGNAL_INPUT, device);
    }
    for signal in arr(plan, "signals") {
        let label = field_py_str(signal, "label", "?");
        for lamp in arr(signal, "lamps") {
            if sv(lamp, "mode") == "arduino" {
                add(
                    iv(lamp, "pin") as i32,
                    SIGNAL_OUTPUT,
                    format!("огонь {} светофора {}", iv(lamp, "lamp"), label),
                );
            }
        }
    }
    if !arr(plan, "pcfModules").is_empty() {
        add(profile.i2c[0], SIGNAL_I2C, "I2C SDA (PCF8574)".to_string());
        add(profile.i2c[1], SIGNAL_I2C, "I2C SCL (PCF8574)".to_string());
    }
    if !arr(plan, "pcaModules").is_empty() {
        add(profile.i2c[0], SIGNAL_I2C, "I2C SDA (PCA9685)".to_string());
        add(profile.i2c[1], SIGNAL_I2C, "I2C SCL (PCA9685)".to_string());
    }

    for (pin, items) in usage {
        validate_pin(&profile, pin, "назначение пина")?;
        if items.len() <= 1 {
            continue;
        }
        if items.iter().all(|(direction, _)| *direction == SIGNAL_I2C) {
            continue;
        }
        let has_input = items.iter().any(|(direction, _)| *direction == SIGNAL_INPUT);
        let has_output = items.iter().any(|(direction, _)| *direction == SIGNAL_OUTPUT);
        let details = items
            .iter()
            .map(|(direction, device)| format!("{} — {}", device, direction))
            .collect::<Vec<_>>()
            .join("; ");
        if has_input && has_output {
            return Err(format!(
                "Конфликт пинов: на пине {} одновременно требуются INPUT и OUTPUT: {}",
                pin, details
            ));
        }
        return Err(format!(
            "Пин {} занят несколькими устройствами: {}",
            pin, details
        ));
    }
    Ok(())
}

/// План генерации: стрелки, светофоры (LayoutSigns), пины и EEPROM.
///
/// `sw_mode`: `"toggle"` — общий переключатель, `"per-arrow"` — свой у каждой
/// стрелки. `signal_mode`: `auto` / `arduino` / `pcf` / `off`.
/// `allow_empty` разрешает план без стрелок (для ТЗ SimulEDU).
pub fn plan_station(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
    allow_empty: bool,
) -> Result<Value, String> {
    plan_station_opts(scheme, sw_mode, sw_pin, signal_mode, allow_empty, "uno", "auto")
}

/// Полный план генерации с выбором платы и режима сервоприводов.
pub fn plan_station_opts(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
    allow_empty: bool,
    board: &str,
    servo_mode: &str,
) -> Result<Value, String> {
    if !matches!(sw_mode, "toggle" | "per-arrow") {
        return Err(format!("Неизвестный режим переключателей: {}", sw_mode));
    }
    if !matches!(servo_mode, "auto" | "arduino" | "pca9685") {
        return Err(format!("Неизвестный режим сервоприводов: {}", servo_mode));
    }

    let scheme = normalize_scheme(scheme);
    let switches = collect_switches(&scheme);
    let board_resolved = if board == "auto" {
        resolve_board(board, &scheme)?
    } else {
        board_profile(board)?;
        board.to_string()
    };
    let board = board_resolved.as_str();
    let profile = board_profile(board)?;
    if switches.is_empty() && !allow_empty {
        return Err(
            "В схеме нет стрелок — Arduino-скетч станции генерировать не из чего".to_string(),
        );
    }
    if switches.len() > MAX_ARROWS {
        return Err(format!(
            "Стрелок в схеме {}, а программатор поддерживает не более {}",
            switches.len(),
            MAX_ARROWS
        ));
    }

    let mut warnings: Vec<String> = Vec::new();
    if board == "uno" {
        let sig_count = collect_signals(&scheme).len();
        let ram = 400 + switches.len() * 33 + sig_count * 80;
        if ram > 1600 {
            warnings.push(format!(
                "Оценка ОЗУ Arduino Nano/Uno: {} байт — скетч может не поместиться; выберите плату Mega или несколько плат",
                ram
            ));
        }
    }
    let numbers: Vec<String> = switches
        .iter()
        .map(|sw| field_py_str(sw, "number", "").trim().to_string())
        .collect();
    let pairs: Vec<String> = switches
        .iter()
        .map(|sw| field_stripped(sw, "pair", ""))
        .collect();
    let empty = numbers.iter().filter(|n| n.is_empty()).count();
    if empty > 0 {
        warnings.push(format!(
            "У {} стрелок не указан номер — им назначены порядковые номера",
            empty
        ));
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut duplicates: Vec<String> = Vec::new();
    for n in &numbers {
        if n.is_empty() {
            continue;
        }
        if !seen.insert(n.clone()) && !duplicates.contains(n) {
            duplicates.push(n.clone());
        }
    }
    duplicates.sort();
    if !duplicates.is_empty() {
        warnings.push(format!(
            "Повторяются номера стрелок: {}",
            duplicates.join(", ")
        ));
    }

    // Явные пины: проверяем и резервируем до автоматического распределения
    let mut used: HashSet<i32> = HashSet::new();
    let mut explicit_servo: HashMap<usize, i32> = HashMap::new();
    let mut used_pca: HashSet<i32> = HashSet::new();
    for (index, sw) in switches.iter().enumerate() {
        let servo_raw = pin_number(sw.get("servoPin"));
        if servo_raw != 0 {
            if servo_raw >= PCA_PIN_BASE {
                let channel = servo_raw - PCA_PIN_BASE;
                if servo_mode == "arduino" {
                    return Err(format!(
                        "Стрелка {}: задан канал PCA9685 ({}), но выбран режим servo_mode=arduino",
                        disp_number(&numbers, index),
                        channel
                    ));
                }
                if !(0..MAX_PCA_CHANNELS as i32).contains(&channel) {
                    return Err(format!(
                        "Канал PCA9685 {} вне диапазона 0..{}",
                        channel,
                        MAX_PCA_CHANNELS - 1
                    ));
                }
                if used_pca.contains(&servo_raw) {
                    return Err(format!(
                        "Канал PCA9685 {} занят несколькими устройствами",
                        channel
                    ));
                }
                used_pca.insert(servo_raw);
            } else {
                validate_pin(
                    &profile,
                    servo_raw,
                    &format!("сервопривод стрелки {}", disp_number(&numbers, index)),
                )?;
                if used.contains(&servo_raw) {
                    return Err(format!("Пин {} занят несколькими устройствами", servo_raw));
                }
                used.insert(servo_raw);
            }
            explicit_servo.insert(index, servo_raw);
        }
    }

    // Группы стрелок для режима per-arrow: pair объединяет стрелки под один
    // переключатель, но сервоприводы и их пины остаются отдельными.
    struct ArrowGroup {
        pair: String,
        indices: Vec<usize>,
        #[allow(dead_code)]
        explicit: Option<i32>,
        pin: Option<i32>,
    }
    let mut groups: Vec<ArrowGroup> = Vec::new();
    let mut arrow_group: HashMap<usize, usize> = HashMap::new();
    if sw_mode == "per-arrow" {
        let mut pair_map: HashMap<String, usize> = HashMap::new();
        for (index, pair) in pairs.iter().enumerate() {
            if !pair.is_empty() && pair_map.contains_key(pair) {
                let gi = pair_map[pair];
                groups[gi].indices.push(index);
                arrow_group.insert(index, gi);
                continue;
            }
            if !pair.is_empty() {
                pair_map.insert(pair.clone(), groups.len());
            }
            let gi = groups.len();
            groups.push(ArrowGroup {
                pair: pair.clone(),
                indices: vec![index],
                explicit: None,
                pin: None,
            });
            arrow_group.insert(index, gi);
        }

        for gi in 0..groups.len() {
            let indices = groups[gi].indices.clone();
            let mut explicit_pins: Vec<i32> = Vec::new();
            for &index in &indices {
                let raw = pin_number(switches[index].get("swPin"));
                if raw != 0 {
                    explicit_pins.push(raw);
                }
            }
            if explicit_pins.is_empty() {
                continue;
            }
            let mut unique: Vec<i32> = explicit_pins.clone();
            unique.sort_unstable();
            unique.dedup();
            let nums: Vec<String> = indices
                .iter()
                .map(|&i| {
                    if numbers[i].is_empty() {
                        (i + 1).to_string()
                    } else {
                        numbers[i].clone()
                    }
                })
                .collect();
            if unique.len() > 1 {
                let nums_joined = nums
                    .iter()
                    .map(|n| format!("№{}", n))
                    .collect::<Vec<_>>()
                    .join(", ");
                let unique_joined = unique
                    .iter()
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let pair = groups[gi].pair.clone();
                if !pair.is_empty() && indices.len() > 1 {
                    return Err(format!(
                        "Стрелки {} объединены в пару {}, но им заданы разные swPin: {}",
                        nums_joined,
                        py_repr_str(&pair),
                        unique_joined
                    ));
                }
                return Err(format!(
                    "Стрелки {}: заданы разные swPin: {}",
                    nums_joined, unique_joined
                ));
            }
            let pin = unique[0];
            validate_pin(&profile, pin, &format!("переключатель стрелки {}", nums[0]))?;
            if used.contains(&pin) {
                return Err(format!("Пин {} занят несколькими устройствами", pin));
            }
            used.insert(pin);
            groups[gi].explicit = Some(pin);
            groups[gi].pin = Some(pin);
        }
    } else {
        for (index, sw) in switches.iter().enumerate() {
            if pin_number(sw.get("swPin")) != 0 {
                let printed = match sw.get("swPin") {
                    Some(v) => py_str(v),
                    None => "None".to_string(),
                };
                warnings.push(format!(
                    "Стрелка {}: swPin={} игнорируется в режиме toggle",
                    disp_number(&numbers, index),
                    printed
                ));
            }
        }
    }

    let mut common_sw_pin: Option<i32> = None;
    if sw_mode == "toggle" {
        let pin = sw_pin.unwrap_or(DEFAULT_SW_PIN);
        validate_pin(&profile, pin, "общий переключатель")?;
        if used.contains(&pin) {
            return Err(format!(
                "Пин {} общего переключателя уже занят сервоприводом",
                pin
            ));
        }
        used.insert(pin);
        common_sw_pin = Some(pin);
    }

    let has_signals = !collect_signals(&scheme).is_empty() && signal_mode != "off";
    // I2C-пины платы могут понадобиться для PCF8574 (огни) и PCA9685
    // (сервоприводы): не занимаем их автоматическим распределением.
    let avoid_i2c = (has_signals && matches!(signal_mode, "auto" | "pcf"))
        || matches!(servo_mode, "auto" | "pca9685");

    let direct_pool: Vec<i32> = match servo_mode {
        "pca9685" => Vec::new(),
        "arduino" => profile.servo_pins.to_vec(),
        _ => profile
            .servo_pins
            .iter()
            .copied()
            .filter(|p| !profile.i2c.contains(p))
            .collect(),
    };

    let mut pca_cursor: usize = 0;
    let mut arrows: Vec<Value> = Vec::new();
    for (index, sw) in switches.iter().enumerate() {
        let mut servo_pin = explicit_servo.get(&index).copied();
        if servo_pin.is_none() {
            for candidate in &direct_pool {
                if !used.contains(candidate) {
                    servo_pin = Some(*candidate);
                    used.insert(*candidate);
                    break;
                }
            }
        }
        let servo_pin = match servo_pin {
            Some(pin) => pin,
            None => {
                if servo_mode == "arduino" {
                    return Err(format!(
                        "Не хватило свободных пинов для сервоприводов (стрелок {})",
                        switches.len()
                    ));
                }
                while pca_cursor < MAX_PCA_CHANNELS
                    && used_pca.contains(&(PCA_PIN_BASE + pca_cursor as i32))
                {
                    pca_cursor += 1;
                }
                if pca_cursor >= MAX_PCA_CHANNELS {
                    return Err(format!(
                        "Не хватило каналов PCA9685 (максимум {}) для сервоприводов (стрелок {})",
                        MAX_PCA_CHANNELS,
                        switches.len()
                    ));
                }
                let pin = PCA_PIN_BASE + pca_cursor as i32;
                used_pca.insert(pin);
                pca_cursor += 1;
                pin
            }
        };

        let mut arrow_sw_pin: Option<i32> = None;
        if sw_mode == "per-arrow" {
            let gi = arrow_group[&index];
            if groups[gi].pin.is_none() {
                let picked = pick_control_pin(&profile, &used, !avoid_i2c);
                if let Some(pin) = picked {
                    used.insert(pin);
                    groups[gi].pin = Some(pin);
                }
            }
            arrow_sw_pin = groups[gi].pin;
        }

        arrows.push(json!({
            "index": index,
            "id": sw.get("id").cloned().unwrap_or_else(|| Value::String(String::new())),
            "number": disp_number(&numbers, index),
            "pair": pairs[index],
            "servoPin": servo_pin,
            "pca": servo_pin >= PCA_PIN_BASE,
            "swPin": arrow_sw_pin,
            "strAngle": clamp_angle(sw.get("strAngle"), DEFAULT_STR_POS),
            "trnAngle": clamp_angle(sw.get("trnAngle"), DEFAULT_TRN_POS),
            "eepromStr": (index as i64) * EEPROM_STRIDE + 1,
            "eepromTrn": (index as i64) * EEPROM_STRIDE + 2,
            "eepromState": (index as i64) * EEPROM_STRIDE + 3,
        }));
    }

    let mut pca_pins: Vec<i32> = arrows
        .iter()
        .map(|a| iv(a, "servoPin") as i32)
        .filter(|p| *p >= PCA_PIN_BASE)
        .collect();
    pca_pins.sort_unstable();
    pca_pins.dedup();
    let mut pca_modules: Vec<Value> = Vec::new();
    if let Some(max_pin) = pca_pins.last().copied() {
        let modules_count = ((max_pin - PCA_PIN_BASE) / 16 + 1) as usize;
        if modules_count > MAX_PCA_MODULES {
            return Err(format!(
                "Для сервоприводов не хватает модулей PCA9685 (максимум {} по 16 каналов)",
                MAX_PCA_MODULES
            ));
        }
        pca_modules = (0..modules_count)
            .map(|i| json!({"index": i, "address": PCA_BASE_ADDRESS + i as i64}))
            .collect();
    }

    if sw_mode == "per-arrow" {
        let mut missing_arrow_numbers: Vec<String> = Vec::new();
        for group in &groups {
            if group.pin.is_none() {
                for &index in &group.indices {
                    let n = if numbers[index].is_empty() {
                        (index + 1).to_string()
                    } else {
                        numbers[index].clone()
                    };
                    missing_arrow_numbers.push(format!("№{}", n));
                }
            }
        }
        if !missing_arrow_numbers.is_empty() {
            warnings.push(format!(
                "Не хватило свободных пинов Arduino для переключателей стрелок: без переключателей остались стрелки {}; используйте режим toggle или задайте пины явно",
                missing_arrow_numbers.join(", ")
            ));
        }
    }

    let signal_plan = plan_signals(
        &scheme,
        &used,
        signal_mode,
        board,
        !pca_modules.is_empty(),
    )?;
    let mut signals: Vec<Value> = signal_plan
        .get("signals")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let pcf_modules: Vec<Value> = signal_plan
        .get("pcfModules")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let signal_warnings = signal_plan
        .get("warnings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    warnings.extend(signal_warnings.iter().filter_map(|w| w.as_str()).map(str::to_string));

    // Управляющие переключатели светофоров: свободные пины после огней и I2C.
    let mut used_after: HashSet<i32> = used.clone();
    for signal in &signals {
        for lamp in arr(signal, "lamps") {
            if sv(lamp, "mode") == "arduino" {
                used_after.insert(iv(lamp, "pin") as i32);
            }
        }
    }
    if !pcf_modules.is_empty() || !pca_modules.is_empty() {
        used_after.insert(profile.i2c[0]);
        used_after.insert(profile.i2c[1]);
    }
    let mut missing_signal_labels: Vec<String> = Vec::new();
    let mut signal_toggles: Vec<Value> = Vec::new();
    for signal in signals.iter_mut() {
        let label = field_py_str(signal, "label", "");
        let pin = pick_control_pin(
            &profile,
            &used_after,
            pcf_modules.is_empty() && pca_modules.is_empty(),
        );
        let Some(pin) = pin else {
            if let Some(obj) = signal.as_object_mut() {
                obj.insert("swPin".into(), Value::Null);
            }
            missing_signal_labels.push(label);
            continue;
        };
        used_after.insert(pin);
        if let Some(obj) = signal.as_object_mut() {
            obj.insert("swPin".into(), json!(pin));
        }
        let n = iv(signal, "index") + 1;
        let closed_aspect = match signal.get("closedAspect") {
            Some(v) if py_truthy(Some(v)) => v.clone(),
            _ => Value::String("red".to_string()),
        };
        signal_toggles.push(json!({
            "id": format!("toggle_signal_{}", n),
            "type": "toggle",
            "kind": "signal",
            "name": format!("Переключатель светофора {}", label),
            "label": format!("Светофор {}", label),
            "controller": "arduino_1",
            "pin": pin,
            "mode": "INPUT_PULLUP",
            "levels": {"HIGH": "closed", "LOW": "open"},
            "controls": [format!("signal_{}", n)],
            "signalId": signal.get("id").cloned().unwrap_or_else(|| Value::String(String::new())),
            "aspect": signal.get("aspect").cloned().unwrap_or_else(|| Value::String("green".to_string())),
            "closedAspect": closed_aspect,
        }));
    }
    if !missing_signal_labels.is_empty() {
        warnings.push(format!(
            "Не хватило свободных пинов Arduino для переключателей светофоров: без переключателей остались светофоры {}. Выберите один из вариантов: плата Arduino Mega 2560 (board=mega), сервоприводы на PCA9685 (servo_mode=pca9685) или несколько плат (boards=2…8)",
            missing_signal_labels.join(", ")
        ));
    }

    let mut toggles: Vec<Value> = Vec::new();
    if sw_mode == "toggle" {
        if !arrows.is_empty() && common_sw_pin.is_some() {
            let controls: Vec<Value> = arrows
                .iter()
                .map(|arrow| Value::String(format!("servo_{}", iv(arrow, "index") + 1)))
                .collect();
            toggles.push(json!({
                "id": "toggle_1",
                "type": "toggle",
                "kind": "arrow",
                "name": "Общий переключатель стрелок",
                "label": "SW_PIN",
                "controller": "arduino_1",
                "pin": common_sw_pin,
                "mode": "INPUT_PULLUP",
                "levels": {"HIGH": "plus", "LOW": "minus"},
                "controls": controls,
                "pair": "",
            }));
        }
    } else {
        for group in &groups {
            let Some(pin) = group.pin else {
                continue;
            };
            let indices = &group.indices;
            let nums: Vec<String> = indices
                .iter()
                .map(|&i| {
                    if numbers[i].is_empty() {
                        (i + 1).to_string()
                    } else {
                        numbers[i].clone()
                    }
                })
                .collect();
            let controls: Vec<Value> = indices
                .iter()
                .map(|&i| Value::String(format!("servo_{}", i + 1)))
                .collect();
            let first = indices[0];
            let (tid, name, label, kind) =
                if !group.pair.is_empty() && indices.len() > 1 {
                    let joined = nums
                        .iter()
                        .map(|n| format!("№{}", n))
                        .collect::<Vec<_>>()
                        .join("/");
                    (
                        format!("toggle_pair_{}", first + 1),
                        format!("Переключатель спаренных стрелок {}", joined),
                        format!("Стрелка {}", nums.join("/")),
                        "arrow_pair",
                    )
                } else {
                    (
                        format!("toggle_{}", first + 1),
                        format!("Переключатель стрелки №{}", nums[0]),
                        format!("Стрелка {}", nums[0]),
                        "arrow",
                    )
                };
            toggles.push(json!({
                "id": tid,
                "type": "toggle",
                "kind": kind,
                "name": name,
                "label": label,
                "controller": "arduino_1",
                "pin": pin,
                "mode": "INPUT_PULLUP",
                "levels": {"HIGH": "plus", "LOW": "minus"},
                "controls": controls,
                "pair": group.pair,
            }));
        }
    }
    toggles.extend(signal_toggles);

    let plan = json!({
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
    });
    validate_plan_pins(&plan)?;
    Ok(plan)
}

// --- Построение текста скетча ---

fn arr<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn iv(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn sv<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn pin_lines(plan: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let arrows = arr(plan, "arrows");
    for arrow in arrows {
        lines.push(format!(
            "#define WS{}_SR_PIN {}",
            iv(arrow, "index") + 1,
            iv(arrow, "servoPin")
        ));
    }
    lines.push(String::new());
    if sv(plan, "swMode") == "toggle" {
        if let Some(pin) = plan.get("swPin").filter(|v| !v.is_null()) {
            lines.push(format!("#define SW_PIN {}", py_str(pin)));
        }
    } else {
        for arrow in arrows {
            if arrow.get("swPin").filter(|v| !v.is_null()).is_some() {
                lines.push(format!(
                    "#define SW_PIN_{} {}",
                    iv(arrow, "index") + 1,
                    iv(arrow, "swPin")
                ));
            }
        }
    }
    let signal_pins: Vec<&Value> = arr(plan, "signals")
        .iter()
        .filter(|signal| signal.get("swPin").filter(|v| !v.is_null()).is_some())
        .collect();
    if !signal_pins.is_empty() {
        lines.push(String::new());
        lines.push("// Переключатели светофоров: LOW — открыт, HIGH — закрыт".to_string());
        for signal in signal_pins {
            lines.push(format!(
                "#define SV{}_SW_PIN {}",
                iv(signal, "index") + 1,
                iv(signal, "swPin")
            ));
        }
    }
    lines
}

fn arrow_objects(plan: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    for arrow in arr(plan, "arrows") {
        // Адреса EEPROM: смещение + 1 (strPos), + 2 (trnPos), + 3 (curPos)
        lines.push(format!(
            "arrow ws{}(arrs[{}].pin, {}, {}, {});",
            iv(arrow, "index") + 1,
            iv(arrow, "index"),
            iv(arrow, "eepromStr"),
            iv(arrow, "eepromTrn"),
            iv(arrow, "eepromState")
        ));
    }
    lines
}

fn setup_pins(plan: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    if sv(plan, "swMode") == "toggle" {
        if plan.get("swPin").filter(|v| !v.is_null()).is_some() {
            lines.push("    pinMode(SW_PIN, INPUT_PULLUP);".to_string());
        }
    } else {
        let mut seen: HashSet<i32> = HashSet::new();
        for arrow in arr(plan, "arrows") {
            let pin = arrow.get("swPin").filter(|v| !v.is_null());
            let Some(pin) = pin else { continue };
            let pin_num = pin.as_i64().unwrap_or(0) as i32;
            if seen.contains(&pin_num) {
                continue;
            }
            seen.insert(pin_num);
            lines.push(format!(
                "    pinMode(SW_PIN_{}, INPUT_PULLUP);",
                iv(arrow, "index") + 1
            ));
        }
    }
    for signal in arr(plan, "signals") {
        if signal.get("swPin").filter(|v| !v.is_null()).is_some() {
            lines.push(format!(
                "    pinMode(SV{}_SW_PIN, INPUT_PULLUP);",
                iv(signal, "index") + 1
            ));
        }
    }
    lines
}

fn process_arrows(plan: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let arrows = arr(plan, "arrows");
    if sv(plan, "swMode") == "toggle" {
        if arrows.is_empty() || plan.get("swPin").filter(|v| !v.is_null()).is_none() {
            return lines;
        }
        lines.push("    // HIGH переключателя — положение \"+\", LOW — \"-\"".to_string());
        lines.push("    bool plus = (digitalRead(SW_PIN) == HIGH);".to_string());
        lines.push("    if (plus) {".to_string());
        for arrow in arrows {
            lines.push(format!(
                "        ws{}.switchStraight();",
                iv(arrow, "index") + 1
            ));
        }
        lines.push("    }".to_string());
        lines.push("    else {".to_string());
        for arrow in arrows {
            lines.push(format!(
                "        ws{}.switchTurning();",
                iv(arrow, "index") + 1
            ));
        }
        lines.push("    }".to_string());
    } else {
        lines.push(
            "    // У каждой стрелки свой переключатель: HIGH — \"+\", LOW — \"-\""
                .to_string(),
        );
        for arrow in arrows {
            if arrow.get("swPin").filter(|v| !v.is_null()).is_none() {
                continue;
            }
            let n = iv(arrow, "index") + 1;
            lines.push(format!("    if (digitalRead(SW_PIN_{}) == HIGH) {{", n));
            lines.push(format!("        ws{}.switchStraight();", n));
            lines.push("    }".to_string());
            lines.push("    else {".to_string());
            lines.push(format!("        ws{}.switchTurning();", n));
            lines.push("    }".to_string());
        }
    }
    lines
}

fn signal_pin_lines(signals: &[Value]) -> Vec<String> {
    let mut lines = Vec::new();
    for signal in signals {
        let n = iv(signal, "index") + 1;
        for lamp in arr(signal, "lamps") {
            if sv(lamp, "mode") == "arduino" {
                lines.push(format!(
                    "#define SV{}_LAMP{}_PIN {}",
                    n,
                    iv(lamp, "lamp"),
                    iv(lamp, "pin")
                ));
            }
        }
    }
    lines
}

fn signal_objects(signals: &[Value]) -> Vec<String> {
    let mut lines = Vec::new();
    for signal in signals {
        let n = iv(signal, "index") + 1;
        let pcf = if signal.get("pcf").and_then(Value::as_bool).unwrap_or(false) {
            "true"
        } else {
            "false"
        };
        lines.push(format!(
            "Svetofor svet{}({});   // светофор {}, показание {}",
            n,
            pcf,
            sv(signal, "label"),
            sv(signal, "aspect")
        ));
    }
    lines
}

/// Выставляет огни светофора по списку активных огней.
fn signal_lamps_lines(signal: &Value, lamps: &[Value], indent: &str) -> Vec<String> {
    let name = format!("svet{}", iv(signal, "index") + 1);
    let active: HashSet<i64> = lamps.iter().filter_map(Value::as_i64).collect();
    let mut lines = Vec::new();
    for lamp in arr(signal, "lamps") {
        let lamp_index = iv(lamp, "lamp");
        let state = if active.contains(&lamp_index) {
            "LOW"
        } else {
            "HIGH"
        };
        lines.push(format!(
            "{}{}.set({}, {});",
            indent, name, lamp_index, state
        ));
    }
    lines
}

fn signal_aspect_lines(signal: &Value, indent: &str) -> Vec<String> {
    let active = arr(signal, "activeLamps");
    signal_lamps_lines(signal, active, indent)
}

fn setup_signals(signals: &[Value], pcf_modules: &[Value]) -> Vec<String> {
    let mut lines = Vec::new();
    for module in pcf_modules {
        lines.push(format!(
            "    pcf{}.begin(0x{:02X}, &Wire);",
            iv(module, "index"),
            iv(module, "address")
        ));
    }
    if !pcf_modules.is_empty() {
        lines.push(String::new());
    }
    for signal in signals {
        let n = iv(signal, "index") + 1;
        let name = format!("svet{}", n);
        lines.push(format!(
            "    // Светофор {} ({})",
            sv(signal, "label"),
            sv(signal, "aspect")
        ));
        for lamp in arr(signal, "lamps") {
            let lamp_index = iv(lamp, "lamp");
            if sv(lamp, "mode") == "arduino" {
                lines.push(format!("    pinMode(SV{}_LAMP{}_PIN, OUTPUT);", n, lamp_index));
                lines.push(format!(
                    "    {}.set_ard_pin({}, SV{}_LAMP{}_PIN);",
                    name, lamp_index, n, lamp_index
                ));
            } else {
                let module = iv(lamp, "module");
                let pin = iv(lamp, "pin");
                lines.push(format!("    pcf{}.pinMode({}, OUTPUT);", module, pin));
                lines.push(format!(
                    "    {}.set_pcf_pin({}, &pcf{}, {});",
                    name, lamp_index, module, pin
                ));
            }
        }
        if signal.get("swPin").filter(|v| !v.is_null()).is_some() {
            // Управляемый светофор стартует закрытым (переключатель отпущен)
            lines.extend(signal_lamps_lines(signal, arr(signal, "closedLamps"), "    "));
        } else {
            lines.extend(signal_aspect_lines(signal, "    "));
            if let Some(blink) = signal.get("blinkLamp").filter(|v| !v.is_null()) {
                lines.push(format!("    {}.blink_on({});", name, py_str(blink)));
            }
        }
        lines.push(format!("    {}.save_as_default();", name));
        lines.push(String::new());
    }
    lines
}

fn signal_loop_lines(signals: &[Value]) -> Vec<String> {
    let mut lines = Vec::new();
    for signal in signals {
        let n = iv(signal, "index") + 1;
        if signal.get("swPin").filter(|v| !v.is_null()).is_some() {
            lines.push(format!(
                "    // Светофор {}: LOW — открыт, HIGH — закрыт",
                sv(signal, "label")
            ));
            lines.push(format!("    if (digitalRead(SV{}_SW_PIN) == LOW) {{", n));
            lines.extend(signal_aspect_lines(signal, "        "));
            if let Some(blink) = signal.get("blinkLamp").filter(|v| !v.is_null()) {
                lines.push(format!(
                    "        svet{}.blink_on({});",
                    n,
                    py_str(blink)
                ));
            } else {
                lines.push(format!("        svet{}.blink_off();", n));
            }
            lines.push("    }".to_string());
            lines.push("    else {".to_string());
            lines.extend(signal_lamps_lines(
                signal,
                arr(signal, "closedLamps"),
                "        ",
            ));
            lines.push(format!("        svet{}.blink_off();", n));
            lines.push("    }".to_string());
        }
        lines.push(format!("    svet{}.work();", n));
    }
    lines
}
/// Возвращает текст Arduino-скетча станции для схемы.
pub fn build_sketch(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
) -> Result<String, String> {
    build_sketch_opts(scheme, sw_mode, sw_pin, signal_mode, "uno", "auto", None)
}

/// Полная сборка текста скетча с выбором платы, режима сервоприводов и
/// подписью номера платы для многоплатного режима.
pub fn build_sketch_opts(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
    board: &str,
    servo_mode: &str,
    board_label: Option<(usize, usize)>,
) -> Result<String, String> {
    let plan = plan_station_opts(
        scheme,
        sw_mode,
        sw_pin,
        signal_mode,
        false,
        board,
        servo_mode,
    )?;
    let board_owned = plan
        .get("board")
        .and_then(Value::as_str)
        .unwrap_or(board)
        .to_string();
    let board = board_owned.as_str();
    let profile = board_profile(board)?;
    let arrows = arr(&plan, "arrows");
    let signals = arr(&plan, "signals");
    let pcf_modules = arr(&plan, "pcfModules");
    let pca_modules = arr(&plan, "pcaModules");
    let count = arrows.len();
    let title = scheme
        .get("meta")
        .and_then(|m| m.get("title"))
        .filter(|v| py_truthy(Some(v)))
        .map(py_str)
        .unwrap_or_else(|| "без названия".to_string());

    let mut lines: Vec<String> = Vec::new();
    lines.push("/*".to_string());
    lines.push(" * Автоматически сгенерированный скетч станции.".to_string());
    lines.push(format!(
        " * Источник: конструктор путевой схемы, схема: {}",
        title
    ));
    lines.push(" * Совместим с ArduinoStationBase.ino и stationLib.h/.cpp".to_string());
    lines.push(" * из проекта stationProgrammer (протокол программатора DEBUG).".to_string());
    if board != "uno" {
        lines.push(format!(" * Плата: {}", profile.label));
    }
    if let Some((idx, total)) = board_label {
        if total > 1 {
            lines.push(format!(" * Плата {} из {}", idx, total));
        }
    }
    if !signals.is_empty() {
        lines.push(format!(
            " * Стрелок: {}, светофоров: {} ({})",
            count,
            signals.len(),
            if !pcf_modules.is_empty() {
                "PCF8574"
            } else {
                "Arduino-пины"
            }
        ));
    } else {
        lines.push(format!(" * Стрелок: {}", count));
    }
    if !pca_modules.is_empty() {
        lines.push(format!(
            " * Сервоприводы: PCA9685, модулей: {} (виртуальный пин = 64 + канал)",
            pca_modules.len()
        ));
    }
    lines.push(" *".to_string());
    lines.push(" * Первичная инициализация: задайте KEY = INIT_KEY (350), прошейте".to_string());
    lines.push(
        " * плату — значения arrs[] запишутся в EEPROM; затем верните KEY = 340."
            .to_string(),
    );
    lines.push(" * Сгенерировано railway/arduino_gen.py — правьте схему, а не файл.".to_string());
    lines.push(" */".to_string());
    lines.push(String::new());
    lines.push("#include \"stationLib.h\"".to_string());
    lines.push("#include <EEPROM.h>".to_string());
    if !signals.is_empty() {
        lines.push("#include \"LayoutSigns.h\"".to_string());
        if !pcf_modules.is_empty() {
            lines.push("#include <Wire.h>".to_string());
            lines.push("#include <Adafruit_PCF8574.h>".to_string());
        }
    }
    if !pca_modules.is_empty() && pcf_modules.is_empty() {
        lines.push("#include <Wire.h>".to_string());
    }
    lines.push(String::new());
    lines.push("// Режимы работы станции".to_string());
    lines.push("#define STATION 1".to_string());
    lines.push("#define DEBUG 0".to_string());
    lines.push(String::new());
    lines.push("// Количество стрелок на станции".to_string());
    lines.push(format!("#define ARR_COUNT {}", count));
    lines.push(String::new());
    lines.push("// Первичная инициализация EEPROM".to_string());
    lines.push("#define KEY 340".to_string());
    lines.push("#define INIT_KEY 350".to_string());
    lines.push(String::new());
    lines.push(format!("#define ST_MSG \"{}\"", ST_MSG));
    lines.push(String::new());
    if !pca_modules.is_empty() {
        lines.push(
            "// PCA9685: виртуальный пин сервопривода = 64 + канал (модуль = канал / 16, адрес 0x40 + модуль)"
                .to_string(),
        );
    }
    lines.push("// Пины сервоприводов и переключателей (по схеме)".to_string());
    lines.extend(pin_lines(&plan));
    lines.push(String::new());
    if !signals.is_empty() {
        lines.push("// --- LayoutSigns: светофоры ---".to_string());
        lines.push(
            "// Индексы огней: 0 - красный, 1 - жёлтый, 2 - зелёный, 3 - лунный".to_string(),
        );
        lines.push("#define LAMP_RED 0".to_string());
        lines.push("#define LAMP_YELLOW 1".to_string());
        lines.push("#define LAMP_GREEN 2".to_string());
        lines.push("#define LAMP_LUNAR 3".to_string());
        lines.push(String::new());
        if !pcf_modules.is_empty() {
            if board == "uno" {
                lines.push("// PCF8574: I2C-шина A4/A5 (пины 18/19)".to_string());
            } else {
                lines.push(format!(
                    "// PCF8574: I2C-шина (пины {}/{})",
                    profile.i2c[0], profile.i2c[1]
                ));
            }
        } else {
            lines.push("// Пины огней светофоров (Arduino)".to_string());
            lines.extend(signal_pin_lines(signals));
        }
        lines.push(String::new());
    }
    lines.push("int work_mode = STATION;".to_string());
    lines.push(String::new());
    lines.push("struct arrowInf {".to_string());
    lines.push("    uint8_t pin;       // 1 byte".to_string());
    lines.push("    uint8_t strPos;    // 1 byte".to_string());
    lines.push("    uint8_t trnPos;    // 1 byte".to_string());
    lines.push("    bool curPos;       // 1 byte".to_string());
    lines.push("};".to_string());
    lines.push(String::new());
    lines.push("const int sizeArrow = sizeof(arrowInf);".to_string());
    lines.push(String::new());
    lines.push("// Таблица стрелок: пин сервопривода, угол \"+\", угол \"-\", положение".to_string());
    lines.push("arrowInf arrs[ARR_COUNT] {".to_string());
    for (i, arrow) in arrows.iter().enumerate() {
        let comma = if i + 1 < count { "," } else { "" };
        lines.push(format!(
            "    {{ WS{}_SR_PIN, {}, {}, 1 }}{}   // стрелка {}",
            iv(arrow, "index") + 1,
            iv(arrow, "strAngle"),
            iv(arrow, "trnAngle"),
            comma,
            sv(arrow, "number")
        ));
    }
    lines.push("};".to_string());
    lines.push(String::new());
    lines.push("// Объекты стрелок; адреса EEPROM: strPos, trnPos, curPos".to_string());
    lines.extend(arrow_objects(&plan));
    lines.push(String::new());
    if !signals.is_empty() {
        lines.push("// --- Светофоры (LayoutSigns) ---".to_string());
        for module in pcf_modules {
            lines.push(format!("Adafruit_PCF8574 pcf{};", iv(module, "index")));
        }
        if !pcf_modules.is_empty() {
            lines.push(String::new());
        }
        lines.extend(signal_objects(signals));
        lines.push(String::new());
    }
    lines.push("int8_t assocArray[128];".to_string());
    lines.push(String::new());
    lines.push("void send(const arrowInf* sheet);".to_string());
    lines.push("bool receive(arrowInf* sheet);".to_string());
    if !signals.is_empty() {
        lines.push("void setupSignals();".to_string());
        lines.push("void processSignals();".to_string());
    }
    lines.push(String::new());
    lines.push("void setup() {".to_string());
    lines.push("    Serial.begin(115200);".to_string());
    lines.push(String::new());
    lines.push("    pinMode(LED_BUILTIN, OUTPUT);".to_string());
    lines.extend(setup_pins(&plan));
    lines.push(String::new());
    lines.push("    if (KEY == INIT_KEY) {".to_string());
    lines.push("        configureEEPROM();".to_string());
    lines.push("    }".to_string());
    lines.push("    else {".to_string());
    lines.push("        int eepromAddress = 0;".to_string());
    lines.push("        for (int i = 0; i < ARR_COUNT; i++) {".to_string());
    lines.push("            dumpEEPROM(&arrs[i], &eepromAddress);".to_string());
    lines.push("        }".to_string());
    lines.push("    }".to_string());
    lines.push(String::new());
    for arrow in arrows {
        lines.push(format!("    ws{}.begin();", iv(arrow, "index") + 1));
    }
    lines.push("    makeAssocArray();".to_string());
    if !signals.is_empty() {
        lines.push("    setupSignals();".to_string());
    }
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    lines.push("void loop() {".to_string());
    lines.push("    if (work_mode == STATION) {".to_string());
    lines.push("        processArrows();".to_string());
    lines.push("        if (Serial.available()) {".to_string());
    lines.push("            connectionToProgrammer();".to_string());
    lines.push("        }".to_string());
    lines.push("    }".to_string());
    lines.push("    //work_mode == DEBUG: стрелки не опрашиваются".to_string());
    lines.push("    else {".to_string());
    lines.push("        if (Serial.available()) {".to_string());
    lines.push("            String cmd = Serial.readStringUntil('\\n');".to_string());
    lines.push("            processCommand(cmd);".to_string());
    lines.push("        }".to_string());
    lines.push("    }".to_string());
    if !signals.is_empty() {
        lines.push("    processSignals();".to_string());
    }
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    lines.push("void processArrows() {".to_string());
    lines.extend(process_arrows(&plan));
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    if !signals.is_empty() {
        lines.push("void setupSignals() {".to_string());
        lines.extend(setup_signals(signals, pcf_modules));
        lines.push("}".to_string());
        lines.push(String::new());
        lines.push(String::new());
        lines.push("void processSignals() {".to_string());
        lines.extend(signal_loop_lines(signals));
        lines.push("}".to_string());
        lines.push(String::new());
        lines.push(String::new());
    }
    lines.push("void send(const arrowInf* sheet) {".to_string());
    lines.push("  Serial.write((const char*) sheet, sizeArrow);".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    lines.push("bool receive(arrowInf* sheet) {".to_string());
    lines.push("  return (Serial.readBytes((char*) sheet, sizeArrow) == sizeArrow);".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    lines.push("/*".to_string());
    lines.push("    Receive \"DEBUG\"-connection message from programmer".to_string());
    lines.push("    and send information about arrows from arrs as bytes".to_string());
    lines.push("    of arrowInf struct".to_string());
    lines.push("*/".to_string());
    lines.push("void connectionToProgrammer() {".to_string());
    lines.push("    String cmd = Serial.readStringUntil('\\n');".to_string());
    lines.push("    if (cmd.indexOf(ST_MSG) != -1) {".to_string());
    for arrow in arrows {
        lines.push(format!("        ws{}.stop();", iv(arrow, "index") + 1));
    }
    lines.push("        work_mode = DEBUG;".to_string());
    lines.push("        digitalWrite(LED_BUILTIN, HIGH);".to_string());
    lines.push("        Serial.println(ARR_COUNT);".to_string());
    lines.push("        delay(300);".to_string());
    lines.push(String::new());
    lines.push("        for (int i = 0; i < ARR_COUNT; i++) {".to_string());
    lines.push("            send(&arrs[i]);".to_string());
    lines.push("            delay(300);".to_string());
    lines.push("        }".to_string());
    lines.push("    }".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    lines.push("void configureEEPROM() {".to_string());
    lines.push("    int eepromAddress = 0;".to_string());
    lines.push("    for (int i = 0; i < ARR_COUNT; i++) {".to_string());
    lines.push("        EEPROM.put(eepromAddress, arrs[i]);".to_string());
    lines.push("        eepromAddress += sizeArrow;".to_string());
    lines.push("    }".to_string());
    lines.push(String::new());
    lines.push("    // blink".to_string());
    lines.push("    digitalWrite(LED_BUILTIN, HIGH);".to_string());
    lines.push("    delay(100);".to_string());
    lines.push("    digitalWrite(LED_BUILTIN, LOW);".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    lines.push("void dumpEEPROM(arrowInf* oneArrInf, int* eepromAddress) {".to_string());
    lines.push("    EEPROM.get(*eepromAddress, *oneArrInf);".to_string());
    lines.push("    *eepromAddress += sizeArrow;".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    lines.push("void makeAssocArray() {".to_string());
    lines.push("    for (int i = 0; i < 128; i++) {".to_string());
    lines.push("        assocArray[i] = -1;".to_string());
    lines.push("    }".to_string());
    lines.push(String::new());
    lines.push("    for (int i = 0; i < ARR_COUNT; i++) {".to_string());
    lines.push("        int pin = arrs[i].pin;".to_string());
    lines.push("        if (pin >= 0 && pin < 128) {".to_string());
    lines.push("            assocArray[pin] = i;".to_string());
    lines.push("        }".to_string());
    lines.push("    }".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    lines.push("void updateArrowAngles(int index) {".to_string());
    lines.push("    // Перечитать углы из EEPROM после изменения программатором".to_string());
    lines.push("    switch (index) {".to_string());
    for arrow in arrows {
        lines.push(format!(
            "        case {}: ws{}.updateAngles(); break;",
            iv(arrow, "index"),
            iv(arrow, "index") + 1
        ));
    }
    lines.push("        default: break;".to_string());
    lines.push("    }".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    lines.push(String::new());
    lines.push("void processCommand(String cmd) {".to_string());
    lines.push("    // Формат: ARR:1;SET_STR:259.".to_string());
    lines.push("    int indexOfColon = cmd.indexOf(':');".to_string());
    lines.push("    int indexOfSemiColon = cmd.indexOf(';');".to_string());
    lines.push("    int actionColon = cmd.indexOf(':', indexOfSemiColon + 1);".to_string());
    lines.push("    int indexOfPoint = cmd.indexOf('.', indexOfSemiColon + 1);".to_string());
    lines.push(String::new());
    lines.push(
        "    if (indexOfColon < 0 || indexOfSemiColon < 0 || actionColon < 0 || indexOfPoint < 0 ||"
            .to_string(),
    );
    lines.push(
        "        indexOfSemiColon < indexOfColon || indexOfPoint < actionColon) {".to_string(),
    );
    lines.push("        return;".to_string());
    lines.push("    }".to_string());
    lines.push(String::new());
    lines.push("    String device = cmd.substring(0, indexOfColon);".to_string());
    lines.push("    if (device != \"ARR\") {".to_string());
    lines.push("        return;".to_string());
    lines.push("    }".to_string());
    lines.push(String::new());
    lines.push("    int pin = cmd.substring(indexOfColon + 1, indexOfSemiColon).toInt();".to_string());
    lines.push("    String action = cmd.substring(indexOfSemiColon + 1, actionColon);".to_string());
    lines.push("    int value = cmd.substring(actionColon + 1, indexOfPoint).toInt();".to_string());
    lines.push(String::new());
    lines.push("    if (pin < 0 || pin >= 128) {".to_string());
    lines.push("        return;".to_string());
    lines.push("    }".to_string());
    lines.push(String::new());
    lines.push("    int arr_inf_assoc = assocArray[pin];".to_string());
    lines.push("    if (arr_inf_assoc < 0 || arr_inf_assoc >= ARR_COUNT) {".to_string());
    lines.push("        return;".to_string());
    lines.push("    }".to_string());
    lines.push(String::new());
    lines.push("    if (value < 0) {".to_string());
    lines.push("        value = 0;".to_string());
    lines.push("    }".to_string());
    lines.push("    if (value > 180) {".to_string());
    lines.push("        value = 180;".to_string());
    lines.push("    }".to_string());
    lines.push(String::new());
    lines.push("    if (action == \"SET_STR\") {".to_string());
    lines.push("        int new_eeprom_address = 1 + arr_inf_assoc * sizeArrow;".to_string());
    lines.push("        EEPROM.update(new_eeprom_address, (uint8_t)value);".to_string());
    lines.push("        arrs[arr_inf_assoc].strPos = (uint8_t)value;".to_string());
    lines.push("        updateArrowAngles(arr_inf_assoc);".to_string());
    lines.push("    }".to_string());
    lines.push("    else if (action == \"SET_TRN\") {".to_string());
    lines.push("        int new_eeprom_address = 2 + arr_inf_assoc * sizeArrow;".to_string());
    lines.push("        EEPROM.update(new_eeprom_address, (uint8_t)value);".to_string());
    lines.push("        arrs[arr_inf_assoc].trnPos = (uint8_t)value;".to_string());
    lines.push("        updateArrowAngles(arr_inf_assoc);".to_string());
    lines.push("    }".to_string());
    lines.push("    else if (action == \"MANUAL\") {".to_string());
    lines.push("        ;".to_string());
    lines.push("    }".to_string());
    lines.push("}".to_string());
    lines.push(String::new());

    let mut out = lines.join("\n");
    out.push('\n');
    Ok(out)
}

/// Генерирует скетч и возвращает словарь для HTTP-ответа.
pub fn generate(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
) -> Result<Value, String> {
    generate_opts(scheme, sw_mode, sw_pin, signal_mode, "uno", "auto", 1)
}

fn split_even(items: &[Value], parts: usize) -> Vec<Vec<Value>> {
    let q = items.len() / parts;
    let r = items.len() % parts;
    let mut out = Vec::with_capacity(parts);
    let mut pos = 0usize;
    for i in 0..parts {
        let size = q + if i < r { 1 } else { 0 };
        out.push(items[pos..pos + size].to_vec());
        pos += size;
    }
    out
}

fn subset_scheme(scheme: &Value, switch_list: &[Value], signal_list: &[Value]) -> Value {
    let mut out = scheme.clone();
    let mut elements: Vec<Value> = Vec::new();
    if let Some(items) = scheme.get("elements").and_then(Value::as_array) {
        for el in items {
            let kind = el.get("type").and_then(Value::as_str).unwrap_or("");
            if kind == "switch" || kind == "signal" {
                continue;
            }
            elements.push(el.clone());
        }
    }
    elements.extend(switch_list.iter().cloned());
    elements.extend(signal_list.iter().cloned());
    if let Some(obj) = out.as_object_mut() {
        obj.insert("elements".into(), Value::Array(elements));
    }
    out
}

/// Генерация с выбором платы, режима сервоприводов и числа плат.
pub fn generate_opts(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
    board: &str,
    servo_mode: &str,
    boards: usize,
) -> Result<Value, String> {
    if !matches!(servo_mode, "auto" | "arduino" | "pca9685") {
        return Err(format!("Неизвестный режим сервоприводов: {}", servo_mode));
    }
    if boards < 1 || boards > MAX_BOARDS {
        return Err(format!("Число плат должно быть от 1 до {}", MAX_BOARDS));
    }
    let normalized = normalize_scheme(scheme);
    let title = normalized
        .get("meta")
        .and_then(|m| m.get("title"))
        .filter(|v| py_truthy(Some(v)))
        .map(py_str)
        .unwrap_or_else(|| "station".to_string());
    let board_resolved = if board == "auto" {
        if boards > 1 {
            let sw_all = collect_switches(&normalized);
            let sig_all = collect_signals(&normalized);
            let sw_parts = split_even(&sw_all, boards);
            let sig_parts = split_even(&sig_all, boards);
            let fits = (0..boards).all(|i| {
                let nsw = sw_parts.get(i).map(|v| v.len()).unwrap_or(0);
                let nsig = sig_parts.get(i).map(|v| v.len()).unwrap_or(0);
                400 + nsw * 33 + nsig * 80 <= 1600
            });
            if fits {
                "uno".to_string()
            } else {
                "mega".to_string()
            }
        } else {
            resolve_board("auto", &normalized)?
        }
    } else {
        board_profile(board)?;
        board.to_string()
    };
    let board = board_resolved.as_str();

    if boards == 1 {
        let plan = plan_station_opts(
            &normalized,
            sw_mode,
            sw_pin,
            signal_mode,
            false,
            board,
            servo_mode,
        )?;
        let code = build_sketch_opts(
            &normalized,
            sw_mode,
            sw_pin,
            signal_mode,
            board,
            servo_mode,
            None,
        )?;
        return Ok(json!({
            "code": code,
            "swMode": plan.get("swMode").cloned().unwrap_or(Value::Null),
            "swPin": plan.get("swPin").cloned().unwrap_or(Value::Null),
            "signalMode": plan.get("signalMode").cloned().unwrap_or(Value::Null),
            "board": plan.get("board").cloned().unwrap_or(Value::Null),
            "servoMode": plan.get("servoMode").cloned().unwrap_or(Value::Null),
            "boards": 1,
            "signals": plan.get("signals").cloned().unwrap_or(Value::Null),
            "pcfModules": plan.get("pcfModules").cloned().unwrap_or(Value::Null),
            "pcaModules": plan.get("pcaModules").cloned().unwrap_or(Value::Null),
            "arrows": plan.get("arrows").cloned().unwrap_or(Value::Null),
            "toggles": plan.get("toggles").cloned().unwrap_or(Value::Null),
            "warnings": plan.get("warnings").cloned().unwrap_or(Value::Null),
            "filename": format!("{}.ino", title),
        }));
    }

    let switches = collect_switches(&normalized);
    if switches.len() < boards {
        return Err(format!(
            "Плат {}, а стрелок в схеме только {}",
            boards,
            switches.len()
        ));
    }
    let groups = split_even(&switches, boards);
    let signals = collect_signals(&normalized);
    let signal_groups = split_even(&signals, boards);
    let mut board_plans: Vec<Value> = Vec::new();
    let mut all_arrows: Vec<Value> = Vec::new();
    let mut all_signals: Vec<Value> = Vec::new();
    let mut all_toggles: Vec<Value> = Vec::new();
    let mut all_warnings: Vec<Value> = Vec::new();
    let mut code_parts: Vec<String> = Vec::new();
    for (bi, group) in groups.iter().enumerate() {
        let sig_group = signal_groups.get(bi).cloned().unwrap_or_default();
        let sub = subset_scheme(&normalized, group, &sig_group);
        let plan = plan_station_opts(
            &sub,
            sw_mode,
            sw_pin,
            signal_mode,
            false,
            board,
            servo_mode,
        )?;
        let code = build_sketch_opts(
            &sub,
            sw_mode,
            sw_pin,
            signal_mode,
            board,
            servo_mode,
            Some((bi + 1, boards)),
        )?;
        let mut arrows: Vec<Value> = plan
            .get("arrows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for a in arrows.iter_mut() {
            if let Some(obj) = a.as_object_mut() {
                obj.insert("board".into(), json!(bi + 1));
            }
        }
        all_arrows.extend(arrows);
        if let Some(sigs) = plan.get("signals").and_then(Value::as_array) {
            for s in sigs {
                let mut s2 = s.clone();
                if let Some(obj) = s2.as_object_mut() {
                    obj.insert("board".into(), json!(bi + 1));
                }
                all_signals.push(s2);
            }
        }
        if let Some(tog) = plan.get("toggles").and_then(Value::as_array) {
            for t in tog {
                let mut t2 = t.clone();
                if let Some(obj) = t2.as_object_mut() {
                    obj.insert("board".into(), json!(bi + 1));
                }
                all_toggles.push(t2);
            }
        }
        if let Some(ws) = plan.get("warnings").and_then(Value::as_array) {
            for w in ws {
                if !all_warnings.contains(w) {
                    all_warnings.push(w.clone());
                }
            }
        }
        board_plans.push(json!({
            "board": bi + 1,
            "totalBoards": boards,
            "code": code,
            "swMode": plan.get("swMode").cloned().unwrap_or(Value::Null),
            "swPin": plan.get("swPin").cloned().unwrap_or(Value::Null),
            "signalMode": plan.get("signalMode").cloned().unwrap_or(Value::Null),
            "signals": plan.get("signals").cloned().unwrap_or(Value::Null),
            "pcfModules": plan.get("pcfModules").cloned().unwrap_or(Value::Null),
            "pcaModules": plan.get("pcaModules").cloned().unwrap_or(Value::Null),
            "arrows": plan.get("arrows").cloned().unwrap_or(Value::Null),
            "toggles": plan.get("toggles").cloned().unwrap_or(Value::Null),
            "warnings": plan.get("warnings").cloned().unwrap_or(Value::Null),
            "filename": format!("{}-plata-{}.ino", title, bi + 1),
        }));
        code_parts.push(code);
    }
    let first = &board_plans[0];
    let mut pca_all: Vec<Value> = Vec::new();
    let mut pcf_all: Vec<Value> = Vec::new();
    for bp in &board_plans {
        let bnum = iv(bp, "board");
        for key in ["pcaModules", "pcfModules"] {
            let mods = bp
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for mut m in mods {
                if let Some(obj) = m.as_object_mut() {
                    obj.insert("board".into(), json!(bnum));
                }
                if key == "pcaModules" {
                    pca_all.push(m);
                } else {
                    pcf_all.push(m);
                }
            }
        }
    }
    Ok(json!({
        "code": code_parts.join("\n"),
        "swMode": first.get("swMode").cloned().unwrap_or(Value::Null),
        "swPin": first.get("swPin").cloned().unwrap_or(Value::Null),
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
        "filename": format!("{}.ino", title),
    }))
}
