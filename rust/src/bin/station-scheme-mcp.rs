//! MCP-сервер StationScheme поверх stdio.
//!
//! Запуск:
//!   station-scheme-mcp --db /path/to/schemes.db
//!
//! Переменные окружения: `SCHEME_DB`, `STATION_DATA_DIR`.
//! Протокол: JSON-RPC 2.0, по одному сообщению в строке (MCP stdio);
//! диагностика выводится в stderr.

use std::io;
use std::path::PathBuf;

use station_scheme::{db, mcp};

const USAGE: &str = "\
station-scheme-mcp — MCP-сервер проверки путевых схем StationScheme (stdio)

Использование:
  station-scheme-mcp [--db <путь к schemes.db>] [--read-only]
  station-scheme-mcp --help
  station-scheme-mcp --version

Параметры:
  --db <путь>   База схем SQLite. По умолчанию: $SCHEME_DB,
                $STATION_DATA_DIR/schemes.db или schemes.db рядом с программой.
  --read-only   Только чтение (режим по умолчанию; запись не поддерживается).
  -h, --help    Показать эту справку.
  -V, --version Показать версию.

Сервер общается с MCP-клиентом по stdin/stdout (JSON-RPC 2.0, одно
сообщение в строке). Диагностика выводится в stderr.
";

fn default_db_path() -> PathBuf {
    if let Ok(path) = std::env::var("SCHEME_DB") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    if let Ok(dir) = std::env::var("STATION_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir).join("schemes.db");
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("schemes.db");
        }
    }
    PathBuf::from("schemes.db")
}

/// Разбирает аргументы командной строки. `Ok(None)` означает, что справка
/// или версия уже выведены и работать не нужно.
fn parse_args() -> Result<Option<PathBuf>, String> {
    let mut db_override: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("{} {}", mcp::SERVER_NAME, mcp::SERVER_VERSION);
                return Ok(None);
            }
            // Сервер пока только читает данные; флаг принимаем для явности.
            "--read-only" => {}
            "--db" => {
                let value = args
                    .next()
                    .ok_or_else(|| "После --db нужен путь к базе".to_string())?;
                if value.trim().is_empty() {
                    return Err("Путь к базе не должен быть пустым".to_string());
                }
                db_override = Some(PathBuf::from(value));
            }
            other if other.starts_with("--db=") => {
                let value = &other["--db=".len()..];
                if value.trim().is_empty() {
                    return Err("Путь к базе не должен быть пустым".to_string());
                }
                db_override = Some(PathBuf::from(value));
            }
            other => return Err(format!("Неизвестный параметр: {other}")),
        }
    }
    Ok(Some(db_override.unwrap_or_else(default_db_path)))
}

fn main() {
    let db_path = match parse_args() {
        Ok(Some(path)) => path,
        Ok(None) => return,
        Err(message) => {
            eprintln!("Ошибка: {message}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    if !db_path.exists() {
        eprintln!(
            "База схем не найдена: {}\nЗапустите приложение StationScheme хотя бы раз или укажите путь: station-scheme-mcp --db <путь> (либо переменную SCHEME_DB).",
            db_path.display()
        );
        std::process::exit(2);
    }
    let server = mcp::McpServer::new(db::Db::new(&db_path), true);
    eprintln!(
        "{} {}: БД {}",
        mcp::SERVER_NAME,
        mcp::SERVER_VERSION,
        db_path.display()
    );
    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(e) = mcp::serve_stdio(&server, stdin.lock(), stdout.lock()) {
        eprintln!("Ошибка ввода-вывода MCP-сервера: {e}");
        std::process::exit(1);
    }
}
