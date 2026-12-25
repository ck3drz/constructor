//! Проверка схемы и ведомости (точный перенос railway/reports.py).

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::catalog::catalog;
use crate::geometry as geo;
use crate::geometry::P;
use crate::jsonutil::*;
use crate::routes;

const KIND_MAIN: &str = "Главный путь";
const KIND_STATION: &str = "Станционный путь";
const KIND_SIDING: &str = "Соединительный путь";
const KIND_ACCESS: &str = "Подъездной путь";
const KIND_DEADEND: &str = "Тупик / вытяжной";

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "main" => KIND_MAIN,
        "station" => KIND_STATION,
        "siding" => KIND_SIDING,
        "access" => KIND_ACCESS,
        "deadend" => KIND_DEADEND,
        _ => "—",
    }
}

fn aspect_label(aspect: &str) -> &'static str {
    match aspect {
        "green" => "Один зелёный огонь",
        "yellow_blink" => "Один жёлтый мигающий огонь",
        "yellow" => "Один жёлтый огонь",
        "two_yellow_blink" => "Два жёлтых огня, верхний мигающий",
        "two_yellow" => "Два жёлтых огня",
        "red" => "Один красный огонь",
        "lunar" => "Один лунно-белый огонь",
        "lunar_blink" => "Один лунно-белый мигающий огонь (пригласительный)",
        "blue" => "Один синий огонь",
        "green_blink" => "Один зелёный мигающий огонь",
        "green_yellow" => "Один зелёный и один жёлтый огни",
        "off" => "Погашен",
        _ => "—",
    }
}

fn is_rail_type(t: &str) -> bool {
    matches!(t, "track" | "switch" | "crossing" | "bumper")
}

fn is_crossing_check_type(t: &str) -> bool {
    matches!(t, "track" | "switch" | "bumper")
}

fn segment_cross(p1: P, p2: P, p3: P, p4: P) -> Option<(f64, f64, P)> {
    let (x1, y1) = p1;
    let (x2, y2) = p2;
    let (x3, y3) = p3;
    let (x4, y4) = p4;
    let det = (x2 - x1) * (y4 - y3) - (y2 - y1) * (x4 - x3);
    if det.abs() < 1e-9 {
        return None;
    }
    let t = ((x3 - x1) * (y4 - y3) - (y3 - y1) * (x4 - x3)) / det;
    let u = ((x3 - x1) * (y2 - y1) - (y3 - y1) * (x2 - x1)) / det;
    if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
        return Some((t, u, (x1 + t * (x2 - x1), y1 + t * (y2 - y1))));
    }
    None
}

/// Пересечения путей «внутри» отрезков — без стрелки и крестовины.
/// Возвращает пары элементов и точку пересечения: `(el_a, el_b, point)`.
pub fn find_rail_crossings(elements: &[Value]) -> Vec<Value> {
    let mut segments: Vec<(&Value, P, P)> = Vec::new();
    for el in elements {
        let t = el.get("type").and_then(Value::as_str).unwrap_or("");
        if !is_crossing_check_type(t) {
            continue;
        }
        for line in geo::rail_lines(el) {
            for pair in line.windows(2) {
                let a = pair[0];
                let b = pair[1];
                if (b.0 - a.0).hypot(b.1 - a.1) > 1e-6 {
                    segments.push((el, a, b));
                }
            }
        }
    }

    let mut found = Vec::new();
    for i in 0..segments.len() {
        for j in (i + 1)..segments.len() {
            let (el_a, a1, a2) = segments[i];
            let (el_b, b1, b2) = segments[j];
            if get_str(el_a, "id") == get_str(el_b, "id") {
                continue;
            }
            let Some((t, u, point)) = segment_cross(a1, a2, b1, b2) else {
                continue;
            };
            let eps = 1e-6;
            if eps < t && t < 1.0 - eps && eps < u && u < 1.0 - eps {
                found.push(json!({
                    "a": el_a.get("id").cloned().unwrap_or(Value::Null),
                    "b": el_b.get("id").cloned().unwrap_or(Value::Null),
                    "x": point.0,
                    "y": point.1,
                }));
            }
        }
    }
    found
}

