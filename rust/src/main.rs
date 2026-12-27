//! HTTP-сервер Rust-версии конструктора путевых схем.
//! Запуск: `cargo run -- --port 8080` (или переменная PORT).

use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use minijinja::value::Rest;
use minijinja::Value as MiniValue;
use serde_json::{json, Value};
use tower_http::services::ServeDir;

use station_scheme::{arduino_bundle, arduino_gen, catalog, db, demo, mcp, model, render_svg, reports, routes, settings, simuledu_tz, simulide_gen};

#[derive(Clone)]
struct AppState {
    db: db::Db,
    settings: Arc<settings::SettingsStore>,
    server_port: u16,
    data_dir: PathBuf,
    mcp_binary: Option<PathBuf>,
}

type ApiError = (StatusCode, Json<Value>);
type ApiResult = Result<Response, ApiError>;

fn err(status: StatusCode, message: impl Into<String>) -> ApiError {
    (status, Json(json!({"error": message.into()})))
}

fn ok_json(value: Value) -> ApiResult {
    Ok((StatusCode::OK, Json(value)).into_response())
}

fn created_json(value: Value) -> ApiResult {
    Ok((StatusCode::CREATED, Json(value)).into_response())
}

fn content_disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let fallback = ascii.trim().trim_matches('_');
    let fallback = if fallback.is_empty() { "download" } else { fallback };
    format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        fallback.replace('"', "_"),
        urlencoding::encode(name)
    )
}

fn text_response(status: StatusCode, content_type: &str, body: String, filename: Option<&str>) -> ApiResult {
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type);
    if let Some(name) = filename {
        builder = builder.header(header::CONTENT_DISPOSITION, content_disposition(name));
    }
    builder
        .body(Body::from(body))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

fn binary_response(content_type: &str, body: Vec<u8>, filename: &str) -> ApiResult {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_DISPOSITION, content_disposition(filename))
        .body(Body::from(body))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

fn parse_body(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap_or_else(|_| json!({}))
}

fn scheme_from_payload(payload: &Value) -> Value {
    payload.get("scheme").cloned().unwrap_or_else(|| payload.clone())
}

fn q_bool(q: &HashMap<String, String>, key: &str) -> bool {
    matches!(q.get(key).map(String::as_str), Some("1" | "true" | "yes"))
}

fn q_str(q: &HashMap<String, String>, key: &str, default: &str) -> String {
    q.get(key).cloned().unwrap_or_else(|| default.to_string())
}

async fn index(State(state): State<AppState>) -> Response {
    let target = match state.db.list_schemes() {
        Ok(items) if items.len() == 1 => items[0]["id"]
            .as_str()
            .map(|id| format!("/editor/{id}"))
            .unwrap_or_else(|| "/schemes".to_string()),
        _ => "/schemes".to_string(),
    };
    Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, target)
        .body(Body::empty())
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn schemes_page(State(state): State<AppState>) -> ApiResult {
    let schemes = state.db.list_schemes().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let html = render_template("schemes.html", json!({
        "schemes": schemes,
        "catalog": catalog::catalog(),
    }))?;
    text_response(StatusCode::OK, "text/html; charset=utf-8", html, None)
}

async fn editor_page(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(not_found_page("Страница или схема не найдена"));
    };
    let schemes = state.db.list_schemes().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let html = render_template("editor.html", json!({
        "record": record,
        "schemes": schemes,
    }))?;
    text_response(StatusCode::OK, "text/html; charset=utf-8", html, None)
}

async fn print_page(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(not_found_page("Страница или схема не найдена"));
    };
    let svg = render_svg::render_svg(&record["scheme"], false, true, 2.0, 1.0);
    let report = reports::full_report(&record["scheme"]);
    let html = render_template("print.html", json!({
        "record": record,
        "svg": svg,
        "report": report,
    }))?;
    text_response(StatusCode::OK, "text/html; charset=utf-8", html, None)
}

