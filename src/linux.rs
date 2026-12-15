use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::raw::{c_int, c_short, c_uint, c_ulong, c_void};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::microlink::{
    parse_usb_report, BufferedDeviceTranslator, DeviceTranslator, MultiByteMessage, Row,
    SerialStreamTranslator, DEFAULT_SERIAL_DELAY_MS, HIGH_SERIAL_BAUD_RATE, LOW_SERIAL_BAUD_RATE,
    NAK,
};
use crate::ups::{
    normalize_device_conflicts, should_ignore_conflict_process, DeviceConflictProcess, LineState,
    UpsDriver, UpsSnapshot,
};
use crate::upslink::{UpsLinkDriver, UPSLINK_SERIAL_BAUD_RATE};
use crate::{app_error, AppResult};

const NCCS: usize = 32;
const O_NOCTTY: c_int = 0o400;
const TCSANOW: c_int = 0;
const TCIFLUSH: c_int = 0;
const TCIOFLUSH: c_int = 2;
const POLLIN: c_short = 0x0001;
const POLLERR: c_short = 0x0008;
const POLLHUP: c_short = 0x0010;
const POLLNVAL: c_short = 0x0020;

const BRKINT: u32 = 0x0002;
const ICRNL: u32 = 0x0100;
const INPCK: u32 = 0x0010;
const ISTRIP: u32 = 0x0020;
const IXON: u32 = 0x0400;
const IXOFF: u32 = 0x1000;
const IXANY: u32 = 0x0800;
const OPOST: u32 = 0x0001;
const ECHO: u32 = 0x0008;
const ECHONL: u32 = 0x0040;
const ICANON: u32 = 0x0002;
const ISIG: u32 = 0x0001;
const IEXTEN: u32 = 0x8000;
const CSIZE: u32 = 0x0030;
const CS8: u32 = 0x0030;
const CREAD: u32 = 0x0080;
const PARENB: u32 = 0x0100;
const CSTOPB: u32 = 0x0040;
const CLOCAL: u32 = 0x0800;
const CRTSCTS: u32 = 0x8000_0000;
const VTIME: usize = 5;
const VMIN: usize = 6;

const B2400: u32 = 0o0000013;
const B9600: u32 = 0o0000015;
const B57600: u32 = 0o010001;
const B115200: u32 = 0o010002;

const HID_REPORT_ID_FIRST: u32 = 0x0000_0100;
const HID_REPORT_ID_NEXT: u32 = 0x0000_0200;
const HID_REPORT_TYPE_INPUT: u32 = 1;
const HID_REPORT_TYPE_OUTPUT: u32 = 2;
const HID_REPORT_TYPE_FEATURE: u32 = 3;
const HIDIOCGDEVINFO: c_ulong = 0x801c_4803;
const HIDIOCINITREPORT: c_ulong = 0x4805;
const HIDIOCSREPORT: c_ulong = 0x400c_4808;
const HIDIOCGREPORTINFO: c_ulong = 0xc00c_4809;
const HIDIOCGFIELDINFO: c_ulong = 0xc038_480a;
const HIDIOCGUSAGE: c_ulong = 0xc018_480b;
const HIDIOCGUCODE: c_ulong = 0xc018_480d;
const HIDIOCSUSAGE: c_ulong = 0x4018_480c;
const HIDIOCSUSAGES: c_ulong = 0x501c_4814;
const APC_VENDOR_ID: u16 = 0x051d;
const APC_HIDDEV_MICROLINK_USAGE: u32 = 0xff86_00fd;
const APC_HIDDEV_DEFAULT_INPUT_REPORT_ID: u8 = 0x89;
const APC_HIDDEV_DEFAULT_OUTPUT_REPORT_ID: u8 = 0x90;
const APC_HIDDEV_DEFAULT_REPORT_SIZE: usize = 64;
const HIDDEV_MAX_MULTI_USAGES: usize = 1024;
const HID_USAGE_BATTERY_REMAINING_CAPACITY: u32 = 0x0085_0066;
const HID_USAGE_BATTERY_RUNTIME_TO_EMPTY: u32 = 0x0085_0068;
const HID_USAGE_BATTERY_DISCHARGING: u32 = 0x0085_0045;
const HID_USAGE_BATTERY_AC_PRESENT: u32 = 0x0085_00d0;
const HID_USAGE_POWER_PERCENT_LOAD: u32 = 0x0084_0035;
const PC_PATH_BATTERY_VOLTAGE: (u32, u32) = (0x0084_0012, 0x0084_0030);
const PC_PATH_APC_DELAY_BEFORE_SHUTDOWN: (u32, u32) = (0xff86_0005, 0xff86_007d);
const PC_PATH_APC_SHUTDOWN_AFTER_DELAY: (u32, u32) = (0xff86_0005, 0xff86_007c);
const PC_PATH_OUTPUT_APC_DELAY_BEFORE_SHUTDOWN: (u32, u32) = (0x0084_001c, 0xff86_007d);
const PC_PATH_APCGENERAL_DELAY_BEFORE_SHUTDOWN: (u32, u32) = (0xff86_0005, 0x0084_0057);
const PC_PATH_OUTPUT_DELAY_BEFORE_SHUTDOWN: (u32, u32) = (0x0084_001c, 0x0084_0057);
const PC_PATH_APC_SHUTDOWN_DELAY: (u32, u32) = (0x0084_001c, 0xff86_0076);
const PC_PATH_POWERSUMMARY_DELAY_BEFORE_SHUTDOWN: (u32, u32) = (0x0084_0024, 0x0084_0057);

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Termios {
    c_iflag: u32,
    c_oflag: u32,
    c_cflag: u32,
    c_lflag: u32,
    c_line: u8,
    c_cc: [u8; NCCS],
    c_ispeed: u32,
    c_ospeed: u32,
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct HiddevEvent {
    hid: c_uint,
    value: c_int,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct HiddevDevInfo {
    bustype: u32,
    busnum: u32,
    devnum: u32,
    ifnum: u32,
    vendor: i16,
    product: i16,
    version: i16,
    num_applications: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct HiddevReportInfo {
    report_type: u32,
    report_id: u32,
    num_fields: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct HiddevFieldInfo {
    report_type: u32,
    report_id: u32,
    field_index: u32,
    maxusage: u32,
    flags: u32,
    physical: u32,
    logical: u32,
    application: u32,
    logical_minimum: i32,
    logical_maximum: i32,
    physical_minimum: i32,
    physical_maximum: i32,
    unit_exponent: u32,
    unit: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct HiddevUsageRef {
    report_type: u32,
    report_id: u32,
    field_index: u32,
    usage_index: u32,
    usage_code: u32,
    value: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct HiddevUsageRefMulti {
    uref: HiddevUsageRef,
    num_values: u32,
    values: [i32; HIDDEV_MAX_MULTI_USAGES],
}

extern "C" {
    fn tcgetattr(fd: c_int, termios_p: *mut Termios) -> c_int;
    fn tcsetattr(fd: c_int, optional_actions: c_int, termios_p: *const Termios) -> c_int;
    fn cfsetispeed(termios_p: *mut Termios, speed: u32) -> c_int;
    fn cfsetospeed(termios_p: *mut Termios, speed: u32) -> c_int;
    fn tcflush(fd: c_int, queue_selector: c_int) -> c_int;
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
}

#[derive(Debug)]
pub struct LinuxSerialPort {
    file: File,
    original_termios: Option<Termios>,
    read_timeout_ms: c_int,
}

fn poll_fd_readable(fd: RawFd, timeout_ms: c_int) -> io::Result<bool> {
    let mut poll_fd = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    match cvt(unsafe { poll(&mut poll_fd, 1, timeout_ms) })? {
        0 => Ok(false),
        _ => {
            if poll_fd.revents & POLLIN != 0 {
                return Ok(true);
            }
            if poll_fd.revents & (POLLERR | POLLHUP | POLLNVAL) != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "device disconnected or hung up",
                ));
            }
            Ok(false)
        }
    }
}

impl LinuxSerialPort {
    pub fn open(path: impl AsRef<Path>, baud_rate: u32, read_timeout_ms: u64) -> AppResult<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NOCTTY)
            .open(path)?;
        let fd = file.as_raw_fd();
        let original = get_termios(fd)?;
        configure_raw_serial(fd, baud_rate)?;

        Ok(Self {
            file,
            original_termios: Some(original),
            read_timeout_ms: clamp_timeout_ms(read_timeout_ms),
        })
    }

    pub fn flush_input(&self) -> io::Result<()> {
        cvt(unsafe { tcflush(self.file.as_raw_fd(), TCIFLUSH) }).map(|_| ())
    }

    pub fn flush_input_output(&self) -> io::Result<()> {
        cvt(unsafe { tcflush(self.file.as_raw_fd(), TCIOFLUSH) }).map(|_| ())
    }

    fn wait_readable(&self) -> io::Result<bool> {
        poll_fd_readable(self.file.as_raw_fd(), self.read_timeout_ms)
    }
}

impl Read for LinuxSerialPort {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if !self.wait_readable()? {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "serial read timed out",
            ));
        }
        let read = self.file.read(buf)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "serial device disconnected",
            ));
        }
        Ok(read)
    }
}

