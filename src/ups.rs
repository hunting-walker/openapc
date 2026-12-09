use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::microlink::{
    descriptor_bpi_value, descriptor_string_value, descriptor_unsigned_value,
    parse_device_descriptor_usages, Blob, DeviceTranslator, MicroLinkBlobReader,
    FQUN_BATTERY_CAPACITY, FQUN_BATTERY_VOLTAGE, FQUN_ENERGY_USAGE, FQUN_MODEL_NAME,
    FQUN_OUTPUT_LOAD_PERCENT, FQUN_RUNTIME_REMAINING, FQUN_SERIAL_NUMBER, FQUN_UPS_STATUS, NAK,
};
use crate::{app_error, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineState {
    Online,
    OnBattery,
    Unknown,
}

impl fmt::Display for LineState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LineState::Online => "online",
            LineState::OnBattery => "on_battery",
            LineState::Unknown => "unknown",
        })
    }
}

impl LineState {
    pub fn parse(value: &str) -> AppResult<Self> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "online" | "line" | "utility" => Ok(Self::Online),
            "on_battery" | "battery" | "battery_power" => Ok(Self::OnBattery),
            "unknown" => Ok(Self::Unknown),
            _ => Err(app_error("expected line state online/on_battery/unknown")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UpsSnapshot {
    pub line_state: LineState,
    pub battery_capacity_percent: Option<u8>,
    pub battery_voltage_volts: Option<f64>,
    pub runtime_remaining_secs: Option<u64>,
    pub load_percent: Option<u8>,
    pub energy_kwh: Option<f64>,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub raw_status: Option<String>,
}

impl Default for UpsSnapshot {
    fn default() -> Self {
        Self {
            line_state: LineState::Online,
            battery_capacity_percent: Some(100),
            battery_voltage_volts: None,
            runtime_remaining_secs: None,
            load_percent: None,
            energy_kwh: None,
            model: None,
            serial: None,
            raw_status: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub struct DeviceConflictProcess {
    pub pid: u32,
    pub process_name: String,
    pub device_path: String,
}

pub fn should_ignore_conflict_process(pid: u32, process_name: &str, self_pid: u32) -> bool {
    pid == self_pid || process_name.trim() == "openapc-upsctl"
}

pub fn normalize_device_conflicts(
    mut conflicts: Vec<DeviceConflictProcess>,
) -> Vec<DeviceConflictProcess> {
    conflicts.sort_by(|left, right| {
        left.pid
            .cmp(&right.pid)
            .then_with(|| left.device_path.cmp(&right.device_path))
            .then_with(|| left.process_name.cmp(&right.process_name))
    });
    conflicts.dedup_by_key(|conflict| conflict.pid);
    conflicts.sort_by(|left, right| {
        left.process_name
            .cmp(&right.process_name)
            .then_with(|| left.pid.cmp(&right.pid))
            .then_with(|| left.device_path.cmp(&right.device_path))
    });
    conflicts
}

pub fn format_device_conflict_message(
    device_path: &str,
    conflicts: &[DeviceConflictProcess],
) -> String {
    let list = conflicts
        .iter()
        .map(|conflict| {
            if conflict.device_path == device_path {
                format!("{} (pid {})", conflict.process_name, conflict.pid)
            } else {
                format!(
                    "{} (pid {}) on {}",
                    conflict.process_name, conflict.pid, conflict.device_path
                )
            }
        })
        .collect::<Vec<_>>()
        .join(", ");

    if conflicts
        .iter()
        .any(|conflict| conflict.process_name.eq_ignore_ascii_case("upowerd"))
    {
        format!(
            "UPS device {device_path} is also open in another process: {list}. UPower can treat this UPS as a system battery and trigger automatic desktop suspend/hibernate or leave HID status stale; disable UPower handling for this UPS or mask system sleep targets."
        )
    } else {
        format!(
            "UPS device {device_path} is also open in another process: {list}. Concurrent UPS access can cause stale status or conflicting power actions."
        )
    }
}

pub fn format_device_conflict_resolved_message(device_path: &str) -> String {
    format!("UPS device {device_path} is no longer shared with other processes")
}

pub fn detect_device_conflicts(device_path: &Path) -> Vec<DeviceConflictProcess> {
    #[cfg(target_os = "linux")]
    {
        crate::linux::find_device_conflicts(device_path)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = device_path;
        Vec::new()
    }
}

pub trait UpsDriver {
    fn name(&self) -> &str;
    fn snapshot(&mut self) -> AppResult<UpsSnapshot>;

    fn device_path(&self) -> Option<&Path> {
        None
    }

    fn device_conflicts(&self) -> Vec<DeviceConflictProcess> {
        let Some(path) = self.device_path() else {
            return Vec::new();
        };
        detect_device_conflicts(path)
    }

    fn schedule_power_off(&mut self, _delay_secs: u64) -> AppResult<()> {
        Err(app_error(format!(
            "{} UPS driver does not support UPS output control",
            self.name()
        )))
    }
}

impl<T: UpsDriver + ?Sized> UpsDriver for Box<T> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
        (**self).snapshot()
    }

    fn device_path(&self) -> Option<&Path> {
        (**self).device_path()
    }

    fn device_conflicts(&self) -> Vec<DeviceConflictProcess> {
        (**self).device_conflicts()
    }

    fn schedule_power_off(&mut self, delay_secs: u64) -> AppResult<()> {
        (**self).schedule_power_off(delay_secs)
    }
}

#[derive(Debug, Clone)]
pub struct MockUpsDriver {
    state_file: Option<PathBuf>,
    fallback: UpsSnapshot,
}

impl MockUpsDriver {
    pub fn new(state_file: Option<PathBuf>) -> Self {
        Self {
            state_file,
            fallback: UpsSnapshot::default(),
        }
    }
}

impl UpsDriver for MockUpsDriver {
    fn name(&self) -> &str {
        "mock"
    }

    fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
        let Some(path) = &self.state_file else {
            return Ok(self.fallback.clone());
        };

        let contents = fs::read_to_string(path)?;
        parse_snapshot(&contents)
    }
}

#[derive(Debug)]
pub struct MicroLinkUpsDriver<T> {
    name: String,
    reader: MicroLinkBlobReader<T>,
    request_blob_each_snapshot: bool,
    pending_blob: bool,
    device_path: Option<PathBuf>,
}

impl<T: DeviceTranslator> MicroLinkUpsDriver<T> {
    pub fn new(name: impl Into<String>, translator: T) -> Self {
        Self {
            name: name.into(),
            reader: MicroLinkBlobReader::new(translator),
            request_blob_each_snapshot: true,
            pending_blob: false,
            device_path: None,
        }
    }

    pub fn with_device_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.device_path = Some(path.into());
        self
    }

    pub fn without_blob_request(mut self) -> Self {
        self.request_blob_each_snapshot = false;
        self
    }

    pub fn with_pending_blob(mut self) -> Self {
        self.pending_blob = true;
        self
    }

    pub fn reader(&self) -> &MicroLinkBlobReader<T> {
        &self.reader
    }

    fn request_blob(&mut self) -> AppResult<()> {
        let delay_ms = {
            let translator = self.reader.translator_mut();
            if !translator.is_device_open() {
                translator.open_device()?;
            }
            if !translator.write_single_byte_command(NAK)? {
                return Err(app_error("translator refused microlink blob request"));
            }
            translator.delay_between_write_and_read_ms()
        };
        sleep_after_link_write(delay_ms);
        Ok(())
    }
}

fn sleep_after_link_write(delay_ms: u64) {
    if delay_ms > 0 {
        thread::sleep(Duration::from_millis(delay_ms));
    }
}

impl<T: DeviceTranslator> UpsDriver for MicroLinkUpsDriver<T> {
    fn name(&self) -> &str {
        &self.name
    }

