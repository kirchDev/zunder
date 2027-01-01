# First released scaffold

The archive contains the unchanged output of the v0.1.0 generator. Recreate it
from the repository root with Rust 1.100.1 and GNU tar on Linux.

```sh
set -eu
umask 002
tmp=$(mktemp -d)
mkdir "$tmp/source"
git archive 67acc86944575912f3cecf2ca882427a91f0a35c | tar -x -C "$tmp/source"
CARGO_TARGET_DIR="$tmp/source/target" cargo build --manifest-path "$tmp/source/Cargo.toml" --locked -p zunder-cli
"$tmp/source/target/debug/zunder" new "$tmp/demo"
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -czf "$tmp/demo.tar.gz" -C "$tmp" demo
cmp "$tmp/demo.tar.gz" crates/zunder-cli/tests/fixtures/demo-0.1.0.tar.gz
```

Keep this archive fixed as the generator advances. Use a separate Cargo
target directory for each historical checkout. Releases through v0.5.2 all
reported `zunder-cli 0.1.0`, even when they shipped different templates.
For example, [v0.2.0](https://github.com/kirchDev/zunder/releases/tag/v0.2.0)
already changed the managed site files and the release workflow.

Run `cargo test --locked -p zunder-cli --test cli sync_from_first_release`.
The test goes directly from the archived project to the current generator.
It checks the same conflict twice, restores the old managed file and compares
the upgraded state with a fresh project. A local job must survive the release
workflow update. Another sync must leave every file and its mode unchanged.
The saved version must match
`zunder --version` and skip at least the 0.2 minor.