impl Write for LinuxSerialPort {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Drop for LinuxSerialPort {
    fn drop(&mut self) {
        if let Some(original) = self.original_termios.take() {
            let _ = unsafe { tcsetattr(self.file.as_raw_fd(), TCSANOW, &original) };
        }
    }
}

pub fn open_microlink_serial(
    path: impl AsRef<Path>,
    baud_rate: u32,
    delay_override_ms: Option<u64>,
) -> AppResult<SerialStreamTranslator<LinuxSerialPort>> {
    let stream = LinuxSerialPort::open(path, baud_rate, 1000)?;
    Ok(SerialStreamTranslator::from_open_stream(
        stream,
        baud_rate,
        delay_override_ms.or(Some(DEFAULT_SERIAL_DELAY_MS)),
    ))
}

pub type LinuxSerialMicroLinkTranslator =
    BufferedDeviceTranslator<SerialStreamTranslator<LinuxSerialPort>>;

pub fn open_microlink_serial_auto(
    path: impl AsRef<Path>,
    baud_rate: Option<u32>,
    delay_override_ms: Option<u64>,
) -> AppResult<LinuxSerialMicroLinkTranslator> {
    let path = path.as_ref();
    let mut errors = Vec::new();

    for candidate in serial_baud_candidates(baud_rate) {
        match probe_microlink_serial(path, candidate, delay_override_ms) {
            Ok(translator) => return Ok(translator),
            Err(err) => errors.push(format!("{candidate}: {err}")),
        }
    }

    Err(app_error(format!(
        "failed to open microlink serial device {} ({})",
        path.display(),
        errors.join("; ")
    )))
}

pub fn open_upslink_serial(path: impl AsRef<Path>) -> AppResult<UpsLinkDriver<LinuxSerialPort>> {
    let path = path.as_ref();
    let stream = LinuxSerialPort::open(path, UPSLINK_SERIAL_BAUD_RATE, 100)?;
    stream.flush_input_output()?;
    let mut driver = UpsLinkDriver::new("upslink-serial", stream)
        .with_device_path(path)
        .with_input_flusher(|port| port.flush_input());
    driver.probe_smart_mode()?;
    Ok(driver)
}

fn probe_microlink_serial(
    path: &Path,
    baud_rate: u32,
    delay_override_ms: Option<u64>,
) -> AppResult<LinuxSerialMicroLinkTranslator> {
    let stream = LinuxSerialPort::open(path, baud_rate, 1000)?;
    stream.flush_input_output()?;
    let mut translator = SerialStreamTranslator::from_open_stream(
        stream,
        baud_rate,
        delay_override_ms.or(Some(DEFAULT_SERIAL_DELAY_MS)),
    );

    if !translator.write_single_byte_command(NAK)? {
        return Err(app_error("serial microlink translator refused NAK"));
    }
    sleep_after_link_write(translator.delay_between_write_and_read_ms());

    let row = translator.read_row()?;
    if row.number != 0 {
        return Err(app_error(format!(
            "serial microlink probe expected row 0, got row {}",
            row.number
        )));
    }
    if !row.is_valid() {
        return Err(app_error("serial microlink probe row checksum is invalid"));
    }

    Ok(BufferedDeviceTranslator::with_pending_rows(
        translator,
        vec![row],
    ))
}

fn serial_baud_candidates(baud_rate: Option<u32>) -> Vec<u32> {
    match baud_rate {
        Some(value) => vec![value],
        None => vec![LOW_SERIAL_BAUD_RATE, HIGH_SERIAL_BAUD_RATE],
    }
}

fn sleep_after_link_write(delay_ms: u64) {
    if delay_ms > 0 {
        thread::sleep(Duration::from_millis(delay_ms));
    }
}

#[derive(Debug)]
pub struct HidrawMicroLinkTranslator {
    file: File,
    device_path: PathBuf,
    row_length: usize,
    report_id: u8,
    report_size: usize,
    device_open: bool,
    read_timeout_ms: c_int,
}

impl HidrawMicroLinkTranslator {
    pub fn open(path: impl AsRef<Path>, report_id: u8, report_size: usize) -> AppResult<Self> {
        if report_size < 10 {
            return Err(app_error(
                "hidraw microlink report size must be at least 10",
            ));
        }

        let path = path.as_ref();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NOCTTY)
            .open(path)?;

        Ok(Self {
            file,
            device_path: path.to_path_buf(),
            row_length: crate::microlink::DEFAULT_ROW_SIZE,
            report_id,
            report_size,
            device_open: true,
            read_timeout_ms: 1000,
        })
    }

    pub fn report_id(&self) -> u8 {
        self.report_id
    }

    pub fn report_size(&self) -> usize {
        self.report_size
    }

    fn wait_readable(&self) -> io::Result<bool> {
        poll_fd_readable(self.file.as_raw_fd(), self.read_timeout_ms)
    }

    fn write_payload(&mut self, payload: &[u8]) -> AppResult<()> {
        let report = build_hidraw_output_report(self.report_id, self.report_size, payload)?;
        self.file.write_all(&report)?;
        self.file.flush()?;
        Ok(())
    }
}

impl DeviceTranslator for HidrawMicroLinkTranslator {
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
            return Err(app_error("hidraw microlink device is not open"));
        }
        if !self.wait_readable()? {
            return Err(app_error("hidraw microlink read timed out"));
        }

        let mut report = vec![0u8; self.report_size];
        let read = self.file.read(&mut report)?;
        if read == 0 {
            return Err(app_error("hidraw microlink read returned no data"));
        }
        report.truncate(read);
        parse_usb_report(&report, &mut self.row_length)
    }

    fn is_microlink_supported(&self) -> bool {
        true
    }

    fn write_single_byte_command(&mut self, command: u8) -> AppResult<bool> {
        if !self.device_open {
            return Ok(false);
        }
        self.write_payload(&[command])?;
        Ok(true)
    }

    fn write_multi_byte_message(&mut self, message: &MultiByteMessage) -> AppResult<bool> {
        if !self.device_open {
            return Ok(false);
        }
        self.write_payload(message.message())?;
        Ok(true)
    }

    fn delay_between_write_and_read_ms(&self) -> u64 {
        0
    }

    fn device_path(&self) -> Option<&Path> {
        Some(&self.device_path)
    }
}

