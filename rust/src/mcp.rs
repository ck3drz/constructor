//! MCP-сервер (Model Context Protocol) для проверки путевых схем.
//!
//! Реализует JSON-RPC 2.0 (по одному сообщению в строке, транспорт stdio) и
//! тонкую обёртку над готовыми функциями проверки: `reports`, `routes`,
//! `catalog`, `db`. Инструменты только читают данные и не изменяют схему;
//! схема берётся из БД по `schemeId` либо передаётся inline в параметре
//! `scheme` (например, для несохранённых правок из редактора).

use std::io::{self, BufRead, Write};

use serde_json::{json, Map, Value};

use crate::{arduino_gen, catalog, db, model, reports, routes, simuledu_tz};

pub const SERVER_NAME: &str = "station-scheme-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PROTOCOL_VERSION: &str = "2025-06-18";

const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_ISSUE_LIMIT: usize = 100;
const MAX_ISSUE_LIMIT: usize = 500;
const REPORT_PARTS: [&str; 14] = [
    "meta",
    "summary",
    "routeSummary",
    "issues",
    "switches",
    "tracks",
    "signals",
    "routes",
    "sections",
    "dependency",
    "dependencyTable",
    "sectionMatrix",
    "bindings",
    "hostility",
];

#[derive(Debug)]
enum ToolError {
    /// Ошибка протокола/аргументов: возвращается как JSON-RPC error.
    Protocol(String),
    /// Ошибка выполнения инструмента: возвращается как результат с isError=true.
    Tool(String),
}

impl ToolError {
    fn protocol(message: impl Into<String>) -> Self {
        ToolError::Protocol(message.into())
    }

    fn tool(message: impl Into<String>) -> Self {
        ToolError::Tool(message.into())
    }
}

/// Сервер MCP поверх локальной базы схем SQLite.
pub struct McpServer {
    db: db::Db,
    allow_write: bool,
}

impl McpServer {
    /// `allow_write = false` — сервер только читает данные; `true` — доступны
    /// инструменты записи (`create_scheme`, `save_scheme`, `apply_routes`).
    pub fn new(db: db::Db, allow_write: bool) -> Self {
        Self { db, allow_write }
    }

    pub fn allows_write(&self) -> bool {
        self.allow_write
    }

    pub fn is_read_only(&self) -> bool {
        !self.allow_write
    }

    pub fn db(&self) -> &db::Db {
        &self.db
    }

