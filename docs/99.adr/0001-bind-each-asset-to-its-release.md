---
title: 'Bind each asset to its release'
description: 'Keep downloads compatible with existing installers and reject signed files from another release.'
status: accepted
date: 2026-12-28
---

# ADR-0001 — Bind each asset to its release

## Context

Installers construct the download name before they can inspect the archive. A
valid signature alone could identify a genuine build for the wrong tag or target.
The [tool migrations](/concepts/roadmap#what-each-migration-keeps) must preserve
published tags and asset names byte for byte.

## Decision

Ship one `<bin>-<target>.tar.gz` per target with exactly one executable at
the archive root (`<bin>` or `<bin>.exe` on Windows). List each payload's
SHA-256 and filename in `SHA256SUMS`. Sign each payload and the checksum
file separately with minisign. A manifest excerpt for
[forgemap v0.27.0](https://github.com/kirchDev/forgemap/releases/tag/v0.27.0)
shows the pairs.

```text
forgemap-x86_64-unknown-linux-musl.tar.gz
forgemap-x86_64-unknown-linux-musl.tar.gz.sig
SHA256SUMS
SHA256SUMS.sig
```

Verify each `.sig` against its file with the tool's trusted public key.
Then compare its trusted comment payload byte for byte with the expected
text, using single ASCII spaces, the exact release tag and basename, and
the digest computed over that file's bytes.

```text
<bin> tag=<release-tag> file=<asset-name> sha256=<64 lowercase hex digits>
```

These two verified payloads use different digests because the second
signature covers the checksum file itself.

```text
forgemap tag=v0.27.0 file=forgemap-x86_64-unknown-linux-musl.tar.gz sha256=401aca0f7b50e9d68b37eef99fd7b7fbf2ebe15e3943e83648ad73f08d6d8552
forgemap tag=v0.27.0 file=SHA256SUMS sha256=5e7cebf88215704eb0ab73791ccefdd50ebb8e6dd5847b4a36cb48bfb4962bd0
```

Check the archive digest against its entry in the verified `SHA256SUMS`
before installation.

## Consequences

The same naming and comment rules work with two shipped clients.

- forgemap v0.27.0 — [signer](https://github.com/kirchDev/forgemap/blob/067267f154af0318750f4d31813a9bbfc5ae86a1/.github/workflows/release.yml#L146-L154) and [updater](https://github.com/kirchDev/forgemap/blob/067267f154af0318750f4d31813a9bbfc5ae86a1/src/release.rs#L335-L382)
- gitignore-sync v0.13.0 — [signer](https://github.com/kirchDev/gitignore-sync/blob/ef481b0603358a420dee9c57b7d40ce5cac9cb54/.github/workflows/release.yml#L155-L162) and [updater](https://github.com/kirchDev/gitignore-sync/blob/ef481b0603358a420dee9c57b7d40ce5cac9cb54/src/release.rs#L317-L351)

[bumpthis adds minisign during migration](https://github.com/kirchDev/zunder/issues/7).

Even a correctly signed archive containing both `forgemap` and an executable
`helper` fails. Choosing the first entry would let archive order decide
which program gets installed.
