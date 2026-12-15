#[cfg(target_os = "linux")]
use std::fs::File;
#[cfg(target_os = "linux")]
use std::io::{BufRead, BufReader};
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::thread;
#[cfg(target_os = "linux")]
use std::time::Duration;

#[cfg(target_os = "linux")]
use openapc::config::AgentConfig;
#[cfg(target_os = "linux")]
use openapc::events::Event;
#[cfg(target_os = "linux")]
use openapc::powerchute;
#[cfg(target_os = "linux")]
use openapc::{app_error, AppResult};

#[cfg(target_os = "linux")]
fn main() {
    if let Err(err) = run() {
        eprintln!("openapc-upsctl: {err}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-V" | "--version" => {
                println!("openapc-upsctl {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "-h" | "--help" => {
                print_usage();
                return;
            }
            _ => {}
        }
    }
    eprintln!("openapc-upsctl: hiddev UPS control is currently implemented for Linux only");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
struct Options {
    device: Option<PathBuf>,
    allow_write: bool,
    allow_power_off: bool,
    command: Command,
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
enum Command {
    List,
    Settings,
    Coverage,
    Read { target: HidTarget },
    Write { target: HidTarget, value: i32 },
    ReadSetting { name: String },
    WriteSetting { name: String, value: String },
    TestStatus,
    SelfTest,
    RuntimeCalibration,
    AbortRuntimeCalibration,
    Events { path: Option<PathBuf> },
    ShutdownTarget,
    ShutdownAfterDelay { seconds: i32 },
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HidTarget {
    Usage(u32),
    Path { collection: u32, usage_code: u32 },
}

#[cfg(target_os = "linux")]
fn run() -> AppResult<()> {
    let options = Options::from_env_args()?;

    let Options {
        device,
        allow_write,
        allow_power_off,
        command,
    } = options;

    let command = match command {
        Command::Events { path } => return print_events(path),
        command => command,
    };

    let device = match device {
        Some(path) => path,
        None => {
            openapc::linux::first_apc_hiddev_device()?
                .ok_or_else(|| {
                    app_error("no APC hiddev device found; pass --device /dev/usb/hiddevN")
                })?
                .path
        }
    };
    let driver = openapc::linux::open_hiddev_standard_ups(&device)?;

    match command {
        Command::List => {
            println!("device={}", device.display());
            for usage in driver.usages() {
                let value = driver
                    .read_hid_location(usage)
                    .map(|value| value.to_string())
                    .unwrap_or_else(|err| format!("error:{err}"));
                println!(
                    "path={} usage=0x{:08x} name={} report_type={} report_id={} report_fields={} application=0x{:08x} physical=0x{:08x} logical=0x{:08x} logical_min={} logical_max={} physical_min={} physical_max={} field_index={} usage_index={} value={}",
                    display_hid_path(usage),
                    usage.usage_code(),
                    powerchute_usage_name(usage).unwrap_or("-"),
                    report_type_name(usage.report_type()),
                    usage.report_id(),
                    usage.report_fields(),
                    usage.application(),
                    usage.physical(),
                    usage.logical(),
                    usage.logical_minimum(),
                    usage.logical_maximum(),
                    usage.physical_minimum(),
                    usage.physical_maximum(),
                    usage.field_index(),
                    usage.usage_index(),
                    value
                );
            }
        }
        Command::Settings => {
            println!("device={}", device.display());
            for setting in powerchute::POWERCHUTE_USB_USAGES {
                let target = powerchute_usage_target(setting);
                match read_target(&driver, target) {
                    Ok(value) => println!(
                        "name={} target={} available=true value={value} decoded={}",
                        setting.name,
                        target_name(target),
                        powerchute::describe_value(setting, value)
                    ),
                    Err(err) => println!(
                        "name={} target={} available=false error={err}",
                        setting.name,
                        target_name(target)
                    ),
                }
            }
        }
        Command::Coverage => {
            println!("device={}", device.display());
            for setting in powerchute::POWERCHUTE_USB_USAGES {
                let target = powerchute_usage_target(setting);
                let coverage = powerchute::usage_coverage(setting);
                let value_info = powerchute::value_info(setting);
                let unit = value_info.unit.unwrap_or("-");
                let range = setting_range(&driver, setting);
                let values =
                    setting_allowed_values(setting, range).unwrap_or_else(|| "-".to_string());
                let range_label = range
                    .map(|range| format!("{}..{}", range.minimum, range.maximum))
                    .unwrap_or_else(|| "-".to_string());
                match read_target(&driver, target) {
                    Ok(value) => println!(
                        "name={} target={} domain={} access={} risk={} openapc={} value_kind={} unit={} range={} values={} available=true value={value} decoded={}",
                        setting.name,
                        target_name(target),
                        coverage.domain,
                        coverage.access,
                        coverage.risk,
                        coverage.openapc,
                        value_info.kind,
                        unit,
                        range_label,
                        values,
                        powerchute::describe_value(setting, value)
                    ),
                    Err(err) => println!(
                        "name={} target={} domain={} access={} risk={} openapc={} value_kind={} unit={} range={} values={} available=false error={err}",
                        setting.name,
                        target_name(target),
                        coverage.domain,
                        coverage.access,
                        coverage.risk,
                        coverage.openapc,
                        value_info.kind,
                        unit,
                        range_label,
                        values
                    ),
                }
            }
        }
        Command::Read { target } => {
            let value = read_target(&driver, target)?;
            println!("target={} value={value}", target_name(target));
        }
        Command::Write { target, value } => {
            if !allow_write {
                return Err(app_error(
                    "write requires --allow-write; feature writes may change UPS behavior",
                ));
            }
            if is_power_control_target(target) && !allow_power_off {
                return Err(app_error(format!(
                    "{} controls UPS output power and requires --allow-power-off",
                    target_name(target)
                )));
            }
            write_target(&driver, target, value)?;
            let current = read_target(&driver, target)?;
            println!(
                "target={} written={value} current={current}",
                target_name(target)
            );
        }
        Command::ReadSetting { name } => {
            let setting = find_powerchute_usage_by_name(&name)?;
            let target = powerchute_usage_target(setting);
            let value = read_target(&driver, target)?;
            println!(
                "name={} target={} value={value} decoded={}",
                setting.name,
                target_name(target),
                powerchute::describe_value(setting, value)
            );
        }
        Command::WriteSetting { name, value } => {
            if !allow_write {
                return Err(app_error(
                    "write-setting requires --allow-write; feature writes may change UPS behavior",
                ));
            }
            let setting = find_powerchute_usage_by_name(&name)?;
            if !powerchute::is_named_write_supported(setting) {
                return Err(app_error(format!(
                    "{} is read-only in the PowerChute capability model; use raw write TARGET VALUE for low-level experiments",
                    setting.name
                )));
            }
            if powerchute::usage_coverage(setting).risk == "power" && !allow_power_off {
                return Err(app_error(format!(
                    "{} controls UPS output power and requires --allow-power-off",
                    setting.name
                )));
            }
            let parsed_value = powerchute::parse_value(setting, &value).map_err(app_error)?;
            let target = powerchute_usage_target(setting);
            if let Some(range) = setting_range(&driver, setting) {
                if powerchute::is_credible_range(setting, range.minimum, range.maximum)
                    && (parsed_value < range.minimum || parsed_value > range.maximum)
                {
                    return Err(app_error(format!(
                        "{} value {parsed_value} is outside device range {}..={}",
                        setting.name, range.minimum, range.maximum
                    )));
                }
            }
            write_target(&driver, target, parsed_value)?;
            let current = read_target(&driver, target)?;
            println!(
                "name={} target={} written={parsed_value} input={} current={current} decoded={}",
                setting.name,
                target_name(target),
                value,
                powerchute::describe_value(setting, current)
            );
        }
        Command::TestStatus => {
            let value = read_target(&driver, HID_TARGET_TEST)?;
            println!(
                "target={} value={value} status={}",
                target_name(HID_TARGET_TEST),
                powerchute::describe_test_status(value)
            );
        }
        Command::SelfTest => {
            if !allow_write {
                return Err(app_error(
                    "self-test requires --allow-write; this starts a UPS battery self-test",
                ));
            }
            write_target(&driver, HID_TARGET_TEST, 0)?;
            thread::sleep(Duration::from_secs(2));
            write_target(&driver, HID_TARGET_TEST, 1)?;
            let current = read_target(&driver, HID_TARGET_TEST)?;
            println!(
                "target={} cleared=0 written=1 current={} status={}",
                target_name(HID_TARGET_TEST),
                current,
                powerchute::describe_test_status(current)
            );
        }
        Command::RuntimeCalibration => {
            if !allow_write {
                return Err(app_error(
                    "runtime-calibration requires --allow-write; this starts a UPS runtime calibration",
                ));
            }
            write_target(&driver, HID_TARGET_TEST, 0)?;
            thread::sleep(Duration::from_secs(2));
            write_target(&driver, HID_TARGET_TEST, 2)?;
            let current = read_target(&driver, HID_TARGET_TEST)?;
            println!(
                "target={} cleared=0 written=2 current={} status={}",
                target_name(HID_TARGET_TEST),
                current,
                powerchute::describe_test_status(current)
            );
        }
        Command::AbortRuntimeCalibration => {
            if !allow_write {
                return Err(app_error(
                    "abort-runtime-calibration requires --allow-write; this aborts a UPS runtime calibration",
                ));
            }
            write_target(&driver, HID_TARGET_TEST, 0)?;
            write_target(&driver, HID_TARGET_TEST, 3)?;
            let current = read_target(&driver, HID_TARGET_TEST)?;
            println!(
                "target={} cleared=0 written=3 current={} status={}",
                target_name(HID_TARGET_TEST),
                current,
                powerchute::describe_test_status(current)
            );
        }
        Command::ShutdownTarget => {
            let target = choose_shutdown_target(&driver)?;
            let current = read_target(&driver, target)?;
            println!("target={} current={current}", target_name(target));
        }
        Command::ShutdownAfterDelay { seconds } => {
            if !allow_power_off {
                return Err(app_error(
                    "shutdown-after-delay requires --allow-power-off; this may turn UPS output off",
                ));
            }
            let delay_secs = u64::try_from(seconds)
                .map_err(|_| app_error("delay seconds must be non-negative"))?;
            let ((collection, usage_code), value) =
                driver.execute_powerchute_shutdown_after_delay(delay_secs)?;
            let target = HidTarget::Path {
                collection,
                usage_code,
            };
            let current = read_target(&driver, target)?;
            println!(
                "target={} delay_secs={seconds} written={value} current={current}",
                target_name(target)
            );
        }
        Command::Events { .. } => unreachable!("events is handled before opening the UPS device"),
    }

    Ok(())
}

#[cfg(target_os = "linux")]
impl Options {
    fn from_env_args() -> AppResult<Self> {
        let mut device = None;
        let mut allow_write = false;
        let mut allow_power_off = false;
        let mut positional = Vec::new();
        let mut args = std::env::args().skip(1);

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--device" | "--hiddev" => {
                    device = Some(PathBuf::from(expect_string_value(&arg, args.next())?));
                }
                "--allow-write" => allow_write = true,
                "--allow-power-off" => allow_power_off = true,
                "-h" | "--help" => {
                    print_usage();
                    std::process::exit(0);
                }
                "-V" | "--version" => {
                    println!("openapc-upsctl {}", env!("CARGO_PKG_VERSION"));
                    std::process::exit(0);
                }
                _ if arg.starts_with('-') => {
                    return Err(app_error(format!("unknown argument: {arg}")));
                }
                _ => positional.push(arg),
            }
        }

        let command = parse_command(&positional)?;
        Ok(Self {
            device,
            allow_write,
            allow_power_off,
            command,
        })
    }
}

#[cfg(target_os = "linux")]
fn parse_command(args: &[String]) -> AppResult<Command> {
    match args {
        [command] if command == "list" => Ok(Command::List),
        [command] if command == "settings" => Ok(Command::Settings),
        [command] if command == "coverage" || command == "capabilities" => Ok(Command::Coverage),
        [command, target] if command == "read" => Ok(Command::Read {
            target: parse_target(target)?,
        }),
        [command, target, value] if command == "write" => Ok(Command::Write {
            target: parse_target(target)?,
            value: value
                .parse::<i32>()
                .map_err(|_| app_error(format!("invalid i32 value: {value}")))?,
        }),
        [command, name] if command == "read-setting" || command == "get" => {
            Ok(Command::ReadSetting { name: name.clone() })
        }
        [command, name, value] if command == "write-setting" || command == "set" => {
            Ok(Command::WriteSetting {
                name: name.clone(),
                value: value.clone(),
            })
        }
        [command] if command == "test-status" => Ok(Command::TestStatus),
        [command] if command == "self-test" => Ok(Command::SelfTest),
        [command] if command == "runtime-calibration" => Ok(Command::RuntimeCalibration),
        [command] if command == "abort-runtime-calibration" => Ok(Command::AbortRuntimeCalibration),
        [command] if command == "events" => Ok(Command::Events { path: None }),
        [command, path] if command == "events" => Ok(Command::Events {
            path: Some(PathBuf::from(path)),
        }),
        [command] if command == "shutdown-target" => Ok(Command::ShutdownTarget),
        [command, seconds] if command == "shutdown-after-delay" => {
            let seconds = seconds
                .parse::<i32>()
                .map_err(|_| app_error(format!("invalid delay seconds: {seconds}")))?;
            if seconds < 0 {
                return Err(app_error("delay seconds must be non-negative"));
            }
            Ok(Command::ShutdownAfterDelay { seconds })
        }
        [] => Err(app_error(
            "missing command; use list, settings, coverage, events, read, or write",
        )),
        _ => Err(app_error(
            "invalid command; use list, settings, coverage, events [PATH], read TARGET, write TARGET VALUE, read-setting NAME, write-setting NAME VALUE, test-status, self-test, runtime-calibration, abort-runtime-calibration, shutdown-target, or shutdown-after-delay SECONDS",
        )),
    }
}

#[cfg(target_os = "linux")]
fn print_events(path: Option<PathBuf>) -> AppResult<()> {
    let path = event_log_path(path)?;
    let file = File::open(&path)?;

    println!("event_log={}", path.display());
    for line in BufReader::new(file).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }

        if let Some(event) = Event::parse_log_line(&line) {
            println!(
                "timestamp_secs={} id={} kind={} severity={} message={}",
                event.timestamp_secs,
                event.id(),
                event.kind,
                event.kind.severity(),
                event.message
            );
        } else {
            println!("malformed=true line={line}");
        }
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn event_log_path(explicit: Option<PathBuf>) -> AppResult<PathBuf> {
    if let Some(path) = explicit {
        return Ok(path);
    }

    let config_path = default_agent_config_path();
    let config = AgentConfig::from_optional_file(config_path.as_deref())?;
    if let Some(path) = config.event_log {
        return Ok(path);
    }

    let packaged_default = PathBuf::from("/var/log/openapc/events.log");
    if packaged_default.exists() {
        return Ok(packaged_default);
    }

    Err(app_error(
        "no event log configured; pass openapc-upsctl events PATH or set [events] event_log",
    ))
}

#[cfg(target_os = "linux")]
fn default_agent_config_path() -> Option<PathBuf> {
    [
        "/etc/openapc/openapc.toml",
        "/usr/local/etc/openapc/openapc.toml",
    ]
    .iter()
    .find(|path| std::path::Path::new(path).exists())
    .map(PathBuf::from)
}

#[cfg(target_os = "linux")]
fn parse_target(value: &str) -> AppResult<HidTarget> {
    if value.contains(':') {
        let parts = value.split(':').collect::<Vec<_>>();
        if parts.len() != 4 {
            return Err(app_error(format!("invalid HID path: {value}")));
        }
        let collection = (parse_u16_component(parts[0])? << 16) | parse_u16_component(parts[1])?;
        let usage_code = (parse_u16_component(parts[2])? << 16) | parse_u16_component(parts[3])?;
        Ok(HidTarget::Path {
            collection,
            usage_code,
        })
    } else {
        Ok(HidTarget::Usage(parse_usage_code(value)?))
    }
}

#[cfg(target_os = "linux")]
fn parse_u16_component(value: &str) -> AppResult<u32> {
    let parsed = parse_usage_code(value)?;
    if parsed > 0xffff {
        Err(app_error(format!(
            "HID path component is too large: {value}"
        )))
    } else {
        Ok(parsed)
    }
}

#[cfg(target_os = "linux")]
fn parse_usage_code(value: &str) -> AppResult<u32> {
    if let Some(hex) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).map_err(|_| app_error(format!("invalid usage code: {value}")))
    } else {
        value
            .parse::<u32>()
            .map_err(|_| app_error(format!("invalid usage code: {value}")))
    }
}

