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
    fn classifies_powerchute_usage_coverage() {
        let test = find_usage_by_name("self-test").unwrap();
        let coverage = usage_coverage(test);
        assert_eq!(coverage.domain, "diagnostic");
        assert_eq!(coverage.access, "command");
        assert_eq!(coverage.risk, "test");
        assert_eq!(
            coverage.openapc,
            "test-status,self-test,read-setting,write-setting"
        );

        let shutdown = find_usage_by_name("POWERSUMMARY_DELAY_BEFORE_SHUTDOWN").unwrap();
        let coverage = usage_coverage(shutdown);
        assert_eq!(coverage.domain, "power-control");
        assert_eq!(coverage.risk, "power");
    }
}
