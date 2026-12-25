//! Логическая модель станции: привязка светофоров к путям, участки и маршруты.
//!
//! Перенос `railway/routes.py`: граф путевого развития по портам элементов,
//! трассировка маршрутов, рельсовые цепи (участки), враждебность и таблицы.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::geometry as geo;
use crate::jsonutil::*;
use crate::model::new_id;

type Pt = (f64, f64);
type Key = (i64, i64);
type RouteKey = (String, String, String);

const RAIL_TYPES: [&str; 4] = ["track", "switch", "crossing", "bumper"];
const ON_LINE_TOL: f64 = 0.06;
const ATTACH_TOL: f64 = 0.35;
const MAX_PATHS_PER_SIGNAL: usize = 64;
const MAX_EDGES_PER_PATH: usize = 80;
const MAX_ROUTES: usize = 400;

const SECTION_SPLIT_TYPES: [&str; 2] = ["insulation", "signal"];
const NO_ROUTE_PURPOSES: [&str; 8] = [
    "повторительный",
    "заградительный",
    "предупредительный",
    "прикрытия",
    "локомотивный",
    "въездной",
    "технологический",
    "горочный",
];

const ROUTE_TYPE_ORDER: [&str; 6] = [
    "receive",
    "departure",
    "through",
    "transmission",
    "hump",
    "shunting",
];

// --------------------------------------------------------------------------
// Мелкие помощники
// --------------------------------------------------------------------------

fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.as_slice())
        .unwrap_or(&[])
}

fn pystr(v: &Value) -> String {
    match v {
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

/// `str(v or "")` для строковых/отсутствующих значений.
fn jstr(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => pystr(other),
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn prop_val(el: &Value, key: &str, default: &str) -> Value {
    geo::prop(el, key, Some(Value::String(default.to_string())))
}

fn prop_str(el: &Value, key: &str, default: &str) -> String {
    let v = prop_val(el, key, default);
    match v {
        Value::String(s) => s,
        Value::Null => String::new(),
        other => pystr(&other),
    }
}

fn key_of(p: Pt) -> Key {
    (
        (round_num(p.0, 2) * 100.0).round() as i64,
        (round_num(p.1, 2) * 100.0).round() as i64,
    )
}

fn key_point(k: Key) -> Pt {
    (k.0 as f64 / 100.0, k.1 as f64 / 100.0)
}

fn key_value(k: Key) -> Value {
    json!([num(k.0 as f64 / 100.0), num(k.1 as f64 / 100.0)])
}

fn value_point(v: &Value) -> Pt {
    let a = v.as_array();
    let x = a
        .and_then(|a| a.first())
        .map(|v| as_f64(v, 0.0))
        .unwrap_or(0.0);
    let y = a
        .and_then(|a| a.get(1))
        .map(|v| as_f64(v, 0.0))
        .unwrap_or(0.0);
    (x, y)
}

fn value_key(v: &Value) -> Key {
    key_of(value_point(v))
}

fn dist(a: Pt, b: Pt) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn sum_dist(points: &[Pt]) -> f64 {
    let mut total = 0.0;
    for pair in points.windows(2) {
        total += dist(pair[0], pair[1]);
    }
    total
}

fn near_any(point: Pt, targets: &[Pt], tolerance: f64) -> bool {
    targets.iter().any(|t| dist(point, *t) < tolerance)
}

/// Формат числа как в Python: 1.0 -> "1.0", 1.5 -> "1.5".
fn py_num(v: f64) -> String {
    if v.is_finite() && v == v.trunc() {
        format!("{:.1}", v)
    } else {
        format!("{}", v)
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(c) => {
            let mut out: String = c.to_uppercase().collect();
            out.extend(chars.flat_map(|ch| ch.to_lowercase()));
            out
        }
    }
}

fn fmt_g(v: f64) -> String {
    format!("{}", v)
}

fn route_kind_type(purpose: &str) -> (String, String) {
    let (kind, rtype) = match purpose {
        "входной" => ("train", "receive"),
        "выходной" => ("train", "departure"),
        "маршрутный" => ("train", "through"),
        "проходной" => ("train", "through"),
        "маневровый" => ("shunting", "shunting"),
        "горочный" => ("shunting", "hump"),
        "поездной" => ("train", "receive"),
        _ => ("train", "departure"),
    };
    (kind.to_string(), rtype.to_string())
}

fn route_type_label(t: &str) -> String {
    match t {
        "receive" => "Приём".to_string(),
        "departure" => "Отправление".to_string(),
        "through" => "Безостановочный пропуск".to_string(),
        "transmission" => "Передача".to_string(),
        "hump" => "Горочный".to_string(),
        "shunting" => "Маневровые".to_string(),
        other => other.to_string(),
    }
}

// --------------------------------------------------------------------------
// Естественная сортировка (_natural)
// --------------------------------------------------------------------------

#[derive(PartialEq, Eq)]
enum NatTok {
    Str(String),
    Int(i64),
}

fn natural_key(value: &str) -> Vec<NatTok> {
    let chars: Vec<char> = value.chars().collect();
    let mut out: Vec<NatTok> = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            out.push(NatTok::Str(cur.to_lowercase()));
            cur.clear();
            let mut num = String::new();
            while i < chars.len() && chars[i].is_ascii_digit() {
                num.push(chars[i]);
                i += 1;
            }
            let val = num.parse::<i64>().unwrap_or(i64::MAX);
            out.push(NatTok::Int(val));
        } else {
            cur.push(chars[i]);
            i += 1;
        }
    }
    out.push(NatTok::Str(cur.to_lowercase()));
    out
}

fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ka = natural_key(a);
    let kb = natural_key(b);
    for (ta, tb) in ka.iter().zip(kb.iter()) {
        let ord = match (ta, tb) {
            (NatTok::Int(x), NatTok::Int(y)) => x.cmp(y),
            (NatTok::Str(x), NatTok::Str(y)) => x.cmp(y),
            (NatTok::Int(_), NatTok::Str(_)) => Ordering::Less,
            (NatTok::Str(_), NatTok::Int(_)) => Ordering::Greater,
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    ka.len().cmp(&kb.len())
}

// --------------------------------------------------------------------------
// Граф путевого развития
// --------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Edge {
    id: usize,
    element: String,
    kind: String,
    #[allow(dead_code)]
    leg: usize,
    branch_leg: bool,
    pts: Vec<Pt>,
    a: Key,
    b: Key,
    length: f64,
    elements: Vec<String>,
}

#[derive(Clone, Debug)]
struct Part {
    edge: usize,
    pts: Vec<Pt>,
}

struct Graph {
    edges: Vec<Edge>,
    adjacency: HashMap<Key, Vec<usize>>,
}

fn port_parts(port: &Value) -> Option<(String, f64, f64)> {
    let name = port.get("name").and_then(Value::as_str)?.to_string();
    let x = port.get("x").map(|v| as_f64(v, 0.0)).unwrap_or(0.0);
    let y = port.get("y").map(|v| as_f64(v, 0.0)).unwrap_or(0.0);
    Some((name, x, y))
}

pub fn legs(element: &Value) -> Vec<(&'static str, &'static str)> {
    match get_str(element, "type").as_str() {
        "track" => vec![("a", "b")],
        "switch" => vec![("point", "straight"), ("point", "branch")],
        "crossing" => vec![("a1", "a2"), ("b1", "b2")],
        _ => Vec::new(),
    }
}

fn leg_shape(element: &Value, port_a: &str, port_b: &str) -> Vec<Pt> {
    if get_str(element, "type") == "switch" && port_b == "branch" {
        return geo::branch_points(element);
    }
    let mut coords: HashMap<String, Pt> = HashMap::new();
    for p in geo::ports(element) {
        if let Some((name, x, y)) = port_parts(&p) {
            coords.insert(name, (x, y));
        }
    }
    match (coords.get(port_a), coords.get(port_b)) {
        (Some(a), Some(b)) => vec![*a, *b],
        _ => Vec::new(),
    }
}

fn cumulative(points: &[Pt]) -> Vec<f64> {
    let mut out = vec![0.0];
    for pair in points.windows(2) {
        let last = *out.last().unwrap();
        out.push(last + dist(pair[0], pair[1]));
    }
    out
}

fn project(points: &[Pt], cum: &[f64], point: Pt) -> (f64, f64) {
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
            best = (cum[i] + t * length_sq.sqrt(), d);
        }
    }
    best
}

fn slice(points: &[Pt], cum: &[f64], start: f64, end: f64) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for i in 0..points.len().saturating_sub(1) {
        let a = points[i];
        let b = points[i + 1];
        let segment = cum[i + 1] - cum[i];
        if segment <= 1e-9 {
            continue;
        }
        let ta = (start - cum[i]) / segment;
        let tb = (end - cum[i]) / segment;
        if tb <= 0.0 || ta >= 1.0 {
            continue;
        }
        let ta = ta.max(0.0);
        let tb = tb.min(1.0);
        let pa = (a.0 + ta * (b.0 - a.0), a.1 + ta * (b.1 - a.1));
        let pb = (a.0 + tb * (b.0 - a.0), a.1 + tb * (b.1 - a.1));
        for candidate in [pa, pb] {
            match out.last() {
                Some(last) if dist(*last, candidate) <= 1e-9 => {}
                _ => out.push(candidate),
            }
        }
    }
    out
}

fn is_rail(el: &Value) -> bool {
    RAIL_TYPES.contains(&get_str(el, "type").as_str())
}

fn build_graph(elements: &[Value], split_points: Option<&[Pt]>) -> Graph {
    let rail: Vec<&Value> = elements.iter().filter(|el| is_rail(el)).collect();
    let mut port_points: Vec<Pt> = Vec::new();
    for el in &rail {
        for port in geo::ports(el) {
            if let Some((_, x, y)) = port_parts(&port) {
                port_points.push((x, y));
            }
        }
    }
    let extra: &[Pt] = split_points.unwrap_or(&[]);

    let mut edges: Vec<Edge> = Vec::new();
    for el in &rail {
        let el_id = get_str(el, "id");
        let kind = get_str(el, "type");
        for (index, (port_a, port_b)) in legs(el).into_iter().enumerate() {
            let shape = leg_shape(el, port_a, port_b);
            if shape.len() < 2 {
                continue;
            }
            let cum = cumulative(&shape);
            let total = *cum.last().unwrap_or(&0.0);
            if total <= 1e-9 {
                continue;
            }
            let mut cuts: Vec<f64> = Vec::new();
            for point in &port_points {
                let (along, distance) = project(&shape, &cum, *point);
                if distance < 0.02 && along > 0.05 && along < total - 0.05 {
                    let v = round_num(along, 3);
                    if !cuts.contains(&v) {
                        cuts.push(v);
                    }
                }
            }
            for point in extra {
                let (along, distance) = project(&shape, &cum, *point);
                if distance < ATTACH_TOL && along > 0.05 && along < total - 0.05 {
                    let v = round_num(along, 3);
                    if !cuts.contains(&v) {
                        cuts.push(v);
                    }
                }
            }
            cuts.sort_by(|a, b| a.total_cmp(b));
            let mut bounds = vec![0.0];
            bounds.extend(cuts);
            bounds.push(total);
            for i in 0..bounds.len() - 1 {
                let piece = slice(&shape, &cum, bounds[i], bounds[i + 1]);
                if piece.len() < 2 {
                    continue;
                }
                let length = round_num(sum_dist(&piece), 3);
                let pts: Vec<Pt> = piece
                    .iter()
                    .map(|p| (round_num(p.0, 3), round_num(p.1, 3)))
                    .collect();
                let a = key_of(piece[0]);
                let b = key_of(*piece.last().unwrap());
                edges.push(Edge {
                    id: edges.len(),
                    element: el_id.clone(),
                    kind: kind.clone(),
                    leg: index,
                    branch_leg: kind == "switch" && index == 1,
                    pts,
                    a,
                    b,
                    length,
                    elements: Vec::new(),
                });
            }
        }
    }

    let kinds: HashMap<String, String> = rail
        .iter()
        .map(|el| (get_str(el, "id"), get_str(el, "type")))
        .collect();

    type MergeKey = ((Key, Key), i64, i64, i64, bool);
    let mut merged: HashMap<MergeKey, usize> = HashMap::new();
    let mut unique: Vec<Edge> = Vec::new();
    for edge in edges {
        let (a, b) = if edge.a <= edge.b {
            (edge.a, edge.b)
        } else {
            (edge.b, edge.a)
        };
        let mid = edge.pts[edge.pts.len() / 2];
        let mk: MergeKey = (
            (a, b),
            (round_num(edge.length, 2) * 100.0).round() as i64,
            (round_num(mid.0, 3) * 1000.0).round() as i64,
            (round_num(mid.1, 3) * 1000.0).round() as i64,
            edge.branch_leg,
        );
        if let Some(&idx) = merged.get(&mk) {
            unique[idx].elements.push(edge.element.clone());
            continue;
        }
        let mut edge = edge;
        edge.elements = vec![edge.element.clone()];
        merged.insert(mk, unique.len());
        unique.push(edge);
    }
    for edge in unique.iter_mut() {
        let track_id = edge
            .elements
            .iter()
            .find(|eid| kinds.get(*eid).map(|k| k == "track").unwrap_or(false))
            .cloned();
        if let Some(tid) = &track_id {
            edge.element = tid.clone();
        } else if let Some(first) = edge.elements.first() {
            edge.element = first.clone();
        }
        if let Some(k) = kinds.get(&edge.element) {
            edge.kind = k.clone();
        }
    }

    let mut adjacency: HashMap<Key, Vec<usize>> = HashMap::new();
    for edge in &unique {
        adjacency.entry(edge.a).or_default().push(edge.id);
        adjacency.entry(edge.b).or_default().push(edge.id);
    }
    Graph {
        edges: unique,
        adjacency,
    }
}

