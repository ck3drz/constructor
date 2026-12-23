use std::io::Cursor;
use station_scheme::{arduino_bundle, arduino_gen, catalog, demo, model, render_svg, reports, routes, simuledu_tz};

#[test]
fn catalog_and_model_smoke() {
    let cat = catalog::catalog();
    assert_eq!(cat["grid"], 24);
    let types = cat["types"].as_array().unwrap();
    assert!(types.len() >= 10);
    let scheme = demo::mini_test_station();
    assert!(scheme["meta"]["title"]
        .as_str()
        .unwrap()
        .contains("Мини-станция"));
    assert_eq!(scheme["elements"].as_array().unwrap().len(), 13);
    let normalized = model::normalize_scheme(&serde_json::json!({}));
    assert_eq!(normalized["version"], 1);
    assert!(normalized["elements"].is_array());
}

#[test]
fn reports_and_svg_smoke() {
    let scheme = demo::mini_test_station();
    let issues = reports::validate(&scheme);
    assert!(!issues.is_empty());
    let report = reports::full_report(&scheme);
    assert!(report.get("summary").is_some());
    assert!(report.get("switches").is_some());
    assert!(report.get("dependencyTable").is_some());
    let svg = render_svg::render_svg(&scheme, true, true, 2.0, 1.0);
    assert!(svg.starts_with("<svg"));
    assert!(svg.contains("</svg>"));
}

#[test]
fn routes_smoke() {
    let scheme = demo::mini_test_station();
    let (built, _stats) = routes::build_routes(&scheme, true);
    assert!(!built.is_empty());
    let sections = routes::build_sections(&scheme);
    assert!(!sections.is_empty());
    let _ = routes::signal_binding_table(&scheme);
    let _ = routes::validate_routes(&scheme);
    let _ = routes::validate_sections(&scheme);
}

#[test]
fn arduino_and_simuledu_smoke() {
    let scheme = demo::mini_test_station();
    let sketch = arduino_gen::build_sketch(&scheme, "toggle", None, "auto")
        .expect("Arduino-скетч для мини-станции должен генерироваться");
    assert!(sketch.contains("ARR_COUNT 3"));
    let generated = arduino_gen::generate(&scheme, "toggle", None, "auto")
        .expect("generate Arduino должен вернуть результат");
    assert!(generated["code"].as_str().unwrap().contains("void setup"));
    let tz = simuledu_tz::generate(&scheme, "toggle")
        .expect("ТЗ SimulEDU для мини-станции должно генерироваться");
    assert!(tz.get("tz").is_some());
    assert!(tz.get("text").is_some());
}

#[test]
fn arduino_bundle_smoke() {
    let scheme = demo::mini_test_station();
    let bundle = arduino_bundle::build_bundle(&scheme, "toggle", None, "auto")
        .expect("ZIP-комплект Arduino должен собираться");
    assert!(bundle.filename.ends_with("-arduino.zip"));
    assert!(bundle.files.iter().any(|f| f.ends_with("/station/station.ino")));
    assert!(bundle.files.iter().any(|f| f.ends_with("/libraries/LayoutSigns/LayoutSigns.h")));
    let mut archive = zip::ZipArchive::new(Cursor::new(bundle.bytes)).expect("валидный ZIP");
    assert!(archive.len() >= 10);
}
