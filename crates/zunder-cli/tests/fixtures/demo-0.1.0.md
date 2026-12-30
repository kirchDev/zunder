# First released scaffold

The archive contains the unchanged output of the v0.1.0 generator. Recreate it
from the repository root with Rust 1.100.1 and GNU tar on Linux.

```sh
set -eu
umask 002
tmp=$(mktemp -d)
mkdir "$tmp/source"
git archive 67acc86944575912f3cecf2ca882427a91f0a35c | tar -x -C "$tmp/source"
cargo build --manifest-path "$tmp/source/Cargo.toml" --locked -p zunder-cli
"$tmp/source/target/debug/zunder" new "$tmp/demo"
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -czf "$tmp/demo.tar.gz" -C "$tmp" demo
cmp "$tmp/demo.tar.gz" crates/zunder-cli/tests/fixtures/demo-0.1.0.tar.gz
```

Run `cargo test -p zunder-cli --test cli sync_from_first_release`. The first
site preset update changed the scaffold revision while both CLI crates still
reported 0.1.0. Keep this archive fixed as the generator advances. A skipped
minor requires a current generator of at least 0.3.0 and an intervening 0.2
release.