#[cfg(target_os = "linux")]
fn read_target(
    driver: &openapc::linux::HiddevStandardUpsDriver,
    target: HidTarget,
) -> AppResult<i32> {
    match target {
        HidTarget::Usage(usage_code) => driver.read_hid_usage(usage_code),
        HidTarget::Path {
            collection,
            usage_code,
        } => driver.read_hid_path(collection, usage_code),
    }
}

#[cfg(target_os = "linux")]
fn write_target(
    driver: &openapc::linux::HiddevStandardUpsDriver,
    target: HidTarget,
    value: i32,
) -> AppResult<()> {
    match target {
        HidTarget::Usage(usage_code) => driver.write_hid_usage(usage_code, value),
        HidTarget::Path {
            collection,
            usage_code,
        } => driver.write_hid_path(collection, usage_code, value),
    }
}

#[cfg(target_os = "linux")]
fn choose_shutdown_target(
    driver: &openapc::linux::HiddevStandardUpsDriver,
) -> AppResult<HidTarget> {
    let (collection, usage_code) = driver.powerchute_shutdown_target()?;
    Ok(HidTarget::Path {
        collection,
        usage_code,
    })
}

#[cfg(target_os = "linux")]
fn is_power_control_target(target: HidTarget) -> bool {
    match target {
        HidTarget::Path {
            collection,
            usage_code,
        } => powerchute::find_usage(collection, usage_code)
            .is_some_and(|setting| powerchute::usage_coverage(setting).risk == "power"),
        HidTarget::Usage(usage_code) => powerchute::POWERCHUTE_USB_USAGES
            .iter()
            .filter(|setting| setting.path.usage_code == usage_code)
            .any(|setting| powerchute::usage_coverage(setting).risk == "power"),
    }
}

