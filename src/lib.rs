use std::collections::{BTreeMap, HashMap};
use std::env;
use std::process::Command;

use anyhow::Context;
use clap::Parser;
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};
use thiserror::Error;

#[derive(Debug, Parser)]
#[command(
    name = "batstat",
    about = "Battery status for macOS and USB-connected iOS devices"
)]
pub struct Cli {
    #[arg(short = 'r', long, help = "Show raw output for diagnostics")]
    pub raw: bool,

    #[arg(short = 'j', long, help = "Emit normalized structured JSON")]
    pub json: bool,

    #[arg(long, help = "Read only a USB-connected iOS device")]
    pub ios: bool,

    #[arg(long, help = "Disable automatic USB iOS detection")]
    pub no_ios: bool,

    #[arg(
        long,
        value_name = "UDID",
        help = "Target a specific iOS device by UDID"
    )]
    pub ios_udid: Option<String>,
}

#[derive(Debug)]
pub struct AppError {
    pub message: String,
    pub exit_code: Option<u8>,
}

impl AppError {
    fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            exit_code: None,
        }
    }

    fn with_code(message: impl Into<String>, exit_code: u8) -> Self {
        Self {
            message: message.into(),
            exit_code: Some(exit_code),
        }
    }
}

impl From<anyhow::Error> for AppError {
    fn from(value: anyhow::Error) -> Self {
        Self::message(value.to_string())
    }
}

