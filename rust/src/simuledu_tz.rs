//! Генератор ТЗ примитивных технических устройств для агента SimulEDU.
//!
//! Перенос `railway/simuledu_tz.py`: схема станции сводится к перечню
//! примитивных устройств (сервоприводы, светодиоды, переключатели, PCF8574,
//! пути, изостыки, пересечения, упоры, предельные столбики).

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::arduino_gen::{field_py_str, field_stripped, plan_station, py_str, py_truthy};
use crate::jsonutil::{as_f64, round_num};
use crate::model::normalize_scheme;

pub const TZ_VERSION: &str = "2.0";

/// Типы примитивных устройств, которые должны быть в минимальной схеме
pub const PRIMITIVE_TYPES: [&str; 10] = [
    "arduino",
    "servo",
    "toggle",
    "led",
    "pcf8574",
    "track",
    "insulation",
    "crossing",
    "bumper",
    "limitpost",
];

/// Декоративные элементы схемы — в минимальную схему не включаются
pub const EXCLUDED_TYPES: [&str; 4] = ["platform", "boundary", "arrow", "text"];

fn lamp_color(lamp_index: i64) -> (String, String, String) {
    match lamp_index {
        0 => ("red".into(), "красный".into(), "#e02b2b".into()),
        1 => ("yellow".into(), "жёлтый".into(), "#f0a92a".into()),
        2 => ("green".into(), "зелёный".into(), "#1f9d55".into()),
        3 => ("lunar".into(), "лунный".into(), "#8fc6f0".into()),
        other => (
            format!("lamp{}", other),
            format!("огонь {}", other),
            "#ffffff".to_string(),
        ),
    }
}

fn arr_slice<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn iv(value: &Value, key: &str, default: i64) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(default)
}

fn as_float(value: Option<&Value>, default: f64) -> f64 {
    match value {
        Some(v) => as_f64(v, default),
        None => default,
    }
}

fn as_int(value: Option<&Value>, default: i64) -> i64 {
    match value {
        Some(v) => {
            let f = as_f64(v, default as f64);
            f.round() as i64
        }
        None => default,
    }
}

fn field_or(value: &Value, key: &str, default: &str) -> String {
    match value.get(key) {
        Some(v) => py_str(v),
        None => default.to_string(),
    }
}

fn number_key(raw: &Value) -> (u8, i64, String) {
    let text = if py_truthy(Some(raw)) {
        py_str(raw)
    } else {
        String::new()
    };
    let text = text.trim().to_string();
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        return (0, digits.parse::<i64>().unwrap_or(0), text);
    }
    (1, 0, text)
}

fn route_number_key(route: &Value) -> (u8, i64, String) {
    let number = route.get("number").filter(|v| py_truthy(Some(v)));
    match number {
        Some(v) => number_key(v),
        None => number_key(
            route
                .get("name")
                .unwrap_or(&Value::String(String::new())),
        ),
    }
}

fn track_names(elements: &[Value]) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let mut index = 0usize;
    for el in elements {
        if el.get("type").and_then(Value::as_str) != Some("track") {
            continue;
        }
        let label = field_stripped(el, "label", "");
        let name = if label.is_empty() {
            format!("путь {}", index + 1)
        } else {
            label
        };
        names.insert(field_py_str(el, "id", ""), name);
        index += 1;
    }
    names
}

fn track_sort_key(element: &Value) -> (u8, String, f64, f64) {
    let label = field_stripped(element, "label", "");
    let y = as_float(element.get("y"), 0.0);
    let x = as_float(element.get("x"), 0.0);
    if !label.is_empty() {
        (0, label, y, x)
    } else {
        (1, String::new(), y, x)
    }
}

fn active_lamps_for_aspect(aspect: &str, lamp_count: i64) -> Vec<i64> {
    match aspect {
        "red" => vec![0],
        "yellow" => vec![1],
        "green" => vec![2],
        "lunar" => {
            if lamp_count > 3 {
                vec![3]
            } else {
                vec![2]
            }
        }
        "off" => vec![],
        _ => vec![2],
    }
}

fn signal_meta(elements: &[Value]) -> HashMap<String, Value> {
    let mut map = HashMap::new();
    for el in elements {
        if el.get("type").and_then(Value::as_str) == Some("signal") {
            map.insert(field_py_str(el, "id", ""), el.clone());
        }
    }
    map
}

#[derive(Clone)]
struct GroupInfo {
    id: String,
    label: String,
    lamp_count: i64,
    led_ids: Vec<String>,
}

