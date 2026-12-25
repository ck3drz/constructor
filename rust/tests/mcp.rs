use std::io::Write;
use std::process::{Command, ExitStatus, Stdio};

use serde_json::{json, Value};
use station_scheme::{db, demo, mcp, model, reports, routes, settings};

fn temp_db_path(label: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("mcp-{label}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("schemes.db")
}

fn seeded_server(label: &str, scheme: &Value) -> (mcp::McpServer, String, db::Db) {
    seeded_server_with_write(label, scheme, false)
}

fn seeded_server_with_write(
    label: &str,
    scheme: &Value,
    allow_write: bool,
) -> (mcp::McpServer, String, db::Db) {
    let path = temp_db_path(label);
    let database = db::Db::new(&path);
    database.init().unwrap();
    let created = database.create_scheme(Some(scheme)).unwrap();
    let id = created["id"].as_str().unwrap().to_string();
    (
        mcp::McpServer::new(db::Db::new(&path), allow_write),
        id,
        database,
    )
}

fn rpc(server: &mcp::McpServer, message: Value) -> Value {
    server
        .handle_message(&message)
        .expect("на запрос должен быть ответ")
}

fn tool_call(server: &mcp::McpServer, name: &str, arguments: Value) -> Value {
    let response = rpc(
        server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        }),
    );
    assert!(
        response.get("error").is_none(),
        "неожиданная ошибка протокола: {response}"
    );
    response["result"].clone()
}

fn tool_json(result: &Value) -> Value {
    assert_ne!(
        result["isError"],
        json!(true),
        "инструмент вернул ошибку: {result}"
    );
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn tool_is_error(result: &Value) -> bool {
    result["isError"].as_bool().unwrap_or(false)
}

#[test]
fn protocol_initialize_list_and_errors() {
    let (server, _id, _database) = seeded_server("proto", &demo::mini_test_station());

    // Версия протокола согласуется с клиентом, если поддерживается.
    let init = rpc(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}
        }),
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], mcp::SERVER_NAME);
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], false);
    assert!(init["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("check_scheme"));

    let init_unknown = rpc(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": {"protocolVersion": "1999-01-01"}
        }),
    );
    assert_eq!(init_unknown["result"]["protocolVersion"], mcp::PROTOCOL_VERSION);

    // Уведомления ответа не требуют.
    assert!(server
        .handle_message(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .is_none());

    let tools = rpc(&server, json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}));
    let list = tools["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = list
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for expected in [
        "list_schemes",
        "get_scheme_overview",
        "check_scheme",
        "check_routes",
        "get_route",
        "get_sections",
        "get_report",
        "get_catalog",
        "build_routes_preview",
        "build_route_preview",
        "generate_arduino_preview",
        "get_simuledu_tz",
    ] {
        assert!(names.contains(&expected), "нет инструмента {expected}");
    }
    assert_eq!(names.len(), 12);
    for tool in list {
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert!(tool["inputSchema"]["type"] == "object");
        assert!(tool["description"].as_str().unwrap().len() > 20);
    }

    // Неизвестный метод — ошибка протокола.
    let unknown = rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 4, "method": "no/such/method"}),
    );
    assert_eq!(unknown["error"]["code"], -32601);

    // Неизвестный инструмент — ошибка параметров.
    let unknown_tool = rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "nope", "arguments": {}}}),
    );
    assert_eq!(unknown_tool["error"]["code"], -32602);

    // Битая строка — ошибка разбора JSON.
    let broken = server.handle_line("not a json").unwrap();
    let broken: Value = serde_json::from_str(&broken).unwrap();
    assert_eq!(broken["error"]["code"], -32700);
    assert!(broken["id"].is_null());

    // ping.
    let ping = rpc(&server, json!({"jsonrpc": "2.0", "id": 6, "method": "ping"}));
    assert_eq!(ping["result"], json!({}));
}

