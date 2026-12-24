//! Хранилище схем на SQLite.
//!
//! На Windows используется системная `winsqlite3.dll` через динамическую
//! загрузку, чтобы сборка не требовала компиляции C-кода.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::model::{blank_scheme, normalize_scheme};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS schemes (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL DEFAULT '',
    station     TEXT NOT NULL DEFAULT '',
    code        TEXT NOT NULL DEFAULT '',
    data        TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_schemes_updated ON schemes(updated_at DESC);
"#;

pub type DbResult<T> = Result<T, String>;

mod sqlite {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::Path;
    use std::sync::OnceLock;

    const SQLITE_OK: c_int = 0;
    const SQLITE_ROW: c_int = 100;
    const SQLITE_DONE: c_int = 101;
    const SQLITE_TRANSIENT: isize = -1;

    type OpenFn = unsafe extern "system" fn(*const c_char, *mut *mut c_void) -> c_int;
    type CloseFn = unsafe extern "system" fn(*mut c_void) -> c_int;
    type ErrmsgFn = unsafe extern "system" fn(*mut c_void) -> *const c_char;
    type BusyFn = unsafe extern "system" fn(*mut c_void, c_int) -> c_int;
    type ExecFn = unsafe extern "system" fn(
        *mut c_void,
        *const c_char,
        *mut c_void,
        *mut c_void,
        *mut *mut c_char,
    ) -> c_int;
    type PrepareFn =
        unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
    type StepFn = unsafe extern "system" fn(*mut c_void) -> c_int;
    type FinalizeFn = unsafe extern "system" fn(*mut c_void) -> c_int;
    type BindTextFn = unsafe extern "system" fn(*mut c_void, c_int, *const c_char, c_int, isize) -> c_int;
    type ColumnTextFn = unsafe extern "system" fn(*mut c_void, c_int) -> *const c_char;
    type ColumnBytesFn = unsafe extern "system" fn(*mut c_void, c_int) -> c_int;
    type ChangesFn = unsafe extern "system" fn(*mut c_void) -> c_int;

    #[cfg(windows)]
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    // На Linux и других Unix-системах система предоставляет libsqlite3;
    // линкуемся с ней напрямую (в CI ставится libsqlite3-dev / sqlite-devel).
    #[cfg(not(windows))]
    #[link(name = "sqlite3")]
    extern "system" {
        fn sqlite3_open(filename: *const c_char, db: *mut *mut c_void) -> c_int;
        fn sqlite3_close(db: *mut c_void) -> c_int;
        fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
        fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
        fn sqlite3_exec(
            db: *mut c_void,
            sql: *const c_char,
            callback: *mut c_void,
            arg: *mut c_void,
            errmsg: *mut *mut c_char,
        ) -> c_int;
        fn sqlite3_prepare_v2(
            db: *mut c_void,
            sql: *const c_char,
            n: c_int,
            stmt: *mut *mut c_void,
            tail: *mut *const c_char,
        ) -> c_int;
        fn sqlite3_step(stmt: *mut c_void) -> c_int;
        fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
        fn sqlite3_bind_text(
            stmt: *mut c_void,
            index: c_int,
            text: *const c_char,
            n: c_int,
            destructor: isize,
        ) -> c_int;
        fn sqlite3_column_text(stmt: *mut c_void, col: c_int) -> *const c_char;
        fn sqlite3_column_bytes(stmt: *mut c_void, col: c_int) -> c_int;
        fn sqlite3_changes(db: *mut c_void) -> c_int;
    }

    pub struct Api {
        pub open: OpenFn,
        pub close: CloseFn,
        pub errmsg: ErrmsgFn,
        pub busy_timeout: BusyFn,
        pub exec: ExecFn,
        pub prepare_v2: PrepareFn,
        pub step: StepFn,
        pub finalize: FinalizeFn,
        pub bind_text: BindTextFn,
        pub column_text: ColumnTextFn,
        pub column_bytes: ColumnBytesFn,
        pub changes: ChangesFn,
    }

