# AGENTS.md

zunder is the Rust framework kirchDev command-line tools are built on. The Node package at the root is the meta layer around it: lint, format, hooks, the gate and the release setup. What zunder covers and how it is laid out is in `docs/1.concepts/`; why the meta defaults are set the way they are is in `docs/2.contributing/`.

## Commands

| Command          | Note                                                                                                                       |
| :--------------- | :------------------------------------------------------------------------------------------------------------------------- |
| `pnpm check`     | **CI runs** `oxlint`, `oxfmt`, `tsc`, `check:policy`, `check:release`, `check:dependabot`, `check:wasm`, `check:scaffold` and `check:fixtures` on x86_64 Linux. Install the target with `rustup target add wasm32-unknown-unknown`. |
| `pnpm check:fix` | Fixes lint and format. `pnpm format` only checks.                                                                          |

## Meta layer

- **Node 24, pnpm 12**, pinned in `.nvmrc`, `engines` and `packageManager`. Keep `minimumReleaseAge: 4320` and `nodeLinker: isolated` in `pnpm-workspace.yaml`; leave `pmOnFail` unset (reason in the file).
- **oxc, not eslint/prettier** — `.oxlintrc.json`, `.oxfmtrc.json`. `README.md` and `AGENTS.md` stay out of `oxfmt`.
- **TypeScript without a build step**: `scripts/check-policy-parity.ts` and the `*.config.ts` run on Node's type stripping; `tsconfig.json` sets `erasableSyntaxOnly` — no enums, no parameter properties.
- **Conventional Commits**, enforced by commitlint on commit-msg; Husky runs `lint-staged` on pre-commit. Never `--no-verify` unless asked.
- **Dependabot security blocks never get `target-branch`** (reason in `.github/dependabot.yml`).

## Workflows and releases

- **Never paste a workflow body into `.github/workflows/`.** CI, CodeQL and the promotion PR call bodies in `kirchDev/workflows`, `release.yml` calls the one in `kirchDev/bumpthis`, all pinned by commit SHA with the version as a trailing comment.
- **Leave `package.json` `version` and `CHANGELOG.md` to the managed release PR.** bumpthis (`bumpthis.toml`) opens it on `bumpthis/release/main` after each push to `main`; merging it tags `v{version}` and publishes the GitHub release.
- **Update `scripts/bumpthis.pin` and `release.yml` together.** Verify the upstream release commit, then align the workflow SHA, its trailing comment and `cli-tag` with the reviewed pair (see `docs/2.contributing/2.releases.md`).

## Branching

- **Branch off `dev` and open PRs into `dev`.** The promotion PR rolls `dev` into `main`.
- **Merge the promotion PR with a merge commit, never a squash** — a squash turns every `feat:`/`fix:` into one `chore:` and bumpthis prepares no release.

## Permission policy

- **`.claude/settings.json` and `.codex/rules/default.rules` carry the same block list and change together**; `pnpm check:policy` proves it. A gap the two rule languages force goes into `DELIBERATE` in `scripts/check-policy-parity.ts` and the rules header.
- **`deny` holds only what a mistaken yes cannot undo; `allow` holds only what runs many times per session.** Everything else prompts.
- **Never allow a rule that runs arbitrary code** — `pnpm exec turbo run`, a raw `pnpm dlx`, `find . *`. One such rule voids the whole block list.

## Agent setup

- **Use the [TitusKirch skills](https://github.com/TitusKirch/skills) defaults.** Run `update-tituskirch-skills` for configuration changes. The `sync-template` skill tracks the scaffold version and local deviations in `.tituskirch-skills.records.json`.
- Install the skills with `pnpm dlx skills add TitusKirch/skills`. Run `pnpm skills:update` to refresh project-scoped skills. Keep installed skills out of Git.
- **`.claude/settings.local.json` holds per-machine overrides** and is gitignored.