    fn device_path(&self) -> Option<&Path> {
        self.device_path
            .as_deref()
            .or_else(|| self.reader.translator().device_path())
    }

    fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
        if self.pending_blob {
            self.pending_blob = false;
        } else if self.request_blob_each_snapshot {
            self.request_blob()?;
        }
        let blob = self.reader.read_blob()?;
        Ok(snapshot_from_microlink_blob(&blob))
    }
}

pub fn snapshot_from_microlink_blob(blob: &Blob) -> UpsSnapshot {
    let row0 = blob.row0();
    let usages = parse_device_descriptor_usages(blob).unwrap_or_default();
    let status_value = descriptor_unsigned_value(blob, &usages, FQUN_UPS_STATUS);

    UpsSnapshot {
        line_state: status_value
            .map(line_state_from_status)
            .unwrap_or(LineState::Unknown),
        battery_capacity_percent: descriptor_bpi_value(blob, &usages, FQUN_BATTERY_CAPACITY, 9)
            .and_then(percent_from_float),
        battery_voltage_volts: descriptor_decimal_value(blob, &usages, FQUN_BATTERY_VOLTAGE, 2),
        runtime_remaining_secs: descriptor_unsigned_value(blob, &usages, FQUN_RUNTIME_REMAINING),
        load_percent: descriptor_bpi_value(blob, &usages, FQUN_OUTPUT_LOAD_PERCENT, 8)
            .and_then(percent_from_float),
        energy_kwh: descriptor_unsigned_value(blob, &usages, FQUN_ENERGY_USAGE)
            .map(|value| value as f64 / 1000.0),
        model: descriptor_string_value(blob, &usages, FQUN_MODEL_NAME),
        serial: descriptor_string_value(blob, &usages, FQUN_SERIAL_NUMBER),
        raw_status: Some(microlink_raw_status(row0, usages.len(), status_value)),
    }
}

