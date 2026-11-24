use openapc::notify::{Notifier, NotifyTarget};

fn main() {
    if let Err(err) = run() {
        eprintln!("openapc-notify: {err}");
        std::process::exit(1);
    }
}

fn run() -> openapc::AppResult<()> {
    let mut title = "OpenAPC".to_string();
    let mut users = Vec::new();
    let mut all = false;
    let mut message_parts = Vec::new();
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--title" => title = required_string("--title", args.next())?,
            "--user" => users.push(required_string("--user", args.next())?),
            "--all" => all = true,
            "-h" | "--help" => {
                print_usage();
                return Ok(());
            }
            "-V" | "--version" => {
                println!("openapc-notify {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            value => message_parts.push(value.to_string()),
        }
    }

    if message_parts.is_empty() {
        return Err(openapc::app_error("message is required"));
    }

    let target = if all || users.is_empty() {
        NotifyTarget::All
    } else {
        NotifyTarget::Users(users)
    };
    Notifier::default().notify(&target, &title, &message_parts.join(" "))?;
    Ok(())
}

fn required_string(name: &str, value: Option<String>) -> openapc::AppResult<String> {
    value.ok_or_else(|| openapc::app_error(format!("{name} requires a value")))
}

fn print_usage() {
    println!("Usage: openapc-notify [--title TEXT] [--all | --user USER] MESSAGE...");
}
