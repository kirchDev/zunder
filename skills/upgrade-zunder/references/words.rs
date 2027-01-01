use clap::Subcommand;
use std::{collections::BTreeMap, process::ExitCode};
use zunder::{
    App, Builtin, Globals, Outcome,
    output::{self, Schema},
};

#[derive(Subcommand)]
enum Command {
    /// Count words in a line of text.
    Count {
        #[arg(long)]
        lines: bool,
        text: String,
    },
}

// The consumer exposes its description through the info command.
trait About {
    fn about(self, text: &'static str) -> Self;
}

impl About for App<'_, Command> {
    fn about(self, text: &'static str) -> Self {
        self.builtin(Builtin::Info, move |_, _| {
            Outcome::Success(format!("{text}\n"))
        })
    }
}

fn handle(Command::Count { lines, text }: Command, globals: &Globals) -> Outcome {
    let count = if lines {
        text.lines().count()
    } else {
        text.split_whitespace().count()
    };
    Outcome::Success(match globals.schema {
        None => format!("{count}\n"),
        Some(Schema::Legacy) => format!("{{\"count\":{count}}}\n"),
        Some(Schema::V1) => {
            let bytes = output::envelope("count", Ok(BTreeMap::from([("count", count)]))).unwrap();
            String::from_utf8(bytes).unwrap()
        }
    })
}

fn main() -> ExitCode {
    let app =
        App::new("words", env!("CARGO_PKG_VERSION"), handle).legacy_json("count", Schema::Legacy);
    app.about("Counts words and lines").run()
}

#[test]
fn count_words() {
    let mut stdout = Vec::new();
    let code = App::new("words", "1.4.0", handle).run_from(
        ["words", "count", "two words"],
        &mut stdout,
        &mut Vec::new(),
    );
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(stdout, b"2\n");
}
