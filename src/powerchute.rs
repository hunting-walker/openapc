#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidPath {
    pub collection: u32,
    pub usage_code: u32,
}

impl HidPath {
    pub const fn from_parts(
        collection_page: u32,
        collection_usage: u32,
        usage_page: u32,
        usage: u32,
    ) -> Self {
        Self {
            collection: (collection_page << 16) | collection_usage,
            usage_code: (usage_page << 16) | usage,
        }
    }

    pub fn display(self) -> String {
        format!(
            "0x{:x}:0x{:x}:0x{:x}:0x{:x}",
            self.collection >> 16,
            self.collection & 0xffff,
            self.usage_code >> 16,
            self.usage_code & 0xffff
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PowerChuteUsage {
    pub name: &'static str,
    pub path: HidPath,
}

#[derive(Debug, Clone, Copy)]
pub struct PowerChuteCoverage {
    pub domain: &'static str,
    pub access: &'static str,
    pub risk: &'static str,
    pub openapc: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerChuteValueLabel {
    pub value: i32,
    pub label: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct PowerChuteValueInfo {
    pub kind: &'static str,
    pub unit: Option<&'static str>,
    pub labels: &'static [PowerChuteValueLabel],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerChuteValueRange {
    pub minimum: i32,
    pub maximum: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeCalibrationTestState {
    Idle,
    Running,
    Finished,
    Aborted,
    Failed,
    Unknown,
}

pub const HID_PATH_TEST: HidPath = HidPath::from_parts(0x84, 0x12, 0x84, 0x58);
pub const HID_PATH_APC_SHUTDOWN_AFTER_DELAY: HidPath =
    HidPath::from_parts(0xff86, 0x05, 0xff86, 0x7c);

pub const POWERCHUTE_USB_USAGES: &[PowerChuteUsage] = &[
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

const BOOLEAN_LABELS: &[PowerChuteValueLabel] = &[value_label(0, "false"), value_label(1, "true")];

const ALARM_LABELS: &[PowerChuteValueLabel] =
    &[value_label(1, "disabled"), value_label(2, "enabled")];

const SENSITIVITY_LABELS: &[PowerChuteValueLabel] = &[
    value_label(0, "high"),
    value_label(1, "medium"),
    value_label(2, "low"),
];

const TEST_SCHEDULE_LABELS: &[PowerChuteValueLabel] = &[
    value_label(1, "never"),
    value_label(2, "on-startup"),
    value_label(4, "every-7-days-since-last-test"),
    value_label(8, "every-14-days-since-last-test"),
    value_label(16, "startup-plus-7-days"),
    value_label(32, "startup-plus-14-days"),
];

const TEST_COMMAND_LABELS: &[PowerChuteValueLabel] = &[
    value_label(0, "no-test"),
    value_label(1, "start-self-test"),
    value_label(2, "start-runtime-calibration"),
    value_label(3, "abort-runtime-calibration"),
    value_label(4, "passed"),
    value_label(5, "warning"),
    value_label(6, "error"),
    value_label(7, "aborted"),
    value_label(8, "in-progress-battery-calibration"),
    value_label(9, "none-initiated"),
    value_label(10, "result-pending-self-test"),
    value_label(11, "unavailable"),
];

const RAW_VALUE_INFO: PowerChuteValueInfo = make_value_info("raw", None, &[]);
const BOOLEAN_VALUE_INFO: PowerChuteValueInfo = make_value_info("boolean", None, BOOLEAN_LABELS);
const PERCENT_VALUE_INFO: PowerChuteValueInfo = make_value_info("integer", Some("%"), &[]);
const SECONDS_VALUE_INFO: PowerChuteValueInfo = make_value_info("integer", Some("s"), &[]);
const VOLTS_VALUE_INFO: PowerChuteValueInfo = make_value_info("integer", Some("V"), &[]);
const HERTZ_VALUE_INFO: PowerChuteValueInfo = make_value_info("integer", Some("Hz"), &[]);
const CELSIUS_VALUE_INFO: PowerChuteValueInfo = make_value_info("integer", Some("C"), &[]);
const AMPS_VALUE_INFO: PowerChuteValueInfo = make_value_info("integer", Some("A"), &[]);
const ENUM_ALARM_VALUE_INFO: PowerChuteValueInfo = make_value_info("enum", None, ALARM_LABELS);
const ENUM_SENSITIVITY_VALUE_INFO: PowerChuteValueInfo =
    make_value_info("enum", None, SENSITIVITY_LABELS);
const ENUM_TEST_SCHEDULE_VALUE_INFO: PowerChuteValueInfo =
    make_value_info("enum", None, TEST_SCHEDULE_LABELS);
const TEST_COMMAND_VALUE_INFO: PowerChuteValueInfo =
    make_value_info("command", None, TEST_COMMAND_LABELS);

pub fn find_usage(collection: u32, usage_code: u32) -> Option<&'static PowerChuteUsage> {
    POWERCHUTE_USB_USAGES
        .iter()
        .find(|entry| entry.path.collection == collection && entry.path.usage_code == usage_code)
}

pub fn find_usage_by_name(name: &str) -> Option<&'static PowerChuteUsage> {
    let normalized = normalize_setting_name(name);
    let canonical = SETTING_ALIASES
        .iter()
        .find(|(alias, _)| *alias == normalized)
        .map(|(_, target)| *target)
        .unwrap_or(normalized.as_str());

    POWERCHUTE_USB_USAGES
        .iter()
        .find(|entry| entry.name == canonical)
}

pub fn usage_coverage(entry: &PowerChuteUsage) -> PowerChuteCoverage {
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
        "diagnostic" => "test",
        "input" | "output" | "ui" => "config",
        _ => "read-only",
    };

    let openapc = match entry.name {
        "BATTERY_CAPACITY" | "RUNTIME_REMAINING" | "PERCENT_LOAD" | "AC_PRESENT"
        | "DISCHARGING" => "agent-snapshot",
        "TEST" => {
            "test-status,self-test,runtime-calibration,abort-runtime-calibration,read-setting"
        }
        "POWERSUMMARY_DELAY_BEFORE_SHUTDOWN"
        | "APCGENERAL_APC_SHUTDOWN_AFTER_DELAY"
        | "APCGENERAL_APC_DELAY_BEFORE_SHUTDOWN"
        | "APCGENERAL_DELAY_BEFORE_SHUTDOWN"
        | "OUTPUT_APC_DELAY_BEFORE_SHUTDOWN"
        | "OUTPUT_DELAY_BEFORE_SHUTDOWN" => "shutdown-target,shutdown-after-delay,read-setting",
        "APC_TEST_SCHEDULE" => "settings,read-setting,write-setting",
        _ if access == "read" => "settings,read-setting",
        _ if risk == "config" => "settings,read-setting,write-setting",
        _ => "settings,read-setting",
    };

    PowerChuteCoverage {
        domain,
        access,
        risk,
        openapc,
    }
}

pub fn is_named_write_supported(entry: &PowerChuteUsage) -> bool {
    matches!(usage_coverage(entry).access, "read-write" | "command")
}

pub fn value_info(entry: &PowerChuteUsage) -> PowerChuteValueInfo {
    match entry.name {
        "BATTERY_PRESENT" | "NEEDS_REPLACEMENT" | "AC_PRESENT" | "OVERLOAD" | "DISCHARGING" => {
            BOOLEAN_VALUE_INFO
        }
        "AUDIBLE_ALARM_CONTROL" => ENUM_ALARM_VALUE_INFO,
        "APC_TRANSFER_SENSITIVITY" => ENUM_SENSITIVITY_VALUE_INFO,
        "APC_TEST_SCHEDULE" => ENUM_TEST_SCHEDULE_VALUE_INFO,
        "TEST" => TEST_COMMAND_VALUE_INFO,
        "BATTERY_CAPACITY" | "PERCENT_LOAD" | "APC_REMAINING_CAPACITY_BEFORE_TURN_ON" => {
            PERCENT_VALUE_INFO
        }
        "RUNTIME_REMAINING"
        | "LOW_RUNTIME_WARNING"
        | "OUTPUT_DELAY_BEFORE_SHUTDOWN"
        | "APC_SHUTDOWN_DELAY"
        | "DELAY_BEFORE_REBOOT"
        | "APC_DELAY_BEFORE_TURN_ON"
        | "OUTPUT_DELAY_BEFORE_STARTUP"
        | "POWERSUMMARY_DELAY_BEFORE_SHUTDOWN"
        | "APCGENERAL_APC_DELAY_BEFORE_SHUTDOWN"
        | "APCGENERAL_APC_SHUTDOWN_AFTER_DELAY"
        | "APCGENERAL_DELAY_BEFORE_SHUTDOWN"
        | "OUTPUT_APC_DELAY_BEFORE_SHUTDOWN" => SECONDS_VALUE_INFO,
        "BATTERY_TEMPERATURE" => CELSIUS_VALUE_INFO,
        "VOLTAGE_DC"
        | "INPUT_VOLTAGE_AC"
        | "INPUT_HI_VOLTAGE_XFER"
        | "INPUT_LOW_VOLTAGE_XFER"
        | "CONFIG_VOLTAGE"
        | "OUTPUT_VOLTAGE_AC" => VOLTS_VALUE_INFO,
        "INPUT_FREQUENCY" | "OUTPUT_FREQUENCY" => HERTZ_VALUE_INFO,
        "OUTPUT_CURRENT_AC" => AMPS_VALUE_INFO,
        _ => RAW_VALUE_INFO,
    }
}

pub fn describe_value(entry: &PowerChuteUsage, value: i32) -> String {
    let info = value_info(entry);
    if let Some(label) = info.labels.iter().find(|label| label.value == value) {
        return label.label.to_string();
    }
    if let Some(unit) = info.unit {
        format!("{value}{unit}")
    } else {
        value.to_string()
    }
}

pub fn describe_allowed_values(entry: &PowerChuteUsage) -> Option<String> {
    let info = value_info(entry);
    if info.labels.is_empty() {
        return None;
    }

    Some(
        info.labels
            .iter()
            .map(|label| format!("{}:{}", label.value, label.label))
            .collect::<Vec<_>>()
            .join(","),
    )
}

pub fn is_transfer_voltage_usage(entry: &PowerChuteUsage) -> bool {
    matches!(
        entry.name,
        "INPUT_HI_VOLTAGE_XFER" | "INPUT_LOW_VOLTAGE_XFER"
    )
}

pub fn is_credible_range(entry: &PowerChuteUsage, minimum: i32, maximum: i32) -> bool {
    if maximum <= minimum {
        return false;
    }

    if !is_transfer_voltage_usage(entry) {
        return true;
    }

    minimum > 0 && maximum <= 600 && maximum - minimum <= 150
}

pub fn transfer_voltage_fallback_range(
    entry: &PowerChuteUsage,
    nominal_voltage: Option<i32>,
) -> Option<PowerChuteValueRange> {
    let nominal_voltage = normalize_nominal_voltage(nominal_voltage?)?;
    if !is_transfer_voltage_usage(entry) {
        return None;
    }

    match (nominal_voltage, entry.name) {
        (80..=109, "INPUT_HI_VOLTAGE_XFER") => Some(PowerChuteValueRange {
            minimum: 108,
            maximum: 116,
        }),
        (80..=109, "INPUT_LOW_VOLTAGE_XFER") => Some(PowerChuteValueRange {
            minimum: 84,
            maximum: 92,
        }),
        (110..=149, "INPUT_HI_VOLTAGE_XFER") => Some(PowerChuteValueRange {
            minimum: 127,
            maximum: 136,
        }),
        (110..=149, "INPUT_LOW_VOLTAGE_XFER") => Some(PowerChuteValueRange {
            minimum: 97,
            maximum: 106,
        }),
        (200..=300, "INPUT_HI_VOLTAGE_XFER") => Some(PowerChuteValueRange {
            minimum: 256,
            maximum: 278,
        }),
        (200..=300, "INPUT_LOW_VOLTAGE_XFER") => Some(PowerChuteValueRange {
            minimum: 160,
            maximum: 196,
        }),
        _ => None,
    }
}

fn normalize_nominal_voltage(value: i32) -> Option<i32> {
    if (80..=300).contains(&value) {
        Some(value)
    } else if (800..=3000).contains(&value) {
        Some((value + 5) / 10)
    } else {
        None
    }
}

pub fn parse_value(entry: &PowerChuteUsage, value: &str) -> Result<i32, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("value is empty".to_string());
    }

    if let Ok(parsed) = trimmed.parse::<i32>() {
        return Ok(parsed);
    }

    let info = value_info(entry);
    if let Some(unit) = info.unit {
        if let Some(number) = strip_ascii_suffix_ignore_case(trimmed, unit) {
            return number
                .trim()
                .parse::<i32>()
                .map_err(|_| format!("invalid {unit} value: {value}"));
        }
    }

    let normalized = normalize_value_label(trimmed);
    if entry.name == "APC_TEST_SCHEDULE" {
        match normalized.as_str() {
            "OFF" | "DISABLED" => return Ok(1),
            "ATSTARTUP" => return Ok(2),
            "WEEKLY" | "7D" | "EVERY7DAYS" => return Ok(4),
            "BIWEEKLY" | "14D" | "EVERY14DAYS" => return Ok(8),
            _ => {}
        }
    }
    if let Some(label) = info
        .labels
        .iter()
        .find(|label| normalize_value_label(label.label) == normalized)
    {
        return Ok(label.value);
    }

    if let Some(allowed) = describe_allowed_values(entry) {
        Err(format!(
            "invalid value for {}; use raw integer or one of {allowed}",
            entry.name
        ))
    } else if let Some(unit) = info.unit {
        Err(format!(
            "invalid value for {}; use a raw integer or integer with {unit} suffix",
            entry.name
        ))
    } else {
        Err(format!("invalid integer value for {}: {value}", entry.name))
    }
}

pub fn describe_test_status(value: i32) -> String {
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

pub fn classify_runtime_calibration_status(value: i32) -> RuntimeCalibrationTestState {
    match value {
        0 | 9 => RuntimeCalibrationTestState::Idle,
        1 | 2 => RuntimeCalibrationTestState::Unknown,
        3 => RuntimeCalibrationTestState::Aborted,
        4 => RuntimeCalibrationTestState::Finished,
        5 | 6 | 11 => RuntimeCalibrationTestState::Failed,
        10 => RuntimeCalibrationTestState::Unknown,
        7 => RuntimeCalibrationTestState::Aborted,
        8 => RuntimeCalibrationTestState::Running,
        _ if value & 0x08 != 0 && value & 0x02 != 0 => RuntimeCalibrationTestState::Running,
        _ if value & 0x08 != 0 && value & 0x10 != 0 => RuntimeCalibrationTestState::Aborted,
        _ if value & 0x08 != 0 && value & 0x20 != 0 => RuntimeCalibrationTestState::Finished,
        _ if value & 0x08 != 0 => RuntimeCalibrationTestState::Unknown,
        _ => RuntimeCalibrationTestState::Unknown,
    }
}

pub fn shutdown_write_value(path: HidPath, seconds: i32) -> i32 {
    if path == HID_PATH_APC_SHUTDOWN_AFTER_DELAY {
        1
    } else {
        seconds
    }
}

fn normalize_setting_name(name: &str) -> String {
    name.trim()
        .chars()
        .map(|ch| match ch {
            '-' | '.' | ' ' => '_',
            _ => ch.to_ascii_uppercase(),
        })
        .collect()
}

fn strip_ascii_suffix_ignore_case<'a>(value: &'a str, suffix: &str) -> Option<&'a str> {
    if value.len() < suffix.len() {
        return None;
    }
    let split_at = value.len() - suffix.len();
    if !value.is_char_boundary(split_at) {
        return None;
    }
    let (prefix, actual_suffix) = value.split_at(split_at);
    if actual_suffix.eq_ignore_ascii_case(suffix) {
        Some(prefix)
    } else {
        None
    }
}

fn normalize_value_label(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|ch| !matches!(ch, '-' | '_' | '.' | ' '))
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}

