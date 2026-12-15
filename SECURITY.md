# Security Policy

## Scope

`zunder` is a Rust framework for kirchDev command-line tools, together with its `zunder` developer CLI. Its code runs inside every tool built on it, so a flaw here reaches all of them: self-update, verified downloads, the MCP server, the install script and the generated packaging are the most sensitive parts.

Until the first release, the supported version is the **tip of `main`**. After it, security fixes go into the **latest release**; there are no maintenance branches.

## Reporting a Vulnerability

**Please do not file a public GitHub issue for security problems.**

A "vulnerability" here typically means:

- A way to make an update, download or install accept an unverified or substituted artifact.
- Code execution, path traversal or secret disclosure through configuration, MCP requests or generated files.
- An insecure default in a workflow (e.g. overly broad `permissions`) or a misconfigured Action that could leak secrets.
- A dependency that introduces a known CVE.

Use one of the following private channels:

1. **GitHub Private Vulnerability Reporting** (preferred): open a private advisory at <https://github.com/kirchDev/zunder/security/advisories/new>.
2. **Email**: [titus.kirch@kirch.dev](mailto:titus.kirch@kirch.dev). PGP available on request.

Please include:

- A description of the vulnerability and its impact on tools built with zunder.
- Steps to reproduce.
- Any suggested fix, if you have one.

### What to expect

| Stage                        | Target timeline                                   |
| :--------------------------- | :------------------------------------------------ |
| Acknowledgement of report    | within **3 business days**                        |
| Initial assessment & triage  | within **7 business days**                        |
| Patch released (if accepted) | depends on severity — critical issues prioritised |
| Public disclosure & advisory | coordinated with reporter after the patch ships   |

## Credit

Reporters who follow this process responsibly are credited in the [CHANGELOG](CHANGELOG.md) and the corresponding GitHub Security Advisory, unless they prefer to remain anonymous.

---

Maintained by [Titus Kirch](https://github.com/TitusKirch/) / [IT-Dienstleistungen Titus Kirch](https://kirch.dev).
