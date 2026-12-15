use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::ups::{LineState, UpsDriver, UpsSnapshot};
use crate::{app_error, AppResult};

pub const UPSLINK_SERIAL_BAUD_RATE: u32 = 2400;
pub const UPSLINK_WRITE_DELAY_MS: u64 = 50;
pub const UPSLINK_READ_TIMEOUT_MS: u64 = 4000;
const MAX_UPSLINK_RESPONSE_BYTES: usize = 1024;

const SMART_MODE_COMMAND: &str = "Y";
const SMART_MODE_RESPONSE: &str = "SM";
const MODEL_COMMAND: &str = "\x01";
const SERIAL_COMMAND: &str = "n";
const STATUS_COMMAND: &str = "Q";
const RUNTIME_REMAINING_COMMAND: &str = "j";
const BATTERY_CAPACITY_COMMAND: &str = "f";
const BATTERY_VOLTAGE_COMMAND: &str = "B";
const OUTPUT_LOAD_COMMAND: &str = "P";

#[derive(Debug)]
pub struct UpsLinkDriver<T> {
    name: String,
    stream: T,
    write_delay_ms: u64,
    response_timeout_ms: u64,
    smart_mode_checked: bool,
    device_path: Option<PathBuf>,
    input_flusher: Option<fn(&mut T) -> io::Result<()>>,
}

impl<T: Read + Write> UpsLinkDriver<T> {
    pub fn new(name: impl Into<String>, stream: T) -> Self {
        Self {
            name: name.into(),
            stream,
            write_delay_ms: UPSLINK_WRITE_DELAY_MS,
            response_timeout_ms: UPSLINK_READ_TIMEOUT_MS,
            smart_mode_checked: false,
            device_path: None,
            input_flusher: None,
        }
    }

    pub fn with_device_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.device_path = Some(path.into());
        self
    }

    pub fn with_timing(mut self, write_delay_ms: u64, response_timeout_ms: u64) -> Self {
        self.write_delay_ms = write_delay_ms;
        self.response_timeout_ms = response_timeout_ms;
        self
    }

    pub fn with_input_flusher(mut self, flusher: fn(&mut T) -> io::Result<()>) -> Self {
        self.input_flusher = Some(flusher);
        self
    }

    pub fn stream_mut(&mut self) -> &mut T {
        &mut self.stream
    }

    pub fn probe_smart_mode(&mut self) -> AppResult<()> {
        let response = self.write_and_read(SMART_MODE_COMMAND)?;
        if response == SMART_MODE_RESPONSE {
            self.smart_mode_checked = true;
            Ok(())
        } else {
            Err(app_error(format!(
                "UPSLink smart mode probe returned {response:?}"
            )))
        }
    }

    fn query_optional(&mut self, command: &str) -> Option<String> {
        self.write_and_read(command).ok().and_then(non_empty_string)
    }

    fn flush_stale_input(&mut self) {
        if let Some(flusher) = self.input_flusher {
            let _ = flusher(&mut self.stream);
        }
    }

    fn write_and_read(&mut self, command: &str) -> AppResult<String> {
        self.flush_stale_input();
        for byte in command.as_bytes() {
            self.stream.write_all(&[*byte])?;
            self.stream.flush()?;
            if self.write_delay_ms > 0 {
                thread::sleep(Duration::from_millis(self.write_delay_ms));
            }
        }
        let result = self.read_response();
        if result.is_err() {
            self.flush_stale_input();
        }
        result
    }

    fn read_response(&mut self) -> AppResult<String> {
        let now = Instant::now();
        let deadline = now
            .checked_add(Duration::from_millis(self.response_timeout_ms))
            .ok_or_else(|| app_error("UPSLink response timeout is too large"))?;
        let mut response = Vec::new();
        let mut byte = [0u8; 1];

        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(app_error(format!(
                    "UPSLink response timed out after {} ms",
                    self.response_timeout_ms
                )));
            }
            let remaining = deadline.saturating_duration_since(now);

            match self.stream.read(&mut byte) {
                Ok(0) => return Err(app_error("UPSLink stream closed (EOF)")),
                Ok(_) => {
                    if response.len() >= MAX_UPSLINK_RESPONSE_BYTES {
                        return Err(app_error(format!(
                            "UPSLink response exceeded {MAX_UPSLINK_RESPONSE_BYTES} bytes"
                        )));
                    }
                    response.push(byte[0]);
                    if response.ends_with(b"\r\n") || response.ends_with(b"\n") {
                        return Ok(clean_response(&String::from_utf8_lossy(&response)));
                    }
                }
                Err(err) if is_retryable_read_error(&err) => {
                    thread::sleep(Duration::from_millis(1).min(remaining));
                    continue;
                }
                Err(err) => return Err(Box::new(err)),
            }
        }
    }
}