fn servos_and_toggles(plan: &Value) -> (Vec<Value>, Vec<Value>) {
    let mut servos = Vec::new();
    let mut ids: Vec<Value> = Vec::new();
    for arrow in arr_slice(plan, "arrows") {
        let index = iv(arrow, "index", 0);
        let number = field_py_str(arrow, "number", "");
        let sid = format!("servo_{}", index + 1);
        ids.push(Value::String(sid.clone()));
        let str_angle = iv(arrow, "strAngle", 0);
        let trn_angle = iv(arrow, "trnAngle", 0);
        servos.push(json!({
            "id": sid,
            "type": "servo",
            "name": format!("Сервопривод стрелки №{}", number),
            "railwayDevice": {
                "type": "switch",
                "id": arrow.get("id").cloned().unwrap_or_else(|| Value::String(String::new())),
                "number": number,
            },
            "controller": "arduino_1",
            "pin": iv(arrow, "servoPin", 0),
            "straightAngle": str_angle,
            "turningAngle": trn_angle,
            "eepromStateAddress": iv(arrow, "eepromState", 0),
            "eepromStraightAddress": iv(arrow, "eepromStr", 0),
            "eepromTurningAddress": iv(arrow, "eepromTrn", 0),
            "commands": {
                "plus": {"position": "plus", "angle": str_angle},
                "minus": {"position": "minus", "angle": trn_angle},
            },
        }));
    }

    let mut toggles = Vec::new();
    if !servos.is_empty() {
        if plan.get("swMode").and_then(Value::as_str) == Some("toggle") {
            toggles.push(json!({
                "id": "toggle_1",
                "type": "toggle",
                "name": "Общий переключатель стрелок",
                "controller": "arduino_1",
                "pin": plan.get("swPin").cloned().unwrap_or(Value::Null),
                "mode": "INPUT_PULLUP",
                "levels": {"HIGH": "plus", "LOW": "minus"},
                "controls": ids,
            }));
        } else {
            for arrow in arr_slice(plan, "arrows") {
                let index = iv(arrow, "index", 0);
                let sid = format!("servo_{}", index + 1);
                toggles.push(json!({
                    "id": format!("toggle_{}", index + 1),
                    "type": "toggle",
                    "name": format!("Переключатель стрелки №{}", field_py_str(arrow, "number", "")),
                    "controller": "arduino_1",
                    "pin": arrow.get("swPin").cloned().unwrap_or(Value::Null),
                    "mode": "INPUT_PULLUP",
                    "levels": {"HIGH": "plus", "LOW": "minus"},
                    "controls": [sid],
                }));
            }
        }
    }
    (servos, toggles)
}