#[derive(Debug, Error)]
enum CollectError {
    #[error("{0}")]
    Message(String),
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub devices: Vec<DeviceReport>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Mac,
    Ios,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceReport {
    pub kind: DeviceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub udid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_remaining: Option<String>,
    pub battery: BatteryMetrics,
    pub adapter: AdapterMetrics,
    #[serde(skip_serializing)]
    pub raw_sources: BTreeMap<String, String>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct BatteryMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_capacity_mah: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full_charge_capacity_mah: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub design_capacity_mah: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fully_charged: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_charging: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voltage_mv: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amperage_ma: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature_c: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature_raw: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manufacture_date: Option<String>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct AdapterMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connected: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_charging: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watts: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charging_watts: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PmsetStatus {
    pub raw: Option<String>,
    pub source: Option<String>,
    pub percent: Option<u8>,
    pub status: Option<String>,
    pub time_remaining: Option<String>,
}

pub fn run(cli: Cli) -> Result<(), AppError> {
    if !is_supported_platform() {
        return Err(AppError::with_code(
            "batstat is intended to collect live data on macOS.",
            1,
        ));
    }

    let report = if cli.ios {
        let device = collect_explicit_ios(cli.ios_udid.as_deref())?;
        Report {
            devices: vec![device],
            warnings: Vec::new(),
        }
    } else {
        let mut warnings = Vec::new();
        let mut devices = vec![collect_mac(&mut warnings)];
        if !cli.no_ios {
            devices.extend(collect_auto_ios(&mut warnings));
        }
        Report { devices, warnings }
    };

    if cli.json {
        let json =
            serde_json::to_string_pretty(&report).context("failed to serialize report as JSON")?;
        println!("{json}");
    } else {
        render_report(&report, cli.raw);
    }

    Ok(())
}

fn is_supported_platform() -> bool {
    if env::var_os("BATSTAT_TEST_FORCE_NON_MACOS").is_some() {
        return false;
    }
    cfg!(target_os = "macos") || env::var_os("BATSTAT_TEST_ALLOW_NON_MACOS").is_some()
}

fn collect_mac(warnings: &mut Vec<String>) -> DeviceReport {
    let pmset_raw = run_tool("pmset", &["-g", "batt"])
        .map_err(|err| warnings.push(err.to_string()))
        .ok();
    let pmset = parse_pmset(pmset_raw.as_deref());

    let sp_raw = run_tool("system_profiler", &["SPPowerDataType", "-json"])
        .map_err(|err| warnings.push(err.to_string()))
        .ok();
    let mut device = if let Some(raw) = sp_raw.as_deref() {
        match serde_json::from_str::<Value>(raw) {
            Ok(value) => extract_system_profiler(&value),
            Err(err) => {
                warnings.push(format!("unable to parse system_profiler JSON: {err}"));
                DeviceReport::mac()
            }
        }
    } else {
        DeviceReport::mac()
    };

    device.source = pmset.source;
    device.status = pmset.status;
    device.time_remaining = pmset.time_remaining;
    device.battery.percent = pmset.percent;
    if let Some(raw) = pmset.raw {
        device.raw_sources.insert("pmset".to_string(), raw);
    }
    if let Some(raw) = sp_raw {
        device
            .raw_sources
            .insert("system_profiler".to_string(), raw);
    }

    let ioreg_raw = run_tool("ioreg", &["-rd1", "-c", "AppleSmartBattery"])
        .map_err(|err| warnings.push(err.to_string()))
        .ok();
    if let Some(raw) = ioreg_raw {
        let parsed = parse_ioreg_battery(&raw);
        enrich_with_ioreg(&mut device, &parsed);
        device.raw_sources.insert("ioreg".to_string(), raw);
    }

    device
}

fn collect_auto_ios(warnings: &mut Vec<String>) -> Vec<DeviceReport> {
    list_ios_devices()
        .into_iter()
        .filter_map(|udid| match collect_ios(Some(&udid)) {
            Ok(device) => Some(device),
            Err(err) => {
                warnings.push(format!("unable to read iOS battery info for {udid}: {err}"));
                None
            }
        })
        .collect()
}

fn collect_explicit_ios(udid_arg: Option<&str>) -> Result<DeviceReport, AppError> {
    let devices = list_ios_devices();
    if udid_arg.is_none() && devices.len() > 1 {
        println!("Multiple iOS devices detected. Use --ios-udid to select one:");
        for udid in devices {
            println!("  {udid}");
        }
        return Err(AppError {
            message: String::new(),
            exit_code: Some(2),
        });
    }

    let udid = udid_arg.or_else(|| devices.first().map(String::as_str));
    collect_ios(udid).map_err(|err| {
        AppError::with_code(
            format!("{err}\nEnsure the device is connected, unlocked, trusted, and paired."),
            1,
        )
    })
}

fn collect_ios(udid: Option<&str>) -> Result<DeviceReport, CollectError> {
    let raw = run_ideviceinfo(udid, &["-q", "com.apple.mobile.battery"])?;
    if raw.trim().is_empty() {
        return Err(CollectError::Message(
            "No battery data returned from iOS device.".to_string(),
        ));
    }
    let kv = parse_ideviceinfo_kv(&raw);
    let name = run_ideviceinfo(udid, &["-k", "DeviceName"]).ok();
    let mut device = build_ios_report(&kv, name.as_deref(), udid, Some(raw));

    if let Ok(diag_raw) = run_idevicediagnostics(udid, "AppleSmartBattery") {
        if let Some(registry) = parse_ios_diagnostics_plist(&diag_raw) {
            apply_ios_smart_battery_diagnostics(&mut device, &registry);
            device
                .raw_sources
                .insert("idevicediagnostics".to_string(), diag_raw);
        }
    }

    Ok(device)
}

impl DeviceReport {
    fn mac() -> Self {
        Self {
            kind: DeviceKind::Mac,
            name: None,
            udid: None,
            source: None,
            status: None,
            time_remaining: None,
            battery: BatteryMetrics::default(),
            adapter: AdapterMetrics::default(),
            raw_sources: BTreeMap::new(),
        }
    }

    fn ios(name: Option<String>, udid: Option<String>) -> Self {
        Self {
            kind: DeviceKind::Ios,
            name,
            udid,
            source: Some("USB (iOS)".to_string()),
            status: None,
            time_remaining: None,
            battery: BatteryMetrics::default(),
            adapter: AdapterMetrics::default(),
            raw_sources: BTreeMap::new(),
        }
    }
}

pub fn parse_pmset(raw: Option<&str>) -> PmsetStatus {
    let Some(raw) = raw.filter(|s| !s.trim().is_empty()) else {
        return PmsetStatus::default();
    };
    let lines: Vec<&str> = raw.lines().collect();
    let source = lines.first().and_then(|line| {
        let re = Regex::new(r"Now drawing from '([^']+)'").ok()?;
        re.captures(line)
            .and_then(|caps| caps.get(1).map(|m| m.as_str().to_string()))
    });

    let mut result = PmsetStatus {
        raw: Some(raw.trim().to_string()),
        source,
        percent: None,
        status: None,
        time_remaining: None,
    };

    if let Some(line) = lines.get(1) {
        result.percent = Regex::new(r"(\d+)%")
            .ok()
            .and_then(|re| re.captures(line))
            .and_then(|caps| caps.get(1))
            .and_then(|m| m.as_str().parse::<u8>().ok());

        let parts: Vec<&str> = line.split(';').map(str::trim).collect();
        if parts.len() >= 2 && !parts[1].is_empty() {
            result.status = Some(parts[1].to_string());
        }
        if parts.len() >= 3 {
            let time = parts[2]
                .split(" present:")
                .next()
                .unwrap_or(parts[2])
                .trim();
            if time.contains("remaining")
                || time.contains("until")
                || time.eq_ignore_ascii_case("no estimate")
                || time.eq_ignore_ascii_case("(no estimate)")
            {
                result.time_remaining = Some(time.to_string());
            }
        }
    }

    result
}

fn extract_system_profiler(data: &Value) -> DeviceReport {
    let mut device = DeviceReport::mac();
    let entries = data.get("SPPowerDataType").map(normalize_entries);
    let Some(entries) = entries else {
        return device;
    };

    let mut battery_entry = None;
    let mut charger_entry = None;
    for entry in &entries {
        if entry.get("sppower_battery_charge_info").is_some() {
            battery_entry = Some(entry);
        }
        if entry.get("sppower_battery_charger_connected").is_some()
            || entry.get("sppower_ac_charger_watts").is_some()
        {
            charger_entry = Some(entry);
        }
    }

    if let Some(entry) = battery_entry {
        let charge = entry
            .get("sppower_battery_charge_info")
            .and_then(Value::as_object);
        let health = entry
            .get("sppower_battery_health_info")
            .and_then(Value::as_object);
        let model = entry
            .get("sppower_battery_model_info")
            .and_then(Value::as_object);

        if let Some(charge) = charge {
            device.battery.current_capacity_mah =
                json_i64(charge.get("sppower_battery_current_capacity"));
            device.battery.full_charge_capacity_mah =
                json_i64(charge.get("sppower_battery_max_capacity"));
            device.battery.fully_charged = json_bool(charge.get("sppower_battery_fully_charged"));
            device.battery.is_charging = json_bool(charge.get("sppower_battery_is_charging"));
        }
        if let Some(health) = health {
            device.battery.cycle_count = json_i64(health.get("sppower_battery_cycle_count"));
            device.battery.health = json_string(health.get("sppower_battery_health"));
        }
        if let Some(model) = model {
            device.battery.serial = json_string(model.get("sppower_battery_serial_number"));
        }
        device.battery.voltage_mv = json_i64(entry.get("sppower_current_voltage"));
        device.battery.amperage_ma = json_i64(entry.get("sppower_current_amperage"));
    }

    if let Some(entry) = charger_entry {
        device.adapter.name = json_string(entry.get("sppower_ac_charger_name"));
        device.adapter.manufacturer = json_string(entry.get("sppower_ac_charger_manufacturer"));
        device.adapter.serial = json_string(entry.get("sppower_ac_charger_serial_number"));
        device.adapter.watts = json_i64(entry.get("sppower_ac_charger_watts"));
        device.adapter.connected = json_bool(entry.get("sppower_battery_charger_connected"));
        device.adapter.is_charging = json_bool(entry.get("sppower_battery_is_charging"));
    }

    device
}

fn normalize_entries(value: &Value) -> Vec<&Map<String, Value>> {
    match value {
        Value::Array(items) => items.iter().filter_map(Value::as_object).collect(),
        Value::Object(map) => vec![map],
        _ => Vec::new(),
    }
}

pub fn parse_ioreg_battery(raw: &str) -> HashMap<String, Value> {
    let mut flat = HashMap::new();
    let kv_re = Regex::new(r#""([^"]+)"\s*=\s*(.+)"#).expect("valid ioreg regex");

    if let Some(caps) =
        Regex::new(r#""(?:AppleRawAdapterDetails|AdapterDetails)"[^\n]*"Watts"=([0-9]+)"#)
            .expect("valid adapter regex")
            .captures(raw)
    {
        if let Some(watts) = caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
            flat.insert("AdapterWatts".to_string(), Value::from(watts));
        }
    }
    if let Some(caps) = Regex::new(r#"ManufactureDate"=([0-9]+)"#)
        .expect("valid manufacture date regex")
        .captures(raw)
    {
        if let Some(value) = caps.get(1) {
            flat.insert(
                "ManufactureDateRaw".to_string(),
                Value::from(value.as_str().to_string()),
            );
        }
    }

    for line in raw.lines() {
        let Some(caps) = kv_re.captures(line.trim()) else {
            continue;
        };
        let key = caps.get(1).map(|m| m.as_str()).unwrap_or_default();
        let raw_value = caps.get(2).map(|m| m.as_str()).unwrap_or_default();
        flat.insert(key.to_string(), parse_ioreg_value(raw_value));
    }

    flat
}

fn parse_ioreg_value(raw: &str) -> Value {
    let raw = raw.trim();
    if raw == "Yes" {
        return Value::Bool(true);
    }
    if raw == "No" {
        return Value::Bool(false);
    }
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        return Value::String(raw[1..raw.len() - 1].to_string());
    }
    if let Ok(value) = raw.parse::<i64>() {
        return Value::from(value);
    }
    if let Ok(value) = raw.parse::<u64>() {
        if value >= 1_u64 << 63 {
            let signed = i128::from(value) - (1_i128 << 64);
            if let Ok(value) = i64::try_from(signed) {
                return Value::from(value);
            }
        }
    }
    if let Ok(value) = raw.parse::<f64>() {
        return Value::from(value);
    }
    Value::String(raw.to_string())
}

fn enrich_with_ioreg(device: &mut DeviceReport, data: &HashMap<String, Value>) {
    let design = json_i64(data.get("DesignCapacity"));
    let full = first_i64(data, &["AppleRawMaxCapacity", "MaxCapacity"]);
    let current = first_i64(data, &["AppleRawCurrentCapacity", "CurrentCapacity"]);
    set_i64(&mut device.battery.design_capacity_mah, design);
    set_i64(&mut device.battery.full_charge_capacity_mah, full);
    set_i64(&mut device.battery.current_capacity_mah, current);
    set_i64(
        &mut device.battery.cycle_count,
        json_i64(data.get("CycleCount")),
    );

    let voltage = first_i64(data, &["Voltage", "AppleRawBatteryVoltage"]);
    let amperage = first_i64(data, &["Amperage", "InstantAmperage"]).map(signed_64);
    set_i64(&mut device.battery.voltage_mv, voltage);
    set_i64(&mut device.battery.amperage_ma, amperage);
    set_bool(
        &mut device.adapter.is_charging,
        json_bool(data.get("IsCharging")),
    );
    set_bool(
        &mut device.adapter.connected,
        json_bool(data.get("ExternalConnected")),
    );

    if let (Some(voltage), Some(amperage)) = (voltage, amperage) {
        if amperage > 0
            && (device.adapter.is_charging == Some(true) || device.adapter.connected == Some(true))
        {
            device.adapter.charging_watts =
                Some(round1(voltage as f64 * amperage as f64 / 1_000_000.0));
        }
    }

    if let Some(temp_raw) = first_i64(data, &["Temperature", "VirtualTemperature"]) {
        device.battery.temperature_c = Some(round1(temp_raw as f64 / 10.0 - 273.15));
    }
    set_i64(
        &mut device.adapter.watts,
        json_i64(data.get("AdapterWatts")),
    );

    if let (Some(full), Some(design)) = (
        device.battery.full_charge_capacity_mah,
        device.battery.design_capacity_mah,
    ) {
        if design > 0 {
            device.battery.health_percent = Some(round1(full as f64 / design as f64 * 100.0));
        }
    }

    if let Some(raw) = data.get("ManufactureDateRaw").and_then(Value::as_str) {
        device.battery.manufacture_date = decode_manufacture_date(raw);
    }
}

fn decode_manufacture_date(raw: &str) -> Option<String> {
    let val = raw.parse::<u64>().ok()?;
    let byte_len = ((64 - val.leading_zeros() + 7) / 8).max(1) as usize;
    let bytes = val.to_be_bytes();
    let slice = &bytes[8 - byte_len..];
    if !slice.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let s = std::str::from_utf8(slice).ok()?;
    for candidate in [s.to_string(), s.chars().rev().collect::<String>()] {
        if candidate.len() != 6 {
            continue;
        }
        let yy = candidate[0..2].parse::<u32>().ok()?;
        let mm = candidate[2..4].parse::<u32>().ok()?;
        let dd = candidate[4..6].parse::<u32>().ok()?;
        let year = 2000 + yy;
        if valid_ymd(year, mm, dd) {
            return Some(format!("{year:04}-{mm:02}-{dd:02}"));
        }
    }
    None
}

fn valid_ymd(year: u32, month: u32, day: u32) -> bool {
    let current_year = time::OffsetDateTime::now_utc().year() as u32;
    if !(2000..=current_year).contains(&year) || !(1..=12).contains(&month) {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=max_day).contains(&day)
}

pub fn parse_ideviceinfo_kv(raw: &str) -> HashMap<String, Value> {
    raw.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            Some((key.trim().to_string(), parse_scalar(value.trim())))
        })
        .collect()
}

fn parse_scalar(raw: &str) -> Value {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "yes" => Value::Bool(true),
        "false" | "no" => Value::Bool(false),
        _ => raw
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| raw.parse::<f64>().map(Value::from))
            .unwrap_or_else(|_| Value::String(raw.to_string())),
    }
}

