---
title: 'Re-execute the CLI for MCP'
description: 'Run explicitly selected commands through the same executable that serves MCP.'
status: accepted
date: 2026-12-28
---

# ADR-0007 — Re-execute the CLI for MCP

## Context

A second implementation of a command inside the Model Context Protocol
(MCP) server could drift from the CLI's validation and side effects.
Running arbitrary command lines would expose more than the tool author
selected.

## Decision

Expose only registered tools with declared input schemas. A
[typed adapter](https://github.com/kirchDev/zunder/issues/26) validates a
call, maps its values to arguments for a fixed command and re-executes the
same binary directly. The caller cannot supply a shell program or choose
the executable.

Pin `--format json --output-schema v1 --no-input` and close child stdin.
Read one complete [Envelope v1](/adr/0003-version-machine-output) from
child stdout, capture stderr separately and use the exit status alongside
the result. Reserve server stdout for JSON-RPC replies.

## Consequences

The server pays a process startup cost for each call. It can reuse CLI
behavior, limit the child and survive a child panic. A finding at exit 1
still has a result. An error at exit 2 carries a diagnostic. A failed
spawn or a missing, partial or malformed envelope cannot count as success.
