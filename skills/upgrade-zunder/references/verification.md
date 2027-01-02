# Verify a consumer patch without editing the checkout

## Preserve the exact input

Use a private temporary directory outside the checkout. Include staged and
unstaged changes, untracked inputs, ignored configuration needed for the build,
file modes and symlink targets. A fresh clone of HEAD drops local changes.
Inspect the inputs first. Keep credentials out of the copy. Stop if a build
depends on unverified external files, escaping links, nested repositories,
unavailable Git metadata or anything you cannot reproduce safely.

For a self-contained Git checkout with GNU tar, set `root` to its absolute top
level. Exclude only repository metadata and verified disposable build output.
This example assumes the root `target/` contains only such output and `TMPDIR`
is outside the checkout. Use the same exclusions throughout. Stop on any error.
Keep the consumer's usual umask for the rehearsal so Git restores file modes.
The directory created by `mktemp -d` is private.

```bash
set -euo pipefail
scratch=$(mktemp -d)
archive() {
  tar -C "$1" --sort=name --exclude=./.git --exclude=./target -cf "$2" "${@:3}" .
}
snapshot() {
  archive "$1" "$2" --mtime=@0 --owner=0 --group=0 --numeric-owner
}
identity() {
  git --no-optional-locks -C "$root" rev-parse --verify HEAD
  git --no-optional-locks -C "$root" ls-files --stage -z | sha256sum
  snapshot "$root" - | sha256sum
}
identity > "$scratch/initial"
archive "$root" "$scratch/before.tar"
mkdir "$scratch/candidate"
tar -C "$scratch/candidate" -xpf "$scratch/before.tar"
snapshot "$scratch/candidate" - | sha256sum | cmp - <(tail -1 "$scratch/initial")
identity > "$scratch/current"
cmp "$scratch/initial" "$scratch/current"
```

The digest normalizes timestamps and ownership. The archive retains the
original timestamps. Keep it immutable. Use separate Cargo target directories
for each stage, with binaries and logs outside the input trees. Use isolated caches and
a sandbox without access to the original checkout or live services. A temporary
directory alone cannot contain build scripts. Preserve the build's actual
toolchain, configuration and inputs. If an input cannot be pinned, stop.

## Compare the public contract

Record and repeat the same locked build and test commands, package, target,
profile and feature flags. Run each resulting binary directly under the same
executable name. Before changing dependencies, verify the expected results
against consumer tests or reviewed fixtures. Include at least the following.

- Root and command help, version, the affected dispatch path, a successful
  custom command and its flags, and invalid input.
- Every supported machine format in use, including the default and any explicit
  legacy selector. Exercise success and failure where offered.
- Identical argv, stdin bytes, environment, terminal settings, starting files
  and working directory for each side. Compare stdout and stderr separately
  byte for byte, numeric status, and file creation, deletion, contents and modes.
  Reset fixtures between runs. Keep failure exits visible to the comparison.

When available use [`zunder_testing::Case`](https://github.com/kirchDev/zunder/blob/fc4bf6ce6644cb1e225ce93f2e92a8fb342e9f75/crates/zunder-testing/src/compare.rs)
with independent `Observation` values and `compare`. Use `legacy` as an extra
check for the explicit selector. Otherwise record the same fields directly.
Never regenerate expectations from the upgraded binary.

Check [published names](https://github.com/kirchDev/zunder/blob/fc4bf6ce6644cb1e225ce93f2e92a8fb342e9f75/docs/1.concepts/1.architecture.md#why-it-works-this-way)
including tags, release assets, npm packages and environment variables.
Respect [deprecation stages](https://github.com/kirchDev/zunder/blob/fc4bf6ce6644cb1e225ce93f2e92a8fb342e9f75/docs/99.adr/0004-stage-visible-changes.md).
This migration permits no visible change.

## Prove the patch and rollback

1. In a private Git repository made from the extracted baseline, stage the
   **original** bytes of the reviewed paths before editing. Generate
   `git diff --binary --full-index` against that index after verification.
   Inspect every hunk, including context, for secrets and unrelated changes.
   Keep the patch private until all checks pass.
2. In a fresh extraction, run `git apply --check "$patch"` and `git apply "$patch"`.
   Compare its complete snapshot with the verified candidate. Repeat the
   resolution check. A second assessment targeting that version must give
   an empty diff.
3. From that exact postimage, run `git apply --reverse --check "$patch"` and
   `git apply --reverse "$patch"`. Match the restored snapshot digest to the
   last line of `initial`, verify the old resolution and repeat the baseline checks.
   Stop if either direction fails. Never reset, stash or overwrite local work.
4. Immediately before returning anything applicable, rerun `identity` into
   `"$scratch/current"` and compare it with `"$scratch/initial"`. Recheck any
   additional inputs too. On drift or failure return diagnostics only.
   For a no-op confirm an empty delta against the snapshot, even on a dirty tree.
5. Include the revision, index and snapshot digests, snapshot recipe, verified
   postimage digest and patch checksum. The recipient must recheck the same
   baseline before applying and the exact postimage before reversing. A clean
   `git apply --check` alone cannot detect an unrelated edit. If either identity
   differs, start a new assessment. Remove private copies after reporting.
