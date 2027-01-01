# zunder-config

A tool implements `Config` on its Serde type. Give it the tool's existing
environment variable, recognized basenames (starter TOML first), XDG
subdirectory and semantic check. Use Serde defaults for omitted fields and
a separate secret-free `starter()`. Keep the same string keys and structure
when reading and serializing so the loader can match effective fields to
input paths. Derive `schemars::JsonSchema` on the same type and its nested
types, as in the [sample](examples/sample/config.rs). Add `schemars = "1"`
to the tool's dependencies for the derive macro.

The loader uses the input schema in every feature mode. This lets it
reject positional structs even when Serde flattens or omits a section.
The library uses Schemars core without its derive dependency. The `schema`
feature exposes schema export, and `json` and `yaml` enable their file
codecs independently.

Build a loader with the absolute working directory. Supply the process
environment with `.with_env(|name| std::env::var_os(name))` or pass an
isolated lookup. Without this call the loader reads no environment variables.

`load` selects the flag path, the environment path, the first directory
with a recognized file walking up through the nearest `.git` marker, or the
tool directory under `XDG_CONFIG_HOME` (falling back to `$HOME/.config`).
The walk starts at the resolved working directory, so symlinks preserve
the repository boundary. Outside a repository it reaches the filesystem
root. Only a fixed tool compatibility rule can extend the walk above a
repository. Ambiguous directories and bad selections fail. Missing implicit
configuration uses the validated empty document. `validate` requires a file.

For a migration, use `Loader::discover` to select the source or
`Loader::find_in` to check a single directory. Decode one snapshot into
a JSON value, then call `Loader::from_document` with that value, the
selected source and the file path. This runs the typed checks and trust
assessment on the snapshot without reopening the file. The editor keeps
the original bytes for comparison, recovery and an exact backup.

`Loaded::origins` maps each effective leaf path to its source, file and
tool-assessed trust. Sequence indices are decimal path segments. A value
explicitly set to its default still comes from the file. The tool decides
which values it can use, including those from an explicit path.

Use `load_with_parents` for static paths that also need a trust assessment
when a section is absent or omitted during serialization. Only declared
properties qualify. Request the parent of a dynamic map, since individual
entries and sequence indices are runtime data. An explicit null supplies
the parent while an absent child keeps its own default origin.
`load_for_report` also returns an omission flag. It accounts for explicit
map entries even when `skip_serializing_if` hides the populated map.

A map supplied by the tool's defaults can disappear from both the input
and the serialized value. The reporter follows the schema through skipped
sections, including private ones. It checks whether an empty map would
make a hidden field visible. For a skipped optional map or section it
also tries `null` to distinguish a populated default from an absent value.
These comparisons decode in-memory copies, including sibling fields. They
never reread the file, validate substitute values or assign trust.

Implement `Config::has_hidden_map_entries` when decoding has side effects,
when serialization hides both empty and populated values, or when a
skipped section supplies defaults that cannot be reconstructed. For
example, a section may supply a required sibling that has no field-level
default. Return `Some(true)` if the loaded value contains hidden entries
and `Some(false)` otherwise. A typed answer avoids all comparisons.

The reporter preserves visible siblings and checks that rebuilding a
missing section alone leaves the serialized configuration unchanged.
A skipped section can combine named fields with a flattened catch-all
map. If passing an empty object makes the section visible, a named
field could have changed its default even when the map is empty.
This case requires a typed answer, as does a comparison that fails to
decode or changes unrelated fields. Without one, an inconclusive report returns
`config.omissions` instead of guessing. Ordinary loading and validation
skip these comparisons.

For an untagged choice between a struct and a list, keep nonempty lists
visible during serialization. Serde can decode a sequence as a positional
struct if an item fails to load. When serialization hides the selected
variant, the loader rejects the ambiguous input with `config.invalid`
because it cannot establish the source of named fields.

## Try the sample

Build from the workspace, then run in a fresh directory.

```sh
cargo build -p zunder-config --example sample --features json,yaml
tool="$PWD/target/debug/examples/sample"
cd "$(mktemp -d)"
"$tool" config init
"$tool" config validate --config sample.toml
```

`init` accepts an explicit TOML target via `--config`. It stages a validated
starter beside its destination and publishes without replacement. The
optional `json` and `yaml` codecs only read transition files.

Regenerate the sample schema from the workspace after a type change.

```sh
cargo run -p zunder-config --features schema --example schema > crates/zunder-config/examples/sample/schema.json
pnpm exec oxfmt crates/zunder-config/examples/sample/schema.json
cargo test -p zunder-config --locked
cargo test -p zunder-config --all-features --locked
```
