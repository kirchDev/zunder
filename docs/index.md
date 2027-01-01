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

Start with [Installation](/getting-started/installation) to add the library
from crates.io or build the developer CLI. You can also
[run the demo](/getting-started/first-run) from a checkout.

<span id="sections"></span>

## Getting started

::page-cards{path="/getting-started"}
::

## Concepts

The [core feature matrix](/concepts/feature-matrix) shows what the framework
provides and how gitignore-sync, bumpthis and forgemap use it.

::page-cards{path="/concepts"}
::

## Guides

Build a CLI with the Rust facade and configure the services your tool uses.

::page-cards{path="/guides"}
::

## Developer CLI

Create a tool repository, check its generated files and stage a signed release.

::page-cards{path="/developer-cli"}
::

## Contributing

Set up a zunder checkout, run its checks and learn how zunder itself is released.

::page-cards{path="/contributing"}
::
