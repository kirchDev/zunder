# Count words with the source facade

This example uses Rust 1.100.1 and the unpublished `zunder` 0.0.0 at
[`3b7c0a2aa5a61069953ff51439aba19cb73a2399`](https://github.com/kirchDev/zunder/tree/3b7c0a2aa5a61069953ff51439aba19cb73a2399/crates/zunder).
The [manifest](https://github.com/kirchDev/zunder/blob/3b7c0a2aa5a61069953ff51439aba19cb73a2399/crates/zunder/Cargo.toml)
requires no facade features for this command. Leave `update` off.

## Start a binary

Place a new `words` package beside a clean `zunder` checkout at that commit.
Use this `words/Cargo.toml`. The binary needs clap directly for its derive.

```toml
[package]
name = "words"
version = "0.1.0"
edition = "2024"

[dependencies]
clap = { version = "=4.6.10", features = ["derive"] }
zunder = { path = "../zunder/crates/zunder" }
```

In `words/src/main.rs`, give [App](https://github.com/kirchDev/zunder/blob/3b7c0a2aa5a61069953ff51439aba19cb73a2399/crates/zunder/src/lib.rs)
the typed command and handler as in the [facade demo](https://github.com/kirchDev/zunder/blob/3b7c0a2aa5a61069953ff51439aba19cb73a2399/crates/zunder/examples/demo.rs).

```rust
use clap::Subcommand;
use std::process::ExitCode;
use zunder::{App, Globals, Outcome};

#[derive(Subcommand)]
enum Command {
    /// Count whitespace-separated words.
    Count { text: String },
}

fn handle(command: Command, _: &Globals) -> Outcome {
    match command {
        Command::Count { text } => {
            Outcome::Success(format!("{}\n", text.split_whitespace().count()))
        }
    }
}

fn main() -> ExitCode {
    App::new("words", env!("CARGO_PKG_VERSION"), handle).run()
}
```

`App` parses once and passes global options in `Globals`. It writes the
`Outcome` payload verbatim, including the newline. The count needs no settings.
This facade has no automatic config loader or JSON envelope. If the consumer
already uses them, keep its [configuration loader](https://github.com/kirchDev/zunder/blob/3b7c0a2aa5a61069953ff51439aba19cb73a2399/crates/zunder-config/examples/sample/main.rs)
and [output handling](https://github.com/kirchDev/zunder/blob/3b7c0a2aa5a61069953ff51439aba19cb73a2399/crates/zunder-output/src/lib.rs).
Check the separate crates and their features before relying on them.

## Extend an existing binary

If `words` already has `Echo { text: String }`, first record the result of
`words echo hello`. Add only the `Count` variant and its match arm above.
Keep the existing `Echo` arm, global options and single `App` invocation.
Check aliases and reserved flags for collisions.

## Verify from the package directory

Run `cargo build` for the new package, or the project's locked build for an
extension. Run the resulting binary directly to observe its own exit status.

| Invocation                             | Status | Expected result                                |
| -------------------------------------- | ------ | ---------------------------------------------- |
| `target/debug/words count 'two words'` | 0      | stdout contains `2` and a newline              |
| `target/debug/words --help`            | 0      | stdout lists `count`                           |
| `target/debug/words count`             | 2      | stderr reports a missing required `<TEXT>`     |
| `target/debug/words echo hello`        | 0      | For the extension, stdout still prints `hello` |

For a dispatch check, have a test handler mark entry before the match.
Confirm the mark on valid input and its absence on a fresh invalid invocation.
The invalid call must also leave stdout empty.
