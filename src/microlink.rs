use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use crate::{app_error, AppResult};

const MAX_DESCRIPTOR_STEPS: usize = 10_000;
const MAX_DESCRIPTOR_USAGES: usize = 2_048;
const MAX_BLOB_READ_DURATION: Duration = Duration::from_secs(30);

pub const ACK: u8 = 254;
pub const NAK: u8 = 253;
pub const STOP: u8 = 247;
pub const INTER_PACKET_TIMEOUT_MS: u64 = 1000;
pub const FLETCHER_CHECKSUM_SIZE: usize = 2;
pub const MICROLINK_HEADER_SIZE: usize = 8;
pub const DEFAULT_ROW_SIZE: usize = 8;
pub const DEFAULT_SERIAL_DELAY_MS: u64 = 180;
pub const HIGH_SPEED_SERIAL_DELAY_MS: u64 = 30;
pub const LOW_SERIAL_BAUD_RATE: u32 = 9600;
pub const HIGH_SERIAL_BAUD_RATE: u32 = 57_600;
pub const HIGH_SERIAL_ROW_SIZE: usize = 224;
pub const SUPPORTED_MICROLINK_VERSIONS: &[u8] = &[10, 20];

pub trait DeviceTranslator {
    fn open_device(&mut self) -> AppResult<()>;
    fn close_device(&mut self) -> AppResult<()>;
    fn is_device_open(&self) -> bool;
    fn read_row(&mut self) -> AppResult<Row>;
    fn is_microlink_supported(&self) -> bool;
    fn write_single_byte_command(&mut self, command: u8) -> AppResult<bool>;
    fn write_multi_byte_message(&mut self, message: &MultiByteMessage) -> AppResult<bool>;
    fn delay_between_write_and_read_ms(&self) -> u64;
    fn device_path(&self) -> Option<&Path> {
        None
    }
}

impl<T: DeviceTranslator + ?Sized> DeviceTranslator for Box<T> {
    fn open_device(&mut self) -> AppResult<()> {
        (**self).open_device()
    }

    fn close_device(&mut self) -> AppResult<()> {
        (**self).close_device()
    }

    fn is_device_open(&self) -> bool {
        (**self).is_device_open()
    }

    fn read_row(&mut self) -> AppResult<Row> {
        (**self).read_row()
    }

    fn is_microlink_supported(&self) -> bool {
        (**self).is_microlink_supported()
    }

    fn write_single_byte_command(&mut self, command: u8) -> AppResult<bool> {
        (**self).write_single_byte_command(command)
    }

    fn write_multi_byte_message(&mut self, message: &MultiByteMessage) -> AppResult<bool> {
        (**self).write_multi_byte_message(message)
    }

    fn delay_between_write_and_read_ms(&self) -> u64 {
        (**self).delay_between_write_and_read_ms()
    }

    fn device_path(&self) -> Option<&Path> {
        (**self).device_path()
    }
}

#[derive(Debug)]
pub struct BufferedDeviceTranslator<T> {
    inner: T,
    pending_rows: VecDeque<Row>,
}

impl<T> BufferedDeviceTranslator<T> {
    pub fn new(inner: T) -> Self {
        Self {
            inner,
            pending_rows: VecDeque::new(),
        }
    }

    pub fn with_pending_rows(inner: T, rows: Vec<Row>) -> Self {
        Self {
            inner,
            pending_rows: rows.into(),
        }
    }

    pub fn push_row(&mut self, row: Row) {
        self.pending_rows.push_back(row);
    }

    pub fn into_inner(self) -> T {
        self.inner
    }
}

impl<T: DeviceTranslator> DeviceTranslator for BufferedDeviceTranslator<T> {
    fn open_device(&mut self) -> AppResult<()> {
        self.inner.open_device()
    }

    fn close_device(&mut self) -> AppResult<()> {
        self.inner.close_device()
    }

    fn is_device_open(&self) -> bool {
        self.inner.is_device_open()
    }

    fn read_row(&mut self) -> AppResult<Row> {
        if let Some(row) = self.pending_rows.pop_front() {
            Ok(row)
        } else {
            self.inner.read_row()
        }
    }

    fn is_microlink_supported(&self) -> bool {
        self.inner.is_microlink_supported()
    }

    fn write_single_byte_command(&mut self, command: u8) -> AppResult<bool> {
        self.inner.write_single_byte_command(command)
    }

    fn write_multi_byte_message(&mut self, message: &MultiByteMessage) -> AppResult<bool> {
        self.inner.write_multi_byte_message(message)
    }

    fn delay_between_write_and_read_ms(&self) -> u64 {
        self.inner.delay_between_write_and_read_ms()
    }

