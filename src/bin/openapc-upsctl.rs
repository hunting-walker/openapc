use std::path::PathBuf;
use std::thread;
use std::time::Duration;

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
    WriteSetting { name: String, value: i32 },
    TestStatus,
    SelfTest,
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
    let device = match options.device {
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

    match options.command {
        Command::List => {
            println!("device={}", device.display());
            for usage in driver.usages() {
                let value = driver
                    .read_hid_location(usage)
                    .map(|value| value.to_string())
                    .unwrap_or_else(|err| format!("error:{err}"));
                println!(
                    "path={} usage=0x{:08x} name={} report_type={} report_id={} report_fields={} application=0x{:08x} physical=0x{:08x} logical=0x{:08x} field_index={} usage_index={} value={}",
                    display_hid_path(usage),
                    usage.usage_code(),
                    powerchute_usage_name(usage).unwrap_or("-"),
                    report_type_name(usage.report_type()),
                    usage.report_id(),
                    usage.report_fields(),
                    usage.application(),
                    usage.physical(),
                    usage.logical(),
                    usage.field_index(),
                    usage.usage_index(),
                    value
                );
            }
        }
        Command::Settings => {
            println!("device={}", device.display());
            for setting in POWERCHUTE_USB_USAGES {
                let target = powerchute_usage_target(setting);
                match read_target(&driver, target) {
                    Ok(value) => println!(
                        "name={} target={} available=true value={value}",
                        setting.name,
                        target_name(target)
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
            for setting in POWERCHUTE_USB_USAGES {
                let target = powerchute_usage_target(setting);
                let coverage = powerchute_usage_coverage(setting);
                match read_target(&driver, target) {
                    Ok(value) => println!(
                        "name={} target={} domain={} access={} risk={} openapc={} available=true value={value}",
                        setting.name,
                        target_name(target),
                        coverage.domain,
                        coverage.access,
                        coverage.risk,
                        coverage.openapc
                    ),
                    Err(err) => println!(
                        "name={} target={} domain={} access={} risk={} openapc={} available=false error={err}",
                        setting.name,
                        target_name(target),
                        coverage.domain,
                        coverage.access,
                        coverage.risk,
                        coverage.openapc
                    ),
                }
            }
        }
        Command::Read { target } => {
            let value = read_target(&driver, target)?;
            println!("target={} value={value}", target_name(target));
        }
        Command::Write { target, value } => {
            if !options.allow_write {
                return Err(app_error(
                    "write requires --allow-write; feature writes may change UPS behavior",
                ));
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
                "name={} target={} value={value}",
                setting.name,
                target_name(target)
            );
        }
        Command::WriteSetting { name, value } => {
            if !options.allow_write {
                return Err(app_error(
                    "write-setting requires --allow-write; feature writes may change UPS behavior",
                ));
            }
            let setting = find_powerchute_usage_by_name(&name)?;
            let target = powerchute_usage_target(setting);
            write_target(&driver, target, value)?;
            let current = read_target(&driver, target)?;
            println!(
                "name={} target={} written={value} current={current}",
                setting.name,
                target_name(target)
            );
        }
        Command::TestStatus => {
            let value = read_target(&driver, HID_TARGET_TEST)?;
            println!(
                "target={} value={value} status={}",
                target_name(HID_TARGET_TEST),
                describe_test_status(value)
            );
        }
        Command::SelfTest => {
            if !options.allow_write {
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
                describe_test_status(current)
            );
        }
        Command::ShutdownTarget => {
            let target = choose_shutdown_target(&driver)?;
            let current = read_target(&driver, target)?;
            println!("target={} current={current}", target_name(target));
        }
        Command::ShutdownAfterDelay { seconds } => {
            if !options.allow_power_off {
                return Err(app_error(
                    "shutdown-after-delay requires --allow-power-off; this may turn UPS output off",
                ));
            }
            let target = choose_shutdown_target(&driver)?;
            let value = shutdown_write_value(target, seconds);
            write_target(&driver, target, value)?;
            let current = read_target(&driver, target)?;
            println!(
                "target={} delay_secs={seconds} written={value} current={current}",
                target_name(target)
            );
        }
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
                value: value
                    .parse::<i32>()
                    .map_err(|_| app_error(format!("invalid i32 value: {value}")))?,
            })
        }
        [command] if command == "test-status" => Ok(Command::TestStatus),
        [command] if command == "self-test" => Ok(Command::SelfTest),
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
            "missing command; use list, settings, coverage, read, or write",
        )),
        _ => Err(app_error(
            "invalid command; use list, settings, coverage, read TARGET, write TARGET VALUE, read-setting NAME, write-setting NAME VALUE, test-status, self-test, shutdown-target, or shutdown-after-delay SECONDS",
        )),
    }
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
fn shutdown_write_value(target: HidTarget, seconds: i32) -> i32 {
    if target == pc_path_target(0xff86, 0x05, 0xff86, 0x7c) {
        1
    } else {
        seconds
    }
}

