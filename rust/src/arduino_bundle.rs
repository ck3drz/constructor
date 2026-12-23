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

fn readme(scheme: &Value) -> String {
    let meta = &scheme["meta"];
    let title = meta["title"].as_str().filter(|s| !s.is_empty()).unwrap_or("Станция");
    let station = meta["station"].as_str().filter(|s| !s.is_empty()).unwrap_or("—");
    format!(
        "Arduino-проект станции\n======================\n\nСхема: {title}\nСтанция: {station}\n\nСОСТАВ АРХИВА\n  station/station.ino       — сгенерированный скетч станции (открыть в Arduino IDE)\n  station/stationLib.h/.cpp — библиотека управления стрелками (уже рядом со скетчем)\n  libraries/                — библиотеки для установки в Arduino IDE:\n      stationLib, LayoutSigns, Adafruit_PCF8574, Adafruit_BusIO\n\nУСТАНОВКА БИБЛИОТЕК\n  1. Скопируйте папки из libraries/ в папку libraries Arduino IDE\n     (например: Документы\\Arduino\\libraries\\) или установите их через\n     Sketch -> Include Library -> Add .ZIP Library (по очереди каждую).\n  2. Откройте station/station.ino в Arduino IDE.\n  3. При необходимости подключите board и порт, соберите и прошейте.\n\nПЕРВАЯ ПРОШИВКА\n  Перед первой прошивкой задайте в скетче KEY = INIT_KEY (350), чтобы\n  записать параметры стрелок arrs[] в EEPROM, затем верните KEY = 340.\n  Углы сервоприводов и пины можно изменить в свойствах стрелок схемы\n  либо прямо в скетче.\n\nПРИМЕЧАНИЕ\n  Скетч собран под stationLib.h/.cpp из ArduinoStationBase\n  (методы begin(), updateAngles(), stop()). Для светофоров используется\n  LayoutSigns (Svetofor); при наличии PCF8574 подключаются Adafruit_PCF8574\n  и Adafruit_BusIO. Библиотека Wire входит в состав Arduino IDE.\n"
    )
}

pub fn build_bundle(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
) -> Result<Bundle, String> {
    let normalized = normalize_scheme(scheme);
    let sketch = arduino_gen::build_sketch(&normalized, sw_mode, sw_pin, signal_mode)?;
    let title = normalized["meta"]["title"].as_str().filter(|s| !s.is_empty()).unwrap_or("station");
    let slug = slug(&value_to_string(&Value::String(title.to_string())));
    let root = format!("{slug}-arduino");
    let base = libs_dir();
    let mut files = Vec::new();
    let mut cursor = Cursor::new(Vec::new());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let mut add_text = |name: &str, data: &str| -> Result<(), String> {
            zip.start_file(name.to_string(), options).map_err(|e| e.to_string())?;
            zip.write_all(data.as_bytes()).map_err(|e| e.to_string())?;
            files.push(name.to_string());
            Ok(())
        };
        add_text(&format!("{root}/README.txt"), &readme(&normalized))?;
        add_text(&format!("{root}/station/station.ino"), &sketch)?;
        for fname in ["stationLib.h", "stationLib.cpp"] {
            let src = base.join("stationLib").join(fname);
            if !src.exists() {
                return Err(format!("В railway/arduino_libs/stationLib отсутствует {fname}"));
            }
            let data = fs::read(&src).map_err(|e| e.to_string())?;
            let name = format!("{root}/station/{fname}");
            zip.start_file(&name, options).map_err(|e| e.to_string())?;
            zip.write_all(&data).map_err(|e| e.to_string())?;
            files.push(name);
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
