//! Каталог элементов путевой схемы.
//!
//! Единый источник истины переносится из `railway/catalog.py` и
//! `data/catalog.json`, чтобы фронтенд и серверная валидация
//! использовали одну и ту же схему свойств.

use serde_json::Value;

pub const GRID: f64 = 24.0;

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