fn edge_of<'a>(edges: &'a [Edge], by_id: &HashMap<usize, usize>, id: usize) -> Option<&'a Edge> {
    by_id.get(&id).map(|&pos| &edges[pos])
}

// --------------------------------------------------------------------------
// Привязка светофора к пути
// --------------------------------------------------------------------------

fn track_label(element: Option<&Value>) -> String {
    match element {
        None => String::new(),
        Some(el) => {
            let label = prop_str(el, "label", "").trim().to_string();
            if label.is_empty() {
                "без номера".to_string()
            } else {
                label
            }
        }
    }
}

fn resolve_signal_track(elements: &[Value], signal: &Value) -> Value {
    let point = (get_f64(signal, "x", 0.0), get_f64(signal, "y", 0.0));
    let manual = prop_str(signal, "track", "").trim().to_string();
    let mut best: Option<(f64, &Value)> = None;
    for el in elements {
        if get_str(el, "type") != "track" {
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
            "elementId": best.map(|(_, e)| get_str(e, "id")).unwrap_or_default(),
            "manual": true,
            "distance": match best {
                Some((d, _)) => num(round_num(d, 3)),
                None => Value::Null,
            },
            "autoLabel": best.map(|(_, e)| track_label(Some(e))).unwrap_or_default(),
        });
    }
    if let Some((d, el)) = best {
        return json!({
            "label": track_label(Some(el)),
            "elementId": get_str(el, "id"),
            "manual": false,
            "distance": num(round_num(d, 3)),
            "autoLabel": track_label(Some(el)),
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

pub fn track_at(elements: &[Value], point: Pt, tolerance: f64) -> Option<Value> {
    let mut best: Option<(f64, &Value)> = None;
    for el in elements {
        if get_str(el, "type") != "track" {
            continue;
        }
        for line in geo::rail_lines(el) {
            if line.len() < 2 {
                continue;
            }
            let cum = cumulative(&line);
            let (_, distance) = project(&line, &cum, point);
            if distance <= tolerance && (best.is_none() || distance < best.unwrap().0) {
                best = Some((distance, el));
            }
        }
    }
    best.map(|(_, el)| el.clone())
}

pub fn signal_binding_table(scheme: &Value) -> Vec<Value> {
    let elements = arr(scheme, "elements");
    let routes = arr(scheme, "routes");
    let mut rows: Vec<(String, f64, Value)> = Vec::new();
    for el in elements {
        if get_str(el, "type") != "signal" {
            continue;
        }
        let binding = resolve_signal_track(elements, el);
        let id = get_str(el, "id");
        let used: Vec<&Value> = routes
            .iter()
            .filter(|r| r.get("signal").and_then(Value::as_str) == Some(id.as_str()))
            .collect();
        let label = {
            let l = prop_str(el, "label", "");
            if l.is_empty() {
                "—".to_string()
            } else {
                l
            }
        };
        let track = {
            let t = jstr(&binding, "label");
            if t.is_empty() {
                "—".to_string()
            } else {
                t
            }
        };
        let face = if prop_str(el, "face", "left") == "right" {
            "вправо"
        } else {
            "влево"
        };
        let kind = if prop_str(el, "kind", "mast") == "mast" {
            "Мачтовый"
        } else {
            "Карликовый"
        };
        let x = el.get("x").cloned().unwrap_or(Value::Null);
        let y = el.get("y").cloned().unwrap_or(Value::Null);
        let x_sort = as_f64(&x, 0.0);
        let route_numbers: Vec<Value> = used
            .iter()
            .map(|r| Value::String(jstr(r, "number")))
            .collect();
        let row = json!({
            "id": id,
            "label": label,
            "purpose": prop_val(el, "purpose", "выходной"),
            "track": track,
            "trackManual": binding.get("manual").and_then(Value::as_bool).unwrap_or(false),
            "trackDistance": binding.get("distance").cloned().unwrap_or(Value::Null),
            "face": face,
            "kind": kind,
            "aspect": prop_val(el, "aspect", "green"),
            "x": x,
            "y": y,
            "routes": route_numbers,
            "routeCount": used.len(),
        });
        rows.push((track.to_string(), x_sort, row));
    }
    rows.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.total_cmp(&b.1))
    });
    rows.into_iter().map(|r| r.2).collect()
}

// --------------------------------------------------------------------------
// Трассировка маршрутов
// --------------------------------------------------------------------------

fn edge_from_node(edge: &Edge, node_key: Key) -> (Vec<Pt>, Key) {
    if edge.a == node_key {
        (edge.pts.clone(), edge.b)
    } else {
        (edge.pts.iter().rev().copied().collect(), edge.a)
    }
}

fn normalize(vector: Pt) -> Pt {
    let length = vector.0.hypot(vector.1);
    if length <= 1e-9 {
        (1.0, 0.0)
    } else {
        (vector.0 / length, vector.1 / length)
    }
}

#[allow(clippy::too_many_arguments)]
fn trace_walk(
    node_key: Key,
    direction: Pt,
    visited: &HashSet<usize>,
    parts: &[Part],
    depth: usize,
    adjacency: &HashMap<Key, Vec<usize>>,
    edges: &[Edge],
    by_id: &HashMap<usize, usize>,
    results: &mut Vec<Vec<Part>>,
) {
    if results.len() >= MAX_PATHS_PER_SIGNAL {
        return;
    }
    if depth > MAX_EDGES_PER_PATH {
        results.push(parts.to_vec());
        return;
    }
    let mut candidates: Vec<usize> = Vec::new();
    if let Some(list) = adjacency.get(&node_key) {
        for &candidate_id in list {
            if visited.contains(&candidate_id) {
                continue;
            }
            let candidate = match edge_of(edges, by_id, candidate_id) {
                Some(c) => c,
                None => continue,
            };
            let other = if candidate.a == node_key {
                candidate.b
            } else {
                candidate.a
            };
            let np = key_point(node_key);
            let op = key_point(other);
            let step = (op.0 - np.0, op.1 - np.1);
            let step_len = step.0.hypot(step.1);
            if step_len <= 1e-9 {
                continue;
            }
            if (step.0 * direction.0 + step.1 * direction.1) / step_len < 0.05 {
                continue;
            }
            candidates.push(candidate_id);
        }
    }

    if candidates.is_empty() {
        results.push(parts.to_vec());
        return;
    }

    for candidate_id in candidates {
        let candidate = match edge_of(edges, by_id, candidate_id) {
            Some(c) => c,
            None => continue,
        };
        let (piece, next_key) = edge_from_node(candidate, node_key);
        if piece.len() < 2 {
            continue;
        }
        let last = piece[piece.len() - 1];
        let prev = piece[piece.len() - 2];
        let new_direction = normalize((last.0 - prev.0, last.1 - prev.1));
        let mut new_parts = parts.to_vec();
        new_parts.push(Part {
            edge: candidate_id,
            pts: piece,
        });
        let mut new_visited = visited.clone();
        new_visited.insert(candidate_id);
        trace_walk(
            next_key,
            new_direction,
            &new_visited,
            &new_parts,
            depth + 1,
            adjacency,
            edges,
            by_id,
            results,
        );
        if results.len() >= MAX_PATHS_PER_SIGNAL {
            return;
        }
    }
}

fn trace_paths(
    signal: &Value,
    edges: &[Edge],
    adjacency: &HashMap<Key, Vec<usize>>,
    by_id: &HashMap<usize, usize>,
) -> Vec<Vec<Part>> {
    let face = prop_str(signal, "face", "left");
    let travel: Pt = if face == "right" {
        (1.0, 0.0)
    } else {
        (-1.0, 0.0)
    };
    let point = (get_f64(signal, "x", 0.0), get_f64(signal, "y", 0.0));

    let mut starts: Vec<(f64, f64, usize)> = Vec::new();
    for edge in edges {
        let cum = cumulative(&edge.pts);
        let (along, distance) = project(&edge.pts, &cum, point);
        if distance < ON_LINE_TOL {
            starts.push((distance, along, edge.id));
        }
    }
    if starts.is_empty() {
        return Vec::new();
    }
    starts.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));

    let mut results: Vec<Vec<Part>> = Vec::new();
    let best_distance = starts[0].0;

    for (distance, start_along, edge_id) in starts {
        if distance > best_distance + 0.02 {
            break;
        }
        let edge = match edge_of(edges, by_id, edge_id) {
            Some(e) => e,
            None => continue,
        };
        let total = match cumulative(&edge.pts).last() {
            Some(v) => *v,
            None => continue,
        };
        let ka = key_point(edge.a);
        let kb = key_point(edge.b);
        let forward = (kb.0 - ka.0) * travel.0 + (kb.1 - ka.1) * travel.1 > 0.0;
        let pts: Vec<Pt> = if forward {
            edge.pts.clone()
        } else {
            edge.pts.iter().rev().copied().collect()
        };
        let along = if forward {
            start_along
        } else {
            total - start_along
        };
        let head = slice(&pts, &cumulative(&pts), along, total);
        if head.len() < 2 {
            continue;
        }
        let h0 = head[0];
        let hl = head[head.len() - 1];
        let head_direction = normalize((hl.0 - h0.0, hl.1 - h0.1));
        if head_direction.0 * travel.0 + head_direction.1 * travel.1 < 0.05 {
            continue;
        }
        let exit_key = if forward { edge.b } else { edge.a };
        let hprev = head[head.len() - 2];
        let dir = normalize((hl.0 - hprev.0, hl.1 - hprev.1));
        let mut visited: HashSet<usize> = HashSet::new();
        visited.insert(edge_id);
        let parts = vec![Part { edge: edge_id, pts: head }];
        trace_walk(
            exit_key,
            dir,
            &visited,
            &parts,
            1,
            adjacency,
            edges,
            by_id,
            &mut results,
        );
    }
    results
}

fn parts_path(parts: &[Part]) -> Vec<Pt> {
    let mut points: Vec<Pt> = Vec::new();
    for part in parts {
        for point in &part.pts {
            if let Some(last) = points.last() {
                if dist(*last, *point) < 1e-9 {
                    continue;
                }
            }
            points.push(*point);
        }
    }
    points
}

