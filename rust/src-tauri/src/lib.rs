use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use tauri::{WebviewUrl, WebviewWindowBuilder};

fn server_exe() -> PathBuf {
    if let Ok(path) = std::env::var("STATION_SERVER_EXE") {
        return PathBuf::from(path);
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("station-scheme.exe"));
            candidates.push(dir.join("resources").join("station-scheme.exe"));
            candidates.push(dir.join("resources").join("binaries").join("station-scheme.exe"));
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest.join("..").join("target").join("debug").join("station-scheme.exe"));
    candidates.push(manifest.join("..").join("target").join("release").join("station-scheme.exe"));
    candidates.push(std::env::current_dir().unwrap_or_default().join("station-scheme.exe"));
    if let Some(found) = candidates.iter().find(|p| p.exists()) {
        return found.clone();
    }
    candidates.into_iter().next().unwrap_or_else(|| PathBuf::from("station-scheme.exe"))
}

fn default_data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("STATION_DATA_DIR") {
        return PathBuf::from(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.to_path_buf();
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

fn start_server(port: u16) -> Option<Child> {
    let exe = server_exe();
    if !exe.exists() {
        eprintln!("Rust-сервер не найден: {}", exe.display());
        return None;
    }
    let data_dir = default_data_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let db_path = data_dir.join("schemes.db");
    let mut cmd = Command::new(&exe);
    cmd.env("PORT", port.to_string()).env("SCHEME_DB", &db_path);
    let resource_roots = [
        exe.parent().map(|d| d.join("resources")),
        exe.parent().map(|d| d.to_path_buf()),
    ];
    for root in resource_roots.into_iter().flatten() {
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
    cmd.spawn().ok()
}

fn wait_server(port: u16) -> bool {
    for _ in 0..60 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

struct ServerGuard {
    child: Option<Child>,
}

impl ServerGuard {
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let port: u16 = 8080;
    let mut server = ServerGuard {
        child: start_server(port),
    };
    let _ready = wait_server(port);
    let url = format!("http://127.0.0.1:{port}/");
    let data_dir = default_data_dir();
    let webview_dir = webview_data_dir(&data_dir);
    let _ = std::fs::create_dir_all(&webview_dir);
    if std::env::var("WEBVIEW2_USER_DATA_FOLDER").is_err() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &webview_dir);
    }

    let result = tauri::Builder::default()
        .setup(move |app| {
            WebviewWindowBuilder::new(
                app,
                "main",
                WebviewUrl::External(url.parse().expect("URL Rust-сервера")),
            )
            .title("Конструктор путевых схем")
            .inner_size(1400.0, 900.0)
            .data_directory(webview_dir.clone())
            .build()?;
            Ok(())
        })
        .run(tauri::generate_context!());

    server.stop();
    if let Err(e) = result {
        eprintln!("Ошибка запуска Tauri-приложения: {e}");
        std::process::exit(1);
    }
}
