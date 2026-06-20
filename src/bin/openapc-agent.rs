fn main() {
    if let Err(err) = openapc::agent::AgentOptions::from_env_args()
        .and_then(openapc::agent::run_from_options)
    {
        eprintln!("openapc-agent: {err}");
        std::process::exit(1);
    }
}
