//! Интеграционные тесты HTTP-транспорта `/mcp` и API настроек MCP.
//!
//! Запускают собранный бинарник `station-scheme` на свободном порту с временной
//! БД SQLite и файлом настроек; запросы идут по локальному HTTP/1.1.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use station_scheme::{db, demo, settings};

fn temp_dir(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("mcp-http-{label}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.local_addr().unwrap().port()
}

struct TestServer {
    child: Option<Child>,
}

impl TestServer {
    fn start(db_path: &Path, settings_path: &Path, port: u16) -> Self {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let child = Command::new(env!("CARGO_BIN_EXE_station-scheme"))
            .env("PORT", port.to_string())
            .env("SCHEME_DB", db_path)
            .env("STATION_SETTINGS", settings_path)
            .env("STATIC_DIR", manifest.join("../static"))
            .env("TEMPLATES_DIR", manifest.join("../templates"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("сервер должен запуститься");
        let mut server = Self {
            child: Some(child),
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Ok((200, _)) = http_raw(port, "GET", "/health", &[], b"") {
                return server;
            }
            if let Some(child) = server.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    panic!("сервер завершился при запуске: {status:?}");
                }
            }
            if Instant::now() > deadline {
                server.stop();
                panic!("сервер не ответил на /health");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn http_raw(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<(u16, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut request =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() || method == "POST" || method == "PUT" {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    let mut raw = request.into_bytes();
    raw.extend_from_slice(body);
    stream.write_all(&raw)?;
    stream.flush()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    let text = String::from_utf8_lossy(&response).to_string();
    let (head, payload) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(0);
    Ok((status, payload.to_string()))
}

fn http_json(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
) -> (u16, Value) {
    let body_text = body.map(|value| value.to_string()).unwrap_or_default();
    let mut all_headers: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
    all_headers.extend_from_slice(headers);
    let (status, payload) = http_raw(port, method, path, &all_headers, body_text.as_bytes()).unwrap();
    let parsed: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
    (status, parsed)
}

fn rpc(port: u16, token: Option<&str>, payload: &Value) -> (u16, Value) {
    let auth = token.map(|token| format!("Bearer {token}"));
    let headers: Vec<(&str, &str)> = auth
        .as_ref()
        .map(|value| vec![("Authorization", value.as_str())])
        .unwrap_or_default();
    http_json(port, "POST", "/mcp", &headers, Some(payload))
}

fn initialize_message() -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "mcp-http-test", "version": "1.0"}
        }
    })
}

#[test]
fn settings_store_creates_persists_and_rotates_token() {
    let dir = temp_dir("settings");
    let path = dir.join("station-settings.json");

    let store = settings::SettingsStore::open(&path);
    let first = store.snapshot();
    assert!(!first.http_enabled);
    assert_eq!(first.token.len(), 64);
    assert_eq!(first.http_port, settings::DEFAULT_MCP_HTTP_PORT);
    assert!(path.exists());
    let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(on_disk["mcp"]["httpEnabled"], false);
    assert_eq!(on_disk["mcp"]["token"], first.token.as_str());
    assert_eq!(on_disk["mcp"]["httpPort"], settings::DEFAULT_MCP_HTTP_PORT);
    assert_eq!(on_disk["mcp"]["allowWrite"], false);
    assert!(!first.allow_write);

    let updated = store.set_http_enabled(true).unwrap();
    assert!(updated.http_enabled);
    let reopened = settings::SettingsStore::open(&path);
    assert!(reopened.snapshot().http_enabled);
    assert_eq!(reopened.snapshot().token, first.token);
    assert!(!reopened.snapshot().allow_write);

    let with_write = reopened.set_allow_write(true).unwrap();
    assert!(with_write.allow_write);
    assert!(reopened.snapshot().allow_write);
    let after_write: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(after_write["mcp"]["allowWrite"], true);
    let reopened_write = settings::SettingsStore::open(&path);
    assert!(reopened_write.snapshot().allow_write);

    let rotated = reopened.rotate_token().unwrap();
    assert_ne!(rotated.token, first.token);
    assert_eq!(rotated.token.len(), 64);
    let after_rotate: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(after_rotate["mcp"]["token"], rotated.token.as_str());
    assert!(after_rotate["mcp"]["httpEnabled"].as_bool().unwrap());
    assert!(after_rotate["mcp"]["allowWrite"].as_bool().unwrap());

    // Повреждённый файл не роняет хранилище: восстанавливаются значения по умолчанию.
    let broken = dir.join("broken-settings.json");
    std::fs::write(&broken, "{не json").unwrap();
    let repaired = settings::SettingsStore::open(&broken);
    assert!(!repaired.snapshot().http_enabled);
    assert!(!repaired.snapshot().allow_write);
    assert_eq!(repaired.snapshot().token.len(), 64);
    let repaired_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(&broken).unwrap()).unwrap();
    assert_eq!(repaired_disk["mcp"]["token"], repaired.snapshot().token.as_str());
}

#[test]
fn http_mcp_transport_and_settings_api() {
    let dir = temp_dir("transport");
    let db_path = dir.join("schemes.db");
    let settings_path = dir.join("station-settings.json");
    let database = db::Db::new(&db_path);
    database.init().unwrap();
    let created = database
        .create_scheme(Some(&demo::mini_test_station()))
        .unwrap();
    let scheme_id = created["id"].as_str().unwrap().to_string();

    let port = free_port();
    let mut server = TestServer::start(&db_path, &settings_path, port);

    // Страницы рендерятся с новым диалогом настроек MCP.
    let (status, schemes_html) = http_raw(port, "GET", "/schemes", &[], b"").unwrap();
    assert_eq!(status, 200);
    assert!(schemes_html.contains("id=\"mcp-settings-dialog\""));
    assert!(schemes_html.contains("id=\"btn-mcp-settings\""));
    let (status, editor_html) = http_raw(port, "GET", &format!("/editor/{scheme_id}"), &[], b"").unwrap();
    assert_eq!(status, 200);
    assert!(editor_html.contains("data-act=\"mcp-settings\""));
    assert!(editor_html.contains("id=\"mcp-settings-dialog\""));

    // Настройки по умолчанию: HTTP MCP выключен, токен уже сгенерирован.
    let (status, payload) = http_json(port, "GET", "/api/settings/mcp", &[], None);
    assert_eq!(status, 200);
    assert_eq!(payload["enabled"], false);
    assert_eq!(payload["readOnly"], true);
    assert_eq!(payload["allowWrite"], false);
    assert_eq!(payload["port"], port);
    assert_eq!(payload["preferredPort"], settings::DEFAULT_MCP_HTTP_PORT);
    assert_eq!(payload["url"], format!("http://127.0.0.1:{port}/mcp"));
    assert_eq!(payload["token"].as_str().unwrap().len(), 64);
    assert!(payload["settingsPath"].as_str().unwrap().ends_with("station-settings.json"));
    assert!(payload["dbPath"].as_str().unwrap().ends_with("schemes.db"));
    assert!(payload["mcpBinary"].is_null() || payload["mcpBinary"].as_str().unwrap().contains("station-scheme-mcp"));
    let token = payload["token"].as_str().unwrap().to_string();
    assert!(settings_path.exists());

    // Пока HTTP выключен, /mcp отвечает 403 даже с токеном.
    let (status, body) = rpc(port, Some(&token), &initialize_message());
    assert_eq!(status, 403);
    assert!(body["error"].as_str().unwrap().contains("выключен"));

    // Включение/выключение через API и валидация тела.
    let (status, _) = http_json(port, "PUT", "/api/settings/mcp", &[], Some(&json!({})));
    assert_eq!(status, 400);
    let (status, _) = http_json(
        port,
        "PUT",
        "/api/settings/mcp",
        &[],
        Some(&json!({"enabled": "yes"})),
    );
    assert_eq!(status, 400);
    let (status, payload) = http_json(port, "PUT", "/api/settings/mcp", &[], Some(&json!({"enabled": true})));
    assert_eq!(status, 200);
    assert_eq!(payload["enabled"], true);
    let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(&settings_path).unwrap()).unwrap();
    assert_eq!(on_disk["mcp"]["httpEnabled"], true);

    // Авторизация: без токена и с неверным токеном — 401.
    let (status, _) = rpc(port, None, &initialize_message());
    assert_eq!(status, 401);
    let (status, _) = rpc(port, Some("wrong-token"), &initialize_message());
    assert_eq!(status, 401);

    // initialize по HTTP.
    let (status, response) = rpc(port, Some(&token), &initialize_message());
    assert_eq!(status, 200);
    assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(response["result"]["serverInfo"]["name"], "station-scheme-mcp");

    // Уведомление — 202 Accepted без тела.
    let (status, payload) = http_raw(
        port,
        "POST",
        "/mcp",
        &[
            ("Content-Type", "application/json"),
            ("Authorization", &format!("Bearer {token}")),
        ],
        br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    )
    .unwrap();
    assert_eq!(status, 202);
    assert!(payload.trim().is_empty(), "тело 202 должно быть пустым: {payload:?}");

    // tools/call по HTTP возвращает те же данные, что и stdio.
    let call = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {"name": "check_scheme", "arguments": {"schemeId": scheme_id, "limit": 5}}
    });
    let (status, response) = rpc(port, Some(&token), &call);
    assert_eq!(status, 200);
    assert_ne!(response["result"]["isError"], true);
    let checked: Value =
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(checked["schemeId"], scheme_id.as_str());
    assert!(!checked["routes"].as_array().unwrap().is_empty());

    // Пока запись выключена, инструменты записи не перечисляются и не работают.
    let (status, response) = rpc(
        port,
        Some(&token),
        &json!({"jsonrpc": "2.0", "id": 20, "method": "tools/list"}),
    );
    assert_eq!(status, 200);
    assert_eq!(response["result"]["tools"].as_array().unwrap().len(), 12);
    let (status, response) = rpc(
        port,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": {"name": "create_scheme", "arguments": {"title": "Нельзя"}}
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(response["result"]["isError"], true);
    assert!(response["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Запись выключена"));

    // Включение записи через API: 15 инструментов и создание схемы по HTTP.
    let (status, payload) = http_json(
        port,
        "PUT",
        "/api/settings/mcp",
        &[],
        Some(&json!({"allowWrite": true})),
    );
    assert_eq!(status, 200);
    assert_eq!(payload["allowWrite"], true);
    assert_eq!(payload["readOnly"], false);
    let on_disk_write: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings_path).unwrap()).unwrap();
    assert_eq!(on_disk_write["mcp"]["allowWrite"], true);

    let (status, response) = rpc(
        port,
        Some(&token),
        &json!({"jsonrpc": "2.0", "id": 22, "method": "tools/list"}),
    );
    assert_eq!(status, 200);
    let tool_names: Vec<&str> = response["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(tool_names.len(), 15);
    assert!(tool_names.contains(&"create_scheme"));

    let (status, response) = rpc(
        port,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 23,
            "method": "tools/call",
            "params": {"name": "create_scheme", "arguments": {"title": "Станция по HTTP", "dryRun": true}}
        }),
    );
    assert_eq!(status, 200);
    assert_ne!(response["result"]["isError"], true);
    let preview: Value =
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(preview["saved"], false);
    let (_, schemes_before) = http_json(port, "GET", "/api/schemes", &[], None);
    assert_eq!(schemes_before["schemes"].as_array().unwrap().len(), 1);

    let (status, response) = rpc(
        port,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 24,
            "method": "tools/call",
            "params": {"name": "create_scheme", "arguments": {"title": "Станция по HTTP", "dryRun": false}}
        }),
    );
    assert_eq!(status, 200);
    assert_ne!(response["result"]["isError"], true);
    let created: Value =
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(created["saved"], true);
    let new_scheme_id = created["schemeId"].as_str().unwrap().to_string();
    assert!(!new_scheme_id.is_empty());
    let (_, schemes_after) = http_json(port, "GET", "/api/schemes", &[], None);
    assert_eq!(schemes_after["schemes"].as_array().unwrap().len(), 2);

    // Битая строка JSON → 400 и ошибка разбора JSON-RPC.
    let (status, payload) = http_raw(
        port,
        "POST",
        "/mcp",
        &[
            ("Content-Type", "application/json"),
            ("Authorization", &format!("Bearer {token}")),
        ],
        b"{not json",
    )
    .unwrap();
    assert_eq!(status, 400);
    let parse_error: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(parse_error["error"]["code"], -32700);

    // Пакетный JSON-RPC не поддерживается → 400.
    let (status, response) = http_json(
        port,
        "POST",
        "/mcp",
        &[("Authorization", &format!("Bearer {token}"))],
        Some(&json!([initialize_message()])),
    );
    assert_eq!(status, 400);
    assert_eq!(response["error"]["code"], -32600);

    // GET /mcp не поддерживается Streamable HTTP без SSE-потока → 405.
    let (status, _) = http_raw(port, "GET", "/mcp", &[], b"").unwrap();
    assert_eq!(status, 405);

    // Сброс токена: старый перестаёт работать, новый — работает.
    let (status, payload) = http_json(port, "POST", "/api/settings/mcp/rotate-token", &[], None);
    assert_eq!(status, 200);
    let new_token = payload["token"].as_str().unwrap().to_string();
    assert_ne!(new_token, token);
    let (status, _) = rpc(port, Some(&token), &initialize_message());
    assert_eq!(status, 401);
    let (status, response) = rpc(
        port,
        Some(&new_token),
        &json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}),
    );
    assert_eq!(status, 200);
    assert_eq!(response["result"], json!({}));

    // Настройки переживают перезапуск сервера (та же БД и тот же файл настроек).
    server.stop();
    let port2 = free_port();
    let mut server2 = TestServer::start(&db_path, &settings_path, port2);
    let (status, payload) = http_json(port2, "GET", "/api/settings/mcp", &[], None);
    assert_eq!(status, 200);
    assert_eq!(payload["enabled"], true);
    assert_eq!(payload["allowWrite"], true);
    assert_eq!(payload["token"], new_token.as_str());
    assert_eq!(payload["url"], format!("http://127.0.0.1:{port2}/mcp"));
    let (status, response) = rpc(port2, Some(&new_token), &initialize_message());
    assert_eq!(status, 200);
    assert_eq!(response["result"]["serverInfo"]["name"], "station-scheme-mcp");

    // Выключаем HTTP и запись — /mcp снова 403.
    let (status, payload) = http_json(
        port2,
        "PUT",
        "/api/settings/mcp",
        &[],
        Some(&json!({"enabled": false, "allowWrite": false})),
    );
    assert_eq!(status, 200);
    assert_eq!(payload["enabled"], false);
    assert_eq!(payload["allowWrite"], false);
    assert_eq!(payload["readOnly"], true);
    let (status, _) = rpc(port2, Some(&new_token), &initialize_message());
    assert_eq!(status, 403);
    server2.stop();
}