#[cfg(target_os = "linux")]
const fn hid_target_from_path(path: powerchute::HidPath) -> HidTarget {
    HidTarget::Path {
        collection: path.collection,
        usage_code: path.usage_code,
    }
}

#[cfg(target_os = "linux")]
const HID_TARGET_TEST: HidTarget = hid_target_from_path(powerchute::HID_PATH_TEST);

#[cfg(target_os = "linux")]
fn target_name(target: HidTarget) -> String {
    match target {
        HidTarget::Usage(usage_code) => format!("0x{usage_code:08x}"),
        HidTarget::Path {
            collection,
            usage_code,
        } => hid_path(collection, usage_code),
    }
}

#[cfg(target_os = "linux")]
fn display_hid_path(usage: &openapc::linux::HiddevUsageLocation) -> String {
    if let Some(entry) = powerchute_usage(usage) {
        entry.path.display()
    } else {
        hid_path(usage.application(), usage.usage_code())
    }
}

#[cfg(target_os = "linux")]
fn hid_path(collection: u32, usage_code: u32) -> String {
    format!(
        "0x{:x}:0x{:x}:0x{:x}:0x{:x}",
        collection >> 16,
        collection & 0xffff,
        usage_code >> 16,
        usage_code & 0xffff
    )
}

#[cfg(target_os = "linux")]
fn powerchute_usage_name(usage: &openapc::linux::HiddevUsageLocation) -> Option<&'static str> {
    powerchute_usage(usage).map(|entry| entry.name)
}

