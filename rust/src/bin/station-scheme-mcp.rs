//! MCP-сервер StationScheme поверх stdio.
//!
//! Запуск:
//!   station-scheme-mcp --db /path/to/schemes.db
//!
//! Переменные окружения: `SCHEME_DB`, `STATION_DATA_DIR`, `STATION_SETTINGS`.
//! Протокол: JSON-RPC 2.0, по одному сообщению в строке (MCP stdio);
//! диагностика выводится в stderr.
//!
//! По умолчанию сервер только читает данные. Режим записи включается флагом
//! `--allow-write` либо настройкой `mcp.allowWrite` в `station-settings.json`
//! рядом с БД (то же самое переключается в окне «MCP / ИИ» приложения).

use std::io;
use std::path::PathBuf;

use station_scheme::{db, mcp, settings};

const USAGE: &str = "\
station-scheme-mcp — MCP-сервер проверки и проектирования путевых схем StationScheme (stdio)

Использование:
  station-scheme-mcp [--db <путь к schemes.db>] [--read-only | --allow-write]
  station-scheme-mcp --help
  station-scheme-mcp --version

Параметры:
  --db <путь>   База схем SQLite. По умолчанию: $SCHEME_DB,
                $STATION_DATA_DIR/schemes.db или schemes.db рядом с программой.
  --allow-write Разрешить инструменты записи (create_scheme, save_scheme, apply_routes).
  --read-only   Только чтение (запретить запись). Если не указан ни один из флагов,
                режим берётся из station-settings.json рядом с БД (mcp.allowWrite),
                по умолчанию — только чтение.
  -h, --help    Показать эту справку.
  -V, --version Показать версию.

Сервер общается с MCP-клиентом по stdin/stdout (JSON-RPC 2.0, одно
сообщение в строке). Диагностика выводится в stderr.
";

struct Cli {
    db_path: PathBuf,
    /// `Some(true)` — `--allow-write`, `Some(false)` — `--read-only`,
    /// `None` — взять из `station-settings.json` рядом с БД.
    write_mode: Option<bool>,
}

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
fn parse_args() -> Result<Option<Cli>, String> {
    let mut db_override: Option<PathBuf> = None;
    let mut allow_write = false;
    let mut read_only = false;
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
            "--read-only" => read_only = true,
            "--allow-write" => allow_write = true,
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
    if allow_write && read_only {
        return Err("Флаги --allow-write и --read-only нельзя указывать одновременно".to_string());
    }
    let write_mode = if allow_write {
        Some(true)
    } else if read_only {
        Some(false)
    } else {
        None
    };
    Ok(Some(Cli {
        db_path: db_override.unwrap_or_else(default_db_path),
        write_mode,
    }))
}

fn main() {
    let cli = match parse_args() {
        Ok(Some(cli)) => cli,
        Ok(None) => return,
        Err(message) => {
            eprintln!("Ошибка: {message}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    if !cli.db_path.exists() {
        eprintln!(
            "База схем не найдена: {}\nЗапустите приложение StationScheme хотя бы раз или укажите путь: station-scheme-mcp --db <путь> (либо переменную SCHEME_DB).",
            cli.db_path.display()
        );
        std::process::exit(2);
    }
    let allow_write = match cli.write_mode {
        Some(value) => value,
        None => settings::load_from_file(&settings::path_for_db(&cli.db_path))
            .map(|loaded| loaded.allow_write)
            .unwrap_or(false),
    };
    let server = mcp::McpServer::new(db::Db::new(&cli.db_path), allow_write);
    eprintln!(
        "{} {}: БД {} ({})",
        mcp::SERVER_NAME,
        mcp::SERVER_VERSION,
        cli.db_path.display(),
        if allow_write {
            "запись разрешена"
        } else {
            "только чтение"
        }
    );
    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(e) = mcp::serve_stdio(&server, stdin.lock(), stdout.lock()) {
        eprintln!("Ошибка ввода-вывода MCP-сервера: {e}");
        std::process::exit(1);
    }
}
