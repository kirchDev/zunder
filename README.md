<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/_assets/brand/wordmark-dark.svg">
    <img src="docs/_assets/brand/wordmark.svg" alt="zunder" height="48">
  </picture>
</h1>

**The Rust framework for kirchDev command-line tools — one base for parsing, output, config, MCP, self-update and packaging**

</div>

---

```bash
git clone --branch dev https://github.com/kirchDev/zunder.git
cd zunder
cargo run --locked -p zunder --example demo -- count 'two words'
```

That's it. The [example](crates/zunder/examples/demo.rs) prints `2` and exits successfully.

## 🤔 Why

forgemap, bumpthis and gitignore-sync each built the same infrastructure — argument parsing, JSON output, exit codes, color, config loading, an MCP server, self-update, npm and Homebrew packaging — and the copies drifted apart. zunder takes the best of the three into one base, so a tool only writes its commands and its domain logic.

## 📦 Installation

Build from a checkout with the Rust toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml). The [installation guide](docs/3.getting-started/1.installation.md) has the developer CLI build and help commands.

For a Rust project, add the [published library](https://crates.io/crates/zunder) with `cargo add zunder@=0.1.3`. The library and repository versions advance independently. To build the developer CLI at a specific release, use its [GitHub source archive](https://github.com/kirchDev/zunder/releases). The commands above follow `dev`.

### Skill for Rust CLI authors

The [zunder skill](skills/zunder/SKILL.md) helps you start a CLI or add a command using the library revision your project selects. From the consumer project, point the skills installer at this checkout and select only `zunder` for Codex.

```bash
pnpm dlx skills add /path/to/zunder/skills --skill zunder --agent codex
```

Keep the installed copy in `.agents/skills/zunder/` out of Git. Installing this skill leaves your Cargo dependencies unchanged.

## 🚀 Quick start

Follow [First run](docs/3.getting-started/2.first-run.md) to run the demo, then [build your own CLI](docs/4.guides/1.build-a-cli.md) with `zunder::App`. Use the [developer CLI](docs/5.developer-cli/1.create-a-tool.md) when you also want the repository scaffold and shared policy.

## ✨ Features

- **🧭 Command facade.** Register clap-derived commands, share global flags, and enable built-ins such as `completion` and `info`. The [zunder-version](crates/zunder-version) crate validates tool build identities.
- **📤 Output contract.** Use a versioned JSON envelope, stable diagnostics and distinct exit codes for findings and errors.
- **⚙️ Configuration.** Discover and load settings in TOML, YAML or JSON, generate a JSON Schema and edit supported formats with formatting preserved.
- **🔌 MCP.** Expose selected commands through the shared protocol layer, scheduler and cancellation support.
- **🔄 Updates.** Detect install methods, show update notices and let eligible standalone installs replace their binary with a verified release.
- **🛠️ Developer CLI.** Use `zunder new`, `sync` and `status` to scaffold and maintain a tool. Use `zunder pack` to [stage its signed release locally](docs/5.developer-cli/4.pack-a-release.md) for distribution.

## 📚 Documentation

The [docs](docs/index.md) cover the framework's [architecture](docs/1.concepts/1.architecture.md) and the contributor workflow. The [core feature matrix](docs/1.concepts/4.feature-matrix.md) links each capability to its tests. The [migration reviews](docs/1.concepts/2.roadmap.md) record compatibility and live upgrades.

## 🤝 Contributing

PRs welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) for setup, local Rust checks and the CI gate.

## 🎨 Assets & Branding

The [wordmark](docs/_assets/brand/wordmark.svg) pairs an [image mark](docs/_assets/brand/mark.svg) of four offset half-rings with lettering set in Geist. An AI model (Claude) drew the final mark. See [Branding](docs/2.contributing/6.branding.md) for details.

## 🛣️ Versioning

zunder uses [Semantic Versioning](https://semver.org/) via [bumpthis](https://bumpthis.dev). The managed release PR writes `CHANGELOG.md`.

## 📄 License

[MIT](LICENSE) © [Titus Kirch](https://github.com/TitusKirch/) / [IT-Dienstleistungen Titus Kirch](https://kirch.dev)
