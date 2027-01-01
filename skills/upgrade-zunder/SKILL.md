---
name: upgrade-zunder
description: Assess or prepare a verified patch for an existing Rust CLI upgrading its zunder dependency. Use for consumer migrations, including an App::about method collision, version checks and rollback. Excludes new CLIs, installed binary updates and generated-file sync.
---

# Upgrade a Rust CLI that uses zunder

Start with a report. Prepare a patch **only when the user requests an update**.
Leave the consumer checkout, index and branch untouched throughout.

## Identify the resolved crate

1. Ask for the intended target **crate version**, package, binary and build
   configuration if unclear. Record the workspace root, toolchain, platform,
   profile, defaults and feature flags. A repository tag, `package.json`,
   `zunder-cli --version` or a Cargo requirement cannot give the resolved version.
2. Take a [private snapshot](references/verification.md) before running consumer
   tools. Read the selected binary target in `packages[].targets` and the owning
   member's `Cargo.toml`. Follow any rename (`package = "zunder"`), target condition
   and `workspace = true` to the actual dependency declaration. Inspect
   `[patch]`, replacements and Cargo source overrides.
3. In the copy, use `cargo metadata --format-version 1 --locked --filter-platform <target>`
   with the consumer's feature flags. From that member's package ID follow the
   active **normal** edge in `resolve.nodes[].deps` by its library name and
   `pkg` ID to the `zunder` package. Match the source and version to
   `Cargo.lock` and verify the registry archive against its checksum.
   Check the node's features against
   `cargo tree --locked -p <member> --target <target> -e normal,features -f '{p} {f}'`
   with the same flags. Workspace resolution can include other members' features.
4. Report the package, binary, declaration, relevant call sites, resolved ID,
   active features, requested target and evidence. If the lockfile, source,
   selection or feature set is uncertain, ask for the missing evidence and stop.
   Never refresh a lockfile to discover the source.

## Decide before editing

- **Already current** — require the same verified source and exact version.
  Verify the snapshot still matches, report an empty diff and finish.
  Preserve any pre-existing edits.
- **Supported** — only the [0.1.1 → 0.1.2 extension method collision](references/app-about.md)
  on the published crates.io `zunder`. Check both release records, APIs and
  checksums. Trace the receiver and the original trait implementation. A textual
  match on `.about(` alone is insufficient.
- **Otherwise** — name the missing evidence and stop without edits. This includes
  other pairs, downgrades, jumps over an unverified step, Git or path overrides,
  and consumers without the demonstrated collision. Never chain assumed steps.

List the affected declarations and callers, tests, expected behavior and
rollback before proposing an update. Check who else shares the dependency
and lockfile. Include all affected consumers in the checks or stop.
For an assessment alone, finish here.

## Verify the requested update

1. Follow [the verification procedure](references/verification.md) to record
   a passing build, tests and CLI baseline. Keep the original binary.
2. In isolation, retain a version requirement that already allows the target.
   Otherwise change only the owning requirement, preserving its pinning policy,
   alias, features and defaults. Use `cargo update -p zunder@0.1.1 --precise 0.1.2`
   in the copy. Inspect the complete lockfile diff. Reject unrelated changes.
3. Confirm the dependency-only build loses the old behavior through the
   documented collision. If you cannot reproduce it, stop. Qualify each
   affected call with the original trait. Keep command definitions, flags,
   handlers and output formats intact. Never bulk-replace method names.
4. Repeat resolution and all checks. Require the exact target and reviewed
   features. Rehearse forward and reverse application. A failed or missing
   check, unexplained difference or checkout drift **withholds the entire patch**.
   Report the blocker and the last verified state.
5. On success return the baseline identity, exact patch, release links, before
   and after results and rollback instructions. Make clear that the patch was
   verified in a copy and the user still controls application.
