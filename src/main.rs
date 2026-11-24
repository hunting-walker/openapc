fn main() {
    let mut args = std::env::args().skip(1);
    if let Some(arg) = args.next() {
        match arg.as_str() {
            "-V" | "--version" => {
                println!("openapc {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "-h" | "--help" => {
                print_tools();
                return;
            }
            other => {
                eprintln!("openapc: unknown argument: {other}");
                print_tools();
                std::process::exit(1);
            }
        }
    }
    print_tools();
}

fn print_tools() {
    println!("OpenAPC Rust tools (v{}):", env!("CARGO_PKG_VERSION"));
    println!("  openapc-agent    daemon/event loop and REST API entry point");
    println!("  openapc-upsctl   USB HID inspection and control utility");
    println!("  openapc-shutdown delayed shutdown helper");
    println!("  openapc-notify   wall/write notification helper");
    println!();
    println!("Use <tool> --help or <tool> --version for tool-specific options.");
}