#[derive(Debug)]
pub struct HiddevMicroLinkTranslator {
    file: File,
    device_path: PathBuf,
    row_length: usize,
    input_report_id: u8,
    output_report_id: u8,
    report_size: usize,
    device_open: bool,
    read_timeout_ms: c_int,
}

impl HiddevMicroLinkTranslator {
    pub fn open(
        path: impl AsRef<Path>,
        output_report_id: u8,
        report_size: usize,
    ) -> AppResult<Self> {
        if !(10..=APC_HIDDEV_DEFAULT_REPORT_SIZE).contains(&report_size) {
            return Err(app_error(
                "hiddev microlink report size must be between 10 and 64",
            ));
        }

        let path = path.as_ref();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NOCTTY)
            .open(path)?;

        Ok(Self {
            file,
            device_path: path.to_path_buf(),
            row_length: crate::microlink::DEFAULT_ROW_SIZE,
            input_report_id: APC_HIDDEV_DEFAULT_INPUT_REPORT_ID,
            output_report_id,
            report_size,
            device_open: true,
            read_timeout_ms: 1000,
        })
    }

    fn wait_readable_for(&self, timeout_ms: c_int) -> io::Result<bool> {
        poll_fd_readable(self.file.as_raw_fd(), timeout_ms)
    }

    fn write_payload(&mut self, payload: &[u8]) -> AppResult<()> {
        let mut usages = build_hiddev_output_usages(self.output_report_id, payload)?;
        cvt(unsafe {
            ioctl(
                self.file.as_raw_fd(),
                HIDIOCSUSAGES,
                &mut usages as *mut HiddevUsageRefMulti,
            )
        })?;

        let mut report = HiddevReportInfo {
            report_type: HID_REPORT_TYPE_OUTPUT,
            report_id: u32::from(self.output_report_id),
            num_fields: 1,
        };
        cvt(unsafe {
            ioctl(
                self.file.as_raw_fd(),
                HIDIOCSREPORT,
                &mut report as *mut HiddevReportInfo,
            )
        })?;
        Ok(())
    }

    fn read_report(&mut self) -> AppResult<Vec<u8>> {
        let mut report = Vec::with_capacity(self.report_size + 1);
        report.push(self.input_report_id);
        let timeout_ms = u64::try_from(self.read_timeout_ms).unwrap_or(1000).max(1);
        let deadline = Instant::now()
            .checked_add(Duration::from_millis(timeout_ms))
            .unwrap_or_else(Instant::now);

        while report.len() < self.report_size + 1 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(app_error("hiddev microlink read timed out"));
            }
            let wait_ms = c_int::try_from(remaining.as_millis().max(1)).unwrap_or(c_int::MAX);
            if !self.wait_readable_for(wait_ms)? {
                return Err(app_error("hiddev microlink read timed out"));
            }

            let mut events = vec![HiddevEvent { hid: 0, value: 0 }; self.report_size];
            let raw = unsafe {
                read(
                    self.file.as_raw_fd(),
                    events.as_mut_ptr().cast(),
                    events.len() * std::mem::size_of::<HiddevEvent>(),
                )
            };
            if raw < 0 {
                return Err(Box::new(io::Error::last_os_error()));
            }
            if raw == 0 {
                return Err(app_error("hiddev microlink device disconnected"));
            }

            let event_count = usize::try_from(raw)
                .ok()
                .and_then(|value| value.checked_div(std::mem::size_of::<HiddevEvent>()))
                .unwrap_or(0);
            if event_count == 0 {
                continue;
            }

            let mut appended = false;
            for event in events
                .iter()
                .take(event_count)
                .filter(|event| event.hid == APC_HIDDEV_MICROLINK_USAGE)
            {
                if report.len() > self.report_size {
                    break;
                }
                report.push(event.value as u8);
                appended = true;
            }
            if !appended {
                continue;
            }

            if report.len() >= 4 && report[1] == 0 {
                self.row_length = usize::from(report[3]);
            }
            let needed = self
                .row_length
                .checked_add(4)
                .ok_or_else(|| app_error("hiddev microlink report length overflow"))?;
            if report.len() >= needed {
                break;
            }
        }

        Ok(report)
    }
}

