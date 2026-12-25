//! Нормализация и валидация JSON путевой схемы.

use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::catalog;
use crate::jsonutil::*;

pub const SCHEME_VERSION: i64 = 1;
pub const MAX_ELEMENTS: usize = 4000;
pub const MAX_ROUTES: usize = 400;
pub const MAX_PATH_POINTS: usize = 2000;
pub const MAX_SECTIONS: usize = 500;

pub fn new_id() -> String {
    Uuid::new_v4().simple().to_string()[..10].to_string()
}

fn clamp_num(value: &Value, spec: &Value, fallback: &Value) -> Value {
    let mut v = match value {
        Value::Number(n) => n.as_f64().unwrap_or_else(|| as_f64(fallback, 0.0)),
        Value::String(s) => s.trim().parse::<f64>().unwrap_or_else(|_| as_f64(fallback, 0.0)),
        _ => as_f64(fallback, 0.0),
    };
    if let Some(min) = spec.get("min").and_then(Value::as_f64) {
        if v < min {
            v = min;
        }
    }
    if let Some(max) = spec.get("max").and_then(Value::as_f64) {
        if v > max {
            v = max;
        }
    }
    let default_is_int = fallback
        .as_i64()
        .map(|d| (d as f64).fract() == 0.0)
        .unwrap_or(false);
    if default_is_int {
        int(v.round() as i64)
    } else {
        num(round_num(v, 3))
    }
}

pub fn coerce_props(type_name: &str, raw: &Value) -> Map<String, Value> {
    let Some(spec) = catalog::element_spec(type_name) else {
        return Map::new();
    };
    let empty = Map::new();
    let raw_obj = raw.as_object().unwrap_or(&empty);
    let mut out = Map::new();
    for p in spec["props"].as_array().into_iter().flatten() {
        let key = p["key"].as_str().unwrap_or_default();
        let default = p.get("default").cloned().unwrap_or(Value::Null);
        let value = raw_obj.get(key).unwrap_or(&default);
        let kind = p["type"].as_str().unwrap_or("");
        let coerced = match kind {
            "number" => clamp_num(value, p, &default),
            "bool" => Value::Bool(as_bool(value)),
            "select" => {
                let allowed = catalog::option_values(p);
                let s = value_to_string(value);
                if allowed.iter().any(|a| a == &s) {
                    Value::String(s)
                } else {
                    default
                }
            }
            "color" => {
                let s = value_to_string(value);
                if is_hex_color(&s) {
                    Value::String(s)
                } else {
                    default
                }
            }
            _ => Value::String(match value {
                Value::Null => String::new(),
                _ => truncate_chars(&value_to_string(value), 400),
            }),
        };
        out.insert(key.to_string(), coerced);
    }
    out
}

pub fn value_to_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

pub fn normalize_element(raw: &Value, seen_ids: &mut std::collections::HashSet<String>) -> Option<Value> {
    let raw_obj = raw.as_object()?;
    let type_name = raw_obj.get("type").and_then(Value::as_str)?;
    if catalog::element_spec(type_name).is_none() {
        return None;
    }
    let mut el_id = value_to_string(raw_obj.get("id").unwrap_or(&Value::Null));
    if !is_id(&el_id) || seen_ids.contains(&el_id) {
        loop {
            el_id = new_id();
            if !seen_ids.contains(&el_id) {
                break;
            }
        }
    }
    seen_ids.insert(el_id.clone());

    let x = raw_obj
        .get("x")
        .map(|v| parse_f64(Some(v), 0.0))
        .unwrap_or(0.0);
    let y = raw_obj
        .get("y")
        .map(|v| parse_f64(Some(v), 0.0))
        .unwrap_or(0.0);
    let mut element = Map::new();
    element.insert("id".into(), Value::String(el_id));
    element.insert("type".into(), Value::String(type_name.to_string()));
    element.insert("x".into(), num(round_num(x.clamp(-20000.0, 20000.0), 3)));
    element.insert("y".into(), num(round_num(y.clamp(-20000.0, 20000.0), 3)));
    for (k, v) in coerce_props(type_name, raw) {
        element.insert(k, v);
    }
    if type_name == "signal" {
        migrate_signal(&mut element, raw_obj);
    }
    Some(Value::Object(element))
}

/// Python-подобная проверка истинности значения JSON.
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