async fn tables_page(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(not_found_page("Страница или схема не найдена"));
    };
    let schemes = state.db.list_schemes().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let report = reports::full_report(&record["scheme"]);
    let html = render_template("tables.html", json!({
        "record": record,
        "schemes": schemes,
        "report": report,
    }))?;
    text_response(StatusCode::OK, "text/html; charset=utf-8", html, None)
}

fn not_found_page(message: &str) -> Response {
    text_response(
        StatusCode::NOT_FOUND,
        "text/html; charset=utf-8",
        format!("<!doctype html><meta charset=\"utf-8\"><title>404</title><h1>404</h1><p>{message}</p>"),
        None,
    )
    .unwrap_or_else(|_| StatusCode::NOT_FOUND.into_response())
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
}

fn resolve_dir(candidates: Vec<PathBuf>) -> PathBuf {
    if let Some(found) = candidates.iter().find(|p| p.exists()) {
        return found.clone();
    }
    candidates
        .last()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("."))
}

fn templates_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("TEMPLATES_DIR") {
        return PathBuf::from(dir);
    }
    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir() {
        candidates.push(dir.join("templates"));
        candidates.push(dir.join("resources").join("templates"));
        candidates.push(dir.join("..").join("templates"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../templates"));
    resolve_dir(candidates)
}

fn url_for(args: Rest<MiniValue>) -> String {
    let items: Vec<MiniValue> = args.0;
    let endpoint = items.first().and_then(|v| v.as_str()).unwrap_or("");
    let arg = items.get(1).and_then(|v| v.as_str()).unwrap_or("");
    match endpoint {
        "static" => {
            let path = static_dir().join(arg);
            let version = fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("/static/{arg}?v={version}")
        }
        "schemes_page" => "/schemes".to_string(),
        "index" => "/".to_string(),
        "editor" => format!("/editor/{arg}"),
        "print_page" => format!("/print/{arg}"),
        "tables_page" => format!("/tables/{arg}"),
        "api_export_svg" => format!("/api/schemes/{arg}/export.svg"),
        "api_export_json" => format!("/api/schemes/{arg}/export.json"),
        "api_export_arduino" => format!("/api/schemes/{arg}/arduino.ino"),
        "api_export_arduino_zip" => format!("/api/schemes/{arg}/arduino.zip"),
        "api_simuledu_tz" | "simuledu_tz" => format!("/api/schemes/{arg}/simuledu-tz"),
        _ => "/".to_string(),
    }
}

fn render_template(name: &str, context: Value) -> Result<String, ApiError> {
    let dir = templates_dir();
    let mut env = minijinja::Environment::new();
    env.add_function("url_for", url_for);
    env.add_filter("tojson", |value: MiniValue| -> MiniValue {
        let json = serde_json::to_string(&value).unwrap_or_else(|_| "null".to_string());
        let js_safe = json
            .replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .replace('&', "\\u0026")
            .replace('\'', "\\u0027");
        MiniValue::from_safe_string(js_safe)
    });
    let entries = fs::read_dir(&dir)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Не удалось открыть каталог шаблонов: {e}")))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("html") {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else { continue };
        let source = fs::read_to_string(&path)
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Не удалось прочитать шаблон {file_name}: {e}")))?;
        let source = source
            .replace("scheme_id=", "")
            .replace("filename=", "")
            .replace(".replace('T', ' ')", " | replace('T', ' ')")
            .replace("row.switches.get(column.id, '·')", "row.switches[column.id] | default('·')")
            .replace("row.sections.get(column.id, '·')", "row.sections[column.id] | default('·')");
        env.add_template_owned(file_name.to_string(), source)
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Ошибка шаблона {file_name}: {e}")))?;
    }
    let template = env
        .get_template(name)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Шаблон {name} не найден: {e}")))?;
    template
        .render(&context)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Ошибка рендера {name}: {e}")))
}

async fn health(State(state): State<AppState>) -> ApiResult {
    let count = state.db.count_schemes().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    ok_json(json!({"status": "ok", "schemes": count}))
}

async fn api_catalog() -> ApiResult {
    ok_json(catalog::catalog())
}

async fn api_list_schemes(State(state): State<AppState>) -> ApiResult {
    let items = state.db.list_schemes().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    ok_json(json!({"schemes": items}))
}

async fn api_create_scheme(State(state): State<AppState>, body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = if payload.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
        if payload.get("scheme").is_some() {
            payload.get("scheme").cloned()
        } else if payload.get("elements").is_some() || payload.get("meta").is_some() {
            Some(payload.clone())
        } else {
            None
        }
    } else {
        None
    };
    let record = state.db.create_scheme(scheme.as_ref()).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    created_json(record)
}

