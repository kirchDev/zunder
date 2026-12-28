use std::process::ExitCode;

use clap::Subcommand;
use zunder::{App, Builtin, Globals, Outcome};

#[derive(Subcommand)]
enum Tool {
    /// Count the words in a line of text.
    Count { text: String },
}

fn handle(Tool::Count { text }: Tool, _: &Globals) -> Outcome {
    Outcome::Success(format!("{}\n", text.split_whitespace().count()))
}

fn main() -> ExitCode {
    App::new("demo", env!("CARGO_PKG_VERSION"), handle)
        .builtin(Builtin::Info, |tree, _| {
            Outcome::Success(tree.render_version())
        })
        .run()
}