/// Переносит старую сигнализацию схем к типам и показаниям ИСИ.
fn migrate_signal(element: &mut Map<String, Value>, raw: &Map<String, Value>) {
    let legacy = match raw.get("purpose") {
        Some(v) if py_truthy(Some(v)) => value_to_string(v),
        _ => String::new(),
    };
    if let Some((purpose, aspect)) = catalog::legacy_purpose(&legacy) {
        element.insert("purpose".into(), Value::String(purpose.to_string()));
        let raw_aspect = match raw.get("aspect") {
            Some(v) if py_truthy(Some(v)) => value_to_string(v),
            _ => String::new(),
        };
        if raw_aspect.is_empty() || raw_aspect == "lunar" || raw_aspect == "off" {
            element.insert("aspect".into(), Value::String(aspect.to_string()));
        }
    }
}

pub fn normalize_route(raw: &Value, seen_ids: &mut std::collections::HashSet<String>) -> Option<Value> {
    let raw_obj = raw.as_object()?;
    let mut route_id = value_to_string(raw_obj.get("id").unwrap_or(&Value::Null));
    if !is_id(&route_id) || seen_ids.contains(&route_id) {
        loop {
            route_id = new_id();
            if !seen_ids.contains(&route_id) {
                break;
            }
        }
    }
    seen_ids.insert(route_id.clone());

    let mut route = Map::new();
    route.insert("id".into(), Value::String(route_id.clone()));
    route.insert(
        "auto".into(),
        Value::Bool(as_bool(raw_obj.get("auto").unwrap_or(&Value::Bool(false)))),
    );
    for field in catalog::route_fields() {
        let key = field["key"].as_str().unwrap_or_default();
        let default = field.get("default").cloned().unwrap_or(Value::Null);
        let value = raw_obj.get(key).unwrap_or(&default);
        if field["type"].as_str() == Some("select") {
            let allowed = catalog::option_values(&field);
            let s = value_to_string(value);
            let selected = if allowed.iter().any(|a| a == &s) {
                Value::String(s)
            } else {
                default
            };
            route.insert(key.to_string(), selected);
        } else {
            let s = match value {
                Value::Null => String::new(),
                _ => truncate_chars(&value_to_string(value), 400),
            };
            route.insert(key.to_string(), Value::String(s));
        }
    }

    for key in ["signal", "toSignal", "signalLabel"] {
        let s = value_to_string(raw_obj.get(key).unwrap_or(&Value::Null));
        let v = if is_id(&s) || key == "signalLabel" { s } else { String::new() };
        route.insert(key.to_string(), Value::String(v));
    }
    let label = route
        .get("signalLabel")
        .and_then(Value::as_str)
        .map(|s| truncate_chars(s, 40))
        .unwrap_or_default();
    route.insert("signalLabel".into(), Value::String(label));

    let mut switches = Vec::new();
    if let Some(items) = raw_obj.get("switches").and_then(Value::as_array) {
        for item in items.iter().take(200) {
            let Some(obj) = item.as_object() else { continue };
            let element_id = value_to_string(obj.get("id").unwrap_or(&Value::Null));
            if !is_id(&element_id) {
                continue;
            }
            let pos = if obj.get("pos").and_then(Value::as_str) == Some("minus") {
                "minus"
            } else {
                "plus"
            };
            switches.push(json!({"id": element_id, "pos": pos}));
        }
    }
    route.insert("switches".into(), Value::Array(switches));

    let mut hostile: Vec<String> = Vec::new();
    if let Some(items) = raw_obj.get("hostile").and_then(Value::as_array) {
        for item in items.iter().take(200) {
            let s = value_to_string(item);
            if is_id(&s) && s != route_id && !hostile.contains(&s) {
                hostile.push(s);
            }
        }
    }
    route.insert(
        "hostile".into(),
        Value::Array(hostile.into_iter().map(Value::String).collect()),
    );

    let mut sections: Vec<String> = Vec::new();
    if let Some(items) = raw_obj.get("sections").and_then(Value::as_array) {
        for item in items.iter().take(MAX_SECTIONS) {
            let s = truncate_chars(&value_to_string(item), 300);
            if !s.is_empty() && !sections.contains(&s) {
                sections.push(s);
            }
        }
    }
    route.insert(
        "sections".into(),
        Value::Array(sections.into_iter().map(Value::String).collect()),
    );

    let mut path = Vec::new();
    if let Some(points) = raw_obj.get("path").and_then(Value::as_array) {
        for point in points.iter().take(MAX_PATH_POINTS) {
            let Some(arr) = point.as_array() else { continue };
            if arr.len() < 2 {
                continue;
            }
            let x = parse_f64(arr.first(), 0.0);
            let y = parse_f64(arr.get(1), 0.0);
            path.push(json!([round_num(x, 2), round_num(y, 2)]));
        }
    }
    route.insert("path".into(), Value::Array(path));
    let length = raw_obj
        .get("length")
        .map(|v| as_f64(v, 0.0))
        .unwrap_or(0.0);
    route.insert("length".into(), num(round_num(length, 2)));
    Some(Value::Object(route))
}

