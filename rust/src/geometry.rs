//! Геометрия элементов схемы (точный перенос railway/geometry.py).

use serde_json::{json, Value};

use crate::catalog::{self, GRID};
use crate::jsonutil::*;

pub type P = (f64, f64);

pub const DASH_LENGTH_RATIO: f64 = 0.45;
pub const DASH_OFFSET: f64 = 0.5;
pub const DASH_WIDTH: f64 = 2.2;

pub fn prop(el: &Value, key: &str, default: Option<Value>) -> Value {
    if let Some(v) = el.get(key) {
        if !v.is_null() {
            return v.clone();
        }
    }
    if let Some(t) = el.get("type").and_then(Value::as_str) {
        if let Some(d) = catalog::prop_default(t, key) {
            return d;
        }
    }
    default.unwrap_or(Value::Null)
}

pub fn hand_sign(el: &Value) -> f64 {
    if prop(el, "hand", Some(json!("right"))).as_str() == Some("right") {
        1.0
    } else {
        -1.0
    }
}

pub fn branch_sign(el: &Value) -> f64 {
    if prop(el, "branch", Some(json!("down"))).as_str() == Some("down") {
        1.0
    } else {
        -1.0
    }
}

pub fn sample_quad(p0: P, p1: P, p2: P, steps: usize) -> Vec<P> {
    if steps == 0 {
        return vec![p0];
    }
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let u = 1.0 - t;
        pts.push((
            u * u * p0.0 + 2.0 * u * t * p1.0 + t * t * p2.0,
            u * u * p0.1 + 2.0 * u * t * p1.1 + t * t * p2.1,
        ));
    }
    pts
}

fn x_y(el: &Value) -> (f64, f64) {
    (get_f64(el, "x", 0.0), get_f64(el, "y", 0.0))
}

fn prop_f(el: &Value, key: &str, default: f64) -> f64 {
    let v = prop(el, key, None);
    if v.is_null() {
        default
    } else {
        as_f64(&v, default)
    }
}

pub fn branch_points(el: &Value) -> Vec<P> {
    let (x, y) = x_y(el);
    let s = hand_sign(el);
    let length = prop_f(el, "len", 3.0);
    let dy = branch_sign(el) * prop_f(el, "rise", 1.0);
    vec![(x, y), (x + s * length, y + dy)]
}

pub fn position_dash(el: &Value) -> (P, P) {
    let (x, y) = x_y(el);
    let s = hand_sign(el);
    let length = prop_f(el, "len", 3.0);
    let dy = branch_sign(el) * prop_f(el, "rise", 1.0);

    let point = (x, y);
    let straight = (x + s * length, y);
    let branch = (x + s * length, y + dy);
    let (start, end, other) = if prop(el, "pos", Some(json!("plus"))).as_str() == Some("plus") {
        (point, straight, branch)
    } else {
        (point, branch, straight)
    };

    let direction = (end.0 - start.0, end.1 - start.1);
    let other_direction = (other.0 - point.0, other.1 - point.1);
    let n0 = direction.0.hypot(direction.1);
    let norm = if n0 == 0.0 { 1.0 } else { n0 };
    let along = (direction.0 / norm, direction.1 / norm);
    let mut normal = (-along.1, along.0);
    if normal.0 * other_direction.0 + normal.1 * other_direction.1 > 0.0 {
        normal = (-normal.0, -normal.1);
    }

    let middle = (
        (start.0 + end.0) / 2.0 + normal.0 * DASH_OFFSET,
        (start.1 + end.1) / 2.0 + normal.1 * DASH_OFFSET,
    );
    let half = length * DASH_LENGTH_RATIO / 2.0;
    (
        (middle.0 - along.0 * half, middle.1 - along.1 * half),
        (middle.0 + along.0 * half, middle.1 + along.1 * half),
    )
}