#[cfg(target_os = "linux")]
const fn pc_path_target(
    collection_page: u32,
    collection_usage: u32,
    usage_page: u32,
    usage: u32,
) -> HidTarget {
    HidTarget::Path {
        collection: (collection_page << 16) | collection_usage,
        usage_code: (usage_page << 16) | usage,
    }
}

#[cfg(target_os = "linux")]
const HID_TARGET_TEST: HidTarget = pc_path_target(0x84, 0x12, 0x84, 0x58);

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
        hid_path(entry.collection, entry.usage_code)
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
) -> Option<&'static PowerChuteUsage> {
    find_powerchute_usage(usage.physical(), usage.usage_code())
        .or_else(|| find_powerchute_usage(usage.application(), usage.usage_code()))
        .or_else(|| find_powerchute_usage(usage.logical(), usage.usage_code()))
}

#[cfg(target_os = "linux")]
fn find_powerchute_usage(collection: u32, usage_code: u32) -> Option<&'static PowerChuteUsage> {
    POWERCHUTE_USB_USAGES
        .iter()
        .find(|entry| entry.collection == collection && entry.usage_code == usage_code)
}

#[cfg(target_os = "linux")]
fn find_powerchute_usage_by_name(name: &str) -> AppResult<&'static PowerChuteUsage> {
    let normalized = normalize_setting_name(name);
    let canonical = SETTING_ALIASES
        .iter()
        .find(|(alias, _)| *alias == normalized)
        .map(|(_, target)| *target)
        .unwrap_or(normalized.as_str());

    POWERCHUTE_USB_USAGES
        .iter()
        .find(|entry| entry.name == canonical)
        .ok_or_else(|| app_error(format!("unknown PowerChute HID setting: {name}")))
}