fn line_state_from_status(value: u64) -> LineState {
    let on_battery = value & (1 << 2) != 0 || value & 0x10 != 0;
    let online = value & (1 << 1) != 0 || value & 0x08 != 0;
    if on_battery {
        LineState::OnBattery
    } else if online {
        LineState::Online
    } else {
        LineState::Unknown
    }
}

fn percent_from_float(value: f64) -> Option<u8> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value.round().clamp(0.0, 100.0) as u8)
}

fn descriptor_decimal_value(
    blob: &Blob,
    usages: &[crate::microlink::DescriptorUsage],
    fqun: &str,
    decimal_places: u32,
) -> Option<f64> {
    let raw = descriptor_unsigned_value(blob, usages, fqun)?;
    let divisor = 10u64.checked_pow(decimal_places)?;
    Some(raw as f64 / divisor as f64)
}

fn microlink_raw_status(
    row0: Option<&crate::microlink::Row0>,
    usage_count: usize,
    status_value: Option<u64>,
) -> String {
    match row0 {
        Some(row0) => format!(
            "microlink_version={} series_id=0x{:04X} series_data_version={} rows={} row_size={} usages={} status={}",
            row0.microlink_version,
            row0.series_id,
            row0.series_data_version,
            row0.number_of_rows,
            row0.row_size,
            usage_count,
            status_value
                .map(|value| format!("0x{value:X}"))
                .unwrap_or_else(|| "unknown".to_string())
        ),
        None => format!("microlink rows=unknown usages={usage_count} status=unknown"),
    }
}