pub fn ports(el: &Value) -> Vec<Value> {
    let t = el.get("type").and_then(Value::as_str).unwrap_or("");
    let (x, y) = x_y(el);
    match t {
        "track" => {
            let ln = prop_f(el, "len", 10.0);
            vec![
                json!({"name":"a","x":x,"y":y}),
                json!({"name":"b","x":x + ln,"y":y}),
            ]
        }
        "switch" => {
            let s = hand_sign(el);
            let ln = prop_f(el, "len", 3.0);
            let dy = branch_sign(el) * prop_f(el, "rise", 1.0);
            vec![
                json!({"name":"point","x":x,"y":y}),
                json!({"name":"straight","x":x + s * ln,"y":y}),
                json!({"name":"branch","x":x + s * ln,"y":y + dy}),
            ]
        }
        "crossing" => {
            let ln = prop_f(el, "len", 3.0);
            let mut dy = prop_f(el, "rise", 1.0);
            if prop(el, "dir", Some(json!("down"))).as_str() == Some("up") {
                dy = -dy;
            }
            vec![
                json!({"name":"a1","x":x,"y":y}),
                json!({"name":"a2","x":x + ln,"y":y + dy}),
                json!({"name":"b1","x":x,"y":y + dy}),
                json!({"name":"b2","x":x + ln,"y":y}),
            ]
        }
        "bumper" => vec![json!({"name":"track","x":x,"y":y})],
        _ => vec![json!({"name":"at","x":x,"y":y})],
    }
}

pub fn rail_lines(el: &Value) -> Vec<Vec<P>> {
    let t = el.get("type").and_then(Value::as_str).unwrap_or("");
    let (x, y) = x_y(el);
    match t {
        "track" => {
            let ln = prop_f(el, "len", 10.0);
            vec![vec![(x, y), (x + ln, y)]]
        }
        "switch" => {
            let s = hand_sign(el);
            let ln = prop_f(el, "len", 3.0);
            vec![
                vec![(x, y), (x + s * ln, y)],
                branch_points(el),
            ]
        }
        "crossing" => {
            let p = ports(el);
            let get = |name: &str| -> P {
                p.iter()
                    .find(|q| q["name"].as_str() == Some(name))
                    .map(|q| (get_f64(q, "x", 0.0), get_f64(q, "y", 0.0)))
                    .unwrap_or((x, y))
            };
            vec![vec![get("a1"), get("a2")], vec![get("b1"), get("b2")]]
        }
        "bumper" => vec![vec![(x, y), (x, y)]],
        _ => Vec::new(),
    }
}

pub fn bbox(el: &Value) -> (f64, f64, f64, f64) {
    let t = el.get("type").and_then(Value::as_str).unwrap_or("");
    let (x, y) = x_y(el);
    match t {
        "platform" => {
            let w = prop_f(el, "w", 10.0);
            let h = prop_f(el, "h", 0.8);
            (x, y, x + w, y + h)
        }
        "boundary" => {
            let h = prop_f(el, "h", 6.0);
            let label = prop_str(el, "label");
            let lw = label.chars().count() as f64 * 10.5 * 0.58 / GRID;
            (x - 0.2, y - h / 2.0, x + (0.3_f64).max(0.3 + lw), y + h / 2.0 + 0.9)
        }
        "text" => {
            let txt = prop_str(el, "text");
            let size = prop_f(el, "size", 14.0);
            let lines: Vec<&str> = txt.split('\n').collect();
            let mut max_len = 0usize;
            for s in &lines {
                let n = s.chars().count();
                if n > max_len {
                    max_len = n;
                }
            }
            let width = max_len as f64 * size * 0.58 / GRID;
            let height = lines.len() as f64 * size * 1.35 / GRID;
            let align = prop(el, "align", Some(json!("center")));
            let x0 = match align.as_str() {
                Some("left") => x,
                Some("right") => x - width,
                _ => x - width / 2.0,
            };
            (x0, y - height * 0.8, x0 + width, y + height * 0.35)
        }
        "arrow" => {
            let ln = prop_f(el, "len", 6.0);
            let sign = if prop(el, "dir", Some(json!("right"))).as_str() == Some("right") {
                1.0
            } else {
                -1.0
            };
            let tip = x + sign * ln;
            let label = prop_str(el, "label");
            let half = label.chars().count() as f64 * 11.5 * 0.58 / GRID / 2.0;
            (x.min(tip) - half, y - 1.4, x.max(tip) + half, y + 2.2)
        }
        "signal" => {
            let h = signal_height(el);
            let sign = if prop(el, "side", Some(json!("up"))).as_str() == Some("up") {
                -1.0
            } else {
                1.0
            };
            let ya = y + sign * h;
            (x - 1.0, y.min(ya) - 0.4, x + 1.0, y.max(ya) + 0.4)
        }
        "limitpost" => {
            let sign = if prop(el, "side", Some(json!("up"))).as_str() == Some("up") {
                -1.0
            } else {
                1.0
            };
            let ya = y + sign * 1.2;
            (x - 0.8, y.min(ya) - 0.4, x + 0.8, y.max(ya) + 0.4)
        }
        "insulation" => (x - 0.8, y - 0.6, x + 0.8, y + 0.6),
        "switch" => {
            let ln = prop_f(el, "len", 3.0);
            // В Python берётся raw rise (положительный), без знака branch.
            let dy = prop_f(el, "rise", 1.0);
            let s = hand_sign(el);
            (
                x.min(x + s * ln) - 0.6,
                y - 0.8,
                x.max(x + s * ln) + 0.6,
                y + dy + 0.8,
            )
        }
        _ => {
            let pts: Vec<P> = rail_lines(el).into_iter().flatten().collect();
            if pts.is_empty() {
                return (x - 1.0, y - 1.0, x + 1.0, y + 1.0);
            }
            let mut x0 = f64::INFINITY;
            let mut y0 = f64::INFINITY;
            let mut x1 = f64::NEG_INFINITY;
            let mut y1 = f64::NEG_INFINITY;
            for p in pts {
                if p.0 < x0 {
                    x0 = p.0;
                }
                if p.1 < y0 {
                    y0 = p.1;
                }
                if p.0 > x1 {
                    x1 = p.0;
                }
                if p.1 > y1 {
                    y1 = p.1;
                }
            }
            (x0, y0, x1, y1)
        }
    }
}

