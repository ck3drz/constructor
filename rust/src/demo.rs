//! Демонстрационная схема и тестовая мини-станция.

use serde_json::{json, Value};

use crate::model::{make_element, normalize_scheme};

const LEN: f64 = 6.0;
const RISE: f64 = 2.0;

fn with_routes(mut scheme: Value) -> Value {
    let (built, _) = crate::routes::build_routes(&scheme, false);
    scheme["routes"] = Value::Array(built);
    scheme
}

fn switch(x: f64, y: f64, number: &str, hand: &str, branch: &str, mark: &str) -> Value {
    make_element(
        "switch",
        x,
        y,
        json!({
            "number": number,
            "hand": hand,
            "branch": branch,
            "len": LEN,
            "rise": RISE,
            "mark": mark,
            "kind": "ordinary",
            "labelPos": "above",
        }),
    )
}

pub fn demo_scheme() -> Value {
    let mut elements = vec![
        make_element("track", -30.0, 0.0, json!({"len":88,"kind":"main","label":"I","labelPos":"above"})),
        make_element("track", -16.0, 2.0, json!({"len":62,"kind":"station","label":"3","labelPos":"above"})),
        make_element("track", -10.0, 4.0, json!({"len":48,"kind":"station","label":"4","labelPos":"above"})),
        make_element("track", -30.0, 6.0, json!({"len":88,"kind":"main","label":"II","labelPos":"above"})),
        make_element("track", 32.0, 8.0, json!({"len":12,"kind":"access","label":"6","labelPos":"below"})),
        switch(-22.0, 0.0, "1", "right", "down", "1/9"),
        switch(-16.0, 6.0, "3", "right", "up", "1/9"),
        switch(-10.0, 2.0, "5", "right", "down", "1/9"),
        switch(-2.0, 4.0, "7", "right", "up", "1/9"),
        switch(8.0, 4.0, "9", "right", "down", "1/9"),
        switch(52.0, 0.0, "2", "left", "down", "1/11"),
        switch(26.0, 2.0, "4", "right", "down", "1/9"),
        switch(40.0, 2.0, "6", "left", "down", "1/9"),
        switch(44.0, 6.0, "8", "left", "up", "1/11"),
        switch(26.0, 6.0, "10", "right", "down", "1/9"),
    ];
    for (label, purpose, kind, face, aspect, side, lside, x, y) in [
        ("Н", "входной", "mast", "left", "green", "up", "left", 56.0, 0.0),
        ("Ч", "входной", "mast", "right", "green", "down", "right", -26.0, 6.0),
        ("Н1", "выходной", "mast", "left", "red", "up", "left", -18.0, 0.0),
        ("Н3", "выходной", "mast", "left", "red", "down", "left", -14.0, 2.0),
        ("Н5", "выходной", "mast", "left", "red", "down", "left", -6.0, 4.0),
        ("Ч2", "выходной", "mast", "right", "green", "down", "right", 36.0, 6.0),
        ("Ч4", "выходной", "mast", "right", "red", "down", "right", 36.0, 4.0),
        ("Ч6", "выходной", "mast", "right", "red", "down", "right", 22.0, 2.0),
        ("М2", "маневровый", "dwarf", "right", "lunar", "up", "left", 20.0, 4.0),
        ("М4", "маневровый", "dwarf", "left", "lunar", "up", "left", 40.0, 8.0),
    ] {
        elements.push(make_element(
            "signal",
            x,
            y,
            json!({
                "label":label,"purpose":purpose,"kind":kind,"face":face,
                "aspect":aspect,"side":side,"labelSide":lside,
            }),
        ));
    }
    elements.extend([
        make_element("limitpost", -13.0, 1.0, json!({"side":"up"})),
        make_element("limitpost", 0.0, 3.0, json!({"side":"up"})),
        make_element("limitpost", 34.0, 5.0, json!({"side":"up"})),
        make_element("insulation", -28.0, 0.0, json!({})),
        make_element("insulation", -28.0, 6.0, json!({})),
        make_element("insulation", 54.0, 0.0, json!({})),
        make_element("insulation", 54.0, 6.0, json!({})),
        make_element("platform", -6.0, 0.55, json!({"w":22,"h":0.75,"label":"Пассажирская платформа","kind":"passenger"})),
        make_element("platform", 20.0, 4.3, json!({"w":12,"h":0.8,"label":"Грузовая платформа","kind":"freight"})),
        make_element("bumper", 44.0, 8.0, json!({"dir":"left","label":"Упор"})),
        make_element("boundary", -30.0, 3.0, json!({"h":10,"label":"Граница станции"})),
        make_element("boundary", 58.0, 3.0, json!({"h":10,"label":"Граница станции"})),
        make_element("arrow", -30.0, -1.5, json!({"len":6,"dir":"left","label":"На Москву","labelPos":"above"})),
        make_element("arrow", 58.0, -1.5, json!({"len":6,"dir":"right","label":"На Санкт-Петербург","labelPos":"above"})),
        make_element("text", 14.0, -3.6, json!({"text":"СТАНЦИЯ КУЗНЕЦОВО","size":18,"bold":true,"align":"center","color":"#10202e"})),
    ]);
    with_routes(normalize_scheme(&json!({
        "meta": {
            "title": "Путевая схема станции Кузнецово",
            "station": "Кузнецово",
            "scale": 5.0,
            "author": "Демонстрационная схема",
            "notes": "Промежуточная станция, поперечная схема путевого развития: два главных пути (I, II), два станционных (3, 4) и подъездной путь 6.",
        },
        "view": {"grid": true, "x": 0, "y": 0, "zoom": 1},
        "elements": elements,
        "routes": [],
    })))
}

pub fn mini_test_station() -> Value {
    let elements = vec![
        make_element("track", -4.0, 0.0, json!({"len":48,"kind":"main","label":"I","labelPos":"above"})),
        make_element("track", 12.0, 2.0, json!({"len":32,"kind":"station","label":"2","labelPos":"above"})),
        make_element("track", 18.0, 4.0, json!({"len":26,"kind":"station","label":"3","labelPos":"below"})),
        switch(6.0, 0.0, "1", "right", "down", "1/9"),
        switch(12.0, 2.0, "2", "right", "down", "1/9"),
        switch(38.0, 2.0, "3", "left", "up", "1/9"),
        make_element("signal", -2.0, 0.0, json!({"label":"Н","purpose":"входной","kind":"mast","face":"right","aspect":"green","side":"up","labelSide":"left"})),
        make_element("signal", 42.0, 0.0, json!({"label":"Ч1","purpose":"выходной","kind":"mast","face":"right","aspect":"red","side":"up","labelSide":"right"})),
        make_element("signal", 42.0, 2.0, json!({"label":"Ч2","purpose":"выходной","kind":"mast","face":"right","aspect":"red","side":"up","labelSide":"right"})),
        make_element("insulation", -4.0, 0.0, json!({})),
        make_element("insulation", 44.0, 0.0, json!({})),
        make_element("insulation", 44.0, 2.0, json!({})),
        make_element("insulation", 44.0, 4.0, json!({})),
    ];
    with_routes(normalize_scheme(&json!({
        "meta": {
            "title": "Мини-станция для теста (3 пути, 3 стрелки, 3 светофора)",
            "station": "Мини-станция",
            "scale": 5.0,
            "author": "Тестовая схема",
            "notes": "Три пути (I, 2, 3), три стрелочных перевода (1–3), три светофора (Н, Ч1, Ч2).",
        },
        "view": {"grid": true, "x": 0, "y": 0, "zoom": 1},
        "elements": elements,
        "routes": [],
    })))
}