async fn api_create_test_station(State(state): State<AppState>) -> ApiResult {
    let record = state.db.create_scheme(Some(&demo::mini_test_station()))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    created_json(record)
}

async fn api_get_scheme(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    match state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? {
        Some(record) => ok_json(record),
        None => Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response()),
    }
}

async fn api_update_scheme(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> ApiResult {
    if body.is_empty() {
        return Ok(err(StatusCode::BAD_REQUEST, "Ожидается JSON").into_response());
    }
    let payload = parse_body(&body);
    if payload.is_null() {
        return Ok(err(StatusCode::BAD_REQUEST, "Ожидается JSON").into_response());
    }
    let scheme = scheme_from_payload(&payload);
    match state.db.update_scheme(&id, &scheme).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? {
        Some(record) => ok_json(record),
        None => Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response()),
    }
}

async fn api_delete_scheme(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let deleted = state.db.delete_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if deleted {
        ok_json(json!({"deleted": id}))
    } else {
        Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response())
    }
}

async fn api_duplicate_scheme(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    match state.db.duplicate_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? {
        Some(record) => created_json(record),
        None => Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response()),
    }
}

async fn api_validate(body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    ok_json(json!({
        "issues": reports::validate(&scheme),
        "summary": reports::summary(&scheme),
    }))
}

async fn api_report(body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    ok_json(reports::full_report(&scheme))
}

async fn api_build_routes(body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let mut scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    let keep_manual = payload.get("keepManual").map(|v| v.as_bool().unwrap_or(true)).unwrap_or(true);
    let (built, stats) = routes::build_routes(&scheme, keep_manual);
    scheme["routes"] = Value::Array(built);
    let sections = routes::build_sections(&scheme);
    let routes_value = routes::recompute_hostility(scheme["routes"].as_array().map(Vec::as_slice).unwrap_or(&[]));
    scheme["routes"] = Value::Array(routes_value.clone());
    let mut issues = routes::validate_routes(&scheme);
    issues.extend(routes::validate_sections(&scheme));
    ok_json(json!({
        "routes": routes_value,
        "sections": sections,
        "stats": stats,
        "summary": reports::route_summary(&scheme),
        "issues": issues,
        "bindings": routes::signal_binding_table(&scheme),
    }))
}

async fn api_refresh_routes(body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let mut scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    let old = scheme["routes"].as_array().cloned().unwrap_or_default();
    let refreshed = routes::recompute_hostility(&old);
    scheme["routes"] = Value::Array(refreshed.clone());
    ok_json(json!({
        "routes": refreshed,
        "hostility": routes::hostility_pairs(&scheme),
        "summary": reports::route_summary(&scheme),
    }))
}

async fn api_sections(body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    ok_json(json!({
        "sections": routes::build_sections(&scheme),
        "table": routes::section_table(&scheme),
        "matrix": routes::route_section_matrix(&scheme),
        "issues": routes::validate_sections(&scheme),
    }))
}

