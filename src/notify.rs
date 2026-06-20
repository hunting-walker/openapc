use std::io::{self, Write};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyTarget {
    All,
    Users(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct Notifier {
    enabled: bool,
}

impl Default for Notifier {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Notifier {
    pub fn disabled() -> Self {
        Self { enabled: false }
    }

    pub fn notify(&self, target: &NotifyTarget, title: &str, message: &str) -> io::Result<()> {
        if !self.enabled {
            return Ok(());
        }

        let payload = format!("\n\n\t {title}: {message} \n\n");
        match target {
            NotifyTarget::All => run_with_stdin("wall", &[], &payload),
            NotifyTarget::Users(users) => {
                for user in users {
                    run_with_stdin("write", &[user.as_str()], &payload)?;
                }
                Ok(())
            }
        }
    }
}

fn run_with_stdin(program: &str, args: &[&str], payload: &str) -> io::Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(stdin) = child.stdin.as_mut() {
        stdin.write_all(payload.as_bytes())?;
    }

    let status = child.wait()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::Other,
            format!("{program} exited with {status}"),
        ))
    }
}
