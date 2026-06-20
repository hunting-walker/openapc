use std::fmt;
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::{app_error, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownOperation {
    Halt,
    Reboot,
}

impl fmt::Display for ShutdownOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ShutdownOperation::Halt => "halt",
            ShutdownOperation::Reboot => "reboot",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownRequest {
    pub delay_secs: u64,
    pub grace_secs: u64,
    pub message: String,
    pub execute: bool,
    pub operation: ShutdownOperation,
}

impl Default for ShutdownRequest {
    fn default() -> Self {
        Self {
            delay_secs: 60,
            grace_secs: 10,
            message: "OpenAPC has initiated a system shutdown.".to_string(),
            execute: false,
            operation: ShutdownOperation::Halt,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCommand {
    pub program: String,
    pub args: Vec<String>,
    pub execute: bool,
}

impl PlannedCommand {
    pub fn render(&self) -> String {
        let mut parts = Vec::with_capacity(self.args.len() + 1);
        parts.push(self.program.clone());
        parts.extend(self.args.iter().cloned());
        parts.join(" ")
    }
}

pub fn build_shutdown_command(request: &ShutdownRequest) -> PlannedCommand {
    let mut args = Vec::new();
    match request.operation {
        ShutdownOperation::Halt => args.push("-h".to_string()),
        ShutdownOperation::Reboot => args.push("-r".to_string()),
    }
    args.push("now".to_string());
    args.push(request.message.clone());

    PlannedCommand {
        program: "/sbin/shutdown".to_string(),
        args,
        execute: request.execute,
    }
}

pub fn run_after_delay(request: ShutdownRequest) -> AppResult<PlannedCommand> {
    let total_delay = request.delay_secs.saturating_add(request.grace_secs);
    if total_delay > 0 {
        thread::sleep(Duration::from_secs(total_delay));
    }
    execute_now(&request)
}

pub fn execute_now(request: &ShutdownRequest) -> AppResult<PlannedCommand> {
    let planned = build_shutdown_command(request);
    if !request.execute {
        return Ok(planned);
    }

    let status = Command::new(&planned.program)
        .args(&planned.args)
        .status()?;
    if !status.success() {
        return Err(app_error(format!(
            "{} exited with {status}",
            planned.program
        )));
    }

    Ok(planned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_halt_command_without_executing() {
        let request = ShutdownRequest {
            delay_secs: 0,
            grace_secs: 0,
            message: "test shutdown".to_string(),
            execute: false,
            operation: ShutdownOperation::Halt,
        };

        let planned = execute_now(&request).unwrap();
        assert_eq!(planned.program, "/sbin/shutdown");
        assert_eq!(planned.args, vec!["-h", "now", "test shutdown"]);
        assert!(!planned.execute);
    }
}