impl DeviceTranslator for HiddevMicroLinkTranslator {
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
            return Err(app_error("hiddev microlink device is not open"));
        }

        let report = self.read_report()?;
        parse_usb_report(&report, &mut self.row_length)
    }

    fn is_microlink_supported(&self) -> bool {
        true
    }

    fn write_single_byte_command(&mut self, command: u8) -> AppResult<bool> {
        if !self.device_open {
            return Ok(false);
        }
        self.write_payload(&[command])?;
        Ok(true)
    }

    fn write_multi_byte_message(&mut self, message: &MultiByteMessage) -> AppResult<bool> {
        if !self.device_open {
            return Ok(false);
        }
        self.write_payload(message.message())?;
        Ok(true)
    }

    fn delay_between_write_and_read_ms(&self) -> u64 {
        0
    }

    fn device_path(&self) -> Option<&Path> {
        Some(&self.device_path)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HiddevUsageLocation {
    report_type: u32,
    report_id: u32,
    report_fields: u32,
    application: u32,
    physical: u32,
    logical: u32,
    logical_minimum: i32,
    logical_maximum: i32,
    physical_minimum: i32,
    physical_maximum: i32,
    field_index: u32,
    usage_index: u32,
    usage_code: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HiddevValueRange {
    pub minimum: i32,
    pub maximum: i32,
}

impl HiddevUsageLocation {
    pub fn report_type(&self) -> u32 {
        self.report_type
    }

    pub fn report_id(&self) -> u32 {
        self.report_id
    }

    pub fn report_fields(&self) -> u32 {
        self.report_fields
    }

    pub fn application(&self) -> u32 {
        self.application
    }

    pub fn physical(&self) -> u32 {
        self.physical
    }

    pub fn logical(&self) -> u32 {
        self.logical
    }

    pub fn logical_minimum(&self) -> i32 {
        self.logical_minimum
    }

    pub fn logical_maximum(&self) -> i32 {
        self.logical_maximum
    }

    pub fn physical_minimum(&self) -> i32 {
        self.physical_minimum
    }

    pub fn physical_maximum(&self) -> i32 {
        self.physical_maximum
    }

    pub fn value_range(&self) -> Option<HiddevValueRange> {
        if self.logical_maximum > self.logical_minimum {
            Some(HiddevValueRange {
                minimum: self.logical_minimum,
                maximum: self.logical_maximum,
            })
        } else {
            None
        }
    }

    pub fn field_index(&self) -> u32 {
        self.field_index
    }

    pub fn usage_index(&self) -> u32 {
        self.usage_index
    }

    pub fn usage_code(&self) -> u32 {
        self.usage_code
    }
}

#[derive(Debug)]
pub struct HiddevStandardUpsDriver {
    file: File,
    device_path: PathBuf,
    usages: Vec<HiddevUsageLocation>,
    model: Option<String>,
    serial: Option<String>,
    reopen_source: HiddevReopenSource,
}

#[derive(Debug, Clone)]
enum HiddevReopenSource {
    Path(PathBuf),
    FirstApc,
}

impl HiddevStandardUpsDriver {
    pub fn open(path: impl AsRef<Path>) -> AppResult<Self> {
        let path = path.as_ref();
        Self::open_with_source(path, HiddevReopenSource::Path(path.to_path_buf()))
    }

    fn open_with_source(
        path: impl AsRef<Path>,
        reopen_source: HiddevReopenSource,
    ) -> AppResult<Self> {
        let path = path.as_ref();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NOCTTY)
            .open(path)?;
        refresh_hiddev_reports(&file)?;
        let usages = enumerate_hiddev_usages(file.as_raw_fd())?;

        Ok(Self {
            file,
            device_path: path.to_path_buf(),
            usages,
            model: hiddev_usb_sysfs_value(path, "product"),
            serial: hiddev_usb_sysfs_value(path, "serial"),
            reopen_source,
        })
    }

    fn reopen(&mut self) -> AppResult<()> {
        let reopen_source = self.reopen_source.clone();
        let replacement = match &reopen_source {
            HiddevReopenSource::Path(path) => Self::open_with_source(path, reopen_source.clone())?,
            HiddevReopenSource::FirstApc => {
                let device = first_apc_hiddev_device()?.ok_or_else(|| {
                    app_error("no APC hiddev device found while reconnecting UPS")
                })?;
                Self::open_with_source(device.path, reopen_source.clone())?
            }
        };
        *self = replacement;
        Ok(())
    }

    fn read_usage(&self, usage_code: u32) -> AppResult<Option<i32>> {
        let Some(location) = self
            .usages
            .iter()
            .find(|usage| usage.usage_code == usage_code)
        else {
            return Ok(None);
        };
        self.read_location(location).map(Some)
    }

    fn read_usage_lossy(&self, usage_code: u32) -> Option<i32> {
        self.read_usage(usage_code).ok().flatten()
    }

    fn snapshot_from_state_reads(
        &self,
        ac_present: AppResult<Option<i32>>,
        discharging: AppResult<Option<i32>>,
    ) -> AppResult<UpsSnapshot> {
        let ac_present = ac_present?;
        let discharging = discharging?;
        let line_state = line_state_from_hid_state(ac_present, discharging);

        Ok(UpsSnapshot {
            line_state,
            battery_capacity_percent: self
                .read_usage_lossy(HID_USAGE_BATTERY_REMAINING_CAPACITY)
                .and_then(i32_to_percent),
            battery_voltage_volts: self
                .read_hid_path(PC_PATH_BATTERY_VOLTAGE.0, PC_PATH_BATTERY_VOLTAGE.1)
                .ok()
                .and_then(i32_to_battery_voltage),
            runtime_remaining_secs: self
                .read_usage_lossy(HID_USAGE_BATTERY_RUNTIME_TO_EMPTY)
                .and_then(i32_to_u64),
            load_percent: self
                .read_usage_lossy(HID_USAGE_POWER_PERCENT_LOAD)
                .and_then(i32_to_percent),
            energy_kwh: None,
            model: self.model.clone(),
            serial: self.serial.clone(),
            raw_status: Some(format!(
                "hiddev ac_present={} discharging={}",
                ac_present
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "unknown".to_string()),
                discharging
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "unknown".to_string())
            )),
        })
    }

    pub fn usages(&self) -> &[HiddevUsageLocation] {
        &self.usages
    }

    pub fn read_hid_usage(&self, usage_code: u32) -> AppResult<i32> {
        let location = self.find_hid_usage(usage_code)?;
        self.read_location(location)
    }

    pub fn read_hid_path(&self, collection: u32, usage_code: u32) -> AppResult<i32> {
        let location = self.find_hid_path(collection, usage_code)?;
        self.read_location(location)
    }

    pub fn hid_path_range(
        &self,
        collection: u32,
        usage_code: u32,
    ) -> AppResult<Option<HiddevValueRange>> {
        let location = self.find_hid_path(collection, usage_code)?;
        Ok(location.value_range())
    }

    pub fn read_hid_location(&self, location: &HiddevUsageLocation) -> AppResult<i32> {
        self.read_location(location)
    }

    pub fn write_hid_usage(&self, usage_code: u32, value: i32) -> AppResult<()> {
        let location = self.find_hid_usage(usage_code)?;
        self.write_location(location, value)
    }

    pub fn write_hid_path(&self, collection: u32, usage_code: u32, value: i32) -> AppResult<()> {
        let location = self.find_hid_path_for_write(collection, usage_code)?;
        self.write_location(location, value)
    }

    pub fn powerchute_shutdown_target(&self) -> AppResult<(u32, u32)> {
        if self.has_writable_hid_path(
            PC_PATH_APC_SHUTDOWN_AFTER_DELAY.0,
            PC_PATH_APC_SHUTDOWN_AFTER_DELAY.1,
        ) && self.has_writable_hid_path(
            PC_PATH_POWERSUMMARY_DELAY_BEFORE_SHUTDOWN.0,
            PC_PATH_POWERSUMMARY_DELAY_BEFORE_SHUTDOWN.1,
        ) {
            return Ok(PC_PATH_POWERSUMMARY_DELAY_BEFORE_SHUTDOWN);
        }

        for target in [
            PC_PATH_APC_DELAY_BEFORE_SHUTDOWN,
            PC_PATH_OUTPUT_APC_DELAY_BEFORE_SHUTDOWN,
            PC_PATH_APCGENERAL_DELAY_BEFORE_SHUTDOWN,
            PC_PATH_OUTPUT_DELAY_BEFORE_SHUTDOWN,
        ] {
            if self.has_writable_hid_path(target.0, target.1) {
                return Ok(target);
            }
        }

        if self.has_writable_hid_path(
            PC_PATH_APC_SHUTDOWN_AFTER_DELAY.0,
            PC_PATH_APC_SHUTDOWN_AFTER_DELAY.1,
        ) {
            if self
                .has_writable_hid_path(PC_PATH_APC_SHUTDOWN_DELAY.0, PC_PATH_APC_SHUTDOWN_DELAY.1)
            {
                return Ok(PC_PATH_APC_SHUTDOWN_AFTER_DELAY);
            }
            return Err(app_error(
                "UPS only exposes APC_SHUTDOWN_AFTER_DELAY without a writable APC_SHUTDOWN_DELAY path; refusing to ignore requested delay",
            ));
        }

        Err(app_error(
            "no PowerChute-compatible UPS shutdown HID path is available",
        ))
    }

    pub fn execute_powerchute_shutdown_after_delay(
        &self,
        delay_secs: u64,
    ) -> AppResult<((u32, u32), i32)> {
        let delay_i32 =
            i32::try_from(delay_secs).map_err(|_| app_error("UPS power-off delay is too large"))?;
        let target = self.powerchute_shutdown_target()?;
        let value = if target == PC_PATH_APC_SHUTDOWN_AFTER_DELAY {
            if !self
                .has_writable_hid_path(PC_PATH_APC_SHUTDOWN_DELAY.0, PC_PATH_APC_SHUTDOWN_DELAY.1)
            {
                return Err(app_error(
                    "UPS only exposes APC_SHUTDOWN_AFTER_DELAY without a writable APC_SHUTDOWN_DELAY path; refusing to ignore requested delay",
                ));
            }
            self.write_hid_path(
                PC_PATH_APC_SHUTDOWN_DELAY.0,
                PC_PATH_APC_SHUTDOWN_DELAY.1,
                delay_i32,
            )?;
            1
        } else {
            delay_i32
        };
        self.write_hid_path(target.0, target.1, value)?;
        Ok((target, value))
    }

    pub fn schedule_power_off_after_delay(&self, delay_secs: u64) -> AppResult<()> {
        let _ = self.execute_powerchute_shutdown_after_delay(delay_secs)?;
        Ok(())
    }

    fn find_hid_usage(&self, usage_code: u32) -> AppResult<&HiddevUsageLocation> {
        self.usages
            .iter()
            .find(|usage| usage.usage_code == usage_code)
            .ok_or_else(|| app_error(format!("hiddev usage 0x{usage_code:08x} is not available")))
    }

    fn find_hid_path(&self, collection: u32, usage_code: u32) -> AppResult<&HiddevUsageLocation> {
        self.usages
            .iter()
            .find(|usage| {
                usage.usage_code == usage_code
                    && (usage.application == collection
                        || usage.physical == collection
                        || usage.logical == collection)
            })
            .ok_or_else(|| {
                app_error(format!(
                    "hiddev path {}:{} is not available",
                    hid_usage_pair(collection),
                    hid_usage_pair(usage_code)
                ))
            })
    }

    fn has_writable_hid_path(&self, collection: u32, usage_code: u32) -> bool {
        self.find_hid_path_for_write(collection, usage_code).is_ok()
    }

    fn find_hid_path_for_write(
        &self,
        collection: u32,
        usage_code: u32,
    ) -> AppResult<&HiddevUsageLocation> {
        self.usages
            .iter()
            .filter(|usage| hid_location_matches_path(usage, collection, usage_code))
            .find(|usage| usage.report_type == HID_REPORT_TYPE_OUTPUT)
            .or_else(|| {
                self.usages
                    .iter()
                    .filter(|usage| hid_location_matches_path(usage, collection, usage_code))
                    .find(|usage| usage.report_type == HID_REPORT_TYPE_FEATURE)
            })
            .ok_or_else(|| {
                app_error(format!(
                    "hiddev path {}:{} is not available",
                    hid_usage_pair(collection),
                    hid_usage_pair(usage_code)
                ))
            })
    }

    fn read_location(&self, location: &HiddevUsageLocation) -> AppResult<i32> {
        let mut usage = usage_ref_for_location(location);
        cvt(unsafe {
            ioctl(
                self.file.as_raw_fd(),
                HIDIOCGUSAGE,
                &mut usage as *mut HiddevUsageRef,
            )
        })?;
        Ok(usage.value)
    }

    fn write_location(&self, location: &HiddevUsageLocation, value: i32) -> AppResult<()> {
        let mut usage = usage_ref_for_location(location);
        usage.value = value;
        cvt(unsafe {
            ioctl(
                self.file.as_raw_fd(),
                HIDIOCSUSAGE,
                &mut usage as *mut HiddevUsageRef,
            )
        })?;

        let mut report = HiddevReportInfo {
            report_type: location.report_type,
            report_id: location.report_id,
            num_fields: location.report_fields,
        };
        cvt(unsafe {
            ioctl(
                self.file.as_raw_fd(),
                HIDIOCSREPORT,
                &mut report as *mut HiddevReportInfo,
            )
        })?;
        Ok(())
    }
}