fn truncate_parts(parts: &[Part], limit: Option<f64>) -> Vec<Part> {
    let limit = match limit {
        Some(l) => l,
        None => return parts.to_vec(),
    };
    let mut out: Vec<Part> = Vec::new();
    let mut covered = 0.0_f64;
    for part in parts {
        let total = sum_dist(&part.pts);
        if covered + total <= limit + 1e-9 {
            out.push(part.clone());
            covered += total;
            continue;
        }
        let need = limit - covered;
        if need > 1e-6 {
            let cum = cumulative(&part.pts);
            let cut = slice(&part.pts, &cum, 0.0, need);
            if cut.len() >= 2 {
                out.push(Part {
                    edge: part.edge,
                    pts: cut,
                });
            }
        }
        break;
    }
    if out.is_empty() {
        parts.to_vec()
    } else {
        out
    }
}

fn boundary_signal<'a>(
    signal: &Value,
    face: &str,
    path: &[Pt],
    signals: &'a [Value],
) -> (Option<&'a Value>, Option<f64>) {
    if path.len() < 2 {
        return (None, None);
    }
    let cum = cumulative(path);
    let mut best: Option<(f64, &Value)> = None;
    for other in signals {
        if other.get("id").and_then(Value::as_str) == signal.get("id").and_then(Value::as_str) {
            continue;
        }
        if prop_str(other, "face", "left") != face {
            continue;
        }
        let op = (get_f64(other, "x", 0.0), get_f64(other, "y", 0.0));
        let (along, distance) = project(path, &cum, op);
        if distance > 0.25 || along < 0.4 {
            continue;
        }
        if best.is_none() || along < best.unwrap().0 {
            best = Some((along, other));
        }
    }
    match best {
        None => (None, None),
        Some((along, other)) => (Some(other), Some(along)),
    }
}

fn switches_of_path(
    path: &[Pt],
    chain: &[usize],
    edges: &[Edge],
    by_id: &HashMap<usize, usize>,
    elements: &[Value],
) -> Vec<Value> {
    let points: Vec<Key> = path.iter().map(|p| key_of(*p)).collect();
    let mut branch_legs: HashSet<String> = HashSet::new();
    for &edge_id in chain {
        if let Some(edge) = edge_of(edges, by_id, edge_id) {
            if edge.branch_leg {
                branch_legs.insert(edge.element.clone());
            }
        }
    }

    let mut used: Vec<(usize, Value)> = Vec::new();
    for el in elements {
        if get_str(el, "type") != "switch" {
            continue;
        }
        let id = get_str(el, "id");
        let point = key_of((get_f64(el, "x", 0.0), get_f64(el, "y", 0.0)));
        let touched = points.contains(&point);
        if !touched && !branch_legs.contains(&id) {
            continue;
        }
        let pos = if branch_legs.contains(&id) {
            "minus"
        } else {
            "plus"
        };
        let at = if touched {
            points.iter().position(|p| *p == point).unwrap_or(0)
        } else {
            points.len()
        };
        let number = prop_str(el, "number", "");
        used.push((
            at,
            json!({"id": id, "pos": pos, "number": number}),
        ));
    }
    used.sort_by_key(|item| item.0);
    used.into_iter().map(|i| i.1).collect()
}

fn has_loop(chain: &[usize], edges: &[Edge], by_id: &HashMap<usize, usize>) -> bool {
    let mut seen: Vec<String> = Vec::new();
    for &edge_id in chain {
        let edge = match edge_of(edges, by_id, edge_id) {
            Some(e) => e,
            None => continue,
        };
        let element = edge.element.clone();
        if let Some(last) = seen.last() {
            if *last == element {
                continue;
            }
        }
        if seen.contains(&element) {
            return true;
        }
        seen.push(element);
    }
    false
}

fn route_name(
    route_type: &str,
    kind: &str,
    from_track: &str,
    to_track: &str,
    boundary: bool,
    signal_label: &str,
) -> String {
    match route_type {
        "receive" => {
            if !to_track.is_empty() {
                format!("Приём на путь {}", to_track)
            } else {
                "Приём".to_string()
            }
        }
        "departure" => {
            let tail = if boundary { "" } else { " на перегон" };
            format!("Отправление с пути {}{}", from_track, tail)
        }
        "through" => "Безостановочный пропуск".to_string(),
        "hump" => format!("Горочный: {} → {}", from_track, to_track),
        _ => {
            if kind == "shunting" {
                format!("Маневровый: {} → {}", from_track, to_track)
            } else {
                format!("Маршрут {}: {} → {}", signal_label, from_track, to_track)
            }
        }
    }
}

fn route_key_parts(route: &Value) -> RouteKey {
    (
        jstr(route, "signal"),
        jstr(route, "toSignal"),
        jstr(route, "toTrack"),
    )
}

fn route_key_string_parts(key: &RouteKey) -> String {
    format!("{}|{}|{}", key.0, key.1, key.2)
}

pub fn route_key_string(route: &Value) -> String {
    route_key_string_parts(&route_key_parts(route))
}

fn path_points(route: &Value) -> Vec<Pt> {
    route
        .get("path")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(value_point).collect())
        .unwrap_or_default()
}

fn first_touch_length(path: &[Pt], elements: &[Value], label: &str) -> f64 {
    if path.is_empty() || label.is_empty() {
        return 0.0;
    }
    let cum = cumulative(path);
    for (index, point) in path.iter().enumerate() {
        let track = track_at(elements, *point, 0.3);
        if let Some(track) = track {
            if track_label(Some(&track)) == label {
                return *cum.get(index).unwrap_or(&0.0);
            }
        }
    }
    *cum.last().unwrap_or(&0.0)
}

fn route_score(route: &Value, elements: &[Value]) -> (f64, usize, f64) {
    let path = path_points(route);
    let to_track = jstr(route, "toTrack");
    let switch_count = route
        .get("switches")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let length = route
        .get("length")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    (
        first_touch_length(&path, elements, &to_track),
        switch_count,
        length,
    )
}

fn score_lt(a: &(f64, usize, f64), b: &(f64, usize, f64)) -> bool {
    match a.0.total_cmp(&b.0) {
        Ordering::Less => true,
        Ordering::Greater => false,
        Ordering::Equal => match a.1.cmp(&b.1) {
            Ordering::Less => true,
            Ordering::Greater => false,
            Ordering::Equal => a.2.total_cmp(&b.2) == Ordering::Less,
        },
    }
}

fn set_field(route: &mut Value, key: &str, value: Value) {
    if let Some(obj) = route.as_object_mut() {
        obj.insert(key.to_string(), value);
    }
}

fn assemble_route(
    edges: &[Edge],
    by_id: &HashMap<usize, usize>,
    signal: &Value,
    parts: &[Part],
    elements: &[Value],
    signals: &[Value],
    sections: Option<&[Value]>,
) -> (Value, Vec<usize>) {
    let face = prop_str(signal, "face", "left");
    let full_path = parts_path(parts);
    let (boundary, limit) = boundary_signal(signal, &face, &full_path, signals);
    let parts = truncate_parts(parts, limit);
    let path = parts_path(&parts);
    let chain: Vec<usize> = parts.iter().map(|part| part.edge).collect();
    let switches = switches_of_path(&path, &chain, edges, by_id, elements);

    let purpose = {
        let p = prop_str(signal, "purpose", "выходной");
        if p.is_empty() {
            "выходной".to_string()
        } else {
            p
        }
    };
    let (kind, route_type) = route_kind_type(&purpose);

    let own = resolve_signal_track(elements, signal);
    let from_track = jstr(&own, "label");
    let to_track: String;
    if let Some(b) = boundary {
        let target = track_at(
            elements,
            (get_f64(b, "x", 0.0), get_f64(b, "y", 0.0)),
            0.35,
        );
        to_track = target
            .as_ref()
            .map(|t| track_label(Some(t)))
            .unwrap_or_default();
    } else {
        let last = path.last().copied().unwrap_or((
            get_f64(signal, "x", 0.0),
            get_f64(signal, "y", 0.0),
        ));
        let target = track_at(elements, last, 0.6);
        to_track = target
            .as_ref()
            .map(|t| track_label(Some(t)))
            .unwrap_or_else(|| "перегон".to_string());
    }

    let label = prop_str(signal, "label", "");
    let name = route_name(
        &route_type,
        &kind,
        &from_track,
        &to_track,
        boundary.is_some(),
        &label,
    );
    let built_sections;
    let secs: &[Value] = match sections {
        Some(s) => s,
        None => {
            built_sections = build_sections(&json!({"elements": elements}));
            &built_sections
        }
    };
    let route_sections = sections_of_path(&path, secs);
    let length = round_num(sum_dist(&path), 2);
    let path_json: Vec<Value> = path
        .iter()
        .map(|p| json!([num(round_num(p.0, 2)), num(round_num(p.1, 2))]))
        .collect();
    let to_signal = boundary
        .and_then(|b| b.get("id").cloned())
        .unwrap_or_else(|| Value::String(String::new()));
    let direction = if face == "right" { "even" } else { "odd" };

    let route = json!({
        "id": new_id(),
        "number": "",
        "name": name,
        "kind": kind,
        "type": route_type,
        "signal": signal.get("id").cloned().unwrap_or(Value::Null),
        "signalLabel": label,
        "aspect": prop_val(signal, "aspect", "green"),
        "direction": direction,
        "fromTrack": from_track,
        "toTrack": to_track,
        "toSignal": to_signal,
        "switches": switches,
        "sections": route_sections,
        "hostile": [],
        "note": "",
        "auto": true,
        "length": num(length),
        "path": path_json,
    });
    (route, chain)
}