impl<T: Read + Write> UpsDriver for UpsLinkDriver<T> {
    fn name(&self) -> &str {
        &self.name
    }

    fn device_path(&self) -> Option<&Path> {
        self.device_path.as_deref()
    }

    fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
        if !self.smart_mode_checked {
            self.probe_smart_mode()?;
        }

        let raw_status = match self.write_and_read(STATUS_COMMAND) {
            Ok(response) => match non_empty_string(response) {
                Some(status) => status,
                None => {
                    self.smart_mode_checked = false;
                    return Err(app_error(
                        "UPSLink status command returned an empty or unsupported response",
                    ));
                }
            },
            Err(err) => {
                self.smart_mode_checked = false;
                return Err(err);
            }
        };
        let status_value = parse_hex_value(&raw_status);

        Ok(UpsSnapshot {
            line_state: status_value
                .map(line_state_from_status)
                .unwrap_or(LineState::Unknown),
            battery_capacity_percent: self
                .query_optional(BATTERY_CAPACITY_COMMAND)
                .as_deref()
                .and_then(parse_percent),
            battery_voltage_volts: self
                .query_optional(BATTERY_VOLTAGE_COMMAND)
                .as_deref()
                .and_then(parse_float),
            runtime_remaining_secs: self
                .query_optional(RUNTIME_REMAINING_COMMAND)
                .as_deref()
                .and_then(parse_runtime_secs),
            load_percent: self
                .query_optional(OUTPUT_LOAD_COMMAND)
                .as_deref()
                .and_then(parse_percent),
            energy_kwh: None,
            model: self.query_optional(MODEL_COMMAND),
            serial: self.query_optional(SERIAL_COMMAND),
            raw_status: Some(format!(
                "upslink status={}",
                status_value
                    .map(|value| format!("0x{value:X}"))
                    .unwrap_or(raw_status)
            )),
        })
    }
}

fn is_retryable_read_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

fn clean_response(value: &str) -> String {
    let stripped: String = value
        .chars()
        .filter(|ch| !matches!(ch, '!' | '#' | '$' | '%' | '&' | '+' | '=' | '?' | '|'))
        .filter(|ch| !matches!(ch, '\r' | '\n' | '\0'))
        .collect();
    let stripped = stripped.trim();
    if stripped == "NA" {
        String::new()
    } else {
        stripped.to_string()
    }
}

fn parse_hex_value(value: &str) -> Option<u64> {
    let value = value.trim();
    let value = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .unwrap_or(value);
    u64::from_str_radix(value, 16).ok()
}

fn line_state_from_status(value: u64) -> LineState {
    if value & 0x10 != 0 {
        LineState::OnBattery
    } else if value & 0x08 != 0 {
        LineState::Online
    } else {
        LineState::Unknown
    }
}

fn parse_percent(value: &str) -> Option<u8> {
    let value = parse_numeric_prefix(value)?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value.round().clamp(0.0, 100.0) as u8)
}

fn parse_float(value: &str) -> Option<f64> {
    let parsed = value.trim().parse::<f64>().ok()?;
    parsed.is_finite().then_some(parsed)
}

fn parse_runtime_secs(value: &str) -> Option<u64> {
    let minutes = parse_numeric_prefix(value)?;
    if !minutes.is_finite() || minutes < 0.0 {
        return None;
    }
    Some((minutes * 60.0).round() as u64)
}

fn parse_numeric_prefix(value: &str) -> Option<f64> {
    let value = value.split(':').next().unwrap_or(value).trim();
    value.parse::<f64>().ok()
}

