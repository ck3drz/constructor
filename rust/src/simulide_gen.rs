//! Генератор схемы SimulIDE (`.sim1`) станции по JSON путевой схемы.
//!
//! Перенос `railway/simulide_gen.py`. Схема строится по тому же плану
//! `arduino_gen::plan_station`, что и Arduino-скетч, поэтому номера выводов,
//! сервоприводы, переключатели и светодиоды совпадают с прошивкой.
//! Модули PCF8574 эмулируются компонентами SimulIDE `I2CToParallel` на шине
//! I2C A4/A5 (SDA/SCL).

use serde_json::{json, Value};

use crate::arduino_gen::{py_str, py_truthy};
use crate::model::normalize_scheme;

/// Положение подцепи Uno-1 на листе
pub const UNO_POS: (i64, i64) = (-780, -324);

const UNO_LEFT_X: i64 = UNO_POS.0 + 8;
const UNO_RIGHT_X: i64 = UNO_POS.0 + 152;
const UNO_5V_Y: i64 = 96;
const UNO_GND_Y: i64 = 80;

const SERVO_X: i64 = -444;
const SERVO_Y0: i64 = -284;
const SERVO_DY: i64 = 120;
const SERVO_PIN_DX: i64 = -48;
const SERVO_PIN_DY0: i64 = -16;
const SERVO_PIN_DY1: i64 = 0;
const SERVO_PIN_DY2: i64 = 16;

const LED_X0: i64 = -344;
const LED_DX: i64 = 64;
const LED_Y0: i64 = -244;
const LED_DY: i64 = 68;
const LED_PIN_DX: i64 = 16;

const SWITCH_X: i64 = -560;
const SWITCH_Y0: i64 = -10;
const SWITCH_DY: i64 = 80;
const SWITCH_PIN_DY: i64 = 16;

const I2C_X: i64 = 240;
const I2C_DY: i64 = 140;
const I2C_PIN_DX: i64 = 24;
const I2C_OUT_DY0: i64 = -24;
const I2C_OUT_DY: i64 = 8;

