#![forbid(unsafe_code)]
use clap::{Parser, Subcommand};
use std::{io, path::PathBuf, process::ExitCode};

mod destination;
mod plan;
mod product;
mod scaffold;
mod transaction;

#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Operation,
}

#[derive(Subcommand)]
enum Operation {
    /// Create a new tool in an absent destination.
    New {
        path: PathBuf,
        #[arg(long)]
        public_key: Option<String>,
    },
    /// Compare generated content and both permission policies offline.
    Status {
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Update generated content without discarding local edits.
    Sync {
        #[arg(default_value = ".")]
        path: PathBuf,
    },
}

fn execute(op: Operation) -> io::Result<bool> {
    match op {
        Operation::Status { path } => {
            let _lock = destination::existing(&path, true)?;
            if transaction::pending(&path)? {
                println!("pending recovery: run sync");
                return Ok(true);
            }
            let drift = plan::Plan::read(&path)?.report();
            Ok(policy(&path)? || drift)
        }
        Operation::Sync { path } => {
            let _lock = destination::existing(&path, false)?;
            if transaction::pending(&path)? {
                transaction::recover(&path)?;
                println!("restored previous files; run sync again");
                return Ok(true);
            }
            plan::Plan::read(&path)?.apply(&path)
        }
        Operation::New { path, public_key } => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| io::Error::other("missing tool name"))?;
            product::validate_new(name, public_key.as_deref())?;
            destination::create(&path, name, |path| {
                scaffold::materialize(path, name, public_key.as_deref())?;
                if plan::Plan::read(path)?.apply(path)? {
                    return Err(io::Error::other("inconsistent scaffold"));
                }
                Ok(())
            })?;
            Ok(false)
        }
    }
}

fn main() -> ExitCode {
    match execute(Cli::parse().command) {
        Ok(findings) => ExitCode::from(u8::from(findings)),
        Err(error) => {
            eprintln!("zunder: {error}");
            ExitCode::from(2)
        }
    }
}

// Evaluate the bundled checker, never executable code from the inspected project.
fn policy(path: &std::path::Path) -> io::Result<bool> {
    for file in [".claude/settings.json", ".codex/rules/default.rules"] {
        plan::read(path, file)?.ok_or_else(|| io::Error::other(format!("missing {file}")))?;
    }
    let script = include_str!("../../../scripts/check-policy-parity.ts").replace(
        "join(dirname(fileURLToPath(import.meta.url)), '..')",
        "process.cwd()",
    );
    let output = std::process::Command::new("node")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .current_dir(path)
        .args(["--input-type=module-typescript", "--eval", &script])
        .output()?;
    let problems = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() && !problems.contains("Policy parity check failed.") {
        return Err(io::Error::other(
            "could not check policy files with Node 24",
        ));
    }
    print!("{}{}", String::from_utf8_lossy(&output.stdout), problems);
    Ok(!output.status.success())
}

#[cfg(all(test, unix))]
mod recovery_tests;
