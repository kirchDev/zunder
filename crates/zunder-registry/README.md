# Runtime registry

Build one registry for each product. Pass the binary name and environment
prefix from the validated `[package.metadata.zunder]` table. A declaration
named `<TOOL>_LOG` uses that exact prefix. Absolute names keep their case,
including lowercase ambient keys.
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
and shell installer in disposable directories. The binary selects a completion
shell with `<BIN>_COMPLETE`. This uses the uppercased binary name with hyphens
converted to underscores, even if the configured environment prefix differs.
Bash and Zsh also use `_CLAP_COMPLETE_INDEX` and `_CLAP_IFS` internally.

Pass the repository, binary and environment prefix from the validated
manifest to `Registry::generated`. The repository and binary together select
the installer profile. A fork with the same executable name gets the generic
profile. All installers read `HOME` and use `PWD` for relative directories.

The gitignore-sync installer accepts directory, version, API and release URL
overrides with the published `GITIGNORE_SYNC_` names. Its Action can use
`GH_TOKEN` for GitHub requests. The registry marks that input sensitive.
The bumpthis installer accepts `BUMPTHIS_ASSET_BASE_URL` for downloads.
Both Actions pass their platform privately. These internal names participate
in parity and stay out of public references. The forgemap profile needs
only the common installer inputs.

The developer CLI reads `PATH` for the policy checker. Only `status` and
`sync` can report a finding. Reusing an output directory with `new` or
`pack` is an error.

Build evidence independently of the declarations. Inspect direct Rust
environment calls in the pinned compiler's MIR. Check whether each binary
runs the facade with completion or a palette enabled before counting those
optional reads. Exercise the actual selector, word index and separator in
fresh processes. Neither CLI currently selects a palette.

The shell probe checks expansions after template substitution. It follows
nested calls and command substitutions, including branches a local install
may skip. After a branch, a variable counts as local only if every path
that continues past the branch sets it. For example, a fixed-version
install skips the assignment to `response` in the latest-release lookup.
Assignments on a command such as `GH_TOKEN= curl` last only for that command.
Comments and single-quoted arguments cannot invoke functions. A quoted
trap action runs as shell code.
The probe covers the generator's syntax. Extend it before introducing a
new form. Recursive functions and dynamic evaluation fail the check.

Verify an offline signed installation and check failures with local command
doubles. The installer exits 1 on validation errors, including unlisted
releases, unsupported platforms and mismatches in the signature identity
or executable version. The compatibility installer for gitignore-sync
expects a bare version. The generated scaffold currently prints the binary
name first, so that signed executable is rejected. Test the successful
case with a payload matching the product's version output.

Once the temporary directory exists and the signal handlers are installed,
the installer exits 1 on INT, HUP or TERM and cleans up the directory. Test
each signal inside an isolated copy of the script. Change one status at
a time to check that a second failure with the original code cannot hide
drift. Cover the tag, destination, signature, empty extraction, reported
version and signal checks separately.

Use distinct command failures to check which statuses the installer
forwards. For example, preserve both archive listings while failing only
extraction. A successful extraction that writes no bytes must fail
validation with exit code 1. For historical releases, use a temporary
search path and local doubles for missing tools, rejected attestations
and rejected provenance. These probes test how the installer handles
verifier outcomes. They do not authenticate historical release files.

An empty attached version (`--version=`) fails validation. An empty attached
directory (`--dir=`) also fails with 1 after selecting a listed release.
For a missing or empty `HOME` or a missing or empty **separate** argument
to `--dir` or `--version`, the shell aborts during parameter expansion.
Dash returns 2 and Bash invoked as sh returns 1.
The tests run the system shell and also exercise Dash and Bash as sh when
installed under `/bin`. Missing artifacts leave parity unverified. Keep build
inputs and third-party library internals outside this inventory.

The gitignore-sync v0.13.0 compatibility fixtures exercise the split between
the binary's download URL and the installer's release URL. To also check the
archived executable in a network-isolated x86_64 Linux runner, provide the
[offline cache](../../fixtures/README.md) and run
`cargo test --locked -p zunder-cli --test legacy -- --include-ignored`.
The archived check exercises success, drift, failure and the presence-based
color overrides. It verifies the default API endpoint with unset and empty
inputs via failed offline lookups, and the HTTP refusal with a synthetic
endpoint. Local models cover the download and installer URL selections
without fetching a release.