fn pcf_devices(plan: &Value) -> Vec<Value> {
    let mut modules = Vec::new();
    for module in arr_slice(plan, "pcfModules") {
        let index = iv(module, "index", 0);
        let address = iv(module, "address", 0);
        modules.push(json!({
            "id": format!("pcf{}", index),
            "type": "pcf8574",
            "name": format!("Модуль расширения PCF8574 #{}", index),
            "address": format!("0x{:02X}", address),
            "addressValue": address,
            "controller": "arduino_1",
            "i2c": {"sda": 18, "scl": 19},
            "outputs": 8,
        }));
    }
    modules
}
fn leds_and_signals(
    plan: &Value,
    elements: &[Value],
) -> (
    Vec<Value>,
    Vec<Value>,
    HashMap<String, GroupInfo>,
    HashMap<String, GroupInfo>,
) {
    let meta = signal_meta(elements);
    let mut leds = Vec::new();
    let mut signal_groups = Vec::new();
    let mut by_signal_id: HashMap<String, GroupInfo> = HashMap::new();
    let mut by_group_id: HashMap<String, GroupInfo> = HashMap::new();
    for signal in arr_slice(plan, "signals") {
        let index = iv(signal, "index", 0);
        let group_id = format!("signal_{}", index + 1);
        let signal_id = signal
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let label = signal
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let aspect = signal
            .get("aspect")
            .and_then(Value::as_str)
            .unwrap_or("green")
            .to_string();
        let lamp_count = iv(signal, "lampCount", 0);
        let source = meta.get(&signal_id);
        let empty = Map::new();
        let source_map = source.and_then(Value::as_object).unwrap_or(&empty);
        let purpose = source_map
            .get("purpose")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let kind = source_map
            .get("kind")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let face = source_map
            .get("face")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));

        let active: Vec<i64> = signal
            .get("activeLamps")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let active_set: HashSet<i64> = active.iter().copied().collect();
        let mut active_sorted: Vec<i64> = active_set.iter().copied().collect();
        active_sorted.sort();

        let mut led_ids: Vec<Value> = Vec::new();
        for lamp in arr_slice(signal, "lamps") {
            let lamp_index = iv(lamp, "lamp", 0);
            let (color_key, color_label, color_hex) = lamp_color(lamp_index);
            let led_id = format!("led_{}_{}", index + 1, lamp_index);
            led_ids.push(Value::String(led_id.clone()));
            let lamp_mode = lamp.get("mode").and_then(Value::as_str).unwrap_or("");
            let module = iv(lamp, "module", 0);
            let controller = if lamp_mode == "arduino" {
                "arduino_1".to_string()
            } else {
                format!("pcf{}", module)
            };
            let mut led = json!({
                "id": led_id,
                "type": "led",
                "name": format!("Светодиод: светофор {}, {} огонь", label, color_label),
                "railwayDevice": {
                    "type": "signal",
                    "id": signal_id,
                    "label": label,
                    "purpose": purpose,
                },
                "signalId": group_id,
                "lampIndex": lamp_index,
                "color": color_key,
                "colorLabel": color_label,
                "colorHex": color_hex,
                "activeLow": true,
                "initialState": if active_set.contains(&lamp_index) { "on" } else { "off" },
                "controller": controller,
                "pin": iv(lamp, "pin", 0),
            });
            if let Some(obj) = led.as_object_mut() {
                if lamp_mode == "arduino" {
                    obj.insert("arduinoPin".into(), json!(iv(lamp, "pin", 0)));
                } else {
                    obj.insert("pcfModule".into(), Value::String(format!("pcf{}", module)));
                    obj.insert(
                        "pcfAddress".into(),
                        Value::String(format!("0x{:02X}", iv(lamp, "address", 0))),
                    );
                    obj.insert("pcfPin".into(), json!(iv(lamp, "pin", 0)));
                }
            }
            leds.push(led);
        }
        let group = json!({
            "id": group_id,
            "type": "signal_group",
            "name": format!("Светофор {}", label),
            "railwayDevice": {"type": "signal", "id": signal_id, "label": label},
            "label": label,
            "purpose": purpose,
            "kind": kind,
            "face": face,
            "aspect": aspect,
            "lampCount": lamp_count,
            "activeLamps": active_sorted,
            "ledIds": led_ids,
            "controller": "Svetofor (LayoutSigns)",
        });
        let info = GroupInfo {
            id: group_id,
            label,
            lamp_count,
            led_ids: led_ids
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
        };
        by_signal_id.insert(signal_id, info.clone());
        by_group_id.insert(info.id.clone(), info);
        signal_groups.push(group);
    }
    (leds, signal_groups, by_signal_id, by_group_id)
}

fn track_devices(scheme: &Value) -> Vec<Value> {
    let elements = arr_slice(scheme, "elements");
    let names = track_names(elements);
    let scale = as_float(
        scheme.get("meta").and_then(|m| m.get("scale")),
        5.0,
    );
    let mut tracks: Vec<Value> = elements
        .iter()
        .filter(|e| e.get("type").and_then(Value::as_str) == Some("track"))
        .cloned()
        .collect();
    tracks.sort_by(|a, b| {
        let ka = track_sort_key(a);
        let kb = track_sort_key(b);
        ka.0.cmp(&kb.0)
            .then_with(|| ka.1.cmp(&kb.1))
            .then_with(|| ka.2.total_cmp(&kb.2))
            .then_with(|| ka.3.total_cmp(&kb.3))
    });
    let mut out = Vec::new();
    for (index, el) in tracks.iter().enumerate() {
        let length_cells = as_int(el.get("len"), 10);
        let id_key = field_py_str(el, "id", "");
        let name = names
            .get(&id_key)
            .cloned()
            .unwrap_or_else(|| (index + 1).to_string());
        let x = as_float(el.get("x"), 0.0);
        let y = as_float(el.get("y"), 0.0);
        out.push(json!({
            "id": format!("track_{}", index + 1),
            "type": "track",
            "name": format!("Путь {}", name),
            "railwayDevice": {"type": "track", "id": id_key},
            "kind": field_or(el, "kind", "station"),
            "x": x,
            "y": y,
            "lengthCells": length_cells,
            "lengthMeters": round_num(length_cells as f64 * scale, 2),
        }));
    }
    out
}