pub fn build_routes(scheme: &Value, keep_manual: bool) -> (Vec<Value>, Value) {
    let elements = arr(scheme, "elements");
    let mut signals: Vec<Value> = elements
        .iter()
        .filter(|el| get_str(el, "type") == "signal")
        .cloned()
        .collect();
    let attach = attach_points(elements);
    let graph = build_graph(elements, Some(&attach));
    let edges = &graph.edges;
    let adjacency = &graph.adjacency;
    let mut by_id: HashMap<usize, usize> = HashMap::new();
    for (idx, edge) in edges.iter().enumerate() {
        by_id.insert(edge.id, idx);
    }
    let sections = build_sections_with_graph(scheme, Some(&graph));

    let mut previous: HashMap<RouteKey, Value> = HashMap::new();
    for route in arr(scheme, "routes") {
        let key = route_key_parts(route);
        previous.entry(key).or_insert_with(|| route.clone());
    }
    let hidden: HashSet<String> = arr(scheme, "hiddenRoutes")
        .iter()
        .map(pystr)
        .collect();

    let mut generated: Vec<Value> = Vec::new();
    let mut skipped_signals: Vec<Value> = Vec::new();
    let mut manual_count: i64 = 0;
    let mut truncated = false;
    let mut dropped: i64 = 0;

    signals.sort_by(|a, b| {
        get_f64(a, "x", 0.0)
            .total_cmp(&get_f64(b, "x", 0.0))
            .then_with(|| get_f64(a, "y", 0.0).total_cmp(&get_f64(b, "y", 0.0)))
    });

    for signal in &signals {
        let purpose = {
            let p = prop_str(signal, "purpose", "выходной");
            if p.is_empty() {
                "выходной".to_string()
            } else {
                p
            }
        };
        if NO_ROUTE_PURPOSES.contains(&purpose.as_str()) {
            continue;
        }
        let traces = trace_paths(signal, edges, adjacency, &by_id);
        if traces.is_empty() {
            let label = prop_str(signal, "label", "");
            let item = if label.is_empty() {
                signal.get("id").cloned().unwrap_or_else(|| json!(""))
            } else {
                Value::String(label)
            };
            skipped_signals.push(item);
            continue;
        }
        let mut best: Vec<(RouteKey, (f64, usize, f64), Value)> = Vec::new();
        for trace in &traces {
            let (route, chain) = assemble_route(
                edges,
                &by_id,
                signal,
                trace,
                elements,
                &signals,
                Some(&sections),
            );
            if has_loop(&chain, edges, &by_id) {
                continue;
            }
            let key = route_key_parts(&route);
            if hidden.contains(&route_key_string_parts(&key)) {
                continue;
            }
            let score = route_score(&route, elements);
            if let Some(pos) = best.iter().position(|(k, _, _)| *k == key) {
                dropped += 1;
                if score_lt(&score, &best[pos].1) {
                    best[pos].1 = score;
                    best[pos].2 = route;
                }
            } else {
                best.push((key, score, route));
            }
        }
        for (_, _, mut route) in best {
            let key = route_key_parts(&route);
            if let Some(old) = previous.get(&key) {
                set_field(
                    &mut route,
                    "number",
                    old.get("number").cloned().unwrap_or_else(|| json!("")),
                );
                set_field(
                    &mut route,
                    "note",
                    old.get("note").cloned().unwrap_or_else(|| json!("")),
                );
                if truthy(old.get("name")) {
                    set_field(&mut route, "name", old.get("name").cloned().unwrap());
                }
                let aspect = old
                    .get("aspect")
                    .cloned()
                    .unwrap_or_else(|| route.get("aspect").cloned().unwrap_or(Value::Null));
                set_field(&mut route, "aspect", aspect);
                let kind = old
                    .get("kind")
                    .cloned()
                    .unwrap_or_else(|| route.get("kind").cloned().unwrap_or(Value::Null));
                set_field(&mut route, "kind", kind);
                let rtype = old
                    .get("type")
                    .cloned()
                    .unwrap_or_else(|| route.get("type").cloned().unwrap_or(Value::Null));
                set_field(&mut route, "type", rtype);
            }
            generated.push(route);
            if generated.len() >= MAX_ROUTES {
                truncated = true;
                break;
            }
        }
        if truncated {
            break;
        }
    }

    generated.sort_by(|a, b| {
        let ka = (
            jstr(a, "direction") == "even",
            jstr(a, "fromTrack"),
            jstr(a, "toTrack"),
            jstr(a, "signalLabel"),
        );
        let kb = (
            jstr(b, "direction") == "even",
            jstr(b, "fromTrack"),
            jstr(b, "toTrack"),
            jstr(b, "signalLabel"),
        );
        ka.cmp(&kb)
    });

    let mut used_numbers: HashSet<String> = HashSet::new();
    for route in generated.iter_mut() {
        let number = jstr(route, "number").trim().to_string();
        if !number.is_empty() && !used_numbers.contains(&number) {
            used_numbers.insert(number);
        } else {
            set_field(route, "number", json!(""));
        }
    }
    let mut counter: i64 = 1;
    for route in generated.iter_mut() {
        if !jstr(route, "number").is_empty() {
            continue;
        }
        while used_numbers.contains(&counter.to_string()) {
            counter += 1;
        }
        let s = counter.to_string();
        set_field(route, "number", Value::String(s.clone()));
        used_numbers.insert(s);
    }

    let mut routes: Vec<Value> = generated.clone();
    if keep_manual {
        let auto_keys: HashSet<RouteKey> =
            generated.iter().map(route_key_parts).collect();
        for route in arr(scheme, "routes") {
            if truthy(route.get("auto")) {
                continue;
            }
            if auto_keys.contains(&route_key_parts(route)) {
                continue;
            }
            routes.push(route.clone());
            manual_count += 1;
        }
    }

    routes.truncate(MAX_ROUTES);
    let generated_count = generated.len() as i64;
    let routes = recompute_hostility(&routes);
    let stats = json!({
        "generated": generated_count,
        "manual": manual_count,
        "skippedSignals": skipped_signals,
        "truncated": truncated,
        "dropped": dropped,
    });
    (routes, stats)
}

// --------------------------------------------------------------------------
// Участки пути (рельсовые цепи)
// --------------------------------------------------------------------------

fn attach_points(elements: &[Value]) -> Vec<Pt> {
    let mut points: Vec<Pt> = Vec::new();
    for el in elements {
        if SECTION_SPLIT_TYPES.contains(&get_str(el, "type").as_str()) {
            points.push((get_f64(el, "x", 0.0), get_f64(el, "y", 0.0)));
        }
    }
    points
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn union(parent: &mut [usize], a: usize, b: usize) {
    let ra = find(parent, a);
    let rb = find(parent, b);
    if ra != rb {
        parent[rb] = ra;
    }
}

pub fn build_sections(scheme: &Value) -> Vec<Value> {
    build_sections_with_graph(scheme, None)
}

fn build_sections_with_graph(scheme: &Value, graph: Option<&Graph>) -> Vec<Value> {
    let elements = arr(scheme, "elements");
    if elements.is_empty() {
        return Vec::new();
    }
    let owned_graph: Graph;
    let graph_ref: &Graph = match graph {
        Some(g) => g,
        None => {
            owned_graph = build_graph(elements, Some(&attach_points(elements)));
            &owned_graph
        }
    };
    let edges = &graph_ref.edges;
    if edges.is_empty() {
        return Vec::new();
    }
    let mut by_id: HashMap<usize, usize> = HashMap::new();
    for (idx, edge) in edges.iter().enumerate() {
        by_id.insert(edge.id, idx);
    }
    let element_by_id: HashMap<String, &Value> = elements
        .iter()
        .filter_map(|el| {
            el.get("id")
                .and_then(Value::as_str)
                .map(|s| (s.to_string(), el))
        })
        .collect();

    let signal_points: Vec<Pt> = elements
        .iter()
        .filter(|el| get_str(el, "type") == "signal")
        .map(|el| (get_f64(el, "x", 0.0), get_f64(el, "y", 0.0)))
        .collect();
    let insulation_points: Vec<Pt> = elements
        .iter()
        .filter(|el| get_str(el, "type") == "insulation")
        .map(|el| (get_f64(el, "x", 0.0), get_f64(el, "y", 0.0)))
        .collect();

    let mut switch_ends: HashSet<Key> = HashSet::new();
    let mut crossing_points: HashSet<Key> = HashSet::new();
    for el in elements {
        let t = get_str(el, "type");
        if t == "switch" {
            let mut coords: HashMap<String, Key> = HashMap::new();
            for p in geo::ports(el) {
                if let Some((name, x, y)) = port_parts(&p) {
                    coords.insert(name, key_of((x, y)));
                }
            }
            for name in ["straight", "branch"] {
                if let Some(k) = coords.get(name) {
                    switch_ends.insert(*k);
                }
            }
        } else if t == "crossing" {
            for p in geo::ports(el) {
                if let Some((_, x, y)) = port_parts(&p) {
                    crossing_points.insert(key_of((x, y)));
                }
            }
        }
    }

    let mut node_order: Vec<Key> = Vec::new();
    let mut node_edges: HashMap<Key, Vec<usize>> = HashMap::new();
    for edge in edges {
        for k in [edge.a, edge.b] {
            if !node_edges.contains_key(&k) {
                node_order.push(k);
                node_edges.insert(k, Vec::new());
            }
            node_edges.get_mut(&k).unwrap().push(edge.id);
        }
    }

    let track_label_of = |edge: &Edge| -> String {
        let els: Vec<String> = if edge.elements.is_empty() {
            vec![edge.element.clone()]
        } else {
            edge.elements.clone()
        };
        for element_id in els {
            if let Some(element) = element_by_id.get(&element_id) {
                if get_str(element, "type") != "track" {
                    continue;
                }
                let label = prop_str(element, "label", "").trim().to_string();
                if !label.is_empty() {
                    return label;
                }
            }
        }
        String::new()
    };

    let is_boundary = |node: &Key| -> bool {
        let incident = match node_edges.get(node) {
            Some(v) => v,
            None => return false,
        };
        if incident.len() == 1 {
            return true;
        }
        if switch_ends.contains(node) {
            return true;
        }
        if crossing_points.contains(node) {
            return true;
        }
        let np = key_point(*node);
        if near_any(np, &signal_points, ATTACH_TOL) {
            return true;
        }
        if near_any(np, &insulation_points, ATTACH_TOL) {
            return true;
        }
        let mut labels: HashSet<String> = HashSet::new();
        for eid in incident {
            if let Some(&pos) = by_id.get(eid) {
                let label = track_label_of(&edges[pos]);
                if !label.is_empty() {
                    labels.insert(label);
                }
            }
        }
        labels.len() > 1
    };

    let mut parent: Vec<usize> = (0..edges.len()).collect();
    let index_of: HashMap<usize, usize> = edges
        .iter()
        .enumerate()
        .map(|(pos, e)| (e.id, pos))
        .collect();

    for node in &node_order {
        if is_boundary(node) {
            continue;
        }
        let incident = match node_edges.get(node) {
            Some(v) if !v.is_empty() => v,
            _ => continue,
        };
        let first = match index_of.get(&incident[0]) {
            Some(&p) => p,
            None => continue,
        };
        for eid in &incident[1..] {
            if let Some(&p) = index_of.get(eid) {
                union(&mut parent, first, p);
            }
        }
    }

    let mut group_index: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
    for (pos, edge) in edges.iter().enumerate() {
        let _ = edge;
        let root = find(&mut parent, pos);
        if let Some(&gi) = group_index.get(&root) {
            groups[gi].1.push(pos);
        } else {
            group_index.insert(root, groups.len());
            groups.push((root, vec![pos]));
        }
    }

    let overrides: &Map<String, Value> = scheme
        .get("sectionNames")
        .and_then(Value::as_object)
        .unwrap_or_else(|| {
            static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
            EMPTY.get_or_init(Map::new)
        });

    let mut sections: Vec<Value> = Vec::new();
    for (_, group) in &groups {
        let group_edges: Vec<&Edge> = group.iter().map(|&pos| &edges[pos]).collect();
        let mut node_set: std::collections::BTreeSet<Key> = std::collections::BTreeSet::new();
        for edge in &group_edges {
            node_set.insert(edge.a);
            node_set.insert(edge.b);
        }
        let nodes: Vec<Key> = node_set.into_iter().collect();
        let boundaries: Vec<Key> = nodes
            .iter()
            .filter(|node| is_boundary(node))
            .cloned()
            .collect();

        let mut labels: Vec<String> = Vec::new();
        for edge in &group_edges {
            let label = track_label_of(edge);
            if !label.is_empty() {
                labels.push(label);
            }
        }
        let mut track = String::new();
        if !labels.is_empty() {
            let mut best_count = 0usize;
            for label in &labels {
                let count = labels.iter().filter(|l| *l == label).count();
                if count > best_count {
                    best_count = count;
                    track = label.clone();
                }
            }
        }

        let nodes_lookup: HashSet<Key> = nodes.iter().cloned().collect();
        let mut switches: Vec<String> = Vec::new();
        for element in elements {
            if get_str(element, "type") != "switch" {
                continue;
            }
            let id = get_str(element, "id");
            let point = key_of((get_f64(element, "x", 0.0), get_f64(element, "y", 0.0)));
            if nodes_lookup.contains(&point) && !switches.contains(&id) {
                switches.push(id);
            }
        }

        let mut points: Vec<Pt> = Vec::new();
        for edge in &group_edges {
            points.extend(edge.pts.iter().copied());
        }
        let count_pts = points.len().max(1) as f64;
        let sx: f64 = points.iter().map(|p| p.0).sum();
        let sy: f64 = points.iter().map(|p| p.1).sum();
        let cx = round_num(sx / count_pts, 2);
        let cy = round_num(sy / count_pts, 2);

        let track_part = if track.is_empty() {
            "—".to_string()
        } else {
            track.clone()
        };
        let bounds_part = boundaries
            .iter()
            .map(|k| {
                format!(
                    "{},{}",
                    py_num(k.0 as f64 / 100.0),
                    py_num(k.1 as f64 / 100.0)
                )
            })
            .collect::<Vec<_>>()
            .join(";");
        let center_part = format!("{},{}", py_num(cx), py_num(cy));
        let key = format!("{}|{}|{}", track_part, bounds_part, center_part);
        let custom = overrides
            .get(&key)
            .map(pystr)
            .unwrap_or_default()
            .trim()
            .to_string();
        let custom_bool = !custom.is_empty();

        let length = round_num(group_edges.iter().map(|e| e.length).sum::<f64>(), 2);
        let segments: Vec<Value> = group_edges
            .iter()
            .map(|e| {
                Value::Array(
                    e.pts
                        .iter()
                        .map(|p| json!([num(p.0), num(p.1)]))
                        .collect(),
                )
            })
            .collect();
        let edge_ids: Vec<Value> = group_edges
            .iter()
            .map(|e| int(e.id as i64))
            .collect();

        sections.push(json!({
            "id": key,
            "key": key,
            "track": track,
            "center": [num(cx), num(cy)],
            "bounds": boundaries.iter().map(|k| key_value(*k)).collect::<Vec<_>>(),
            "nodes": nodes.iter().map(|k| key_value(*k)).collect::<Vec<_>>(),
            "switches": switches,
            "signals": [],
            "length": num(length),
            "edges": edge_ids,
            "segments": segments,
            "name": "",
            "manual": false,
            "custom": custom_bool,
        }));
    }

    sections.sort_by(|a, b| {
        jstr(a, "track")
            .cmp(&jstr(b, "track"))
            .then_with(|| {
                let ay = a
                    .get("center")
                    .and_then(Value::as_array)
                    .and_then(|c| c.get(1))
                    .map(|v| as_f64(v, 0.0))
                    .unwrap_or(0.0);
                let by = b
                    .get("center")
                    .and_then(Value::as_array)
                    .and_then(|c| c.get(1))
                    .map(|v| as_f64(v, 0.0))
                    .unwrap_or(0.0);
                ay.total_cmp(&by)
            })
            .then_with(|| {
                let ax = a
                    .get("center")
                    .and_then(Value::as_array)
                    .and_then(|c| c.first())
                    .map(|v| as_f64(v, 0.0))
                    .unwrap_or(0.0);
                let bx = b
                    .get("center")
                    .and_then(Value::as_array)
                    .and_then(|c| c.first())
                    .map(|v| as_f64(v, 0.0))
                    .unwrap_or(0.0);
                ax.total_cmp(&bx)
            })
    });

    assign_signals_to_sections(&mut sections, elements);
    assign_section_names(&mut sections, elements, overrides);
    sections
}

fn assign_signals_to_sections(sections: &mut [Value], elements: &[Value]) {
    for section in sections.iter_mut() {
        set_field(section, "signals", json!([]));
    }
    for element in elements {
        if get_str(element, "type") != "signal" {
            continue;
        }
        let point = (get_f64(element, "x", 0.0), get_f64(element, "y", 0.0));
        let direction: Pt = if prop_str(element, "face", "left") == "right" {
            (1.0, 0.0)
        } else {
            (-1.0, 0.0)
        };
        let mut best: Option<(f64, usize)> = None;
        for (idx, section) in sections.iter().enumerate() {
            let nodes: Vec<Pt> = match section.get("nodes").and_then(Value::as_array) {
                Some(items) => items.iter().map(value_point).collect(),
                None => Vec::new(),
            };
            if !near_any(point, &nodes, ATTACH_TOL) {
                continue;
            }
            let center = section
                .get("center")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let cx = center.first().map(|v| as_f64(v, 0.0)).unwrap_or(0.0);
            let cy = center.get(1).map(|v| as_f64(v, 0.0)).unwrap_or(0.0);
            let step = (cx - point.0, cy - point.1);
            let length = step.0.hypot(step.1);
            if length < 1e-6 {
                continue;
            }
            let score = (step.0 * direction.0 + step.1 * direction.1) / length;
            if best.is_none() || score > best.unwrap().0 {
                best = Some((score, idx));
            }
        }
        if let Some((_, idx)) = best {
            let id = get_str(element, "id");
            if let Some(obj) = sections[idx].as_object_mut() {
                let entry = obj
                    .entry("signals".to_string())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Some(list) = entry.as_array_mut() {
                    list.push(Value::String(id));
                }
            }
        }
    }
}

fn auto_section_name(section: &Value, switch_numbers: &HashMap<String, String>) -> String {
    let switches: Vec<String> = section
        .get("switches")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(pystr).collect())
        .unwrap_or_default();
    if !switches.is_empty() {
        let mut numbers: Vec<i64> = Vec::new();
        for switch_id in &switches {
            let value = switch_numbers
                .get(switch_id)
                .cloned()
                .unwrap_or_default();
            if !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(n) = value.parse::<i64>() {
                    numbers.push(n);
                }
            }
        }
        if let Some(min) = numbers.iter().min() {
            return format!("{}СП", min);
        }
        return "СП".to_string();
    }
    let track = jstr(section, "track");
    if !track.is_empty() {
        return format!("{}П", track);
    }
    "УЧ".to_string()
}