const LED_COLORS: [&str; 4] = ["Red", "Yellow", "Green", "White"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Point {
    x: i64,
    y: i64,
}

impl Point {
    fn new(x: i64, y: i64) -> Self {
        Self { x, y }
    }
}

#[derive(Clone)]
struct ServoDevice {
    index: usize,
}

#[derive(Clone)]
struct LedDevice {
    led_index: usize,
    row: usize,
    pin: i64,
    pos: Point,
    pcf: bool,
    module: usize,
}

#[derive(Clone)]
struct I2cDevice {
    index: usize,
}

#[derive(Clone)]
struct SwitchDevice {
    index: usize,
    pin: i64,
}

#[derive(Clone)]
struct Load {
    pin: String,
    xy: Point,
}

fn arr<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn iv(value: &Value, key: &str) -> i64 {
    match value.get(key) {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|v| v as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        Some(Value::Bool(b)) => {
            if *b {
                1
            } else {
                0
            }
        }
        _ => 0,
    }
}

fn sv<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn uno_pin(pin: i64) -> Result<(String, Point), String> {
    let (dx, dy) = match pin {
        0 => (UNO_LEFT_X, 16),
        1 => (UNO_LEFT_X, 24),
        2 => (UNO_LEFT_X, 32),
        3 => (UNO_LEFT_X, 40),
        4 => (UNO_LEFT_X, 48),
        5 => (UNO_LEFT_X, 56),
        6 => (UNO_LEFT_X, 64),
        7 => (UNO_LEFT_X, 72),
        8 => (UNO_LEFT_X, 88),
        9 => (UNO_LEFT_X, 96),
        10 => (UNO_LEFT_X, 104),
        11 => (UNO_LEFT_X, 112),
        12 => (UNO_LEFT_X, 120),
        13 => (UNO_LEFT_X, 128),
        14 => (UNO_RIGHT_X, 56),
        15 => (UNO_RIGHT_X, 48),
        16 => (UNO_RIGHT_X, 40),
        17 => (UNO_RIGHT_X, 32),
        18 => (UNO_RIGHT_X, 24),
        19 => (UNO_RIGHT_X, 16),
        _ => return Err(format!("Пин {} не поддерживается схемой Uno", pin)),
    };
    let name = if pin <= 13 {
        format!("Uno-1-{}", pin)
    } else {
        format!("Uno-1-A{}", pin - 14)
    };
    Ok((name, Point::new(dx, UNO_POS.1 + dy)))
}

fn servo_pos(index: usize) -> Point {
    Point::new(SERVO_X, SERVO_Y0 + index as i64 * SERVO_DY)
}

fn servo_pin(index: usize, pin_name: &str) -> Result<(String, Point), String> {
    let pos = servo_pos(index);
    let dy = match pin_name {
        "in0" => SERVO_PIN_DY0,
        "in1" => SERVO_PIN_DY1,
        "in2" => SERVO_PIN_DY2,
        _ => return Err(format!("Неизвестный вывод сервопривода {}", pin_name)),
    };
    Ok((
        format!("Servo-{}-{}", index + 1, pin_name),
        Point::new(pos.x + SERVO_PIN_DX, pos.y + dy),
    ))
}

fn led_pos(row: usize, col: usize) -> Point {
    Point::new(
        LED_X0 + col as i64 * LED_DX,
        LED_Y0 + row as i64 * LED_DY,
    )
}

fn led_pin(led_index: usize, pos: Point, pin_name: &str) -> (String, Point) {
    let dx = if pin_name == "lPin" {
        -LED_PIN_DX
    } else {
        LED_PIN_DX
    };
    (
        format!("Led-{}-{}", led_index, pin_name),
        Point::new(pos.x + dx, pos.y),
    )
}

fn switch_pos(index: usize) -> Point {
    Point::new(SWITCH_X, SWITCH_Y0 + index as i64 * SWITCH_DY)
}

fn switch_pin(index: usize, pin_name: &str) -> Result<(String, Point), String> {
    let pos = switch_pos(index);
    match pin_name {
        "pinP0" => Ok((
            format!("Switch-{}-pinP0", index + 1),
            Point::new(pos.x, pos.y - SWITCH_PIN_DY),
        )),
        "switch0pinN" => Ok((
            format!("Switch-{}-switch0pinN", index + 1),
            Point::new(pos.x, pos.y + SWITCH_PIN_DY),
        )),
        _ => Err(format!("Неизвестный вывод переключателя {}", pin_name)),
    }
}

fn i2c_pos(index: usize, y0: i64) -> Point {
    Point::new(I2C_X, y0 + index as i64 * I2C_DY)
}

fn i2c_pin(index: usize, pin_name: &str, y0: i64) -> Result<(String, Point), String> {
    let pos = i2c_pos(index, y0);
    let dy = match pin_name {
        "in0" => Some(-24),
        "in1" => Some(-16),
        "in2" => Some(16),
        "in3" => Some(24),
        "in4" => Some(32),
        _ => None,
    };
    if let Some(dy) = dy {
        return Ok((
            format!("I2CToParallel-{}-{}", index + 1, pin_name),
            Point::new(pos.x - I2C_PIN_DX, pos.y + dy),
        ));
    }
    if let Some(rest) = pin_name.strip_prefix("out") {
        if let Ok(bit) = rest.parse::<i64>() {
            if (0..=7).contains(&bit) {
                return Ok((
                    format!("I2CToParallel-{}-out{}", index + 1, bit),
                    Point::new(pos.x + I2C_PIN_DX, pos.y + I2C_OUT_DY0 + bit * I2C_OUT_DY),
                ));
            }
        }
    }
    Err(format!("Неизвестный вывод I2CToParallel {}", pin_name))
}

fn poly(points: &[Point]) -> String {
    points
        .iter()
        .map(|p| format!("{},{}", p.x, p.y))
        .collect::<Vec<_>>()
        .join(",")
}

struct Builder {
    components: Vec<String>,
    nodes: Vec<String>,
    connectors: Vec<String>,
    node_seq: usize,
    conn_seq: usize,
    lane_seq: usize,
    left_approach: usize,
    right_approach: usize,
    rail_channel: usize,
    i2c_channel: usize,
}

impl Builder {
    fn new() -> Self {
        Self {
            components: Vec::new(),
            nodes: Vec::new(),
            connectors: Vec::new(),
            node_seq: 0,
            conn_seq: 0,
            lane_seq: 0,
            left_approach: 0,
            right_approach: 0,
            rail_channel: 0,
            i2c_channel: 0,
        }
    }

    fn add_connector(
        &mut self,
        start_pin: &str,
        start_xy: Point,
        end_pin: &str,
        end_xy: Point,
        points: &[Point],
    ) {
        self.conn_seq += 1;
        let mut pts: Vec<Point> = points.to_vec();
        if pts.first() != Some(&start_xy) {
            pts.insert(0, start_xy);
        }
        if pts.last() != Some(&end_xy) {
            pts.push(end_xy);
        }
        self.connectors.push(format!(
            "<item itemtype=\"Connector\" uid=\"Connector-{}\" startpinid=\"{}\" endpinid=\"{}\" pointList=\"{}\" />",
            self.conn_seq,
            xml_escape(start_pin),
            xml_escape(end_pin),
            poly(&pts)
        ));
    }

    fn add_node(&mut self, pos: Point) -> (String, Point) {
        self.node_seq += 1;
        let node_id = format!("Node-{}", self.node_seq);
        self.nodes.push(format!(
            "<item itemtype=\"Node\" CircId=\"{}\" mainComp=\"false\" Pos=\"{},{}\" />",
            node_id, pos.x, pos.y
        ));
        (node_id, pos)
    }

    fn route_signal(
        &mut self,
        start_pin: &str,
        start_xy: Point,
        end_pin: &str,
        end_xy: Point,
        source_kind: &str,
        source_index: usize,
        row: usize,
    ) {
        let x1 = start_xy.x;
        let y1 = start_xy.y;
        let x2 = end_xy.x;
        let y2 = end_xy.y;
        let exit_x = match source_kind {
            "servo" | "switch" => x1 - 12 - source_index as i64 * 4,
            "led" => x1 + 8 + row as i64 * 3,
            _ => x1,
        };
        let lane_y = -360 - self.lane_seq as i64 * 8;
        self.lane_seq += 1;
        let approach_x = if x2 == UNO_LEFT_X {
            let value = -810 - self.left_approach as i64 * 8;
            self.left_approach += 1;
            value
        } else {
            let value = -612 + self.right_approach as i64 * 6;
            self.right_approach += 1;
            value
        };
        let points = [
            Point::new(x1, y1),
            Point::new(exit_x, y1),
            Point::new(exit_x, lane_y),
            Point::new(approach_x, lane_y),
            Point::new(approach_x, y2),
            Point::new(x2, y2),
        ];
        self.add_connector(start_pin, start_xy, end_pin, end_xy, &points);
    }

    fn route_rail_path(&mut self, start_xy: Point, end_xy: Point) -> Vec<Point> {
        let channel_x = end_xy.x - 16 - (self.rail_channel % 24) as i64 * 4;
        self.rail_channel += 1;
        vec![
            start_xy,
            Point::new(channel_x, start_xy.y),
            Point::new(channel_x, end_xy.y),
            end_xy,
        ]
    }

    fn route_source_to_node(source_xy: Point, node_xy: Point) -> Vec<Point> {
        vec![
            source_xy,
            Point::new(node_xy.x, source_xy.y),
            node_xy,
        ]
    }

    fn route_led_to_i2c(&mut self, start_xy: Point, end_xy: Point) -> Vec<Point> {
        let channel_x = end_xy.x + 12 + (self.i2c_channel % 32) as i64 * 4;
        self.i2c_channel += 1;
        vec![
            start_xy,
            Point::new(channel_x, start_xy.y),
            Point::new(channel_x, end_xy.y),
            end_xy,
        ]
    }

    fn add_rail_net(
        &mut self,
        source_pin: &str,
        source_xy: Point,
        loads: &[Load],
        node_x: i64,
        node_y0: i64,
    ) {
        if loads.is_empty() {
            return;
        }
        if loads.len() == 1 {
            let load = &loads[0];
            let points = self.route_rail_path(source_xy, load.xy);
            self.add_connector(source_pin, source_xy, &load.pin, load.xy, &points);
            return;
        }
        let mut nodes: Vec<(String, Point)> = Vec::new();
        for index in 0..loads.len() - 1 {
            let pos = Point::new(node_x, node_y0 + index as i64 * 24);
            nodes.push(self.add_node(pos));
        }
        let (first_id, first_pos) = nodes[0].clone();
        let points = Self::route_source_to_node(source_xy, first_pos);
        self.add_connector(
            source_pin,
            source_xy,
            &format!("{}-0", first_id),
            first_pos,
            &points,
        );
        for (index, (node_id, node_pos)) in nodes.iter().enumerate() {
            let load = &loads[index];
            let points = self.route_rail_path(*node_pos, load.xy);
            self.add_connector(
                &format!("{}-1", node_id),
                *node_pos,
                &load.pin,
                load.xy,
                &points,
            );
            if index < nodes.len() - 1 {
                let (next_id, next_pos) = nodes[index + 1].clone();
                self.add_connector(
                    &format!("{}-2", node_id),
                    *node_pos,
                    &format!("{}-0", next_id),
                    next_pos,
                    &[*node_pos, next_pos],
                );
            } else {
                let last = &loads[loads.len() - 1];
                let points = self.route_rail_path(*node_pos, last.xy);
                self.add_connector(
                    &format!("{}-2", node_id),
                    *node_pos,
                    &last.pin,
                    last.xy,
                    &points,
                );
            }
        }
    }
}

fn component_xml(itemtype: &str, attrs: &[(&str, String)]) -> String {
    let mut out = format!("<item itemtype=\"{}\"", itemtype);
    for (key, value) in attrs {
        out.push_str(&format!(" {}=\"{}\"", key, xml_escape(value)));
    }
    out.push_str(" />");
    out
}

fn build_plan(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
) -> Result<(Value, Value), String> {
    let normalized = normalize_scheme(scheme);
    let plan = crate::arduino_gen::plan_station_opts(
        &normalized,
        sw_mode,
        sw_pin,
        signal_mode,
        false,
        "uno",
        "arduino",
    )?;
    Ok((normalized, plan))
}

/// Возвращает текст схемы SimulIDE (.sim1) по словарю схемы станции.
pub fn build_sim1(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
) -> Result<String, String> {
    let (_, plan) = build_plan(scheme, sw_mode, sw_pin, signal_mode)?;
    let arrows = arr(&plan, "arrows");
    let signals = arr(&plan, "signals");
    let toggles = arr(&plan, "toggles");
    let pcf_modules = arr(&plan, "pcfModules");

    let mut builder = Builder::new();
    let i2c_y0 = if pcf_modules.is_empty() {
        0
    } else {
        LED_Y0 + signals.len().saturating_sub(1) as i64 * LED_DY + 120
    };

    // --- Uno-1 ---------------------------------------------------------
    builder.components.push(format!(
        "<item itemtype=\"Subcircuit\" CircId=\"Uno-1\" mainComp=\"false\" Show_id=\"true\" Show_Val=\"false\" Pos=\"{},{}\" rotation=\"0\" hflip=\"1\" vflip=\"1\" label=\"Uno-1\" idLabPos=\"0,-20\" labelrot=\"0\" valLabPos=\"-16,20\" valLabRot=\"0\" Logic_Symbol=\"false\">\n<mainCompProps MainCompId=\"mega328-109\" Frequency=\"16 MHz\" Auto_Load=\"false\" saveEepr=\"true\" MainMcu=\"true\" SerialMon=\"-1\" />\n</item>",
        UNO_POS.0, UNO_POS.1
    ));

    // --- Сервоприводы --------------------------------------------------
    let mut servo_devices: Vec<ServoDevice> = Vec::new();
    for (index, _arrow) in arrows.iter().enumerate() {
        let pos = servo_pos(index);
        let servo_id = format!("Servo-{}", index + 1);
        builder.components.push(component_xml(
            "Servo",
            &[
                ("CircId", servo_id.clone()),
                ("mainComp", "false".to_string()),
                ("Show_id", "true".to_string()),
                ("Show_Val", "false".to_string()),
                ("Pos", format!("{},{}", pos.x, pos.y)),
                ("rotation", "0".to_string()),
                ("hflip", "1".to_string()),
                ("vflip", "1".to_string()),
                ("label", servo_id.clone()),
                ("idLabPos", "-16,-40".to_string()),
                ("labelrot", "0".to_string()),
                ("valLabPos", "-16,20".to_string()),
                ("valLabRot", "0".to_string()),
                ("Speed", "0.2 _s/60º".to_string()),
                ("MinPulse", "1000 _µs".to_string()),
                ("MaxPulse", "2000 _µs".to_string()),
                ("Input_High_V", "2.5 V".to_string()),
                ("Input_Low_V", "2.5 V".to_string()),
                ("Input_Imped", "1000 MΩ".to_string()),
            ],
        ));
        servo_devices.push(ServoDevice { index });
    }

    // --- Светодиоды светофоров ----------------------------------------
    let mut led_devices: Vec<LedDevice> = Vec::new();
    let mut led_index = 0usize;
    for (row, signal) in signals.iter().enumerate() {
        for (col, lamp) in arr(signal, "lamps").iter().enumerate() {
            let mode = sv(lamp, "mode");
            if mode != "arduino" && mode != "pcf" {
                return Err(format!(
                    "Светофор {}: неизвестный режим вывода огня {}",
                    sv(signal, "label"),
                    mode
                ));
            }
            led_index += 1;
            let pos = led_pos(row, col);
            let led_id = format!("Led-{}", led_index);
            let lamp_num = iv(lamp, "lamp");
            let color_index = lamp_num.clamp(0, LED_COLORS.len() as i64 - 1) as usize;
            let color = LED_COLORS[color_index];
            builder.components.push(component_xml(
                "Led",
                &[
                    ("CircId", led_id.clone()),
                    ("mainComp", "false".to_string()),
                    ("Show_id", "false".to_string()),
                    ("Show_Val", "false".to_string()),
                    ("Pos", format!("{},{}", pos.x, pos.y)),
                    ("rotation", "0".to_string()),
                    ("hflip", "1".to_string()),
                    ("vflip", "1".to_string()),
                    ("label", led_id.clone()),
                    ("idLabPos", "-16,-24".to_string()),
                    ("labelrot", "0".to_string()),
                    ("valLabPos", "-16,20".to_string()),
                    ("valLabRot", "0".to_string()),
                    ("Color", color.to_string()),
                    ("Grounded", "false".to_string()),
                    ("Threshold", "2.4 V".to_string()),
                    ("MaxCurrent", "30 mA".to_string()),
                    ("Resistance", "100 Ω".to_string()),
                ],
            ));
            led_devices.push(LedDevice {
                led_index,
                row,
                pin: iv(lamp, "pin"),
                pos,
                pcf: mode == "pcf",
                module: iv(lamp, "module").max(0) as usize,
            });
        }
    }

    // --- Переключатели -------------------------------------------------
    let mut switch_devices: Vec<SwitchDevice> = Vec::new();
    for (index, toggle) in toggles.iter().enumerate() {
        let pos = switch_pos(index);
        let switch_id = format!("Switch-{}", index + 1);
        let label = if sv(&plan, "swMode") == "toggle" && toggles.len() == 1 {
            "SW_PIN".to_string()
        } else {
            format!("SW_PIN_{}", index + 1)
        };
        builder.components.push(component_xml(
            "Switch",
            &[
                ("CircId", switch_id.clone()),
                ("mainComp", "false".to_string()),
                ("Show_id", "true".to_string()),
                ("Show_Val", "false".to_string()),
                ("Pos", format!("{},{}", pos.x, pos.y)),
                ("rotation", "90".to_string()),
                ("hflip", "1".to_string()),
                ("vflip", "1".to_string()),
                ("label", label),
                ("idLabPos", "-12,-24".to_string()),
                ("labelrot", "0".to_string()),
                ("valLabPos", "-16,20".to_string()),
                ("valLabRot", "0".to_string()),
                ("Norm_Close", "false".to_string()),
                ("DT", "false".to_string()),
                ("Poles", "1".to_string()),
            ],
        ));
        switch_devices.push(SwitchDevice {
            index,
            pin: iv(toggle, "pin"),
        });
    }

    // --- Преобразователи I2CToParallel (эмуляция модулей PCF8574) -------
    let mut i2c_devices: Vec<I2cDevice> = Vec::new();
    for (fallback_index, module) in pcf_modules.iter().enumerate() {
        let index = if module.get("index").is_some() {
            iv(module, "index").max(0) as usize
        } else {
            fallback_index
        };
        let pos = i2c_pos(index, i2c_y0);
        let device_id = format!("I2CToParallel-{}", index + 1);
        let address = if module.get("address").is_some() {
            iv(module, "address")
        } else {
            32 + index as i64
        };
        builder.components.push(component_xml(
            "I2CToParallel",
            &[
                ("CircId", device_id.clone()),
                ("mainComp", "false".to_string()),
                ("Show_id", "true".to_string()),
                ("Show_Val", "false".to_string()),
                ("Pos", format!("{},{}", pos.x, pos.y)),
                ("rotation", "0".to_string()),
                ("hflip", "1".to_string()),
                ("vflip", "1".to_string()),
                ("label", device_id.clone()),
                ("idLabPos", "-16,-24".to_string()),
                ("labelrot", "0".to_string()),
                ("valLabPos", "0,0".to_string()),
                ("valLabRot", "0".to_string()),
                ("Control_Code", address.to_string()),
                ("Frequency", "100 _KHz".to_string()),
            ],
        ));
        i2c_devices.push(I2cDevice { index });
    }

    // --- Сигнальные цепи ----------------------------------------------
    for device in &servo_devices {
        let (pin_id, pin_xy) = servo_pin(device.index, "in2")?;
        let arrow = &arrows[device.index];
        let (uno_id, uno_xy) = uno_pin(iv(arrow, "servoPin"))?;
        builder.route_signal(
            &pin_id,
            pin_xy,
            &uno_id,
            uno_xy,
            "servo",
            device.index,
            0,
        );
    }

    for device in &led_devices {
        let (pin_id, pin_xy) = led_pin(device.led_index, device.pos, "rPin");
        if device.pcf {
            let out_name = format!("out{}", device.pin);
            let (out_id, out_xy) = i2c_pin(device.module, &out_name, i2c_y0)?;
            let points = builder.route_led_to_i2c(pin_xy, out_xy);
            builder.add_connector(&pin_id, pin_xy, &out_id, out_xy, &points);
        } else {
            let (uno_id, uno_xy) = uno_pin(device.pin)?;
            builder.route_signal(
                &pin_id,
                pin_xy,
                &uno_id,
                uno_xy,
                "led",
                device.led_index,
                device.row,
            );
        }
    }

    for device in &switch_devices {
        let (pin_id, pin_xy) = switch_pin(device.index, "pinP0")?;
        let (uno_id, uno_xy) = uno_pin(device.pin)?;
        builder.route_signal(
            &pin_id,
            pin_xy,
            &uno_id,
            uno_xy,
            "switch",
            device.index,
            0,
        );
    }

    // --- Питание +5V и земля ------------------------------------------
    // В LayoutSigns светодиоды активны низким уровнем: их аноды (lPin)
    // подключены к +5V, катоды (rPin) — к пинам Arduino.
    let mut supply_loads: Vec<Load> = Vec::new();
    for device in &servo_devices {
        let (pin_id, pin_xy) = servo_pin(device.index, "in0")?;
        supply_loads.push(Load {
            pin: pin_id,
            xy: pin_xy,
        });
    }
    for device in &led_devices {
        let (pin_id, pin_xy) = led_pin(device.led_index, device.pos, "lPin");
        supply_loads.push(Load {
            pin: pin_id,
            xy: pin_xy,
        });
    }

    let mut ground_loads: Vec<Load> = Vec::new();
    for device in &servo_devices {
        let (pin_id, pin_xy) = servo_pin(device.index, "in1")?;
        ground_loads.push(Load {
            pin: pin_id,
            xy: pin_xy,
        });
    }
    for device in &switch_devices {
        let (pin_id, pin_xy) = switch_pin(device.index, "switch0pinN")?;
        ground_loads.push(Load {
            pin: pin_id,
            xy: pin_xy,
        });
    }
    for device in &i2c_devices {
        // A0..A2 притянуты к земле: адрес задаётся Control_Code
        for pin_name in ["in2", "in3", "in4"] {
            let (pin_id, pin_xy) = i2c_pin(device.index, pin_name, i2c_y0)?;
            ground_loads.push(Load {
                pin: pin_id,
                xy: pin_xy,
            });
        }
    }

    // Узлы питания размещаются справа от всех светодиодов
    let right_edge = led_devices
        .iter()
        .map(|device| device.pos.x + LED_PIN_DX)
        .max()
        .unwrap_or(LED_X0 + 48);
    let node_x_5v = right_edge + 96;
    let node_x_gnd = node_x_5v + 48;
    let source_5v_pin = "Uno-1-5V0";
    let source_5v_xy = Point::new(UNO_RIGHT_X, UNO_POS.1 + UNO_5V_Y);
    let source_gnd_pin = "Uno-1-GND0";
    let source_gnd_xy = Point::new(UNO_RIGHT_X, UNO_POS.1 + UNO_GND_Y);
    builder.add_rail_net(
        source_5v_pin,
        source_5v_xy,
        &supply_loads,
        node_x_5v,
        80,
    );
    builder.add_rail_net(
        source_gnd_pin,
        source_gnd_xy,
        &ground_loads,
        node_x_gnd,
        80,
    );

    // --- Шина I2C: Uno A4/A5 (SDA/SCL) -> I2CToParallel in0/in1 ----------
    if !i2c_devices.is_empty() {
        let mut sda_loads: Vec<Load> = Vec::new();
        let mut scl_loads: Vec<Load> = Vec::new();
        for device in &i2c_devices {
            let (pin_id, pin_xy) = i2c_pin(device.index, "in0", i2c_y0)?;
            sda_loads.push(Load {
                pin: pin_id,
                xy: pin_xy,
            });
            let (pin_id, pin_xy) = i2c_pin(device.index, "in1", i2c_y0)?;
            scl_loads.push(Load {
                pin: pin_id,
                xy: pin_xy,
            });
        }
        let source_sda_pin = "Uno-1-A4";
        let source_sda_xy = Point::new(UNO_RIGHT_X, UNO_POS.1 + 24);
        let source_scl_pin = "Uno-1-A5";
        let source_scl_xy = Point::new(UNO_RIGHT_X, UNO_POS.1 + 16);
        builder.add_rail_net(source_sda_pin, source_sda_xy, &sda_loads, 48, 80);
        builder.add_rail_net(source_scl_pin, source_scl_xy, &scl_loads, 80, 80);
    }

    let mut lines: Vec<String> = vec![
        "<circuit version=\"1.1.0-SR2\" rev=\"260312\" stepSize=\"1000000\" stepsPS=\"1000000\" NLsteps=\"100000\" reaStep=\"1000000\" animate=\"0\" >".to_string(),
        String::new(),
    ];
    for line in &builder.components {
        lines.push(line.clone());
        lines.push(String::new());
    }
    for line in &builder.nodes {
        lines.push(line.clone());
        lines.push(String::new());
    }
    for line in &builder.connectors {
        lines.push(line.clone());
        lines.push(String::new());
    }
    lines.push("</circuit>".to_string());
    lines.push(String::new());
    Ok(lines.join("\n"))
}

/// Возвращает словарь для HTTP-ответа с .sim1 и метаданными.
pub fn generate(
    scheme: &Value,
    sw_mode: &str,
    sw_pin: Option<i32>,
    signal_mode: &str,
) -> Result<Value, String> {
    let (normalized, plan) = build_plan(scheme, sw_mode, sw_pin, signal_mode)?;
    let text = build_sim1(&normalized, sw_mode, sw_pin, signal_mode)?;
    let title = normalized
        .get("meta")
        .and_then(|m| m.get("title"))
        .filter(|v| py_truthy(Some(v)))
        .map(py_str)
        .unwrap_or_else(|| "station".to_string());
    Ok(json!({
        "sim1": text,
        "code": text,
        "filename": format!("{}.sim1", title),
        "signalMode": plan.get("signalMode").cloned().unwrap_or_else(|| Value::String(signal_mode.to_string())),
        "pcfModules": plan.get("pcfModules").cloned().unwrap_or_else(|| json!([])),
        "swMode": plan.get("swMode").cloned().unwrap_or(Value::Null),
        "swPin": plan.get("swPin").cloned().unwrap_or(Value::Null),
        "arrows": plan.get("arrows").cloned().unwrap_or(Value::Null),
        "signals": plan.get("signals").cloned().unwrap_or(Value::Null),
        "toggles": plan.get("toggles").cloned().unwrap_or(Value::Null),
        "warnings": plan.get("warnings").cloned().unwrap_or(Value::Null),
    }))
}