    unsafe impl Send for Api {}
    unsafe impl Sync for Api {}

    fn load() -> Result<Api, String> {
        #[cfg(not(windows))]
        {
            return Ok(Api {
                open: sqlite3_open,
                close: sqlite3_close,
                errmsg: sqlite3_errmsg,
                busy_timeout: sqlite3_busy_timeout,
                exec: sqlite3_exec,
                prepare_v2: sqlite3_prepare_v2,
                step: sqlite3_step,
                finalize: sqlite3_finalize,
                bind_text: sqlite3_bind_text,
                column_text: sqlite3_column_text,
                column_bytes: sqlite3_column_bytes,
                changes: sqlite3_changes,
            });
        }
        #[cfg(windows)]
        unsafe {
            let dll = CString::new("winsqlite3.dll").unwrap();
            let module = LoadLibraryA(dll.as_ptr());
            if module.is_null() {
                return Err("не удалось загрузить winsqlite3.dll".into());
            }
            macro_rules! sym {
                ($name:literal) => {{
                    let cname = CString::new($name).unwrap();
                    let ptr = GetProcAddress(module, cname.as_ptr());
                    if ptr.is_null() {
                        return Err(format!("в winsqlite3.dll нет символа {}", $name));
                    }
                    std::mem::transmute(ptr)
                }};
            }
            Ok(Api {
                open: sym!("sqlite3_open"),
                close: sym!("sqlite3_close"),
                errmsg: sym!("sqlite3_errmsg"),
                busy_timeout: sym!("sqlite3_busy_timeout"),
                exec: sym!("sqlite3_exec"),
                prepare_v2: sym!("sqlite3_prepare_v2"),
                step: sym!("sqlite3_step"),
                finalize: sym!("sqlite3_finalize"),
                bind_text: sym!("sqlite3_bind_text"),
                column_text: sym!("sqlite3_column_text"),
                column_bytes: sym!("sqlite3_column_bytes"),
                changes: sym!("sqlite3_changes"),
            })
        }
    }

    static API: OnceLock<Result<Api, String>> = OnceLock::new();