fn assign_section_names(
    sections: &mut [Value],
    elements: &[Value],
    overrides: &Map<String, Value>,
) {
    let mut switch_numbers: HashMap<String, String> = HashMap::new();
    for el in elements {
        if get_str(el, "type") == "switch" {
            switch_numbers.insert(
                get_str(el, "id"),
                prop_str(el, "number", "").trim().to_string(),
            );
        }
    }
    let mut used: HashSet<String> = HashSet::new();
    for section in sections.iter_mut() {
        let id = jstr(section, "id");
        let custom = overrides
            .get(&id)
            .map(pystr)
            .unwrap_or_default()
            .trim()
            .to_string();
        if !custom.is_empty() {
            let name = truncate_chars(&custom, 40);
            set_field(section, "name", Value::String(name.clone()));
            set_field(section, "manual", Value::Bool(true));
            used.insert(name);
        }
    }
    for section in sections.iter_mut() {
        if !jstr(section, "name").is_empty() {
            continue;
        }
        let base = auto_section_name(section, &switch_numbers);
        let mut name = base.clone();
        let mut index = 2;
        while used.contains(&name) {
            name = format!("{}-{}", base, index);
            index += 1;
        }
        used.insert(name.clone());
        set_field(section, "name", Value::String(name));
    }
}

pub fn section_index(sections: &[Value]) -> HashMap<String, Value> {
    let mut index: HashMap<String, Value> = HashMap::new();
    for section in sections {
        index.insert(jstr(section, "id"), section.clone());
    }
    index
}

pub fn section_at(sections: &[Value], point: Pt, tolerance: f64) -> Option<Value> {
    let mut best: Option<(f64, Value)> = None;
    for section in sections {
        let segments = match section.get("segments").and_then(Value::as_array) {
            Some(s) => s,
            None => continue,
        };
        for segment in segments {
            let pts: Vec<Pt> = match segment.as_array() {
                Some(items) if items.len() >= 2 => items.iter().map(value_point).collect(),
                _ => continue,
            };
            let cum = cumulative(&pts);
            let (_, distance) = project(&pts, &cum, point);
            if distance <= tolerance
                && best.as_ref().map(|(d, _)| distance < *d).unwrap_or(true)
            {
                best = Some((distance, section.clone()));
            }
        }
    }
    best.map(|(_, section)| section)
}

pub fn sections_of_path(path: &[Pt], sections: &[Value]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for pair in path.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let middle = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        if let Some(section) = section_at(sections, middle, 0.08) {
            let id = jstr(&section, "id");
            if keys.last().map(|last| last != &id).unwrap_or(true) {
                keys.push(id);
            }
        }
    }
    keys
}

fn section_bounds_keys(section: &Value) -> Vec<Key> {
    section
        .get("bounds")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(value_key).collect())
        .unwrap_or_default()
}

fn section_nodes_points(section: &Value) -> Vec<Pt> {
    section
        .get("nodes")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(value_point).collect())
        .unwrap_or_default()
}

pub fn section_table(scheme: &Value) -> Vec<Value> {
    let sections = build_sections(scheme);
    let routes = arr(scheme, "routes");
    let mut elements: HashMap<String, &Value> = HashMap::new();
    for el in arr(scheme, "elements") {
        if let Some(id) = el.get("id").and_then(Value::as_str) {
            elements.insert(id.to_string(), el);
        }
    }

    let name_of = |element_id: &str| -> String {
        match elements.get(element_id) {
            None => "?".to_string(),
            Some(element) => {
                if get_str(element, "type") == "switch" {
                    let num = prop_str(element, "number", "").trim().to_string();
                    format!("№{}", if num.is_empty() { "?".to_string() } else { num })
                } else {
                    let label = prop_str(element, "label", "").trim().to_string();
                    if label.is_empty() {
                        "?".to_string()
                    } else {
                        label
                    }
                }
            }
        }
    };

    let mut rows: Vec<Value> = Vec::new();
    for section in &sections {
        let sid = jstr(section, "id");
        let used: Vec<&Value> = routes
            .iter()
            .filter(|r| {
                r.get("sections")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().any(|s| s.as_str() == Some(sid.as_str())))
                    .unwrap_or(false)
            })
            .collect();
        let bounds_text = section_bounds_keys(section)
            .iter()
            .map(|k| format!("{}; {}", py_num(k.0 as f64 / 100.0), py_num(k.1 as f64 / 100.0)))
            .collect::<Vec<_>>()
            .join("; ");
        let bounds_display = if bounds_text.is_empty() {
            "—".to_string()
        } else {
            bounds_text
        };
        let switches_text = section
            .get("switches")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|s| name_of(&pystr(s)))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let signals_text = section
            .get("signals")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|s| name_of(&pystr(s)))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let route_numbers: Vec<Value> = used
            .iter()
            .map(|r| Value::String(jstr(r, "number")))
            .collect();
        let track = {
            let t = jstr(section, "track");
            if t.is_empty() {
                "—".to_string()
            } else {
                t
            }
        };
        rows.push(json!({
            "id": sid,
            "name": jstr(section, "name"),
            "manual": section.get("manual").and_then(Value::as_bool).unwrap_or(false),
            "track": track,
            "bounds": bounds_display,
            "length": section.get("length").cloned().unwrap_or(num(0.0)),
            "switches": if switches_text.is_empty() { "—".to_string() } else { switches_text },
            "signals": if signals_text.is_empty() { "—".to_string() } else { signals_text },
            "routes": route_numbers,
            "routeCount": used.len(),
            "center": section.get("center").cloned().unwrap_or(Value::Null),
        }));
    }
    rows
}

pub fn route_section_matrix(scheme: &Value) -> Value {
    let sections = build_sections(scheme);
    let mut by_id: HashMap<String, Value> = HashMap::new();
    for s in &sections {
        by_id.insert(jstr(s, "id"), s.clone());
    }
    let mut routes: Vec<&Value> = arr(scheme, "routes").iter().collect();
    routes.sort_by(|a, b| natural_cmp(&jstr(a, "number"), &jstr(b, "number")));
    let columns: Vec<Value> = routes
        .iter()
        .map(|r| {
            json!({
                "id": jstr(r, "id"),
                "number": jstr(r, "number"),
                "name": jstr(r, "name"),
            })
        })
        .collect();

    let mut section_list: Vec<&Value> = by_id.values().collect();
    section_list.sort_by(|a, b| {
        jstr(a, "track")
            .cmp(&jstr(b, "track"))
            .then_with(|| center_f(a, 1).total_cmp(&center_f(b, 1)))
            .then_with(|| center_f(a, 0).total_cmp(&center_f(b, 0)))
    });

    let mut rows: Vec<Value> = Vec::new();
    for section in section_list {
        let sid = jstr(section, "id");
        let mut cells = Map::new();
        for route in &routes {
            let chain: Vec<Value> = route
                .get("sections")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if let Some(pos) = chain.iter().position(|s| s.as_str() == Some(sid.as_str())) {
                cells.insert(jstr(route, "id"), int(pos as i64 + 1));
            }
        }
        let track = {
            let t = jstr(section, "track");
            if t.is_empty() {
                "—".to_string()
            } else {
                t
            }
        };
        rows.push(json!({
            "id": sid,
            "name": jstr(section, "name"),
            "track": track,
            "length": section.get("length").cloned().unwrap_or(num(0.0)),
            "cells": Value::Object(cells),
        }));
    }
    json!({"columns": columns, "rows": rows})
}

