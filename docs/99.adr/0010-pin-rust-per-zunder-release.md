---
title: 'Pin Rust per zunder release'
description: 'Set a tested minimum compiler and an exact development toolchain for every tool adopting a zunder release.'
status: accepted
date: 2026-12-29
---

# ADR-0010 — Pin Rust per zunder release

## Context

A tool can build on a maintainer's machine while a dependency has already
dropped support for the compiler users rely on. Edition 2024 selects Rust
language rules. It does not tell us which compiler builds the locked graph.

At these snapshots of `main`, all three tools used edition 2024, requested
rustfmt and Clippy with the minimal profile, and omitted `rust-version`.

- [gitignore-sync at 92a4a54](https://github.com/kirchDev/gitignore-sync/commit/92a4a5463aa2662ec0dbf777a93de9bbb4301637)
  followed `stable`.
- [bumpthis at eed2a95](https://github.com/kirchDev/bumpthis/commit/eed2a9529184aa00c9c9586d55875d38a0f526e7)
  pinned 1.100.1 and installed the `wasm32-wasip1` target.
- [forgemap at 067267f](https://github.com/kirchDev/forgemap/commit/067267f154af0318750f4d31813a9bbfc5ae86a1)
  pinned 1.100.1.

These are migration inputs. Each tool still needs its own build and test
results before adoption.

## Decision

Each zunder release sets two versions. The minimum supported Rust version
(MSRV) is the oldest compiler we commit to supporting for builds. Start at
**1.100.1** for zunder and its examples. Pin **1.100.1** in
`rust-toolchain.toml` for development and Rust CI. The exact pin must be at
least the MSRV. Test both separately whenever they differ.

Use the generator from the release the tool adopts. For example, suppose
gitignore-sync uses zunder 0.1 and forgemap uses 0.3. They can have different
pins and minima. If gitignore-sync skips 0.2 and moves directly to 0.3, both
tools must then agree on both values. Check the combined migration against
0.3, including changes introduced in 0.2. These versions illustrate the
[upgrade policy](/adr/0009-keep-zunder-on-0-x).

### Single package

For gitignore-sync add the missing minimum and replace the moving channel.
For forgemap only the minimum is missing. Keep the rest of each file.

```diff
 [package]
 edition = "2024"
+rust-version = "1.100.1"
```

```diff
 [toolchain]
-channel = "stable"
+channel = "1.100.1"
 components = ["rustfmt", "clippy"]
 profile = "minimal"
```

### Workspace

For bumpthis add the minimum at the root and opt in **each** participating
member, including the CLI. Keep the existing toolchain file unchanged.

```diff
 [workspace.package]
 edition = "2024"
+rust-version = "1.100.1"
```

```diff
 [package]
 edition.workspace = true
+rust-version.workspace = true
```

```toml
[toolchain]
channel = "1.100.1"
components = ["rustfmt", "clippy"]
profile = "minimal"
targets = ["wasm32-wasip1"]
```

Inspect `packages[].rust_version` in
`cargo metadata --locked --format-version 1 --no-deps`. A member still
declaring 1.96.0 is drift even when the channel and workspace minimum match.
Check separate example workspaces such as bumpthis's version-file plugin
independently. zunder declares the same minimum directly in every crate so
the bundled path dependencies also work outside this workspace.

### Sync and verify

1. Compare a fresh `zunder new` with a clean `zunder sync` for the same
   release. Both should yield the same minimum and exact pin. Preserve local
   components, profiles, targets and unrelated manifest content.
2. Run offline `zunder status` against the previous values. Expect findings
   (exit 1) and no writes. Sync can update a clean recorded value. An
   unrecorded conflicting value or a local edit stops the whole plan. Resolve
   it explicitly, then repeat sync. A second sync must give an empty diff.
3. Check `rustc -V` in the project for the active pin. With rustup, run the
   following for each distinct compiler, substituting the exact version.
   Start a generated project with `cargo generate-lockfile --offline` once.
   Keep the existing lockfile for a migration.

   ```bash
   rustc +1.100.1 -V
   cargo +1.100.1 build --workspace --locked
   cargo +1.100.1 test --workspace --locked
   cargo +1.100.1 build --workspace --examples --all-features --locked
   cargo +1.100.1 test --workspace --examples --all-features --locked
   ```

   Include the generated tool and any separately locked examples in the
   build and test checks. Run the [meta gate](/contributing/development)
   separately. Record the compiler, revision, lockfile and results for each
   adoption.

## Consequences

Review a development pin change separately, checking component and target
availability and rerunning the minimum checks. Review an MSRV proposal with
the reason, affected tools and locked results. Raising the minimum drops
compiler support and requires a breaking 0.x minor and a changelog entry in
the [managed release](/contributing/releases).

If a dependency needs a newer compiler, a passing development build cannot
establish minimum support. Keep the previous compatible zunder release,
lockfile and policy together. Resolve the dependency or review and document
a different tested minimum before release or adoption.
