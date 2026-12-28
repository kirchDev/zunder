---
title: 'zunder documentation'
description: 'zunder is the planned Rust framework that every kirchDev command-line tool is built on: what it covers, how it is laid out and in which order it gets built.'
icon: lucide:book-open-text
---

::callout{type="info" title="Status: in development"}
The workspace includes `zunder::App` for command dispatch and `zunder-version`
for build identities. The developer CLI is still planned.
::

zunder is a Rust framework for building kirchDev command-line tools the same way.
A tool built on zunder supplies its commands, its domain logic, its configuration
schema and the MCP tools it exposes. zunder supplies everything else: argument
parsing, output and exit codes, color, configuration loading and the MCP server.
It also owns self-update, update notices and the packaging for npm, the install
script, Homebrew and cargo-binstall.

forgemap, bumpthis and gitignore-sync each solve those problems today, each in
its own way. zunder takes the best of the three into one base, and the tools move
onto it one at a time.

## Sections

::page-cards
::

- **[Concepts](/concepts/architecture)**: how zunder is split between the
  framework and the tools built on it, and the order in which it gets built.
- **[Contributing](/contributing/development)**: how to work in this repository,
  how zunder is released, and the reasoning behind its meta layer.