fn simple_devices(elements: &[Value]) -> (Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut insulation = Vec::new();
    for (index, el) in elements.iter().enumerate() {
        if el.get("type").and_then(Value::as_str) != Some("insulation") {
            continue;
        }
        let n = insulation.len() + 1;
        insulation.push(json!({
            "id": format!("insulation_{}", n),
            "type": "insulation",
            "name": format!("Изолирующий стык #{}", n),
            "railwayDevice": {"type": "insulation", "id": field_py_str(el, "id", "")},
            "x": as_float(el.get("x"), 0.0),
            "y": as_float(el.get("y"), 0.0),
            "order": index + 1,
        }));
    }
    let mut crossings = Vec::new();
    for el in elements {
        if el.get("type").and_then(Value::as_str) != Some("crossing") {
            continue;
        }
        let n = crossings.len() + 1;
        crossings.push(json!({
            "id": format!("crossing_{}", n),
            "type": "crossing",
            "name": format!("Пересечение #{}", n),
            "railwayDevice": {"type": "crossing", "id": field_py_str(el, "id", "")},
            "x": as_float(el.get("x"), 0.0),
            "y": as_float(el.get("y"), 0.0),
            "lenCells": as_int(el.get("len"), 3),
            "riseCells": as_int(el.get("rise"), 1),
            "dir": field_or(el, "dir", "down"),
        }));
    }
    let mut bumpers = Vec::new();
    for el in elements {
        if el.get("type").and_then(Value::as_str) != Some("bumper") {
            continue;
        }
        let n = bumpers.len() + 1;
        bumpers.push(json!({
            "id": format!("bumper_{}", n),
            "type": "bumper",
            "name": format!("Упор #{}", n),
            "railwayDevice": {"type": "bumper", "id": field_py_str(el, "id", "")},
            "x": as_float(el.get("x"), 0.0),
            "y": as_float(el.get("y"), 0.0),
            "dir": field_or(el, "dir", "right"),
            "label": field_stripped(el, "label", ""),
        }));
    }
    let mut limitposts = Vec::new();
    for el in elements {
        if el.get("type").and_then(Value::as_str) != Some("limitpost") {
            continue;
        }
        let n = limitposts.len() + 1;
        limitposts.push(json!({
            "id": format!("limitpost_{}", n),
            "type": "limitpost",
            "name": format!("Предельный столбик #{}", n),
            "railwayDevice": {"type": "limitpost", "id": field_py_str(el, "id", "")},
            "x": as_float(el.get("x"), 0.0),
            "y": as_float(el.get("y"), 0.0),
            "side": field_or(el, "side", "up"),
            "label": field_stripped(el, "label", ""),
        }));
    }
    (insulation, crossings, bumpers, limitposts)
}

fn route_actions(
    route: &Value,
    arrows_by_id: &HashMap<String, Value>,
    groups_by_source: &HashMap<String, GroupInfo>,
    groups_by_id: &HashMap<String, GroupInfo>,
    leds_by_lamp: &HashMap<String, i64>,
) -> Vec<Value> {
    let mut actions = Vec::new();
    for item in arr_slice(route, "switches") {
        if !item.is_object() {
            continue;
        }
        let item_id = field_py_str(item, "id", "");
        let Some(arrow) = arrows_by_id.get(&item_id) else {
            continue;
        };
        let position = if item.get("pos").and_then(Value::as_str) == Some("minus") {
            "minus"
        } else {
            "plus"
        };
        let angle = if position == "minus" {
            iv(arrow, "trnAngle", 0)
        } else {
            iv(arrow, "strAngle", 0)
        };
        actions.push(json!({
            "device": format!("servo_{}", iv(arrow, "index", 0) + 1),
            "type": "servo",
            "command": "setAngle",
            "position": position,
            "value": angle,
        }));
    }
    let signal_ref = field_py_str(route, "signal", "");
    let group = groups_by_source
        .get(&signal_ref)
        .or_else(|| groups_by_id.get(&signal_ref));
    if let Some(group) = group {
        let aspect = match route.get("aspect") {
            Some(Value::String(s)) => s.as_str(),
            Some(_) => "",
            None => "green",
        };
        let active: HashSet<i64> = active_lamps_for_aspect(aspect, group.lamp_count)
            .into_iter()
            .collect();
        for led_id in &group.led_ids {
            let Some(lamp_index) = leds_by_lamp.get(led_id) else {
                continue;
            };
            actions.push(json!({
                "device": led_id,
                "type": "led",
                "command": "setState",
                "state": if active.contains(lamp_index) { "on" } else { "off" },
            }));
        }
    }
    actions
}
fn plan_devices(scheme: &Value, sw_mode: &str) -> Result<Value, String> {
    plan_station(scheme, sw_mode, None, "auto", true)
}