pub fn parse_ios_diagnostics_plist(raw: &str) -> Option<Map<String, Value>> {
    let plist = plist::Value::from_reader_xml(raw.as_bytes()).ok()?;
    let json = plist_to_json(plist);
    json.get("IORegistry")?.as_object().cloned()
}

fn plist_to_json(value: plist::Value) -> Value {
    match value {
        plist::Value::Array(items) => Value::Array(items.into_iter().map(plist_to_json).collect()),
        plist::Value::Dictionary(items) => Value::Object(
            items
                .into_iter()
                .map(|(key, value)| (key, plist_to_json(value)))
                .collect(),
        ),
        plist::Value::Boolean(value) => Value::Bool(value),
        plist::Value::Data(_) => Value::Null,
        plist::Value::Date(value) => Value::String(value.to_xml_format()),
        plist::Value::Integer(value) => value
            .as_signed()
            .map(Value::from)
            .or_else(|| {
                value
                    .as_unsigned()
                    .and_then(|n| i64::try_from(n).ok())
                    .map(Value::from)
            })
            .unwrap_or(Value::Null),
        plist::Value::Real(value) => Value::from(value),
        plist::Value::String(value) => Value::String(value),
        plist::Value::Uid(value) => Value::from(value.get() as i64),
        _ => Value::Null,
    }
}