#[cfg(target_os = "linux")]
fn powerchute_usage(
    usage: &openapc::linux::HiddevUsageLocation,
) -> Option<&'static powerchute::PowerChuteUsage> {
    find_powerchute_usage(usage.physical(), usage.usage_code())
        .or_else(|| find_powerchute_usage(usage.application(), usage.usage_code()))
        .or_else(|| find_powerchute_usage(usage.logical(), usage.usage_code()))
}

#[cfg(target_os = "linux")]
fn find_powerchute_usage(
    collection: u32,
    usage_code: u32,
) -> Option<&'static powerchute::PowerChuteUsage> {
    powerchute::find_usage(collection, usage_code)
}

#[cfg(target_os = "linux")]
fn find_powerchute_usage_by_name(name: &str) -> AppResult<&'static powerchute::PowerChuteUsage> {
    powerchute::find_usage_by_name(name)
        .ok_or_else(|| app_error(format!("unknown PowerChute HID setting: {name}")))
}

#[cfg(target_os = "linux")]
fn powerchute_usage_target(entry: &powerchute::PowerChuteUsage) -> HidTarget {
    HidTarget::Path {
        collection: entry.path.collection,
        usage_code: entry.path.usage_code,
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy)]
struct SettingRange {
    minimum: i32,
    maximum: i32,
}

