use std::process::ExitCode;

use batstat::{run, Cli};
use clap::Parser;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            if let Some(code) = err.exit_code {
                if !err.message.is_empty() {
                    eprintln!("{}", err.message);
                }
                return ExitCode::from(code);
            }
            eprintln!("{}", err.message);
            ExitCode::from(1)
        }
    }
}
