# Preserve a consumer's `about` extension on 0.1.1 → 0.1.2

## Check the release evidence

| Published Rust crate                                  | Repository release                                               | Changelog entry                                                                           | Public API                                                                           |
| ----------------------------------------------------- | ---------------------------------------------------------------- | ----------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| [zunder 0.1.1](https://crates.io/crates/zunder/0.1.1) | [v0.3.0](https://github.com/kirchDev/zunder/releases/tag/v0.3.0) | [Legacy JSON support](https://github.com/kirchDev/zunder/blob/v0.3.0/CHANGELOG.md#L1-L5)  | [`App::builtin`](https://docs.rs/zunder/0.1.1/zunder/struct.App.html#method.builtin) |
| [zunder 0.1.2](https://crates.io/crates/zunder/0.1.2) | [v0.4.0](https://github.com/kirchDev/zunder/releases/tag/v0.4.0) | [CLI dispatch changes](https://github.com/kirchDev/zunder/blob/v0.4.0/CHANGELOG.md#L1-L5) | [`App::about`](https://docs.rs/zunder/0.1.2/zunder/struct.App.html#method.about)     |

The changelogs group the changes by feature. The need for a source edit depends
on how the consumer calls the API. In 0.1.1 the [builder](https://github.com/kirchDev/zunder/blob/v0.3.0/crates/zunder/src/lib.rs#L117-L145)
can register a custom `info` command. The sample's local `About` trait uses
this to expose a description. In 0.1.2 a [new inherent method](https://github.com/kirchDev/zunder/blob/v0.4.0/crates/zunder/src/lib.rs#L129-L133)
with the same name sets the root help summary.
[Rust method lookup](https://doc.rust-lang.org/cargo/reference/semver.html#impl-item-new)
now selects it for `app.about(text)`. The call compiles but stops registering
`info`. Use the consumer's actual trait path to keep the original dispatch.
A clap builder, another receiver or an already qualified call needs no such edit.

Check each registry archive against its lockfile checksum below and its
`.cargo_vcs_info.json` against the release commit. The source commit is
`e4b862551deb44cea3cd4146475769bab9391b2f` and the target is
`08215c62aab4c4592ba85006cdc0011bf8c99bdd`.

## Reproduce with the sample consumer

In a disposable directory put [words.rs](words.rs) at `src/main.rs` and use
this `Cargo.toml`. The standalone `words` binary owns `count` and `--lines`.
It uses no optional zunder features.

```toml
[package]
name = "words"
version = "1.4.0"
edition = "2024"

[workspace]

[dependencies]
clap = { version = "=4.6.10", features = ["derive"] }
zunder = "=0.1.1"
```

With Rust 1.100.1 and both published crates and their dependencies cached,
run `cargo generate-lockfile --offline` **only to create this fixture**.
Save these inputs. Use `cargo build --offline --locked` and
`cargo test --offline --locked` for each stage. Keep a distinct copy of
each `target/debug/words` binary under the name `words`.

1. Record the original behavior. Confirm Cargo resolves 0.1.1.
2. In a copy change only the exact manifest pin and run
   `cargo update --offline -p zunder@0.1.1 --precise 0.1.2`. Confirm 0.1.2.
   Build and unit test still pass. Root help loses `info` and `words info`
   fails with status 2 and an unrecognized subcommand error.
3. Qualify the call and repeat all checks. The complete set of edits for
   this fixture is below. Let Cargo write its own lockfile.

```diff
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -503,5 +503,5 @@
 name = "zunder"
-version = "0.1.1"
+version = "0.1.2"
 source = "registry+https://github.com/rust-lang/crates.io-index"
-checksum = "02dab6528420d186b6a9ac2a71728f43dea8070134d56fd1ebfd39f72bd10206"
+checksum = "2dd5814cfc4c340ffa78a229ac4255a8dbb65cf87cd8b4ec71562d476c9fcc02"
 dependencies = [
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -9,2 +9,2 @@
 clap = { version = "=4.6.10", features = ["derive"] }
-zunder = "=0.1.1"
+zunder = "=0.1.2"
--- a/src/main.rs
+++ b/src/main.rs
@@ -49,3 +49,3 @@
         App::new("words", env!("CARGO_PKG_VERSION"), handle).legacy_json("count", Schema::Legacy);
-    app.about("Counts words and lines").run()
+    About::about(app, "Counts words and lines").run()
 }
```

## Compare the binaries

The original and corrected versions agreed byte for byte on Linux with
empty stdin, a clean environment and fresh empty working directories.
No invocation changed any files. Success left stderr empty and failure
left stdout empty. Run [all comparisons](verification.md) on the real consumer.

| Arguments after `words`                         | Status | Observed result                                                      |
| ----------------------------------------------- | ------ | -------------------------------------------------------------------- |
| `--help`                                        | 0      | Lists `count` and `info`                                             |
| `--version`                                     | 0      | `words 1.4.0`                                                        |
| `count --help`                                  | 0      | Lists `--lines`                                                      |
| `info`                                          | 0      | `Counts words and lines`                                             |
| `count 'one two'`                               | 0      | `2`                                                                  |
| `count --lines 'one two'`                       | 0      | `1`                                                                  |
| `count`                                         | 2      | Missing `<TEXT>`                                                     |
| `count --bogus`                                 | 2      | Unexpected argument                                                  |
| `count --json 'one two'`                        | 0      | `{"count":2}`                                                        |
| `count --json --output-schema legacy 'one two'` | 0      | `{"count":2}`                                                        |
| `count --json --output-schema v1 'one two'`     | 0      | `{"command":"count","data":{"count":2},"ok":true,"schemaVersion":1}` |
| `count --json --bogus`                          | 2      | Unexpected argument, usage includes `--json`                         |
| `count --json --output-schema legacy --bogus`   | 2      | Usage includes the schema selector                                   |
| `count --json --output-schema v1 --bogus`       | 2      | Usage includes the schema selector                                   |

With `zunder-testing` available, this case detects the silent loss of `info`.
Pass the paths of the original and candidate binaries to `compare`.

```rust
use zunder_testing::{Case, Observation};

let mut info = Case::new("words", "info", Observation {
    stdout: b"Counts words and lines\n".to_vec(),
    ..Default::default()
});
info.args.push("info".into());
info.compare(original, candidate).unwrap();
```

Reassess the corrected copy for 0.1.2 and require an empty diff. Request
0.1.3 from the original and stop at the missing migration step. To test
failure, omit the qualification. To test drift, edit an unrelated file in
the disposable source while checking a good copy. Both must withhold the
patch and preserve the source including that edit. Reverse the verified
patch on a separate unchanged postimage and repeat the 0.1.1 checks.
