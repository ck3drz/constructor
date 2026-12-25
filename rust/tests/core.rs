use serde_json::json;
use station_scheme::{arduino_gen, catalog, db, demo, geometry, model, reports, routes, simuledu_tz, simulide_gen};

#[test]
fn catalog_contains_required_element_types() {
    let cat = catalog::catalog();
    assert_eq!(cat["grid"], 24);
    for type_name in ["track", "switch", "signal", "crossing", "bumper", "platform", "insulation"] {
        assert!(catalog::element_spec(type_name).is_some(), "missing type {type_name}");
    }
    assert!(catalog::prop_default("track", "len").is_some());
    assert!(catalog::prop_default("signal", "aspect").is_some());
    assert_eq!(catalog::scheme_defaults()["title"].as_str().unwrap(), "Путевая схема станции");
}

#[test]
fn model_normalizes_coordinates_props_and_ids() {
    let raw = json!({
        "meta": {"title": "", "scale": 100.0},
        "elements": [
            {"id": "same", "type": "track", "x": 100000, "y": -100000, "len": 0},
            {"id": "same", "type": "switch", "x": 1, "y": 2, "hand": "bad", "len": 999},
            {"id": "bad id!", "type": "unknown"},
            {"type": "signal", "x": 3, "y": 4, "aspect": "not-a-color"}
        ],
        "routes": [{"id": "r1", "sections": ["s1", "s1"], "path": [[1.234, 2.345]], "length": "5.678"}],
        "hiddenRoutes": ["a", "a", "b"],
        "sectionNames": {"s1": "Участок 1"}
    });
    let scheme = model::normalize_scheme(&raw);
    assert_eq!(scheme["version"], 1);
    assert_eq!(scheme["meta"]["title"], "Путевая схема станции");
    assert_eq!(scheme["meta"]["scale"], 100.0);
    let els = scheme["elements"].as_array().unwrap();
    assert_eq!(els.len(), 3);
    let ids: std::collections::HashSet<_> = els.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(els[0]["x"], 20000.0);
    assert_eq!(els[0]["y"], -20000.0);
    assert_eq!(els[0]["len"], 1);
    assert_eq!(els[1]["hand"], "right");
    assert_eq!(els[1]["len"], 16);
    assert_eq!(els[2]["aspect"], "green");
    let routes = scheme["routes"].as_array().unwrap();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0]["sections"], json!(["s1"]));
    assert_eq!(routes[0]["path"], json!([[1.23, 2.35]]));
    assert_eq!(scheme["hiddenRoutes"], json!(["a", "b"]));
    assert_eq!(scheme["sectionNames"]["s1"], "Участок 1");
}

