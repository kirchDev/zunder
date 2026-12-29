---
name: zunder
description: Start a Rust CLI with the zunder library or add a domain command to an existing consumer. Resolve the project's actual facade and features before choosing parsing, configuration and output APIs.
---

# Build a CLI with zunder

## Identify the library before suggesting code

- **New CLI** — establish the requested crate version and registry, Git revision or local checkout. Verify the exact package and its source first. A source build cannot establish registry availability.
- **Existing CLI** — identify the binary and its owning package. Read its `Cargo.toml`, following renamed dependencies, `workspace = true`, workspace patches and source overrides. Use the same target, defaults and feature flags as the intended build.
- With a lockfile, inspect `cargo metadata --format-version 1 --locked` from the consumer. Use `--filter-platform` for the target. Follow the consumer's normal dependency in `resolve.nodes[].deps` by name and package ID to `packages[]`. Check the package name, version, source, manifest path and library target. Check the resolved node’s features against `cargo tree --locked -p <consumer> -e normal,features` for the intended build. Workspace-wide resolution can include features from other members.
- If working from `Cargo.lock`, trace the dependency to the matching package entry and verify features separately. For Git use the resolved commit, for a registry verify the exact artifact and checksum, and for paths inspect the actual files including local changes. Record the source, version or commit and active features.

A version range, the `zunder-cli` developer tool and the latest design docs cannot identify a consumer's API. If the selection or enabled features are unclear, source is unavailable or the revision lacks a usable facade, **stop**. Explain which evidence is missing and request it. Leave the project and dependencies untouched. Give no runnable example or package installation advice. For example, revision `9404271` contains plans and no Cargo manifest. A newer example cannot fill that gap.

## Add one command

Read the selected library's public exports, feature gates and examples. Link only relevant files at that revision or in the resolved package. For the verified source at `3b7c0a2aa5a61069953ff51439aba19cb73a2399`, see [Count words](references/count.md). On other revisions confirm each API independently before using it.

1. Choose one domain operation. For an extension, run an existing command first and preserve its arguments, output and exit status.
2. Follow the consumer's command tree and dispatch pattern. Reuse the supported parser and global options. Keep configuration loading and output rendering in their existing layers. Identify missing facilities explicitly, including any that require a separate crate or an inactive feature.
3. Build the consumer. Exercise the new command, help and an invalid argument. Check stdout, stderr and status separately, and prove that invalid input never enters the handler. Rerun the existing command after extending the tree.
4. Report the exact source, features, commands and observed results before calling the example verified. Identify any checks still outstanding. Keep version migration and command-reference generation separate.