impl UpsDriver for HiddevStandardUpsDriver {
    fn name(&self) -> &str {
        "hiddev-usb"
    }

    fn device_path(&self) -> Option<&Path> {
        Some(&self.device_path)
    }

    fn schedule_power_off(&mut self, delay_secs: u64) -> AppResult<()> {
        self.schedule_power_off_after_delay(delay_secs)
    }

    fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
        refresh_hiddev_reports(&self.file)?;
        let ac_present = self.read_usage(HID_USAGE_BATTERY_AC_PRESENT);
        let discharging = self.read_usage(HID_USAGE_BATTERY_DISCHARGING);
        if hiddev_state_read_should_reopen(&ac_present, &discharging) {
            let first_error = first_hiddev_state_read_error(&ac_present, &discharging);
            self.reopen().map_err(|err| {
                app_error(format!(
                    "hiddev UPS state read failed ({first_error}); reconnect failed: {err}"
                ))
            })?;
            refresh_hiddev_reports(&self.file)?;
            return self.snapshot_from_state_reads(
                self.read_usage(HID_USAGE_BATTERY_AC_PRESENT),
                self.read_usage(HID_USAGE_BATTERY_DISCHARGING),
            );
        }

        self.snapshot_from_state_reads(ac_present, discharging)
    }
}

pub fn open_microlink_hidraw(
    path: impl AsRef<Path>,
    report_id: u8,
    report_size: usize,
) -> AppResult<HidrawMicroLinkTranslator> {
    HidrawMicroLinkTranslator::open(path, report_id, report_size)
}

pub fn open_microlink_hiddev(
    path: impl AsRef<Path>,
    report_id: u8,
    report_size: usize,
) -> AppResult<HiddevMicroLinkTranslator> {
    let output_report_id = if report_id == 0 {
        APC_HIDDEV_DEFAULT_OUTPUT_REPORT_ID
    } else {
        report_id
    };
    let report_size = if report_size == 0 {
        APC_HIDDEV_DEFAULT_REPORT_SIZE
    } else {
        report_size
    };
    HiddevMicroLinkTranslator::open(path, output_report_id, report_size)
}

pub fn open_microlink_usb_device(
    path: impl AsRef<Path>,
    report_id: u8,
    report_size: usize,
) -> AppResult<Box<dyn DeviceTranslator>> {
    let path = path.as_ref();
    if is_hiddev_path(path) {
        Ok(Box::new(open_microlink_hiddev(
            path,
            report_id,
            report_size,
        )?))
    } else {
        Ok(Box::new(open_microlink_hidraw(
            path,
            report_id,
            report_size,
        )?))
    }
}

pub fn open_hiddev_standard_ups(path: impl AsRef<Path>) -> AppResult<HiddevStandardUpsDriver> {
    HiddevStandardUpsDriver::open(path)
}

pub fn open_first_hiddev_standard_ups() -> AppResult<Option<HiddevStandardUpsDriver>> {
    first_apc_hiddev_device()?
        .map(|device| {
            HiddevStandardUpsDriver::open_with_source(device.path, HiddevReopenSource::FirstApc)
        })
        .transpose()
}

pub fn is_hiddev_device_path(path: impl AsRef<Path>) -> bool {
    is_hiddev_path(path.as_ref())
}

pub fn open_first_microlink_hidraw(
    report_id: u8,
    report_size: usize,
) -> AppResult<HidrawMicroLinkTranslator> {
    let device = first_apc_hidraw_device()?.ok_or_else(|| {
        app_error("no APC USB hidraw device found; set usb.hidraw or --usb-hidraw")
    })?;
    open_microlink_hidraw(device.path, report_id, report_size)
}