#[test]
fn list_schemes_and_check_scheme_match_engine() {
    let (server, id, database) = seeded_server("check", &demo::demo_scheme());

    let listed = tool_json(&tool_call(&server, "list_schemes", json!({})));
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["schemes"][0]["id"], id.as_str());
    assert_eq!(
        listed["schemes"][0]["title"],
        demo::demo_scheme()["meta"]["title"]
    );

    let record = database.get_scheme(&id).unwrap().unwrap();
    let scheme = model::normalize_scheme(&record["scheme"]);
    let expected_total = reports::validate(&scheme).len()
        + routes::validate_routes(&scheme).len()
        + routes::validate_sections(&scheme).len();
    let expected_errors = reports::validate(&scheme)
        .iter()
        .chain(routes::validate_routes(&scheme).iter())
        .chain(routes::validate_sections(&scheme).iter())
        .filter(|i| i["level"] == "error")
        .count();
    let expected_routes = scheme["routes"].as_array().unwrap().len();
    let expected_hostile = routes::hostility_pairs(&scheme).len();

    let checked = tool_json(&tool_call(
        &server,
        "check_scheme",
        json!({"schemeId": id, "limit": 2}),
    ));
    assert_eq!(checked["schemeId"], id.as_str());
    assert_eq!(checked["counts"]["total"], expected_total as i64);
    assert_eq!(checked["issuesTotal"], expected_total as i64);
    assert_eq!(checked["counts"]["errors"], expected_errors as i64);
    assert_eq!(checked["issues"].as_array().unwrap().len(), 2.min(expected_total));
    assert_eq!(checked["issuesTruncated"], expected_total > 2);
    assert_eq!(checked["routes"].as_array().unwrap().len(), expected_routes);
    assert_eq!(checked["hostility"]["count"], expected_hostile as i64);
    assert!(checked["verdict"].as_str().unwrap().contains("Ошибки") || checked["verdict"].as_str().unwrap().contains("Ошибок"));
    // Замечания размечены областью проверки.
    let scopes: Vec<&str> = checked["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["scope"].as_str())
        .collect();
    assert!(scopes.iter().all(|s| ["scheme", "routes", "sections"].contains(s)));

    // Inline-схема (как несохранённые правки из редактора) работает без БД.
    let checked_inline = tool_json(&tool_call(
        &server,
        "check_scheme",
        json!({"scheme": demo::mini_test_station()}),
    ));
    assert_eq!(checked_inline["schemeId"], "(inline)");
    assert!(checked_inline["issuesTotal"].as_u64().unwrap() > 0);

    // Неизвестная схема — isError с подсказкой.
    let missing = tool_call(&server, "check_scheme", json!({"schemeId": "nope"}));
    assert!(tool_is_error(&missing));
    assert!(missing["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("не найдена"));

    // check_routes возвращает только маршрутную и участковую области.
    let routes_only = tool_json(&tool_call(
        &server,
        "check_routes",
        json!({"schemeId": id, "limit": 500}),
    ));
    for issue in routes_only["issues"].as_array().unwrap() {
        assert!(matches!(issue["scope"].as_str(), Some("routes" | "sections")));
    }
    assert_eq!(routes_only["routes"].as_array().unwrap().len(), expected_routes);
}

#[test]
fn overview_route_report_sections_and_catalog() {
    let (server, id, database) = seeded_server("details", &demo::demo_scheme());
    let record = database.get_scheme(&id).unwrap().unwrap();
    let scheme = model::normalize_scheme(&record["scheme"]);
    let first = scheme["routes"].as_array().unwrap()[0].clone();
    let route_number = first["number"].as_str().unwrap().to_string();
    let route_id = first["id"].as_str().unwrap().to_string();

    let overview = tool_json(&tool_call(&server, "get_scheme_overview", json!({"schemeId": id})));
    assert_eq!(overview["schemeId"], id.as_str());
    assert_eq!(
        overview["summary"]["total"],
        scheme["elements"].as_array().unwrap().len()
    );
    assert_eq!(
        overview["routes"].as_array().unwrap().len(),
        scheme["routes"].as_array().unwrap().len()
    );
    assert!(!overview["tracks"].as_array().unwrap().is_empty());
    assert!(!overview["switches"].as_array().unwrap().is_empty());
    assert!(!overview["signals"].as_array().unwrap().is_empty());

    // Поиск маршрута по номеру и по id.
    let by_number = tool_json(&tool_call(
        &server,
        "get_route",
        json!({"schemeId": id, "route": route_number}),
    ));
    assert_eq!(by_number["route"]["id"], route_id.as_str());
    assert!(by_number["route"]["switchPositions"].is_object());
    assert!(by_number["route"]["sections"].is_array());
    assert!(by_number["route"]["hostileRoutes"].is_array());
    assert!(by_number["route"]["path"].is_null());
    assert!(by_number["route"]["pathPoints"].as_u64().unwrap() > 0);

    let by_id_path = tool_json(&tool_call(
        &server,
        "get_route",
        json!({"schemeId": id, "route": route_id, "includePath": true}),
    ));
    assert_eq!(by_id_path["route"]["id"], route_id.as_str());
    assert!(by_id_path["route"]["path"].is_array());

    let bad_route = tool_call(&server, "get_route", json!({"schemeId": id, "route": "999"}));
    assert!(tool_is_error(&bad_route));
    assert!(bad_route["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("не найден"));

    // Отчёт: выбор частей и ошибки на неизвестную часть.
    let report = tool_json(&tool_call(
        &server,
        "get_report",
        json!({"schemeId": id, "parts": ["summary", "routeSummary"]}),
    ));
    let parts = report["parts"].as_object().unwrap();
    assert_eq!(parts.len(), 2);
    assert!(parts.contains_key("summary"));
    assert!(parts.contains_key("routeSummary"));
    assert!(report["availableParts"].as_array().unwrap().contains(&json!("hostility")));

    let default_report = tool_json(&tool_call(&server, "get_report", json!({"schemeId": id})));
    assert_eq!(default_report["parts"].as_object().unwrap().len(), 3);

    let bad_part = tool_call(
        &server,
        "get_report",
        json!({"schemeId": id, "parts": ["nope"]}),
    );
    assert!(tool_is_error(&bad_part));

    // Участки: по умолчанию без матрицы, с includeMatrix — матрица есть.
    let sections = tool_json(&tool_call(&server, "get_sections", json!({"schemeId": id})));
    assert!(sections["count"].as_u64().unwrap() > 0);
    assert!(sections["matrix"].is_null());
    assert!(sections["table"].is_array());
    assert!(sections["issues"].is_array());

    let sections_matrix = tool_json(&tool_call(
        &server,
        "get_sections",
        json!({"schemeId": id, "includeMatrix": true}),
    ));
    assert!(sections_matrix["matrix"]["columns"].is_array());
    assert!(sections_matrix["matrix"]["rows"].is_array());

    // Каталог: весь и по типу.
    let catalog = tool_json(&tool_call(&server, "get_catalog", json!({})));
    assert!(catalog["types"].as_array().unwrap().len() >= 10);
    let switch_spec = tool_json(&tool_call(&server, "get_catalog", json!({"type": "switch"})));
    assert_eq!(switch_spec["type"], "switch");
    let bad_type = tool_call(&server, "get_catalog", json!({"type": "nope"}));
    assert!(tool_is_error(&bad_type));
}

#[test]
fn previews_and_generators_do_not_modify_saved_scheme() {
    let (server, id, database) = seeded_server("preview", &demo::demo_scheme());
    let before = database.get_scheme(&id).unwrap().unwrap();
    let before_routes = before["scheme"]["routes"].as_array().unwrap().len();
    let before_updated = before["updated_at"].clone();

    let preview = tool_json(&tool_call(&server, "build_routes_preview", json!({"schemeId": id})));
    assert_eq!(preview["saved"], false);
    assert_eq!(preview["keepManual"], true);
    assert!(!preview["routes"].as_array().unwrap().is_empty());
    assert!(preview["stats"].is_object());
    assert!(preview["hostility"]["count"].as_u64().is_some());
    assert!(preview["issuesTruncated"].is_boolean());

    // Прогноз маршрута по участкам: берём существующий маршрут как образец цепочки.
    let scheme = model::normalize_scheme(&before["scheme"]);
    let sample = scheme["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["signal"].as_str().map(|s| !s.is_empty()).unwrap_or(false)
                && r["sections"].as_array().map(|a| !a.is_empty()).unwrap_or(false)
        })
        .cloned()
        .expect("в демо-схеме должен быть маршрут с участками");
    let built = tool_call(
        &server,
        "build_route_preview",
        json!({
            "schemeId": id,
            "signalId": sample["signal"],
            "sections": sample["sections"],
            "routeId": "preview-1"
        }),
    );
    let built_json = tool_json(&built);
    assert_eq!(built_json["saved"], false);
    assert_eq!(built_json["route"]["id"], "preview-1");
    assert!(built_json["route"]["pathPoints"].as_u64().unwrap() > 0);
    assert!(built_json["route"]["switches"].is_array());

    let bad_chain = tool_call(
        &server,
        "build_route_preview",
        json!({"schemeId": id, "signalId": sample["signal"], "sections": []}),
    );
    assert!(tool_is_error(&bad_chain));

    // Схема в БД после прогнозов не изменилась.
    let after = database.get_scheme(&id).unwrap().unwrap();
    assert_eq!(after["scheme"]["routes"].as_array().unwrap().len(), before_routes);
    assert_eq!(after["updated_at"], before_updated);

    // Генераторы — на мини-станции (3 стрелки).
    let (mini_server, mini_id, _mini_db) =
        seeded_server("preview-mini", &demo::mini_test_station());
    let arduino = tool_json(&tool_call(
        &mini_server,
        "generate_arduino_preview",
        json!({"schemeId": mini_id}),
    ));
    assert!(arduino["code"].is_null());
    assert!(arduino["codeLength"].as_u64().unwrap() > 0);
    assert!(arduino["arrows"].as_array().unwrap().len() == 3);
    assert!(arduino["warnings"].is_array());
    assert_eq!(arduino["swMode"], "toggle");
    assert_eq!(arduino["signalMode"], "auto");

    let arduino_code = tool_json(&tool_call(
        &mini_server,
        "generate_arduino_preview",
        json!({"schemeId": mini_id, "includeCode": true}),
    ));
    assert!(arduino_code["code"].as_str().unwrap().contains("void setup"));

    let tz_summary = tool_json(&tool_call(
        &mini_server,
        "get_simuledu_tz",
        json!({"schemeId": mini_id}),
    ));
    assert!(tz_summary["counts"].is_object());
    assert!(tz_summary["warnings"].is_array());
    assert!(tz_summary["text"].is_null());
    assert!(tz_summary["tz"].is_null());

    let tz_text = tool_json(&tool_call(
        &mini_server,
        "get_simuledu_tz",
        json!({"schemeId": mini_id, "format": "text"}),
    ));
    assert!(tz_text["text"]
        .as_str()
        .unwrap()
        .contains("ТЕХНИЧЕСКОЕ ЗАДАНИЕ"));

    let tz_json = tool_json(&tool_call(
        &mini_server,
        "get_simuledu_tz",
        json!({"schemeId": mini_id, "format": "json"}),
    ));
    assert!(tz_json["tz"].is_object());

    let tz_bad = tool_call(
        &mini_server,
        "get_simuledu_tz",
        json!({"schemeId": mini_id, "format": "yaml"}),
    );
    assert!(tool_is_error(&tz_bad));
}

#[test]
fn resources_and_prompts() {
    let (server, id, _database) = seeded_server("resources", &demo::mini_test_station());

    let resources = rpc(&server, json!({"jsonrpc": "2.0", "id": 1, "method": "resources/list"}));
    let uris: Vec<&str> = resources["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["uri"].as_str())
        .collect();
    let scheme_uri = format!("scheme://{id}");
    let report_uri = format!("scheme://{id}/report");
    assert!(uris.contains(&scheme_uri.as_str()));
    assert!(uris.contains(&report_uri.as_str()));
    assert!(uris.contains(&"schemes://list"));
    assert!(uris.contains(&"catalog://elements"));

    let scheme_resource = rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 2, "method": "resources/read", "params": {"uri": scheme_uri}}),
    );
    let scheme_json: Value = serde_json::from_str(
        scheme_resource["result"]["contents"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(!scheme_json["elements"].as_array().unwrap().is_empty());

    let report_resource = rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": {"uri": report_uri}}),
    );
    let report_json: Value = serde_json::from_str(
        report_resource["result"]["contents"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(report_json["routeSummary"].is_object());

    let catalog_resource = rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": {"uri": "catalog://elements"}}),
    );
    let catalog_json: Value = serde_json::from_str(
        catalog_resource["result"]["contents"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(catalog_json["types"].is_array());

    let missing = rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 5, "method": "resources/read", "params": {"uri": "scheme://nope"}}),
    );
    assert_eq!(missing["error"]["code"], -32002);

    let unknown = rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 6, "method": "resources/read", "params": {"uri": "other://thing"}}),
    );
    assert_eq!(unknown["error"]["code"], -32002);

    let prompts = rpc(&server, json!({"jsonrpc": "2.0", "id": 7, "method": "prompts/list"}));
    let names: Vec<&str> = prompts["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    assert!(names.contains(&"route-check"));
    assert!(names.contains(&"fix-route-issues"));

    let prompt = rpc(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "prompts/get",
            "params": {"name": "route-check", "arguments": {"schemeId": id}}
        }),
    );
    let text = prompt["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains(&id));
    assert!(text.contains("check_scheme"));

    let missing_arg = rpc(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "prompts/get",
            "params": {"name": "route-check", "arguments": {}}
        }),
    );
    assert_eq!(missing_arg["error"]["code"], -32602);
}

