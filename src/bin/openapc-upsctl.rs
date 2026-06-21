use std::path::PathBuf;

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
    Read { target: HidTarget },
    Write { target: HidTarget, value: i32 },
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
        [command, target] if command == "read" => Ok(Command::Read {
            target: parse_target(target)?,
        }),
        [command, target, value] if command == "write" => Ok(Command::Write {
            target: parse_target(target)?,
            value: value
                .parse::<i32>()
                .map_err(|_| app_error(format!("invalid i32 value: {value}")))?,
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
        [] => Err(app_error("missing command; use list, read, or write")),
        _ => Err(app_error(
            "invalid command; use list, read TARGET, write TARGET VALUE, shutdown-target, or shutdown-after-delay SECONDS",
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
    let fixed_command = pc_path_target(0xff86, 0x05, 0xff86, 0x7c);
    let power_summary_delay = pc_path_target(0x84, 0x24, 0x84, 0x57);
    if read_target(driver, fixed_command).is_ok()
        && read_target(driver, power_summary_delay).is_ok()
    {
        return Ok(power_summary_delay);
    }

    for target in [
        pc_path_target(0xff86, 0x05, 0xff86, 0x7d),
        fixed_command,
        pc_path_target(0x84, 0x1c, 0xff86, 0x7d),
        pc_path_target(0xff86, 0x05, 0x84, 0x57),
        pc_path_target(0x84, 0x1c, 0x84, 0x57),
    ] {
        if read_target(driver, target).is_ok() {
            return Ok(target);
        }
    }

    Err(app_error(
        "no PowerChute-compatible UPS shutdown HID path is available",
    ))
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
    pc_usage("BATTERY_CAPACITY", 0x84, 0x12, 0x85, 0x66),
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
  openapc-upsctl [--device /dev/usb/hiddevN] read TARGET
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-write write TARGET VALUE
  openapc-upsctl [--device /dev/usb/hiddevN] shutdown-target
  openapc-upsctl [--device /dev/usb/hiddevN] --allow-power-off shutdown-after-delay SECONDS

TARGET can be a HID usage code such as 0x00840057 or a PowerChute HID path
such as 0x84:0x1c:0x84:0x57."
    );
}
