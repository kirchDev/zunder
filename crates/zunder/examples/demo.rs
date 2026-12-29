use std::process::ExitCode;

use clap::Subcommand;
use zunder::{App, BuildIdentity, Globals, Info, Outcome};

#[derive(Subcommand)]
enum Tool {
    /// Count the words in a line of text.
    Count { text: String },
}

fn handle(Tool::Count { text }: Tool, _: &Globals) -> Outcome {
    Outcome::Success(format!("{}\n", text.split_whitespace().count()))
}

fn main() -> ExitCode {
    let version = env!("CARGO_PKG_VERSION");
    let build = BuildIdentity::development(
        version,
        Some("1"),
        "0123456789abcdef0123456789abcdef01234567",
    )
    .expect("valid sample build");
    App::new("demo", version, handle)
        .info(Info::new(&build))
        .run()
}