async fn api_route_from_sections(body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    let keys: Vec<String> = payload
        .get("sections")
        .and_then(Value::as_array)
        .map(|items| items.iter().take(model::MAX_SECTIONS).map(|v| v.as_str().unwrap_or("").to_string()).collect())
        .unwrap_or_default();
    let signal_id = payload.get("signal").and_then(Value::as_str).unwrap_or("");
    let (route, error) = routes::build_route_from_sections(&scheme, &keys, signal_id);
    if let Some(e) = error {
        return Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response());
    }
    let Some(mut route) = route else {
        return Ok(err(StatusCode::UNPROCESSABLE_ENTITY, "Не удалось построить маршрут").into_response());
    };
    if let Some(rid) = payload.get("routeId").and_then(Value::as_str) {
        if !rid.is_empty() {
            route["id"] = Value::String(rid.to_string());
        }
    }
    ok_json(json!({"route": route}))
}

async fn api_scheme_report(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response());
    };
    ok_json(reports::full_report(&record["scheme"]))
}

async fn api_export_json(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response());
    };
    let body = serde_json::to_string_pretty(&record["scheme"]).unwrap_or_else(|_| "{}".to_string());
    let title = record["scheme"]["meta"]["title"].as_str().unwrap_or("scheme");
    text_response(StatusCode::OK, "application/json; charset=utf-8", body, Some(&format!("{title}.json")))
}

async fn api_export_svg(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response());
    };
    let padding = q.get("padding").and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.5);
    let zoom = q.get("zoom").and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.0);
    let svg = render_svg::render_svg(&record["scheme"], q_bool(&q, "grid"), q_bool(&q, "frame"), padding, zoom);
    let title = record["scheme"]["meta"]["title"].as_str().unwrap_or("scheme");
    let filename = if q_bool(&q, "download") { Some(format!("{title}.svg")) } else { None };
    text_response(StatusCode::OK, "image/svg+xml; charset=utf-8", svg, filename.as_deref())
}

async fn api_export_all(State(state): State<AppState>) -> ApiResult {
    let items = state.db.list_schemes().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let mut bundle = Vec::new();
    for item in &items {
        if let Some(id) = item["id"].as_str() {
            if let Some(record) = state.db.get_scheme(id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? {
                bundle.push(json!({
                    "id": record["id"], "created_at": record["created_at"], "updated_at": record["updated_at"], "scheme": record["scheme"]
                }));
            }
        }
    }
    let body = serde_json::to_string_pretty(&json!({"exported_at": db::now(), "count": bundle.len(), "schemes": bundle})).unwrap_or_else(|_| "{}".to_string());
    let stamp = db::now()[..10].to_string();
    text_response(StatusCode::OK, "application/json; charset=utf-8", body, Some(&format!("shemy-stanciy-{stamp}.json")))
}

async fn api_export_arduino(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response());
    };
    let sw_mode = q_str(&q, "sw_mode", "toggle");
    let signal_mode = q_str(&q, "signal_mode", "auto");
    let board = q_str(&q, "board", "auto");
    let servo_mode = q_str(&q, "servo_mode", "auto");
    let boards: usize = q
        .get("boards")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1);
    if boards > 1 {
        return Ok(err(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "Для нескольких плат скачайте ZIP-архив (/arduino.zip?boards={})",
                boards
            ),
        )
        .into_response());
    }
    match arduino_gen::build_sketch_opts(
        &record["scheme"],
        &sw_mode,
        None,
        &signal_mode,
        &board,
        &servo_mode,
        None,
    ) {
        Ok(code) => {
            let title = record["scheme"]["meta"]["title"].as_str().unwrap_or("station");
            let filename = if q_bool(&q, "download") { Some(format!("{title}.ino")) } else { None };
            text_response(StatusCode::OK, "text/plain; charset=utf-8", code, filename.as_deref())
        }
        Err(e) => Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response()),
    }
}

fn payload_str(payload: &Value, q: &HashMap<String, String>, key: &str, default: &str) -> String {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| q_str(q, key, default))
}

fn payload_usize(payload: &Value, q: &HashMap<String, String>, key: &str, default: usize) -> usize {
    payload
        .get(key)
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
        })
        .map(|v| if v < 1 { default } else { v as usize })
        .or_else(|| q.get(key).and_then(|v| v.parse::<usize>().ok()))
        .unwrap_or(default)
}