#[cfg(target_os = "linux")]
fn normalize_setting_name(name: &str) -> String {
    name.trim()
        .chars()
        .map(|ch| match ch {
            '-' | '.' | ' ' => '_',
            _ => ch.to_ascii_uppercase(),
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn powerchute_usage_target(entry: &PowerChuteUsage) -> HidTarget {
    HidTarget::Path {
        collection: entry.collection,
        usage_code: entry.usage_code,
    }
}

#[cfg(target_os = "linux")]
fn describe_test_status(value: i32) -> String {
    let mut parts = Vec::new();
    if value == 0 {
        parts.push("no-test".to_string());
    }
    for (bit, name) in [
        (0x01, "self-test-command"),
        (0x02, "in-progress-or-warning"),
        (0x04, "battery-self-test"),
        (0x08, "runtime-calibration-or-abort"),
        (0x10, "aborted-or-refused"),
        (0x20, "passed"),
    ] {
        if value & bit != 0 {
            parts.push(name.to_string());
        }
    }
    if value & !0x3f != 0 {
        parts.push(format!("unknown-bits=0x{:x}", value & !0x3f));
    }
    parts.join(",")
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

#[cfg(target_os = "linux")]
struct PowerChuteUsage {
    name: &'static str,
    collection: u32,
    usage_code: u32,
}

#[cfg(target_os = "linux")]
struct PowerChuteCoverage {
    domain: &'static str,
    access: &'static str,
    risk: &'static str,
    openapc: &'static str,
}

#[cfg(target_os = "linux")]
fn powerchute_usage_coverage(entry: &PowerChuteUsage) -> PowerChuteCoverage {
    let domain = match entry.name {
        "UPS_NAME_READ" | "MANUFACTURER_NAME" | "SERIAL_NUMBER" | "PRODUCT" => "identity",
        "BATTERY_PRESENT"
        | "NEEDS_REPLACEMENT"
        | "LOW_RUNTIME_WARNING"
        | "RUNTIME_REMAINING"
        | "BATTERY_TEMPERATURE"
        | "VOLTAGE_DC"
        | "BATTERY_CAPACITY"
        | "BATTERY_PACKS"
        | "APC_REMAINING_CAPACITY_BEFORE_TURN_ON"
        | "INSTALL_DATE" => "battery",
        "AC_PRESENT" | "DISCHARGING" | "OVERLOAD" | "APC_UPS_STATUS" | "APC_LINE_FAIL_CAUSE" => {
            "state"
        }
        "INPUT_FREQUENCY"
        | "INPUT_VOLTAGE_AC"
        | "INPUT_HI_VOLTAGE_XFER"
        | "INPUT_LOW_VOLTAGE_XFER"
        | "APC_TRANSFER_SENSITIVITY" => "input",
        "CONFIG_VOLTAGE" | "OUTPUT_FREQUENCY" | "OUTPUT_VOLTAGE_AC" | "PERCENT_LOAD"
        | "OUTPUT_CURRENT_AC" => "output",
        "TEST" | "APC_TEST_SCHEDULE" => "diagnostic",
        "AUDIBLE_ALARM_CONTROL" => "ui",
        _ if entry.name.contains("SHUTDOWN")
            || entry.name.contains("REBOOT")
            || entry.name.contains("STARTUP")
            || entry.name.contains("TURN_ON")
            || entry.name.contains("BYPASS") =>
        {
            "power-control"
        }
        _ => "other",
    };

    let access = match entry.name {
        "TEST"
        | "APC_BYPASS_INVERTER_CMD"
        | "APCGENERAL_APC_SHUTDOWN_AFTER_DELAY"
        | "APCGENERAL_APC_DELAY_BEFORE_SHUTDOWN"
        | "APCGENERAL_DELAY_BEFORE_SHUTDOWN"
        | "OUTPUT_APC_DELAY_BEFORE_SHUTDOWN"
        | "POWERSUMMARY_DELAY_BEFORE_SHUTDOWN"
        | "OUTPUT_DELAY_BEFORE_SHUTDOWN" => "command",
        "AUDIBLE_ALARM_CONTROL"
        | "APC_TEST_SCHEDULE"
        | "INPUT_HI_VOLTAGE_XFER"
        | "INPUT_LOW_VOLTAGE_XFER"
        | "APC_TRANSFER_SENSITIVITY"
        | "CONFIG_VOLTAGE"
        | "APC_REMAINING_CAPACITY_BEFORE_TURN_ON"
        | "APC_DELAY_BEFORE_TURN_ON"
        | "OUTPUT_DELAY_BEFORE_STARTUP"
        | "DELAY_BEFORE_REBOOT"
        | "APC_SHUTDOWN_DELAY" => "read-write",
        _ => "read",
    };

    let risk = match domain {
        "power-control" => "power",
        "diagnostic" if entry.name == "TEST" => "test",
        "input" | "output" | "ui" | "diagnostic" => "config",
        _ => "read-only",
    };

    let openapc = match entry.name {
        "BATTERY_CAPACITY" | "RUNTIME_REMAINING" | "PERCENT_LOAD" | "AC_PRESENT"
        | "DISCHARGING" => "agent-snapshot",
        "TEST" => "test-status,self-test,read-setting,write-setting",
        "POWERSUMMARY_DELAY_BEFORE_SHUTDOWN"
        | "APCGENERAL_APC_SHUTDOWN_AFTER_DELAY"
        | "APCGENERAL_APC_DELAY_BEFORE_SHUTDOWN"
        | "APCGENERAL_DELAY_BEFORE_SHUTDOWN"
        | "OUTPUT_APC_DELAY_BEFORE_SHUTDOWN"
        | "OUTPUT_DELAY_BEFORE_SHUTDOWN" => {
            "shutdown-target,shutdown-after-delay,read-setting,write-setting"
        }
        _ if access == "read" => "settings,read-setting",
        _ => "settings,read-setting,write-setting",
    };

    PowerChuteCoverage {
        domain,
        access,
        risk,
        openapc,
    }
}

#[cfg(target_os = "linux")]
const SETTING_ALIASES: &[(&str, &str)] = &[
    ("ALARM", "AUDIBLE_ALARM_CONTROL"),
    ("AUDIBLE_ALARM", "AUDIBLE_ALARM_CONTROL"),
    ("BEEP", "AUDIBLE_ALARM_CONTROL"),
    ("BATTERY", "BATTERY_CAPACITY"),
    ("BATTERY_CAPACITY_PERCENT", "BATTERY_CAPACITY"),
    ("BATTERY_TEST", "TEST"),
    ("BATTERY_TEST_SCHEDULE", "APC_TEST_SCHEDULE"),
    ("CAPACITY", "BATTERY_CAPACITY"),
    ("HIGH_TRANSFER", "INPUT_HI_VOLTAGE_XFER"),
    ("HIGH_TRANSFER_VOLTAGE", "INPUT_HI_VOLTAGE_XFER"),
    ("LOW_TRANSFER", "INPUT_LOW_VOLTAGE_XFER"),
    ("LOW_TRANSFER_VOLTAGE", "INPUT_LOW_VOLTAGE_XFER"),
    ("LOAD", "PERCENT_LOAD"),
    ("RUNTIME", "RUNTIME_REMAINING"),
    ("SENSITIVITY", "APC_TRANSFER_SENSITIVITY"),
    ("SELF_TEST", "TEST"),
    ("TEST_SCHEDULE", "APC_TEST_SCHEDULE"),
    ("TRANSFER_SENSITIVITY", "APC_TRANSFER_SENSITIVITY"),
];

#[cfg(target_os = "linux")]
const POWERCHUTE_USB_USAGES: &[PowerChuteUsage] = &[
    pc_usage("UPS_NAME_READ", 0x84, 0x04, 0x84, 0x01),
    pc_usage("MANUFACTURER_NAME", 0x84, 0x04, 0x84, 0xfd),
    pc_usage("SERIAL_NUMBER", 0x84, 0x04, 0x84, 0xff),
    pc_usage("PRODUCT", 0x84, 0x04, 0x84, 0xfe),
    pc_usage("AUDIBLE_ALARM_CONTROL", 0x84, 0x04, 0x84, 0x5a),
    pc_usage("BATTERY_PRESENT", 0x84, 0x02, 0x85, 0xd1),
    pc_usage("NEEDS_REPLACEMENT", 0x84, 0x02, 0x85, 0x4b),
    pc_usage("AC_PRESENT", 0x84, 0x02, 0x85, 0xd0),
    pc_usage("OVERLOAD", 0x84, 0x02, 0x84, 0x65),
    pc_usage("DISCHARGING", 0x84, 0x02, 0x85, 0x45),
    pc_usage("LOW_RUNTIME_WARNING", 0x84, 0x12, 0x85, 0x2a),
    pc_usage("RUNTIME_REMAINING", 0x84, 0x12, 0x85, 0x68),
    pc_usage("BATTERY_TEMPERATURE", 0x84, 0x12, 0x84, 0x36),
    pc_usage("VOLTAGE_DC", 0x84, 0x12, 0x84, 0x30),
    pc_usage(
        "APC_REMAINING_CAPACITY_BEFORE_TURN_ON",
        0x84,
        0x12,
        0xff86,
        0x19,
    ),
    pc_usage("INSTALL_DATE", 0x84, 0x12, 0x85, 0x85),
    pc_usage("APC_TEST_SCHEDULE", 0x84, 0x12, 0xff86, 0x1a),
    pc_usage("TEST", 0x84, 0x12, 0x84, 0x58),
    pc_usage("BATTERY_CAPACITY", 0x84, 0x12, 0x85, 0x66),
    pc_usage("BATTERY_PACKS", 0x84, 0x12, 0xff86, 0x1b),
    pc_usage("INPUT_FREQUENCY", 0x84, 0x1a, 0x84, 0x32),
    pc_usage("INPUT_VOLTAGE_AC", 0x84, 0x1a, 0x84, 0x30),
    pc_usage("INPUT_HI_VOLTAGE_XFER", 0x84, 0x1a, 0x84, 0x54),
    pc_usage("INPUT_LOW_VOLTAGE_XFER", 0x84, 0x1a, 0x84, 0x53),
    pc_usage("APC_TRANSFER_SENSITIVITY", 0x84, 0x1a, 0xff86, 0x61),
    pc_usage("APC_LINE_FAIL_CAUSE", 0x84, 0x1a, 0xff86, 0x52),
    pc_usage("CONFIG_VOLTAGE", 0x84, 0x1c, 0x84, 0x40),
    pc_usage("OUTPUT_FREQUENCY", 0x84, 0x1c, 0x84, 0x32),
    pc_usage("OUTPUT_VOLTAGE_AC", 0x84, 0x1c, 0x84, 0x30),
    pc_usage("PERCENT_LOAD", 0x84, 0x1c, 0x84, 0x35),
    pc_usage("OUTPUT_CURRENT_AC", 0x84, 0x1c, 0x84, 0x31),
    pc_usage("OUTPUT_DELAY_BEFORE_SHUTDOWN", 0x84, 0x1c, 0x84, 0x57),
    pc_usage("APC_SHUTDOWN_DELAY", 0x84, 0x1c, 0xff86, 0x76),
    pc_usage("DELAY_BEFORE_REBOOT", 0x84, 0x1c, 0x84, 0x55),
    pc_usage("APC_DELAY_BEFORE_TURN_ON", 0x84, 0x1c, 0xff86, 0x7e),
    pc_usage("OUTPUT_DELAY_BEFORE_STARTUP", 0x84, 0x1c, 0x84, 0x56),
    pc_usage("APC_BYPASS_INVERTER_CMD", 0x84, 0x1c, 0xff86, 0x84),
    pc_usage("APC_UPS_STATUS", 0x84, 0x24, 0xff86, 0x60),
    pc_usage("POWERSUMMARY_DELAY_BEFORE_SHUTDOWN", 0x84, 0x24, 0x84, 0x57),
    pc_usage(
        "APCGENERAL_APC_DELAY_BEFORE_SHUTDOWN",
        0xff86,
        0x05,
        0xff86,
        0x7d,
    ),
    pc_usage(
        "APCGENERAL_APC_SHUTDOWN_AFTER_DELAY",
        0xff86,
        0x05,
        0xff86,
        0x7c,
    ),
    pc_usage("APCGENERAL_DELAY_BEFORE_SHUTDOWN", 0xff86, 0x05, 0x84, 0x57),
    pc_usage("OUTPUT_APC_DELAY_BEFORE_SHUTDOWN", 0x84, 0x1c, 0xff86, 0x7d),
];

#[cfg(target_os = "linux")]
const fn pc_usage(
    name: &'static str,
    app_page: u32,
    app_usage: u32,
    usage_page: u32,
    usage: u32,
) -> PowerChuteUsage {
    PowerChuteUsage {
        name,
        collection: (app_page << 16) | app_usage,
        usage_code: (usage_page << 16) | usage,
    }
}

#[cfg(target_os = "linux")]
fn print_usage() {
    println!(
        "Usage:
  openapc-upsctl [--device /dev/usb/hiddevN] list
  openapc-upsctl [--device /dev/usb/hiddevN] settings
  openapc-upsctl [--device /dev/usb/hiddevN] coverage
  openapc-upsctl [--device /dev/usb/hiddevN] read TARGET
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-write write TARGET VALUE
  openapc-upsctl [--device /dev/usb/hiddevN] read-setting NAME
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-write write-setting NAME VALUE
  openapc-upsctl [--device /dev/usb/hiddevN] test-status
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-write self-test
  openapc-upsctl [--device /dev/usb/hiddevN] shutdown-target
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-power-off shutdown-after-delay SECONDS

TARGET can be a HID usage code such as 0x00840057 or a PowerChute HID path
such as 0x84:0x1c:0x84:0x57.

NAME can be a PowerChute HID name from settings, such as BATTERY_CAPACITY,
AUDIBLE_ALARM_CONTROL, INPUT_LOW_VOLTAGE_XFER, or APC_TRANSFER_SENSITIVITY.
Common aliases such as battery, alarm, low-transfer, high-transfer, runtime,
load, sensitivity, self-test, and test-schedule are also accepted."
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
            Command::WriteSetting { name, value } if name == "sensitivity" && value == 2
        ));

        let command = parse_command(&["test-status".to_string()]).unwrap();
        assert!(matches!(command, Command::TestStatus));

        let command = parse_command(&["self-test".to_string()]).unwrap();
        assert!(matches!(command, Command::SelfTest));
    }

    #[test]
    fn resolves_setting_aliases() {
        assert_eq!(
            find_powerchute_usage_by_name("low-transfer").unwrap().name,
            "INPUT_LOW_VOLTAGE_XFER"
        );
        assert_eq!(
            find_powerchute_usage_by_name("sensitivity").unwrap().name,
            "APC_TRANSFER_SENSITIVITY"
        );
        assert_eq!(
            find_powerchute_usage_by_name("AUDIBLE_ALARM_CONTROL")
                .unwrap()
                .name,
            "AUDIBLE_ALARM_CONTROL"
        );
        assert_eq!(
            find_powerchute_usage_by_name("self-test").unwrap().name,
            "TEST"
        );
        assert_eq!(
            find_powerchute_usage_by_name("test-schedule").unwrap().name,
            "APC_TEST_SCHEDULE"
        );
    }

    #[test]
    fn describes_test_status_bits() {
        assert_eq!(describe_test_status(0), "no-test");
        assert_eq!(describe_test_status(0x21), "self-test-command,passed");
        assert_eq!(
            describe_test_status(0x42),
            "in-progress-or-warning,unknown-bits=0x40"
        );
    }

    #[test]
    fn classifies_powerchute_usage_coverage() {
        let test = find_powerchute_usage_by_name("self-test").unwrap();
        let coverage = powerchute_usage_coverage(test);
        assert_eq!(coverage.domain, "diagnostic");
        assert_eq!(coverage.access, "command");
        assert_eq!(coverage.risk, "test");
        assert_eq!(
            coverage.openapc,
            "test-status,self-test,read-setting,write-setting"
        );

        let shutdown = find_powerchute_usage_by_name("POWERSUMMARY_DELAY_BEFORE_SHUTDOWN").unwrap();
        let coverage = powerchute_usage_coverage(shutdown);
        assert_eq!(coverage.domain, "power-control");
        assert_eq!(coverage.risk, "power");
    }
}
