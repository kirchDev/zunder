# Contributing to zunder

## Code of Conduct

This project follows the [Contributor Covenant Code of Conduct](CODE_OF_CONDUCT.md). By participating, you agree to uphold it.

## Reporting issues

- **Questions, ideas, possible bugs**: the [Discord forum](https://discord.kirch.dev/).
- **Confirmed bugs**: a [Bug report](https://github.com/kirchDev/zunder/issues/new?template=bug_report.yml), with a minimal reproduction.
- **Features**: a [Feature request](https://github.com/kirchDev/zunder/issues/new?template=feature_request.yml).
- **Security vulnerabilities**: **never** a public issue — follow [SECURITY.md](SECURITY.md).

## Development setup

Install Git, Node **24** and **pnpm 12.22.0** for the repository tooling. Use
Rust **1.100.1** with rustfmt and Clippy as pinned in
[`rust-toolchain.toml`](rust-toolchain.toml).

```bash
git clone --branch dev https://github.com/kirchDev/zunder.git
cd zunder
pnpm install --frozen-lockfile
```

The install sets up the Husky hooks.

## Running the suite

Run the checks from the repository root.

| Command                           | What it checks                       |
| :-------------------------------- | :----------------------------------- |
| `pnpm check`                      | The repository gate CI runs on Linux |
| `cargo test --workspace --locked` | Tests across the Rust workspace      |

Run the [development checks](docs/2.contributing/1.development.md#run-the-gate)
for the part of the repository you change. That page explains the separate
[CI workflows](docs/2.contributing/1.development.md#which-checks-run-on-a-pull-request)
and how to reproduce their Rust checks.

## Branching & PRs

1. Branch off `dev` and open the PR against `dev`. Never push to `main`.
2. Conventional Commits, enforced by commitlint. Mark a breaking change with `!` or a `BREAKING CHANGE:` footer.
3. One concern per PR.
4. Changing a default? Update the README, this file or the comment beside it.

## Style & quality gates

Husky runs lint-staged on pre-commit and commitlint on the commit message.
If a hook fails, fix the issue and commit again. Use `--no-verify` only when
explicitly asked. Run `pnpm check:fix` to fix lint and formatting issues.

## Releases

After a push to `main`, [bumpthis](https://bumpthis.dev) prepares or refreshes the managed release PR. Merging that PR triggers tagging and publication of the [GitHub release](docs/2.contributing/2.releases.md).

## AI agents

Agent guidance lives in [`AGENTS.md`](AGENTS.md). Claude Code (v2.1.277+) loads it only while no `CLAUDE.md` or `CLAUDE.local.md` sits in or above the working directory — don't add a `CLAUDE.md`.

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