fn center_f(section: &Value, index: usize) -> f64 {
    section
        .get("center")
        .and_then(Value::as_array)
        .and_then(|c| c.get(index))
        .map(|v| as_f64(v, 0.0))
        .unwrap_or(0.0)
}

pub fn validate_sections(scheme: &Value) -> Vec<Value> {
    let sections_list = build_sections(scheme);
    let mut sections: HashMap<String, Value> = HashMap::new();
    for s in &sections_list {
        sections.insert(jstr(s, "id"), s.clone());
    }
    let mut issues: Vec<Value> = Vec::new();
    if sections.is_empty() {
        return issues;
    }

    for route in arr(scheme, "routes") {
        let chain: Vec<String> = route
            .get("sections")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(pystr).collect())
            .unwrap_or_default();
        let number = {
            let n = jstr(route, "number");
            if n.is_empty() {
                "—".to_string()
            } else {
                n
            }
        };
        let missing = chain.iter().filter(|key| !sections.contains_key(*key)).count();
        if missing > 0 {
            issues.push(json!({
                "level": "error",
                "message": format!("Маршрут {}: участки не найдены — пересоберите маршрут по секциям.", number),
                "ids": [],
            }));
            continue;
        }
        for pair in chain.windows(2) {
            let first = &sections[&pair[0]];
            let second = &sections[&pair[1]];
            let shared = section_bounds_keys(first)
                .iter()
                .any(|k| section_bounds_keys(second).contains(k));
            if !shared {
                issues.push(json!({
                    "level": "warning",
                    "message": format!(
                        "Маршрут {}: участки «{}» и «{}» не имеют общей границы.",
                        number,
                        jstr(first, "name"),
                        jstr(second, "name")
                    ),
                    "ids": [],
                }));
                break;
            }
        }
        if let Some(first_key) = chain.first() {
            let signal_id = route.get("signal").and_then(Value::as_str);
            let signal = arr(scheme, "elements").iter().find(|el| {
                el.get("id").and_then(Value::as_str) == signal_id
            });
            if let Some(signal) = signal {
                if truthy(signal.get("id")) {
                    let first = &sections[first_key];
                    let sp = (get_f64(signal, "x", 0.0), get_f64(signal, "y", 0.0));
                    let nodes = section_nodes_points(first);
                    let near = near_any(sp, &nodes, 1.2);
                    let at = section_at(std::slice::from_ref(first), sp, 0.4).is_some();
                    if !near && !at {
                        issues.push(json!({
                            "level": "warning",
                            "message": format!(
                                "Маршрут {}: светофор {} не стоит в начале цепочки участков.",
                                number,
                                jstr(route, "signalLabel")
                            ),
                            "ids": [],
                        }));
                    }
                }
            }
        }
    }

    for section in sections.values() {
        if section_bounds_keys(section).is_empty() {
            issues.push(json!({
                "level": "warning",
                "message": format!(
                    "Участок «{}» не имеет границ (нет изостыков, стрелок или светофоров).",
                    jstr(section, "name")
                ),
                "ids": [],
            }));
        }
    }
    issues
}

// --------------------------------------------------------------------------
// Маршрут, заданный через участки
// --------------------------------------------------------------------------

fn walk_section(
    edges: &[Edge],
    by_id: &HashMap<usize, usize>,
    adjacency: &HashMap<Key, Vec<usize>>,
    allowed: &HashSet<usize>,
    cursor: Pt,
    targets: &[Key],
    travel: Pt,
) -> Option<(Vec<Part>, Key, Pt)> {
    let target_keys: HashSet<Key> = targets.iter().cloned().collect();
    struct Best {
        cost: Option<f64>,
        parts: Vec<Part>,
        end: Key,
        direction: Pt,
    }
    let mut best = Best {
        cost: None,
        parts: Vec::new(),
        end: (0, 0),
        direction: (1.0, 0.0),
    };

    #[allow(clippy::too_many_arguments)]
    fn search(
        node: Key,
        direction: Pt,
        visited: &HashSet<usize>,
        parts: &[Part],
        cost: f64,
        target_keys: &HashSet<Key>,
        adjacency: &HashMap<Key, Vec<usize>>,
        edges: &[Edge],
        by_id: &HashMap<usize, usize>,
        allowed: &HashSet<usize>,
        best: &mut Best,
    ) {
        if let Some(bc) = best.cost {
            if cost >= bc {
                return;
            }
        }
        if target_keys.contains(&node) {
            best.cost = Some(cost);
            best.parts = parts.to_vec();
            best.end = node;
            best.direction = direction;
            return;
        }
        if let Some(list) = adjacency.get(&node) {
            for &candidate_id in list {
                if !allowed.contains(&candidate_id) || visited.contains(&candidate_id) {
                    continue;
                }
                let candidate = match edge_of(edges, by_id, candidate_id) {
                    Some(c) => c,
                    None => continue,
                };
                let (piece, next_node) = edge_from_node(candidate, node);
                if piece.len() < 2 {
                    continue;
                }
                let last = piece[piece.len() - 1];
                let prev = piece[piece.len() - 2];
                let step = normalize((last.0 - prev.0, last.1 - prev.1));
                if step.0 * direction.0 + step.1 * direction.1 < -0.5 {
                    continue;
                }
                let extra = sum_dist(&piece);
                let mut new_parts = parts.to_vec();
                new_parts.push(Part {
                    edge: candidate_id,
                    pts: piece,
                });
                let mut new_visited = visited.clone();
                new_visited.insert(candidate_id);
                search(
                    key_of(key_point(next_node)),
                    step,
                    &new_visited,
                    &new_parts,
                    cost + extra,
                    target_keys,
                    adjacency,
                    edges,
                    by_id,
                    allowed,
                    best,
                );
            }
        }
    }

    let mut allowed_order: Vec<usize> = allowed.iter().cloned().collect();
    allowed_order.sort_unstable();
    for edge_id in allowed_order {
        let edge = match edge_of(edges, by_id, edge_id) {
            Some(e) => e,
            None => continue,
        };
        let cum = cumulative(&edge.pts);
        let (along, distance) = project(&edge.pts, &cum, cursor);
        if distance >= ATTACH_TOL {
            continue;
        }
        let total = *cum.last().unwrap_or(&0.0);
        for &forward in &[true, false] {
            let pts: Vec<Pt> = if forward {
                edge.pts.clone()
            } else {
                edge.pts.iter().rev().copied().collect()
            };
            let oriented = cumulative(&pts);
            let start = if forward { along } else { total - along };
            let head = slice(&pts, &oriented, start, total);
            if head.len() < 2 {
                continue;
            }
            let head_cost = sum_dist(&head);
            let h0 = head[0];
            let hl = head[head.len() - 1];
            let direction = normalize((hl.0 - h0.0, hl.1 - h0.1));
            if direction.0 * travel.0 + direction.1 * travel.1 < 0.03 {
                continue;
            }
            let mut visited: HashSet<usize> = HashSet::new();
            visited.insert(edge_id);
            let parts = vec![Part { edge: edge_id, pts: head.clone() }];
            search(
                key_of(hl),
                direction,
                &visited,
                &parts,
                head_cost,
                &target_keys,
                adjacency,
                edges,
                by_id,
                allowed,
                &mut best,
            );
        }
    }

    best.cost.map(|_| (best.parts, best.end, best.direction))
}

pub fn build_route_from_sections(
    scheme: &Value,
    keys: &[String],
    signal_id: &str,
) -> (Option<Value>, Option<String>) {
    let elements = arr(scheme, "elements");
    let sections = build_sections(scheme);
    let index = section_index(&sections);
    let mut chain: Vec<Value> = Vec::new();
    for key in keys {
        if let Some(section) = index.get(key) {
            chain.push(section.clone());
        }
    }
    if chain.is_empty() {
        return (None, Some("Участки не выбраны.".to_string()));
    }
    if chain.len() != keys.len() {
        return (
            None,
            Some("Часть участков не найдена — обновите список участков.".to_string()),
        );
    }

    let signals: Vec<Value> = elements
        .iter()
        .filter(|el| get_str(el, "type") == "signal")
        .cloned()
        .collect();
    let signal = match signals
        .iter()
        .find(|el| el.get("id").and_then(Value::as_str) == Some(signal_id))
    {
        Some(s) => s.clone(),
        None => return (None, Some("Не указан светофор маршрута.".to_string())),
    };

    let graph = build_graph(elements, Some(&attach_points(elements)));
    let edges = &graph.edges;
    let by_id: HashMap<usize, usize> = edges
        .iter()
        .enumerate()
        .map(|(pos, e)| (e.id, pos))
        .collect();
    let mut adjacency: HashMap<Key, Vec<usize>> = HashMap::new();
    for edge in edges {
        adjacency.entry(edge.a).or_default().push(edge.id);
        adjacency.entry(edge.b).or_default().push(edge.id);
    }

    let face = prop_str(&signal, "face", "left");
    let mut travel: Pt = if face == "right" {
        (1.0, 0.0)
    } else {
        (-1.0, 0.0)
    };
    let mut cursor: Pt = (get_f64(&signal, "x", 0.0), get_f64(&signal, "y", 0.0));

    let mut parts: Vec<Part> = Vec::new();
    for (position, section) in chain.iter().enumerate() {
        let allowed: HashSet<usize> = section
            .get("edges")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|v| v.as_i64()).map(|v| v as usize).collect())
            .unwrap_or_default();
        let entry_key = key_of(cursor);
        let targets: Vec<Key>;
        if position + 1 < chain.len() {
            let next_bounds = section_bounds_keys(&chain[position + 1]);
            let cur_bounds = section_bounds_keys(section);
            let shared: Vec<Key> = cur_bounds
                .into_iter()
                .filter(|k| next_bounds.contains(k))
                .collect();
            if shared.is_empty() {
                return (
                    None,
                    Some(format!(
                        "Участки «{}» и «{}» не граничат.",
                        jstr(section, "name"),
                        jstr(&chain[position + 1], "name")
                    )),
                );
            }
            targets = shared;
        } else {
            let bounds = section_bounds_keys(section);
            targets = if bounds.is_empty() {
                section
                    .get("nodes")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().map(value_key).collect())
                    .unwrap_or_default()
            } else {
                bounds
            };
        }
        let _ = entry_key;
        match walk_section(edges, &by_id, &adjacency, &allowed, cursor, &targets, travel) {
            None => {
                return (
                    None,
                    Some(format!("Не удалось пройти участок «{}».", jstr(section, "name"))),
                );
            }
            Some((piece_parts, end_key, new_dir)) => {
                parts.extend(piece_parts);
                cursor = key_point(end_key);
                travel = new_dir;
            }
        }
    }

    let (mut route, _) = assemble_route(
        edges,
        &by_id,
        &signal,
        &parts,
        elements,
        &signals,
        Some(&sections),
    );
    set_field(&mut route, "auto", Value::Bool(false));
    (Some(route), None)
}

// --------------------------------------------------------------------------
// Враждебность маршрутов
// --------------------------------------------------------------------------

fn directed_segments(path: &[Pt]) -> Vec<((Key, Key), i32)> {
    let mut out: Vec<((Key, Key), i32)> = Vec::new();
    for pair in path.windows(2) {
        let key_a = key_of(pair[0]);
        let key_b = key_of(pair[1]);
        if key_a == key_b {
            continue;
        }
        let (segment, direction) = if key_a <= key_b {
            ((key_a, key_b), 1)
        } else {
            ((key_b, key_a), -1)
        };
        if let Some(existing) = out.iter_mut().find(|(s, _)| *s == segment) {
            existing.1 = direction;
        } else {
            out.push((segment, direction));
        }
    }
    out
}