const fn pc_usage(
    name: &'static str,
    app_page: u32,
    app_usage: u32,
    usage_page: u32,
    usage: u32,
) -> PowerChuteUsage {
    PowerChuteUsage {
        name,
        path: HidPath::from_parts(app_page, app_usage, usage_page, usage),
    }
}

const fn value_label(value: i32, label: &'static str) -> PowerChuteValueLabel {
    PowerChuteValueLabel { value, label }
}

const fn make_value_info(
    kind: &'static str,
    unit: Option<&'static str>,
    labels: &'static [PowerChuteValueLabel],
) -> PowerChuteValueInfo {
    PowerChuteValueInfo { kind, unit, labels }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_setting_aliases() {
        assert_eq!(
            find_usage_by_name("low-transfer").unwrap().name,
            "INPUT_LOW_VOLTAGE_XFER"
        );
        assert_eq!(
            find_usage_by_name("sensitivity").unwrap().name,
            "APC_TRANSFER_SENSITIVITY"
        );
        assert_eq!(
            find_usage_by_name("AUDIBLE_ALARM_CONTROL").unwrap().name,
            "AUDIBLE_ALARM_CONTROL"
        );
        assert_eq!(find_usage_by_name("self-test").unwrap().name, "TEST");
        assert_eq!(
            find_usage_by_name("test-schedule").unwrap().name,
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
    fn classifies_runtime_calibration_test_status() {
        assert_eq!(
            classify_runtime_calibration_status(0),
            RuntimeCalibrationTestState::Idle
        );
        assert_eq!(
            classify_runtime_calibration_status(2),
            RuntimeCalibrationTestState::Unknown
        );
        assert_eq!(
            classify_runtime_calibration_status(8),
            RuntimeCalibrationTestState::Running
        );
        assert_eq!(
            classify_runtime_calibration_status(0x0a),
            RuntimeCalibrationTestState::Unknown
        );
        assert_eq!(
            classify_runtime_calibration_status(0x02),
            RuntimeCalibrationTestState::Unknown
        );
        assert_eq!(
            classify_runtime_calibration_status(0x28),
            RuntimeCalibrationTestState::Finished
        );
    }

    #[test]
    fn classifies_powerchute_usage_coverage() {
        let test = find_usage_by_name("self-test").unwrap();
        let coverage = usage_coverage(test);
        assert_eq!(coverage.domain, "diagnostic");
        assert_eq!(coverage.access, "command");
        assert_eq!(coverage.risk, "test");
        assert_eq!(
            coverage.openapc,
            "test-status,self-test,runtime-calibration,abort-runtime-calibration,read-setting"
        );

        let schedule = find_usage_by_name("test-schedule").unwrap();
        let coverage = usage_coverage(schedule);
        assert_eq!(coverage.domain, "diagnostic");
        assert_eq!(coverage.access, "read-write");
        assert_eq!(coverage.risk, "test");
        assert_eq!(coverage.openapc, "settings,read-setting,write-setting");

        let shutdown = find_usage_by_name("POWERSUMMARY_DELAY_BEFORE_SHUTDOWN").unwrap();
        let coverage = usage_coverage(shutdown);
        assert_eq!(coverage.domain, "power-control");
        assert_eq!(coverage.risk, "power");
    }

    #[test]
    fn describes_typed_values() {
        let battery = find_usage_by_name("battery").unwrap();
        assert_eq!(describe_value(battery, 95), "95%");

        let runtime = find_usage_by_name("runtime").unwrap();
        assert_eq!(describe_value(runtime, 120), "120s");

        let sensitivity = find_usage_by_name("sensitivity").unwrap();
        assert_eq!(value_info(sensitivity).kind, "enum");
        assert_eq!(describe_value(sensitivity, 0), "high");
        assert_eq!(describe_value(sensitivity, 1), "medium");
        assert_eq!(describe_value(sensitivity, 2), "low");

        let schedule = find_usage_by_name("test-schedule").unwrap();
        assert_eq!(describe_value(schedule, 8), "every-14-days-since-last-test");
        assert_eq!(
            describe_allowed_values(schedule).unwrap(),
            "1:never,2:on-startup,4:every-7-days-since-last-test,8:every-14-days-since-last-test,16:startup-plus-7-days,32:startup-plus-14-days"
        );

        let alarm = find_usage_by_name("alarm").unwrap();
        assert_eq!(describe_value(alarm, 1), "disabled");
        assert_eq!(describe_value(alarm, 2), "enabled");
    }

    #[test]
    fn classifies_named_write_support() {
        assert!(is_named_write_supported(
            find_usage_by_name("sensitivity").unwrap()
        ));
        assert!(is_named_write_supported(
            find_usage_by_name("self-test").unwrap()
        ));
        assert!(!is_named_write_supported(
            find_usage_by_name("battery").unwrap()
        ));
    }

    #[test]
    fn parses_typed_values() {
        let sensitivity = find_usage_by_name("sensitivity").unwrap();
        assert_eq!(parse_value(sensitivity, "high").unwrap(), 0);
        assert_eq!(parse_value(sensitivity, "medium").unwrap(), 1);
        assert_eq!(parse_value(sensitivity, "low").unwrap(), 2);
        assert_eq!(parse_value(sensitivity, "2").unwrap(), 2);

        let schedule = find_usage_by_name("test-schedule").unwrap();
        assert_eq!(parse_value(schedule, "on startup").unwrap(), 2);
        assert_eq!(parse_value(schedule, "off").unwrap(), 1);
        assert_eq!(parse_value(schedule, "disabled").unwrap(), 1);
        assert_eq!(parse_value(schedule, "at-startup").unwrap(), 2);
        assert_eq!(parse_value(schedule, "weekly").unwrap(), 4);
        assert_eq!(parse_value(schedule, "biweekly").unwrap(), 8);
        assert_eq!(
            parse_value(schedule, "every 14 days since last test").unwrap(),
            8
        );
        assert_eq!(parse_value(schedule, "startup plus 14 days").unwrap(), 32);

        let alarm = find_usage_by_name("alarm").unwrap();
        assert_eq!(parse_value(alarm, "enabled").unwrap(), 2);

        let low_transfer = find_usage_by_name("low-transfer").unwrap();
        assert_eq!(parse_value(low_transfer, "180V").unwrap(), 180);
        assert!(parse_value(low_transfer, "bad").is_err());
    }

    #[test]
    fn provides_powerchute_13_transfer_voltage_fallback_ranges() {
        let high_transfer = find_usage_by_name("high-transfer").unwrap();
        assert_eq!(
            transfer_voltage_fallback_range(high_transfer, Some(230)).unwrap(),
            PowerChuteValueRange {
                minimum: 256,
                maximum: 278
            }
        );
        assert_eq!(
            transfer_voltage_fallback_range(high_transfer, Some(2300)).unwrap(),
            PowerChuteValueRange {
                minimum: 256,
                maximum: 278
            }
        );

        let low_transfer = find_usage_by_name("low-transfer").unwrap();
        assert_eq!(
            transfer_voltage_fallback_range(low_transfer, Some(230)).unwrap(),
            PowerChuteValueRange {
                minimum: 160,
                maximum: 196
            }
        );
        assert_eq!(
            transfer_voltage_fallback_range(low_transfer, Some(120)).unwrap(),
            PowerChuteValueRange {
                minimum: 97,
                maximum: 106
            }
        );
        assert_eq!(
            transfer_voltage_fallback_range(high_transfer, Some(1200)).unwrap(),
            PowerChuteValueRange {
                minimum: 127,
                maximum: 136
            }
        );
        assert_eq!(
            transfer_voltage_fallback_range(low_transfer, Some(100)).unwrap(),
            PowerChuteValueRange {
                minimum: 84,
                maximum: 92
            }
        );
        assert_eq!(
            transfer_voltage_fallback_range(high_transfer, Some(100)).unwrap(),
            PowerChuteValueRange {
                minimum: 108,
                maximum: 116
            }
        );
        assert!(transfer_voltage_fallback_range(low_transfer, Some(48)).is_none());
        assert!(!is_credible_range(low_transfer, 0, 65535));
        assert!(is_credible_range(low_transfer, 160, 196));
    }

    #[test]
    fn strip_ascii_suffix_handles_multibyte_utf8_safely() {
        assert_eq!(strip_ascii_suffix_ignore_case("100秒", "s"), None);
        assert_eq!(strip_ascii_suffix_ignore_case("50％", "%"), None);
        assert_eq!(strip_ascii_suffix_ignore_case("测", "ss"), None);
        assert_eq!(strip_ascii_suffix_ignore_case("100S", "s"), Some("100"));
        assert!(parse_value(find_usage_by_name("BATTERY_CAPACITY").unwrap(), "100秒").is_err());
    }
}