/// Собирает ТЗ примитивных устройств для агента SimulEDU.
pub fn build_tz(scheme: &Value, sw_mode: &str) -> Result<Value, String> {
    let scheme = normalize_scheme(scheme);
    let elements = arr_slice(&scheme, "elements").to_vec();
    let meta = scheme
        .get("meta")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let plan = plan_devices(&scheme, sw_mode)?;

    let (servos, toggles) = servos_and_toggles(&plan);
    let pcf_modules = pcf_devices(&plan);
    let (leds, signal_groups, groups_by_source, groups_by_id) =
        leds_and_signals(&plan, &elements);
    let tracks = track_devices(&scheme);
    let (insulation, crossings, bumpers, limitposts) = simple_devices(&elements);

    let mut controller = json!({
        "id": "arduino_1",
        "type": "arduino",
        "name": "Контроллер Arduino",
        "board": "Arduino Nano/Uno (ATmega328P)",
        "swMode": plan.get("swMode").cloned().unwrap_or(Value::Null),
        "swPin": plan.get("swPin").cloned().unwrap_or(Value::Null),
        "eepromInitKey": 340,
        "eepromInitValue": 350,
    });
    if !pcf_modules.is_empty() {
        if let Some(obj) = controller.as_object_mut() {
            obj.insert("i2c".into(), json!({"sda": 18, "scl": 19}));
        }
    }

    let mut leds_by_lamp: HashMap<String, i64> = HashMap::new();
    for led in &leds {
        if let Some(id) = led.get("id").and_then(Value::as_str) {
            leds_by_lamp.insert(id.to_string(), iv(led, "lampIndex", 0));
        }
    }
    let mut arrows_by_id: HashMap<String, Value> = HashMap::new();
    for arrow in arr_slice(&plan, "arrows") {
        arrows_by_id.insert(field_py_str(arrow, "id", ""), arrow.clone());
    }

    let mut route_list: Vec<Value> = scheme
        .get("routes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    route_list.sort_by(|a, b| route_number_key(a).cmp(&route_number_key(b)));
    let mut routes = Vec::new();
    for route in &route_list {
        let signal_ref = field_py_str(route, "signal", "");
        let group = groups_by_source.get(&signal_ref);
        let signal_group_id = group.map(|g| g.id.clone()).unwrap_or_default();
        let signal_label = group.map(|g| g.label.clone()).unwrap_or_default();
        let actions = route_actions(
            route,
            &arrows_by_id,
            &groups_by_source,
            &groups_by_id,
            &leds_by_lamp,
        );
        let sections: Vec<Value> = route
            .get("sections")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(|s| Value::String(py_str(s))).collect())
            .unwrap_or_default();
        let hostile = route
            .get("hostile")
            .and_then(Value::as_array)
            .cloned()
            .map(Value::Array)
            .unwrap_or_else(|| Value::Array(Vec::new()));
        routes.push(json!({
            "id": route.get("id").cloned().unwrap_or_else(|| Value::String(String::new())),
            "number": field_stripped(route, "number", ""),
            "name": field_stripped(route, "name", ""),
            "kind": field_or(route, "kind", "train"),
            "type": field_or(route, "type", "receive"),
            "direction": field_or(route, "direction", "odd"),
            "aspect": field_or(route, "aspect", "green"),
            "signalGroupId": signal_group_id,
            "signalLabel": signal_label,
            "fromTrack": field_stripped(route, "fromTrack", ""),
            "toTrack": field_stripped(route, "toTrack", ""),
            "sections": sections,
            "hostile": hostile,
            "actions": actions,
        }));
    }

    let mut excluded = Map::new();
    for name in EXCLUDED_TYPES {
        excluded.insert(name.to_string(), json!(0));
    }
    for el in &elements {
        let t = field_py_str(el, "type", "");
        if let Some(count) = excluded.get_mut(&t) {
            let current = count.as_i64().unwrap_or(0);
            *count = json!(current + 1);
        }
    }

    let mut counts = json!({
        "devices": 0,
        "servos": servos.len(),
        "toggles": toggles.len(),
        "leds": leds.len(),
        "pcfModules": pcf_modules.len(),
        "signalControllers": signal_groups.len(),
        "tracks": tracks.len(),
        "insulation": insulation.len(),
        "crossings": crossings.len(),
        "bumpers": bumpers.len(),
        "limitposts": limitposts.len(),
        "routes": routes.len(),
        "switches": servos.len(),
        "signals": signal_groups.len(),
    });
    let mut devices: Vec<Value> = Vec::new();
    devices.push(controller.clone());
    devices.extend(servos.iter().cloned());
    devices.extend(toggles.iter().cloned());
    devices.extend(pcf_modules.iter().cloned());
    devices.extend(leds.iter().cloned());
    devices.extend(tracks.iter().cloned());
    devices.extend(insulation.iter().cloned());
    devices.extend(crossings.iter().cloned());
    devices.extend(bumpers.iter().cloned());
    devices.extend(limitposts.iter().cloned());
    if let Some(obj) = counts.as_object_mut() {
        obj.insert("devices".into(), json!(devices.len()));
    }

    let mut warnings: Vec<String> = Vec::new();
    if servos.is_empty() {
        warnings.push(
            "В схеме нет стрелочных переводов — сервоприводы не требуются".to_string(),
        );
    }
    if leds.is_empty() {
        warnings.push("В схеме нет светофоров — светодиоды не требуются".to_string());
    }
    if routes.is_empty() {
        warnings.push(
            "В схеме нет маршрутов — агенту нужно задать маршруты вручную".to_string(),
        );
    }
    if !py_truthy(meta.get("station")) {
        warnings.push("Не указано название станции в карточке схемы".to_string());
    }

    let primitives = json!({
        "controller": controller.clone(),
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
    });

    let grid = scheme
        .get("view")
        .and_then(|v| v.get("grid"))
        .cloned()
        .unwrap_or(json!(true));
    let station = json!({
        "title": field_or(&meta, "title", ""),
        "station": field_or(&meta, "station", ""),
        "code": field_or(&meta, "code", ""),
        "scale": meta.get("scale").cloned().unwrap_or(json!(5.0)),
        "author": field_or(&meta, "author", ""),
        "notes": field_or(&meta, "notes", ""),
        "grid": grid,
    });

    let include: Vec<Value> = PRIMITIVE_TYPES.iter().map(|s| Value::String(s.to_string())).collect();
    let exclude: Vec<Value> = EXCLUDED_TYPES.iter().map(|s| Value::String(s.to_string())).collect();
    let element_count = elements.len();
    let route_count = routes.len();

    Ok(json!({
        "version": TZ_VERSION,
        "kind": "simuledu_primitive_devices_tz",
        "purpose": "Минимальная схема станции в SimulEDU, собранная из примитивных технических устройств: сервоприводы стрелок, светодиоды огней светофоров, переключатели, модули PCF8574 и простые элементы пути",
        "station": station,
        "scope": {
            "include": include,
            "exclude": exclude,
            "minimal": true,
            "comment": "ТЗ сведено к примитивным устройствам: стрелка — сервопривод Arduino, светофор — светодиоды (Arduino или PCF8574), декоративные элементы не включаются.",
        },
        "controller": controller,
        "primitives": primitives,
        "devices": devices,
        "routes": routes,
        "counts": counts,
        "warnings": warnings,
        "excluded": excluded,
        "metadata": {
            "elementCount": element_count,
            "routeCount": route_count,
        },
    }))
}