fn prop_str(el: &Value, key: &str) -> String {
    let v = prop(el, key, None);
    if v.is_null() {
        String::new()
    } else {
        value_to_string(&v)
    }
}

pub fn signal_metrics(el: &Value) -> Value {
    let (head_w, mut head_h, lens, mast_h) =
        if prop(el, "kind", Some(json!("mast"))).as_str() == Some("dwarf") {
            (0.72, 0.80, 0.125, 0.10)
        } else {
            (0.56, 1.05, 0.115, 0.75)
        };
    let count = if el.get("type").and_then(Value::as_str) == Some("signal") {
        catalog::signal_lamp_kinds(el).len()
    } else {
        3
    };
    let min_h = lens * 2.6 * (count.max(1) as f64);
    if min_h > head_h {
        head_h = round_num(min_h, 3);
    }
    json!({"head_w": head_w, "head_h": head_h, "lens": lens, "mast_h": mast_h})
}

pub fn signal_height(el: &Value) -> f64 {
    let m = signal_metrics(el);
    get_f64(&m, "mast_h", 0.0) + get_f64(&m, "head_h", 0.0)
}

pub fn scheme_bbox(elements: &[Value], pad: f64) -> (f64, f64, f64, f64) {
    if elements.is_empty() {
        return (-10.0, -6.0, 30.0, 6.0);
    }
    let boxes: Vec<(f64, f64, f64, f64)> = elements.iter().map(bbox).collect();
    let x0 = boxes.iter().map(|b| b.0).fold(f64::INFINITY, f64::min) - pad;
    let y0 = boxes.iter().map(|b| b.1).fold(f64::INFINITY, f64::min) - pad;
    let x1 = boxes.iter().map(|b| b.2).fold(f64::NEG_INFINITY, f64::max) + pad;
    let y1 = boxes.iter().map(|b| b.3).fold(f64::NEG_INFINITY, f64::max) + pad;
    (x0, y0, x1, y1)
}

pub fn total_length_units(elements: &[Value]) -> f64 {
    let mut total = 0.0;
    for el in elements {
        if matches!(
            el.get("type").and_then(Value::as_str),
            Some("track" | "switch" | "crossing")
        ) {
            for line in rail_lines(el) {
                for pair in line.windows(2) {
                    let dx = pair[1].0 - pair[0].0;
                    let dy = pair[1].1 - pair[0].1;
                    total += dx.hypot(dy);
                }
            }
        }
    }
    total
}
