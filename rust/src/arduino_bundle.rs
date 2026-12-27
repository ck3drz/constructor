//! Сборка ZIP-комплекта Arduino: скетч станции + библиотеки.

use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::arduino_gen;
use crate::jsonutil::value_to_string;
use crate::model::normalize_scheme;

const LIBRARIES: &[&str] = &[
    "stationLib",
    "LayoutSigns",
    "Adafruit_PCF8574",
    "Adafruit_BusIO",
];

pub struct Bundle {
    pub bytes: Vec<u8>,
    pub filename: String,
    pub root: String,
    pub files: Vec<String>,
    pub sketch: String,
}

fn libs_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("ARDUINO_LIBS_DIR") {
        return PathBuf::from(dir);
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("railway").join("arduino_libs"));
            candidates.push(dir.join("arduino_libs"));
            candidates.push(dir.join("resources").join("railway").join("arduino_libs"));
            candidates.push(dir.join("..").join("railway").join("arduino_libs"));
        }
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("railway")
            .join("arduino_libs"),
    );
    if let Some(found) = candidates.iter().find(|p| p.exists()) {
        return found.clone();
    }
    candidates.pop().unwrap_or_else(|| PathBuf::from("railway/arduino_libs"))
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    for ch in text.to_lowercase().chars() {
        let mapped: String = match ch {
            'а' => "a".into(), 'б' => "b".into(), 'в' => "v".into(), 'г' => "g".into(),
            'д' => "d".into(), 'е' => "e".into(), 'ё' => "e".into(), 'ж' => "zh".into(),
            'з' => "z".into(), 'и' => "i".into(), 'й' => "y".into(), 'к' => "k".into(),
            'л' => "l".into(), 'м' => "m".into(), 'н' => "n".into(), 'о' => "o".into(),
            'п' => "p".into(), 'р' => "r".into(), 'с' => "s".into(), 'т' => "t".into(),
            'у' => "u".into(), 'ф' => "f".into(), 'х' => "h".into(), 'ц' => "c".into(),
            'ч' => "ch".into(), 'ш' => "sh".into(), 'щ' => "sch".into(), 'ъ' => String::new(),
            'ы' => "y".into(), 'ь' => String::new(), 'э' => "e".into(), 'ю' => "yu".into(),
            'я' => "ya".into(),
            c if c.is_ascii_alphanumeric() || c == '-' || c == '_' => c.to_string(),
            ' ' | '.' | '(' | ')' => "-".into(),
            _ => "-".into(),
        };
        out.push_str(&mapped);
    }
    let mut cleaned = out.trim_matches('-').to_string();
    while cleaned.contains("--") {
        cleaned = cleaned.replace("--", "-");
    }
    let short: String = cleaned.chars().take(48).collect();
    let short = short.trim_matches('-').to_string();
    if short.is_empty() { "station".into() } else { short }
}

fn readme(scheme: &Value, boards: usize) -> String {
    let meta = &scheme["meta"];
    let title = meta["title"].as_str().filter(|s| !s.is_empty()).unwrap_or("Станция");
    let station = meta["station"].as_str().filter(|s| !s.is_empty()).unwrap_or("—");
    let (sketch_part, open_hint) = if boards > 1 {
        (
            format!(
                "  station_1/station_1.ino … station_{b}/station_{b}.ino\n                            — отдельный скетч для каждой платы\n  station_N/stationLib.h/.cpp — библиотека рядом со скетчем\n",
                b = boards
            ),
            "  2. Для каждой платы откройте свой station_N/station_N.ino,\n     выберите плату и порт, соберите и прошейте.\n  3. Подключайте программатор к каждой плате по очереди: у каждой\n     платы своя таблица arrs[] и свой EEPROM.\n".to_string(),
        )
    } else {
        (
            "  station/station.ino       — сгенерированный скетч станции (открыть в Arduino IDE)\n  station/stationLib.h/.cpp — библиотека управления стрелками (уже рядом со скетчем)\n".to_string(),
            "  2. Откройте station/station.ino в Arduino IDE.\n  3. При необходимости подключите board и порт, соберите и прошейте.\n".to_string(),
        )
    };
    format!(
        "Arduino-проект станции\n======================\n\nСхема: {title}\nСтанция: {station}\n\nСОСТАВ АРХИВА\n{sketch_part}  libraries/                — библиотеки для установки в Arduino IDE:\n      stationLib, LayoutSigns, Adafruit_PCF8574, Adafruit_BusIO\n\nУСТАНОВКА БИБЛИОТЕК\n  1. Скопируйте папки из libraries/ в папку libraries Arduino IDE\n     (например: Документы\\Arduino\\libraries\\) или установите их через\n     Sketch -> Include Library -> Add .ZIP Library (по очереди каждую).\n{open_hint}\nПЕРВАЯ ПРОШИВКА\n  Перед первой прошивкой задайте в скетче KEY = INIT_KEY (350), чтобы\n  записать параметры стрелок arrs[] в EEPROM, затем верните KEY = 340.\n  Углы сервоприводов и пины можно изменить в свойствах стрелок схемы\n  либо прямо в скетче.\n\nПРИМЕЧАНИЕ\n  Скетч собран под stationLib.h/.cpp из ArduinoStationBase\n  (методы begin(), updateAngles(), stop()). Для светофоров используется\n  LayoutSigns (Svetofor); при наличии PCF8574 подключаются Adafruit_PCF8574\n  и Adafruit_BusIO. Библиотека Wire входит в состав Arduino IDE.\n"
    )
}