pub fn parse_snapshot(contents: &str) -> AppResult<UpsSnapshot> {
    let mut snapshot = UpsSnapshot::default();

    for (index, raw_line) in contents.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }

        let Some((raw_key, raw_value)) = line.split_once('=') else {
            return Err(app_error(format!(
                "invalid UPS state line {}: expected key=value",
                index + 1
            )));
        };

        let key = raw_key.trim().to_ascii_lowercase().replace('-', "_");
        let value = raw_value.trim().trim_matches('"');
        match key.as_str() {
            "line_state" | "state" => snapshot.line_state = LineState::parse(value)?,
            "on_battery" => {
                snapshot.line_state = if parse_bool(value)? {
                    LineState::OnBattery
                } else {
                    LineState::Online
                };
            }
            "battery_capacity_percent" | "battery_percent" | "capacity" => {
                snapshot.battery_capacity_percent = Some(parse_percent(value)?)
            }
            "battery_voltage_volts" | "battery_voltage" | "voltage" => {
                snapshot.battery_voltage_volts = Some(parse_non_negative_float(value)?)
            }
            "runtime_remaining_secs" | "runtime_secs" | "runtime" => {
                snapshot.runtime_remaining_secs = Some(value.parse::<u64>()?)
            }
            "load_percent" | "load" => snapshot.load_percent = Some(parse_percent(value)?),
            "energy_kwh" | "energy_usage_kwh" | "energy" => {
                snapshot.energy_kwh = Some(parse_non_negative_float(value)?)
            }
            "model" => snapshot.model = non_empty_string(value),
            "serial" | "serial_number" => snapshot.serial = non_empty_string(value),
            "raw_status" | "status" => snapshot.raw_status = non_empty_string(value),
            _ => {}
        }
    }

    Ok(snapshot)
}

