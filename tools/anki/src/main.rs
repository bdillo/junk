use anki::client::AnkiClient;
use anki::types::{EndpointUrl, DEFAULT_URL};
use anki::{run, Cli, Outcome};
use clap::Parser;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run_cli(cli) {
        Ok(Outcome::Ok) => ExitCode::SUCCESS,
        Ok(Outcome::Failed) => ExitCode::FAILURE,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run_cli(cli: Cli) -> Result<Outcome, String> {
    let url = match cli.url.clone() {
        Some(url) => url,
        None => match std::env::var("ANKI_CONNECT_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
        {
            Some(raw) => EndpointUrl::parse(&raw)?,
            None => EndpointUrl::parse(DEFAULT_URL)?,
        },
    };
    let api_key = std::env::var("ANKI_CONNECT_API_KEY").ok();
    let client = AnkiClient::new(url, api_key);
    run(
        cli,
        &client,
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
    )
}