pub fn build_bundle(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
) -> Result<Bundle, String> {
    build_bundle_opts(scheme, sw_mode, sw_pin, signal_mode, "uno", "auto", 1)
}

pub fn build_bundle_opts(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
    board: &str,
    servo_mode: &str,
    boards: usize,
) -> Result<Bundle, String> {
    let normalized = normalize_scheme(scheme);
    if boards > 1 && boards > arduino_gen::MAX_BOARDS {
        return Err(format!(
            "Число плат должно быть от 1 до {}",
            arduino_gen::MAX_BOARDS
        ));
    }
    let (sketch, board_plans): (String, Vec<Value>) = if boards > 1 {
        let generated = arduino_gen::generate_opts(
            &normalized,
            sw_mode,
            sw_pin,
            signal_mode,
            board,
            servo_mode,
            boards,
        )?;
        let code = generated
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let plans = generated
            .get("boardPlans")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        (code, plans)
    } else {
        let code = arduino_gen::build_sketch_opts(
            &normalized,
            sw_mode,
            sw_pin,
            signal_mode,
            board,
            servo_mode,
            None,
        )?;
        (
            code.clone(),
            vec![serde_json::json!({"board": 1, "code": code})],
        )
    };
    let title = normalized["meta"]["title"].as_str().filter(|s| !s.is_empty()).unwrap_or("station");
    let slug = slug(&value_to_string(&Value::String(title.to_string())));
    let root = format!("{slug}-arduino");
    let base = libs_dir();
    let mut files = Vec::new();
    let mut cursor = Cursor::new(Vec::new());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let readme_text = readme(&normalized, boards);
        let readme_name = format!("{root}/README.txt");
        zip.start_file(&readme_name, options).map_err(|e| e.to_string())?;
        zip.write_all(readme_text.as_bytes()).map_err(|e| e.to_string())?;
        files.push(readme_name);
        for bp in &board_plans {
            let num = bp.get("board").and_then(Value::as_i64).unwrap_or(1);
            let folder = if boards <= 1 {
                "station".to_string()
            } else {
                format!("station_{}", num)
            };
            let ino = if boards <= 1 {
                "station.ino".to_string()
            } else {
                format!("station_{}.ino", num)
            };
            let code = bp.get("code").and_then(Value::as_str).unwrap_or("");
            let ino_name = format!("{root}/{folder}/{ino}");
            zip.start_file(&ino_name, options).map_err(|e| e.to_string())?;
            zip.write_all(code.as_bytes()).map_err(|e| e.to_string())?;
            files.push(ino_name);
            for fname in ["stationLib.h", "stationLib.cpp"] {
                let src = base.join("stationLib").join(fname);
                if !src.exists() {
                    return Err(format!(
                        "В railway/arduino_libs/stationLib отсутствует {fname}"
                    ));
                }
                let data = fs::read(&src).map_err(|e| e.to_string())?;
                let name = format!("{root}/{folder}/{fname}");
                zip.start_file(&name, options).map_err(|e| e.to_string())?;
                zip.write_all(&data).map_err(|e| e.to_string())?;
                files.push(name);
            }
        }
        for lib in LIBRARIES {
            let lib_dir = base.join(lib);
            if !lib_dir.exists() {
                return Err(format!("В railway/arduino_libs отсутствует библиотека {lib}"));
            }
            let mut entries: Vec<_> = fs::read_dir(&lib_dir)
                .map_err(|e| e.to_string())?
                .filter_map(Result::ok)
                .filter(|e| e.path().is_file())
                .collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                let fname = entry.file_name().to_string_lossy().to_string();
                let name = format!("{root}/libraries/{lib}/{fname}");
                let data = fs::read(&path).map_err(|e| e.to_string())?;
                zip.start_file(&name, options).map_err(|e| e.to_string())?;
                zip.write_all(&data).map_err(|e| e.to_string())?;
                files.push(name);
            }
        }
        zip.finish().map_err(|e| e.to_string())?;
    }
    Ok(Bundle {
        bytes: cursor.into_inner(),
        filename: format!("{slug}-arduino.zip"),
        root,
        files,
        sketch,
    })
}