    fn device_path(&self) -> Option<&Path> {
        self.inner.device_path()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobReadOptions {
    pub supported_versions: Vec<u8>,
    pub require_descriptor: bool,
    pub max_rows: usize,
}

impl Default for BlobReadOptions {
    fn default() -> Self {
        Self {
            supported_versions: SUPPORTED_MICROLINK_VERSIONS.to_vec(),
            require_descriptor: true,
            max_rows: usize::from(u8::MAX),
        }
    }
}

#[derive(Debug)]
pub struct MicroLinkBlobReader<T> {
    translator: T,
    options: BlobReadOptions,
}

impl<T: DeviceTranslator> MicroLinkBlobReader<T> {
    pub fn new(translator: T) -> Self {
        Self::with_options(translator, BlobReadOptions::default())
    }

    pub fn with_options(translator: T, options: BlobReadOptions) -> Self {
        Self {
            translator,
            options,
        }
    }

    pub fn translator(&self) -> &T {
        &self.translator
    }

    pub fn translator_mut(&mut self) -> &mut T {
        &mut self.translator
    }

    pub fn into_inner(self) -> T {
        self.translator
    }

    pub fn read_blob(&mut self) -> AppResult<Blob> {
        if !self.translator.is_microlink_supported() {
            return Err(app_error("translator does not support microlink"));
        }

        if !self.translator.is_device_open() {
            self.translator.open_device()?;
        }

        let first = self.read_valid_row()?;
        if first.number != 0 {
            self.send_nak_best_effort();
            return Err(app_error("microlink blob must start with row 0"));
        }

        let row0 = match Row0::parse(first) {
            Ok(row0) => row0,
            Err(err) => {
                self.send_nak_best_effort();
                return Err(err);
            }
        };
        if let Err(err) = self.validate_row0(&row0) {
            self.send_nak_best_effort();
            return Err(err);
        }

        let mut blob = Blob::default();
        if !blob.init(row0) {
            self.send_nak_best_effort();
            return Err(app_error("failed to initialize microlink blob"));
        }

        let row_count = blob
            .row0()
            .map(|row0| row0.number_of_rows)
            .unwrap_or_default();
        if row_count > self.options.max_rows {
            self.send_nak_best_effort();
            return Err(app_error(format!(
                "microlink blob row count {row_count} exceeds limit {}",
                self.options.max_rows
            )));
        }
        if row_count == 1 {
            return Ok(blob);
        }

        self.send_ack()?;
        let deadline = Instant::now()
            .checked_add(MAX_BLOB_READ_DURATION)
            .unwrap_or_else(Instant::now);
        let max_iterations = row_count.saturating_mul(2).max(4);

        for expected_row in (1usize..).take(max_iterations) {
            if Instant::now() >= deadline {
                self.send_nak_best_effort();
                return Err(app_error("microlink blob read exceeded total deadline"));
            }

            let row = self.read_valid_row()?;
            if row.number == 0 {
                self.send_nak_best_effort();
                return Err(app_error("unexpected row 0 while reading microlink blob"));
            }
            if usize::from(row.number) != expected_row {
                self.send_nak_best_effort();
                return Err(app_error(format!(
                    "unexpected microlink row {} (expected {expected_row})",
                    row.number
                )));
            }

            if !blob.set_row(row.clone()) {
                self.send_nak_best_effort();
                return Err(app_error(format!(
                    "microlink row {} is outside the current blob",
                    row.number
                )));
            }

            if blob.is_last_row(&row) {
                if blob.rows().iter().any(Option::is_none) {
                    self.send_nak_best_effort();
                    return Err(app_error("microlink blob is missing intermediate rows"));
                }
                return Ok(blob);
            }

            self.send_ack()?;
        }

        self.send_nak_best_effort();
        Err(app_error(
            "microlink blob read exceeded row iteration limit",
        ))
    }

    fn read_valid_row(&mut self) -> AppResult<Row> {
        let row = self.translator.read_row()?;
        if !row.is_valid() {
            self.send_nak_best_effort();
            return Err(app_error("microlink row checksum is invalid"));
        }
        Ok(row)
    }

    fn validate_row0(&self, row0: &Row0) -> AppResult<()> {
        if !self
            .options
            .supported_versions
            .contains(&row0.microlink_version)
        {
            return Err(app_error(format!(
                "microlink version {} is not supported",
                row0.microlink_version
            )));
        }
        if self.options.require_descriptor && !row0.descriptor_present() {
            return Err(app_error("microlink row 0 has no descriptor"));
        }
        Ok(())
    }

    fn send_ack(&mut self) -> AppResult<()> {
        if self.translator.write_single_byte_command(ACK)? {
            self.sleep_after_translator_write();
            Ok(())
        } else {
            Err(app_error("translator refused microlink ACK"))
        }
    }

    fn sleep_after_translator_write(&self) {
        let delay_ms = self.translator.delay_between_write_and_read_ms();
        if delay_ms > 0 {
            thread::sleep(Duration::from_millis(delay_ms));
        }
    }

    fn send_nak_best_effort(&mut self) {
        let _ = self.translator.write_single_byte_command(NAK);
    }
}

#[derive(Debug)]
pub struct SerialStreamTranslator<T> {
    stream: T,
    row_size: usize,
    device_open: bool,
    baud_rate: u32,
    delay_between_write_and_read_ms: u64,
}

impl<T: Read + Write> SerialStreamTranslator<T> {
    pub fn new(stream: T, baud_rate: u32, delay_override_ms: Option<u64>) -> Self {
        Self {
            stream,
            row_size: DEFAULT_ROW_SIZE,
            device_open: false,
            baud_rate,
            delay_between_write_and_read_ms: delay_override_ms.unwrap_or(DEFAULT_SERIAL_DELAY_MS),
        }
    }

    pub fn from_open_stream(stream: T, baud_rate: u32, delay_override_ms: Option<u64>) -> Self {
        let mut translator = Self::new(stream, baud_rate, delay_override_ms);
        translator.device_open = true;
        translator
    }

    pub fn row_size(&self) -> usize {
        self.row_size
    }

    pub fn baud_rate(&self) -> u32 {
        self.baud_rate
    }

    pub fn into_inner(self) -> T {
        self.stream
    }

    fn update_delay_for_current_link(&mut self) {
        if self.baud_rate >= HIGH_SERIAL_BAUD_RATE && self.row_size >= HIGH_SERIAL_ROW_SIZE {
            self.delay_between_write_and_read_ms = HIGH_SPEED_SERIAL_DELAY_MS;
        }
    }
}

impl<T: Read + Write> DeviceTranslator for SerialStreamTranslator<T> {
    fn open_device(&mut self) -> AppResult<()> {
        self.device_open = true;
        Ok(())
    }

    fn close_device(&mut self) -> AppResult<()> {
        self.device_open = false;
        Ok(())
    }

    fn is_device_open(&self) -> bool {
        self.device_open
    }

    fn read_row(&mut self) -> AppResult<Row> {
        if !self.device_open {
            return Err(app_error("serial microlink device is not open"));
        }

        let row = read_serial_row_from(&mut self.stream, &mut self.row_size)?;
        self.update_delay_for_current_link();
        Ok(row)
    }

    fn is_microlink_supported(&self) -> bool {
        true
    }

    fn write_single_byte_command(&mut self, command: u8) -> AppResult<bool> {
        if !self.device_open {
            return Ok(false);
        }

        write_single_byte_command(&mut self.stream, command)?;
        Ok(true)
    }

    fn write_multi_byte_message(&mut self, message: &MultiByteMessage) -> AppResult<bool> {
        if !self.device_open {
            return Ok(false);
        }

        write_multi_byte_message(&mut self.stream, message)?;
        Ok(true)
    }

    fn delay_between_write_and_read_ms(&self) -> u64 {
        self.delay_between_write_and_read_ms
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolId {
    MicroLinkSerial = 1,
    SimpleSignaling = 2,
    MicroLinkUsb = 4,
    UpsLinkUsb = 5,
    UpsLinkSerial = 6,
    UpsLinkUsbAlternate = 7,
}

impl ProtocolId {
    pub fn from_raw(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::MicroLinkSerial),
            2 => Some(Self::SimpleSignaling),
            4 => Some(Self::MicroLinkUsb),
            5 => Some(Self::UpsLinkUsb),
            6 => Some(Self::UpsLinkSerial),
            7 => Some(Self::UpsLinkUsbAlternate),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub number: u8,
    raw: Vec<u8>,
    valid: bool,
}

impl Row {
    pub fn parse(raw: &[u8]) -> AppResult<Self> {
        if raw.len() < 3 {
            return Err(app_error("microlink row is too short"));
        }

        let number = raw[0];
        Ok(Self {
            number,
            raw: raw.to_vec(),
            valid: verify_checksum(raw),
        })
    }

    pub fn from_data(number: u8, data: &[u8]) -> Self {
        let mut raw = Vec::with_capacity(data.len() + 3);
        raw.push(number);
        raw.extend_from_slice(data);
        raw.extend_from_slice(&calc_checksum(&raw).unwrap_or([0, 0]));
        Self {
            number,
            raw,
            valid: true,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.valid
    }

    pub fn raw(&self) -> &[u8] {
        &self.raw
    }

    pub fn data_only(&self) -> &[u8] {
        if !self.valid {
            return &[];
        }
        &self.raw[1..self.raw.len() - 2]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row0 {
    pub row: Row,
    pub microlink_version: u8,
    pub row_size: usize,
    pub number_of_rows: usize,
    pub series_id: u16,
    pub series_data_version: u8,
    pub flags: u8,
    pub descriptor_parsing_version: Option<u8>,
    pub described_data_pointer: Option<u16>,
}

impl Row0 {
    pub const AUTHENTICATION_REQUIRED: u8 = 0x01;
    pub const IMPLICIT_STUFFING: u8 = 0x02;
    pub const DESCRIPTOR_PRESENT: u8 = 0x08;
    pub const FIRMWARE_UPDATE_NEEDED: u8 = 0x10;

    pub fn parse(row: Row) -> AppResult<Self> {
        if !row.is_valid() {
            return Err(app_error("row 0 checksum is invalid"));
        }
        if row.number != 0 {
            return Err(app_error("row 0 must have row number 0"));
        }

        let data = row.data_only();
        if data.len() < 8 {
            return Err(app_error("row 0 data is shorter than the microlink header"));
        }

        let microlink_version = data[0];
        let row_size = usize::from(data[1]);
        let number_of_rows = usize::from(data[2]);
        let series_id = u16::from(data[3]) << 8 | u16::from(data[4]);
        let series_data_version = data[5];
        let flags = data[6];
        let descriptor_present = flags & Self::DESCRIPTOR_PRESENT != 0;
        let descriptor_parsing_version = if descriptor_present && data.len() >= 12 {
            Some(data[8])
        } else {
            None
        };
        let described_data_pointer = if descriptor_present && data.len() >= 12 {
            Some(u16::from(data[10]) << 8 | u16::from(data[11]))
        } else {
            None
        };

        Ok(Self {
            row,
            microlink_version,
            row_size,
            number_of_rows,
            series_id,
            series_data_version,
            flags,
            descriptor_parsing_version,
            described_data_pointer,
        })
    }

    pub fn authentication_required(&self) -> bool {
        self.flags & Self::AUTHENTICATION_REQUIRED != 0
    }

    pub fn implicit_stuffing_used(&self) -> bool {
        self.flags & Self::IMPLICIT_STUFFING != 0
    }

    pub fn descriptor_present(&self) -> bool {
        self.flags & Self::DESCRIPTOR_PRESENT != 0
    }

    pub fn firmware_update_needed(&self) -> bool {
        self.flags & Self::FIRMWARE_UPDATE_NEEDED != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Blob {
    rows: Vec<Option<Row>>,
    row0: Option<Row0>,
    initialized: bool,
}

impl Blob {
    pub fn init(&mut self, row0: Row0) -> bool {
        if row0.number_of_rows == 0 {
            return false;
        }

        self.rows = vec![None; row0.number_of_rows];
        self.rows[0] = Some(row0.row.clone());
        self.row0 = Some(row0);
        self.initialized = true;
        true
    }

    pub fn set_row(&mut self, row: Row) -> bool {
        if !self.initialized {
            return false;
        }

        let index = usize::from(row.number);
        if index >= self.rows.len() {
            return false;
        }

        self.rows[index] = Some(row);
        true
    }

    pub fn is_last_row(&self, row: &Row) -> bool {
        usize::from(row.number) + 1 == self.rows.len()
    }

    pub fn rows(&self) -> &[Option<Row>] {
        &self.rows
    }

    pub fn row0(&self) -> Option<&Row0> {
        self.row0.as_ref()
    }

    pub fn copy_device_descriptor(&self) -> Option<Vec<u8>> {
        let row0 = self.row0.as_ref()?;
        self.copy_device_descriptor_range(0, row0.number_of_rows * row0.row_size)
    }

    pub fn copy_device_descriptor_range(&self, offset: usize, length: usize) -> Option<Vec<u8>> {
        if !self.initialized || length == 0 {
            return None;
        }

        let row0 = self.row0.as_ref()?;
        let row_size = row0.row_size;
        let max_index = row0.number_of_rows.checked_mul(row_size)?.checked_sub(1)?;
        if offset.checked_add(length.checked_sub(1)?)? > max_index {
            return None;
        }

        let mut out = Vec::with_capacity(length);
        let mut remaining = length;
        let mut row_index = offset / row_size;
        let mut row_offset = offset % row_size;

        while remaining > 0 {
            let end = std::cmp::min(row_size, row_offset + remaining);
            let row_data = match self.rows.get(row_index)? {
                Some(row) if row.is_valid() => row.data_only(),
                _ => return None,
            };

            if row_data.len() < end {
                return None;
            }

            out.extend_from_slice(&row_data[row_offset..end]);
            remaining -= end - row_offset;
            row_index += 1;
            row_offset = 0;
        }

        Some(out)
    }

    pub fn microlink_header(&self) -> Option<Vec<u8>> {
        self.copy_device_descriptor_range(0, 8)
    }

    pub fn described_data_offset(&self) -> Option<usize> {
        let row0 = self.row0.as_ref()?;
        if !row0.descriptor_present() {
            return None;
        }
        let pointer = self.copy_device_descriptor_range(10, 2)?;
        Some(usize::from(pointer[0]) * row0.row_size + usize::from(pointer[1]))
    }
}

pub const FQUN_MODEL_NAME: &str = "2:4.9.44";
pub const FQUN_SERIAL_NUMBER: &str = "2:4.9.40";
pub const FQUN_RUNTIME_REMAINING: &str = "2:4.5.9F";
pub const FQUN_BATTERY_CAPACITY: &str = "2:4.5.20";
pub const FQUN_BATTERY_VOLTAGE: &str = "2:4.5.18";
pub const FQUN_OUTPUT_LOAD_PERCENT: &str = "2:4.7.28";
pub const FQUN_ENERGY_USAGE: &str = "2:4.7.4B";
pub const FQUN_UPS_STATUS: &str = "2:4.A";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptorUsage {
    pub fqun: String,
    pub id: u8,
    pub offset: usize,
    pub row_size: usize,
    pub size: usize,
    pub bitmask: Option<Vec<u8>>,
    pub default_value: Option<Vec<u8>>,
    pub max_value: Option<Vec<u8>>,
    pub min_value: Option<Vec<u8>>,
}

impl DescriptorUsage {
    fn new(path: &str, id: u8, offset: isize, row_size: usize) -> AppResult<Self> {
        Ok(Self {
            fqun: format!("{path}{id:X}"),
            id,
            offset: usize::try_from(offset)
                .map_err(|_| app_error("negative descriptor usage offset"))?,
            row_size,
            size: 2,
            bitmask: None,
            default_value: None,
            max_value: None,
            min_value: None,
        })
    }

    pub fn read_value(&self, blob: &Blob) -> Option<Vec<u8>> {
        blob.copy_device_descriptor_range(self.offset, self.size)
    }

    pub fn row_number(&self) -> usize {
        self.offset / self.row_size
    }

    pub fn row_offset(&self) -> usize {
        self.offset % self.row_size
    }

    pub fn matches_fqun(&self, fqun: &str) -> bool {
        self.fqun.eq_ignore_ascii_case(fqun)
    }
}

pub fn parse_device_descriptor_usages(blob: &Blob) -> AppResult<Vec<DescriptorUsage>> {
    let row0 = blob
        .row0()
        .ok_or_else(|| app_error("microlink blob has no row 0"))?;
    if row0.descriptor_parsing_version != Some(1) {
        return Err(app_error(format!(
            "unsupported microlink descriptor parsing version {:?}",
            row0.descriptor_parsing_version
        )));
    }

    let descriptor = blob
        .copy_device_descriptor()
        .ok_or_else(|| app_error("microlink device descriptor is unavailable"))?;
    let described_data_offset = blob
        .described_data_offset()
        .ok_or_else(|| app_error("microlink described data offset is unavailable"))?;

    DescriptorParser::new(
        &descriptor,
        MICROLINK_HEADER_SIZE + 4,
        described_data_offset,
        row0.row_size,
        row0.implicit_stuffing_used(),
    )
    .parse()
}

fn find_descriptor_usage<'a>(
    usages: &'a [DescriptorUsage],
    fqun: &str,
) -> Option<&'a DescriptorUsage> {
    usages.iter().find(|usage| usage.matches_fqun(fqun))
}

pub fn descriptor_string_value(
    blob: &Blob,
    usages: &[DescriptorUsage],
    fqun: &str,
) -> Option<String> {
    let usage = find_descriptor_usage(usages, fqun)?;
    let bytes = usage.read_value(blob)?;
    let value = String::from_utf8_lossy(&bytes)
        .trim_matches(char::from(0))
        .trim()
        .to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

pub fn descriptor_unsigned_value(
    blob: &Blob,
    usages: &[DescriptorUsage],
    fqun: &str,
) -> Option<u64> {
    let usage = find_descriptor_usage(usages, fqun)?;
    unsigned_be(&usage.read_value(blob)?)
}

pub fn descriptor_bpi_value(
    blob: &Blob,
    usages: &[DescriptorUsage],
    fqun: &str,
    binary_point: u8,
) -> Option<f64> {
    let raw = descriptor_unsigned_value(blob, usages, fqun)?;
    let divisor = 1u64.checked_shl(u32::from(binary_point))?;
    Some(raw as f64 / divisor as f64)
}

fn unsigned_be(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    Some(
        bytes
            .iter()
            .fold(0u64, |value, byte| (value << 8) | u64::from(*byte)),
    )
}

struct DescriptorParser<'a> {
    descriptor: &'a [u8],
    descriptor_offset: usize,
    usage_offset: isize,
    row_size: usize,
    implicit_stuffing_used: bool,
    current_usage: Option<DescriptorUsage>,
    current_usage_index: Option<usize>,
    previous_usage: Option<DescriptorUsage>,
    previous_usage_index: Option<usize>,
    atomic_usage_indices: Vec<usize>,
    atomic_described_start: isize,
    is_atomic: bool,
    end_descriptor: bool,
    steps: usize,
}

impl<'a> DescriptorParser<'a> {
    fn new(
        descriptor: &'a [u8],
        descriptor_offset: usize,
        usage_offset: usize,
        row_size: usize,
        implicit_stuffing_used: bool,
    ) -> Self {
        Self {
            descriptor,
            descriptor_offset,
            usage_offset: usage_offset as isize,
            row_size,
            implicit_stuffing_used,
            current_usage: None,
            current_usage_index: None,
            previous_usage: None,
            previous_usage_index: None,
            atomic_usage_indices: Vec::new(),
            atomic_described_start: 0,
            is_atomic: false,
            end_descriptor: false,
            steps: 0,
        }
    }

    fn parse(mut self) -> AppResult<Vec<DescriptorUsage>> {
        let mut usages = Vec::new();
        self.parse_elements(0, String::new(), &mut usages)?;
        if !self.end_descriptor {
            return Err(app_error(
                "microlink device descriptor did not contain an END_DESCRIPTOR operator",
            ));
        }
        if self.current_usage.is_some() {
            self.previous_usage = self.current_usage.clone();
            self.previous_usage_index = self.current_usage_index;
            self.do_implicit_byte_stuffing(&mut usages)?;
        }
        Ok(usages)
    }

    fn parse_elements(
        &mut self,
        depth: usize,
        path: String,
        usages: &mut Vec<DescriptorUsage>,
    ) -> AppResult<()> {
        if depth >= 40 {
            return Err(app_error("microlink descriptor recursion limit exceeded"));
        }

        let mut skip_next = false;
        let mut value_size = 2usize;
        while self.descriptor_offset < self.descriptor.len() && !self.end_descriptor {
            self.steps = self.steps.saturating_add(1);
            if self.steps > MAX_DESCRIPTOR_STEPS {
                return Err(app_error("microlink descriptor step limit exceeded"));
            }
            let operator = self.descriptor[self.descriptor_offset];
            match operator {
                0xF8 => {
                    self.reject_skip(skip_next, "Namespace")?;
                    self.handle_namespace(depth, &path, usages)?;
                }
                0xFE => {
                    self.reject_skip(skip_next, "Collection")?;
                    self.handle_collection(depth, &path, usages)?;
                }
                0xFD => {
                    self.reject_skip(skip_next, "CollectionArray")?;
                    self.handle_collection_array(depth, &path, usages)?;
                }
                0xF4 => {
                    self.reject_skip(skip_next, "Atomic")?;
                    if self.is_atomic {
                        return Err(app_error("nested microlink atomic descriptor block"));
                    }
                    self.handle_atomic(depth, &path, usages)?;
                }
                0xFF => {
                    self.reject_skip(skip_next, "End")?;
                    return Ok(());
                }
                0xFC => {
                    self.reject_skip(skip_next, "Size")?;
                    value_size = self.handle_size(usages)?;
                }
                0xFB => {
                    self.reject_skip(skip_next, "Bitmask")?;
                    self.handle_bitmask(value_size, usages)?;
                }
                0xFA => {
                    self.reject_skip(skip_next, "Maxmin")?;
                    self.handle_max_min(value_size, usages)?;
                }
                0xF9 => {
                    self.reject_skip(skip_next, "Default")?;
                    self.handle_default(value_size, usages)?;
                }
                0xF7 => {
                    self.reject_skip(skip_next, "Nop")?;
                }
                0xF6 => {
                    self.reject_skip(skip_next, "EndDescriptor")?;
                    self.end_descriptor = true;
                }
                0xF5 => {
                    self.reject_skip(skip_next, "Skip")?;
                    skip_next = true;
                }
                0xE0 => {
                    return Err(app_error(format!(
                        "unsupported microlink descriptor escape operator at offset {}",
                        self.descriptor_offset
                    )));
                }
                0xE2..=0xF3 => {
                    self.reject_skip(skip_next, "Reserved")?;
                }
                usage_id => {
                    self.record_usage(usage_id, &path, skip_next, usages)?;
                    if self.is_atomic {
                        if let Some(index) = self.current_usage_index {
                            self.atomic_usage_indices.push(index);
                        }
                    } else {
                        self.do_implicit_byte_stuffing(usages)?;
                        self.set_current_offset(self.usage_offset, usages)?;
                    }
                    skip_next = false;
                    self.usage_offset += 2;
                    value_size = 2;
                }
            }

            self.descriptor_offset += 1;
        }

        Ok(())
    }

    fn reject_skip(&self, skip_next: bool, operator_name: &str) -> AppResult<()> {
        if skip_next {
            Err(app_error(format!(
                "microlink descriptor SKIP cannot apply to {operator_name} operator"
            )))
        } else {
            Ok(())
        }
    }

    fn operand(&mut self) -> AppResult<u8> {
        self.descriptor_offset = self
            .descriptor_offset
            .checked_add(1)
            .ok_or_else(|| app_error("microlink descriptor offset overflow"))?;
        self.descriptor
            .get(self.descriptor_offset)
            .copied()
            .ok_or_else(|| app_error("microlink descriptor operand is missing"))
    }

    fn advance_to_child(&mut self) -> AppResult<()> {
        self.descriptor_offset = self
            .descriptor_offset
            .checked_add(1)
            .ok_or_else(|| app_error("microlink descriptor offset overflow"))?;
        Ok(())
    }

    fn handle_namespace(
        &mut self,
        depth: usize,
        path: &str,
        usages: &mut Vec<DescriptorUsage>,
    ) -> AppResult<()> {
        let id = self.operand()?;
        let child_path = format!("{path}{id:X}:");
        self.advance_to_child()?;
        self.parse_elements(depth + 1, child_path, usages)
    }

    fn handle_collection(
        &mut self,
        depth: usize,
        path: &str,
        usages: &mut Vec<DescriptorUsage>,
    ) -> AppResult<()> {
        let id = self.operand()?;
        let child_path = format!("{path}{id:X}.");
        self.advance_to_child()?;
        self.parse_elements(depth + 1, child_path, usages)
    }

    fn handle_collection_array(
        &mut self,
        depth: usize,
        path: &str,
        usages: &mut Vec<DescriptorUsage>,
    ) -> AppResult<()> {
        let id = self.operand()?;
        let count = self.operand()?;
        self.advance_to_child()?;
        if count == 0 {
            return self.skip_collection_body(depth + 1);
        }
        let child_start = self.descriptor_offset;
        let collection_path = format!("{path}{id:X}");
        for index in 0..count {
            self.descriptor_offset = child_start;
            let child_path = format!("{collection_path}[{index}].");
            self.parse_elements(depth + 1, child_path, usages)?;
        }
        Ok(())
    }

    fn skip_collection_body(&mut self, depth: usize) -> AppResult<()> {
        if depth >= 40 {
            return Err(app_error("microlink descriptor recursion limit exceeded"));
        }
        let mut value_size = 2usize;
        while self.descriptor_offset < self.descriptor.len() && !self.end_descriptor {
            self.steps = self.steps.saturating_add(1);
            if self.steps > MAX_DESCRIPTOR_STEPS {
                return Err(app_error("microlink descriptor step limit exceeded"));
            }
            match self.descriptor[self.descriptor_offset] {
                0xF8 | 0xFE => {
                    let _ = self.operand()?;
                    self.advance_to_child()?;
                    self.skip_collection_body(depth + 1)?;
                }
                0xFD => {
                    let _ = self.operand()?;
                    let _ = self.operand()?;
                    self.advance_to_child()?;
                    self.skip_collection_body(depth + 1)?;
                }
                0xF4 => {
                    self.advance_to_child()?;
                    self.skip_collection_body(depth + 1)?;
                }
                0xFF => {
                    return Ok(());
                }
                0xF6 => {
                    self.end_descriptor = true;
                    return Ok(());
                }
                0xFC => {
                    value_size = usize::from(self.operand()?);
                }
                0xFB | 0xF9 => {
                    let _ = self.read_operand_bytes(value_size)?;
                }
                0xFA => {
                    let _ = self.read_operand_bytes(value_size)?;
                    let _ = self.read_operand_bytes(value_size)?;
                }
                _ => {
                    value_size = 2;
                }
            }
            self.descriptor_offset += 1;
        }
        Ok(())
    }

    fn handle_atomic(
        &mut self,
        depth: usize,
        path: &str,
        usages: &mut Vec<DescriptorUsage>,
    ) -> AppResult<()> {
        self.is_atomic = true;
        self.atomic_described_start = self.usage_offset;
        self.advance_to_child()?;
        self.parse_elements(depth + 1, path.to_string(), usages)?;
        self.close_atomic(usages)
    }

    fn handle_size(&mut self, usages: &mut [DescriptorUsage]) -> AppResult<usize> {
        let size = usize::from(self.operand()?);
        self.set_current_size(size, usages);
        self.usage_offset += size as isize - 2;
        Ok(size)
    }

    fn handle_bitmask(&mut self, size: usize, usages: &mut [DescriptorUsage]) -> AppResult<()> {
        let bytes = self.read_operand_bytes(size)?;
        if let Some(usage) = self.current_usage.as_mut() {
            usage.bitmask = Some(bytes.clone());
        }
        if let Some(index) = self.current_usage_index {
            usages[index].bitmask = Some(bytes);
        }
        Ok(())
    }

    fn handle_default(&mut self, size: usize, usages: &mut [DescriptorUsage]) -> AppResult<()> {
        let bytes = self.read_operand_bytes(size)?;
        if let Some(usage) = self.current_usage.as_mut() {
            usage.default_value = Some(bytes.clone());
        }
        if let Some(index) = self.current_usage_index {
            usages[index].default_value = Some(bytes);
        }
        Ok(())
    }

    fn handle_max_min(&mut self, size: usize, usages: &mut [DescriptorUsage]) -> AppResult<()> {
        let max_value = self.read_operand_bytes(size)?;
        let min_value = self.read_operand_bytes(size)?;
        if let Some(usage) = self.current_usage.as_mut() {
            usage.max_value = Some(max_value.clone());
            usage.min_value = Some(min_value.clone());
        }
        if let Some(index) = self.current_usage_index {
            usages[index].max_value = Some(max_value);
            usages[index].min_value = Some(min_value);
        }
        Ok(())
    }

    fn read_operand_bytes(&mut self, size: usize) -> AppResult<Vec<u8>> {
        let mut bytes = Vec::with_capacity(size);
        for _ in 0..size {
            bytes.push(self.operand()?);
        }
        Ok(bytes)
    }

    fn record_usage(
        &mut self,
        id: u8,
        path: &str,
        skip: bool,
        usages: &mut Vec<DescriptorUsage>,
    ) -> AppResult<()> {
        if id == 0 || id > 0xDF {
            return Err(app_error(format!(
                "microlink descriptor usage id 0x{id:02X} is invalid"
            )));
        }

        self.previous_usage = self.current_usage.clone();
        self.previous_usage_index = self.current_usage_index;
        let usage = DescriptorUsage::new(path, id, self.usage_offset, self.row_size)?;
        let should_record = !skip && !matches!(id, 1..=3);
        if should_record {
            if usages.len() >= MAX_DESCRIPTOR_USAGES {
                return Err(app_error("microlink descriptor usage limit exceeded"));
            }
            usages.push(usage.clone());
            self.current_usage_index = Some(usages.len() - 1);
        } else {
            self.current_usage_index = None;
        }
        self.current_usage = Some(usage);
        Ok(())
    }

    fn set_current_size(&mut self, size: usize, usages: &mut [DescriptorUsage]) {
        if let Some(usage) = self.current_usage.as_mut() {
            usage.size = size;
        }
        if let Some(index) = self.current_usage_index {
            usages[index].size = size;
        }
    }

    fn set_current_offset(
        &mut self,
        offset: isize,
        usages: &mut [DescriptorUsage],
    ) -> AppResult<()> {
        let offset =
            usize::try_from(offset).map_err(|_| app_error("negative descriptor usage offset"))?;
        if let Some(usage) = self.current_usage.as_mut() {
            usage.offset = offset;
        }
        if let Some(index) = self.current_usage_index {
            usages[index].offset = offset;
        }
        Ok(())
    }

    fn set_previous_offset(
        &mut self,
        offset: isize,
        usages: &mut [DescriptorUsage],
    ) -> AppResult<()> {
        let offset =
            usize::try_from(offset).map_err(|_| app_error("negative descriptor usage offset"))?;
        if let Some(usage) = self.previous_usage.as_mut() {
            usage.offset = offset;
        }
        if let Some(index) = self.previous_usage_index {
            usages[index].offset = offset;
        }
        Ok(())
    }

    fn do_implicit_byte_stuffing(&mut self, usages: &mut [DescriptorUsage]) -> AppResult<()> {
        if !self.implicit_stuffing_used {
            return Ok(());
        }
        let Some(previous) = self.previous_usage.as_ref() else {
            return Ok(());
        };
        if matches!(previous.id, 1..=3) || previous.size > 8 || previous.size > self.row_size {
            return Ok(());
        }

        let remaining = self.row_size as isize - (previous.offset % self.row_size) as isize;
        if remaining < previous.size as isize {
            self.usage_offset += remaining;
            self.set_previous_offset(previous.offset as isize + remaining, usages)?;
        }
        Ok(())
    }

    fn close_atomic(&mut self, usages: &mut [DescriptorUsage]) -> AppResult<()> {
        if self.previous_usage.is_some() {
            let remaining =
                self.row_size as isize - (self.atomic_described_start % self.row_size as isize);
            let atomic_size = self.usage_offset - self.atomic_described_start;
            if remaining < atomic_size {
                for index in &self.atomic_usage_indices {
                    usages[*index].offset =
                        usize::try_from(usages[*index].offset as isize + remaining)
                            .map_err(|_| app_error("negative atomic descriptor usage offset"))?;
                }
                self.usage_offset += remaining;
            }
        }

        self.is_atomic = false;
        self.atomic_described_start = 0;
        self.atomic_usage_indices.clear();
        Ok(())
    }
}

pub fn fletcher_mod255_sums(bytes: &[u8]) -> (u8, u8) {
    let mut sum1: u16 = 0;
    let mut sum2: u16 = 0;

    for byte in bytes {
        sum1 = (sum1 + u16::from(*byte)) % 255;
        sum2 = (sum2 + sum1) % 255;
    }

    (sum1 as u8, sum2 as u8)
}

pub fn calc_checksum(bytes: &[u8]) -> Option<[u8; 2]> {
    if bytes.is_empty() {
        return None;
    }

    let (sum1, sum2) = fletcher_mod255_sums(bytes);
    let check0 = !((u16::from(sum1) + u16::from(sum2)) % 255) as u8;
    let check1 = !((u16::from(check0) + u16::from(sum1)) % 255) as u8;
    Some([check0, check1])
}

pub fn verify_checksum(bytes: &[u8]) -> bool {
    fletcher_mod255_sums(bytes) == (0, 0)
}

pub fn read_serial_row_from<R: Read>(reader: &mut R, row_size: &mut usize) -> AppResult<Row> {
    let row_number = read_exact_byte(reader)?;
    let raw = if row_number == 0 {
        let mut header = vec![0u8; 11];
        header[0] = row_number;
        reader.read_exact(&mut header[1..])?;
        *row_size = usize::from(header[2]);

        let full_len = row_size
            .checked_add(3)
            .ok_or_else(|| app_error("serial microlink row size overflow"))?;
        if full_len > header.len() {
            header.resize(full_len, 0);
            reader.read_exact(&mut header[11..])?;
        }
        header
    } else {
        let full_len = row_size
            .checked_add(3)
            .ok_or_else(|| app_error("serial microlink row size overflow"))?;
        let mut row = vec![0u8; full_len];
        row[0] = row_number;
        reader.read_exact(&mut row[1..])?;
        row
    };

    if row_number == 0 && raw.len() < 11 {
        return Err(app_error("serial microlink row 0 header is too short"));
    }

    Row::parse(&raw)
}

pub fn parse_usb_report(report: &[u8], row_length: &mut usize) -> AppResult<Row> {
    if report.len() < 10 {
        return Err(app_error("USB microlink report is too short"));
    }

    let row_number = report[1];
    if row_number == 0 {
        *row_length = usize::from(report[3]);
    }

    let row_len = row_length
        .checked_add(3)
        .ok_or_else(|| app_error("USB microlink row length overflow"))?;
    let end = 1usize
        .checked_add(row_len)
        .ok_or_else(|| app_error("USB microlink report length overflow"))?;
    if report.len() < end {
        return Err(app_error(
            "USB microlink report does not contain a complete row",
        ));
    }

    Row::parse(&report[1..end])
}

pub fn write_single_byte_command<W: Write>(writer: &mut W, command: u8) -> AppResult<()> {
    writer.write_all(&[command])?;
    Ok(())
}

pub fn write_multi_byte_message<W: Write>(
    writer: &mut W,
    message: &MultiByteMessage,
) -> AppResult<()> {
    writer.write_all(message.message())?;
    Ok(())
}

fn read_exact_byte<R: Read>(reader: &mut R) -> AppResult<u8> {
    let mut byte = [0u8; 1];
    reader.read_exact(&mut byte)?;
    Ok(byte[0])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiByteMessage {
    row_number: u8,
    start_byte: u8,
    data_bytes: Vec<u8>,
    generated_message: Vec<u8>,
}

impl MultiByteMessage {
    pub fn new(row_number: u8, start_byte: u8, data_bytes: &[u8]) -> AppResult<Self> {
        let mut message = Vec::with_capacity(data_bytes.len() + 5);
        message.push(row_number);
        message.push(start_byte);
        message.push(u8::try_from(data_bytes.len()).map_err(|_| {
            app_error("microlink multi-byte message payload must be at most 255 bytes")
        })?);
        message.extend_from_slice(data_bytes);
        let checksum = calc_checksum(&message)
            .ok_or_else(|| app_error("microlink multi-byte message checksum failed"))?;
        message.extend_from_slice(&checksum);

        Ok(Self {
            row_number,
            start_byte,
            data_bytes: data_bytes.to_vec(),
            generated_message: message,
        })
    }

    pub fn row_number(&self) -> u8 {
        self.row_number
    }

    pub fn start_byte(&self) -> u8 {
        self.start_byte
    }

    pub fn data_bytes(&self) -> &[u8] {
        &self.data_bytes
    }

    pub fn message(&self) -> &[u8] {
        &self.generated_message
    }

    pub fn compare(&self, row: &Row) -> bool {
        if row.number != self.row_number || !row.is_valid() {
            return false;
        }

        let start = usize::from(self.start_byte);
        let end = start + self.data_bytes.len();
        row.data_only()
            .get(start..end)
            .map(|slice| slice == self.data_bytes.as_slice())
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicroLinkSetMessage {
    messages: Vec<MultiByteMessage>,
    next_index: usize,
}

impl MicroLinkSetMessage {
    pub fn new(
        starting_row_number: u8,
        starting_byte: u8,
        data_bytes: &[u8],
        row_length: u8,
    ) -> AppResult<Self> {
        if data_bytes.is_empty() || row_length == 0 || starting_byte >= row_length {
            return Err(app_error("invalid microlink set message parameters"));
        }

        let mut messages = Vec::new();
        let mut remaining = data_bytes.len();
        let mut row_number = starting_row_number;
        let mut start_byte = starting_byte;
        let mut offset = 0usize;
        let row_length = usize::from(row_length);

        while remaining > 0 {
            let start = usize::from(start_byte);
            let chunk_len = if remaining + start > row_length {
                row_length - start
            } else {
                remaining
            };
            let chunk = &data_bytes[offset..offset + chunk_len];
            messages.push(MultiByteMessage::new(row_number, start_byte, chunk)?);

            row_number = row_number
                .checked_add(1)
                .ok_or_else(|| app_error("microlink set message row number overflow"))?;
            start_byte = 0;
            remaining -= chunk_len;
            offset += chunk_len;
        }

        Ok(Self {
            messages,
            next_index: 0,
        })
    }

    pub fn messages(&self) -> &[MultiByteMessage] {
        &self.messages
    }

    pub fn has_next_message(&self) -> bool {
        self.next_index < self.messages.len()
    }

    pub fn next_message(&mut self) -> Option<&MultiByteMessage> {
        let message = self.messages.get(self.next_index)?;
        self.next_index += 1;
        Some(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct RecordingTranslator {
        rows: std::collections::VecDeque<Row>,
        commands: Vec<u8>,
        multi_byte_messages: Vec<Vec<u8>>,
        open: bool,
        supported: bool,
    }

    impl RecordingTranslator {
        fn new(rows: Vec<Row>) -> Self {
            Self {
                rows: rows.into(),
                commands: Vec::new(),
                multi_byte_messages: Vec::new(),
                open: false,
                supported: true,
            }
        }
    }

    impl DeviceTranslator for RecordingTranslator {
        fn open_device(&mut self) -> AppResult<()> {
            self.open = true;
            Ok(())
        }

        fn close_device(&mut self) -> AppResult<()> {
            self.open = false;
            Ok(())
        }

        fn is_device_open(&self) -> bool {
            self.open
        }

        fn read_row(&mut self) -> AppResult<Row> {
            if !self.open {
                return Err(app_error("recording translator is closed"));
            }
            self.rows
                .pop_front()
                .ok_or_else(|| app_error("recording translator has no more rows"))
        }

        fn is_microlink_supported(&self) -> bool {
            self.supported
        }

        fn write_single_byte_command(&mut self, command: u8) -> AppResult<bool> {
            if !self.open {
                return Ok(false);
            }
            self.commands.push(command);
            Ok(true)
        }

        fn write_multi_byte_message(&mut self, message: &MultiByteMessage) -> AppResult<bool> {
            if !self.open {
                return Ok(false);
            }
            self.multi_byte_messages.push(message.message().to_vec());
            Ok(true)
        }

        fn delay_between_write_and_read_ms(&self) -> u64 {
            0
        }
    }

    fn descriptor_row0(number_of_rows: u8) -> Row {
        Row::from_data(
            0,
            &[10, 12, number_of_rows, 0x12, 0x34, 5, 8, 0, 1, 0, 0, 8],
        )
    }

    #[test]
    fn computes_fletcher_mod255_sums() {
        assert_eq!(fletcher_mod255_sums(&[1, 2, 3]), (6, 10));
    }

    #[test]
    fn calculates_checksum_that_verifies_full_row() {
        let mut row = vec![1, 2, 3];
        row.extend_from_slice(&calc_checksum(&row).unwrap());
        assert!(verify_checksum(&row));
    }

    #[test]
    fn parses_valid_row_data_without_row_number_or_checksum() {
        let row = Row::from_data(7, &[1, 2, 3]);
        assert_eq!(row.number, 7);
        assert!(row.is_valid());
        assert_eq!(row.data_only(), &[1, 2, 3]);
        assert!(verify_checksum(row.raw()));
    }

    #[test]
    fn parses_row0_header() {
        let row0 = Row0::parse(Row::from_data(
            0,
            &[1, 12, 2, 0x12, 0x34, 5, 8, 0, 2, 0, 0, 8],
        ))
        .unwrap();

        assert_eq!(row0.microlink_version, 1);
        assert_eq!(row0.row_size, 12);
        assert_eq!(row0.number_of_rows, 2);
        assert_eq!(row0.series_id, 0x1234);
        assert!(row0.descriptor_present());
        assert_eq!(row0.descriptor_parsing_version, Some(2));
        assert_eq!(row0.described_data_pointer, Some(8));
    }

    #[test]
    fn blob_copies_descriptor_across_rows() {
        let row0 = Row0::parse(Row::from_data(
            0,
            &[1, 12, 2, 0x12, 0x34, 5, 8, 0, 2, 0, 0, 8],
        ))
        .unwrap();
        let mut blob = Blob::default();
        assert!(blob.init(row0));
        assert!(blob.set_row(Row::from_data(
            1,
            &[9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20]
        )));

        assert_eq!(
            blob.copy_device_descriptor_range(10, 4).unwrap(),
            vec![0, 8, 9, 10]
        );
        assert_eq!(blob.described_data_offset(), Some(8));
    }

    #[test]
    fn parses_descriptor_usages_and_reads_described_data() {
        let mut row0_data = vec![10, 32, 2, 0x12, 0x34, 5, 8, 0, 1, 0, 1, 0];
        row0_data.extend_from_slice(&[
            0xF8, 0x02, 0xFE, 0x04, 0xFE, 0x09, 0x44, 0xFC, 0x08, 0xFF, 0xFF, 0xFF, 0xF6,
        ]);
        row0_data.resize(32, 0);
        let row0 = Row0::parse(Row::from_data(0, &row0_data)).unwrap();
        let mut blob = Blob::default();
        assert!(blob.init(row0));

        let mut row1_data = vec![0; 32];
        row1_data[0..8].copy_from_slice(b"SmartUPS");
        assert!(blob.set_row(Row::from_data(1, &row1_data)));

        let usages = parse_device_descriptor_usages(&blob).unwrap();

        assert_eq!(usages.len(), 1);
        assert_eq!(usages[0].fqun, FQUN_MODEL_NAME);
        assert_eq!(usages[0].offset, 32);
        assert_eq!(usages[0].size, 8);
        assert_eq!(
            descriptor_string_value(&blob, &usages, FQUN_MODEL_NAME),
            Some("SmartUPS".to_string())
        );
    }

    #[test]
    fn blob_reader_reads_rows_and_acks_nonfinal_rows() {
        let translator = RecordingTranslator::new(vec![
            descriptor_row0(3),
            Row::from_data(1, &[9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20]),
            Row::from_data(2, &[21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32]),
        ]);
        let mut reader = MicroLinkBlobReader::new(translator);

        let blob = reader.read_blob().unwrap();

        assert_eq!(blob.row0().unwrap().microlink_version, 10);
        assert_eq!(blob.rows().iter().filter(|row| row.is_some()).count(), 3);
        assert_eq!(reader.translator().commands, vec![ACK, ACK]);
    }

    #[test]
    fn blob_reader_rejects_unsupported_row0_version() {
        let translator = RecordingTranslator::new(vec![Row::from_data(
            0,
            &[1, 12, 1, 0x12, 0x34, 5, 8, 0, 1, 0, 0, 8],
        )]);
        let mut reader = MicroLinkBlobReader::new(translator);

        let err = reader.read_blob().unwrap_err().to_string();

        assert!(err.contains("version 1"));
        assert_eq!(reader.translator().commands, vec![NAK]);
    }

    #[test]
    fn blob_reader_rejects_invalid_checksum() {
        let mut raw = descriptor_row0(1).raw().to_vec();
        let last = raw.len() - 1;
        raw[last] ^= 0x01;
        let invalid_row = Row::parse(&raw).unwrap();
        let translator = RecordingTranslator::new(vec![invalid_row]);
        let mut reader = MicroLinkBlobReader::new(translator);

        let err = reader.read_blob().unwrap_err().to_string();

        assert!(err.contains("checksum"));
        assert_eq!(reader.translator().commands, vec![NAK]);
    }

    #[test]
    fn generates_multi_byte_message_with_checksum() {
        let message = MultiByteMessage::new(3, 4, &[0xAA, 0xBB]).unwrap();
        assert_eq!(&message.message()[0..5], &[3, 4, 2, 0xAA, 0xBB]);
        assert!(verify_checksum(message.message()));

        let row = Row::from_data(3, &[0, 0, 0, 0, 0xAA, 0xBB, 0]);
        assert!(message.compare(&row));
    }

    #[test]
    fn splits_set_message_across_rows() {
        let set = MicroLinkSetMessage::new(2, 10, &[1, 2, 3, 4, 5], 12).unwrap();
        assert_eq!(set.messages().len(), 2);
        assert_eq!(set.messages()[0].row_number(), 2);
        assert_eq!(set.messages()[0].start_byte(), 10);
        assert_eq!(set.messages()[0].data_bytes(), &[1, 2]);
        assert_eq!(set.messages()[1].row_number(), 3);
        assert_eq!(set.messages()[1].start_byte(), 0);
        assert_eq!(set.messages()[1].data_bytes(), &[3, 4, 5]);
    }

    #[test]
    fn reads_serial_row0_and_updates_row_size() {
        let row0 = Row::from_data(0, &[1, 12, 2, 0x12, 0x34, 5, 8, 0, 2, 0, 0, 8]);
        let mut input = std::io::Cursor::new(row0.raw().to_vec());
        let mut row_size = 8;

        let parsed = read_serial_row_from(&mut input, &mut row_size).unwrap();
        assert!(parsed.is_valid());
        assert_eq!(parsed.number, 0);
        assert_eq!(row_size, 12);
    }

    #[test]
    fn parses_usb_report_with_leading_report_byte() {
        let row0 = Row::from_data(0, &[1, 12, 2, 0x12, 0x34, 5, 8, 0, 2, 0, 0, 8]);
        let mut report = vec![0x00];
        report.extend_from_slice(row0.raw());
        let mut row_length = 8;

        let parsed = parse_usb_report(&report, &mut row_length).unwrap();
        assert!(parsed.is_valid());
        assert_eq!(parsed.number, 0);
        assert_eq!(row_length, 12);
    }

    #[test]
    fn writes_protocol_commands_and_messages() {
        let mut output = Vec::new();
        write_single_byte_command(&mut output, ACK).unwrap();
        let message = MultiByteMessage::new(1, 0, &[7, 8]).unwrap();
        write_multi_byte_message(&mut output, &message).unwrap();

        assert_eq!(output[0], ACK);
        assert_eq!(&output[1..4], &[1, 0, 2]);
        assert!(verify_checksum(&output[1..]));
    }

    #[test]
    fn serial_stream_translator_tracks_open_state_and_rw() {
        let row0 = Row::from_data(0, &[1, 12, 2, 0x12, 0x34, 5, 8, 0, 2, 0, 0, 8]);
        let cursor = std::io::Cursor::new(row0.raw().to_vec());
        let mut translator = SerialStreamTranslator::new(cursor, LOW_SERIAL_BAUD_RATE, Some(55));

        assert!(!translator.is_device_open());
        assert!(!translator.write_single_byte_command(NAK).unwrap());
        assert_eq!(translator.delay_between_write_and_read_ms(), 55);

        translator.open_device().unwrap();
        assert!(translator.is_device_open());
        let parsed = translator.read_row().unwrap();
        assert_eq!(parsed.number, 0);
        assert_eq!(translator.row_size(), 12);

        let message = MultiByteMessage::new(1, 0, &[7, 8]).unwrap();
        assert!(translator.write_single_byte_command(NAK).unwrap());
        assert!(translator.write_multi_byte_message(&message).unwrap());

        let output = translator.into_inner().into_inner();
        assert_eq!(output[row0.raw().len()], NAK);
        assert_eq!(
            &output[row0.raw().len() + 1..row0.raw().len() + 4],
            &[1, 0, 2]
        );
    }

    #[test]
    fn serial_stream_translator_uses_fast_delay_for_large_high_speed_rows() {
        let mut data = vec![1, 224, 1, 0x12, 0x34, 5, 0, 0];
        data.resize(224, 0);
        let row0 = Row::from_data(0, &data);
        let cursor = std::io::Cursor::new(row0.raw().to_vec());
        let mut translator =
            SerialStreamTranslator::from_open_stream(cursor, HIGH_SERIAL_BAUD_RATE, None);

        translator.read_row().unwrap();

        assert_eq!(translator.row_size(), 224);
        assert_eq!(
            translator.delay_between_write_and_read_ms(),
            HIGH_SPEED_SERIAL_DELAY_MS
        );
    }

    #[test]
    fn blob_rejects_missing_rows_and_repeated_nonfinal_rows() {
        let row0 = Row0::parse(descriptor_row0(3)).unwrap();
        let mut incomplete = Blob::default();
        assert!(incomplete.init(row0));
        assert!(incomplete.set_row(Row::from_data(2, &[21; 12])));
        assert!(incomplete.copy_device_descriptor_range(12, 12).is_none());

        let looping = RecordingTranslator::new(vec![
            descriptor_row0(3),
            Row::from_data(1, &[1; 12]),
            Row::from_data(1, &[1; 12]),
            Row::from_data(2, &[2; 12]),
        ]);
        let mut reader = MicroLinkBlobReader::new(looping);
        let err = reader
            .read_blob()
            .expect_err("repeated row 1 should fail")
            .to_string();
        assert!(err.contains("unexpected microlink row 1"));
    }

    #[test]
    fn descriptor_parser_skips_zero_count_collection_array_and_bounds_expansion() {
        // CollectionArray(id=1, count=0) [Namespace(2), usage=0x44, End, End], usage=0x20, EndDescriptor
        let skip_bytes = [0xFD, 0x01, 0x00, 0xF8, 0x02, 0x44, 0xFF, 0xFF, 0x20, 0xF6];
        let row0_header = [10, 32, 2, 0x12, 0x34, 5, 8, 0, 1, 0, 1, 0];
        let mut full_row0 = vec![0u8; 32];
        full_row0[..row0_header.len()].copy_from_slice(&row0_header);
        full_row0[12..12 + skip_bytes.len()].copy_from_slice(&skip_bytes);
        let row0 = Row0::parse(Row::from_data(0, &full_row0)).unwrap();
        let mut blob = Blob::default();
        assert!(blob.init(row0));
        assert!(blob.set_row(Row::from_data(1, &[0u8; 32])));

        let usages = parse_device_descriptor_usages(&blob).expect("parse zero-count array");
        assert_eq!(usages.len(), 1);
        assert_eq!(usages[0].fqun, "20");

        // Nested CollectionArray(count=200) x CollectionArray(count=200) hits step/usage limit
        let mut bomb_row0 = vec![0u8; 32];
        bomb_row0[..row0_header.len()].copy_from_slice(&row0_header);
        let bomb_bytes = [0xFD, 0x01, 200, 0xFD, 0x02, 200, 0x20, 0xFF, 0xFF, 0xF6];
        bomb_row0[12..12 + bomb_bytes.len()].copy_from_slice(&bomb_bytes);
        let bomb_r0 = Row0::parse(Row::from_data(0, &bomb_row0)).unwrap();
        let mut bomb_blob = Blob::default();
        assert!(bomb_blob.init(bomb_r0));
        assert!(bomb_blob.set_row(Row::from_data(1, &[0u8; 32])));
        assert!(parse_device_descriptor_usages(&bomb_blob).is_err());
    }
}
