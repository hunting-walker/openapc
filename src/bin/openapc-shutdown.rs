use openapc::shutdown::{run_after_delay, ShutdownOperation, ShutdownRequest};

fn main() {
    if let Err(err) = run() {
        eprintln!("openapc-shutdown: {err}");
        std::process::exit(1);
    }
}

fn run() -> openapc::AppResult<()> {
    let mut request = ShutdownRequest::default();
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--delay" => request.delay_secs = required_u64("--delay", args.next())?,
            "--grace" => request.grace_secs = required_u64("--grace", args.next())?,
            "--message" => request.message = required_string("--message", args.next())?,
            "--execute" => request.execute = true,
            "--reboot" => request.operation = ShutdownOperation::Reboot,
            "-h" | "--help" => {
                print_usage();
                return Ok(());
            }
            "-V" | "--version" => {
                println!("openapc-shutdown {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            value if !value.starts_with('-') => request.delay_secs = value.parse::<u64>()?,
            _ => return Err(openapc::app_error(format!("unknown argument: {arg}"))),
        }
    }

    let planned = run_after_delay(request)?;
    if planned.execute {
        println!("executed: {}", planned.render());
    } else {
        println!("dry-run: {}", planned.render());
    }
    Ok(())
}

fn required_string(name: &str, value: Option<String>) -> openapc::AppResult<String> {
    value.ok_or_else(|| openapc::app_error(format!("{name} requires a value")))
}

fn required_u64(name: &str, value: Option<String>) -> openapc::AppResult<u64> {
    Ok(required_string(name, value)?.parse::<u64>()?)
}

fn print_usage() {
    println!(
        "Usage: openapc-shutdown [SECONDS] [--delay N] [--grace N] [--message TEXT] [--reboot] [--execute]"
    );
    println!("Without --execute this prints the shutdown command instead of running it.");
}