    pub fn api() -> Result<&'static Api, String> {
        match API.get_or_init(load) {
            Ok(api) => Ok(api),
            Err(err) => Err(err.clone()),
        }
    }

    pub struct Conn {
        api: &'static Api,
        db: *mut c_void,
    }

    impl Conn {
        pub fn open(path: &Path) -> Result<Self, String> {
            let api = api()?;
            let cpath = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
            let mut db: *mut c_void = std::ptr::null_mut();
            let rc = unsafe { (api.open)(cpath.as_ptr(), &mut db) };
            if rc != SQLITE_OK || db.is_null() {
                let msg = if db.is_null() {
                    format!("sqlite3_open вернул код {rc}")
                } else {
                    let text = unsafe { CStr::from_ptr((api.errmsg)(db)) }
                        .to_string_lossy()
                        .to_string();
                    unsafe { (api.close)(db) };
                    text
                };
                return Err(msg);
            }
            unsafe { (api.busy_timeout)(db, 15_000) };
            Ok(Self { api, db })
        }

        fn last_error(&self) -> String {
            unsafe { CStr::from_ptr((self.api.errmsg)(self.db)) }
                .to_string_lossy()
                .to_string()
        }

        pub fn exec_batch(&self, sql: &str) -> Result<(), String> {
            let c_sql = CString::new(sql).map_err(|e| e.to_string())?;
            let rc = unsafe {
                (self.api.exec)(
                    self.db,
                    c_sql.as_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc != SQLITE_OK {
                return Err(self.last_error());
            }
            Ok(())
        }

        fn prepare(&self, sql: &str, params: &[String]) -> Result<*mut c_void, String> {
            let c_sql = CString::new(sql).map_err(|e| e.to_string())?;
            let mut stmt: *mut c_void = std::ptr::null_mut();
            let rc = unsafe {
                (self.api.prepare_v2)(self.db, c_sql.as_ptr(), -1, &mut stmt, std::ptr::null_mut())
            };
            if rc != SQLITE_OK || stmt.is_null() {
                return Err(self.last_error());
            }
            for (index, value) in params.iter().enumerate() {
                let c_value = CString::new(value.as_bytes()).map_err(|e| e.to_string())?;
                let bind_rc = unsafe {
                    (self.api.bind_text)(
                        stmt,
                        (index + 1) as c_int,
                        c_value.as_ptr(),
                        value.len() as c_int,
                        SQLITE_TRANSIENT,
                    )
                };
                if bind_rc != SQLITE_OK {
                    unsafe { (self.api.finalize)(stmt) };
                    return Err(self.last_error());
                }
            }
            Ok(stmt)
        }

        pub fn execute(&self, sql: &str, params: &[String]) -> Result<usize, String> {
            let stmt = self.prepare(sql, params)?;
            let rc = unsafe { (self.api.step)(stmt) };
            let result = if rc == SQLITE_DONE || rc == SQLITE_ROW {
                Ok(unsafe { (self.api.changes)(self.db) as usize })
            } else {
                Err(self.last_error())
            };
            unsafe { (self.api.finalize)(stmt) };
            result
        }

        pub fn query(&self, sql: &str, params: &[String]) -> Result<Vec<Vec<Option<String>>>, String> {
            let stmt = self.prepare(sql, params)?;
            let mut rows = Vec::new();
            loop {
                let rc = unsafe { (self.api.step)(stmt) };
                if rc == SQLITE_ROW {
                    let mut row = Vec::new();
                    let mut col = 0;
                    loop {
                        let ptr = unsafe { (self.api.column_text)(stmt, col) };
                        if ptr.is_null() {
                            if col > 32 {
                                break;
                            }
                            row.push(None);
                        } else {
                            let len = unsafe { (self.api.column_bytes)(stmt, col) };
                            if len < 0 {
                                row.push(None);
                            } else {
                                let bytes = unsafe {
                                    std::slice::from_raw_parts(ptr as *const u8, len as usize)
                                };
                                row.push(Some(String::from_utf8_lossy(bytes).to_string()));
                            }
                        }
                        col += 1;
                        // sqlite3_column_count отсутствует в выбранном наборе символов;
                        // NULL-значение в конце строки не отличить от отсутствующей колонки,
                        // поэтому этот метод используется только для строк фиксированной ширины.
                        if col >= 64 {
                            break;
                        }
                        // Проверяем следующую колонку: если указатель NULL, а колонок больше нет,
                        // sqlite3_column_bytes вернёт 0 и column_text тоже NULL.
                        let next = unsafe { (self.api.column_text)(stmt, col) };
                        if next.is_null() {
                            // Может быть как NULL-значение, так и конец строки.
                            // В наших запросах NULL в конце нет; завершаем строку.
                            break;
                        }
                    }
                    rows.push(row);
                } else if rc == SQLITE_DONE {
                    break;
                } else {
                    let err = self.last_error();
                    unsafe { (self.api.finalize)(stmt) };
                    return Err(err);
                }
            }
            unsafe { (self.api.finalize)(stmt) };
            Ok(rows)
        }
    }

    impl Drop for Conn {
        fn drop(&mut self) {
            unsafe { (self.api.close)(self.db) };
        }
    }
}

#[derive(Clone, Debug)]
pub struct Db {
    pub path: PathBuf,
}

impl Db {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    fn conn(&self) -> DbResult<sqlite::Conn> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        sqlite::Conn::open(&self.path)
    }

    pub fn init(&self) -> DbResult<()> {
        self.conn()?.exec_batch(SCHEMA)
    }

    pub fn list_schemes(&self) -> DbResult<Vec<Value>> {
        let rows = self.conn()?.query(
            "SELECT id, title, station, code, created_at, updated_at, \
             length(data) AS size FROM schemes ORDER BY updated_at DESC",
            &[],
        )?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let get = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
                json!({
                    "id": get(0),
                    "title": get(1),
                    "station": get(2),
                    "code": get(3),
                    "created_at": get(4),
                    "updated_at": get(5),
                    "size": get(6).parse::<i64>().unwrap_or(0),
                })
            })
            .collect())
    }

    pub fn get_scheme(&self, scheme_id: &str) -> DbResult<Option<Value>> {
        let rows = self.conn()?.query(
            "SELECT id, created_at, updated_at, data FROM schemes WHERE id = ?1",
            &[scheme_id.to_string()],
        )?;
        let Some(row) = rows.into_iter().next() else {
            return Ok(None);
        };
        let get = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
        let data: Value = serde_json::from_str(&get(3)).unwrap_or(Value::Null);
        Ok(Some(json!({
            "id": get(0),
            "created_at": get(1),
            "updated_at": get(2),
            "scheme": normalize_scheme(&data),
        })))
    }

    pub fn create_scheme(&self, scheme: Option<&Value>) -> DbResult<Value> {
        let normalized = match scheme {
            Some(v) if v.is_object() => normalize_scheme(v),
            _ => blank_scheme(None),
        };
        let scheme_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let stamp = now();
        let data = serde_json::to_string(&normalized).map_err(|e| e.to_string())?;
        let title = normalized["meta"]["title"].as_str().unwrap_or("").to_string();
        let station = normalized["meta"]["station"].as_str().unwrap_or("").to_string();
        let code = normalized["meta"]["code"].as_str().unwrap_or("").to_string();
        self.conn()?.execute(
            "INSERT INTO schemes (id, title, station, code, data, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            &[scheme_id.clone(), title, station, code, data, stamp.clone(), stamp],
        )?;
        Ok(self
            .get_scheme(&scheme_id)?
            .expect("созданная схема должна существовать"))
    }

    pub fn update_scheme(&self, scheme_id: &str, scheme: &Value) -> DbResult<Option<Value>> {
        let normalized = normalize_scheme(scheme);
        let stamp = now();
        let data = serde_json::to_string(&normalized).map_err(|e| e.to_string())?;
        let title = normalized["meta"]["title"].as_str().unwrap_or("").to_string();
        let station = normalized["meta"]["station"].as_str().unwrap_or("").to_string();
        let code = normalized["meta"]["code"].as_str().unwrap_or("").to_string();
        let changed = self.conn()?.execute(
            "UPDATE schemes SET title = ?1, station = ?2, code = ?3, data = ?4, \
             updated_at = ?5 WHERE id = ?6",
            &[title, station, code, data, stamp, scheme_id.to_string()],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_scheme(scheme_id)
    }

    pub fn delete_scheme(&self, scheme_id: &str) -> DbResult<bool> {
        let changed = self
            .conn()?
            .execute("DELETE FROM schemes WHERE id = ?1", &[scheme_id.to_string()])?;
        Ok(changed > 0)
    }

    pub fn duplicate_scheme(&self, scheme_id: &str) -> DbResult<Option<Value>> {
        let Some(source) = self.get_scheme(scheme_id)? else {
            return Ok(None);
        };
        let mut scheme = source["scheme"].clone();
        if let Some(meta) = scheme.get_mut("meta").and_then(Value::as_object_mut) {
            let title = meta
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            meta.insert("title".into(), Value::String(format!("{title} (копия)")));
        }
        Ok(Some(self.create_scheme(Some(&scheme))?))
    }

    pub fn count_schemes(&self) -> DbResult<i64> {
        let rows = self
            .conn()?
            .query("SELECT COUNT(*) FROM schemes", &[])?;
        Ok(rows
            .first()
            .and_then(|r| r.first())
            .and_then(|v| v.as_deref())
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0))
    }

    pub fn seed_if_empty(&self) -> DbResult<bool> {
        self.init()?;
        if self.count_schemes()? == 0 {
            let scheme = crate::demo::demo_scheme();
            self.create_scheme(Some(&scheme))?;
            return Ok(true);
        }
        Ok(false)
    }
}

pub fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}
