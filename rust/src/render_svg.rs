//! Серверный SVG-рендерер (точный перенос railway/render_svg.py).

use serde_json::Value;

use crate::catalog::GRID;
use crate::geometry as geo;
use crate::geometry::signal_metrics;
use crate::jsonutil::*;

pub const RAIL: &str = "#1f2933";
pub const TEXT: &str = "#10202e";
pub const MUTED: &str = "#5b6b7c";
pub const ACCENT: &str = "#b45309";
pub const PLATFORM_FILL: &str = "#e8eef5";
pub const PLATFORM_STROKE: &str = "#8fa3b8";

pub const FONT: &str = "'Segoe UI', Roboto, 'Helvetica Neue', Arial, sans-serif";

fn f(value: f64) -> String {
    // Форматирование как f"{value:.2}" с удалением хвостовых нулей и точки
    let s = format!("{:.2}", value);
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

struct Frame {
    x0: f64,
    y0: f64,
    k: f64,
}

impl Frame {
    fn new(x0: f64, y0: f64, zoom: f64) -> Self {
        Frame {
            x0,
            y0,
            k: GRID * zoom,
        }
    }
    fn px(&self, x: f64) -> f64 {
        (x - self.x0) * self.k
    }
    fn py(&self, y: f64) -> f64 {
        (y - self.y0) * self.k
    }
    fn point(&self, p: (f64, f64)) -> String {
        format!("{},{}", f(self.px(p.0)), f(self.py(p.1)))
    }
    fn path(&self, pts: &[(f64, f64)]) -> String {
        let mut out = String::from("M ");
        let parts: Vec<String> = pts.iter().map(|p| self.point(*p)).collect();
        out.push_str(&parts.join(" L "));
        out
    }
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn text(
    x: f64,
    y: f64,
    value: &str,
    size: f64,
    anchor: &str,
    fill: &str,
    weight: &str,
    halo: bool,
    rotate: Option<f64>,
    opacity: Option<f64>,
    extra: &str,
) -> String {
    let mut attrs: Vec<String> = Vec::new();
    attrs.push(format!("x=\"{}\"", f(x)));
    attrs.push(format!("y=\"{}\"", f(y)));
    attrs.push(format!("font-family=\"{}\"", FONT));
    attrs.push(format!("font-size=\"{}\"", f(size)));
    attrs.push(format!("text-anchor=\"{}\"", anchor));
    attrs.push(format!("fill=\"{}\"", fill));
    if weight != "400" {
        attrs.push(format!("font-weight=\"{}\"", weight));
    }
    if halo {
        attrs.push(
            "stroke=\"#ffffff\" stroke-width=\"3.5\" stroke-linejoin=\"round\" paint-order=\"stroke\""
                .to_string(),
        );
    }
    if let Some(rot) = rotate {
        attrs.push(format!(
            "transform=\"rotate({} {} {})\"",
            f(rot),
            f(x),
            f(y)
        ));
    }
    if let Some(op) = opacity {
        attrs.push(format!("opacity=\"{}\"", f(op)));
    }
    if !extra.is_empty() {
        attrs.push(extra.to_string());
    }
    let body = escape_xml(value).replace('\n', "</tspan><tspan>");
    format!(
        "<text {}><tspan>{}</tspan></text>",
        attrs.join(" "),
        body
    )
}

#[allow(clippy::too_many_arguments)]
fn line(
    fr: &Frame,
    a: (f64, f64),
    b: (f64, f64),
    width: f64,
    color: &str,
    dash: Option<&str>,
    cap: &str,
    opacity: Option<f64>,
) -> String {
    let mut attrs: Vec<String> = Vec::new();
    attrs.push(format!("x1=\"{}\"", f(fr.px(a.0))));
    attrs.push(format!("y1=\"{}\"", f(fr.py(a.1))));
    attrs.push(format!("x2=\"{}\"", f(fr.px(b.0))));
    attrs.push(format!("y2=\"{}\"", f(fr.py(b.1))));
    attrs.push(format!("stroke=\"{}\"", color));
    attrs.push(format!("stroke-width=\"{}\"", f(width)));
    attrs.push(format!("stroke-linecap=\"{}\"", cap));
    if let Some(d) = dash {
        if !d.is_empty() {
            attrs.push(format!("stroke-dasharray=\"{}\"", d));
        }
    }
    if let Some(op) = opacity {
        attrs.push(format!("opacity=\"{}\"", f(op)));
    }
    format!("<line {}/>", attrs.join(" "))
}

fn poly(
    fr: &Frame,
    pts: &[(f64, f64)],
    width: f64,
    color: &str,
    dash: Option<&str>,
) -> String {
    let mut attrs: Vec<String> = Vec::new();
    attrs.push(format!("d=\"{}\"", fr.path(pts)));
    attrs.push("fill=\"none\"".to_string());
    attrs.push(format!("stroke=\"{}\"", color));
    attrs.push(format!("stroke-width=\"{}\"", f(width)));
    attrs.push("stroke-linecap=\"round\"".to_string());
    attrs.push("stroke-linejoin=\"round\"".to_string());
    if let Some(d) = dash {
        if !d.is_empty() {
            attrs.push(format!("stroke-dasharray=\"{}\"", d));
        }
    }
    format!("<path {}/>", attrs.join(" "))
}

fn circle(cx: f64, cy: f64, r: f64, fill: &str, stroke: Option<&str>, width: f64) -> String {
    let mut attrs: Vec<String> = Vec::new();
    attrs.push(format!("cx=\"{}\"", f(cx)));
    attrs.push(format!("cy=\"{}\"", f(cy)));
    attrs.push(format!("r=\"{}\"", f(r)));
    attrs.push(format!("fill=\"{}\"", fill));
    if let Some(s) = stroke {
        if !s.is_empty() {
            attrs.push(format!("stroke=\"{}\"", s));
            attrs.push(format!("stroke-width=\"{}\"", f(width)));
        }
    }
    format!("<circle {}/>", attrs.join(" "))
}

#[allow(clippy::too_many_arguments)]
fn rect(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    fill: &str,
    stroke: Option<&str>,
    width: f64,
    rx: f64,
) -> String {
    let mut attrs: Vec<String> = Vec::new();
    attrs.push(format!("x=\"{}\"", f(x)));
    attrs.push(format!("y=\"{}\"", f(y)));
    attrs.push(format!("width=\"{}\"", f(w)));
    attrs.push(format!("height=\"{}\"", f(h)));
    attrs.push(format!("fill=\"{}\"", fill));
    if let Some(s) = stroke {
        if !s.is_empty() {
            attrs.push(format!("stroke=\"{}\"", s));
            attrs.push(format!("stroke-width=\"{}\"", f(width)));
        }
    }
    if rx != 0.0 {
        attrs.push(format!("rx=\"{}\"", f(rx)));
    }
    format!("<rect {}/>", attrs.join(" "))
}

fn str_of(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(v) => value_to_string(v),
    }
}

fn str_field(el: &Value, key: &str) -> String {
    str_of(el.get(key))
}

fn num_or(value: Option<&Value>, default: f64) -> f64 {
    match value {
        None | Some(Value::Null) => default,
        Some(v) => as_f64(v, default),
    }
}

fn track_style(kind: &str) -> (f64, Option<&'static str>, &'static str) {
    match kind {
        "main" => (3.4, None, RAIL),
        "station" => (2.2, None, RAIL),
        "siding" => (1.8, None, RAIL),
        "access" => (1.8, Some("8 5"), RAIL),
        "deadend" => (2.2, Some("3 3"), RAIL),
        _ => (2.2, None, RAIL),
    }
}

fn lens_colors(name: &str) -> (&'static str, &'static str) {
    match name {
        "red" => ("#e02b2b", "#f6b0b0"),
        "yellow" | "yellow2" => ("#f0a92a", "#f8dda6"),
        "green" => ("#1f9d55", "#a8dcbd"),
        "lunar" => ("#8fc6f0", "#cfe6fa"),
        "blue" => ("#2f6fe0", "#b9cdf5"),
        _ => ("#1f9d55", "#a8dcbd"),
    }
}

fn draw_track(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let length = num_or(el.get("len"), 10.0);
    let kind = if el.get("kind").is_some() {
        str_field(el, "kind")
    } else {
        "station".to_string()
    };
    let (width, mut dash, color) = track_style(&kind);
    if el.get("dashed").map(|v| !v.is_null() && v.as_bool().unwrap_or(false)).unwrap_or(false) {
        dash = Some("8 5");
    }
    out.push(line(fr, (x, y), (x + length, y), width, color, dash, "round", None));

    let label = str_of(el.get("label"));
    if !label.is_empty() {
        let above = if el.get("labelPos").is_some() {
            str_field(el, "labelPos") == "above"
        } else {
            true
        };
        let ly = fr.py(y) + if above { -11.0 } else { 17.0 };
        out.push(text(
            fr.px(x + length / 2.0),
            ly,
            &label,
            12.5,
            "middle",
            TEXT,
            "700",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_switch(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let s = geo::hand_sign(el);
    let length = num_or(el.get("len"), 3.0);
    let _dy = geo::branch_sign(el) * num_or(el.get("rise"), 1.0);

    out.push(line(fr, (x, y), (x + s * length, y), 2.4, RAIL, None, "round", None));
    let branch = geo::branch_points(el);
    out.push(poly(fr, &branch, 2.4, RAIL, None));

    let dash = geo::position_dash(el);
    out.push(line(fr, dash.0, dash.1, geo::DASH_WIDTH, RAIL, None, "round", None));
    out.push(circle(fr.px(x), fr.py(y), 1.7, RAIL, None, 1.0));

    let number = str_of(el.get("number"));
    if !number.is_empty() {
        let above = if el.get("labelPos").is_some() {
            str_field(el, "labelPos") == "above"
        } else {
            true
        };
        let lx = fr.px(x + s * length * 0.55);
        let ly = fr.py(y) + if above { -8.0 } else { 18.0 };
        out.push(text(
            lx,
            ly,
            &number,
            11.0,
            "middle",
            ACCENT,
            "700",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_crossing(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let length = num_or(el.get("len"), 3.0);
    let dy = num_or(el.get("rise"), 1.0)
        * if str_field(el, "dir") == "up" { -1.0 } else { 1.0 };
    out.push(line(fr, (x, y), (x + length, y + dy), 2.4, RAIL, None, "round", None));
    out.push(line(fr, (x, y + dy), (x + length, y), 2.4, RAIL, None, "round", None));
    let number = str_of(el.get("number"));
    if !number.is_empty() {
        out.push(text(
            fr.px(x + length / 2.0),
            fr.py(y + dy / 2.0) + 4.0,
            &number,
            11.0,
            "middle",
            ACCENT,
            "700",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_bumper(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let toward = match el.get("dir") {
        None => 1.0,
        Some(v) if v.is_null() => -1.0,
        Some(_) => {
            if str_field(el, "dir") == "right" {
                1.0
            } else {
                -1.0
            }
        }
    };
    let half = 0.45;
    out.push(line(fr, (x, y - half), (x, y + half), 4.0, RAIL, None, "round", None));
    for side in [-1.0_f64, 1.0_f64] {
        out.push(line(
            fr,
            (x, y + side * half),
            (x + toward * 0.55, y + side * half),
            2.4,
            RAIL,
            None,
            "round",
            None,
        ));
    }
    let label = str_of(el.get("label"));
    if !label.is_empty() {
        out.push(text(
            fr.px(x),
            fr.py(y) - 14.0,
            &label,
            11.0,
            "middle",
            MUTED,
            "400",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_signal(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let side = if str_field(el, "side") == "up" || el.get("side").is_none() {
        -1.0
    } else {
        1.0
    };
    let dwarf = if el.get("kind").is_some() {
        str_field(el, "kind") == "dwarf"
    } else {
        false
    };
    let lamps = crate::catalog::signal_lamp_kinds(el); // роли линз по ИСИ РЖД
    let (active, blink) = crate::catalog::signal_aspect_lamps(el); // горящие и мигающий огни
    let m = signal_metrics(el);
    let head_w = get_f64(&m, "head_w", 0.56);
    let head_h = get_f64(&m, "head_h", 1.05);
    let mut lens = get_f64(&m, "lens", 0.115);
    let mast_h = get_f64(&m, "mast_h", 0.75);
    lens *= fr.k;

    let center_y;
    if dwarf {
        center_y = y + side * (0.1 + head_h / 2.0);
    } else {
        out.push(line(
            fr,
            (x, y),
            (x, y + side * mast_h),
            2.0,
            "#33475b",
            None,
            "round",
            None,
        ));
        center_y = y + side * (mast_h + head_h / 2.0);
    }

    let top = center_y - head_h / 2.0;
    out.push(rect(
        fr.px(x - head_w / 2.0),
        fr.py(top),
        head_w * fr.k,
        head_h * fr.k,
        "#22303d",
        Some("#0d151c"),
        1.0,
        2.0,
    ));

    let count = lamps.len().max(1);
    for (i, role) in lamps.iter().enumerate() {
        let cy = top + head_h * (i as f64 + 0.5) / count as f64;
        let (bright, dim) = lens_colors(role);
        let is_lit = active.contains(&i);
        if is_lit {
            out.push(format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\" opacity=\"0.2\"/>",
                f(fr.px(x)),
                f(fr.py(cy)),
                f(lens * 2.4),
                bright
            ));
        }
        if is_lit && blink == Some(i) {
            // Мигающий огонь (жёлтый мигающий, верхний мигающий жёлтый,
            // зелёный мигающий, пригласительный лунно-белый мигающий)
            out.push(format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\" stroke=\"#0d151c\" stroke-width=\"0.7\"><animate attributeName=\"opacity\" values=\"1;0.15;1\" dur=\"1s\" repeatCount=\"indefinite\"/></circle>",
                f(fr.px(x)),
                f(fr.py(cy)),
                f(lens),
                bright
            ));
        } else {
            out.push(circle(
                fr.px(x),
                fr.py(cy),
                lens,
                if is_lit { bright } else { dim },
                Some("#0d151c"),
                0.7,
            ));
        }
    }

    let face = match el.get("face") {
        None => -1.0,
        Some(v) if v.is_null() => 1.0,
        Some(_) => {
            if str_field(el, "face") == "left" {
                -1.0
            } else {
                1.0
            }
        }
    };
    out.push(line(
        fr,
        (x + face * head_w / 2.0, center_y),
        (x + face * (head_w / 2.0 + 0.26), center_y),
        1.8,
        "#33475b",
        None,
        "round",
        None,
    ));
    if !dwarf {
        out.push(circle(fr.px(x), fr.py(y), 1.7, "#33475b", None, 1.0));
    }

    let label = str_of(el.get("label"));
    if !label.is_empty() {
        let anchor_left = if el.get("labelSide").is_some() {
            str_field(el, "labelSide") == "left"
        } else {
            true
        };
        let lx = fr.px(x + (if anchor_left { -1.0 } else { 1.0 }) * (head_w / 2.0 + 0.18));
        out.push(text(
            lx,
            fr.py(center_y) + 4.0,
            &label,
            11.0,
            if anchor_left { "end" } else { "start" },
            TEXT,
            "700",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_limitpost(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let side = if str_field(el, "side") == "up" || el.get("side").is_none() {
        -1.0
    } else {
        1.0
    };
    let top = y + side * 0.85;
    out.push(line(fr, (x, y), (x, top), 2.2, "#33475b", None, "round", None));
    out.push(circle(fr.px(x), fr.py(top), 3.2, "#33475b", None, 1.0));
    let label = str_of(el.get("label"));
    if !label.is_empty() {
        out.push(text(
            fr.px(x),
            fr.py(top) + if side > 0.0 { 14.0 } else { -8.0 },
            &label,
            10.5,
            "middle",
            MUTED,
            "400",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_insulation(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    out.push(line(
        fr,
        (x, y - 0.34),
        (x, y + 0.34),
        3.4,
        "#b23a48",
        None,
        "round",
        None,
    ));
    out.push(circle(
        fr.px(x - 0.26),
        fr.py(y),
        1.8,
        "#ffffff",
        Some("#b23a48"),
        1.4,
    ));
    out.push(circle(
        fr.px(x + 0.26),
        fr.py(y),
        1.8,
        "#ffffff",
        Some("#b23a48"),
        1.4,
    ));
    let label = str_of(el.get("label"));
    if !label.is_empty() {
        out.push(text(
            fr.px(x),
            fr.py(y) - 12.0,
            &label,
            10.5,
            "middle",
            MUTED,
            "400",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_platform(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let w = num_or(el.get("w"), 10.0);
    let h = num_or(el.get("h"), 0.8);
    let freight = if el.get("kind").is_some() {
        str_field(el, "kind") != "passenger"
    } else {
        false
    };
    let (fill, stroke) = if freight {
        ("#eef1e6", "#a8a67f")
    } else {
        (PLATFORM_FILL, PLATFORM_STROKE)
    };
    out.push(rect(
        fr.px(x),
        fr.py(y),
        w * fr.k,
        h * fr.k,
        fill,
        Some(stroke),
        1.4,
        3.0,
    ));
    let label = str_of(el.get("label"));
    if !label.is_empty() {
        out.push(text(
            fr.px(x + w / 2.0),
            fr.py(y + h / 2.0) + 4.0,
            &label,
            11.0,
            "middle",
            MUTED,
            "400",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_boundary(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let h = num_or(el.get("h"), 6.0);
    out.push(line(
        fr,
        (x, y - h / 2.0),
        (x, y + h / 2.0),
        1.8,
        "#8b6cc1",
        Some("7 5"),
        "round",
        None,
    ));
    let label = str_of(el.get("label"));
    if !label.is_empty() {
        out.push(text(
            fr.px(x) + 6.0,
            fr.py(y + h / 2.0) + 15.0,
            &label,
            10.5,
            "start",
            "#7b5bb5",
            "400",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_arrow(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let length = num_or(el.get("len"), 6.0);
    let sign = match el.get("dir") {
        None => 1.0,
        Some(v) if v.is_null() => -1.0,
        Some(_) => {
            if str_field(el, "dir") == "right" {
                1.0
            } else {
                -1.0
            }
        }
    };
    let tip = (x + sign * length, y);
    out.push(line(fr, (x, y), tip, 2.2, MUTED, None, "round", None));
    let head = 0.42;
    out.push(poly(
        fr,
        &[
            (tip.0 - sign * head, y - head * 0.55),
            tip,
            (tip.0 - sign * head, y + head * 0.55),
        ],
        2.2,
        MUTED,
        None,
    ));
    let label = str_of(el.get("label"));
    if !label.is_empty() {
        let above = if el.get("labelPos").is_some() {
            str_field(el, "labelPos") == "above"
        } else {
            true
        };
        out.push(text(
            fr.px(x + sign * length / 2.0),
            fr.py(y) + if above { -8.0 } else { 16.0 },
            &label,
            11.5,
            "middle",
            MUTED,
            "400",
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_text(el: &Value, fr: &Frame, out: &mut Vec<String>) {
    let x = num_or(el.get("x"), 0.0);
    let y = num_or(el.get("y"), 0.0);
    let align = if el.get("align").is_some() {
        str_field(el, "align")
    } else {
        "center".to_string()
    };
    let anchor = match align.as_str() {
        "left" => "start",
        "right" => "end",
        _ => "middle",
    };
    let value = str_of(el.get("text"));
    let lines: Vec<&str> = value.split('\n').collect();
    let size = num_or(el.get("size"), 14.0);
    let color = if el.get("color").is_some() {
        str_field(el, "color")
    } else {
        TEXT.to_string()
    };
    let bold = el.get("bold").map(as_bool).unwrap_or(false);
    for (i, line) in lines.iter().enumerate() {
        out.push(text(
            fr.px(x),
            fr.py(y) + i as f64 * size * 1.35,
            line,
            size,
            anchor,
            &color,
            if bold { "700" } else { "400" },
            true,
            None,
            None,
            "",
        ));
    }
}

fn draw_element(t: &str, el: &Value, fr: &Frame, out: &mut Vec<String>) {
    match t {
        "track" => draw_track(el, fr, out),
        "switch" => draw_switch(el, fr, out),
        "crossing" => draw_crossing(el, fr, out),
        "bumper" => draw_bumper(el, fr, out),
        "signal" => draw_signal(el, fr, out),
        "limitpost" => draw_limitpost(el, fr, out),
        "insulation" => draw_insulation(el, fr, out),
        "platform" => draw_platform(el, fr, out),
        "boundary" => draw_boundary(el, fr, out),
        "arrow" => draw_arrow(el, fr, out),
        "text" => draw_text(el, fr, out),
        _ => {}
    }
}

fn z_map() -> std::collections::HashMap<String, i64> {
    let mut map = std::collections::HashMap::new();
    let cat = crate::catalog::catalog();
    if let Some(types) = cat.get("types").and_then(Value::as_array) {
        for t in types {
            if let (Some(name), Some(z)) = (
                t.get("type").and_then(Value::as_str),
                t.get("z").and_then(Value::as_i64),
            ) {
                map.insert(name.to_string(), z);
            }
        }
    }
    map
}

fn z_of(el: &Value, zmap: &std::collections::HashMap<String, i64>) -> i64 {
    let t = el.get("type").and_then(Value::as_str).unwrap_or("");
    zmap.get(t).copied().unwrap_or(50)
}

pub fn render_svg(scheme: &Value, grid: bool, frame: bool, padding: f64, zoom: f64) -> String {
    let elements: Vec<Value> = scheme
        .get("elements")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (x0, y0, x1, y1) = geo::scheme_bbox(&elements, padding);
    let fr = Frame::new(x0, y0, zoom);
    let width = (80.0_f64).max((x1 - x0) * fr.k);
    let height = (60.0_f64).max((y1 - y0) * fr.k);
    let footer = if frame { 54.0 } else { 0.0 };

    let mut body: Vec<String> = Vec::new();
    if grid {
        let mut lines: Vec<String> = Vec::new();
        let mut gx = x0;
        while gx <= x1 {
            lines.push(line(&fr, (gx, y0), (gx, y1), 1.0, "#eef2f7", None, "round", None));
            gx += 1.0;
        }
        let mut gy = y0;
        while gy <= y1 {
            lines.push(line(&fr, (x0, gy), (x1, gy), 1.0, "#eef2f7", None, "round", None));
            gy += 1.0;
        }
        body.push(format!("<g class=\"grid\">{}</g>", lines.join("")));
    }

    let zmap = z_map();
    let mut ordered: Vec<(i64, usize, Value)> = elements
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, el)| (z_of(&el, &zmap), i, el))
        .collect();
    ordered.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, _, el) in ordered {
        let t = el.get("type").and_then(Value::as_str).unwrap_or("");
        let mut group: Vec<String> = Vec::new();
        draw_element(t, &el, &fr, &mut group);
        if !group.is_empty() {
            let id = escape_xml(&value_to_string(el.get("id").unwrap_or(&Value::Null)));
            body.push(format!("<g data-id=\"{}\">{}</g>", id, group.join("")));
        }
    }

    let mut footer_svg = String::new();
    if frame {
        let empty = serde_json::Map::new();
        let meta = scheme
            .get("meta")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let meta_str = |key: &str| -> String {
            match meta.get(key) {
                Some(Value::Null) | None => String::new(),
                Some(v) => value_to_string(v),
            }
        };
        let fy = height + 8.0;
        let split = fy + footer - 8.0 - 26.0;
        let title = meta_str("title");
        let scale_val = match meta.get("scale") {
            Some(Value::Null) | None => "5".to_string(),
            Some(v) => f(as_f64(v, 5.0)),
        };
        let station = meta_str("station");
        let code = meta_str("code");
        let author = meta_str("author");
        let dash = |s: &str| if s.is_empty() { "—".to_string() } else { s.to_string() };
        footer_svg = format!(
            "{}{}{}{}{}",
            rect(0.0, fy, width, footer - 8.0, "#ffffff", Some("#c8d2dc"), 1.2, 0.0),
            format!(
                "<line x1=\"0\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#e2e8ef\" stroke-width=\"1\"/>",
                f(split),
                f(width),
                f(split)
            ),
            text(12.0, fy + 22.0, &title, 15.0, "start", TEXT, "700", true, None, None, ""),
            text(
                width - 12.0,
                fy + 22.0,
                &format!("Масштаб: 1 клетка = {} м", scale_val),
                11.5,
                "end",
                MUTED,
                "400",
                true,
                None,
                None,
                ""
            ),
            text(
                12.0,
                fy + 42.0,
                &format!(
                    "Станция: {}    Код ЕСР: {}    Составил: {}",
                    dash(&station),
                    dash(&code),
                    dash(&author)
                ),
                11.0,
                "start",
                MUTED,
                "400",
                true,
                None,
                None,
                ""
            ),
        );
    }

    let total_h = height + footer;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\"><style>text{{white-space:pre}}</style><rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>{}{}</svg>",
        f(width),
        f(total_h),
        f(width),
        f(total_h),
        body.join(""),
        footer_svg
    )
}