fn non_empty_string(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn parse_percent(value: &str) -> AppResult<u8> {
    let parsed = value.parse::<u8>()?;
    if parsed > 100 {
        return Err(app_error("percent must be between 0 and 100"));
    }
    Ok(parsed)
}

fn parse_non_negative_float(value: &str) -> AppResult<f64> {
    let parsed = value.parse::<f64>()?;
    if !parsed.is_finite() || parsed < 0.0 {
        return Err(app_error("value must be a non-negative finite number"));
    }
    Ok(parsed)
}

fn parse_bool(value: &str) -> AppResult<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(app_error("expected boolean value")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mock_snapshot() {
        let snapshot = parse_snapshot(
            r#"
            line_state = on_battery
            battery_capacity_percent = 12
            battery_voltage = 27.4
            runtime_remaining_secs = 90
            load_percent = 40
            energy_kwh = 0.17
            model = Back-UPS
            "#,
        )
        .unwrap();

        assert_eq!(snapshot.line_state, LineState::OnBattery);
        assert_eq!(snapshot.battery_capacity_percent, Some(12));
        assert_eq!(snapshot.battery_voltage_volts, Some(27.4));
        assert_eq!(snapshot.runtime_remaining_secs, Some(90));
        assert_eq!(snapshot.load_percent, Some(40));
        assert_eq!(snapshot.energy_kwh, Some(0.17));
        assert_eq!(snapshot.model, Some("Back-UPS".to_string()));
    }

    #[test]
    fn parses_microlink_snapshot_from_descriptor_blob() {
        let blob = snapshot_blob(0x0002);

        let snapshot = snapshot_from_microlink_blob(&blob);

        assert_eq!(snapshot.line_state, LineState::Online);
        assert_eq!(snapshot.battery_capacity_percent, Some(75));
        assert_eq!(snapshot.runtime_remaining_secs, Some(600));
        assert_eq!(snapshot.load_percent, Some(42));
        assert_eq!(snapshot.model, Some("SmartUPS".to_string()));
        assert_eq!(snapshot.serial, Some("SER12345".to_string()));
        assert!(snapshot.raw_status.unwrap().contains("status=0x2"));
    }

    #[test]
    fn maps_microlink_status_bits_to_line_state() {
        assert_eq!(line_state_from_status(0x0002), LineState::Online);
        assert_eq!(line_state_from_status(0x0004), LineState::OnBattery);
        assert_eq!(line_state_from_status(0x0010), LineState::OnBattery);
        assert_eq!(line_state_from_status(0x0000), LineState::Unknown);
    }

    #[test]
    fn ignores_self_and_short_lived_upsctl_but_keeps_duplicate_agent() {
        assert!(should_ignore_conflict_process(42, "openapc-agent", 42));
        assert!(should_ignore_conflict_process(99, "openapc-upsctl", 42));
        assert!(!should_ignore_conflict_process(99, "openapc-agent", 42));
        assert!(!should_ignore_conflict_process(100, "upowerd", 42));
    }

    #[test]
    fn normalizes_and_formats_device_conflict_messages() {
        let normalized = normalize_device_conflicts(vec![
            DeviceConflictProcess {
                pid: 200,
                process_name: "upowerd".to_string(),
                device_path: "/dev/usb/hiddev0".to_string(),
            },
            DeviceConflictProcess {
                pid: 200,
                process_name: "upowerd".to_string(),
                device_path: "/dev/hidraw0".to_string(),
            },
            DeviceConflictProcess {
                pid: 150,
                process_name: "apcupsd".to_string(),
                device_path: "/dev/hidraw0".to_string(),
            },
        ]);
        assert_eq!(normalized.len(), 2);
        assert_eq!(normalized[0].process_name, "apcupsd");
        assert_eq!(normalized[1].process_name, "upowerd");

        let upower_msg = format_device_conflict_message("/dev/usb/hiddev0", &normalized);
        assert!(upower_msg.contains("apcupsd (pid 150) on /dev/hidraw0"));
        assert!(upower_msg.contains("upowerd (pid 200)"));
        assert!(upower_msg.contains("UPower can treat this UPS as a system battery"));
        assert!(upower_msg.contains("suspend/hibernate"));

        let generic_msg = format_device_conflict_message("/dev/usb/hiddev0", &normalized[..1]);
        assert!(generic_msg.contains("apcupsd (pid 150) on /dev/hidraw0"));
        assert!(generic_msg.contains("Concurrent UPS access"));

        assert_eq!(
            format_device_conflict_resolved_message("/dev/usb/hiddev0"),
            "UPS device /dev/usb/hiddev0 is no longer shared with other processes"
        );
    }

    fn snapshot_blob(status: u16) -> Blob {
        let mut row0_data = vec![10, 64, 2, 0x12, 0x34, 5, 8, 0, 1, 0, 1, 0];
        row0_data.extend_from_slice(&[
            0xF8, 0x02, 0xFE, 0x04, 0xFE, 0x09, 0x44, 0xFC, 0x08, 0x40, 0xFC, 0x08, 0xFF, 0xFE,
            0x05, 0x9F, 0xFC, 0x04, 0x20, 0xFC, 0x02, 0xFF, 0xFE, 0x07, 0x28, 0xFC, 0x02, 0xFF,
            0x0A, 0xFC, 0x02, 0xFF, 0xFF, 0xF6,
        ]);
        row0_data.resize(64, 0);

        let row0 =
            crate::microlink::Row0::parse(crate::microlink::Row::from_data(0, &row0_data)).unwrap();
        let mut blob = Blob::default();
        assert!(blob.init(row0));

        let mut row1_data = vec![0; 64];
        row1_data[0..8].copy_from_slice(b"SmartUPS");
        row1_data[8..16].copy_from_slice(b"SER12345");
        row1_data[16..20].copy_from_slice(&600u32.to_be_bytes());
        row1_data[20..22].copy_from_slice(&(75u16 * 512).to_be_bytes());
        row1_data[22..24].copy_from_slice(&(42u16 * 256).to_be_bytes());
        row1_data[24..26].copy_from_slice(&status.to_be_bytes());
        assert!(blob.set_row(crate::microlink::Row::from_data(1, &row1_data)));
        blob
    }
}