fn build_ios_report(
    data: &HashMap<String, Value>,
    device_name: Option<&str>,
    device_udid: Option<&str>,
    raw: Option<String>,
) -> DeviceReport {
    let mut device = DeviceReport::ios(
        device_name.map(normalize_device_name),
        device_udid.map(str::to_string),
    );
    device.battery.percent = first_i64(
        data,
        &[
            "BatteryCurrentCapacity",
            "BatteryPercent",
            "BatteryLevel",
            "CurrentCapacityPercent",
        ],
    )
    .and_then(to_u8);

    let is_charging = first_bool(data, &["BatteryIsCharging", "IsCharging", "Charging"]);
    let fully_charged = first_bool(data, &["BatteryIsFullyCharged", "FullyCharged"]);
    let external_connected = first_bool(data, &["ExternalConnected", "ExternalPowerConnected"]);
    device.battery.is_charging = is_charging;
    device.battery.fully_charged = fully_charged;
    device.adapter.connected = external_connected;
    device.adapter.is_charging = is_charging;
    device.status = Some(
        match (fully_charged, is_charging, external_connected) {
            (Some(true), _, _) => "fully charged",
            (_, Some(true), _) => "charging",
            (_, Some(false), _) => "discharging",
            (_, _, Some(true)) => "connected",
            _ => "Unknown",
        }
        .to_string(),
    );

    if let Some(minutes) = first_i64(data, &["BatteryTimeToFull", "TimeToFull"]) {
        if is_charging == Some(true) {
            device.time_remaining = minutes_to_hhmm(minutes).map(|v| format!("{v} until full"));
        }
    }
    if device.time_remaining.is_none() {
        if let Some(minutes) = first_i64(data, &["BatteryTimeToEmpty", "TimeToEmpty"]) {
            device.time_remaining = minutes_to_hhmm(minutes).map(|v| format!("{v} remaining"));
        }
    }

    device.battery.current_capacity_mah =
        first_i64(data, &["CurrentCapacity", "BatteryCurrentCapacityRaw"]);
    device.battery.full_charge_capacity_mah = first_i64(
        data,
        &[
            "NominalChargeCapacity",
            "BatteryCapacity",
            "MaxCapacity",
            "FullChargeCapacity",
        ],
    );
    device.battery.design_capacity_mah = first_i64(data, &["DesignCapacity"]);
    device.battery.cycle_count = first_i64(data, &["CycleCount", "BatteryCycleCount"]);
    device.battery.health = first_string(data, &["BatteryHealth", "BatteryHealthStatus"]);
    device.battery.serial = first_string(data, &["Serial", "BatterySerial", "BatterySerialNumber"]);
    device.battery.voltage_mv = first_i64(data, &["BatteryVoltage", "Voltage"]);
    device.battery.amperage_ma =
        first_i64(data, &["Amperage", "InstantAmperage", "BatteryAmperage"]);
    device.battery.temperature_raw = first_string(data, &["BatteryTemperature", "Temperature"]);
    device.battery.manufacture_date =
        first_string(data, &["ManufactureDate", "ManufactureDateRaw"]);
    if let (Some(full), Some(design)) = (
        device.battery.full_charge_capacity_mah,
        device.battery.design_capacity_mah,
    ) {
        if design > 0 {
            device.battery.health_percent = Some(round1(full as f64 / design as f64 * 100.0));
        }
    }
    if let Some(raw) = raw {
        device.raw_sources.insert("ideviceinfo".to_string(), raw);
    }
    device
}

fn normalize_device_name(raw: &str) -> String {
    raw.split_once(':')
        .map(|(_, value)| value.trim())
        .unwrap_or(raw.trim())
        .to_string()
}