#[cfg(target_os = "linux")]
fn setting_range(
    driver: &openapc::linux::HiddevStandardUpsDriver,
    setting: &powerchute::PowerChuteUsage,
) -> Option<SettingRange> {
    driver
        .hid_path_range(setting.path.collection, setting.path.usage_code)
        .ok()
        .flatten()
        .map(|range| SettingRange {
            minimum: range.minimum,
            maximum: range.maximum,
        })
}

#[cfg(target_os = "linux")]
fn setting_allowed_values(
    setting: &powerchute::PowerChuteUsage,
    _range: Option<SettingRange>,
) -> Option<String> {
    powerchute::describe_allowed_values(setting)
}

#[cfg(target_os = "linux")]
fn report_type_name(report_type: u32) -> &'static str {
    match report_type {
        1 => "input",
        2 => "output",
        3 => "feature",
        _ => "unknown",
    }
}

#[cfg(target_os = "linux")]
fn expect_string_value(name: &str, value: Option<String>) -> AppResult<String> {
    value.ok_or_else(|| app_error(format!("{name} requires a value")))
}

fn print_usage() {
    println!(
        "Usage:
  openapc-upsctl [-h|--help] [-V|--version]
  openapc-upsctl [--device /dev/usb/hiddevN] list
  openapc-upsctl [--device /dev/usb/hiddevN] settings
  openapc-upsctl [--device /dev/usb/hiddevN] coverage
  openapc-upsctl [--device /dev/usb/hiddevN] read TARGET
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-write write TARGET VALUE
  openapc-upsctl [--device /dev/usb/hiddevN] read-setting NAME
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-write write-setting NAME VALUE
  openapc-upsctl [--device /dev/usb/hiddevN] test-status
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-write self-test
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-write runtime-calibration
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-write abort-runtime-calibration
  openapc-upsctl events [PATH]
  openapc-upsctl [--device /dev/usb/hiddevN] shutdown-target
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-power-off shutdown-after-delay SECONDS

events reads PATH, the configured [events] event_log, or the packaged default
/var/log/openapc/events.log. It does not open the UPS device.

TARGET can be a HID usage code such as 0x00840057 or a PowerChute HID path
such as 0x84:0x1c:0x84:0x57.

NAME can be a PowerChute HID name from settings, such as BATTERY_CAPACITY,
AUDIBLE_ALARM_CONTROL, INPUT_LOW_VOLTAGE_XFER, or APC_TRANSFER_SENSITIVITY.
Common aliases such as battery, alarm, low-transfer, high-transfer, runtime,
load, sensitivity, self-test, and test-schedule are also accepted.

VALUE can be a raw integer. For mapped enum settings, labels such as high,
medium, low, enabled, disabled, never, on-startup, every-7-days-since-last-test,
every-14-days-since-last-test, startup-plus-7-days, startup-plus-14-days
(plus aliases off, at-startup, weekly, biweekly) are also accepted."
    );
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn parses_setting_commands() {
        let command = parse_command(&["settings".to_string()]).unwrap();
        assert!(matches!(command, Command::Settings));

        let command = parse_command(&["coverage".to_string()]).unwrap();
        assert!(matches!(command, Command::Coverage));

        let command = parse_command(&["capabilities".to_string()]).unwrap();
        assert!(matches!(command, Command::Coverage));

        let command = parse_command(&["read-setting".to_string(), "battery".to_string()]).unwrap();
        assert!(matches!(command, Command::ReadSetting { name } if name == "battery"));

        let command = parse_command(&[
            "write-setting".to_string(),
            "sensitivity".to_string(),
            "2".to_string(),
        ])
        .unwrap();
        assert!(matches!(
            command,
            Command::WriteSetting { name, value } if name == "sensitivity" && value == "2"
        ));

        let command = parse_command(&[
            "write-setting".to_string(),
            "sensitivity".to_string(),
            "high".to_string(),
        ])
        .unwrap();
        assert!(matches!(
            command,
            Command::WriteSetting { name, value } if name == "sensitivity" && value == "high"
        ));

        let command = parse_command(&["test-status".to_string()]).unwrap();
        assert!(matches!(command, Command::TestStatus));

        let command = parse_command(&["self-test".to_string()]).unwrap();
        assert!(matches!(command, Command::SelfTest));

        let command = parse_command(&["runtime-calibration".to_string()]).unwrap();
        assert!(matches!(command, Command::RuntimeCalibration));

        let command = parse_command(&["abort-runtime-calibration".to_string()]).unwrap();
        assert!(matches!(command, Command::AbortRuntimeCalibration));

        let command = parse_command(&["events".to_string()]).unwrap();
        assert!(matches!(command, Command::Events { path: None }));

        let command =
            parse_command(&["events".to_string(), "/tmp/openapc-events.log".to_string()]).unwrap();
        assert!(
            matches!(command, Command::Events { path: Some(path) } if path.as_path() == std::path::Path::new("/tmp/openapc-events.log"))
        );
    }
}