    /// Обрабатывает одну строку транспорта stdio и возвращает строку ответа
    /// (или `None`, если сообщение было уведомлением).
    pub fn handle_line(&self, line: &str) -> Option<String> {
        let message: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(e) => {
                return Some(
                    rpc_error(Value::Null, -32700, format!("Ошибка разбора JSON: {e}")).to_string(),
                );
            }
        };
        self.handle_message(&message).map(|value| value.to_string())
    }

    /// Обрабатывает разобранное JSON-RPC-сообщение.
    pub fn handle_message(&self, message: &Value) -> Option<Value> {
        let id = message.get("id").cloned();
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return id.map(|id| {
                rpc_error(id, -32600, "Некорректный JSON-RPC запрос: отсутствует method")
            });
        };
        let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
        let outcome: Result<Value, (i64, String)> = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tools_list()})),
            "tools/call" => self.call_tool_request(&params),
            "resources/list" => Ok(json!({"resources": self.resources_list()})),
            "resources/templates/list" => Ok(json!({"resourceTemplates": []})),
            "resources/read" => self.read_resource(&params),
            "prompts/list" => Ok(json!({"prompts": self.prompts_list()})),
            "prompts/get" => self.get_prompt(&params),
            "logging/setLevel" => Ok(json!({})),
            other => Err((-32601, format!("Метод не найден: {other}"))),
        };
        // Уведомления (notifications/initialized и т. п.) ответа не требуют.
        let Some(id) = id else {
            return None;
        };
        Some(match outcome {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => rpc_error(id, code, message),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(PROTOCOL_VERSION);
        let version = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            PROTOCOL_VERSION
        };
        let (mode, write_hint) = if self.allow_write {
            (
                "чтение и запись",
                "Доступны инструменты записи: create_scheme, save_scheme, apply_routes. По умолчанию они работают в режиме прогноза (dryRun=true) и ничего не меняют; для сохранения передайте dryRun=false. Перед изменением существующей схемы прочитайте её через ресурс scheme://<id> и по возможности передайте expectedUpdatedAt.",
            )
        } else {
            (
                "только чтение",
                "Все инструменты только читают данные и не изменяют схему.",
            )
        };
        json!({
            "protocolVersion": version,
            "capabilities": {
                "tools": {"listChanged": false},
                "resources": {"subscribe": false, "listChanged": false},
                "prompts": {"listChanged": false}
            },
            "serverInfo": {"name": SERVER_NAME, "version": SERVER_VERSION},
            "instructions": format!(
                "MCP-сервер конструктора путевых схем железнодорожной станции StationScheme (режим: {mode}). \
                 Схема состоит из элементов (пути, стрелки, светофоры), маршрутов (цепочка участков, положения стрелок +/−, враждебность) и вычисляемых участков пути. \
                 Начните с list_schemes, затем вызовите check_scheme для полной проверки схемы и маршрутов. \
                 Для деталей используйте get_route, get_sections, get_report; прогнозы без сохранения — build_routes_preview и build_route_preview. \
                 {write_hint}"
            )
        })
    }

    // ----------------------------------------------------------------------
    // Инструменты: описание
    // ----------------------------------------------------------------------

    fn tools_list(&self) -> Vec<Value> {
        let mut tools = Vec::new();

        tools.push(tool_def(
            "list_schemes",
            "Список схем",
            "Список сохранённых схем станции: id, название, станция, дата изменения, размер. Начните отсюда, чтобы выбрать schemeId для проверки.",
            object_schema(Map::new(), &[]),
        ));

        tools.push(tool_def(
            "get_scheme_overview",
            "Обзор схемы",
            "Краткий обзор схемы: метаданные, сводка по элементам и маршрутам, списки путей, стрелок, светофоров и маршрутов без трасс. Используйте перед детальной проверкой.",
            object_schema(scheme_source_props(), &[]),
        ));

        let mut props = scheme_source_props();
        props.insert(
            "limit".to_string(),
            json!({"type": "integer", "minimum": 1, "maximum": 500, "description": "Сколько замечаний вернуть (по умолчанию 100)."}),
        );
        tools.push(tool_def(
            "check_scheme",
            "Полная проверка схемы",
            "Полная проверка схемы: замечания по элементам (checks схемы), по маршрутам и участкам, пары враждебных маршрутов, сводка и компактный список маршрутов. Главный инструмент для вопроса «проверь маршруты и схему».",
            object_schema(props, &[]),
        ));

        let mut props = scheme_source_props();
        props.insert(
            "limit".to_string(),
            json!({"type": "integer", "minimum": 1, "maximum": 500, "description": "Сколько замечаний вернуть (по умолчанию 100)."}),
        );
        tools.push(tool_def(
            "check_routes",
            "Проверка маршрутов",
            "Проверка только маршрутной части: замечания по маршрутам и участкам, враждебные пары, компактный список маршрутов и сводка.",
            object_schema(props, &[]),
        ));

        let mut props = scheme_source_props();
        props.insert(
            "route".to_string(),
            json!({"type": ["string", "number"], "description": "Номер или id маршрута."}),
        );
        props.insert(
            "includePath".to_string(),
            json!({"type": "boolean", "description": "Вернуть полную трассу path (по умолчанию false)."}),
        );
        tools.push(tool_def(
            "get_route",
            "Детали маршрута",
            "Детали одного маршрута: светофор, путь приёма/отправления, стрелки с положениями (+/−), цепочка участков, враждебные маршруты, длина. Поиск по номеру или id.",
            object_schema(props, &["route"]),
        ));

        let mut props = scheme_source_props();
        props.insert(
            "includeMatrix".to_string(),
            json!({"type": "boolean", "description": "Добавить матрицу «маршрут × участок» (по умолчанию false)."}),
        );
        tools.push(tool_def(
            "get_sections",
            "Участки пути",
            "Участки пути (рельсовые цепи): ведомость, компактный список участков и замечания; опционально матрица «маршрут × участок».",
            object_schema(props, &[]),
        ));

        let mut props = scheme_source_props();
        let mut parts = REPORT_PARTS.to_vec();
        parts.push("all");
        props.insert(
            "parts".to_string(),
            json!({
                "type": "array",
                "items": {"type": "string", "enum": parts},
                "description": "Части отчёта. По умолчанию: summary, routeSummary, issues; «all» — весь отчёт."
            }),
        );
        tools.push(tool_def(
            "get_report",
            "Отчёт по схеме",
            "Ведомости и таблицы схемы: выберите нужные части (switches, tracks, signals, routes, sections, dependency, dependencyTable, sectionMatrix, bindings, hostility и др.) или parts=['all'] для полного отчёта.",
            object_schema(props, &[]),
        ));

        let mut props = Map::new();
        props.insert(
            "type".to_string(),
            json!({"type": "string", "description": "Тип элемента (track, switch, signal, …). Если не указан — весь каталог."}),
        );
        tools.push(tool_def(
            "get_catalog",
            "Каталог элементов",
            "Каталог элементов схемы: типы, свойства, допустимые значения. Полезно, чтобы понять поля элементов и маршрутов.",
            object_schema(props, &[]),
        ));

        let mut props = scheme_source_props();
        props.insert(
            "keepManual".to_string(),
            json!({"type": "boolean", "description": "Сохранять ручные маршруты (по умолчанию true)."}),
        );
        props.insert(
            "limit".to_string(),
            json!({"type": "integer", "minimum": 1, "maximum": 500, "description": "Сколько замечаний вернуть (по умолчанию 100)."}),
        );
        tools.push(tool_def(
            "build_routes_preview",
            "Прогноз сборки маршрутов",
            "Прогноз автоматической сборки маршрутов по геометрии без сохранения: какие маршруты получатся, сводка, замечания и враждебность.",
            object_schema(props, &[]),
        ));

        let mut props = scheme_source_props();
        props.insert(
            "signalId".to_string(),
            json!({"type": "string", "description": "Id светофора, от которого строится маршрут."}),
        );
        props.insert(
            "sections".to_string(),
            json!({"type": "array", "items": {"type": "string"}, "description": "Упорядоченная цепочка ключей участков (id из get_sections)."}),
        );
        props.insert(
            "routeId".to_string(),
            json!({"type": "string", "description": "Необязательный id маршрута в результате."}),
        );
        tools.push(tool_def(
            "build_route_preview",
            "Прогноз маршрута по участкам",
            "Построить один маршрут по цепочке участков и светофору без сохранения: положения стрелок, трасса, конечный светофор.",
            object_schema(props, &["signalId", "sections"]),
        ));

        let mut props = scheme_source_props();
        props.insert(
            "swMode".to_string(),
            json!({"type": "string", "enum": ["toggle", "per-arrow"], "description": "Режим переключателей стрелок (по умолчанию toggle)."}),
        );
        props.insert(
            "signalMode".to_string(),
            json!({"type": "string", "enum": ["auto", "arduino", "pcf", "off"], "description": "Режим светофоров (по умолчанию auto)."}),
        );
        props.insert(
            "swPin".to_string(),
            json!({"type": "integer", "description": "Пин переключателей для режима per-arrow."}),
        );
        props.insert(
            "includeCode".to_string(),
            json!({"type": "boolean", "description": "Вернуть полный код скетча (по умолчанию false)."}),
        );
        tools.push(tool_def(
            "generate_arduino_preview",
            "Прогноз Arduino-скетча",
            "Проверочный прогноз Arduino-скетча станции: предупреждения и план стрелок/светофоров/переключателей; код возвращается только при includeCode=true.",
            object_schema(props, &[]),
        ));

        let mut props = scheme_source_props();
        props.insert(
            "swMode".to_string(),
            json!({"type": "string", "enum": ["toggle", "per-arrow"], "description": "Режим переключателей стрелок (по умолчанию toggle)."}),
        );
        props.insert(
            "format".to_string(),
            json!({"type": "string", "enum": ["summary", "text", "json"], "description": "summary — только counts и warnings (по умолчанию); text — текст ТЗ; json — полный JSON ТЗ."}),
        );
        tools.push(tool_def(
            "get_simuledu_tz",
            "ТЗ для SimulEDU",
            "ТЗ примитивных устройств для SimulEDU: сводка (counts+warnings), текст или JSON. format: summary (по умолчанию), text, json.",
            object_schema(props, &[]),
        ));

        if self.allow_write {
            let mut props = Map::new();
            props.insert(
                "title".to_string(),
                json!({"type": "string", "description": "Название новой схемы (если не передан готовый scheme)."}),
            );
            props.insert(
                "station".to_string(),
                json!({"type": "string", "description": "Название станции."}),
            );
            props.insert(
                "code".to_string(),
                json!({"type": "string", "description": "Код ЕСР станции."}),
            );
            props.insert(
                "scheme".to_string(),
                json!({"type": "object", "description": "Готовая схема JSON (альтернатива title/station/code; если передана — создаётся она)."}),
            );
            props.insert(
                "dryRun".to_string(),
                json!({"type": "boolean", "description": "true (по умолчанию) — только прогноз без сохранения; false — создать схему в БД."}),
            );
            tools.push(write_tool_def(
                "create_scheme",
                "Создать схему",
                "Создать новую схему в БД приложения. По умолчанию dryRun=true: возвращает прогноз (сводку и замечания) без сохранения; чтобы создать схему, передайте dryRun=false. Можно передать готовый JSON scheme или только title/station/code.",
                object_schema(props, &[]),
                false,
                false,
            ));

            let mut props = Map::new();
            props.insert(
                "schemeId".to_string(),
                json!({"type": "string", "description": "Идентификатор схемы из list_schemes."}),
            );
            props.insert(
                "scheme".to_string(),
                json!({"type": "object", "description": "Новый JSON схемы целиком (обычно полученный из ресурса scheme://<id> и изменённый)."}),
            );
            props.insert(
                "dryRun".to_string(),
                json!({"type": "boolean", "description": "true (по умолчанию) — прогноз с diff без сохранения; false — сохранить."}),
            );
            props.insert(
                "expectedUpdatedAt".to_string(),
                json!({"type": "string", "description": "Необязательно: updatedAt, который вы видели при чтении; если схема успела измениться — ошибка."}),
            );
            props.insert(
                "limit".to_string(),
                json!({"type": "integer", "minimum": 1, "maximum": 500, "description": "Сколько замечаний вернуть (по умолчанию 100)."}),
            );
            tools.push(write_tool_def(
                "save_scheme",
                "Сохранить схему",
                "Сохранить изменённый JSON схемы в БД по schemeId. По умолчанию dryRun=true: возвращает diff и замечания без записи; чтобы сохранить, передайте dryRun=false. Для защиты от перезаписи можно указать expectedUpdatedAt.",
                object_schema(props, &["schemeId", "scheme"]),
                true,
                true,
            ));

            let mut props = Map::new();
            props.insert(
                "schemeId".to_string(),
                json!({"type": "string", "description": "Идентификатор схемы из list_schemes."}),
            );
            props.insert(
                "keepManual".to_string(),
                json!({"type": "boolean", "description": "Сохранять ручные маршруты (по умолчанию true)."}),
            );
            props.insert(
                "dryRun".to_string(),
                json!({"type": "boolean", "description": "true (по умолчанию) — прогноз без сохранения; false — пересобрать и сохранить маршруты в схеме."}),
            );
            props.insert(
                "expectedUpdatedAt".to_string(),
                json!({"type": "string", "description": "Необязательно: updatedAt, который вы видели при чтении; если схема успела измениться — ошибка."}),
            );
            props.insert(
                "limit".to_string(),
                json!({"type": "integer", "minimum": 1, "maximum": 500, "description": "Сколько замечаний вернуть (по умолчанию 100)."}),
            );
            tools.push(write_tool_def(
                "apply_routes",
                "Пересобрать и сохранить маршруты",
                "Пересобрать маршруты по геометрии (как «Собрать маршруты» в редакторе) и сохранить их в схеме. По умолчанию dryRun=true — без записи; для сохранения передайте dryRun=false.",
                object_schema(props, &["schemeId"]),
                true,
                true,
            ));
        }

        tools
    }

    // ----------------------------------------------------------------------
    // Инструменты: вызов
    // ----------------------------------------------------------------------

    fn call_tool_request(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if !args.is_object() {
            return Err((-32602, "arguments должен быть объектом".to_string()));
        }
        match self.call_tool(name, &args) {
            Ok(value) => Ok(json!({
                "content": [{"type": "text", "text": pretty(&value)}],
                "isError": false
            })),
            Err(ToolError::Protocol(message)) => Err((-32602, message)),
            Err(ToolError::Tool(message)) => Ok(json!({
                "content": [{"type": "text", "text": message}],
                "isError": true
            })),
        }
    }

    fn call_tool(&self, name: &str, args: &Value) -> Result<Value, ToolError> {
        let is_write_tool = matches!(name, "create_scheme" | "save_scheme" | "apply_routes");
        if is_write_tool && !self.allow_write {
            return Err(ToolError::tool(
                "Запись выключена: включите «Разрешить ИИ изменять схемы» в окне «MCP / ИИ» (или запустите stdio-сервер с флагом --allow-write).",
            ));
        }
        match name {
            "list_schemes" => self.tool_list_schemes(),
            "get_scheme_overview" => self.tool_get_scheme_overview(args),
            "check_scheme" => self.tool_check_scheme(args),
            "check_routes" => self.tool_check_routes(args),
            "get_route" => self.tool_get_route(args),
            "get_sections" => self.tool_get_sections(args),
            "get_report" => self.tool_get_report(args),
            "get_catalog" => self.tool_get_catalog(args),
            "build_routes_preview" => self.tool_build_routes_preview(args),
            "build_route_preview" => self.tool_build_route_preview(args),
            "generate_arduino_preview" => self.tool_generate_arduino_preview(args),
            "get_simuledu_tz" => self.tool_get_simuledu_tz(args),
            "create_scheme" => self.tool_create_scheme(args),
            "save_scheme" => self.tool_save_scheme(args),
            "apply_routes" => self.tool_apply_routes(args),
            other => Err(ToolError::protocol(format!("Неизвестный инструмент: {other}"))),
        }
    }

    fn tool_list_schemes(&self) -> Result<Value, ToolError> {
        let items = self.db.list_schemes().map_err(db_error)?;
        Ok(json!({"count": items.len(), "schemes": items}))
    }

    fn tool_get_scheme_overview(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let elements: Vec<Value> = scheme
            .get("elements")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let tracks: Vec<Value> = elements
            .iter()
            .filter(|e| is_type(e, "track"))
            .map(|e| {
                json!({
                    "id": field(e, "id"),
                    "label": field(e, "label"),
                    "kind": field(e, "kind"),
                    "len": field(e, "len"),
                })
            })
            .collect();
        let switches: Vec<Value> = elements
            .iter()
            .filter(|e| is_type(e, "switch"))
            .map(|e| {
                json!({
                    "id": field(e, "id"),
                    "number": field(e, "number"),
                    "kind": field(e, "kind"),
                    "hand": field(e, "hand"),
                    "branch": field(e, "branch"),
                })
            })
            .collect();
        let signals: Vec<Value> = elements
            .iter()
            .filter(|e| is_type(e, "signal"))
            .map(|e| {
                json!({
                    "id": field(e, "id"),
                    "label": field(e, "label"),
                    "purpose": field(e, "purpose"),
                    "face": field(e, "face"),
                    "kind": field(e, "kind"),
                    "track": field(e, "track"),
                })
            })
            .collect();
        let routes_list = scheme_routes(&scheme);
        let routes_brief: Vec<Value> = routes_list.iter().map(route_brief).collect();
        Ok(json!({
            "schemeId": scheme_id,
            "meta": field(&scheme, "meta"),
            "summary": reports::summary(&scheme),
            "routeSummary": reports::route_summary(&scheme),
            "tracks": tracks,
            "switches": switches,
            "signals": signals,
            "routes": routes_brief,
            "note": "Полная проверка — check_scheme; детали маршрута — get_route; отчёты — get_report."
        }))
    }

    fn tool_check_scheme(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let limit = arg_limit(args);
        let issues = issues_with_scope(&scheme);
        let (shown, truncated) = limited(&issues, limit);
        let counts = counts_json(&issues);
        let (errors, warnings) = level_counts(&issues);
        let hostile = routes::hostility_pairs(&scheme);
        let route_list = scheme_routes(&scheme);
        Ok(json!({
            "schemeId": scheme_id,
            "verdict": verdict_text(errors, warnings),
            "counts": counts,
            "issues": shown,
            "issuesTotal": issues.len(),
            "issuesTruncated": truncated,
            "summary": reports::summary(&scheme),
            "routeSummary": reports::route_summary(&scheme),
            "hostility": {"count": hostile.len(), "pairs": hostile},
            "routes": route_list.iter().map(route_brief).collect::<Vec<_>>(),
            "next": "Детали маршрута — get_route(schemeId, route=номер или id); части отчёта — get_report."
        }))
    }

    fn tool_check_routes(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let limit = arg_limit(args);
        let issues = route_issues_with_scope(&scheme);
        let (shown, truncated) = limited(&issues, limit);
        let counts = counts_json(&issues);
        let (errors, warnings) = level_counts(&issues);
        let hostile = routes::hostility_pairs(&scheme);
        let route_list = scheme_routes(&scheme);
        Ok(json!({
            "schemeId": scheme_id,
            "verdict": verdict_text(errors, warnings),
            "counts": counts,
            "issues": shown,
            "issuesTotal": issues.len(),
            "issuesTruncated": truncated,
            "routeSummary": reports::route_summary(&scheme),
            "hostility": {"count": hostile.len(), "pairs": hostile},
            "routes": route_list.iter().map(route_brief).collect::<Vec<_>>(),
        }))
    }

    fn tool_get_route(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let wanted = match args.get("route") {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            _ => return Err(ToolError::tool("Укажите route — номер или id маршрута.")),
        };
        if wanted.is_empty() {
            return Err(ToolError::tool("Параметр route не должен быть пустым."));
        }
        let include_path = arg_bool(args, "includePath", false);
        let routes_list = scheme_routes(&scheme);
        let Some(route) = routes_list.iter().find(|r| {
            let id = r.get("id").and_then(Value::as_str).unwrap_or("");
            let number = r
                .get("number")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            id == wanted || number == wanted
        }) else {
            let available = if routes_list.is_empty() {
                "маршрутов нет".to_string()
            } else {
                routes_list
                    .iter()
                    .map(|r| {
                        let number = r.get("number").and_then(Value::as_str).unwrap_or("");
                        let id = r.get("id").and_then(Value::as_str).unwrap_or("");
                        format!("№{number} ({id})")
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            return Err(ToolError::tool(format!(
                "Маршрут «{wanted}» не найден. Маршруты схемы: {available}."
            )));
        };

        let hostile_ids: Vec<String> = route
            .get("hostile")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let hostile_routes: Vec<Value> = hostile_ids
            .iter()
            .map(|hid| {
                match routes_list
                    .iter()
                    .find(|r| r.get("id").and_then(Value::as_str) == Some(hid.as_str()))
                {
                    Some(other) => json!({
                        "id": hid,
                        "number": field(other, "number"),
                        "name": field(other, "name"),
                    }),
                    None => json!({"id": hid, "number": Value::Null, "name": Value::Null}),
                }
            })
            .collect();

        let mut detail = route_detail(route, include_path);
        if let Some(obj) = detail.as_object_mut() {
            obj.insert("hostileRoutes".to_string(), Value::Array(hostile_routes));
        }
        Ok(json!({
            "schemeId": scheme_id,
            "route": detail,
            "routeCount": routes_list.len(),
        }))
    }

    fn tool_get_sections(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let sections = routes::build_sections(&scheme);
        let compact: Vec<Value> = sections
            .iter()
            .map(|s| {
                json!({
                    "id": field(s, "id"),
                    "name": field(s, "name"),
                    "track": field(s, "track"),
                    "length": field(s, "length"),
                    "center": field(s, "center"),
                    "switches": field(s, "switches"),
                    "signals": field(s, "signals"),
                    "manual": field(s, "manual"),
                })
            })
            .collect();
        let mut out = Map::new();
        out.insert("schemeId".to_string(), json!(scheme_id));
        out.insert("count".to_string(), json!(sections.len()));
        out.insert("sections".to_string(), Value::Array(compact));
        out.insert(
            "table".to_string(),
            json!(routes::section_table(&scheme)),
        );
        out.insert(
            "issues".to_string(),
            json!(routes::validate_sections(&scheme)),
        );
        if arg_bool(args, "includeMatrix", false) {
            out.insert(
                "matrix".to_string(),
                routes::route_section_matrix(&scheme),
            );
        }
        Ok(Value::Object(out))
    }

    fn tool_get_report(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let report = reports::full_report(&scheme);
        let requested: Vec<String> = match args.get("parts") {
            Some(Value::Array(_)) => arg_string_list(args, "parts"),
            _ => vec![
                "summary".to_string(),
                "routeSummary".to_string(),
                "issues".to_string(),
            ],
        };
        let parts: Vec<String> = if requested.iter().any(|p| p == "all") {
            REPORT_PARTS.iter().map(|s| s.to_string()).collect()
        } else {
            requested
        };
        if parts.is_empty() {
            return Err(ToolError::tool(format!(
                "Не указаны части отчёта. Доступные: {}.",
                REPORT_PARTS.join(", ")
            )));
        }
        let mut out = Map::new();
        for part in &parts {
            if !REPORT_PARTS.contains(&part.as_str()) {
                return Err(ToolError::tool(format!(
                    "Неизвестная часть отчёта «{part}». Доступные: {}.",
                    REPORT_PARTS.join(", ")
                )));
            }
            out.insert(
                part.clone(),
                report.get(part).cloned().unwrap_or(Value::Null),
            );
        }
        Ok(json!({
            "schemeId": scheme_id,
            "parts": Value::Object(out),
            "availableParts": REPORT_PARTS,
        }))
    }

    fn tool_get_catalog(&self, args: &Value) -> Result<Value, ToolError> {
        let cat = catalog::catalog();
        let wanted = arg_str(args, "type");
        if wanted.is_empty() {
            return Ok(cat);
        }
        let types = cat
            .get("types")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let Some(spec) = types
            .iter()
            .find(|t| t.get("type").and_then(Value::as_str) == Some(wanted))
            .cloned()
        else {
            let names: Vec<String> = types
                .iter()
                .filter_map(|t| t.get("type").and_then(Value::as_str).map(str::to_string))
                .collect();
            return Err(ToolError::tool(format!(
                "Тип элемента «{wanted}» не найден. Доступные: {}.",
                names.join(", ")
            )));
        };
        Ok(spec)
    }

    fn tool_build_routes_preview(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let limit = arg_limit(args);
        let keep_manual = arg_bool(args, "keepManual", true);
        let (built, stats) = routes::build_routes(&scheme, keep_manual);
        let mut working = scheme.clone();
        working["routes"] = Value::Array(built);
        let sections = routes::build_sections(&working);
        let recomputed = routes::recompute_hostility(
            working
                .get("routes")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
        );
        working["routes"] = Value::Array(recomputed.clone());
        let issues = route_issues_with_scope(&working);
        let (shown, truncated) = limited(&issues, limit);
        let counts = counts_json(&issues);
        let (errors, warnings) = level_counts(&issues);
        let hostile = routes::hostility_pairs(&working);
        Ok(json!({
            "schemeId": scheme_id,
            "saved": false,
            "keepManual": keep_manual,
            "verdict": verdict_text(errors, warnings),
            "stats": stats,
            "summary": reports::route_summary(&working),
            "routes": recomputed.iter().map(route_brief).collect::<Vec<_>>(),
            "sectionsCount": sections.len(),
            "hostility": {"count": hostile.len(), "pairs": hostile},
            "counts": counts,
            "issues": shown,
            "issuesTotal": issues.len(),
            "issuesTruncated": truncated,
            "note": "Прогноз не сохранён. Чтобы применить, пересоберите маршруты в редакторе."
        }))
    }

    fn tool_build_route_preview(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let signal_id = arg_str(args, "signalId").to_string();
        if signal_id.is_empty() {
            return Err(ToolError::tool(
                "Укажите signalId — id светофора, от которого строится маршрут.",
            ));
        }
        let keys = arg_string_list(args, "sections");
        if keys.is_empty() {
            return Err(ToolError::tool(
                "Укажите sections — упорядоченную цепочку ключей участков (id из get_sections).",
            ));
        }
        let (built, error) = routes::build_route_from_sections(&scheme, &keys, &signal_id);
        if let Some(message) = error {
            return Err(ToolError::tool(message));
        }
        let Some(mut route) = built else {
            return Err(ToolError::tool(
                "Не удалось построить маршрут по указанным участкам.",
            ));
        };
        let route_id = arg_str(args, "routeId");
        if !route_id.is_empty() {
            route["id"] = Value::String(route_id.to_string());
        }
        Ok(json!({
            "schemeId": scheme_id,
            "saved": false,
            "route": route_detail(&route, true),
            "note": "Маршрут построен в памяти и не сохранён."
        }))
    }

    fn tool_generate_arduino_preview(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let sw_mode = non_empty_or(arg_str(args, "swMode"), "toggle");
        let signal_mode = non_empty_or(arg_str(args, "signalMode"), "auto");
        let board = non_empty_or(arg_str(args, "board"), "auto");
        let servo_mode = non_empty_or(arg_str(args, "servoMode"), "auto");
        let boards = args
            .get("boards")
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
            })
            .map(|v| v as usize)
            .unwrap_or(1);
        let sw_pin = args.get("swPin").and_then(Value::as_i64).map(|v| v as i32);
        let include_code = arg_bool(args, "includeCode", false);
        let result = arduino_gen::generate_opts(
            &scheme,
            &sw_mode,
            sw_pin,
            &signal_mode,
            &board,
            &servo_mode,
            boards,
        )
        .map_err(ToolError::Tool)?;
        let code = result.get("code").and_then(Value::as_str).unwrap_or("");
        let mut out = Map::new();
        out.insert("schemeId".to_string(), json!(scheme_id));
        out.insert("swMode".to_string(), field(&result, "swMode"));
        out.insert("swPin".to_string(), field(&result, "swPin"));
        out.insert("signalMode".to_string(), field(&result, "signalMode"));
        out.insert("board".to_string(), field(&result, "board"));
        out.insert("servoMode".to_string(), field(&result, "servoMode"));
        out.insert("boards".to_string(), field(&result, "boards"));
        out.insert("filename".to_string(), field(&result, "filename"));
        out.insert("arrows".to_string(), field(&result, "arrows"));
        out.insert("toggles".to_string(), field(&result, "toggles"));
        out.insert("signals".to_string(), field(&result, "signals"));
        out.insert("pcfModules".to_string(), field(&result, "pcfModules"));
        out.insert("pcaModules".to_string(), field(&result, "pcaModules"));
        if let Some(plans) = result.get("boardPlans") {
            out.insert("boardPlans".to_string(), plans.clone());
        }
        out.insert("warnings".to_string(), field(&result, "warnings"));
        out.insert("codeLength".to_string(), json!(code.chars().count()));
        if include_code {
            out.insert("code".to_string(), Value::String(code.to_string()));
        }
        out.insert(
            "note".to_string(),
            json!("Скетч не сохранён на диск; для скачивания используйте приложение."),
        );
        Ok(Value::Object(out))
    }

    fn tool_get_simuledu_tz(&self, args: &Value) -> Result<Value, ToolError> {
        let (scheme_id, scheme) = self.resolve_scheme(args)?;
        let sw_mode = non_empty_or(arg_str(args, "swMode"), "toggle");
        let format = non_empty_or(arg_str(args, "format"), "summary");
        let result = simuledu_tz::generate(&scheme, &sw_mode).map_err(ToolError::Tool)?;
        let mut out = Map::new();
        out.insert("schemeId".to_string(), json!(scheme_id));
        out.insert("swMode".to_string(), json!(sw_mode));
        out.insert("filename".to_string(), field(&result, "filename"));
        out.insert("counts".to_string(), field(&result, "counts"));
        out.insert("warnings".to_string(), field(&result, "warnings"));
        match format.as_str() {
            "summary" => {}
            "text" => {
                out.insert("text".to_string(), field(&result, "text"));
            }
            "json" => {
                out.insert("tz".to_string(), field(&result, "tz"));
            }
            other => {
                return Err(ToolError::tool(format!(
                    "Неизвестный format «{other}». Доступные: summary, text, json."
                )));
            }
        }
        Ok(Value::Object(out))
    }

    // ----------------------------------------------------------------------
    // Инструменты записи (доступны при allow_write)
    // ----------------------------------------------------------------------

    fn tool_create_scheme(&self, args: &Value) -> Result<Value, ToolError> {
        let dry_run = arg_bool(args, "dryRun", true);
        let limit = arg_limit(args);
        let mut scheme = match args.get("scheme").filter(|v| v.is_object()) {
            Some(raw) => model::normalize_scheme(raw),
            None => model::blank_scheme(None),
        };
        if let Some(meta) = scheme.get_mut("meta").and_then(Value::as_object_mut) {
            for (key, arg_key) in [("title", "title"), ("station", "station"), ("code", "code")] {
                let value = arg_str(args, arg_key);
                if !value.is_empty() {
                    meta.insert(key.to_string(), Value::String(value.to_string()));
                }
            }
        }
        let issues = issues_with_scope(&scheme);
        let (shown, truncated) = limited(&issues, limit);
        let counts = counts_json(&issues);
        let (errors, warnings) = level_counts(&issues);
        let brief = scheme_stats_brief(&scheme);
        let mut out = json!({
            "dryRun": dry_run,
            "saved": false,
            "verdict": verdict_text(errors, warnings),
            "counts": counts,
            "summary": brief,
            "issues": shown,
            "issuesTotal": issues.len(),
            "issuesTruncated": truncated,
        });
        if dry_run {
            if let Some(obj) = out.as_object_mut() {
                obj.insert(
                    "next".to_string(),
                    Value::String("Повторите вызов с dryRun=false, чтобы создать схему.".to_string()),
                );
            }
            return Ok(out);
        }
        let record = self.db.create_scheme(Some(&scheme)).map_err(db_error)?;
        if let Some(obj) = out.as_object_mut() {
            obj.insert("saved".to_string(), Value::Bool(true));
            obj.insert("schemeId".to_string(), field(&record, "id"));
            obj.insert("updatedAt".to_string(), field(&record, "updated_at"));
        }
        Ok(out)
    }

    fn tool_save_scheme(&self, args: &Value) -> Result<Value, ToolError> {
        let dry_run = arg_bool(args, "dryRun", true);
        let limit = arg_limit(args);
        let scheme_id = arg_str(args, "schemeId").to_string();
        if scheme_id.is_empty() {
            return Err(ToolError::tool(
                "Укажите schemeId — id схемы из list_schemes.",
            ));
        }
        let Some(raw_scheme) = args.get("scheme").filter(|v| v.is_object()) else {
            return Err(ToolError::tool(
                "Укажите scheme — объект схемы целиком (например, из ресурса scheme://<id>).",
            ));
        };
        let Some(record) = self.db.get_scheme(&scheme_id).map_err(db_error)? else {
            return Err(ToolError::tool(format!(
                "Схема «{scheme_id}» не найдена. Доступные схемы: {}.",
                self.available_schemes()
            )));
        };
        check_expected_updated_at(args, &record)?;
        let before_scheme = record
            .get("scheme")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let before = scheme_stats_brief(&model::normalize_scheme(&before_scheme));
        let proposed = model::normalize_scheme(raw_scheme);
        let after = scheme_stats_brief(&proposed);
        let issues = issues_with_scope(&proposed);
        let (shown, truncated) = limited(&issues, limit);
        let counts = counts_json(&issues);
        let (errors, warnings) = level_counts(&issues);
        let diff = json!({
            "title": {"before": field(&before, "title"), "after": field(&after, "title")},
            "elements": {"before": field(&before, "elements"), "after": field(&after, "elements")},
            "tracks": {"before": field(&before, "tracks"), "after": field(&after, "tracks")},
            "switches": {"before": field(&before, "switches"), "after": field(&after, "switches")},
            "signals": {"before": field(&before, "signals"), "after": field(&after, "signals")},
            "routes": {"before": field(&before, "routes"), "after": field(&after, "routes")},
        });
        let mut out = json!({
            "dryRun": dry_run,
            "saved": false,
            "schemeId": scheme_id,
            "before": before,
            "after": after,
            "diff": diff,
            "verdict": verdict_text(errors, warnings),
            "counts": counts,
            "issues": shown,
            "issuesTotal": issues.len(),
            "issuesTruncated": truncated,
        });
        if dry_run {
            if let Some(obj) = out.as_object_mut() {
                obj.insert("updatedAt".to_string(), field(&record, "updated_at"));
                obj.insert(
                    "next".to_string(),
                    Value::String("Повторите вызов с dryRun=false, чтобы сохранить схему.".to_string()),
                );
            }
            return Ok(out);
        }
        let Some(updated) = self
            .db
            .update_scheme(&scheme_id, &proposed)
            .map_err(db_error)?
        else {
            return Err(ToolError::tool(format!(
                "Схема «{scheme_id}» не найдена при сохранении."
            )));
        };
        if let Some(obj) = out.as_object_mut() {
            obj.insert("saved".to_string(), Value::Bool(true));
            obj.insert("updatedAt".to_string(), field(&updated, "updated_at"));
        }
        Ok(out)
    }

    fn tool_apply_routes(&self, args: &Value) -> Result<Value, ToolError> {
        let dry_run = arg_bool(args, "dryRun", true);
        let limit = arg_limit(args);
        let keep_manual = arg_bool(args, "keepManual", true);
        let scheme_id = arg_str(args, "schemeId").to_string();
        if scheme_id.is_empty() {
            return Err(ToolError::tool(
                "Укажите schemeId — id схемы из list_schemes.",
            ));
        }
        let Some(record) = self.db.get_scheme(&scheme_id).map_err(db_error)? else {
            return Err(ToolError::tool(format!(
                "Схема «{scheme_id}» не найдена. Доступные схемы: {}.",
                self.available_schemes()
            )));
        };
        check_expected_updated_at(args, &record)?;
        let mut scheme = record
            .get("scheme")
            .cloned()
            .map(|value| model::normalize_scheme(&value))
            .unwrap_or_else(|| model::normalize_scheme(&json!({})));
        let before_routes = scheme_routes(&scheme).len();
        let (built, stats) = routes::build_routes(&scheme, keep_manual);
        scheme["routes"] = Value::Array(built);
        let recomputed = routes::recompute_hostility(
            scheme["routes"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[]),
        );
        scheme["routes"] = Value::Array(recomputed.clone());
        let sections = routes::build_sections(&scheme);
        let issues = route_issues_with_scope(&scheme);
        let (shown, truncated) = limited(&issues, limit);
        let counts = counts_json(&issues);
        let (errors, warnings) = level_counts(&issues);
        let hostile = routes::hostility_pairs(&scheme);
        let summary = reports::route_summary(&scheme);
        let mut out = json!({
            "dryRun": dry_run,
            "saved": false,
            "schemeId": scheme_id,
            "keepManual": keep_manual,
            "stats": stats,
            "beforeRoutes": before_routes,
            "afterRoutes": recomputed.len(),
            "sectionsCount": sections.len(),
            "summary": summary,
            "hostility": {"count": hostile.len(), "pairs": hostile},
            "routes": recomputed.iter().map(route_brief).collect::<Vec<_>>(),
            "verdict": verdict_text(errors, warnings),
            "counts": counts,
            "issues": shown,
            "issuesTotal": issues.len(),
            "issuesTruncated": truncated,
        });
        if dry_run {
            if let Some(obj) = out.as_object_mut() {
                obj.insert("updatedAt".to_string(), field(&record, "updated_at"));
                obj.insert(
                    "next".to_string(),
                    Value::String(
                        "Повторите вызов с dryRun=false, чтобы сохранить пересобранные маршруты."
                            .to_string(),
                    ),
                );
            }
            return Ok(out);
        }
        let Some(updated) = self
            .db
            .update_scheme(&scheme_id, &scheme)
            .map_err(db_error)?
        else {
            return Err(ToolError::tool(format!(
                "Схема «{scheme_id}» не найдена при сохранении."
            )));
        };
        if let Some(obj) = out.as_object_mut() {
            obj.insert("saved".to_string(), Value::Bool(true));
            obj.insert("updatedAt".to_string(), field(&updated, "updated_at"));
        }
        Ok(out)
    }

    // ----------------------------------------------------------------------
    // Ресурсы
    // ----------------------------------------------------------------------

    fn resources_list(&self) -> Vec<Value> {
        let mut resources: Vec<Value> = Vec::new();
        if let Ok(items) = self.db.list_schemes() {
            for item in items {
                let id = item.get("id").and_then(Value::as_str).unwrap_or("");
                let title = item.get("title").and_then(Value::as_str).unwrap_or("Схема");
                resources.push(json!({
                    "uri": format!("scheme://{id}"),
                    "name": format!("Схема «{title}»"),
                    "description": "JSON путевой схемы станции (id схемы — в uri).",
                    "mimeType": "application/json"
                }));
                resources.push(json!({
                    "uri": format!("scheme://{id}/report"),
                    "name": format!("Отчёт по схеме «{title}»"),
                    "description": "Полный отчёт: сводка, замечания, ведомости, таблицы зависимости, враждебность.",
                    "mimeType": "application/json"
                }));
            }
        }
        resources.push(json!({
            "uri": "schemes://list",
            "name": "Список схем",
            "description": "Сохранённые схемы станции: id, название, станция, дата изменения, размер.",
            "mimeType": "application/json"
        }));
        resources.push(json!({
            "uri": "catalog://elements",
            "name": "Каталог элементов",
            "description": "Типы элементов путевой схемы, их свойства и допустимые значения.",
            "mimeType": "application/json"
        }));
        resources
    }

    fn read_resource(&self, params: &Value) -> Result<Value, (i64, String)> {
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if uri.is_empty() {
            return Err((-32602, "Не указан uri ресурса".to_string()));
        }
        let value = match uri {
            "schemes://list" => {
                let items = self
                    .db
                    .list_schemes()
                    .map_err(|e| (-32603, format!("Ошибка чтения БД: {e}")))?;
                json!({"count": items.len(), "schemes": items})
            }
            "catalog://elements" => catalog::catalog(),
            _ if uri.starts_with("scheme://") => {
                let rest = uri.trim_start_matches("scheme://");
                let (id, suffix) = match rest.split_once('/') {
                    Some((id, suffix)) => (id, suffix),
                    None => (rest, ""),
                };
                if id.is_empty() {
                    return Err((-32602, "В uri scheme:// не указан id схемы".to_string()));
                }
                let record = self
                    .db
                    .get_scheme(id)
                    .map_err(|e| (-32603, format!("Ошибка чтения БД: {e}")))?;
                let Some(record) = record else {
                    let ids: Vec<String> = self
                        .db
                        .list_schemes()
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|s| s.get("id").and_then(Value::as_str).map(str::to_string))
                        .collect();
                    return Err((
                        -32002,
                        format!(
                            "Ресурс не найден: схема «{id}» отсутствует. Доступные: {}.",
                            ids.join(", ")
                        ),
                    ));
                };
                match suffix {
                    "" => record.get("scheme").cloned().unwrap_or_else(|| json!({})),
                    "report" => {
                        let scheme = record.get("scheme").cloned().unwrap_or_else(|| json!({}));
                        reports::full_report(&scheme)
                    }
                    other => {
                        return Err((
                            -32002,
                            format!("Неизвестный ресурс: {uri} (часть «{other}»)"),
                        ));
                    }
                }
            }
            _ => return Err((-32002, format!("Ресурс не найден: {uri}"))),
        };
        Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "application/json",
                "text": pretty(&value)
            }]
        }))
    }

    // ----------------------------------------------------------------------
    // Промпты
    // ----------------------------------------------------------------------

    fn prompts_list(&self) -> Vec<Value> {
        vec![
            json!({
                "name": "route-check",
                "title": "Проверка маршрутов и схемы",
                "description": "Полная проверка путевой схемы станции: маршруты, участки, светофоры, враждебность.",
                "arguments": [
                    {"name": "schemeId", "description": "Идентификатор схемы из list_schemes", "required": true}
                ]
            }),
            json!({
                "name": "fix-route-issues",
                "title": "Разбор проблем маршрутов",
                "description": "Подробный разбор ошибок и предупреждений по маршрутам и участкам с рекомендациями.",
                "arguments": [
                    {"name": "schemeId", "description": "Идентификатор схемы из list_schemes", "required": true}
                ]
            }),
        ]
    }

    fn get_prompt(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
        let scheme_id = args
            .get("schemeId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        let text = match name {
            "route-check" => {
                if scheme_id.is_empty() {
                    return Err((-32602, "Для route-check нужен schemeId".to_string()));
                }
                format!(
                    "Проверь путевую схему железнодорожной станции со schemeId «{scheme_id}» с помощью инструментов MCP-сервера StationScheme.\n\
                     1. Вызови check_scheme(schemeId=\"{scheme_id}\") — это даст замечания по схеме, маршрутам и участкам, пары враждебных маршрутов и сводку.\n\
                     2. Для проблемных маршрутов при необходимости вызови get_route(schemeId=\"{scheme_id}\", route=номер или id) и, если нужно, get_sections.\n\
                     3. Сформируй отчёт на русском: (а) ошибки, которые нужно исправить, — с указанием объекта и что сделать; (б) предупреждения; (в) враждебные маршруты; (г) общая оценка готовности схемы.\n\
                     Правила: опирайся только на данные инструментов, не выдумывай id, номера стрелок и светофоров; инструменты не изменяют схему — правки пользователь вносит в редакторе."
                )
            }
            "fix-route-issues" => {
                if scheme_id.is_empty() {
                    return Err((-32602, "Для fix-route-issues нужен schemeId".to_string()));
                }
                format!(
                    "Разбери проблемы маршрутов в схеме «{scheme_id}» по шагам:\n\
                     1. Вызови check_routes(schemeId=\"{scheme_id}\").\n\
                     2. Сгруппируй замечания по маршрутам и участкам; для каждого замечания объясни причину и предложи конкретное исправление в редакторе (номер/светофор/стрелка/участок).\n\
                     3. Если маршруты не собираются или отсутствуют, вызови build_routes_preview(schemeId=\"{scheme_id}\") и опиши, что получится после сборки.\n\
                     4. Перечисли враждебные пары и объясни, почему они не могут быть установлены одновременно.\n\
                     Не изменяй схему и не выдумывай данные; опирайся только на ответы инструментов."
                )
            }
            other => return Err((-32602, format!("Промпт не найден: {other}"))),
        };
        Ok(json!({
            "description": format!("Промпт {name} для схемы {scheme_id}"),
            "messages": [{"role": "user", "content": {"type": "text", "text": text}}]
        }))
    }

    // ----------------------------------------------------------------------
    // Поиск схемы
    // ----------------------------------------------------------------------

    fn resolve_scheme(&self, args: &Value) -> Result<(String, Value), ToolError> {
        if let Some(raw) = args.get("scheme").filter(|v| v.is_object()) {
            let id = args
                .get("schemeId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("(inline)")
                .to_string();
            return Ok((id, model::normalize_scheme(raw)));
        }
        let Some(id) = args
            .get("schemeId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Err(ToolError::tool(format!(
                "Не указан источник схемы: передайте schemeId или объект scheme. Доступные схемы: {}.",
                self.available_schemes()
            )));
        };
        match self.db.get_scheme(id).map_err(db_error)? {
            Some(record) => {
                let scheme = record.get("scheme").cloned().unwrap_or_else(|| json!({}));
                Ok((id.to_string(), model::normalize_scheme(&scheme)))
            }
            None => Err(ToolError::tool(format!(
                "Схема «{id}» не найдена. Доступные схемы: {}.",
                self.available_schemes()
            ))),
        }
    }

    fn available_schemes(&self) -> String {
        match self.db.list_schemes() {
            Ok(items) if items.is_empty() => "схем нет".to_string(),
            Ok(items) => items
                .iter()
                .map(|s| {
                    let id = s.get("id").and_then(Value::as_str).unwrap_or("");
                    let title = s.get("title").and_then(Value::as_str).unwrap_or("");
                    format!("\"{id}\" — {title}")
                })
                .collect::<Vec<_>>()
                .join("; "),
            Err(e) => format!("не удалось прочитать список схем: {e}"),
        }
    }
}