/// Естественная сортировка строк с числами: 2 < 10.
pub fn natural_key(value: &str) -> Vec<NaturalPart> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut is_digit_run = false;
    for ch in value.chars() {
        let digit = ch.is_ascii_digit();
        if current.is_empty() || digit == is_digit_run {
            current.push(ch);
            is_digit_run = digit;
        } else {
            parts.push(make_part(&current));
            current.clear();
            current.push(ch);
            is_digit_run = digit;
        }
    }
    if !current.is_empty() {
        parts.push(make_part(&current));
    }
    parts
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum NaturalPart {
    Num(i64),
    Text(String),
}

fn make_part(s: &str) -> NaturalPart {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
        NaturalPart::Num(s.parse::<i64>().unwrap_or(0))
    } else {
        NaturalPart::Text(s.to_lowercase())
    }
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let pa = natural_key(a);
    let pb = natural_key(b);
    pa.cmp(&pb)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key(pub i64, pub i64);

fn key_of(x: f64, y: f64) -> Key {
    Key((round_num(x, 3) * 1000.0).round() as i64, (round_num(y, 3) * 1000.0).round() as i64)
}

fn point_segment_distance(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = bx - ax;
    let dy = by - ay;
    let length_sq = dx * dx + dy * dy;
    if length_sq <= 1e-12 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / length_sq).clamp(0.0, 1.0);
    (px - (ax + t * dx)).hypot(py - (ay + t * dy))
}

/// Карта: координата порта -> список (id элемента, имя порта).
pub fn port_index(elements: &[Value]) -> HashMap<Key, Vec<(String, String)>> {
    let mut index: HashMap<Key, Vec<(String, String)>> = HashMap::new();
    for el in elements {
        let t = el.get("type").and_then(Value::as_str).unwrap_or("");
        if !is_rail_type(t) {
            continue;
        }
        let id = get_str(el, "id");
        for port in geo::ports(el) {
            let x = get_f64(&port, "x", 0.0);
            let y = get_f64(&port, "y", 0.0);
            let name = get_str(&port, "name");
            index.entry(key_of(x, y)).or_default().push((id.clone(), name));
        }
    }
    index
}

/// Координаты портов, которые стыкуются с другим элементом.
pub fn connected_ports(elements: &[Value]) -> HashSet<Key> {
    let index = port_index(elements);
    let mut connected: HashSet<Key> = HashSet::new();
    for (coord, items) in &index {
        let ids: HashSet<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
        if ids.len() > 1 {
            connected.insert(*coord);
        }
    }

    if elements.len() <= 600 {
        let mut lines: Vec<(String, Vec<P>)> = Vec::new();
        for el in elements {
            let t = el.get("type").and_then(Value::as_str).unwrap_or("");
            if !is_rail_type(t) {
                continue;
            }
            let id = get_str(el, "id");
            for line in geo::rail_lines(el) {
                if line.len() >= 2 {
                    lines.push((id.clone(), line));
                }
            }
        }
        for (coord, items) in &index {
            if connected.contains(coord) {
                continue;
            }
            let ids: HashSet<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
            for (el_id, line) in &lines {
                if ids.contains(el_id.as_str()) {
                    continue;
                }
                let (cx, cy) = (coord.0 as f64 / 1000.0, coord.1 as f64 / 1000.0);
                let hit = line.windows(2).any(|pair| {
                    point_segment_distance(cx, cy, pair[0].0, pair[0].1, pair[1].0, pair[1].1)
                        < 0.05
                });
                if hit {
                    connected.insert(*coord);
                    break;
                }
            }
        }
    }
    connected
}