#[test]
fn write_tools_are_hidden_and_blocked_in_read_only_mode() {
    let (server, id, _database) = seeded_server("readonly-write", &demo::mini_test_station());
    let tools = rpc(&server, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(names.len(), 12);
    for write_tool in ["create_scheme", "save_scheme", "apply_routes"] {
        assert!(
            !names.contains(&write_tool),
            "{write_tool} не должен быть в списке read-only"
        );
    }

    let init = rpc(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": {"protocolVersion": "2025-06-18"}
        }),
    );
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("только чтение"));
    assert!(!instructions.contains("create_scheme"));

    let blocked = tool_call(&server, "create_scheme", json!({"title": "Нельзя"}));
    assert!(tool_is_error(&blocked));
    assert!(blocked["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Запись выключена"));
    let blocked_save = tool_call(
        &server,
        "save_scheme",
        json!({"schemeId": id, "scheme": {}}),
    );
    assert!(tool_is_error(&blocked_save));
    let blocked_apply = tool_call(&server, "apply_routes", json!({"schemeId": id}));
    assert!(tool_is_error(&blocked_apply));
}

#[test]
fn write_tools_create_save_and_apply_routes() {
    let (server, _demo_id, database) =
        seeded_server_with_write("write-tools", &demo::mini_test_station(), true);

    // В режиме записи доступны 15 инструментов с корректными аннотациями.
    let tools = rpc(&server, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let list = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(list.len(), 15);
    let write_anno = |name: &str| -> Value {
        list.iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("нет инструмента {name}"))["annotations"]
            .clone()
    };
    assert_eq!(write_anno("create_scheme")["readOnlyHint"], false);
    assert_eq!(write_anno("create_scheme")["destructiveHint"], false);
    assert_eq!(write_anno("save_scheme")["readOnlyHint"], false);
    assert_eq!(write_anno("save_scheme")["destructiveHint"], true);
    assert_eq!(write_anno("apply_routes")["destructiveHint"], true);

    let init = rpc(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": {"protocolVersion": "2025-06-18"}
        }),
    );
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("чтение и запись"));
    assert!(instructions.contains("create_scheme"));

    // create_scheme: по умолчанию dryRun=true — ничего не создаётся.
    let preview = tool_json(&tool_call(
        &server,
        "create_scheme",
        json!({"title": "Станция MCP", "station": "Тестовая", "code": "00001"}),
    ));
    assert_eq!(preview["dryRun"], true);
    assert_eq!(preview["saved"], false);
    assert_eq!(preview["summary"]["title"], json!("Станция MCP"));
    assert!(preview["next"].as_str().unwrap().contains("dryRun=false"));
    assert_eq!(database.list_schemes().unwrap().len(), 1);

    // create_scheme с dryRun=false создаёт схему.
    let created = tool_json(&tool_call(
        &server,
        "create_scheme",
        json!({"title": "Станция MCP", "station": "Тестовая", "code": "00001", "dryRun": false}),
    ));
    assert_eq!(created["dryRun"], false);
    assert_eq!(created["saved"], true);
    let new_id = created["schemeId"].as_str().unwrap().to_string();
    assert!(!new_id.is_empty());
    assert_eq!(database.list_schemes().unwrap().len(), 2);

    // save_scheme: dryRun по умолчанию — diff без записи в БД.
    let mut scheme = model::normalize_scheme(&demo::mini_test_station());
    scheme["meta"]["title"] = json!("Станция MCP (изменена)");
    let save_preview = tool_json(&tool_call(
        &server,
        "save_scheme",
        json!({"schemeId": new_id, "scheme": scheme}),
    ));
    assert_eq!(save_preview["dryRun"], true);
    assert_eq!(save_preview["saved"], false);
    assert_eq!(
        save_preview["diff"]["title"]["after"],
        json!("Станция MCP (изменена)")
    );
    let stored = database.get_scheme(&new_id).unwrap().unwrap();
    assert_eq!(stored["scheme"]["meta"]["title"], json!("Станция MCP"));

    // expectedUpdatedAt защищает от перезаписи устаревших данных.
    let wrong = tool_call(
        &server,
        "save_scheme",
        json!({
            "schemeId": new_id,
            "scheme": scheme,
            "dryRun": false,
            "expectedUpdatedAt": "2000-01-01T00:00:00Z"
        }),
    );
    assert!(tool_is_error(&wrong));
    assert!(wrong["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Схема изменена"));

    let current_updated = stored["updated_at"].as_str().unwrap().to_string();
    let saved = tool_json(&tool_call(
        &server,
        "save_scheme",
        json!({
            "schemeId": new_id,
            "scheme": scheme,
            "dryRun": false,
            "expectedUpdatedAt": current_updated
        }),
    ));
    assert_eq!(saved["saved"], true);
    let stored_after = database.get_scheme(&new_id).unwrap().unwrap();
    assert_eq!(
        stored_after["scheme"]["meta"]["title"],
        json!("Станция MCP (изменена)")
    );
    assert_eq!(
        stored_after["scheme"]["elements"].as_array().unwrap().len(),
        scheme["elements"].as_array().unwrap().len()
    );

    // apply_routes: очищаем маршруты и пересобираем их через MCP.
    let mut no_routes = stored_after["scheme"].clone();
    no_routes["routes"] = json!([]);
    let cleared = tool_json(&tool_call(
        &server,
        "save_scheme",
        json!({"schemeId": new_id, "scheme": no_routes, "dryRun": false}),
    ));
    assert_eq!(cleared["saved"], true);
    assert_eq!(
        database.get_scheme(&new_id).unwrap().unwrap()["scheme"]["routes"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let routes_preview = tool_json(&tool_call(
        &server,
        "apply_routes",
        json!({"schemeId": new_id}),
    ));
    assert_eq!(routes_preview["dryRun"], true);
    assert_eq!(routes_preview["saved"], false);
    let expected_routes = routes_preview["afterRoutes"].as_u64().unwrap();
    assert!(expected_routes > 0);
    assert_eq!(
        database.get_scheme(&new_id).unwrap().unwrap()["scheme"]["routes"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let applied = tool_json(&tool_call(
        &server,
        "apply_routes",
        json!({"schemeId": new_id, "dryRun": false}),
    ));
    assert_eq!(applied["saved"], true);
    assert_eq!(applied["afterRoutes"].as_u64().unwrap(), expected_routes);
    let stored_routes = database.get_scheme(&new_id).unwrap().unwrap();
    assert_eq!(
        stored_routes["scheme"]["routes"].as_array().unwrap().len() as u64,
        expected_routes
    );
    assert!(applied["updatedAt"].is_string());

    // Несуществующая схема — понятная ошибка.
    let missing = tool_call(
        &server,
        "apply_routes",
        json!({"schemeId": "nope", "dryRun": false}),
    );
    assert!(tool_is_error(&missing));
    assert!(missing["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("не найдена"));
}

fn run_mcp_binary_once(args: &[&str], messages: &[Value]) -> (ExitStatus, Vec<Value>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_station-scheme-mcp"))
        .args(args)
        .env_remove("SCHEME_DB")
        .env_remove("STATION_DATA_DIR")
        .env_remove("STATION_SETTINGS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("бинарник должен запуститься");
    {
        let stdin = child.stdin.as_mut().unwrap();
        for message in messages {
            writeln!(stdin, "{}", serde_json::to_string(message).unwrap()).unwrap();
        }
        stdin.flush().unwrap();
    }
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<Value> = stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (
        output.status,
        lines,
        String::from_utf8_lossy(&output.stderr).to_string(),
    )
}

#[test]
fn stdio_binary_write_mode_flags_and_settings() {
    let path = temp_db_path("stdio-write");
    let database = db::Db::new(&path);
    database.init().unwrap();
    database
        .create_scheme(Some(&demo::mini_test_station()))
        .unwrap();
    let db_arg = path.to_str().unwrap().to_string();
    let settings_path = settings::path_for_db(&path);
    assert!(!settings_path.exists());

    let init = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"protocolVersion": "2025-06-18"}
    });
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});

    // Без файла настроек и без флагов — только чтение.
    let (status, lines, stderr) =
        run_mcp_binary_once(&["--db", &db_arg], &[init.clone(), list.clone()]);
    assert!(status.success());
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 12);
    assert!(stderr.contains("только чтение"));

    // Настройка allowWrite в station-settings.json включает запись.
    let store = settings::SettingsStore::open(&settings_path);
    store.set_allow_write(true).unwrap();
    let (status, lines, stderr) =
        run_mcp_binary_once(&["--db", &db_arg], &[init.clone(), list.clone()]);
    assert!(status.success());
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 15);
    assert!(stderr.contains("запись разрешена"));

    // --read-only переопределяет настройку.
    let (status, lines, _) = run_mcp_binary_once(
        &["--db", &db_arg, "--read-only"],
        &[init.clone(), list.clone()],
    );
    assert!(status.success());
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 12);

    // --allow-write разрешает запись без файла настроек.
    store.set_allow_write(false).unwrap();
    let (status, lines, stderr) = run_mcp_binary_once(
        &["--db", &db_arg, "--allow-write"],
        &[init.clone(), list.clone()],
    );
    assert!(status.success());
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 15);
    assert!(stderr.contains("запись разрешена"));

    // Взаимоисключающие флаги — ошибка запуска.
    let (status, _lines, stderr) = run_mcp_binary_once(
        &["--db", &db_arg, "--allow-write", "--read-only"],
        &[],
    );
    assert_eq!(status.code(), Some(2));
    assert!(stderr.contains("нельзя указывать одновременно"));

    // Создание схемы через stdio с --allow-write.
    let create = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {"name": "create_scheme", "arguments": {"title": "Stdio станция", "dryRun": false}}
    });
    let before = database.list_schemes().unwrap().len();
    let (status, lines, _) = run_mcp_binary_once(
        &["--db", &db_arg, "--allow-write"],
        &[init, create],
    );
    assert!(status.success());
    assert_ne!(lines[1]["result"]["isError"], true);
    let created: Value =
        serde_json::from_str(lines[1]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(created["saved"], true);
    assert_eq!(database.list_schemes().unwrap().len(), before + 1);
}