/// Обслуживает MCP-сессию поверх stdio: читает строки JSON-RPC из `input`
/// и записывает ответы в `output` (по одному сообщению в строке).
pub fn serve_stdio<R: BufRead, W: Write>(
    server: &McpServer,
    mut input: R,
    mut output: W,
) -> io::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        let read = input.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(response) = server.handle_line(trimmed) {
            output.write_all(response.as_bytes())?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

// --------------------------------------------------------------------------
// Вспомогательные функции
// --------------------------------------------------------------------------

fn db_error(message: String) -> ToolError {
    ToolError::tool(format!(
        "Ошибка чтения базы схем: {message}. Проверьте путь к базе (--db или SCHEME_DB) и что приложение запускалось хотя бы раз."
    ))
}

fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message.into()}
    })
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

fn field(value: &Value, key: &str) -> Value {
    value.get(key).cloned().unwrap_or(Value::Null)
}

fn is_type(element: &Value, type_name: &str) -> bool {
    element.get("type").and_then(Value::as_str) == Some(type_name)
}

fn scheme_routes(scheme: &Value) -> Vec<Value> {
    scheme
        .get("routes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn arg_str<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
}

fn arg_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn arg_limit(args: &Value) -> usize {
    args.get("limit")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(DEFAULT_ISSUE_LIMIT)
        .clamp(1, MAX_ISSUE_LIMIT)
}

fn arg_string_list(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn non_empty_or(value: &str, default: &str) -> String {
    if value.is_empty() {
        default.to_string()
    } else {
        value.to_string()
    }
}

fn tool_def(name: &str, title: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": input_schema,
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn write_tool_def(
    name: &str,
    title: &str,
    description: &str,
    input_schema: Value,
    destructive: bool,
    idempotent: bool,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": input_schema,
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": destructive,
            "idempotentHint": idempotent,
            "openWorldHint": false
        }
    })
}

