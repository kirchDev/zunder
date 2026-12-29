#![forbid(unsafe_code)]
use clap::{Parser, Subcommand};
use std::{io, path::PathBuf, process::ExitCode};
use zunder_term::{CheckedWriter, Stream};

type Output = CheckedWriter<io::StdoutLock<'static>>;

mod brand;
mod destination;
mod pack;
mod plan;
mod product;
mod scaffold;
use zunder_reference::{transaction, writer};
#[path = "../templates/commands.rs.in"]
mod commands;

#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Operation,
}

#[derive(Subcommand)]
enum Operation {
    /// Stage a signed release for local distribution.
    Pack(pack::Pack),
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
    let mut out = CheckedWriter::new(Stream::Stdout, io::stdout().lock());
    let result = run(op, &mut out);
    out.flush()?;
    result
}

fn run(op: Operation, out: &mut Output) -> io::Result<bool> {
    match op {
        Operation::Pack(pack) => {
            pack.stage()?;
            Ok(false)
        }
        Operation::Status { path } => {
            let _lock = writer::existing(&path, true)?;
            if transaction::pending(&path)? {
                out.write_all(b"pending recovery: run sync\n")?;
                return Ok(true);
            }
            let drift = plan::Plan::read(&path, false)?.report(out)?;
            out.write_all(b"reference: live command freshness not checked\n")?;
            Ok(policy(&path, out)? || drift)
        }
        Operation::Sync { path } => {
            let _lock = writer::existing(&path, false)?;
            if transaction::pending(&path)? {
                transaction::recover(&path)?;
                out.write_all(b"restored previous files; run sync again\n")?;
                return Ok(true);
            }
            plan::Plan::read(&path, false)?.apply(&path, out)
        }
        Operation::New { path, public_key } => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| io::Error::other("missing tool name"))?;
            product::validate_new(name, public_key.as_deref())?;
            destination::create(&path, name, |path| {
                scaffold::materialize(path, name, public_key.as_deref())?;
                if plan::Plan::read(path, true)?.apply(path, out)? {
                    return Err(io::Error::other("inconsistent scaffold"));
                }
                Ok(())
            })?;
            Ok(false)
        }
    }
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            if let Err(e) = error.print()
                && e.kind() != io::ErrorKind::BrokenPipe
            {
                return ExitCode::from(2);
            }
            return ExitCode::from(error.exit_code() as u8);
        }
    };
    match execute(cli.command) {
        Ok(findings) => ExitCode::from(u8::from(findings)),
        Err(error) => {
            let mut err = CheckedWriter::new(Stream::Stderr, io::stderr().lock());
            let _ = err
                .write_all(format!("zunder: {error}\n").as_bytes())
                .and_then(|_| err.flush());
            ExitCode::from(2)
        }
    }
}

// Evaluate the bundled checker, never executable code from the inspected project.
fn policy(path: &std::path::Path, out: &mut Output) -> io::Result<bool> {
    for file in [".claude/settings.json", ".codex/rules/default.rules"] {
        writer::read(path, file)?.ok_or_else(|| io::Error::other(format!("missing {file}")))?;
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
    out.write_all(&output.stdout)?;
    out.write_all(&output.stderr)?;
    Ok(!output.status.success())
}

#[cfg(all(test, unix))]
mod recovery_tests;