#[test]
fn stdio_binary_serves_json_rpc() {
    let path = temp_db_path("stdio");
    let database = db::Db::new(&path);
    database.init().unwrap();
    let created = database
        .create_scheme(Some(&demo::mini_test_station()))
        .unwrap();
    let id = created["id"].as_str().unwrap().to_string();

    let mut child = Command::new(env!("CARGO_BIN_EXE_station-scheme-mcp"))
        .arg("--db")
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("бинарник должен запуститься");
    {
        let stdin = child.stdin.as_mut().unwrap();
        let messages = [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}
            }),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "list_schemes", "arguments": {}}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "check_scheme", "arguments": {"schemeId": id}}}),
        ];
        for message in messages {
            writeln!(stdin, "{}", serde_json::to_string(&message).unwrap()).unwrap();
        }
        stdin.flush().unwrap();
    }
    // Закрываем stdin, чтобы сервер завершился по EOF.
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "сервер завершился с ошибкой: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // Строк ровно три: уведомление ответа не порождает.
    assert_eq!(lines.len(), 3, "stdout: {stdout}");

    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], mcp::SERVER_NAME);

    assert_eq!(lines[1]["id"], 2);
    let listed: Value =
        serde_json::from_str(lines[1]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["schemes"][0]["id"], id.as_str());

    assert_eq!(lines[2]["id"], 3);
    let checked: Value =
        serde_json::from_str(lines[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(checked["schemeId"], id.as_str());
    assert!(checked["verdict"].is_string());
}

#[test]
fn stdio_binary_handles_missing_db_and_cli_flags() {
    let version = Command::new(env!("CARGO_BIN_EXE_station-scheme-mcp"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains(mcp::SERVER_NAME));

    let help = Command::new(env!("CARGO_BIN_EXE_station-scheme-mcp"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Использование"));

    let missing_path = temp_db_path("missing");
    let _ = std::fs::remove_file(&missing_path);
    let missing = Command::new(env!("CARGO_BIN_EXE_station-scheme-mcp"))
        .arg("--db")
        .arg(&missing_path)
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("не найдена"));

    let unknown_arg = Command::new(env!("CARGO_BIN_EXE_station-scheme-mcp"))
        .arg("--nope")
        .output()
        .unwrap();
    assert_eq!(unknown_arg.status.code(), Some(2));
}
