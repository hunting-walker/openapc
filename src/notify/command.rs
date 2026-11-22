use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::config::CommandNotifyConfig;
use crate::{app_error, AppResult};

use super::NotificationPayload;

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_STDERR_BYTES: usize = 512;

pub(super) fn send_command(
    config: &CommandNotifyConfig,
    payload: &NotificationPayload,
    timeout: Duration,
) -> AppResult<()> {
    let mut command = Command::new(&config.program);
    command
        .args(&config.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env("OPENAPC_EVENT_KIND", &payload.event_kind)
        .env("OPENAPC_EVENT_SEVERITY", payload.severity)
        .env("OPENAPC_EVENT_TITLE", &payload.title)
        .env("OPENAPC_EVENT_MESSAGE", &payload.message)
        .env("OPENAPC_EVENT_SUMMARY", payload.summary())
        .env(
            "OPENAPC_EVENT_TIMESTAMP_SECS",
            payload.timestamp_secs.to_string(),
        )
        .env("OPENAPC_HOSTNAME", &payload.hostname);

    if let Some(snapshot) = &payload.snapshot {
        command.env("OPENAPC_UPS_LINE_STATE", snapshot.line_state.to_string());
        if let Some(model) = &snapshot.model {
            command.env("OPENAPC_UPS_MODEL", model);
        }
        if let Some(serial) = &snapshot.serial {
            command.env("OPENAPC_UPS_SERIAL", serial);
        }
        if let Some(percent) = snapshot.battery_capacity_percent {
            command.env("OPENAPC_UPS_BATTERY_PERCENT", percent.to_string());
        }
        if let Some(voltage) = snapshot.battery_voltage_volts {
            command.env("OPENAPC_UPS_BATTERY_VOLTAGE", format!("{voltage:.2}"));
        }
        if let Some(runtime) = snapshot.runtime_remaining_secs {
            command.env("OPENAPC_UPS_RUNTIME_SECS", runtime.to_string());
        }
        if let Some(load) = snapshot.load_percent {
            command.env("OPENAPC_UPS_LOAD_PERCENT", load.to_string());
        }
    }

    let mut child = command.spawn().map_err(|err| {
        app_error(format!(
            "failed to spawn command hook {}: {err}",
            config.program
        ))
    })?;

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                let stderr = read_stderr_snippet(&mut child);
                if stderr.is_empty() {
                    return Err(app_error(format!(
                        "command hook {} exited with {status}",
                        config.program
                    )));
                }
                return Err(app_error(format!(
                    "command hook {} exited with {status}: {stderr}",
                    config.program
                )));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(app_error(format!(
                        "command hook {} timed out after {}s",
                        config.program,
                        timeout.as_secs()
                    )));
                }
                thread::sleep(POLL_INTERVAL);
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(app_error(format!(
                    "failed while waiting for command hook {}: {err}",
                    config.program
                )));
            }
        }
    }
}

fn read_stderr_snippet(child: &mut std::process::Child) -> String {
    let Some(mut stderr) = child.stderr.take() else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = stderr
        .by_ref()
        .take(MAX_STDERR_BYTES as u64)
        .read_to_end(&mut buf);
    String::from_utf8_lossy(&buf)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Event, EventKind};
    use crate::ups::{LineState, UpsSnapshot};

    #[cfg(unix)]
    #[test]
    fn command_hook_receives_environment_variables_and_enforces_timeout() {
        let out_file =
            std::env::temp_dir().join(format!("openapc-cmd-hook-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&out_file);

        let event = Event::with_timestamp(1_760_000_000, EventKind::LowBattery, "battery low");
        let snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            battery_capacity_percent: Some(12),
            runtime_remaining_secs: Some(180),
            load_percent: Some(33),
            model: Some("BK650".to_string()),
            ..UpsSnapshot::default()
        };
        let payload = NotificationPayload::from_event(&event, "nas-01", Some(&snapshot));

        let cfg = CommandNotifyConfig {
            name: "env-check".to_string(),
            enabled: true,
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                format!(
                    "printf '%s|%s|%s|%s' \"$OPENAPC_EVENT_KIND\" \"$OPENAPC_HOSTNAME\" \"$OPENAPC_UPS_BATTERY_PERCENT\" \"$OPENAPC_UPS_MODEL\" > '{}'",
                    out_file.display()
                ),
            ],
            events: vec![EventKind::LowBattery],
            timeout_secs: Some(5),
            cooldown_secs: Some(0),
        };
        send_command(&cfg, &payload, Duration::from_secs(5)).expect("command hook succeeds");
        let written = std::fs::read_to_string(&out_file).expect("read hook output");
        assert_eq!(written, "low_battery|nas-01|12|BK650");
        let _ = std::fs::remove_file(&out_file);

        let slow_cfg = CommandNotifyConfig {
            name: "slow-hook".to_string(),
            enabled: true,
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "sleep 5".to_string()],
            events: vec![EventKind::LowBattery],
            timeout_secs: Some(1),
            cooldown_secs: Some(0),
        };
        let err = send_command(&slow_cfg, &payload, Duration::from_millis(150))
            .expect_err("slow command should time out");
        assert!(err.to_string().contains("timed out"));
    }
}