#[test]
fn db_crud_roundtrip_in_temporary_sqlite() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("test-db-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("schemes.db");
    let database = db::Db::new(&path);
    database.init().unwrap();
    assert_eq!(database.count_schemes().unwrap(), 0);
    let created = database.create_scheme(None).unwrap();
    let id = created["id"].as_str().unwrap().to_string();
    assert_eq!(database.count_schemes().unwrap(), 1);
    assert_eq!(database.get_scheme(&id).unwrap().unwrap()["id"], id);

    let mut scheme = created["scheme"].clone();
    scheme["meta"]["title"] = json!("Проверочная схема");
    let updated = database.update_scheme(&id, &scheme).unwrap().unwrap();
    assert_eq!(updated["scheme"]["meta"]["title"], "Проверочная схема");

    let duplicate = database.duplicate_scheme(&id).unwrap().unwrap();
    assert!(duplicate["scheme"]["meta"]["title"].as_str().unwrap().contains("(копия)"));
    assert_eq!(database.count_schemes().unwrap(), 2);

    assert!(database.delete_scheme(&id).unwrap());
    assert!(database.get_scheme(&id).unwrap().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn geometry_ports_and_bbox_are_consistent() {
    let track = model::make_element("track", 0.0, 0.0, json!({"len": 10, "label": "I"}));
    let ports = geometry::ports(&track);
    assert_eq!(ports.len(), 2);
    let (x0, y0, x1, y1) = geometry::bbox(&track);
    assert!(x0 <= 0.0 && x1 >= 10.0 && y0 <= 0.0 && y1 >= 0.0);

    let switch = model::make_element("switch", 0.0, 0.0, json!({"len": 6, "rise": 2}));
    assert_eq!(geometry::ports(&switch).len(), 3);
    assert_eq!(geometry::hand_sign(&switch), 1.0);
    assert_eq!(geometry::branch_sign(&switch), 1.0);
    assert!(geometry::total_length_units(&[track, switch]) > 15.0);
}

#[test]
fn mini_station_reports_and_routes() {
    let scheme = demo::mini_test_station();
    let summary = reports::summary(&scheme);
    assert_eq!(summary["total"], 13);
    assert_eq!(summary["routes"], 5);
    assert_eq!(summary["byType"]["track"], 3);
    assert_eq!(summary["switches"], 3);
    assert_eq!(summary["signals"], 3);

    let (built, _stats) = routes::build_routes(&scheme, true);
    assert_eq!(built.len(), 5);
    let sections = routes::build_sections(&scheme);
    assert!(!sections.is_empty());
    assert!(!routes::validate_routes(&scheme).is_empty() || built.len() == 5);
}

#[test]
fn demo_scheme_routes_match_expected_count() {
    let scheme = demo::demo_scheme();
    let (built, _stats) = routes::build_routes(&scheme, true);
    assert_eq!(built.len(), 19);
    let summary = reports::summary(&scheme);
    assert_eq!(summary["switches"], 10);
    assert_eq!(summary["signals"], 10);
}

#[test]
fn generators_validate_empty_scheme() {
    let empty = model::blank_scheme(None);
    assert!(arduino_gen::build_sketch(&empty, "toggle", None, "auto").is_err());
    let tz = simuledu_tz::generate(&empty, "toggle").unwrap();
    assert!(tz["text"].as_str().unwrap().contains("ТЕХНИЧЕСКОЕ ЗАДАНИЕ"));
}

#[test]
fn simuledu_tz_contains_primitive_devices() {
    let scheme = demo::mini_test_station();
    let result = simuledu_tz::generate(&scheme, "toggle").unwrap();
    let text = result["text"].as_str().unwrap();
    assert!(text.contains("СВЕТОФОР"));
    assert!(text.contains("СЕРВОПРИВОДЫ"));
    assert!(result["tz"]["devices"].as_array().unwrap().len() >= 7);
}


#[test]
fn simulide_sim1_connections_and_errors() {
    let scheme = demo::mini_test_station();
    let result = simulide_gen::generate(&scheme, "toggle", None, "auto")
        .expect("схема SimulIDE для мини-станции должна генерироваться");
    let sim1 = result["sim1"].as_str().unwrap();
    assert_eq!(result["sim1"], result["code"]);
    assert!(result["filename"].as_str().unwrap().ends_with(".sim1"));
    assert_eq!(sim1.matches("itemtype=\"Subcircuit\"").count(), 1);
    assert_eq!(sim1.matches("itemtype=\"Servo\"").count(), 3);
    assert_eq!(sim1.matches("itemtype=\"Led\"").count(), 10);
    // 1 переключатель стрелок + 3 переключателя светофоров
    assert_eq!(sim1.matches("itemtype=\"Switch\"").count(), 4);
    assert_eq!(sim1.matches("itemtype=\"I2CToParallel\"").count(), 0);
    for needle in [
        "startpinid=\"Servo-1-in2\" endpinid=\"Uno-1-9\"",
        "startpinid=\"Servo-2-in2\" endpinid=\"Uno-1-10\"",
        "startpinid=\"Servo-3-in2\" endpinid=\"Uno-1-11\"",
        "startpinid=\"Switch-1-pinP0\" endpinid=\"Uno-1-5\"",
        "startpinid=\"Switch-2-pinP0\" endpinid=\"Uno-1-12\"",
        "startpinid=\"Switch-3-pinP0\" endpinid=\"Uno-1-A4\"",
        "startpinid=\"Switch-4-pinP0\" endpinid=\"Uno-1-A5\"",
        "startpinid=\"Led-1-rPin\" endpinid=\"Uno-1-2\"",
        "startpinid=\"Led-7-rPin\" endpinid=\"Uno-1-A0\"",
        "startpinid=\"Led-9-rPin\" endpinid=\"Uno-1-A2\"",
        "startpinid=\"Led-10-rPin\" endpinid=\"Uno-1-A3\"",
    ] {
        assert!(sim1.contains(needle), "нет связи: {needle}");
    }
    assert!(sim1.contains("Uno-1-5V0"));
    assert!(sim1.contains("Uno-1-GND0"));
    assert!(sim1.contains("Servo-3-in1"));
    assert!(sim1.contains("Switch-1-switch0pinN"));
    assert!(sim1.contains("Led-9-lPin"));
    assert!(sim1.contains("Led-10-lPin"));

    let per_arrow = simulide_gen::generate(&scheme, "per-arrow", None, "auto").unwrap();
    let per_sim1 = per_arrow["sim1"].as_str().unwrap();
    // 3 переключателя стрелок + 1 переключатель светофоров
    assert_eq!(per_sim1.matches("itemtype=\"Switch\"").count(), 4);
    assert!(per_sim1.contains("startpinid=\"Switch-2-pinP0\" endpinid=\"Uno-1-6\""));
    assert!(per_sim1.contains("startpinid=\"Switch-3-pinP0\" endpinid=\"Uno-1-7\""));
    assert!(per_sim1.contains("startpinid=\"Switch-4-pinP0\" endpinid=\"Uno-1-12\""));

    // PCF8574 заменяется компонентами I2CToParallel на шине A4/A5
    let demo_scheme = demo::demo_scheme();
    let demo_result = simulide_gen::generate(&demo_scheme, "toggle", None, "auto").unwrap();
    assert_eq!(demo_result["signalMode"].as_str().unwrap(), "auto");
    assert_eq!(demo_result["pcfModules"].as_array().unwrap().len(), 4);
    let demo_sim1 = demo_result["sim1"].as_str().unwrap();
    assert_eq!(demo_sim1.matches("itemtype=\"I2CToParallel\"").count(), 4);
    for address in ["32", "33", "34", "35"] {
        assert!(demo_sim1.contains(&format!("Control_Code=\"{}\"", address)));
    }
    assert!(demo_sim1.contains("startpinid=\"Led-1-rPin\" endpinid=\"I2CToParallel-1-out0\""));
    assert!(demo_sim1.contains("startpinid=\"Led-28-rPin\" endpinid=\"I2CToParallel-4-out3\""));
    assert!(demo_sim1.contains("startpinid=\"Led-30-rPin\" endpinid=\"I2CToParallel-4-out5\""));
    assert!(demo_sim1.contains("startpinid=\"Uno-1-A4\" endpinid=\"Node-"));
    assert!(demo_sim1.contains("startpinid=\"Uno-1-A5\" endpinid=\"Node-"));
    assert!(demo_sim1.contains("I2CToParallel-1-in0"));
    assert!(demo_sim1.contains("I2CToParallel-4-in1"));

    let forced = simulide_gen::generate(&scheme, "toggle", None, "pcf").unwrap();
    assert_eq!(forced["pcfModules"].as_array().unwrap().len(), 2);
    assert_eq!(
        forced["sim1"].as_str().unwrap().matches("itemtype=\"I2CToParallel\"").count(),
        2
    );
    assert!(simulide_gen::build_sim1(&demo_scheme, "toggle", None, "arduino").is_err());
    assert!(simulide_gen::build_sim1(&model::blank_scheme(None), "toggle", None, "auto").is_err());
}