fn action_text(action: &Value) -> String {
    if action.get("type").and_then(Value::as_str) == Some("servo") {
        format!(
            "{}={}({}°)",
            field_py_str(action, "device", "None"),
            field_py_str(action, "position", "None"),
            field_py_str(action, "value", "None"),
        )
    } else {
        format!(
            "{}={}",
            field_py_str(action, "device", "None"),
            field_py_str(action, "state", "None"),
        )
    }
}

fn dash_or(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(v) if py_truthy(Some(v)) => py_str(v),
        _ => "—".to_string(),
    }
}

fn none_str(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(v) => py_str(v),
        None => "None".to_string(),
    }
}

/// Человекочитаемая запись ТЗ примитивных устройств.
pub fn to_text(tz: &Value) -> String {
    let station = tz.get("station").cloned().unwrap_or_else(|| json!({}));
    let counts = tz.get("counts").cloned().unwrap_or_else(|| json!({}));
    let prim = tz.get("primitives").cloned().unwrap_or_else(|| json!({}));
    let mut lines: Vec<String> = Vec::new();
    lines.push("ТЕХНИЧЕСКОЕ ЗАДАНИЕ (SimulEDU): ПРИМИТИВНЫЕ УСТРОЙСТВА".to_string());
    lines.push("=".repeat(52));
    lines.push(format!("Схема: {}", dash_or(&station, "title")));
    let code_suffix = match station.get("code") {
        Some(v) if py_truthy(Some(v)) => format!(" (код ЕСР {})", py_str(v)),
        _ => String::new(),
    };
    lines.push(format!(
        "Станция: {}{}",
        dash_or(&station, "station"),
        code_suffix
    ));
    let scale_str = match station.get("scale") {
        Some(v) => py_str(v),
        None => "5.0".to_string(),
    };
    lines.push(format!("Масштаб: {} м/клетка", scale_str));
    lines.push(format!("Составил: {}", dash_or(&station, "author")));
    if let Some(notes) = station.get("notes") {
        if py_truthy(Some(notes)) {
            lines.push(format!("Примечания: {}", py_str(notes)));
        }
    }
    lines.push(String::new());
    lines.push("НАЗНАЧЕНИЕ".to_string());
    lines.push(
        "  Построить в SimulEDU минимальную схему из примитивных технических устройств, повторяющую основное оборудование станции."
            .to_string(),
    );
    lines.push(format!(
        "  Устройств: всего {} (сервоприводов {}, светодиодов {}, переключателей {}, PCF8574 {}, маршрутов {}).",
        iv(&counts, "devices", 0),
        iv(&counts, "servos", 0),
        iv(&counts, "leds", 0),
        iv(&counts, "toggles", 0),
        iv(&counts, "pcfModules", 0),
        iv(&counts, "routes", 0),
    ));
    let controller = tz.get("controller").cloned().unwrap_or_else(|| json!({}));
    lines.push(String::new());
    lines.push("КОНТРОЛЛЕР".to_string());
    lines.push(format!(
        "  - {}: {}, тип {}",
        none_str(&controller, "id"),
        none_str(&controller, "name"),
        none_str(&controller, "board"),
    ));
    lines.push(format!(
        "    переключатели стрелок: режим {}, SW_PIN={}",
        none_str(&controller, "swMode"),
        none_str(&controller, "swPin"),
    ));
    if let Some(i2c) = controller.get("i2c") {
        if py_truthy(Some(i2c)) {
            lines.push(format!(
                "    I2C: SDA={}, SCL={}",
                none_str(i2c, "sda"),
                none_str(i2c, "scl"),
            ));
        }
    }
    lines.push(String::new());

    let servos = arr_slice(&prim, "servos");
    lines.push(format!("СЕРВОПРИВОДЫ СТРЕЛОК ({})", servos.len()));
    for servo in servos {
        lines.push(format!(
            "  - {}: {}; пин={}, «+»={}°, «−»={}°, EEPROM={}",
            none_str(servo, "id"),
            none_str(servo, "name"),
            none_str(servo, "pin"),
            none_str(servo, "straightAngle"),
            none_str(servo, "turningAngle"),
            none_str(servo, "eepromStateAddress"),
        ));
    }
    lines.push(String::new());
    let toggles = arr_slice(&prim, "toggles");
    lines.push(format!(
        "ПЕРЕКЛЮЧАТЕЛИ / ВХОДЫ УПРАВЛЕНИЯ ({})",
        toggles.len()
    ));
    for toggle in toggles {
        let controls: Vec<String> = toggle
            .get("controls")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(py_str).collect())
            .unwrap_or_default();
        lines.push(format!(
            "  - {}: {}; пин={}, {}, управляет [{}]",
            none_str(toggle, "id"),
            none_str(toggle, "name"),
            none_str(toggle, "pin"),
            none_str(toggle, "mode"),
            controls.join(", "),
        ));
    }
    lines.push(String::new());
    let pcf = arr_slice(&prim, "pcfModules");
    if !pcf.is_empty() {
        lines.push(format!("МОДУЛИ PCF8574 ({})", pcf.len()));
        for module in pcf {
            lines.push(format!(
                "  - {}: адрес {}, выводов {}",
                none_str(module, "id"),
                none_str(module, "address"),
                none_str(module, "outputs"),
            ));
        }
        lines.push(String::new());
    }
    let leds = arr_slice(&prim, "leds");
    lines.push(format!("СВЕТОДИОДЫ СВЕТОФОРОВ ({})", leds.len()));
    for led in leds {
        let where_str = match led.get("arduinoPin") {
            Some(v) if !v.is_null() => format!("Arduino pin {}", py_str(v)),
            _ => format!(
                "{} ({}) pin {}",
                none_str(led, "pcfModule"),
                none_str(led, "pcfAddress"),
                none_str(led, "pcfPin"),
            ),
        };
        lines.push(format!(
            "  - {}: {}; {}; начальное состояние={}; контроллер={}",
            none_str(led, "id"),
            none_str(led, "name"),
            where_str,
            none_str(led, "initialState"),
            none_str(led, "controller"),
        ));
    }
    lines.push(String::new());
    let tracks = arr_slice(&prim, "tracks");
    lines.push(format!("ПУТИ ({})", tracks.len()));
    for track in tracks {
        lines.push(format!(
            "  - {}: {} [{}], {} клеток ({} м), x={}, y={}",
            none_str(track, "id"),
            none_str(track, "name"),
            none_str(track, "kind"),
            none_str(track, "lengthCells"),
            none_str(track, "lengthMeters"),
            none_str(track, "x"),
            none_str(track, "y"),
        ));
    }
    lines.push(String::new());
    let insulation = arr_slice(&prim, "insulation");
    lines.push(format!("ИЗОЛИРУЮЩИЕ СТЫКИ ({})", insulation.len()));
    for item in insulation {
        lines.push(format!(
            "  - {}: x={}, y={}",
            none_str(item, "id"),
            none_str(item, "x"),
            none_str(item, "y"),
        ));
    }
    lines.push(String::new());
    let crossings = arr_slice(&prim, "crossings");
    if !crossings.is_empty() {
        lines.push(format!("ПЕРЕСЕЧЕНИЯ ({})", crossings.len()));
        for item in crossings {
            lines.push(format!(
                "  - {}: x={}, y={}, len={}, rise={}",
                none_str(item, "id"),
                none_str(item, "x"),
                none_str(item, "y"),
                none_str(item, "lenCells"),
                none_str(item, "riseCells"),
            ));
        }
        lines.push(String::new());
    }
    let bumpers = arr_slice(&prim, "bumpers");
    if !bumpers.is_empty() {
        lines.push(format!("УПОРЫ ({})", bumpers.len()));
        for item in bumpers {
            lines.push(format!(
                "  - {}: x={}, y={}, dir={}",
                none_str(item, "id"),
                none_str(item, "x"),
                none_str(item, "y"),
                none_str(item, "dir"),
            ));
        }
        lines.push(String::new());
    }
    let limitposts = arr_slice(&prim, "limitposts");
    if !limitposts.is_empty() {
        lines.push(format!("ПРЕДЕЛЬНЫЕ СТОЛБИКИ ({})", limitposts.len()));
        for item in limitposts {
            lines.push(format!(
                "  - {}: x={}, y={}, сторона={}",
                none_str(item, "id"),
                none_str(item, "x"),
                none_str(item, "y"),
                none_str(item, "side"),
            ));
        }
        lines.push(String::new());
    }
    let routes = arr_slice(tz, "routes");
    lines.push(format!(
        "МАРШРУТЫ И ДЕЙСТВИЯ НА ПРИМИТИВНЫХ УСТРОЙСТВАХ ({})",
        routes.len()
    ));
    for route in routes {
        let actions: Vec<String> = route
            .get("actions")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(action_text).collect())
            .unwrap_or_default();
        let actions_str = actions.join(", ");
        lines.push(format!(
            "  - {} {}: светофор {}, {} -> {}; действия: {}",
            none_str(route, "number"),
            none_str(route, "name"),
            dash_or(route, "signalLabel"),
            dash_or(route, "fromTrack"),
            dash_or(route, "toTrack"),
            if actions_str.is_empty() {
                "нет".to_string()
            } else {
                actions_str
            },
        ));
    }
    lines.push(String::new());
    if let Some(excluded) = tz.get("excluded").and_then(Value::as_object) {
        if !excluded.is_empty() {
            lines.push("ЧТО НЕ ВКЛЮЧАТЬ (декоративные элементы)".to_string());
            let mut ordered: Vec<String> = Vec::new();
            for name in EXCLUDED_TYPES {
                if excluded.contains_key(name) {
                    ordered.push(name.to_string());
                }
            }
            let mut rest: Vec<&String> = excluded
                .keys()
                .filter(|k| !ordered.contains(k))
                .collect();
            rest.sort();
            ordered.extend(rest.into_iter().cloned());
            for name in ordered {
                let count = excluded.get(&name).and_then(Value::as_i64).unwrap_or(0);
                if count != 0 {
                    lines.push(format!("  - {}: {}", name, count));
                }
            }
            lines.push(String::new());
        }
    }
    if let Some(warnings) = tz.get("warnings").and_then(Value::as_array) {
        if !warnings.is_empty() {
            lines.push("ПРЕДУПРЕЖДЕНИЯ".to_string());
            for warning in warnings {
                lines.push(format!("  ! {}", py_str(warning)));
            }
            lines.push(String::new());
        }
    }
    lines.push("ДАННЫЕ".to_string());
    lines.push(
        "  Полное ТЗ в JSON доступно рядом (кнопка «Скачать ТЗ (JSON)»).".to_string(),
    );
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Возвращает словарь для HTTP-ответа с ТЗ и его текстовой проекцией.
pub fn generate(scheme: &Value, sw_mode: &str) -> Result<Value, String> {
    let tz = build_tz(scheme, sw_mode)?;
    let normalized = normalize_scheme(scheme);
    let title = normalized
        .get("meta")
        .and_then(|m| m.get("title"))
        .filter(|v| py_truthy(Some(v)))
        .map(py_str)
        .unwrap_or_else(|| "station".to_string());
    let text = to_text(&tz);
    Ok(json!({
        "tz": tz,
        "text": text,
        "filename": format!("tz-simuledu-{}.json", safe_slug(&title)),
        "counts": tz.get("counts").cloned().unwrap_or(Value::Null),
        "warnings": tz.get("warnings").cloned().unwrap_or(Value::Null),
    }))
}

/// Слаг для имени файла ТЗ: ASCII-буквы/цифры и дефис/подчёркивание.
pub fn safe_slug(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_ascii() && (ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
            out.push(ch);
        } else if ch.is_alphanumeric() {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    let slug: String = trimmed.chars().take(60).collect();
    if slug.is_empty() {
        "station".to_string()
    } else {
        slug
    }
}