pub fn normalize_scheme(raw: &Value) -> Value {
    let empty = Map::new();
    let raw_obj = raw.as_object().unwrap_or(&empty);
    let raw_meta = raw_obj
        .get("meta")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut meta = Map::new();
    for field in catalog::scheme_fields() {
        let key = field["key"].as_str().unwrap_or_default();
        let default = field.get("default").cloned().unwrap_or(Value::Null);
        let value = raw_meta.get(key).unwrap_or(&default);
        let coerced = if field["type"].as_str() == Some("number") {
            clamp_num(value, &field, &default)
        } else {
            Value::String(match value {
                Value::Null => String::new(),
                _ => truncate_chars(&value_to_string(value), 400),
            })
        };
        meta.insert(key.to_string(), coerced);
    }
    let title_empty = meta
        .get("title")
        .and_then(Value::as_str)
        .map(|s| s.is_empty())
        .unwrap_or(true);
    if title_empty {
        let default_title = catalog::scheme_defaults()["title"].clone();
        meta.insert("title".into(), default_title);
    }

    let mut elements = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(items) = raw_obj.get("elements").and_then(Value::as_array) {
        for item in items.iter().take(MAX_ELEMENTS) {
            if let Some(el) = normalize_element(item, &mut seen) {
                elements.push(el);
            }
        }
    }

    let raw_view = raw_obj
        .get("view")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let view = json!({
        "grid": as_bool(raw_view.get("grid").unwrap_or(&Value::Bool(true))),
        "x": round_num(parse_f64(raw_view.get("x"), 0.0), 2),
        "y": round_num(parse_f64(raw_view.get("y"), 0.0), 2),
        "zoom": round_num(parse_f64(raw_view.get("zoom"), 1.0).clamp(0.2, 4.0), 3),
    });

    let mut routes = Vec::new();
    let mut seen_routes = std::collections::HashSet::new();
    if let Some(items) = raw_obj.get("routes").and_then(Value::as_array) {
        for item in items.iter().take(MAX_ROUTES) {
            if let Some(route) = normalize_route(item, &mut seen_routes) {
                routes.push(route);
            }
        }
    }

    let mut hidden_routes = Vec::new();
    if let Some(items) = raw_obj.get("hiddenRoutes").and_then(Value::as_array) {
        for item in items.iter().take(400) {
            let s = truncate_chars(&value_to_string(item), 200);
            if !s.is_empty() && !hidden_routes.contains(&s) {
                hidden_routes.push(s);
            }
        }
    }

    let mut section_names = Map::new();
    if let Some(names) = raw_obj.get("sectionNames").and_then(Value::as_object) {
        for (key, value) in names.iter().take(MAX_SECTIONS) {
            let name = value_to_string(value).trim().chars().take(40).collect::<String>();
            if !name.is_empty() {
                section_names.insert(truncate_chars(key, 300), Value::String(name));
            }
        }
    }

    json!({
        "version": SCHEME_VERSION,
        "meta": Value::Object(meta),
        "view": view,
        "elements": elements,
        "routes": routes,
        "hiddenRoutes": hidden_routes,
        "sectionNames": Value::Object(section_names),
    })
}

pub fn blank_scheme(title: Option<&str>) -> Value {
    let mut meta = catalog::scheme_defaults();
    if let Some(obj) = meta.as_object_mut() {
        let title = title.unwrap_or("Новая схема станции");
        obj.insert("title".into(), Value::String(title.to_string()));
    }
    normalize_scheme(&json!({
        "meta": meta,
        "elements": [],
        "routes": [],
        "hiddenRoutes": [],
        "sectionNames": {},
    }))
}

pub fn make_element(type_name: &str, x: f64, y: f64, props: Value) -> Value {
    let mut element = Map::new();
    element.insert("id".into(), Value::String(new_id()));
    element.insert("type".into(), Value::String(type_name.to_string()));
    element.insert("x".into(), num(x));
    element.insert("y".into(), num(y));
    for (k, v) in coerce_props(type_name, &props) {
        element.insert(k, v);
    }
    Value::Object(element)
}
