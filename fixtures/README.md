# Pre-migration behavior fixtures

Run `pnpm check:fixtures` on x86_64 Linux with Git, Node 24 and `/proc` mounted.
The same task runs at the end of `pnpm check`. It reads expectations and
leaves the checkout untouched. A missing target or unsupported host fails the gate.

## Sources

These releases shipped before zunder had a Rust crate. The release tag and
target matrix live in [the runner](../scripts/check-fixtures.ts). Each key in
[releases.json](releases.json) is the exact asset name, including the target.
Its source is the corresponding release below, under
`https://github.com/kirchDev/<tool>/releases/download/<tag>/<name>`.

| Release | Published (UTC) | Archives |
| --- | --- | --- |
| [forgemap v0.27.0](https://github.com/kirchDev/forgemap/releases/tag/v0.27.0) | 2026-12-23 | 5 |
| [bumpthis bumpthis-v0.12.0](https://github.com/kirchDev/bumpthis/releases/tag/bumpthis-v0.12.0) | 2026-12-23 | 5 |
| [gitignore-sync v0.13.0](https://github.com/kirchDev/gitignore-sync/releases/tag/v0.13.0) | 2026-12-14 | 4 |

For offline use, set `ZUNDER_FIXTURE_CACHE` to a directory containing all 14
tarballs directly under their published names. The cache is read-only. On a
miss, the runner downloads that pinned public asset over HTTPS without
credentials, with a 60-second deadline and a size bound. A corrupt hit
fails without a second download. Check infrastructure errors (host, cache,
Git or network) and integrity errors (size or SHA-256) before investigating
behavior drift. Never commit archives or executables.

The runner checks each compressed size and SHA-256 before parsing. It accepts
only the single regular file each tag shipped, with a 32 MiB expansion limit.
[archives.json](expected/archives.json) records paths, types, octal modes,
byte lengths and Unix modification times. Only the three
`x86_64-unknown-linux-musl` executables reach disk.

## What replay compares

The case table and setup in the runner define the inputs. Each case gets
a fresh home and repository, an explicit environment, a fixed commit tagged
`v1.2.3` and one feature commit. Commands run at the repository root with
a ten-second timeout. They need no credentials or network services.

[cases.json](expected/cases.json) preserves stdin, both output streams and
the numeric status, including failures. UTF-8 round-trips exactly, with a
base64 fallback for binary data. Only the absolute path of the synthetic
`.gitignore` in gitignore-sync output becomes `<repo>/.gitignore`. File changes
record contents and modes before and after, excluding Git internals. A null
side means the file was created or removed. An empty list requires no changes.

Bare bumpthis succeeds silently. The facade's `bare` callback can preserve
that behavior without selecting a command. Gitignore-sync prints just its
version for `-v`. Its v0.13.0 release rejects `--verbose sync` with exit 2.
All three cases leave files unchanged. The facade's `short_version` option
keeps `-v` for version and accepts `--verbose` for reporting. This addition
is tested with a small consumer. No tool has migrated.

The MCP cases send initialization, the initialized notification, a tools
list request and an unknown method over stdio. Each stdout element is one
reply including its final newline. Bumpthis reports server version `0.8.0`
in this release. Gitignore-sync has no MCP server.

With a complete cache, run `node scripts/fixture-controls.ts` to check a
clean replay and independent failures for altered output, status, file
changes, MCP reply, missing transcript, member mode and a corrupt archive.
Another control replaces a file with a symlink mid-read and checks that the
snapshot retains the original contents. The controls modify disposable
copies only.

## Deliberate refresh

1. Review the exact release tags and asset list. Check the sizes and digests
   against the GitHub release metadata and the downloaded bytes. Update
   pins and inputs deliberately if the approved baseline changes.
2. Stage a complete capture in a new directory outside the checkout.

   ```sh
   stage=$(mktemp -d)
   pnpm check:fixtures --capture "$stage/expected"
   pnpm exec oxfmt "$stage/expected"
   git diff --no-index fixtures/expected "$stage/expected"
   ```

3. Review both files and every difference. A diff exits with status 1 when
   files differ. Discard an incomplete or surprising capture. Only after
   review, copy both JSON files into `fixtures/expected/` together.
4. Run the controls and `pnpm check` twice with clean inputs. Commit the
   pins, inputs and expectations together so reverting restores the prior set.