async fn api_arduino_payload(Query(q): Query<HashMap<String, String>>, body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    let sw_mode = payload_str(&payload, &q, "sw_mode", "toggle");
    let signal_mode = payload_str(&payload, &q, "signal_mode", "auto");
    let board = payload_str(&payload, &q, "board", "auto");
    let servo_mode = payload_str(&payload, &q, "servo_mode", "auto");
    let boards = payload_usize(&payload, &q, "boards", 1);
    let sw_pin = payload.get("sw_pin").and_then(|v| v.as_i64()).map(|v| v as i32)
        .or_else(|| q.get("sw_pin").and_then(|v| v.parse::<i32>().ok()));
    match arduino_gen::generate_opts(
        &scheme,
        &sw_mode,
        sw_pin,
        &signal_mode,
        &board,
        &servo_mode,
        boards,
    ) {
        Ok(result) => ok_json(result),
        Err(e) => Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response()),
    }
}

async fn api_export_arduino_zip(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response());
    };
    let sw_mode = q_str(&q, "sw_mode", "toggle");
    let signal_mode = q_str(&q, "signal_mode", "auto");
    let board = q_str(&q, "board", "auto");
    let servo_mode = q_str(&q, "servo_mode", "auto");
    let boards: usize = q
        .get("boards")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1);
    match arduino_bundle::build_bundle_opts(
        &record["scheme"],
        &sw_mode,
        None,
        &signal_mode,
        &board,
        &servo_mode,
        boards,
    ) {
        Ok(bundle) => {
            let title = record["scheme"]["meta"]["title"].as_str().unwrap_or("station");
            binary_response("application/zip", bundle.bytes, &format!("{title}-arduino.zip"))
        }
        Err(e) => Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response()),
    }
}

async fn api_arduino_zip_payload(Query(q): Query<HashMap<String, String>>, body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    let sw_mode = payload_str(&payload, &q, "sw_mode", "toggle");
    let signal_mode = payload_str(&payload, &q, "signal_mode", "auto");
    let board = payload_str(&payload, &q, "board", "auto");
    let servo_mode = payload_str(&payload, &q, "servo_mode", "auto");
    let boards = payload_usize(&payload, &q, "boards", 1);
    let sw_pin = payload.get("sw_pin").and_then(|v| v.as_i64()).map(|v| v as i32)
        .or_else(|| q.get("sw_pin").and_then(|v| v.parse::<i32>().ok()));
    match arduino_bundle::build_bundle_opts(
        &scheme,
        &sw_mode,
        sw_pin,
        &signal_mode,
        &board,
        &servo_mode,
        boards,
    ) {
        Ok(bundle) => {
            let title = scheme["meta"]["title"].as_str().unwrap_or("station");
            binary_response("application/zip", bundle.bytes, &format!("{title}-arduino.zip"))
        }
        Err(e) => Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response()),
    }
}

async fn api_export_simulide(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response());
    };
    let sw_mode = q_str(&q, "sw_mode", "toggle");
    let sw_pin = q.get("sw_pin").and_then(|v| v.parse::<i32>().ok());
    let signal_mode = q_str(&q, "signal_mode", "auto");
    match simulide_gen::generate(&record["scheme"], &sw_mode, sw_pin, &signal_mode) {
        Ok(result) => {
            let title = record["scheme"]["meta"]["title"].as_str().unwrap_or("station");
            let filename = if q_bool(&q, "download") { Some(format!("{title}.sim1")) } else { None };
            text_response(
                StatusCode::OK,
                "text/plain; charset=utf-8",
                result["sim1"].as_str().unwrap_or("").to_string(),
                filename.as_deref(),
            )
        }
        Err(e) => Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response()),
    }
}

