mod config;

use clap::{Parser, Subcommand};
use config::Sample;
use std::path::PathBuf;
use std::process::ExitCode;
use zunder_config::Loader;

#[derive(Parser)]
enum Cli {
    #[command(subcommand)]
    Config(Action),
}

#[derive(Subcommand)]
enum Action {
    Init {
        #[arg(long)]
        config: Option<PathBuf>,
    },
    Validate {
        #[arg(long)]
        config: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let Cli::Config(action) = Cli::parse();
    let Ok(cwd) = std::env::current_dir() else {
        eprintln!("Cannot determine the working directory.");
        return ExitCode::from(2);
    };
    let loader = Loader::<Sample>::new(&cwd).with_env(|name| std::env::var_os(name));
    let result = match action {
        Action::Init { config } => loader.init(config.as_deref()).map(|_| ()),
        Action::Validate { config } => loader.validate(config.as_deref()).map(|_| ()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}
