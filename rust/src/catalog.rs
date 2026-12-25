//! Каталог элементов путевой схемы.
//!
//! Единый источник истины переносится из `railway/catalog.py` и
//! `data/catalog.json`, чтобы фронтенд и серверная валидация
//! использовали одну и ту же схему свойств.

use serde_json::Value;

pub const GRID: f64 = 24.0;

/// Роли огней (линз) светофора по ИСИ РЖД: 0 — красный, 1 — жёлтый,
/// 2 — зелёный, 3 — лунно-белый, 4 — второй (верхний) жёлтый, 5 — синий.
pub const LAMP_ROLES: [&str; 6] = ["red", "yellow", "green", "lunar", "yellow2", "blue"];

/// Назначения светофоров с маневровой сигнализацией (лунно-белый и синий).
pub const SHUNT_PURPOSES: [&str; 2] = ["маневровый", "горочный"];

/// Показание ИСИ -> (горящие роли огней, мигающая роль или None).
pub const ASPECT_LAMPS: [(&str, &[&str], Option<&str>); 12] = [
    ("green", &["green"], None),
    ("yellow_blink", &["yellow"], Some("yellow")),
    ("yellow", &["yellow"], None),
    ("two_yellow_blink", &["yellow", "yellow2"], Some("yellow2")),
    ("two_yellow", &["yellow", "yellow2"], None),
    ("red", &["red"], None),
    ("lunar", &["lunar"], None),
    ("lunar_blink", &["lunar"], Some("lunar")),
    ("blue", &["blue"], None),
    ("green_blink", &["green"], Some("green")),
    ("green_yellow", &["green", "yellow"], None),
    ("off", &[], None),
];

/// Показания ИСИ -> (горящие роли, мигающая роль); неизвестное -> green.
pub fn aspect_lamps(aspect: &str) -> (&'static [&'static str], Option<&'static str>) {
    for (name, roles, blink) in ASPECT_LAMPS.iter() {
        if *name == aspect {
            return (*roles, *blink);
        }
    }
    (&["green"], None)
}

/// Устаревшее назначение «пригласительный» (до приведения к ИСИ):
/// пригласительный сигнал — показание, а не тип светофора.
pub fn legacy_purpose(purpose: &str) -> Option<(&'static str, &'static str)> {
    if purpose == "пригласительный" {
        Some(("входной", "lunar_blink"))
    } else {
        None
    }
}

fn py_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|v| v != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn py_string(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => other.to_string(),
    }
}

fn truthy_or(el: &Value, key: &str, default: &str) -> String {
    let value = el.get(key);
    if py_truthy(value) {
        py_string(value)
    } else {
        default.to_string()
    }
}

/// Набор линз (ролей огней) светофора по ИСИ.
pub fn signal_lamp_kinds(el: &Value) -> Vec<&'static str> {
    let purpose = truthy_or(el, "purpose", "выходной");
    let mut lamps: Vec<&'static str> = if SHUNT_PURPOSES.contains(&purpose.as_str()) {
        vec!["lunar", "blue"]
    } else {
        let mut list = vec!["red", "yellow", "green"];
        if py_truthy(el.get("lunar")) {
            list.push("lunar");
        }
        list
    };
    let aspect = truthy_or(el, "aspect", "green");
    let (roles, _) = aspect_lamps(&aspect);
    for role in roles {
        if lamps.contains(role) {
            continue;
        }
        if *role == "lunar" {
            // Без отдельного лунного огня лунно-белое показание
            // отображается зелёной линзой (как и раньше)
            continue;
        }
        lamps.push(role);
    }
    lamps
}

fn role_index(lamps: &[&'static str], role: &str) -> Option<usize> {
    if let Some(index) = lamps.iter().position(|r| *r == role) {
        return Some(index);
    }
    // Лунно-белое показание без отдельной линзы — на зелёной;
    // «верхний жёлтый» без второй жёлтой линзы — на жёлтой.
    let fallback = match role {
        "lunar" => Some("green"),
        "yellow2" => Some("yellow"),
        _ => None,
    };
    fallback.and_then(|name| lamps.iter().position(|r| *r == name))
}

/// Активные и мигающий огни светофора для его показания.
pub fn signal_aspect_lamps(el: &Value) -> (Vec<usize>, Option<usize>) {
    let lamps = signal_lamp_kinds(el);
    let aspect = truthy_or(el, "aspect", "green");
    let (roles, blink_role) = aspect_lamps(&aspect);
    let mut active: Vec<usize> = Vec::new();
    for role in roles {
        if let Some(index) = role_index(&lamps, role) {
            if !active.contains(&index) {
                active.push(index);
            }
        }
    }
    let mut blink: Option<usize> = None;
    if let Some(role) = blink_role {
        blink = role_index(&lamps, role);
    }
    if py_truthy(el.get("blink")) && aspect != "off" && !active.is_empty() && blink.is_none() {
        blink = Some(active[0]);
    }
    (active, blink)
}

/// Запрещающее (закрытое) показание светофора.
pub fn signal_closed_lamps(el: &Value) -> Vec<usize> {
    let aspect = truthy_or(el, "aspect", "green");
    if aspect == "off" {
        return Vec::new();
    }
    let lamps = signal_lamp_kinds(el);
    let purpose = truthy_or(el, "purpose", "");
    let role = if SHUNT_PURPOSES.contains(&purpose.as_str()) {
        "blue"
    } else {
        "red"
    };
    match role_index(&lamps, role) {
        Some(index) => vec![index],
        None => Vec::new(),
    }
}

pub const CATALOG_JSON: &str = include_str!("../data/catalog.json");

pub fn catalog() -> Value {
    serde_json::from_str(CATALOG_JSON).expect("catalog.json должен быть корректным JSON")
}

pub fn element_types() -> Vec<Value> {
    catalog()["types"].as_array().cloned().unwrap_or_default()
}

pub fn element_spec(type_name: &str) -> Option<Value> {
    element_types()
        .into_iter()
        .find(|spec| spec["type"].as_str() == Some(type_name))
}

pub fn scheme_fields() -> Vec<Value> {
    catalog()["schemeFields"].as_array().cloned().unwrap_or_default()
}

pub fn route_fields() -> Vec<Value> {
    catalog()["routeFields"].as_array().cloned().unwrap_or_default()
}

pub fn scheme_defaults() -> Value {
    catalog()["schemeDefaults"].clone()
}

pub fn route_defaults() -> Value {
    catalog()["routeDefaults"].clone()
}

pub fn prop_default(type_name: &str, key: &str) -> Option<Value> {
    let spec = element_spec(type_name)?;
    let props = spec["props"].as_array()?;
    props
        .iter()
        .find(|p| p["key"].as_str() == Some(key))
        .map(|p| p["default"].clone())
}

pub fn field_default(fields: &[Value], key: &str) -> Option<Value> {
    fields
        .iter()
        .find(|p| p["key"].as_str() == Some(key))
        .map(|p| p["default"].clone())
}

pub fn option_values(field: &Value) -> Vec<String> {
    field["options"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|o| o["value"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}