fn non_empty_string(value: String) -> Option<String> {
    if value.trim().is_empty() || value == "NO" {
        None
    } else {
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Debug)]
    struct ScriptedUpsLinkStream {
        scripts: VecDeque<(Vec<u8>, Vec<u8>)>,
        current_write: Vec<u8>,
        pending_read: VecDeque<u8>,
    }

    impl ScriptedUpsLinkStream {
        fn new(scripts: Vec<(&'static str, &'static str)>) -> Self {
            Self {
                scripts: scripts
                    .into_iter()
                    .map(|(command, response)| {
                        (command.as_bytes().to_vec(), response.as_bytes().to_vec())
                    })
                    .collect(),
                current_write: Vec::new(),
                pending_read: VecDeque::new(),
            }
        }
    }

    impl Read for ScriptedUpsLinkStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let Some(byte) = self.pending_read.pop_front() else {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "no scripted response",
                ));
            };
            buf[0] = byte;
            Ok(1)
        }
    }

    impl Write for ScriptedUpsLinkStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.current_write.extend_from_slice(buf);
            if let Some((command, response)) = self.scripts.front() {
                if self.current_write == *command {
                    self.pending_read.extend(response.iter().copied());
                    self.scripts.pop_front();
                    self.current_write.clear();
                }
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn cleans_upslink_responses_like_java_translator() {
        assert_eq!(clean_response("!08\r\n"), "08");
        assert_eq!(clean_response("NA\r\n"), "");
        assert_eq!(clean_response("SER123\0\r\n"), "SER123");
    }

    #[test]
    fn maps_upslink_status_bits() {
        assert_eq!(line_state_from_status(0x08), LineState::Online);
        assert_eq!(line_state_from_status(0x10), LineState::OnBattery);
        assert_eq!(line_state_from_status(0x00), LineState::Unknown);
    }

    #[test]
    fn reads_upslink_snapshot() {
        let stream = ScriptedUpsLinkStream::new(vec![
            ("Y", "SM\r\n"),
            ("Q", "08\r\n"),
            ("f", "075.0\r\n"),
            ("B", "027.4\r\n"),
            ("j", "0010\r\n"),
            ("P", "042.0\r\n"),
            ("\x01", "Smart-UPS 1500\r\n"),
            ("n", "SER12345\r\n"),
        ]);
        let mut driver = UpsLinkDriver::new("upslink-test", stream).with_timing(0, 100);

        let snapshot = driver.snapshot().unwrap();

        assert_eq!(snapshot.line_state, LineState::Online);
        assert_eq!(snapshot.battery_capacity_percent, Some(75));
        assert_eq!(snapshot.battery_voltage_volts, Some(27.4));
        assert_eq!(snapshot.runtime_remaining_secs, Some(600));
        assert_eq!(snapshot.load_percent, Some(42));
        assert_eq!(snapshot.model.as_deref(), Some("Smart-UPS 1500"));
        assert_eq!(snapshot.serial.as_deref(), Some("SER12345"));
        assert_eq!(snapshot.raw_status.as_deref(), Some("upslink status=0x8"));
    }

    #[test]
    fn status_command_timeout_returns_error_and_resets_smart_mode() {
        let stream = ScriptedUpsLinkStream::new(vec![("Y", "SM\r\n")]);
        let mut driver = UpsLinkDriver::new("upslink-test", stream).with_timing(0, 10);

        let err = driver
            .snapshot()
            .expect_err("missing status response should fail snapshot");
        assert!(err.to_string().contains("timed out"));
        assert!(!driver.smart_mode_checked);
    }

    #[test]
    fn empty_status_response_returns_error_and_resets_smart_mode() {
        let stream = ScriptedUpsLinkStream::new(vec![("Y", "SM\r\n"), ("Q", "NA\r\n")]);
        let mut driver = UpsLinkDriver::new("upslink-test", stream).with_timing(0, 50);

        let err = driver
            .snapshot()
            .expect_err("NA/empty status response should fail snapshot");
        assert!(err.to_string().contains("empty"));
        assert!(!driver.smart_mode_checked);
    }

    #[test]
    fn rejects_eof_and_oversized_responses_and_invokes_input_flusher() {
        #[derive(Debug)]
        struct EofStream;
        impl Read for EofStream {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                Ok(0)
            }
        }
        impl Write for EofStream {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let mut eof_driver = UpsLinkDriver::new("eof", EofStream).with_timing(0, 500);
        let err = eof_driver.probe_smart_mode().expect_err("EOF should fail");
        assert!(err.to_string().contains("EOF"));

        let huge_resp = format!("{}\r\n", "A".repeat(MAX_UPSLINK_RESPONSE_BYTES + 16));
        let mut huge_stream = ScriptedUpsLinkStream::new(vec![]);
        huge_stream.pending_read.extend(huge_resp.as_bytes());
        let mut huge_driver = UpsLinkDriver::new("huge", huge_stream).with_timing(0, 500);
        let err = huge_driver
            .read_response()
            .expect_err("oversized response should fail");
        assert!(err.to_string().contains("exceeded"));

        fn clear_pending(stream: &mut ScriptedUpsLinkStream) -> io::Result<()> {
            stream.pending_read.clear();
            Ok(())
        }
        let mut flushed_stream = ScriptedUpsLinkStream::new(vec![("Y", "SM\r\n")]);
        flushed_stream.pending_read.extend(b"99\r\n");
        let mut driver = UpsLinkDriver::new("flushed", flushed_stream)
            .with_timing(0, 100)
            .with_input_flusher(clear_pending);
        driver
            .probe_smart_mode()
            .expect("stale rx cleared before Y");
    }
}