pub fn recompute_hostility(routes: &[Value]) -> Vec<Value> {
    let mut routes: Vec<Value> = routes.to_vec();
    struct Prepared {
        switches: HashMap<String, String>,
        segments: HashMap<(Key, Key), i32>,
    }
    let mut prepared: Vec<Prepared> = Vec::new();
    for route in &routes {
        let mut switches: HashMap<String, String> = HashMap::new();
        if let Some(items) = route.get("switches").and_then(Value::as_array) {
            for item in items {
                if truthy(item.get("id")) {
                    let id = pystr(item.get("id").unwrap());
                    let pos = match item.get("pos") {
                        None | Some(Value::Null) => "plus".to_string(),
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => pystr(other),
                    };
                    switches.insert(id, pos);
                }
            }
        }
        let segments: HashMap<(Key, Key), i32> = directed_segments(&path_points(route))
            .into_iter()
            .collect();
        prepared.push(Prepared { switches, segments });
    }

    for route in routes.iter_mut() {
        set_field(route, "hostile", json!([]));
    }

    for i in 0..prepared.len() {
        for j in (i + 1)..prepared.len() {
            let a = &prepared[i];
            let b = &prepared[j];
            let mut conflict = false;
            for (switch_id, position) in &a.switches {
                if let Some(other) = b.switches.get(switch_id) {
                    if other != position {
                        conflict = true;
                        break;
                    }
                }
            }
            if !conflict {
                for (segment, direction) in &a.segments {
                    if let Some(other) = b.segments.get(segment) {
                        if *other != *direction {
                            conflict = true;
                            break;
                        }
                    }
                }
            }
            if conflict {
                let a_id = routes[i].get("id").cloned().unwrap_or(Value::Null);
                let b_id = routes[j].get("id").cloned().unwrap_or(Value::Null);
                push_hostile(&mut routes[i], b_id);
                push_hostile(&mut routes[j], a_id);
            }
        }
    }
    routes
}