async fn api_simulide_payload(
    Query(q): Query<HashMap<String, String>>,
    body: axum::body::Bytes,
) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    let sw_mode = payload
        .get("sw_mode")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| q_str(&q, "sw_mode", "toggle"));
    let sw_pin = payload
        .get("sw_pin")
        .and_then(|v| v.as_i64())
        .map(|v| v as i32)
        .or_else(|| q.get("sw_pin").and_then(|v| v.parse::<i32>().ok()));
    let signal_mode = payload
        .get("signal_mode")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| q_str(&q, "signal_mode", "auto"));
    match simulide_gen::generate(&scheme, &sw_mode, sw_pin, &signal_mode) {
        Ok(result) => ok_json(result),
        Err(e) => Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response()),
    }
}

async fn api_simulide_sim1_payload(
    Query(q): Query<HashMap<String, String>>,
    body: axum::body::Bytes,
) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    let sw_mode = payload
        .get("sw_mode")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| q_str(&q, "sw_mode", "toggle"));
    let sw_pin = payload
        .get("sw_pin")
        .and_then(|v| v.as_i64())
        .map(|v| v as i32)
        .or_else(|| q.get("sw_pin").and_then(|v| v.parse::<i32>().ok()));
    let signal_mode = payload
        .get("signal_mode")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| q_str(&q, "signal_mode", "auto"));
    match simulide_gen::generate(&scheme, &sw_mode, sw_pin, &signal_mode) {
        Ok(result) => text_response(
            StatusCode::OK,
            "text/plain; charset=utf-8",
            result["sim1"].as_str().unwrap_or("").to_string(),
            None,
        ),
        Err(e) => Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response()),
    }
}

async fn api_simuledu(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let Some(record) = state.db.get_scheme(&id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? else {
        return Ok(err(StatusCode::NOT_FOUND, "Схема не найдена").into_response());
    };
    let sw_mode = q_str(&q, "sw_mode", "toggle");
    match simuledu_tz::generate(&record["scheme"], &sw_mode) {
        Ok(result) => {
            if q_bool(&q, "download") {
                let title = record["scheme"]["meta"]["title"].as_str().unwrap_or("station");
                let body = serde_json::to_string_pretty(&result["tz"]).unwrap_or_else(|_| "{}".to_string());
                text_response(StatusCode::OK, "application/json; charset=utf-8", body, Some(&format!("tz-simuledu-{title}.json")))
            } else if q.get("format").map(String::as_str) == Some("text") {
                text_response(StatusCode::OK, "text/plain; charset=utf-8", result["text"].as_str().unwrap_or("").to_string(), None)
            } else {
                ok_json(result)
            }
        }
        Err(e) => Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response()),
    }
}

async fn api_simuledu_payload(Query(q): Query<HashMap<String, String>>, body: axum::body::Bytes) -> ApiResult {
    let payload = parse_body(&body);
    let scheme = model::normalize_scheme(&scheme_from_payload(&payload));
    let sw_mode = payload.get("sw_mode").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| q_str(&q, "sw_mode", "toggle"));
    match simuledu_tz::generate(&scheme, &sw_mode) {
        Ok(result) => {
            if payload.get("format").and_then(Value::as_str) == Some("text") {
                text_response(StatusCode::OK, "text/plain; charset=utf-8", result["text"].as_str().unwrap_or("").to_string(), None)
            } else {
                ok_json(result)
            }
        }
        Err(e) => Ok(err(StatusCode::UNPROCESSABLE_ENTITY, e).into_response()),
    }
}

// --------------------------------------------------------------------------
// MCP HTTP-транспорт и настройки
// --------------------------------------------------------------------------

fn mcp_binary_path() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "station-scheme-mcp.exe"
    } else {
        "station-scheme-mcp"
    };
    let env_path = std::env::var("STATION_MCP_EXE")
        .ok()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    if let Some(path) = &env_path {
        if path.exists() {
            return Some(path.clone());
        }
    }
    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir() {
        candidates.push(dir.join(name));
        candidates.push(dir.join("resources").join(name));
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest.join("target").join("debug").join(name));
    candidates.push(manifest.join("target").join("release").join(name));
    if let Some(found) = candidates.iter().find(|p| p.exists()) {
        return Some(found.clone());
    }
    env_path
}