/// Краткая сводка схемы для diff при сохранении и прогнозах.
fn scheme_stats_brief(scheme: &Value) -> Value {
    let meta = field(scheme, "meta");
    let elements = scheme
        .get("elements")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let count = |type_name: &str| {
        elements
            .iter()
            .filter(|element| is_type(element, type_name))
            .count()
    };
    json!({
        "title": field(&meta, "title"),
        "station": field(&meta, "station"),
        "code": field(&meta, "code"),
        "elements": elements.len(),
        "tracks": count("track"),
        "switches": count("switch"),
        "signals": count("signal"),
        "routes": scheme_routes(scheme).len(),
    })
}

/// Проверяет необязательный `expectedUpdatedAt` перед записью в схему.
fn check_expected_updated_at(args: &Value, record: &Value) -> Result<(), ToolError> {
    let expected = arg_str(args, "expectedUpdatedAt");
    if expected.is_empty() {
        return Ok(());
    }
    let actual = record
        .get("updated_at")
        .and_then(Value::as_str)
        .unwrap_or("");
    if expected != actual {
        return Err(ToolError::tool(format!(
            "Схема изменена: ожидалось updatedAt «{expected}», сейчас «{actual}». Перечитайте схему (ресурс scheme://<id> или get_scheme_overview) и повторите."
        )));
    }
    Ok(())
}