pub fn apply_ios_smart_battery_diagnostics(device: &mut DeviceReport, data: &Map<String, Value>) {
    if let Some(percent) = nested_i64(
        data,
        &[&["CurrentCapacity"], &["BatteryData", "StateOfCharge"]],
    )
    .and_then(to_u8)
    {
        device.battery.percent = Some(percent);
    }

    if let Some(is_charging) = json_bool(data.get("IsCharging")) {
        device.battery.is_charging = Some(is_charging);
        device.adapter.is_charging = Some(is_charging);
        device.status = Some(
            if is_charging {
                "charging"
            } else {
                "discharging"
            }
            .to_string(),
        );
    }
    if let Some(fully_charged) = json_bool(data.get("FullyCharged")) {
        device.battery.fully_charged = Some(fully_charged);
        if fully_charged {
            device.status = Some("fully charged".to_string());
        }
    }
    if let Some(connected) = json_bool(data.get("ExternalConnected"))
        .or_else(|| json_bool(data.get("AppleRawExternalConnected")))
    {
        device.adapter.connected = Some(connected);
    }
    if let Some(minutes) = json_i64(data.get("TimeRemaining")) {
        if let Some(hhmm) = minutes_to_hhmm(minutes) {
            let suffix = if device.battery.is_charging == Some(true) {
                "until full"
            } else {
                "remaining"
            };
            device.time_remaining = Some(format!("{hhmm} {suffix}"));
        }
    }

    set_i64(
        &mut device.battery.current_capacity_mah,
        nested_i64(
            data,
            &[
                &["AppleRawCurrentCapacity"],
                &["TrueRemainingCapacity"],
                &["LPEMData", "CurrentCapacity"],
            ],
        ),
    );
    set_i64(
        &mut device.battery.full_charge_capacity_mah,
        nested_i64(
            data,
            &[
                &["AppleRawMaxCapacity"],
                &["NominalChargeCapacity"],
                &["LPEMData", "MaxCapacity"],
                &["BatteryData", "FccComp1"],
            ],
        ),
    );
    set_i64(
        &mut device.battery.design_capacity_mah,
        nested_i64(
            data,
            &[&["DesignCapacity"], &["BatteryData", "DesignCapacity"]],
        ),
    );
    set_i64(
        &mut device.battery.cycle_count,
        nested_i64(data, &[&["CycleCount"], &["BatteryData", "CycleCount"]]),
    );
    if let Some(serial) = nested_string(data, &[&["Serial"], &["BatteryData", "Serial"]]) {
        device.battery.serial = Some(serial);
    }
    set_i64(
        &mut device.battery.voltage_mv,
        nested_i64(
            data,
            &[
                &["Voltage"],
                &["AppleRawBatteryVoltage"],
                &["BatteryData", "Voltage"],
            ],
        ),
    );
    set_i64(
        &mut device.battery.amperage_ma,
        nested_i64(
            data,
            &[&["InstantAmperage"], &["Amperage"], &["BatteryData", "ISS"]],
        ),
    );

    if let Some(temp) = json_i64(data.get("Temperature")).map(ios_temperature_c) {
        device.battery.temperature_c = Some(temp);
        device.battery.temperature_raw = None;
    }

    let battery_data = data.get("BatteryData").and_then(Value::as_object);
    let health_percent = json_i64(data.get("MaxCapacity"))
        .or_else(|| battery_data.and_then(|d| json_i64(d.get("MaxCapacity"))));
    if let Some(value) = health_percent {
        if (1..=100).contains(&value) {
            device.battery.health_percent = Some(value as f64);
        }
    } else if let (Some(full), Some(design)) = (
        device.battery.full_charge_capacity_mah,
        device.battery.design_capacity_mah,
    ) {
        if design > 0 {
            device.battery.health_percent = Some(round1(full as f64 / design as f64 * 100.0));
        }
    }

    if let Some(watts) = ios_adapter_watts(data) {
        device.adapter.watts = Some(watts);
    }
    if let Some(name) = ios_adapter_name(data) {
        device.adapter.name = Some(name);
    }
    if let (Some(voltage), Some(amperage)) = (device.battery.voltage_mv, device.battery.amperage_ma)
    {
        if amperage > 0 {
            device.adapter.charging_watts =
                Some(round1(voltage as f64 * amperage as f64 / 1_000_000.0));
        }
    }
}

fn ios_temperature_c(raw: i64) -> f64 {
    if raw > 1000 {
        round1(raw as f64 / 10.0 - 273.15)
    } else {
        round1(raw as f64 / 10.0)
    }
}

fn ios_adapter_watts(data: &Map<String, Value>) -> Option<i64> {
    let adapter = data.get("AdapterDetails").and_then(Value::as_object);
    if let Some(watts) = adapter
        .and_then(|a| json_i64(a.get("Watts")))
        .filter(|w| *w > 0)
    {
        return Some(watts);
    }
    if let Some(raw_adapters) = data.get("AppleRawAdapterDetails").and_then(Value::as_array) {
        for adapter in raw_adapters.iter().filter_map(Value::as_object) {
            if let Some(watts) = json_i64(adapter.get("Watts")).filter(|w| *w > 0) {
                return Some(watts);
            }
        }
    }
    if let Some(port_infos) = data.get("PortControllerInfo").and_then(Value::as_array) {
        for port_info in port_infos.iter().filter_map(Value::as_object) {
            if let Some(max_power_mw) =
                json_i64(port_info.get("PortControllerMaxPower")).filter(|w| *w > 0)
            {
                return Some((max_power_mw as f64 / 1000.0).round() as i64);
            }
        }
    }
    None
}

fn ios_adapter_name(data: &Map<String, Value>) -> Option<String> {
    let adapter = data.get("AdapterDetails").and_then(Value::as_object);
    if let Some(description) = adapter.and_then(|a| json_string(a.get("Description"))) {
        return Some(description);
    }
    if let Some(raw_adapters) = data.get("AppleRawAdapterDetails").and_then(Value::as_array) {
        for adapter in raw_adapters.iter().filter_map(Value::as_object) {
            let description = json_string(adapter.get("Description"));
            let watts = json_i64(adapter.get("Watts"));
            if description.is_some() && watts.is_some_and(|w| w > 0) {
                return description;
            }
        }
    }
    None
}