fn mcp_settings_payload(state: &AppState) -> Value {
    let current = state.settings.snapshot();
    json!({
        "enabled": current.http_enabled,
        "url": format!("http://127.0.0.1:{}/mcp", state.server_port),
        "port": state.server_port,
        "preferredPort": current.http_port,
        "token": current.token,
        "allowWrite": current.allow_write,
        "readOnly": !current.allow_write,
        "dataDir": state.data_dir.to_string_lossy(),
        "dbPath": state.db.path.to_string_lossy(),
        "settingsPath": state.settings.path().to_string_lossy(),
        "mcpBinary": state.mcp_binary.as_ref().map(|p| p.to_string_lossy().to_string()),
    })
}

async fn api_mcp_settings(State(state): State<AppState>) -> ApiResult {
    ok_json(mcp_settings_payload(&state))
}

async fn api_mcp_settings_update(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> ApiResult {
    let payload = parse_body(&body);
    let enabled = match payload.get("enabled") {
        Some(Value::Bool(value)) => Some(*value),
        Some(_) => {
            return Ok(err(
                StatusCode::BAD_REQUEST,
                "Поле enabled должно быть true/false",
            )
            .into_response());
        }
        None => None,
    };
    let allow_write = match payload.get("allowWrite") {
        Some(Value::Bool(value)) => Some(*value),
        Some(_) => {
            return Ok(err(
                StatusCode::BAD_REQUEST,
                "Поле allowWrite должно быть true/false",
            )
            .into_response());
        }
        None => None,
    };
    if enabled.is_none() && allow_write.is_none() {
        return Ok(err(
            StatusCode::BAD_REQUEST,
            "Нужно хотя бы одно поле: enabled или allowWrite (true/false)",
        )
        .into_response());
    }
    match state.settings.update(enabled, allow_write) {
        Ok(_) => ok_json(mcp_settings_payload(&state)),
        Err(e) => Ok(err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Не удалось сохранить настройки: {e}"),
        )
        .into_response()),
    }
}

async fn api_mcp_rotate_token(State(state): State<AppState>) -> ApiResult {
    match state.settings.rotate_token() {
        Ok(_) => ok_json(mcp_settings_payload(&state)),
        Err(e) => Ok(err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Не удалось сохранить настройки: {e}"),
        )
        .into_response()),
    }
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn mcp_json_response(status: StatusCode, value: &Value) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Body::from(value.to_string()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn mcp_http_error(status: StatusCode, message: &str) -> Response {
    mcp_json_response(status, &json!({"error": message}))
}

/// Streamable HTTP транспорт MCP: `POST /mcp` с JSON-RPC 2.0 сообщением.
/// Сервер stateless; на уведомления отвечает 202 Accepted без тела.
async fn mcp_http(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let current = state.settings.snapshot();
    if !current.http_enabled {
        return mcp_http_error(
            StatusCode::FORBIDDEN,
            "MCP-сервер выключен в настройках приложения (кнопка «MCP / ИИ»).",
        );
    }
    let authorized = bearer_token(&headers)
        .map(|token| constant_time_eq(token.as_bytes(), current.token.as_bytes()))
        .unwrap_or(false);
    if !authorized {
        return mcp_http_error(
            StatusCode::UNAUTHORIZED,
            "Нужен заголовок Authorization: Bearer <токен из настроек MCP>.",
        );
    }
    let message: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(e) => {
            return mcp_json_response(
                StatusCode::BAD_REQUEST,
                &json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {"code": -32700, "message": format!("Ошибка разбора JSON: {e}")}
                }),
            );
        }
    };
    if message.is_array() {
        return mcp_json_response(
            StatusCode::BAD_REQUEST,
            &json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {"code": -32600, "message": "Пакетные запросы JSON-RPC не поддерживаются"}
            }),
        );
    }
    let server = mcp::McpServer::new(state.db.clone(), current.allow_write);
    match server.handle_message(&message) {
        Some(response) => mcp_json_response(StatusCode::OK, &response),
        None => Response::builder()
            .status(StatusCode::ACCEPTED)
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
    }
}

