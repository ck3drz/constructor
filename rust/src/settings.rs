//! Пользовательские настройки приложения (`station-settings.json` рядом с БД).
//!
//! Хранятся настройки MCP-сервера: включён ли HTTP-транспорт `/mcp`, его
//! Bearer-токен, предпочтительный порт (его учитывает Tauri-оболочка при
//! следующем запуске) и разрешение на инструменты записи (`allowWrite`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};
use uuid::Uuid;

pub const SETTINGS_FILE: &str = "station-settings.json";
pub const DEFAULT_MCP_HTTP_PORT: u16 = 47821;
const MIN_TOKEN_LEN: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpSettings {
    pub http_enabled: bool,
    pub allow_write: bool,
    pub token: String,
    pub http_port: u16,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            http_enabled: false,
            allow_write: false,
            token: new_token(),
            http_port: DEFAULT_MCP_HTTP_PORT,
        }
    }
}

/// Случайный токен: 64 шестнадцатеричных символа (два UUID v4).
pub fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// Путь к файлу настроек: `STATION_SETTINGS`, иначе `station-settings.json`
/// рядом с базой схем.
pub fn path_for_db(db_path: &Path) -> PathBuf {
    if let Ok(path) = std::env::var("STATION_SETTINGS") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    match db_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(SETTINGS_FILE),
        _ => PathBuf::from(SETTINGS_FILE),
    }
}

/// Читает настройки из файла, если он существует (файл не создаётся).
/// Нужно stdio-бинарнику, который не должен менять настройки приложения.
pub fn load_from_file(path: &Path) -> Option<McpSettings> {
    let text = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    McpSettings::from_json(&value)
}

impl McpSettings {
    pub fn to_json(&self) -> Value {
        json!({
            "version": 1,
            "mcp": {
                "httpEnabled": self.http_enabled,
                "allowWrite": self.allow_write,
                "token": self.token,
                "httpPort": self.http_port
            }
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        let mcp = value.get("mcp")?;
        let raw_token = mcp
            .get("token")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let token = if raw_token.len() >= MIN_TOKEN_LEN && raw_token.is_ascii() {
            raw_token.to_string()
        } else {
            new_token()
        };
        let http_port = mcp
            .get("httpPort")
            .and_then(Value::as_u64)
            .filter(|p| (1024..=65535).contains(p))
            .map(|p| p as u16)
            .unwrap_or(DEFAULT_MCP_HTTP_PORT);
        Some(Self {
            http_enabled: mcp
                .get("httpEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            allow_write: mcp
                .get("allowWrite")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            token,
            http_port,
        })
    }
}

/// Потокобезопасное хранилище настроек: состояние в памяти + запись в файл.
pub struct SettingsStore {
    path: PathBuf,
    state: Mutex<McpSettings>,
}

impl SettingsStore {
    /// Открывает настройки: читает файл или создаёт его с новым токеном.
    pub fn open(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();
        let settings = load_from_file(&path).unwrap_or_default();
        let store = Self {
            path,
            state: Mutex::new(settings),
        };
        // Сохраняем сразу: файл с токеном нужен Tauri-оболочке (httpEnabled/httpPort)
        // и HTTP-клиентам, подключённым к /mcp.
        let snapshot = store.snapshot();
        if let Err(e) = store.persist(&snapshot) {
            eprintln!(
                "Не удалось сохранить настройки {}: {e}",
                store.path.display()
            );
        }
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn snapshot(&self) -> McpSettings {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Меняет переданные поля и сохраняет файл одним сбросом.
    pub fn update(
        &self,
        enabled: Option<bool>,
        allow_write: Option<bool>,
    ) -> Result<McpSettings, String> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let mut next = state.clone();
        if let Some(value) = enabled {
            next.http_enabled = value;
        }
        if let Some(value) = allow_write {
            next.allow_write = value;
        }
        self.persist(&next)?;
        *state = next.clone();
        Ok(next)
    }

    pub fn set_http_enabled(&self, enabled: bool) -> Result<McpSettings, String> {
        self.update(Some(enabled), None)
    }

    pub fn set_allow_write(&self, allow_write: bool) -> Result<McpSettings, String> {
        self.update(None, Some(allow_write))
    }

    pub fn rotate_token(&self) -> Result<McpSettings, String> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let mut next = state.clone();
        next.token = new_token();
        self.persist(&next)?;
        *state = next.clone();
        Ok(next)
    }

    fn persist(&self, settings: &McpSettings) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let body = serde_json::to_string_pretty(&settings.to_json()).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, format!("{body}\n")).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
}
