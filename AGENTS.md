# AGENTS.md

zunder is the Rust framework kirchDev command-line tools are built on. The Node package at the root is the meta layer around it: lint, format, hooks, the gate and the release setup. What zunder covers and how it is laid out is in `docs/1.concepts/`; why the meta defaults are set the way they are is in `docs/2.contributing/`.

## Commands

| Command          | Note                                                                                                                       |
| :--------------- | :------------------------------------------------------------------------------------------------------------------------- |
| `pnpm check`     | **The gate**, and what CI runs: `oxlint`, `oxfmt --check`, `tsc` and the permission-policy parity check (`check:policy`). |
| `pnpm check:fix` | Fixes lint and format. `pnpm format` only checks.                                                                          |

## Meta layer

- **Node 24, pnpm 12**, pinned in `.nvmrc`, `engines` and `packageManager`. Keep `minimumReleaseAge: 4320` and `nodeLinker: isolated` in `pnpm-workspace.yaml`; leave `pmOnFail` unset (reason in the file).
- **oxc, not eslint/prettier** — `.oxlintrc.json`, `.oxfmtrc.json`. `README.md` and `AGENTS.md` stay out of `oxfmt`.
- **TypeScript without a build step**: `scripts/check-policy-parity.ts` and the `*.config.ts` run on Node's type stripping; `tsconfig.json` sets `erasableSyntaxOnly` — no enums, no parameter properties.
- **Conventional Commits**, enforced by commitlint on commit-msg; Husky runs `lint-staged` on pre-commit. Never `--no-verify` unless asked.
- **Dependabot security blocks never get `target-branch`** (reason in `.github/dependabot.yml`).

## Workflows and releases

- **Never paste a workflow body into `.github/workflows/`.** CI, CodeQL, the promotion PR and the queue workflows call bodies in `kirchDev/workflows`, pinned by commit SHA with the version as a trailing comment. `release.yml` is the one local workflow.
- **Leave `package.json` `version` and `CHANGELOG.md` to the managed release PR.** bumpthis (`bumpthis.toml`) opens it on `bumpthis/release/main` after each push to `main`; merging it tags `v{version}` and publishes the GitHub release.
- **Bump the bumpthis Action SHA and its `version:` input together** in `release.yml` — the SHA pins the installer, `version` pins the CLI, and both must name the same `bumpthis-v*` release.

## Branching

- **Branch off `dev` and open PRs into `dev`.** The promotion PR rolls `dev` into `main`.
- **Merge the promotion PR with a merge commit, never a squash** — a squash turns every `feat:`/`fix:` into one `chore:` and bumpthis prepares no release.

## Permission policy

- **`.claude/settings.json` and `.codex/rules/default.rules` carry the same block list and change together**; `pnpm check:policy` proves it. A gap the two rule languages force goes into `DELIBERATE` in `scripts/check-policy-parity.ts` and the rules header.
- **`deny` holds only what a mistaken yes cannot undo; `allow` holds only what runs many times per session.** Everything else prompts.
- **Never allow a rule that runs arbitrary code** — `pnpm exec turbo run`, a raw `pnpm dlx`, `find . *`. One such rule voids the whole block list.

## Agent setup

- **Change `.tituskirch-skills.json` through the `configure-tituskirch-skills` skill**; its `syncTemplate` record belongs to `sync-template`. The skills are installed with `pnpm dlx skills add TitusKirch/skills`, never vendored; `pnpm skills:update` refreshes the project-scoped ones.
- **`.claude/settings.local.json` holds per-machine overrides** and is gitignored.