pub fn open_first_microlink_usb_device(
    report_id: u8,
    report_size: usize,
) -> AppResult<Box<dyn DeviceTranslator>> {
    if let Some(device) = first_apc_hiddev_device()? {
        return Ok(Box::new(open_microlink_hiddev(
            device.path,
            report_id,
            report_size,
        )?));
    }

    Ok(Box::new(open_first_microlink_hidraw(
        report_id,
        report_size,
    )?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidrawDeviceInfo {
    pub path: PathBuf,
    pub hid_id: Option<String>,
    pub name: Option<String>,
    pub unique_id: Option<String>,
}

pub fn find_apc_hidraw_devices() -> io::Result<Vec<HidrawDeviceInfo>> {
    let mut devices = Vec::new();
    for entry in fs::read_dir("/sys/class/hidraw")? {
        let entry = entry?;
        let name = entry.file_name();
        let device_name = name.to_string_lossy();
        let uevent = entry.path().join("device/uevent");
        let values = match fs::read_to_string(uevent) {
            Ok(contents) => parse_uevent(&contents),
            Err(_) => Vec::new(),
        };
        let hid_id = find_uevent_value(&values, "HID_ID");
        if !hid_id.as_deref().map(is_apc_hid_id).unwrap_or(false) {
            continue;
        }

        devices.push(HidrawDeviceInfo {
            path: PathBuf::from("/dev").join(device_name.as_ref()),
            hid_id,
            name: find_uevent_value(&values, "HID_NAME"),
            unique_id: find_uevent_value(&values, "HID_UNIQ"),
        });
    }
    devices.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(devices)
}

pub fn first_apc_hidraw_device() -> AppResult<Option<HidrawDeviceInfo>> {
    Ok(find_apc_hidraw_devices()?.into_iter().next())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddevDeviceInfo {
    pub path: PathBuf,
    pub vendor_id: u16,
    pub product_id: u16,
}

pub fn find_apc_hiddev_devices() -> io::Result<Vec<HiddevDeviceInfo>> {
    let mut devices = Vec::new();
    for root in [Path::new("/dev/usb"), Path::new("/dev")] {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with("hiddev") {
                continue;
            }
            let path = entry.path();
            let Ok(info) = hiddev_device_info(&path) else {
                continue;
            };
            if info.vendor_id == APC_VENDOR_ID {
                devices.push(info);
            }
        }
    }
    devices.sort_by(|left, right| left.path.cmp(&right.path));
    devices.dedup_by(|left, right| left.path == right.path);
    Ok(devices)
}

pub fn first_apc_hiddev_device() -> AppResult<Option<HiddevDeviceInfo>> {
    Ok(find_apc_hiddev_devices()?.into_iter().next())
}

fn hiddev_device_info(path: &Path) -> io::Result<HiddevDeviceInfo> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NOCTTY)
        .open(path)?;
    let mut info = HiddevDevInfo {
        bustype: 0,
        busnum: 0,
        devnum: 0,
        ifnum: 0,
        vendor: 0,
        product: 0,
        version: 0,
        num_applications: 0,
    };
    cvt(unsafe {
        ioctl(
            file.as_raw_fd(),
            HIDIOCGDEVINFO,
            &mut info as *mut HiddevDevInfo,
        )
    })?;
    Ok(HiddevDeviceInfo {
        path: path.to_path_buf(),
        vendor_id: info.vendor as u16,
        product_id: info.product as u16,
    })
}

fn enumerate_hiddev_usages(fd: RawFd) -> AppResult<Vec<HiddevUsageLocation>> {
    let mut usages = Vec::new();
    for report_type in [
        HID_REPORT_TYPE_INPUT,
        HID_REPORT_TYPE_FEATURE,
        HID_REPORT_TYPE_OUTPUT,
    ] {
        let mut report = HiddevReportInfo {
            report_type,
            report_id: HID_REPORT_ID_FIRST,
            num_fields: 0,
        };
        while unsafe { ioctl(fd, HIDIOCGREPORTINFO, &mut report as *mut HiddevReportInfo) } >= 0 {
            for field_index in 0..report.num_fields {
                let mut field = HiddevFieldInfo {
                    report_type,
                    report_id: report.report_id,
                    field_index,
                    maxusage: 0,
                    flags: 0,
                    physical: 0,
                    logical: 0,
                    application: 0,
                    logical_minimum: 0,
                    logical_maximum: 0,
                    physical_minimum: 0,
                    physical_maximum: 0,
                    unit_exponent: 0,
                    unit: 0,
                };
                if unsafe { ioctl(fd, HIDIOCGFIELDINFO, &mut field as *mut HiddevFieldInfo) } < 0 {
                    continue;
                }

                for usage_index in 0..field.maxusage {
                    let mut usage = HiddevUsageRef {
                        report_type,
                        report_id: report.report_id,
                        field_index,
                        usage_index,
                        usage_code: 0,
                        value: 0,
                    };
                    if unsafe { ioctl(fd, HIDIOCGUCODE, &mut usage as *mut HiddevUsageRef) } >= 0 {
                        usages.push(HiddevUsageLocation {
                            report_type,
                            report_id: report.report_id,
                            report_fields: report.num_fields,
                            application: field.application,
                            physical: field.physical,
                            logical: field.logical,
                            logical_minimum: field.logical_minimum,
                            logical_maximum: field.logical_maximum,
                            physical_minimum: field.physical_minimum,
                            physical_maximum: field.physical_maximum,
                            field_index,
                            usage_index,
                            usage_code: usage.usage_code,
                        });
                    }
                }
            }
            report.report_id |= HID_REPORT_ID_NEXT;
        }
    }

    if usages.is_empty() {
        Err(app_error("hiddev UPS device exposes no HID usages"))
    } else {
        Ok(usages)
    }
}

fn hid_usage_pair(usage: u32) -> String {
    format!("0x{:x}:0x{:x}", usage >> 16, usage & 0xffff)
}

fn hid_location_matches_path(
    location: &HiddevUsageLocation,
    collection: u32,
    usage_code: u32,
) -> bool {
    location.usage_code == usage_code
        && (location.application == collection
            || location.physical == collection
            || location.logical == collection)
}

fn usage_ref_for_location(location: &HiddevUsageLocation) -> HiddevUsageRef {
    HiddevUsageRef {
        report_type: location.report_type,
        report_id: location.report_id,
        field_index: location.field_index,
        usage_index: location.usage_index,
        usage_code: location.usage_code,
        value: 0,
    }
}

fn refresh_hiddev_reports(file: &File) -> AppResult<()> {
    cvt(unsafe { ioctl(file.as_raw_fd(), HIDIOCINITREPORT) })?;
    Ok(())
}

fn hiddev_usb_sysfs_value(path: &Path, name: &str) -> Option<String> {
    let device = path.file_name()?.to_str()?;
    let interface_path =
        fs::canonicalize(Path::new("/sys/class/usbmisc").join(device).join("device")).ok()?;
    let usb_device_path = interface_path.parent()?;
    let value = fs::read_to_string(usb_device_path.join(name)).ok()?;
    non_empty_trimmed(value)
}

fn non_empty_trimmed(value: String) -> Option<String> {
    let value = value.trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn i32_to_percent(value: i32) -> Option<u8> {
    if value < 0 {
        None
    } else {
        Some(value.clamp(0, 100) as u8)
    }
}

fn i32_to_u64(value: i32) -> Option<u64> {
    u64::try_from(value).ok()
}

fn i32_to_battery_voltage(value: i32) -> Option<f64> {
    if value < 0 {
        return None;
    }
    if value >= 1000 {
        Some(f64::from(value) / 100.0)
    } else {
        Some(f64::from(value))
    }
}

fn line_state_from_hid_state(ac_present: Option<i32>, discharging: Option<i32>) -> LineState {
    if discharging == Some(1) || ac_present == Some(0) {
        LineState::OnBattery
    } else if ac_present == Some(1) {
        LineState::Online
    } else {
        LineState::Unknown
    }
}

fn hiddev_state_read_should_reopen(
    ac_present: &AppResult<Option<i32>>,
    discharging: &AppResult<Option<i32>>,
) -> bool {
    ac_present.is_err() || discharging.is_err()
}

fn first_hiddev_state_read_error<'a>(
    ac_present: &'a AppResult<Option<i32>>,
    discharging: &'a AppResult<Option<i32>>,
) -> &'a dyn std::error::Error {
    ac_present
        .as_ref()
        .err()
        .or_else(|| discharging.as_ref().err())
        .map(|err| err.as_ref())
        .expect("state read error")
}

fn is_hiddev_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("hiddev"))
}

fn is_hidraw_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("hidraw"))
}

pub fn find_device_conflicts(device_path: &Path) -> Vec<DeviceConflictProcess> {
    find_device_conflicts_in_proc(Path::new("/proc"), device_path, std::process::id())
}

#[derive(Debug)]
struct TargetDeviceId {
    display_path: String,
    raw_path: PathBuf,
    canonical_path: Option<PathBuf>,
    char_rdev: Option<u64>,
}