fn object_schema(props: Map<String, Value>, required: &[&str]) -> Value {
    let mut schema = Map::new();
    schema.insert("type".to_string(), json!("object"));
    schema.insert("properties".to_string(), Value::Object(props));
    if !required.is_empty() {
        schema.insert("required".to_string(), json!(required));
    }
    Value::Object(schema)
}

fn scheme_source_props() -> Map<String, Value> {
    let mut props = Map::new();
    props.insert(
        "schemeId".to_string(),
        json!({
            "type": "string",
            "description": "Идентификатор сохранённой схемы (из list_schemes)."
        }),
    );
    props.insert(
        "scheme".to_string(),
        json!({
            "type": "object",
            "description": "Схема целиком в формате JSON (альтернатива schemeId; удобно для несохранённых правок)."
        }),
    );
    props
}

fn limited(issues: &[Value], limit: usize) -> (Vec<Value>, bool) {
    let truncated = issues.len() > limit;
    let list = issues.iter().take(limit).cloned().collect();
    (list, truncated)
}

fn level_counts(issues: &[Value]) -> (usize, usize) {
    let mut errors = 0;
    let mut warnings = 0;
    for issue in issues {
        match issue.get("level").and_then(Value::as_str).unwrap_or("") {
            "error" => errors += 1,
            "warning" => warnings += 1,
            _ => {}
        }
    }
    (errors, warnings)
}

