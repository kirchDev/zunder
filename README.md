<div align="center">

# 🧰 zunder

**The Rust framework for kirchDev command-line tools — one base for parsing, output, config, MCP, self-update and packaging**

</div>

---

```bash
gh repo clone kirchDev/zunder && cd zunder && pnpm install && pnpm check
```

The workspace includes `zunder::App` and the unpublished [zunder-version](crates/zunder-version) library. Try the [example](crates/zunder/examples/demo.rs) with `cargo run --locked --example demo -- count 'two words'`.

## 🤔 Why

forgemap, bumpthis and gitignore-sync each built the same infrastructure — argument parsing, JSON output, exit codes, color, config loading, an MCP server, self-update, npm and Homebrew packaging — and the copies drifted apart. zunder takes the best of the three into one base, so a tool only writes its commands and its domain logic.

## 📦 Installation

Nothing is published yet. The first release is planned as the `zunder` crate on crates.io, with the `zunder` developer CLI also on npm as `@kirchdev/zunder`.

## 🚀 Quick start

Use Rust 1.100.1, Node 24 and pnpm 12 in a checkout.

```bash
cargo test --workspace --locked
pnpm install       # tools and Git hooks
pnpm check         # the gate CI runs
pnpm check:fix     # apply lint fixes and formatting
```

## ✨ Features

The facade handles command registration, global flags and dispatch. For the remaining plans, see the [architecture](docs/1.concepts/1.architecture.md) and the [roadmap](docs/1.concepts/2.roadmap.md).

- **🧭 One `main()` for every tool** — clap-derived commands plus built-in `completion`, `info` and `self-update`, with shared global flags.
- **📤 One output contract** — a versioned JSON envelope, stable diagnostics and the same exit codes across tools.
- **⚙️ Config as a service** — discovery, TOML/YAML/JSON, a generated schema and format-preserving edits.
- **🔌 MCP built in** — the protocol layer, scheduler, limits and cancellation, with each tool selecting its own MCP tools.
- **🔄 Verified self-update** — install detection, signed downloads and a daily update notice.
- **📦 Packaging generated** — npm launcher, `install.sh`, Homebrew formula, cargo-binstall metadata and a GitHub Action from one product descriptor.
- **🛠️ A developer CLI** — `zunder new`, `sync`, `status` and `pack` create and keep tool repositories in step.

## 📚 Documentation

The [docs](docs/index.md) cover what zunder is, its planned architecture and the order it gets built in, plus how to contribute and release.

## 🤝 Contributing

PRs welcome. Conventional Commits required (enforced via commitlint). Husky runs the project's linters/formatters on `git commit`.

> [!TIP]
> Run `pnpm check:fix` before pushing — CI will catch what husky missed.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full workflow.

## 🎨 Assets & Branding

The [wordmark](docs/_assets/brand/wordmark.svg) pairs an [image mark](docs/_assets/brand/mark.svg) of four offset half-rings with lettering set in Geist. An AI model (Claude) drew the mark; it is the final mark, not placeholder artwork. See [Branding](docs/2.contributing/6.branding.md) for details.

## 🛣️ Versioning

[Semantic Versioning](https://semver.org/) via [bumpthis](https://bumpthis.dev) — the first release adds `CHANGELOG.md`.

## 📄 License

[MIT](LICENSE) © [Titus Kirch](https://github.com/TitusKirch/) / [IT-Dienstleistungen Titus Kirch](https://kirch.dev)
