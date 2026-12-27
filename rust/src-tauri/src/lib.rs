use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

#[cfg(windows)]
const SERVER_NAME: &str = "station-scheme.exe";
#[cfg(not(windows))]
const SERVER_NAME: &str = "station-scheme";

#[cfg(windows)]
const MCP_NAME: &str = "station-scheme-mcp.exe";
#[cfg(not(windows))]
const MCP_NAME: &str = "station-scheme-mcp";

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    pub struct JobHandle(HANDLE);

    // The handle is a kernel object and is only used by the owning guard.
    unsafe impl Send for JobHandle {}

    impl Drop for JobHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    pub fn attach(child: &Child) -> Option<JobHandle> {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(job);
                return None;
            }
            let process = child.as_raw_handle() as HANDLE;
            if AssignProcessToJobObject(job, process) == 0 {
                CloseHandle(job);
                return None;
            }
            Some(JobHandle(job))
        }
    }
}

#[cfg(windows)]
use win_job::JobHandle;
#[cfg(not(windows))]
type JobHandle = ();

fn attach_job(_child: &Child) -> Option<JobHandle> {
    #[cfg(windows)]
    {
        win_job::attach(_child)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn server_exe(resource_dir: Option<&Path>) -> PathBuf {
    if let Ok(path) = std::env::var("STATION_SERVER_EXE") {
        return PathBuf::from(path);
    }
    let name = SERVER_NAME;
    let mut candidates = Vec::new();
    if let Some(dir) = resource_dir {
        candidates.push(dir.join(name));
        candidates.push(dir.join("resources").join(name));
        candidates.push(dir.join("resources").join("binaries").join(name));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(name));
            candidates.push(dir.join("resources").join(name));
            candidates.push(dir.join("resources").join("binaries").join(name));
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest.join("..").join("target").join("debug").join(name));
    candidates.push(manifest.join("..").join("target").join("release").join(name));
    candidates.push(std::env::current_dir().unwrap_or_default().join(name));
    if let Some(found) = candidates.iter().find(|p| p.exists()) {
        return found.clone();
    }
    candidates.into_iter().next().unwrap_or_else(|| PathBuf::from(name))
}

/// Бинарник MCP-сервера для конфигурации stdio-клиентов и подсказки в UI.
fn mcp_exe(resource_dir: Option<&Path>) -> Option<PathBuf> {
    if let Ok(path) = std::env::var("STATION_MCP_EXE") {
        let path = PathBuf::from(path);
        if path.exists() {
            return Some(path);
        }
    }
    let name = MCP_NAME;
    let mut candidates = Vec::new();
    if let Some(dir) = resource_dir {
        candidates.push(dir.join(name));
        candidates.push(dir.join("resources").join(name));
        candidates.push(dir.join("resources").join("binaries").join(name));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(name));
            candidates.push(dir.join("resources").join(name));
            candidates.push(dir.join("resources").join("binaries").join(name));
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest.join("..").join("target").join("debug").join(name));
    candidates.push(manifest.join("..").join("target").join("release").join(name));
    candidates.into_iter().find(|p| p.exists())
}

/// Каталог рядом с программой доступен на запись (портативный режим).
/// В AppImage и системных установках (`/usr/bin` и т. п.) он только для чтения.
fn dir_is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".station-write-test-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Каталог данных пользователя для случаев, когда рядом с программой писать
/// нельзя (AppImage, .deb в `/usr/bin`, read-only носитель).
fn user_data_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(|dir| PathBuf::from(dir).join("StationScheme"));
    }
    if cfg!(target_os = "macos") {
        return std::env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(|dir| {
                PathBuf::from(dir)
                    .join("Library")
                    .join("Application Support")
                    .join("StationScheme")
            });
    }
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(dir).join("station-scheme"));
    }
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(|dir| {
            PathBuf::from(dir)
                .join(".local")
                .join("share")
                .join("station-scheme")
        })
}

