use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::raw::{c_int, c_short, c_ulong};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use crate::microlink::{
    parse_usb_report, BufferedDeviceTranslator, DeviceTranslator, MultiByteMessage, Row,
    SerialStreamTranslator, DEFAULT_SERIAL_DELAY_MS, HIGH_SERIAL_BAUD_RATE, LOW_SERIAL_BAUD_RATE,
    NAK,
};
use crate::{app_error, AppResult};

const NCCS: usize = 32;
const O_NOCTTY: c_int = 0o400;
const TCSANOW: c_int = 0;
const TCIOFLUSH: c_int = 2;
const POLLIN: c_short = 0x0001;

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

extern "C" {
    fn tcgetattr(fd: c_int, termios_p: *mut Termios) -> c_int;
    fn tcsetattr(fd: c_int, optional_actions: c_int, termios_p: *const Termios) -> c_int;
    fn cfsetispeed(termios_p: *mut Termios, speed: u32) -> c_int;
    fn cfsetospeed(termios_p: *mut Termios, speed: u32) -> c_int;
    fn tcflush(fd: c_int, queue_selector: c_int) -> c_int;
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
}

#[derive(Debug)]
pub struct LinuxSerialPort {
    file: File,
    original_termios: Option<Termios>,
    read_timeout_ms: c_int,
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

    pub fn flush_input_output(&self) -> io::Result<()> {
        cvt(unsafe { tcflush(self.file.as_raw_fd(), TCIOFLUSH) }).map(|_| ())
    }

    fn wait_readable(&self) -> io::Result<bool> {
        let mut fd = PollFd {
            fd: self.file.as_raw_fd(),
            events: POLLIN,
            revents: 0,
        };
        match cvt(unsafe { poll(&mut fd, 1, self.read_timeout_ms) })? {
            0 => Ok(false),
            _ => Ok(fd.revents & POLLIN != 0),
        }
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
                io::ErrorKind::TimedOut,
                "serial read returned no data",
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

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NOCTTY)
            .open(path)?;

        Ok(Self {
            file,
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
        let mut fd = PollFd {
            fd: self.file.as_raw_fd(),
            events: POLLIN,
            revents: 0,
        };
        match cvt(unsafe { poll(&mut fd, 1, self.read_timeout_ms) })? {
            0 => Ok(false),
            _ => Ok(fd.revents & POLLIN != 0),
        }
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
}

pub fn open_microlink_hidraw(
    path: impl AsRef<Path>,
    report_id: u8,
    report_size: usize,
) -> AppResult<HidrawMicroLinkTranslator> {
    HidrawMicroLinkTranslator::open(path, report_id, report_size)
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
}
