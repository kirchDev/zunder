# Runtime registry

Build one registry for each product. Pass the binary name and environment
prefix from the validated `[package.metadata.zunder]` table. A declaration
named `<TOOL>_LOG` uses that exact prefix. Absolute names stay unchanged.
Select only the controls the product actually reads.

```rust
use zunder_registry::{Registry, FORCE_COLOR, LOG, NO_COLOR, STANDARD, TERM};

let registry = Registry::resolve(
    "tree", "TREE", &[LOG, NO_COLOR, FORCE_COLOR, TERM], &STANDARD,
    &[("tree.input", "https://tree.invalid/help#input")],
)?;
let (environment, exits) = registry.references();
assert!(environment.contains("TREE_LOG"));
assert!(exits.contains("130"));
# Ok::<(), String>(())
```

Generate both Markdown pages from the validated result. Keep runtime values
out of definitions. Mark incidental inputs internal to cover them in parity
without publishing them. Pass `registry.link(code)` to `Diagnostic::doc_link`
through its lookup closure. Pass the borrowed values from `registry.sensitive`
to `ReportOptions::sensitive` before logging. The sample in
[tests/sample.rs](tests/sample.rs) exercises all three consumers.

Use `switch` only for new framework switches. Apply
[the color rules](../../docs/99.adr/0005-resolve-color-per-stream-and-register-environment-rules.md)
through the terminal layer. Preserve legacy behavior in separately selected
profiles. Scope statuses by reader, mode and command. Use `all` for uniform
outcomes. Check forwarded failures against the actual child status.

## Check the readers

```sh
cargo test --locked -p zunder-registry
cargo test --locked -p zunder-cli --test registry --test legacy
```

On Unix the CLI tests build a signed-key scaffold offline and run its binary
and shell installer in disposable directories. The current scaffold reads
`HOME` in the installer and no environment variables directly in the binary.
The developer CLI reads `PATH` for the policy checker. Neither ambient input
is a supported control.

Build evidence independently of the declarations. The generated pair check
uses the pinned compiler's MIR for direct Rust environment calls, uppercase
parameter expansions in the shell template, and process outcomes with local
command doubles. Update the probes when changing those conventions. Missing
artifacts leave parity unverified. Keep build inputs and third-party library
internals outside this inventory.

The gitignore-sync v0.13.0 compatibility fixtures exercise the split between
the binary's download URL and the installer's release URL. To also check the
archived executable on x86_64 Linux, provide the
[offline cache](../../fixtures/README.md) and run
`cargo test --locked -p zunder-cli --test legacy -- --include-ignored`.
The archived executable rejects the synthetic HTTP API endpoint before a
download. The separate URL fixtures cover both readers without fetching a
release.