fn default_data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("STATION_DATA_DIR") {
        let dir = dir.trim();
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir_is_writable(dir) {
                return dir.to_path_buf();
            }
        }
    }
    if let Some(dir) = user_data_dir() {
        if std::fs::create_dir_all(&dir).is_ok() && dir_is_writable(&dir) {
            return dir;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn webview_data_dir(data_dir: &Path) -> PathBuf {
    if let Ok(dir) = std::env::var("STATION_WEBVIEW_DIR") {
        return PathBuf::from(dir);
    }
    data_dir.join("webview2")
}

fn start_server(port: u16, resource_dir: Option<&Path>) -> Option<ServerGuard> {
    let exe = server_exe(resource_dir);
    if !exe.exists() {
        eprintln!("Rust-сервер не найден: {}", exe.display());
        return None;
    }
    let data_dir = default_data_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let db_path = data_dir.join("schemes.db");
    let mut cmd = Command::new(&exe);
    cmd.env("PORT", port.to_string()).env("SCHEME_DB", &db_path);
    if let Some(mcp) = mcp_exe(resource_dir) {
        cmd.env("STATION_MCP_EXE", &mcp);
    }
    let mut resource_roots: Vec<PathBuf> = Vec::new();
    if let Some(dir) = resource_dir {
        resource_roots.push(dir.to_path_buf());
    }
    if let Some(parent) = exe.parent() {
        resource_roots.push(parent.join("resources"));
        resource_roots.push(parent.to_path_buf());
    }
    for root in resource_roots {
        let candidates = [
            ("STATIC_DIR", root.join("static")),
            ("TEMPLATES_DIR", root.join("templates")),
            ("ARDUINO_LIBS_DIR", root.join("railway").join("arduino_libs")),
        ];
        for (key, path) in candidates {
            if path.exists() {
                cmd.env(key, path);
            }
        }
    }
    let child = cmd.spawn().ok()?;
    let job = attach_job(&child);
    Some(ServerGuard {
        child: Some(child),
        job,
    })
}

fn settings_file(data_dir: &Path) -> PathBuf {
    if let Ok(path) = std::env::var("STATION_SETTINGS") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    data_dir.join("station-settings.json")
}

/// Постоянный порт HTTP MCP-сервера, если он включён в настройках приложения.
/// Сервер пишет `station-settings.json` в каталог данных; при следующем запуске
/// Tauri старается занять этот порт, чтобы адрес `/mcp` не менялся.
fn preferred_port(data_dir: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(settings_file(data_dir)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let mcp = value.get("mcp")?;
    if !mcp
        .get("httpEnabled")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    let port = mcp.get("httpPort").and_then(serde_json::Value::as_u64)?;
    if (1024..=65535).contains(&port) {
        Some(port as u16)
    } else {
        None
    }
}

fn port_is_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .ok()
        .and_then(|listener| listener.local_addr().ok())
        .map(|addr| addr.port())
        .unwrap_or(8080)
}

fn server_ready(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let request = format!(
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 256];
    let Ok(n) = stream.read(&mut buf) else {
        return false;
    };
    let response = String::from_utf8_lossy(&buf[..n]);
    matches!(response.lines().next(), Some(line) if line.contains(" 200 "))
}

fn wait_server(port: u16, child: &mut Option<Child>) -> bool {
    for _ in 0..75 {
        if server_ready(port) {
            return true;
        }
        if let Some(proc) = child.as_mut() {
            if matches!(proc.try_wait(), Ok(Some(_))) {
                return false;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

struct ServerGuard {
    child: Option<Child>,
    job: Option<JobHandle>,
}

impl ServerGuard {
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.job.take();
    }
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        self.stop();
    }
}

static NEW_WINDOW_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let data_dir = default_data_dir();
    let port = std::env::var("STATION_PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or_else(|| {
            preferred_port(&data_dir)
                .filter(|port| port_is_free(*port))
                .unwrap_or_else(free_port)
        });
    let webview_dir = webview_data_dir(&data_dir);
    let _ = std::fs::create_dir_all(&webview_dir);
    if std::env::var("WEBVIEW2_USER_DATA_FOLDER").is_err() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &webview_dir);
    }

    let result = tauri::Builder::default()
        .setup(move |app| {
            let resource_dir = app.path().resource_dir().ok();
            let mut server = start_server(port, resource_dir.as_deref());
            let ready = match server.as_mut() {
                Some(guard) => wait_server(port, &mut guard.child),
                None => false,
            };
            if !ready {
                eprintln!("Rust-сервер не ответил на порту {port}");
            }
            if let Some(guard) = server {
                app.manage(std::sync::Mutex::new(guard));
            }
            let url = format!("http://127.0.0.1:{port}/");
            let target = if ready {
                WebviewUrl::External(url.parse().expect("URL Rust-сервера"))
            } else {
                WebviewUrl::App(PathBuf::from("tauri-error.html"))
            };
            let app_handle = app.handle().clone();
            let aux_webview_dir = webview_dir.clone();
            WebviewWindowBuilder::new(app, "main", target)
                .title("Конструктор путевых схем")
                .inner_size(1400.0, 900.0)
                .min_inner_size(1024.0, 700.0)
                .data_directory(webview_dir.clone())
                .on_new_window(move |url, features| {
                    let number = NEW_WINDOW_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
                    let label = format!("aux-{number}");
                    let builder = WebviewWindowBuilder::new(
                        &app_handle,
                        label,
                        WebviewUrl::External(url),
                    )
                    .title("Конструктор путевых схем")
                    .inner_size(1280.0, 860.0)
                    .min_inner_size(640.0, 480.0)
                    .data_directory(aux_webview_dir.clone())
                    .window_features(features)
                    .on_document_title_changed(|window, title| {
                        let _ = window.set_title(&title);
                    });
                    match builder.build() {
                        Ok(window) => tauri::webview::NewWindowResponse::Create { window },
                        Err(e) => {
                            eprintln!("Не удалось открыть новое окно: {e}");
                            tauri::webview::NewWindowResponse::Deny
                        }
                    }
                })
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!());

    if let Err(e) = result {
        eprintln!("Ошибка запуска Tauri-приложения: {e}");
        std::process::exit(1);
    }
}
