---
title: 'zunder documentation'
description: 'Build a Rust command-line tool with zunder and use its developer CLI to maintain the repository.'
icon: lucide:book-open-text
---

![The zunder mark](./_assets/brand/favicon.svg){width="48" height="48" zoom="false"}

zunder is a Rust framework for building kirchDev command-line tools. A tool
supplies its clap commands and handlers. The framework handles dispatch and
provides libraries for output, configuration, terminal interactions, MCP
and verified updates. The developer CLI scaffolds tool repositories, checks
generated files for drift and stages signed release artifacts.

::callout{type="info" title="Run zunder 0.1.x from source"}
Use a [source checkout](/getting-started/installation) to try the framework
and the developer CLI. See the [first release criteria](/contributing/releases#first-release-criteria)
for the packaged facade.
::

## Sections

::page-cards
::

- [Get started](/getting-started/first-run) by running the demo and building a
  tool with the facade.
- Explore the [architecture](/concepts/architecture), developer CLI and
  [tool migration roadmap](/concepts/roadmap).
- [Set up a contributor checkout](/contributing/development) or see the
  [zunder branding assets](/contributing/branding).