fn related_ups_device_paths(device_path: &Path) -> Vec<PathBuf> {
    let mut paths = vec![device_path.to_path_buf()];
    if is_hiddev_path(device_path) {
        if let Some(device) = device_path.file_name().and_then(|name| name.to_str()) {
            if let Ok(interface_path) =
                fs::canonicalize(Path::new("/sys/class/usbmisc").join(device).join("device"))
            {
                if let Ok(entries) = fs::read_dir("/sys/class/hidraw") {
                    for entry in entries.flatten() {
                        let Ok(hid_device) = fs::canonicalize(entry.path().join("device")) else {
                            continue;
                        };
                        if hid_device.parent() == Some(interface_path.as_path()) {
                            let candidate = Path::new("/dev").join(entry.file_name());
                            if !paths.contains(&candidate) {
                                paths.push(candidate);
                            }
                        }
                    }
                }
            }
        }
    } else if is_hidraw_path(device_path) {
        if let Some(device) = device_path.file_name().and_then(|name| name.to_str()) {
            if let Ok(hid_device) =
                fs::canonicalize(Path::new("/sys/class/hidraw").join(device).join("device"))
            {
                if let Some(interface_path) = hid_device.parent() {
                    if let Ok(entries) = fs::read_dir("/sys/class/usbmisc") {
                        for entry in entries.flatten() {
                            let file_name = entry.file_name();
                            if !file_name.to_string_lossy().starts_with("hiddev") {
                                continue;
                            }
                            let Ok(usbmisc_device) = fs::canonicalize(entry.path().join("device"))
                            else {
                                continue;
                            };
                            if usbmisc_device == interface_path {
                                for root in [Path::new("/dev/usb"), Path::new("/dev")] {
                                    let candidate = root.join(&file_name);
                                    if candidate.exists() && !paths.contains(&candidate) {
                                        paths.push(candidate);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    paths
}

fn char_device_rdev(path: &Path) -> Option<u64> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.file_type().is_char_device() {
        Some(metadata.rdev())
    } else {
        None
    }
}

fn is_candidate_device_link(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    if !text.starts_with("/dev/") || text.ends_with(" (deleted)") {
        return false;
    }
    if matches!(
        text,
        "/dev/null" | "/dev/zero" | "/dev/full" | "/dev/random" | "/dev/urandom" | "/dev/tty"
    ) {
        return false;
    }
    !text.starts_with("/dev/pts/")
        && !text.starts_with("/dev/shm/")
        && !text.starts_with("/dev/mqueue/")
        && !text.starts_with("/dev/dri/")
        && !text.starts_with("/dev/snd/")
}

fn find_device_conflicts_in_proc(
    proc_root: &Path,
    device_path: &Path,
    self_pid: u32,
) -> Vec<DeviceConflictProcess> {
    let targets: Vec<TargetDeviceId> = related_ups_device_paths(device_path)
        .into_iter()
        .map(|raw_path| {
            let display_path = raw_path.to_string_lossy().into_owned();
            let canonical_path = fs::canonicalize(&raw_path).ok();
            let char_rdev = char_device_rdev(&raw_path);
            TargetDeviceId {
                display_path,
                raw_path,
                canonical_path,
                char_rdev,
            }
        })
        .collect();
    let any_target_rdev = targets.iter().any(|target| target.char_rdev.is_some());

    let Ok(proc_entries) = fs::read_dir(proc_root) else {
        return Vec::new();
    };

    let mut conflicts = Vec::new();
    for entry in proc_entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == self_pid {
            continue;
        }

        let pid_dir = entry.path();
        let process_name = fs::read_to_string(pid_dir.join("comm"))
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "unknown".to_string());
        if should_ignore_conflict_process(pid, &process_name, self_pid) {
            continue;
        }

        let Ok(fd_entries) = fs::read_dir(pid_dir.join("fd")) else {
            continue;
        };
        for fd_entry in fd_entries.flatten() {
            let Ok(link_target) = fs::read_link(fd_entry.path()) else {
                continue;
            };
            let mut matched_target = targets.iter().find(|target| {
                link_target == target.raw_path
                    || target
                        .canonical_path
                        .as_ref()
                        .is_some_and(|canonical| link_target == *canonical)
            });

            if matched_target.is_none() && any_target_rdev && is_candidate_device_link(&link_target)
            {
                if let Some(link_rdev) = char_device_rdev(&link_target) {
                    matched_target = targets
                        .iter()
                        .find(|target| target.char_rdev == Some(link_rdev));
                }
            }

            if let Some(target) = matched_target {
                conflicts.push(DeviceConflictProcess {
                    pid,
                    process_name: process_name.clone(),
                    device_path: target.display_path.clone(),
                });
                break;
            }
        }
    }

    normalize_device_conflicts(conflicts)
}

fn build_hiddev_output_usages(report_id: u8, payload: &[u8]) -> AppResult<HiddevUsageRefMulti> {
    if payload.is_empty() || payload.len() > 63 {
        return Err(app_error(
            "hiddev microlink payload length must be between 1 and 63",
        ));
    }

    let mut usages = HiddevUsageRefMulti {
        uref: HiddevUsageRef {
            report_type: HID_REPORT_TYPE_OUTPUT,
            report_id: u32::from(report_id),
            field_index: 0,
            usage_index: 0,
            usage_code: 0,
            value: 0,
        },
        num_values: payload.len() as u32,
        values: [0; HIDDEV_MAX_MULTI_USAGES],
    };
    for (index, byte) in payload.iter().enumerate() {
        usages.values[index] = i32::from(*byte);
    }
    Ok(usages)
}

fn build_hidraw_output_report(
    report_id: u8,
    report_size: usize,
    payload: &[u8],
) -> AppResult<Vec<u8>> {
    if payload.len() + 1 > report_size {
        return Err(app_error(format!(
            "hidraw payload length {} exceeds report size {}",
            payload.len(),
            report_size
        )));
    }

    let mut report = vec![0u8; report_size];
    report[0] = report_id;
    report[1..1 + payload.len()].copy_from_slice(payload);
    Ok(report)
}

fn parse_uevent(contents: &str) -> Vec<(String, String)> {
    contents
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect()
}

fn find_uevent_value(values: &[(String, String)], key: &str) -> Option<String> {
    values
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value.clone())
}

fn is_apc_hid_id(hid_id: &str) -> bool {
    let mut parts = hid_id.split(':');
    let _bus = parts.next();
    let vendor = parts.next();
    let _product = parts.next();
    vendor
        .and_then(|value| u32::from_str_radix(value, 16).ok())
        .map(|value| value == 0x051d)
        .unwrap_or(false)
}

fn get_termios(fd: RawFd) -> io::Result<Termios> {
    let mut termios = Termios {
        c_iflag: 0,
        c_oflag: 0,
        c_cflag: 0,
        c_lflag: 0,
        c_line: 0,
        c_cc: [0; NCCS],
        c_ispeed: 0,
        c_ospeed: 0,
    };
    cvt(unsafe { tcgetattr(fd, &mut termios) })?;
    Ok(termios)
}

fn configure_raw_serial(fd: RawFd, baud_rate: u32) -> AppResult<()> {
    let mut termios = get_termios(fd)?;
    termios.c_iflag &= !(BRKINT | ICRNL | INPCK | ISTRIP | IXON | IXOFF | IXANY);
    termios.c_oflag &= !OPOST;
    termios.c_lflag &= !(ECHO | ECHONL | ICANON | ISIG | IEXTEN);
    termios.c_cflag &= !(CSIZE | PARENB | CSTOPB | CRTSCTS);
    termios.c_cflag |= CS8 | CREAD | CLOCAL;
    termios.c_cc[VMIN] = 0;
    termios.c_cc[VTIME] = 0;

    let speed = baud_constant(baud_rate)?;
    cvt(unsafe { cfsetispeed(&mut termios, speed) })?;
    cvt(unsafe { cfsetospeed(&mut termios, speed) })?;
    cvt(unsafe { tcsetattr(fd, TCSANOW, &termios) })?;
    cvt(unsafe { tcflush(fd, TCIOFLUSH) })?;
    Ok(())
}

fn baud_constant(baud_rate: u32) -> AppResult<u32> {
    match baud_rate {
        2400 => Ok(B2400),
        9600 => Ok(B9600),
        57_600 => Ok(B57600),
        115_200 => Ok(B115200),
        _ => Err(app_error(format!(
            "unsupported serial baud rate {baud_rate}"
        ))),
    }
}

fn clamp_timeout_ms(value: u64) -> c_int {
    value.min(c_int::MAX as u64) as c_int
}

fn cvt(value: c_int) -> io::Result<c_int> {
    if value == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_supported_serial_baud_rates() {
        assert_eq!(baud_constant(2400).unwrap(), B2400);
        assert_eq!(baud_constant(9600).unwrap(), B9600);
        assert_eq!(baud_constant(57_600).unwrap(), B57600);
        assert_eq!(baud_constant(115_200).unwrap(), B115200);
        assert!(baud_constant(12345).is_err());
    }

    #[test]
    fn clamps_poll_timeout() {
        assert_eq!(clamp_timeout_ms(1000), 1000);
        assert_eq!(clamp_timeout_ms(c_int::MAX as u64 + 1), c_int::MAX);
    }

    #[test]
    fn selects_java_compatible_serial_baud_candidates() {
        assert_eq!(
            serial_baud_candidates(None),
            vec![LOW_SERIAL_BAUD_RATE, HIGH_SERIAL_BAUD_RATE]
        );
        assert_eq!(serial_baud_candidates(Some(115_200)), vec![115_200]);
    }

    #[test]
    fn builds_hidraw_reports_with_report_id_prefix() {
        let report = build_hidraw_output_report(7, 8, &[0xFE, 0xAA]).unwrap();
        assert_eq!(report, vec![7, 0xFE, 0xAA, 0, 0, 0, 0, 0]);
        assert!(build_hidraw_output_report(0, 2, &[1, 2]).is_err());
    }

    #[test]
    fn parses_hidraw_uevent_and_detects_apc_vendor() {
        let values = parse_uevent(
            r#"
            HID_ID=0003:0000051D:00000003
            HID_NAME=American Power Conversion UPS
            HID_UNIQ=ASERIAL
            "#,
        );

        assert_eq!(
            find_uevent_value(&values, "HID_NAME").as_deref(),
            Some("American Power Conversion UPS")
        );
        assert!(is_apc_hid_id("0003:0000051D:00000003"));
        assert!(is_apc_hid_id("0003:051d:0002"));
        assert!(!is_apc_hid_id("0003:046D:0001"));
    }

    #[test]
    fn maps_hiddev_state_bits_to_line_state() {
        assert_eq!(
            line_state_from_hid_state(Some(1), Some(0)),
            LineState::Online
        );
        assert_eq!(
            line_state_from_hid_state(Some(0), Some(0)),
            LineState::OnBattery
        );
        assert_eq!(
            line_state_from_hid_state(Some(1), Some(1)),
            LineState::OnBattery
        );
        assert_eq!(line_state_from_hid_state(None, None), LineState::Unknown);
    }

    #[test]
    fn normalizes_hiddev_battery_voltage() {
        assert_eq!(i32_to_battery_voltage(1350), Some(13.5));
        assert_eq!(i32_to_battery_voltage(13), Some(13.0));
        assert_eq!(i32_to_battery_voltage(-1), None);
    }

    #[test]
    fn hiddev_state_read_errors_request_reopen() {
        let ok = Ok(Some(1));
        let missing = Ok(None);
        let err = Err(app_error("stale hiddev fd"));

        assert!(!hiddev_state_read_should_reopen(&ok, &missing));
        assert!(hiddev_state_read_should_reopen(&err, &ok));
        assert!(hiddev_state_read_should_reopen(&ok, &err));
        assert_eq!(
            first_hiddev_state_read_error(&err, &ok).to_string(),
            "stale hiddev fd"
        );
    }

    #[test]
    fn finds_device_conflicts_in_proc_and_skips_self_and_upsctl() {
        let root =
            std::env::temp_dir().join(format!("openapc-proc-conflicts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let proc_root = root.join("proc");
        let dev_dir = root.join("dev");
        fs::create_dir_all(&dev_dir).unwrap();
        let target_dev = dev_dir.join("hiddev0");
        fs::write(&target_dev, b"").unwrap();
        let other_dev = dev_dir.join("null");
        fs::write(&other_dev, b"").unwrap();

        let create_proc = |pid: u32, comm: &str, fd_targets: &[&Path]| {
            let fd_dir = proc_root.join(pid.to_string()).join("fd");
            fs::create_dir_all(&fd_dir).unwrap();
            fs::write(
                proc_root.join(pid.to_string()).join("comm"),
                format!("{comm}\n"),
            )
            .unwrap();
            for (index, target) in fd_targets.iter().enumerate() {
                std::os::unix::fs::symlink(target, fd_dir.join(index.to_string())).unwrap();
            }
        };

        create_proc(100, "openapc-agent", &[&target_dev]);
        create_proc(101, "openapc-upsctl", &[&target_dev]);
        create_proc(102, "upowerd", &[&other_dev, &target_dev]);
        create_proc(103, "apcupsd", &[&target_dev]);
        create_proc(104, "systemd-journal", &[&other_dev]);

        let conflicts = find_device_conflicts_in_proc(&proc_root, &target_dev, 100);
        assert_eq!(
            conflicts,
            vec![
                DeviceConflictProcess {
                    pid: 103,
                    process_name: "apcupsd".to_string(),
                    device_path: target_dev.to_string_lossy().into_owned(),
                },
                DeviceConflictProcess {
                    pid: 102,
                    process_name: "upowerd".to_string(),
                    device_path: target_dev.to_string_lossy().into_owned(),
                },
            ]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn c_abi_struct_sizes_match_linux_ioctl_definitions() {
        assert_eq!(std::mem::size_of::<Termios>(), 60);
        assert_eq!(std::mem::size_of::<PollFd>(), 8);
        assert_eq!(std::mem::size_of::<HiddevEvent>(), 8);
        assert_eq!(std::mem::size_of::<HiddevDevInfo>(), 0x1c);
        assert_eq!(std::mem::size_of::<HiddevReportInfo>(), 0x0c);
        assert_eq!(std::mem::size_of::<HiddevFieldInfo>(), 0x38);
        assert_eq!(std::mem::size_of::<HiddevUsageRef>(), 0x18);
        assert_eq!(std::mem::size_of::<HiddevUsageRefMulti>(), 0x101c);

        let ioctl_size = |request: c_ulong| ((request >> 16) & 0x3fff) as usize;
        assert_eq!(
            ioctl_size(HIDIOCGDEVINFO),
            std::mem::size_of::<HiddevDevInfo>()
        );
        assert_eq!(
            ioctl_size(HIDIOCSREPORT),
            std::mem::size_of::<HiddevReportInfo>()
        );
        assert_eq!(
            ioctl_size(HIDIOCGREPORTINFO),
            std::mem::size_of::<HiddevReportInfo>()
        );
        assert_eq!(
            ioctl_size(HIDIOCGFIELDINFO),
            std::mem::size_of::<HiddevFieldInfo>()
        );
        assert_eq!(
            ioctl_size(HIDIOCGUSAGE),
            std::mem::size_of::<HiddevUsageRef>()
        );
        assert_eq!(
            ioctl_size(HIDIOCSUSAGE),
            std::mem::size_of::<HiddevUsageRef>()
        );
        assert_eq!(
            ioctl_size(HIDIOCGUCODE),
            std::mem::size_of::<HiddevUsageRef>()
        );
        assert_eq!(
            ioctl_size(HIDIOCSUSAGES),
            std::mem::size_of::<HiddevUsageRefMulti>()
        );
    }
}