fn elements_of(scheme: &Value) -> Vec<Value> {
    scheme
        .get("elements")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn routes_of(scheme: &Value) -> Vec<Value> {
    scheme
        .get("routes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn fmt_g(value: f64) -> String {
    // Приближение Python-формата `{:g}` для координат
    let rounded = round_num(value, 6);
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{}", rounded).trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn el_trimmed(el: &Value, key: &str) -> String {
    match el.get(key) {
        Some(Value::Null) | None => String::new(),
        Some(v) => value_to_string(v).trim().to_string(),
    }
}

// --------------------------------------------------------------------------
// Проверка схемы
// --------------------------------------------------------------------------

/// Возвращает список замечаний: `{level, message, ids}`.
pub fn validate(scheme: &Value) -> Vec<Value> {
    let elements = elements_of(scheme);
    let mut issues: Vec<Value> = Vec::new();

    if elements.is_empty() {
        return vec![json!({
            "level": "info",
            "message": "Схема пуста — добавьте пути и стрелки.",
            "ids": []
        })];
    }

    let switches: Vec<&Value> = elements
        .iter()
        .filter(|e| e.get("type").and_then(Value::as_str) == Some("switch"))
        .collect();
    let tracks: Vec<&Value> = elements
        .iter()
        .filter(|e| e.get("type").and_then(Value::as_str) == Some("track"))
        .collect();
    let signals: Vec<&Value> = elements
        .iter()
        .filter(|e| e.get("type").and_then(Value::as_str) == Some("signal"))
        .collect();

    // --- стрелочные переводы ---
    let mut numbers: HashMap<String, Vec<&Value>> = HashMap::new();
    for el in &switches {
        let num = el_trimmed(el, "number");
        if num.is_empty() {
            issues.push(json!({
                "level": "warning",
                "message": format!(
                    "У стрелки в точке ({}; {}) не указан номер.",
                    fmt_g(get_f64(el, "x", 0.0)),
                    fmt_g(get_f64(el, "y", 0.0))
                ),
                "ids": [el.get("id").cloned().unwrap_or(Value::Null)]
            }));
        } else {
            numbers.entry(num).or_default().push(*el);
        }
    }
    for (num, group) in &numbers {
        if group.len() > 1 {
            let ids: Vec<Value> = group
                .iter()
                .map(|e| e.get("id").cloned().unwrap_or(Value::Null))
                .collect();
            issues.push(json!({
                "level": "error",
                "message": format!("Номер стрелки «{}» повторяется ({} раза).", num, group.len()),
                "ids": ids
            }));
        }
    }

    // --- номера путей ---
    let mut labels: HashMap<String, Vec<&Value>> = HashMap::new();
    for el in &tracks {
        let label = el_trimmed(el, "label");
        if !label.is_empty() {
            labels.entry(label).or_default().push(*el);
        }
    }
    for (label, group) in &labels {
        if group.len() > 1 {
            let ids: Vec<Value> = group
                .iter()
                .map(|e| e.get("id").cloned().unwrap_or(Value::Null))
                .collect();
            issues.push(json!({
                "level": "warning",
                "message": format!(
                    "Номер пути «{}» указан у {} отрезков — проверьте, что это один путь.",
                    label,
                    group.len()
                ),
                "ids": ids
            }));
        }
    }
    let unnamed_tracks: Vec<&Value> = tracks
        .iter()
        .filter(|e| el_trimmed(e, "label").is_empty())
        .copied()
        .collect();
    if !unnamed_tracks.is_empty() {
        let ids: Vec<Value> = unnamed_tracks
            .iter()
            .take(20)
            .map(|e| e.get("id").cloned().unwrap_or(Value::Null))
            .collect();
        issues.push(json!({
            "level": "info",
            "message": format!("Без номера: {} отрезков пути.", unnamed_tracks.len()),
            "ids": ids
        }));
    }

    if !tracks
        .iter()
        .any(|e| e.get("kind").and_then(Value::as_str) == Some("main"))
    {
        issues.push(json!({
            "level": "warning",
            "message": "На схеме нет ни одного главного пути.",
            "ids": []
        }));
    }

    // --- связность путевого развития ---
    let connected = connected_ports(&elements);
    let mut hanging: Vec<(&Value, String)> = Vec::new();
    for el in &elements {
        let t = el.get("type").and_then(Value::as_str).unwrap_or("");
        if !is_rail_type(t) {
            continue;
        }
        for port in geo::ports(el) {
            let x = get_f64(&port, "x", 0.0);
            let y = get_f64(&port, "y", 0.0);
            if !connected.contains(&key_of(x, y)) {
                hanging.push((el, get_str(&port, "name")));
            }
        }
    }
    if !hanging.is_empty() {
        let mut by_element: HashMap<String, Vec<String>> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for (el, name) in &hanging {
            let id = get_str(el, "id");
            if !by_element.contains_key(&id) {
                order.push(id.clone());
            }
            by_element.entry(id).or_default().push(name.clone());
        }
        let types: HashMap<String, String> = elements
            .iter()
            .map(|e| (get_str(e, "id"), get_str(e, "type")))
            .collect();
        let broken_switches: Vec<String> = order
            .iter()
            .filter(|eid| types.get(eid.as_str()).map(|t| t == "switch").unwrap_or(false))
            .cloned()
            .collect();
        if !broken_switches.is_empty() {
            let ids: Vec<Value> = broken_switches.iter().cloned().map(Value::String).collect();
            issues.push(json!({
                "level": "warning",
                "message": format!(
                    "У {} стрелок есть неподключённые концы — пути не сходятся в узлах.",
                    broken_switches.len()
                ),
                "ids": ids
            }));
        }
        let others: Vec<String> = order
            .iter()
            .filter(|eid| !broken_switches.contains(eid))
            .cloned()
            .collect();
        let free_ends: usize = others
            .iter()
            .map(|eid| by_element.get(eid).map(|v| v.len()).unwrap_or(0))
            .sum();
        if free_ends > 0 {
            let ids: Vec<Value> = others
                .iter()
                .take(30)
                .cloned()
                .map(Value::String)
                .collect();
            issues.push(json!({
                "level": "info",
                "message": format!(
                    "Свободных (неподключённых) концов путей: {}. Это нормально для перегона и тупиков.",
                    free_ends
                ),
                "ids": ids
            }));
        }
    }

    // --- пересечения путей без крестовины ---
    if elements.len() <= 400 {
        let crossings = find_rail_crossings(&elements);
        if !crossings.is_empty() {
            let mut ids: Vec<Value> = Vec::new();
            for c in &crossings {
                for key in ["a", "b"] {
                    if let Some(id) = c.get(key) {
                        if !ids.iter().any(|x| x == id) {
                            ids.push(id.clone());
                        }
                    }
                }
            }
            issues.push(json!({
                "level": "warning",
                "message": format!(
                    "Пути пересекаются в {} месте без глухого пересечения — поставьте «Глухое пересечение» или разведите стрелки по горизонтали.",
                    crossings.len()
                ),
                "ids": ids
            }));
        }
    }

    // --- светофоры ---
    let mut liters: HashMap<String, Vec<&Value>> = HashMap::new();
    for el in &signals {
        let liter = el_trimmed(el, "label");
        if liter.is_empty() {
            issues.push(json!({
                "level": "warning",
                "message": format!(
                    "У светофора в точке ({}; {}) не указан литер.",
                    fmt_g(get_f64(el, "x", 0.0)),
                    fmt_g(get_f64(el, "y", 0.0))
                ),
                "ids": [el.get("id").cloned().unwrap_or(Value::Null)]
            }));
        } else {
            liters.entry(liter).or_default().push(*el);
        }
    }
    for (liter, group) in &liters {
        if group.len() > 1 {
            let ids: Vec<Value> = group
                .iter()
                .map(|e| e.get("id").cloned().unwrap_or(Value::Null))
                .collect();
            issues.push(json!({
                "level": "error",
                "message": format!("Литер светофора «{}» повторяется ({} раза).", liter, group.len()),
                "ids": ids
            }));
        }
    }

    if signals.is_empty() {
        issues.push(json!({
            "level": "info",
            "message": "На схеме нет светофоров — расставьте входные, выходные и маневровые.",
            "ids": []
        }));
    }

    // --- логическая модель: привязка светофоров и маршруты ---
    issues.extend(routes::validate_routes(scheme));
    issues.extend(routes::validate_sections(scheme));

    issues.sort_by_key(|i| match i.get("level").and_then(Value::as_str) {
        Some("error") => 0,
        Some("warning") => 1,
        Some("info") => 2,
        _ => 3,
    });
    issues
}

// --------------------------------------------------------------------------
// Ведомости
// --------------------------------------------------------------------------

/// Ведомость стрелочных переводов.
pub fn switch_table(scheme: &Value) -> Vec<Value> {
    let mut rows: Vec<Value> = Vec::new();
    for el in elements_of(scheme) {
        if el.get("type").and_then(Value::as_str) != Some("switch") {
            continue;
        }
        let number = match el.get("number") {
            Some(Value::Null) | None => "—".to_string(),
            Some(v) => {
                let s = value_to_string(v);
                if s.is_empty() {
                    "—".to_string()
                } else {
                    s
                }
            }
        };
        let kind = match el.get("kind").and_then(Value::as_str) {
            Some("symmetric") => "Симметричный",
            Some("cross") => "Перекрёстный",
            Some("ordinary") | None => "Обыкновенный",
            _ => "Обыкновенный",
        };
        rows.push(json!({
            "number": number,
            "kind": kind,
            "mark": el.get("mark").cloned().unwrap_or(json!("")),
            "hand": if el.get("hand").and_then(Value::as_str) == Some("right") { "Правая" } else { "Левая" },
            "branch": if el.get("branch").and_then(Value::as_str) == Some("down") { "Вниз" } else { "Вверх" },
            "x": el.get("x").cloned().unwrap_or(Value::Null),
            "y": el.get("y").cloned().unwrap_or(Value::Null),
        }));
    }
    rows.sort_by(|a, b| natural_cmp(&get_str(a, "number"), &get_str(b, "number")));
    rows
}

fn scale_of(scheme: &Value) -> f64 {
    let meta = scheme.get("meta");
    match meta {
        Some(m) => {
            let v = m.get("scale");
            match v {
                Some(Value::Null) | None => 5.0,
                Some(val) => {
                    let s = as_f64(val, 5.0);
                    if s == 0.0 {
                        5.0
                    } else {
                        s
                    }
                }
            }
        }
        None => 5.0,
    }
}

/// Ведомость путей с длиной в клетках и метрах.
pub fn track_table(scheme: &Value) -> Vec<Value> {
    let scale = scale_of(scheme);
    let mut rows: Vec<Value> = Vec::new();
    for el in elements_of(scheme) {
        if el.get("type").and_then(Value::as_str) != Some("track") {
            continue;
        }
        let length = get_f64(&el, "len", 0.0);
        let label = match el.get("label") {
            Some(Value::Null) | None => "—".to_string(),
            Some(v) => {
                let s = value_to_string(v);
                if s.is_empty() {
                    "—".to_string()
                } else {
                    s
                }
            }
        };
        let kind = kind_label(el.get("kind").and_then(Value::as_str).unwrap_or(""));
        rows.push(json!({
            "label": label,
            "kind": kind,
            "cells": round_num(length, 1),
            "meters": round_num(length * scale, 1),
            "x": el.get("x").cloned().unwrap_or(Value::Null),
            "y": el.get("y").cloned().unwrap_or(Value::Null),
        }));
    }
    rows.sort_by(|a, b| {
        let ay = get_f64(a, "y", 0.0);
        let by = get_f64(b, "y", 0.0);
        ay.partial_cmp(&by)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                get_f64(a, "x", 0.0)
                    .partial_cmp(&get_f64(b, "x", 0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    rows
}

fn track_label(element: &Value) -> String {
    let v = geo::prop(element, "label", Some(json!("")));
    let label = if v.is_null() {
        String::new()
    } else {
        value_to_string(&v)
    };
    let label = label.trim().to_string();
    if label.is_empty() {
        "без номера".to_string()
    } else {
        label
    }
}

fn cumulative(points: &[P]) -> Vec<f64> {
    let mut out = vec![0.0];
    for pair in points.windows(2) {
        let d = (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1);
        let last = *out.last().unwrap_or(&0.0);
        out.push(last + d);
    }
    out
}

fn project(points: &[P], cum: &[f64], point: P) -> (f64, f64) {
    let mut best = (0.0_f64, f64::INFINITY);
    for i in 0..points.len().saturating_sub(1) {
        let a = points[i];
        let b = points[i + 1];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let length_sq = dx * dx + dy * dy;
        let mut t = if length_sq <= 1e-12 {
            0.0
        } else {
            ((point.0 - a.0) * dx + (point.1 - a.1) * dy) / length_sq
        };
        t = t.clamp(0.0, 1.0);
        let q = (a.0 + t * dx, a.1 + t * dy);
        let d = (point.0 - q.0).hypot(point.1 - q.1);
        if d < best.1 {
            best = (cum.get(i).copied().unwrap_or(0.0) + t * length_sq.sqrt(), d);
        }
    }
    best
}

/// Определяет путь, к которому логически относится светофор
/// (локальная копия `routes.resolve_signal_track`, как в Python-отчётах).
fn resolve_signal_track(elements: &[Value], signal: &Value) -> Value {
    let point = (get_f64(signal, "x", 0.0), get_f64(signal, "y", 0.0));
    let manual_val = geo::prop(signal, "track", Some(json!("")));
    let manual = if manual_val.is_null() {
        String::new()
    } else {
        value_to_string(&manual_val).trim().to_string()
    };

    let mut best: Option<(f64, &Value)> = None;
    for el in elements {
        if el.get("type").and_then(Value::as_str) != Some("track") {
            continue;
        }
        let mut distance = f64::INFINITY;
        for line in geo::rail_lines(el) {
            if line.len() < 2 {
                continue;
            }
            let cum = cumulative(&line);
            let (_, d) = project(&line, &cum, point);
            if d < distance {
                distance = d;
            }
        }
        if best.is_none() || distance < best.unwrap().0 {
            best = Some((distance, el));
        }
    }

    if !manual.is_empty() {
        return json!({
            "label": manual,
            "elementId": best.map(|(_, el)| get_str(el, "id")).unwrap_or_default(),
            "manual": true,
            "distance": best.map(|(d, _)| round_num(d, 3)),
            "autoLabel": best.map(|(_, el)| track_label(el)).unwrap_or_default(),
        });
    }
    if let Some((distance, el)) = best {
        let label = track_label(el);
        return json!({
            "label": label,
            "elementId": get_str(el, "id"),
            "manual": false,
            "distance": round_num(distance, 3),
            "autoLabel": label,
        });
    }
    json!({
        "label": "",
        "elementId": "",
        "manual": false,
        "distance": Value::Null,
        "autoLabel": "",
    })
}

/// Ведомость светофоров с логической привязкой к путям.
pub fn signal_table(scheme: &Value) -> Vec<Value> {
    let mut rows: Vec<Value> = Vec::new();
    let elements = elements_of(scheme);
    let mut routes_by_signal: HashMap<String, Vec<Value>> = HashMap::new();
    for route in routes_of(scheme) {
        let sig = value_to_string(route.get("signal").unwrap_or(&Value::Null));
        routes_by_signal.entry(sig).or_default().push(route);
    }

    for el in &elements {
        if el.get("type").and_then(Value::as_str) != Some("signal") {
            continue;
        }
        let binding = resolve_signal_track(&elements, el);
        let eid = get_str(el, "id");
        let used = routes_by_signal.get(&eid).cloned().unwrap_or_default();
        let label = match el.get("label") {
            Some(Value::Null) | None => "—".to_string(),
            Some(v) => {
                let s = value_to_string(v);
                if s.is_empty() {
                    "—".to_string()
                } else {
                    s
                }
            }
        };
        let purpose = match el.get("purpose") {
            Some(Value::Null) | None => "выходной".to_string(),
            Some(v) => {
                let s = value_to_string(v);
                if s.is_empty() {
                    "выходной".to_string()
                } else {
                    s
                }
            }
        };
        let kind = if el.get("kind").and_then(Value::as_str) == Some("mast") {
            "Мачтовый"
        } else {
            "Карликовый"
        };
        let aspect = aspect_label(el.get("aspect").and_then(Value::as_str).unwrap_or(""));
        let face = if el.get("face").and_then(Value::as_str) == Some("left") {
            "Влево"
        } else {
            "Вправо"
        };
        let track = match binding.get("label").and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => "—".to_string(),
        };
        let manual = as_bool(binding.get("manual").unwrap_or(&Value::Bool(false)));
        let mut route_numbers: Vec<String> = used
            .iter()
            .map(|r| match r.get("number") {
                Some(v) => value_to_string(v),
                None => String::new(),
            })
            .collect();
        route_numbers.sort_by(|a, b| {
            a.len().cmp(&b.len()).then_with(|| a.cmp(b))
        });
        rows.push(json!({
            "id": eid,
            "label": label,
            "purpose": purpose,
            "kind": kind,
            "aspect": aspect,
            "face": face,
            "track": track,
            "trackAuto": !manual,
            "routes": route_numbers.join(", "),
            "x": el.get("x").cloned().unwrap_or(Value::Null),
            "y": el.get("y").cloned().unwrap_or(Value::Null),
        }));
    }
    rows.sort_by(|a, b| {
        get_str(a, "track")
            .cmp(&get_str(b, "track"))
            .then_with(|| {
                get_f64(a, "x", 0.0)
                    .partial_cmp(&get_f64(b, "x", 0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    rows
}

/// Сводка по схеме для верхней панели и отчёта.
pub fn summary(scheme: &Value) -> Value {
    let elements = elements_of(scheme);
    let mut by_type: HashMap<String, i64> = HashMap::new();
    for el in &elements {
        let t = get_str(el, "type");
        *by_type.entry(t).or_insert(0) += 1;
    }

    let scale = scale_of(scheme);
    let main_tracks: Vec<&Value> = elements
        .iter()
        .filter(|e| {
            e.get("type").and_then(Value::as_str) == Some("track")
                && e.get("kind").and_then(Value::as_str) == Some("main")
        })
        .collect();
    let station_tracks: Vec<&Value> = elements
        .iter()
        .filter(|e| {
            e.get("type").and_then(Value::as_str) == Some("track")
                && e.get("kind").and_then(Value::as_str) == Some("station")
        })
        .collect();

    let unique_count = |list: &[&Value]| -> usize {
        let mut set: HashSet<String> = HashSet::new();
        for e in list {
            let key = match e.get("label") {
                Some(Value::Null) | None => get_str(e, "id"),
                Some(v) => {
                    let s = value_to_string(v);
                    if s.is_empty() {
                        get_str(e, "id")
                    } else {
                        s
                    }
                }
            };
            set.insert(key);
        }
        set.len()
    };
    let glavnyh = unique_count(&main_tracks);
    let stationnyh = unique_count(&station_tracks);

    let issues = validate(scheme);

    let mut by_type_label = serde_json::Map::new();
    let cat = catalog();
    let types = cat.get("types").and_then(Value::as_array);
    if let Some(types) = types {
        for t in types {
            if let Some(label) = t.get("label").and_then(Value::as_str) {
                let tname = t.get("type").and_then(Value::as_str).unwrap_or("");
                if let Some(n) = by_type.get(tname) {
                    by_type_label.insert(label.to_string(), json!(*n));
                }
            }
        }
    }

    let mut by_type_json = serde_json::Map::new();
    for (k, v) in &by_type {
        by_type_json.insert(k.clone(), json!(*v));
    }

    let total_len = geo::total_length_units(&elements);
    json!({
        "total": elements.len(),
        "byType": Value::Object(by_type_json),
        "byTypeLabel": Value::Object(by_type_label),
        "switches": by_type.get("switch").copied().unwrap_or(0),
        "signals": by_type.get("signal").copied().unwrap_or(0),
        "mainTracks": glavnyh,
        "stationTracks": stationnyh,
        "totalCells": round_num(total_len, 1),
        "totalMeters": round_num(total_len * scale, 1),
        "routes": routes_of(scheme).len(),
        "errors": issues.iter().filter(|i| i.get("level").and_then(Value::as_str) == Some("error")).count(),
        "warnings": issues.iter().filter(|i| i.get("level").and_then(Value::as_str) == Some("warning")).count(),
    })
}

/// Сводка по маршрутам: поездные/маневровые, приём/отправление.
pub fn route_summary(scheme: &Value) -> Value {
    let routes_list = routes_of(scheme);
    let mut by_kind: HashMap<String, i64> = HashMap::new();
    let mut by_type: HashMap<String, i64> = HashMap::new();
    for route in &routes_list {
        let kind = match route.get("kind") {
            Some(Value::Null) | None => "train".to_string(),
            Some(v) => {
                let s = value_to_string(v);
                if s.is_empty() {
                    "train".to_string()
                } else {
                    s
                }
            }
        };
        *by_kind.entry(kind).or_insert(0) += 1;
        let rtype = match route.get("type") {
            Some(Value::Null) | None => "receive".to_string(),
            Some(v) => {
                let s = value_to_string(v);
                if s.is_empty() {
                    "receive".to_string()
                } else {
                    s
                }
            }
        };
        *by_type.entry(rtype).or_insert(0) += 1;
    }
    let sections = routes::build_sections(scheme);
    let mut switches_ids: HashSet<String> = HashSet::new();
    let mut section_keys: HashSet<String> = HashSet::new();
    for route in &routes_list {
        if let Some(items) = route.get("switches").and_then(Value::as_array) {
            for item in items {
                switches_ids.insert(value_to_string(item.get("id").unwrap_or(&Value::Null)));
            }
        }
        if let Some(items) = route.get("sections").and_then(Value::as_array) {
            for key in items {
                section_keys.insert(value_to_string(key));
            }
        }
    }
    let mut by_type_json = serde_json::Map::new();
    for (k, v) in &by_type {
        by_type_json.insert(k.clone(), json!(*v));
    }
    json!({
        "total": routes_list.len(),
        "train": by_kind.get("train").copied().unwrap_or(0),
        "shunting": by_kind.get("shunting").copied().unwrap_or(0),
        "byType": Value::Object(by_type_json),
        "hostilePairs": routes::hostility_pairs(scheme).len(),
        "switchesInRoutes": switches_ids.len(),
        "sections": sections.len(),
        "sectionsInRoutes": section_keys.len(),
    })
}

/// Полный отчёт: сводка, замечания, ведомости и таблицы зависимости.
pub fn full_report(scheme: &Value) -> Value {
    let meta = scheme
        .get("meta")
        .cloned()
        .unwrap_or_else(|| json!({}));
    json!({
        "meta": if meta.is_null() { json!({}) } else { meta },
        "summary": summary(scheme),
        "routeSummary": route_summary(scheme),
        "issues": validate(scheme),
        "switches": switch_table(scheme),
        "tracks": track_table(scheme),
        "signals": signal_table(scheme),
        "routes": routes::route_table(scheme),
        "sections": routes::section_table(scheme),
        "dependency": routes::dependency_table(scheme),
        "dependencyTable": routes::route_dependency_table(scheme),
        "sectionMatrix": routes::route_section_matrix(scheme),
        "bindings": routes::signal_binding_table(scheme),
        "hostility": routes::hostility_pairs(scheme),
    })
}