fn counts_json(issues: &[Value]) -> Value {
    let mut errors = 0;
    let mut warnings = 0;
    let mut info = 0;
    for issue in issues {
        match issue.get("level").and_then(Value::as_str).unwrap_or("") {
            "error" => errors += 1,
            "warning" => warnings += 1,
            "info" => info += 1,
            _ => {}
        }
    }
    json!({
        "total": issues.len(),
        "errors": errors,
        "warnings": warnings,
        "info": info
    })
}

fn verdict_text(errors: usize, warnings: usize) -> String {
    match (errors, warnings) {
        (0, 0) => "Ошибок и предупреждений нет.".to_string(),
        (0, w) => format!("Ошибок нет, предупреждений: {w}."),
        (e, 0) => format!("Есть ошибки: {e} — схему или маршруты нужно исправить."),
        (e, w) => format!("Есть ошибки: {e}, предупреждений: {w} — схему или маршруты нужно исправить."),
    }
}

fn tag_scope(issue: Value, scope: &str) -> Value {
    let mut issue = issue;
    if let Some(obj) = issue.as_object_mut() {
        obj.insert("scope".to_string(), Value::String(scope.to_string()));
    }
    issue
}

fn issues_with_scope(scheme: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for issue in reports::validate(scheme) {
        out.push(tag_scope(issue, "scheme"));
    }
    for issue in routes::validate_routes(scheme) {
        out.push(tag_scope(issue, "routes"));
    }
    for issue in routes::validate_sections(scheme) {
        out.push(tag_scope(issue, "sections"));
    }
    out
}