fn list_ios_devices() -> Vec<String> {
    if !tool_available("idevice_id") {
        return Vec::new();
    }
    run_tool("idevice_id", &["-l"])
        .ok()
        .map(|out| {
            out.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn run_ideviceinfo(udid: Option<&str>, args: &[&str]) -> Result<String, CollectError> {
    if !tool_available("ideviceinfo") {
        return Err(CollectError::Message(
            "ideviceinfo not found. Install libimobiledevice.".to_string(),
        ));
    }
    let mut full_args = Vec::new();
    if let Some(udid) = udid {
        full_args.extend(["-u", udid]);
    }
    full_args.extend(args);
    run_tool("ideviceinfo", &full_args).map_err(|err| CollectError::Message(err.to_string()))
}

fn run_idevicediagnostics(udid: Option<&str>, entry: &str) -> Result<String, CollectError> {
    if !tool_available("idevicediagnostics") {
        return Err(CollectError::Message(
            "idevicediagnostics not found. Install libimobiledevice.".to_string(),
        ));
    }
    let mut args = Vec::new();
    if let Some(udid) = udid {
        args.extend(["-u", udid]);
    }
    args.extend(["ioregentry", entry]);
    run_tool("idevicediagnostics", &args).map_err(|err| CollectError::Message(err.to_string()))
}

fn tool_available(tool: &str) -> bool {
    if env::var_os(format!(
        "BATSTAT_TEST_MISSING_{}",
        tool.to_ascii_uppercase()
    ))
    .is_some()
    {
        return false;
    }
    mock_output(tool, &[]).is_some() || which::which(tool).is_ok() || tool == "system_profiler"
}

fn run_tool(tool: &str, args: &[&str]) -> anyhow::Result<String> {
    if let Some(output) = mock_output(tool, args) {
        return Ok(output);
    }
    let program = if tool == "system_profiler" {
        which::which(tool)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "/usr/sbin/system_profiler".to_string())
    } else {
        which::which(tool)
            .with_context(|| format!("{tool} not found"))?
            .to_string_lossy()
            .to_string()
    };
    let output = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("failed to run {tool}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        anyhow::bail!(
            "{} exited with status {}{}",
            tool,
            output.status,
            if stderr.is_empty() {
                String::new()
            } else {
                format!(": {stderr}")
            }
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn mock_output(tool: &str, args: &[&str]) -> Option<String> {
    let key = match tool {
        "pmset" => "BATSTAT_TEST_PMSET",
        "system_profiler" => "BATSTAT_TEST_SPPOWER_JSON",
        "ioreg" => "BATSTAT_TEST_IOREG",
        "idevice_id" => "BATSTAT_TEST_IOS_DEVICES",
        "ideviceinfo" if args.contains(&"DeviceName") => "BATSTAT_TEST_IOS_DEVICE_NAME",
        "ideviceinfo" => "BATSTAT_TEST_IDEVICEINFO",
        "idevicediagnostics" => "BATSTAT_TEST_IDEVICEDIAGNOSTICS",
        _ => return None,
    };
    env::var(key).ok()
}

fn render_report(report: &Report, show_raw: bool) {
    for (idx, device) in report.devices.iter().enumerate() {
        if idx > 0 {
            println!();
        }
        render_device(device, show_raw);
    }
    for warning in &report.warnings {
        eprintln!("Warning: {warning}");
    }
}

fn render_device(device: &DeviceReport, show_raw: bool) {
    let title = if device.kind == DeviceKind::Ios {
        "iOS Battery"
    } else {
        "Battery & Power"
    };

    print_rule(title);
    println!("{}", summary_line(device));
    println!();
    print_section_title("Battery");

    if let Some(name) = &device.name {
        print_kv("Device", name);
    }
    if let Some(udid) = &device.udid {
        print_kv("UDID", udid);
    }
    print_kv(
        if device.kind == DeviceKind::Ios {
            "Connection"
        } else {
            "Power source"
        },
        device.source.as_deref().unwrap_or("Unknown"),
    );
    print_kv("State", device.status.as_deref().unwrap_or("Unknown"));
    print_kv_styled("Charge", percent_text(device.battery.percent));
    print_kv(
        "Time remaining",
        device.time_remaining.as_deref().unwrap_or("Unknown"),
    );
    print_kv_styled("Health", health_text(&device.battery));
    print_kv(
        "Cycle count",
        device
            .battery
            .cycle_count
            .map(|v| v.to_string())
            .unwrap_or_else(|| "Unknown".to_string()),
    );
    maybe_print_kv(
        "Charge (mAh)",
        suffix_i64(device.battery.current_capacity_mah, " mAh"),
    );
    maybe_print_kv(
        "Full charge cap",
        suffix_i64(device.battery.full_charge_capacity_mah, " mAh"),
    );
    maybe_print_kv(
        "Design capacity",
        suffix_i64(device.battery.design_capacity_mah, " mAh"),
    );
    if device.battery.voltage_mv.is_some() || device.battery.amperage_ma.is_some() {
        let mut parts = Vec::new();
        if let Some(value) = device.battery.voltage_mv {
            parts.push(format!("{value} mV"));
        }
        if let Some(value) = device.battery.amperage_ma {
            parts.push(format!("{value} mA"));
        }
        print_kv("Voltage/Amperage", parts.join(", "));
    }
    maybe_print_kv(
        "Temperature",
        device.battery.temperature_c.map(|v| format!("{v:.1} °C")),
    );
    maybe_print_kv("Temperature (raw)", device.battery.temperature_raw.clone());
    maybe_print_kv("Manufactured", device.battery.manufacture_date.clone());
    maybe_print_kv("Serial", device.battery.serial.clone());

    println!();
    print_section_title(if device.kind == DeviceKind::Ios {
        "Power"
    } else {
        "Adapter"
    });
    print_kv("Connected", bool_label(device.adapter.connected));
    print_kv("Charging", bool_label(device.adapter.is_charging));
    print_kv(
        "Adapter watts",
        suffix_i64(device.adapter.watts, " W").unwrap_or_else(|| "N/A".to_string()),
    );
    print_kv(
        "Charging power",
        device
            .adapter
            .charging_watts
            .map(|v| format!("{v:.1} W"))
            .unwrap_or_else(|| "N/A".to_string()),
    );
    maybe_print_kv("Name", device.adapter.name.clone());
    maybe_print_kv("Manufacturer", device.adapter.manufacturer.clone());
    maybe_print_kv("Serial", device.adapter.serial.clone());

    if show_raw {
        println!();
        print_rule("Raw output");
        for (name, raw) in &device.raw_sources {
            println!("--- {name} ---");
            println!("{raw}");
        }
        if device.raw_sources.is_empty() {
            println!("Raw output not available.");
        }
    }
}

fn print_rule(title: &str) {
    let width = env::var("COLUMNS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(100)
        .max(title.len() + 8);
    let left = 2;
    let right = width.saturating_sub(title.len() + left + 4);
    println!(
        "{} {} {}",
        "─".repeat(left),
        bold_text(title),
        "─".repeat(right)
    );
}

fn summary_line(device: &DeviceReport) -> String {
    let summary_label = if device.kind == DeviceKind::Ios {
        "Connection"
    } else {
        "Source"
    };
    let charge = percent_text(device.battery.percent).render();
    let status = device.status.as_deref().unwrap_or("Unknown");
    let source = device.source.as_deref().unwrap_or("Unknown");
    let time = device.time_remaining.as_deref().unwrap_or("Unknown");
    format!("{charge} • {status} • {summary_label}: {source} • {time}")
}

fn print_section_title(title: &str) {
    println!("{:>36}", italic_text(title));
    println!();
}

fn maybe_print_kv(label: &str, value: Option<String>) {
    if let Some(value) = value {
        print_kv(label, value);
    }
}

fn print_kv(label: &str, value: impl AsRef<str>) {
    print_kv_styled(label, StyledText::plain(value.as_ref()));
}

fn print_kv_styled(label: &str, value: StyledText) {
    let label_width: usize = 18;
    let padding = label_width.saturating_sub(label.chars().count());
    println!(
        "  {}{} {}",
        label_text(label),
        " ".repeat(padding),
        value.render()
    );
}

fn percent_text(percent: Option<u8>) -> StyledText {
    match percent {
        Some(value) if value >= 80 => StyledText::green(format!("{value}%")),
        Some(value) if value >= 40 => StyledText::yellow(format!("{value}%")),
        Some(value) => StyledText::red(format!("{value}%")),
        None => StyledText::plain("Unknown"),
    }
}

fn health_text(battery: &BatteryMetrics) -> StyledText {
    let label = match (&battery.health, battery.health_percent) {
        (Some(health), Some(percent)) => format!("{health} ({}%)", format_float(percent)),
        (Some(health), None) => health.clone(),
        (None, Some(percent)) => format!("{}%", format_float(percent)),
        (None, None) => "Unknown".to_string(),
    };
    let lower = label.to_ascii_lowercase();
    if lower.contains("normal") || lower.contains("good") || lower == "100%" {
        StyledText::green(label)
    } else if lower.contains("check")
        || lower.contains("service")
        || lower.contains("replace")
        || lower.contains("soon")
    {
        StyledText::yellow(label)
    } else {
        StyledText::plain(label)
    }
}

#[derive(Debug, Clone)]
struct StyledText {
    text: String,
    code: Option<&'static str>,
}

impl StyledText {
    fn plain(value: impl Into<String>) -> Self {
        Self {
            text: value.into(),
            code: None,
        }
    }

    fn green(value: impl Into<String>) -> Self {
        Self {
            text: value.into(),
            code: Some("1;32"),
        }
    }

    fn yellow(value: impl Into<String>) -> Self {
        Self {
            text: value.into(),
            code: Some("1;33"),
        }
    }

    fn red(value: impl Into<String>) -> Self {
        Self {
            text: value.into(),
            code: Some("1;31"),
        }
    }

    fn render(&self) -> String {
        if colour_enabled() {
            if let Some(code) = self.code {
                return format!("\x1b[{code}m{}\x1b[0m", self.text);
            }
        }
        self.text.clone()
    }
}

fn label_text(label: &str) -> String {
    if colour_enabled() {
        format!("\x1b[1;33m{label}\x1b[0m")
    } else {
        label.to_string()
    }
}

fn bold_text(value: &str) -> String {
    if colour_enabled() {
        format!("\x1b[1m{value}\x1b[0m")
    } else {
        value.to_string()
    }
}

fn italic_text(value: &str) -> String {
    if colour_enabled() {
        format!("\x1b[3m{value}\x1b[0m")
    } else {
        value.to_string()
    }
}

fn colour_enabled() -> bool {
    env::var_os("NO_COLOR").is_none()
}

fn format_float(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

fn bool_label(value: Option<bool>) -> String {
    match value {
        Some(true) => "Yes".to_string(),
        Some(false) => "No".to_string(),
        None => "Unknown".to_string(),
    }
}

fn suffix_i64(value: Option<i64>, suffix: &str) -> Option<String> {
    value.map(|v| format!("{v}{suffix}"))
}

fn json_i64(value: Option<&Value>) -> Option<i64> {
    value.and_then(value_i64)
}

fn value_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn json_bool(value: Option<&Value>) -> Option<bool> {
    value.and_then(value_bool)
}

fn value_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(*value),
        Value::Number(value) => match value.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(value) => match value.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => Some(true),
            "false" | "no" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn json_string(value: Option<&Value>) -> Option<String> {
    value.and_then(value_string)
}

fn value_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn first_i64(data: &HashMap<String, Value>, keys: &[&str]) -> Option<i64> {
    keys.iter()
        .find_map(|key| data.get(*key).and_then(value_i64))
}

fn first_bool(data: &HashMap<String, Value>, keys: &[&str]) -> Option<bool> {
    keys.iter()
        .find_map(|key| data.get(*key).and_then(value_bool))
}

fn first_string(data: &HashMap<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| data.get(*key).and_then(value_string))
}

fn nested_i64(data: &Map<String, Value>, paths: &[&[&str]]) -> Option<i64> {
    paths
        .iter()
        .find_map(|path| nested_value(data, path).and_then(value_i64))
}

fn nested_string(data: &Map<String, Value>, paths: &[&[&str]]) -> Option<String> {
    paths
        .iter()
        .find_map(|path| nested_value(data, path).and_then(value_string))
}

fn nested_value<'a>(data: &'a Map<String, Value>, path: &[&str]) -> Option<&'a Value> {
    let mut current = data.get(*path.first()?)?;
    for key in &path[1..] {
        current = current.as_object()?.get(*key)?;
    }
    Some(current)
}

fn set_i64(target: &mut Option<i64>, value: Option<i64>) {
    if let Some(value) = value {
        *target = Some(value);
    }
}

fn set_bool(target: &mut Option<bool>, value: Option<bool>) {
    if let Some(value) = value {
        *target = Some(value);
    }
}

fn signed_64(value: i64) -> i64 {
    value
}

fn to_u8(value: i64) -> Option<u8> {
    u8::try_from(value).ok()
}

fn minutes_to_hhmm(minutes: i64) -> Option<String> {
    if minutes < 0 {
        return None;
    }
    Some(format!("{}:{:02}", minutes / 60, minutes % 60))
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMART_BATTERY_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>IORegistry</key>
  <dict>
    <key>AdapterDetails</key>
    <dict>
      <key>Description</key>
      <string>pd charger</string>
      <key>Watts</key>
      <integer>15</integer>
    </dict>
    <key>AppleRawBatteryVoltage</key>
    <integer>3915</integer>
    <key>AppleRawCurrentCapacity</key>
    <integer>520</integer>
    <key>AppleRawExternalConnected</key>
    <true/>
    <key>AppleRawMaxCapacity</key>
    <integer>3710</integer>
    <key>BatteryData</key>
    <dict>
      <key>CycleCount</key>
      <integer>155</integer>
      <key>DesignCapacity</key>
      <integer>3652</integer>
      <key>Serial</key>
      <string>FQ1HKB004TP000150Y</string>
    </dict>
    <key>CurrentCapacity</key>
    <integer>14</integer>
    <key>ExternalConnected</key>
    <true/>
    <key>FullyCharged</key>
    <false/>
    <key>InstantAmperage</key>
    <integer>2973</integer>
    <key>IsCharging</key>
    <true/>
    <key>MaxCapacity</key>
    <integer>100</integer>
    <key>Temperature</key>
    <integer>2959</integer>
    <key>TimeRemaining</key>
    <integer>94</integer>
    <key>Voltage</key>
    <integer>3915</integer>
  </dict>
</dict>
</plist>
"#;

    #[test]
    fn pmset_time_remaining_excludes_present_true() {
        let raw = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1234567)\t85%; charging; 1:04 remaining present: true";
        let parsed = parse_pmset(Some(raw));
        assert_eq!(parsed.source.as_deref(), Some("AC Power"));
        assert_eq!(parsed.percent, Some(85));
        assert_eq!(parsed.status.as_deref(), Some("charging"));
        assert_eq!(parsed.time_remaining.as_deref(), Some("1:04 remaining"));
    }

    #[test]
    fn pmset_preserves_no_estimate_time() {
        let raw = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1234567)\t96%; charging; (no estimate) present: true";
        let parsed = parse_pmset(Some(raw));
        assert_eq!(parsed.status.as_deref(), Some("charging"));
        assert_eq!(parsed.time_remaining.as_deref(), Some("(no estimate)"));
    }

    #[test]
    fn parses_system_profiler_battery_and_charger() {
        let raw = serde_json::json!({
            "SPPowerDataType": [{
                "sppower_battery_charge_info": {
                    "sppower_battery_current_capacity": "4042",
                    "sppower_battery_max_capacity": "4560",
                    "sppower_battery_fully_charged": "FALSE",
                    "sppower_battery_is_charging": "TRUE"
                },
                "sppower_battery_health_info": {
                    "sppower_battery_cycle_count": "85",
                    "sppower_battery_health": "Normal"
                },
                "sppower_battery_model_info": {
                    "sppower_battery_serial_number": "ABC123"
                },
                "sppower_current_voltage": "12345",
                "sppower_current_amperage": "1200",
                "sppower_battery_charger_connected": "TRUE",
                "sppower_ac_charger_watts": "70",
                "sppower_ac_charger_name": "USB-C Power Adapter"
            }]
        });
        let parsed = extract_system_profiler(&raw);
        assert_eq!(parsed.battery.current_capacity_mah, Some(4042));
        assert_eq!(parsed.battery.cycle_count, Some(85));
        assert_eq!(parsed.battery.health.as_deref(), Some("Normal"));
        assert_eq!(parsed.adapter.watts, Some(70));
        assert_eq!(parsed.adapter.connected, Some(true));
    }

    #[test]
    fn parses_ioreg_and_enriches_live_metrics() {
        let raw = r#"
    | |   "AppleRawMaxCapacity" = 4479
    | |   "AppleRawCurrentCapacity" = 2240
    | |   "DesignCapacity" = 5100
    | |   "CycleCount" = 42
    | |   "Voltage" = 12000
    | |   "Amperage" = 2000
    | |   "ExternalConnected" = Yes
    | |   "IsCharging" = Yes
    | |   "Temperature" = 2981
    | |   "AdapterDetails" = {"Watts"=67}
"#;
        let data = parse_ioreg_battery(raw);
        let mut device = DeviceReport::mac();
        enrich_with_ioreg(&mut device, &data);
        assert_eq!(device.battery.current_capacity_mah, Some(2240));
        assert_eq!(device.battery.full_charge_capacity_mah, Some(4479));
        assert_eq!(device.battery.design_capacity_mah, Some(5100));
        assert_eq!(device.adapter.watts, Some(67));
        assert_eq!(device.adapter.charging_watts, Some(24.0));
        assert_eq!(device.battery.temperature_c, Some(25.0));
    }

    #[test]
    fn manufacture_date_decoder_rejects_future_dates() {
        assert_eq!(decode_manufacture_date("54083070212402"), None);
    }

    #[test]
    fn parses_ideviceinfo_kv() {
        let data = parse_ideviceinfo_kv(
            "BatteryCurrentCapacity: 51\nBatteryIsCharging: true\nSerial: XYZ\n",
        );
        assert_eq!(first_i64(&data, &["BatteryCurrentCapacity"]), Some(51));
        assert_eq!(first_bool(&data, &["BatteryIsCharging"]), Some(true));
        assert_eq!(first_string(&data, &["Serial"]).as_deref(), Some("XYZ"));
    }

    #[test]
    fn parses_ios_diagnostics_plist_returns_ioregistry() {
        let registry = parse_ios_diagnostics_plist(SMART_BATTERY_PLIST).unwrap();
        assert_eq!(json_i64(registry.get("CurrentCapacity")), Some(14));
        let battery_data = registry.get("BatteryData").unwrap().as_object().unwrap();
        assert_eq!(json_i64(battery_data.get("CycleCount")), Some(155));
    }

    #[test]
    fn ios_diagnostics_uses_mah_capacity_fields() {
        let registry = parse_ios_diagnostics_plist(SMART_BATTERY_PLIST).unwrap();
        let data = parse_ideviceinfo_kv("BatteryCurrentCapacity: 14\nBatteryIsCharging: true\n");
        let mut device = build_ios_report(&data, Some("Chloe's iPhone"), Some("udid1"), None);
        apply_ios_smart_battery_diagnostics(&mut device, &registry);

        assert_eq!(device.battery.percent, Some(14));
        assert_eq!(device.time_remaining.as_deref(), Some("1:34 until full"));
        assert_eq!(device.battery.current_capacity_mah, Some(520));
        assert_eq!(device.battery.full_charge_capacity_mah, Some(3710));
        assert_eq!(device.battery.design_capacity_mah, Some(3652));
        assert_eq!(device.battery.health_percent, Some(100.0));
        assert_eq!(device.battery.cycle_count, Some(155));
        assert_eq!(device.battery.voltage_mv, Some(3915));
        assert_eq!(device.battery.amperage_ma, Some(2973));
        assert_eq!(device.battery.temperature_c, Some(22.8));
        assert_eq!(device.adapter.watts, Some(15));
        assert_eq!(device.adapter.charging_watts, Some(11.6));
        assert_eq!(device.adapter.name.as_deref(), Some("pd charger"));
    }
}