fn static_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("STATIC_DIR") {
        return PathBuf::from(dir);
    }
    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir() {
        candidates.push(dir.join("static"));
        candidates.push(dir.join("resources").join("static"));
        candidates.push(dir.join("..").join("static"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../static"));
    resolve_dir(candidates)
}

fn db_path() -> PathBuf {
    if let Ok(path) = std::env::var("SCHEME_DB") {
        return PathBuf::from(path);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("schemes.db");
        }
    }
    PathBuf::from("schemes.db")
}

#[tokio::main]
async fn main() {
    let db_path = db_path();
    eprintln!("Rust DB path: {}", db_path.display());
    let db = db::Db::new(&db_path);
    if let Err(e) = db.seed_if_empty() {
        eprintln!("Ошибка инициализации БД ({}): {e}", db_path.display());
    }
    let port: u16 = std::env::var("PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(8080);
    let settings_path = settings::path_for_db(&db_path);
    let settings_store = settings::SettingsStore::open(&settings_path);
    let mcp_settings = settings_store.snapshot();
    let data_dir = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(FsPath::to_path_buf)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let state = AppState {
        db,
        settings: Arc::new(settings_store),
        server_port: port,
        data_dir,
        mcp_binary: mcp_binary_path(),
    };
    let app = Router::new()
        .route("/", get(index))
        .route("/schemes", get(schemes_page))
        .route("/editor/:id", get(editor_page))
        .route("/print/:id", get(print_page))
        .route("/tables/:id", get(tables_page))
        .route("/health", get(health))
        .route("/api/catalog", get(api_catalog))
        .route("/mcp", post(mcp_http))
        .route("/api/settings/mcp", get(api_mcp_settings).put(api_mcp_settings_update))
        .route("/api/settings/mcp/rotate-token", post(api_mcp_rotate_token))
        .route("/api/schemes", get(api_list_schemes).post(api_create_scheme))
        .route("/api/schemes/test", post(api_create_test_station))
        .route("/api/schemes/:id", get(api_get_scheme).put(api_update_scheme).delete(api_delete_scheme))
        .route("/api/schemes/:id/duplicate", post(api_duplicate_scheme))
        .route("/api/validate", post(api_validate))
        .route("/api/report", post(api_report))
        .route("/api/routes/build", post(api_build_routes))
        .route("/api/routes/refresh", post(api_refresh_routes))
        .route("/api/sections", post(api_sections))
        .route("/api/routes/from-sections", post(api_route_from_sections))
        .route("/api/schemes/:id/report", get(api_scheme_report))
        .route("/api/schemes/:id/export.json", get(api_export_json))
        .route("/api/schemes/:id/export.svg", get(api_export_svg))
        .route("/api/export/all", get(api_export_all))
        .route("/api/schemes/:id/arduino.ino", get(api_export_arduino))
        .route("/api/schemes/:id/arduino.zip", get(api_export_arduino_zip))
        .route("/api/arduino", post(api_arduino_payload))
        .route("/api/arduino.zip", post(api_arduino_zip_payload))
        .route("/api/schemes/:id/simuledu-tz", get(api_simuledu))
        .route("/api/simuledu-tz", post(api_simuledu_payload))
        .route("/api/schemes/:id/simulide.sim1", get(api_export_simulide))
        .route("/api/simulide.sim1", post(api_simulide_sim1_payload))
        .route("/api/simulide", post(api_simulide_payload))
        .nest_service("/static", ServeDir::new(static_dir()))
        .with_state(state);

    if mcp_settings.http_enabled {
        eprintln!("MCP HTTP-сервер включён: http://127.0.0.1:{port}/mcp");
    } else {
        eprintln!("MCP HTTP-сервер выключен (включается в приложении: «MCP / ИИ»).");
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    println!("Rust-сервер конструктора схем: http://{addr}/");
    let listener = tokio::net::TcpListener::bind(addr).await.expect("не удалось занять порт");
    axum::serve(listener, app).await.expect("ошибка HTTP-сервера");
}