fn push_hostile(route: &mut Value, id: Value) {
    if let Some(obj) = route.as_object_mut() {
        let entry = obj
            .entry("hostile".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(list) = entry.as_array_mut() {
            list.push(id);
        }
    }
}

fn switch_number(scheme: &Value, element_id: &str) -> String {
    for el in arr(scheme, "elements") {
        if el.get("id").and_then(Value::as_str) == Some(element_id)
            && get_str(el, "type") == "switch"
        {
            let number = prop_str(el, "number", "").trim().to_string();
            return if number.is_empty() {
                "?".to_string()
            } else {
                number
            };
        }
    }
    "?".to_string()
}

pub fn hostility_pairs(scheme: &Value) -> Vec<Value> {
    let routes_list = arr(scheme, "routes");
    let mut routes: HashMap<String, &Value> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for r in routes_list {
        let id = jstr(r, "id");
        if !routes.contains_key(&id) {
            order.push(id.clone());
        }
        routes.insert(id, r);
    }
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut rows: Vec<Value> = Vec::new();
    for route_id in &order {
        let route = routes[route_id];
        let hostile_ids: Vec<String> = route
            .get("hostile")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(pystr).collect())
            .unwrap_or_default();
        for other_id in hostile_ids {
            let pair = if route_id.clone() <= other_id {
                (route_id.clone(), other_id.clone())
            } else {
                (other_id.clone(), route_id.clone())
            };
            if seen.contains(&pair) || !routes.contains_key(&other_id) {
                continue;
            }
            seen.insert(pair);
            let other = routes[&other_id];
            let mut mine: HashMap<String, String> = HashMap::new();
            for s in route.get("switches").and_then(Value::as_array).into_iter().flatten() {
                let sid = jstr(s, "id");
                let pos = jstr(s, "pos");
                mine.insert(sid, pos);
            }
            let mut theirs: HashMap<String, String> = HashMap::new();
            for s in other.get("switches").and_then(Value::as_array).into_iter().flatten() {
                theirs.insert(jstr(s, "id"), jstr(s, "pos"));
            }
            let common: Vec<String> = mine
                .iter()
                .filter(|(sid, pos)| {
                    theirs
                        .get(*sid)
                        .map(|other_pos| other_pos != *pos)
                        .unwrap_or(false)
                })
                .map(|(sid, _)| sid.clone())
                .collect();
            let reason = if !common.is_empty() {
                let numbers = common
                    .iter()
                    .map(|sid| format!("№{}", switch_number(scheme, sid)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("враждебные положения стрелок: {}", numbers)
            } else {
                "встречные маршруты по общему участку".to_string()
            };
            let a = {
                let n = jstr(route, "number");
                if n.is_empty() {
                    jstr(route, "id")
                } else {
                    n
                }
            };
            let b = {
                let n = jstr(other, "number");
                if n.is_empty() {
                    jstr(other, "id")
                } else {
                    n
                }
            };
            rows.push(json!({
                "a": a,
                "b": b,
                "aName": jstr(route, "name"),
                "bName": jstr(other, "name"),
                "reason": reason,
            }));
        }
    }
    rows
}

// --------------------------------------------------------------------------
// Таблицы
// --------------------------------------------------------------------------

pub fn route_table(scheme: &Value) -> Value {
    let routes = arr(scheme, "routes");
    let sections = build_sections(scheme);
    let mut names: HashMap<String, String> = HashMap::new();
    for s in &sections {
        names.insert(jstr(s, "id"), jstr(s, "name"));
    }
    let mut rows: Vec<(String, Value)> = Vec::new();
    for route in routes {
        let switches = route
            .get("switches")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let route_sections: Vec<String> = route
            .get("sections")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|key| names.get(&pystr(key)).cloned().unwrap_or_else(|| "?".to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let switches_text = switches
            .iter()
            .map(|item| {
                let pos = if jstr(item, "pos") == "plus" { '+' } else { '−' };
                format!("{}{}", switch_number(scheme, &jstr(item, "id")), pos)
            })
            .collect::<Vec<_>>()
            .join(", ");
        let hostile_ids: HashSet<String> = route
            .get("hostile")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(pystr).collect())
            .unwrap_or_default();
        let hostile: Vec<Value> = routes
            .iter()
            .filter(|r| hostile_ids.contains(&jstr(r, "id")))
            .map(|r| Value::String(jstr(r, "number")))
            .collect();
        let number = jstr(route, "number");
        let row = json!({
            "id": jstr(route, "id"),
            "number": number,
            "name": jstr(route, "name"),
            "kind": default_or(route, "kind", "train"),
            "type": default_or(route, "type", "receive"),
            "signal": default_or(route, "signalLabel", ""),
            "signalId": default_or(route, "signal", ""),
            "aspect": default_or(route, "aspect", ""),
            "direction": default_or(route, "direction", "odd"),
            "fromTrack": default_or(route, "fromTrack", ""),
            "toTrack": default_or(route, "toTrack", ""),
            "switches": switches_text,
            "switchCount": switches.len(),
            "sections": route_sections,
            "sectionsText": route_sections.join(" → "),
            "sectionCount": route_sections.len(),
            "length": route.get("length").cloned().unwrap_or(int(0)),
            "note": default_or(route, "note", ""),
            "auto": route.get("auto").and_then(Value::as_bool).unwrap_or(false),
            "hostile": hostile,
        });
        rows.push((number, row));
    }
    rows.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    Value::Array(rows.into_iter().map(|r| r.1).collect())
}

fn default_or(value: &Value, key: &str, default: &str) -> Value {
    match value.get(key) {
        None | Some(Value::Null) => Value::String(default.to_string()),
        Some(Value::String(s)) => Value::String(s.clone()),
        Some(other) => other.clone(),
    }
}

pub fn validate_routes(scheme: &Value) -> Vec<Value> {
    let elements = arr(scheme, "elements");
    let routes = arr(scheme, "routes");
    let mut signals: Vec<(String, &Value)> = Vec::new();
    let mut switches: Vec<(String, &Value)> = Vec::new();
    for el in elements {
        match get_str(el, "type").as_str() {
            "signal" => signals.push((get_str(el, "id"), el)),
            "switch" => switches.push((get_str(el, "id"), el)),
            _ => {}
        }
    }
    let signal_ids: HashSet<String> = signals.iter().map(|(id, _)| id.clone()).collect();
    let switch_ids: HashSet<String> = switches.iter().map(|(id, _)| id.clone()).collect();
    let mut issues: Vec<Value> = Vec::new();

    // --- привязка светофоров ---
    let track_labels: HashSet<String> = elements
        .iter()
        .filter(|e| get_str(e, "type") == "track")
        .map(|e| track_label(Some(e)))
        .collect();
    for el in elements {
        if get_str(el, "type") != "signal" {
            continue;
        }
        let binding = resolve_signal_track(elements, el);
        let label = prop_str(el, "label", "");
        let title = if !label.is_empty() {
            format!("светофор {}", label)
        } else {
            format!(
                "светофор ({}; {})",
                fmt_g(get_f64(el, "x", 0.0)),
                fmt_g(get_f64(el, "y", 0.0))
            )
        };
        let manual = binding
            .get("manual")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if manual {
            let binding_label = jstr(&binding, "label");
            if !track_labels.contains(&binding_label) {
                issues.push(json!({
                    "level": "warning",
                    "message": format!(
                        "{}: задан путь «{}», но такого пути на схеме нет.",
                        capitalize(&title),
                        binding_label
                    ),
                    "ids": [get_str(el, "id")],
                }));
            }
        } else {
            let distance = binding.get("distance").and_then(Value::as_f64);
            if distance.is_none() || distance.unwrap_or(0.0) > 0.5 {
                issues.push(json!({
                    "level": "warning",
                    "message": format!(
                        "{} не привязан к пути — поставьте его на путь или укажите путь вручную.",
                        capitalize(&title)
                    ),
                    "ids": [get_str(el, "id")],
                }));
            }
        }
        for (_, switch) in &switches {
            if (get_f64(switch, "x", 0.0) - get_f64(el, "x", 0.0)).abs() < 1e-6
                && (get_f64(switch, "y", 0.0) - get_f64(el, "y", 0.0)).abs() < 1e-6
            {
                let num = prop_str(switch, "number", "");
                let num = if num.is_empty() { "?" } else { num.as_str() };
                issues.push(json!({
                    "level": "warning",
                    "message": format!(
                        "{} совмещён с точкой стрелки №{}.",
                        capitalize(&title),
                        num
                    ),
                    "ids": [get_str(el, "id"), get_str(switch, "id")],
                }));
            }
        }
    }

    // --- маршруты ---
    let mut numbers: Vec<(String, usize)> = Vec::new();
    for route in routes {
        let number = jstr(route, "number").trim().to_string();
        if number.is_empty() {
            issues.push(json!({
                "level": "warning",
                "message": "У маршрута не указан номер.",
                "ids": [],
            }));
        } else if let Some(entry) = numbers.iter_mut().find(|(n, _)| *n == number) {
            entry.1 += 1;
        } else {
            numbers.push((number.clone(), 1));
        }
        let signal_id = route.get("signal").and_then(Value::as_str);
        let has_signal = signal_id
            .map(|s| signal_ids.contains(s))
            .unwrap_or(false);
        if !has_signal {
            let num = if number.is_empty() { "—" } else { number.as_str() };
            issues.push(json!({
                "level": "error",
                "message": format!(
                    "Маршрут {}: светофор не найден — пересоберите маршруты.",
                    num
                ),
                "ids": [],
            }));
        }
        if let Some(items) = route.get("switches").and_then(Value::as_array) {
            for item in items {
                let sid = jstr(item, "id");
                if !switch_ids.contains(&sid) {
                    let num = if number.is_empty() { "—" } else { number.as_str() };
                    issues.push(json!({
                        "level": "warning",
                        "message": format!(
                            "Маршрут {}: стрелка из маршрута больше не существует.",
                            num
                        ),
                        "ids": [],
                    }));
                    break;
                }
            }
        }
    }
    for (number, count) in &numbers {
        if *count > 1 {
            issues.push(json!({
                "level": "warning",
                "message": format!(
                    "Номер маршрута «{}» повторяется ({} раза).",
                    number, count
                ),
                "ids": [],
            }));
        }
    }

    for (sid, switch) in &switches {
        let used = routes.iter().any(|r| {
            r.get("switches")
                .and_then(Value::as_array)
                .map(|items| items.iter().any(|item| jstr(item, "id") == *sid))
                .unwrap_or(false)
        });
        if !used {
            let num = prop_str(switch, "number", "");
            let num = if num.is_empty() { "?".to_string() } else { num };
            issues.push(json!({
                "level": "info",
                "message": format!("Стрелка №{} не входит ни в один маршрут.", num),
                "ids": [sid.clone()],
            }));
        }
    }

    let hostile = hostility_pairs(scheme);
    if !hostile.is_empty() {
        issues.push(json!({
            "level": "info",
            "message": format!(
                "Враждебных маршрутов: {} пар — они не могут быть установлены одновременно.",
                hostile.len()
            ),
            "ids": [],
        }));
    }

    if routes.is_empty() && !signals.is_empty() {
        issues.push(json!({
            "level": "info",
            "message": "Маршруты не заданы — нажмите «Собрать маршруты» во вкладке «Маршруты».",
            "ids": [],
        }));
    }
    issues
}

pub fn route_short_name(
    route: &Value,
    chain: &[String],
    names: &HashMap<String, String>,
) -> String {
    let route_type = {
        let t = jstr(route, "type");
        if t.is_empty() {
            "receive".to_string()
        } else {
            t
        }
    };
    let first = chain
        .first()
        .and_then(|key| names.get(key))
        .cloned()
        .unwrap_or_default();
    let last = chain
        .last()
        .and_then(|key| names.get(key))
        .cloned()
        .unwrap_or_default();
    if route_type == "receive" {
        return if !last.is_empty() {
            format!("На {}", last)
        } else {
            "Приём".to_string()
        };
    }
    if !first.is_empty() && !last.is_empty() && first == last {
        return format!("По {}", first);
    }
    if !first.is_empty() && !last.is_empty() {
        return format!("С {} на {}", first, last);
    }
    if !first.is_empty() {
        return format!("С {}", first);
    }
    jstr(route, "name")
}

pub fn route_dependency_table(scheme: &Value) -> Value {
    let elements = arr(scheme, "elements");
    let sections = build_sections(scheme);
    let mut names: HashMap<String, String> = HashMap::new();
    for section in &sections {
        names.insert(jstr(section, "id"), jstr(section, "name"));
    }
    let mut routes: Vec<Value> = arr(scheme, "routes").to_vec();

    routes.sort_by(|a, b| {
        let da = direction_order(&jstr(a, "direction"));
        let db = direction_order(&jstr(b, "direction"));
        da.cmp(&db)
            .then_with(|| type_order(&jstr(a, "type")).cmp(&type_order(&jstr(b, "type"))))
            .then_with(|| natural_cmp(&jstr(a, "number"), &jstr(b, "number")))
    });

    let switches: Vec<Value> = elements
        .iter()
        .filter(|el| get_str(el, "type") == "switch")
        .cloned()
        .collect();

    let switch_state = |route: &Value, switch_id: &str| -> Option<String> {
        for item in route.get("switches").and_then(Value::as_array).into_iter().flatten() {
            if jstr(item, "id") == switch_id {
                return Some(if jstr(item, "pos") == "plus" {
                    "+".to_string()
                } else {
                    "−".to_string()
                });
            }
        }
        None
    };

    let mut states: HashMap<String, Vec<Option<String>>> = HashMap::new();
    for el in &switches {
        let id = jstr(el, "id");
        let key: Vec<Option<String>> = routes
            .iter()
            .map(|route| switch_state(route, &id))
            .collect();
        states.insert(id, key);
    }
    let mut grouped: Vec<(Vec<Option<String>>, Vec<Value>)> = Vec::new();
    let mut group_index: HashMap<String, usize> = HashMap::new();
    for el in &switches {
        let id = jstr(el, "id");
        let key = states.get(&id).cloned().unwrap_or_default();
        let all_none = key.iter().all(|v| v.is_none());
        if all_none {
            continue;
        }
        let key_str = key
            .iter()
            .map(|v| v.clone().unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\u{1}");
        if let Some(&gi) = group_index.get(&key_str) {
            grouped[gi].1.push(el.clone());
        } else {
            group_index.insert(key_str, grouped.len());
            grouped.push((key, vec![el.clone()]));
        }
    }

    let mut switch_columns: Vec<Value> = Vec::new();
    for (key, mut items) in grouped {
        items.sort_by(|a, b| natural_cmp(&prop_str(a, "number", ""), &prop_str(b, "number", "")));
        let ids: Vec<String> = items.iter().map(|e| jstr(e, "id")).collect();
        let numbers: Vec<String> = items
            .iter()
            .map(|e| {
                let n = prop_str(e, "number", "").trim().to_string();
                if n.is_empty() {
                    "?".to_string()
                } else {
                    n
                }
            })
            .collect();
        let states_json: Vec<Value> = key
            .iter()
            .map(|v| match v {
                Some(s) => Value::String(s.clone()),
                None => Value::Null,
            })
            .collect();
        switch_columns.push(json!({
            "id": ids.join("+"),
            "ids": ids,
            "label": numbers.join("/"),
            "numbers": numbers,
            "states": states_json,
        }));
    }
    switch_columns.sort_by(|a, b| {
        let na = a
            .get("numbers")
            .and_then(Value::as_array)
            .and_then(|x| x.first())
            .map(pystr)
            .unwrap_or_default();
        let nb = b
            .get("numbers")
            .and_then(Value::as_array)
            .and_then(|x| x.first())
            .map(pystr)
            .unwrap_or_default();
        natural_cmp(&na, &nb)
    });

    let mut used: HashSet<String> = HashSet::new();
    for route in &routes {
        if let Some(items) = route.get("sections").and_then(Value::as_array) {
            for s in items {
                used.insert(pystr(s));
            }
        }
    }
    let section_columns: Vec<Value> = sections
        .iter()
        .filter(|s| used.contains(&jstr(s, "id")))
        .map(|s| {
            let track = {
                let t = jstr(s, "track");
                if t.is_empty() {
                    "—".to_string()
                } else {
                    t
                }
            };
            json!({"id": jstr(s, "id"), "name": jstr(s, "name"), "track": track})
        })
        .collect();

    let mut rows: Vec<Value> = Vec::new();
    let mut groups: Vec<Value> = Vec::new();
    let mut type_order_list: Vec<String> = ROUTE_TYPE_ORDER.iter().map(|s| s.to_string()).collect();
    let mut extra_types: Vec<String> = routes
        .iter()
        .map(|r| jstr(r, "type"))
        .filter(|t| !ROUTE_TYPE_ORDER.contains(&t.as_str()))
        .collect();
    extra_types.sort();
    extra_types.dedup();
    type_order_list.extend(extra_types);

    for direction in ["odd", "even"] {
        let direction_routes: Vec<&Value> = routes
            .iter()
            .filter(|r| jstr(r, "direction") == direction)
            .collect();
        if direction_routes.is_empty() {
            continue;
        }
        let mut types: Vec<Value> = Vec::new();
        let mut direction_start = true;
        for type_name in &type_order_list {
            let type_routes: Vec<&Value> = direction_routes
                .iter()
                .filter(|r| jstr(r, "type") == *type_name)
                .cloned()
                .collect();
            if type_routes.is_empty() {
                continue;
            }
            types.push(json!({
                "type": type_name,
                "label": route_type_label(type_name),
                "count": type_routes.len(),
            }));
            for (position, route) in type_routes.iter().enumerate() {
                let chain: Vec<String> = route
                    .get("sections")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().map(pystr).collect())
                    .unwrap_or_default();
                let mut switches_cells = Map::new();
                for column in &switch_columns {
                    let cid = jstr(column, "id");
                    let idx = rows.len();
                    let value = column
                        .get("states")
                        .and_then(Value::as_array)
                        .and_then(|st| st.get(idx))
                        .cloned()
                        .unwrap_or(Value::Null);
                    if truthy(Some(&value)) {
                        switches_cells.insert(cid, value);
                    }
                }
                let mut sections_cells = Map::new();
                for column in &section_columns {
                    let cid = jstr(column, "id");
                    if let Some(pos) = chain.iter().position(|c| *c == cid) {
                        sections_cells.insert(cid, int(pos as i64 + 1));
                    }
                }
                let short_name = route_short_name(route, &chain, &names);
                rows.push(json!({
                    "id": jstr(route, "id"),
                    "number": jstr(route, "number"),
                    "name": jstr(route, "name"),
                    "shortName": short_name,
                    "signal": default_or(route, "signalLabel", ""),
                    "kind": default_or(route, "kind", "train"),
                    "type": type_name,
                    "typeLabel": route_type_label(type_name),
                    "direction": direction,
                    "directionStart": direction_start,
                    "typeStart": position == 0,
                    "switches": Value::Object(switches_cells),
                    "sections": Value::Object(sections_cells),
                }));
                direction_start = false;
            }
        }
        let dir_label = if direction == "odd" {
            "Нечётное направление"
        } else {
            "Чётное направление"
        };
        groups.push(json!({
            "direction": direction,
            "label": dir_label,
            "count": direction_routes.len(),
            "types": types,
        }));
    }

    let _ = names;
    json!({
        "rows": rows,
        "groups": groups,
        "switchColumns": switch_columns,
        "sectionColumns": section_columns,
        "comment": "Таблица основных маршрутов: «+» — стрелка в плюсовом положении, «−» — в минусовом, пусто — стрелка в маршрут не входит. В клетке участка — его номер по порядку движения в маршруте.",
    })
}

fn direction_order(direction: &str) -> i32 {
    match direction {
        "odd" => 0,
        "even" => 1,
        _ => 9,
    }
}

fn type_order(t: &str) -> i32 {
    ROUTE_TYPE_ORDER
        .iter()
        .position(|x| *x == t)
        .map(|p| p as i32)
        .unwrap_or(9)
}

pub fn dependency_table(scheme: &Value) -> Value {
    let routes = arr(scheme, "routes");
    let mut ordered: Vec<&Value> = routes.iter().collect();
    ordered.sort_by(|a, b| natural_cmp(&jstr(a, "number"), &jstr(b, "number")));
    let columns: Vec<Value> = ordered
        .iter()
        .map(|r| {
            json!({
                "id": jstr(r, "id"),
                "number": jstr(r, "number"),
                "name": jstr(r, "name"),
            })
        })
        .collect();

    let mut rows: Vec<(String, Value)> = Vec::new();
    for el in arr(scheme, "elements") {
        if get_str(el, "type") != "switch" {
            continue;
        }
        let id = jstr(el, "id");
        let mut cells = Map::new();
        for route in &ordered {
            for item in route.get("switches").and_then(Value::as_array).into_iter().flatten() {
                if jstr(item, "id") == id {
                    let pos = if jstr(item, "pos") == "plus" { "+" } else { "−" };
                    cells.insert(jstr(route, "id"), Value::String(pos.to_string()));
                    break;
                }
            }
        }
        let number = {
            let n = prop_str(el, "number", "");
            if n.is_empty() {
                "—".to_string()
            } else {
                n
            }
        };
        let mark = prop_str(el, "mark", "");
        let hand = if geo::hand_sign(el) > 0.0 {
            "правая"
        } else {
            "левая"
        };
        let route_count = cells.len();
        let row = json!({
            "id": id,
            "number": number,
            "mark": mark,
            "hand": hand,
            "x": el.get("x").cloned().unwrap_or(Value::Null),
            "y": el.get("y").cloned().unwrap_or(Value::Null),
            "cells": Value::Object(cells),
            "routeCount": route_count,
        });
        rows.push((number, row));
    }
    rows.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    json!({"columns": columns, "rows": rows.into_iter().map(|r| r.1).collect::<Vec<_>>()})
}