fn route_issues_with_scope(scheme: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for issue in routes::validate_routes(scheme) {
        out.push(tag_scope(issue, "routes"));
    }
    for issue in routes::validate_sections(scheme) {
        out.push(tag_scope(issue, "sections"));
    }
    out
}

fn switch_positions(route: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(items) = route.get("switches").and_then(Value::as_array) {
        for item in items {
            let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            let pos = item.get("pos").and_then(Value::as_str).unwrap_or("");
            let sign = match pos {
                "plus" => "+",
                "minus" => "-",
                other => other,
            };
            out.insert(id, Value::String(sign.to_string()));
        }
    }
    out
}

fn route_brief(route: &Value) -> Value {
    let switch_count = route
        .get("switches")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let section_count = route
        .get("sections")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let hostile_count = route
        .get("hostile")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    json!({
        "id": field(route, "id"),
        "number": field(route, "number"),
        "name": field(route, "name"),
        "kind": field(route, "kind"),
        "type": field(route, "type"),
        "direction": field(route, "direction"),
        "signal": field(route, "signal"),
        "signalLabel": field(route, "signalLabel"),
        "fromTrack": field(route, "fromTrack"),
        "toTrack": field(route, "toTrack"),
        "toSignal": field(route, "toSignal"),
        "switchCount": switch_count,
        "sectionCount": section_count,
        "hostileCount": hostile_count,
        "length": field(route, "length"),
        "auto": field(route, "auto"),
    })
}

fn route_detail(route: &Value, include_path: bool) -> Value {
    let mut out = Map::new();
    for key in [
        "id",
        "number",
        "name",
        "kind",
        "type",
        "direction",
        "signal",
        "signalLabel",
        "aspect",
        "fromTrack",
        "toTrack",
        "toSignal",
        "switches",
        "sections",
        "hostile",
        "note",
        "auto",
        "length",
    ] {
        out.insert(key.to_string(), field(route, key));
    }
    out.insert(
        "switchPositions".to_string(),
        Value::Object(switch_positions(route)),
    );
    let path = route
        .get("path")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    out.insert("pathPoints".to_string(), json!(path.len()));
    if include_path {
        out.insert("path".to_string(), Value::Array(path));
    }
    Value::Object(out)
}
