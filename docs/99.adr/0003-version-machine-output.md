---
title: 'Version machine output'
description: 'Keep JSON predictable for scripts while preserving legacy results and raw output streams.'
status: accepted
date: 2026-12-28
---

# ADR-0003 — Version machine output

## Context

A script that reads a command's raw JSON cannot suddenly start looking
under `data`. The [bumpthis v1 schema](https://github.com/kirchDev/bumpthis/blob/eed2a9529184aa00c9c9586d55875d38a0f526e7/crates/cli/schema/output-v1.json)
already distinguishes a completed command from an execution error.

## Decision

Use [Envelope v1](https://github.com/kirchDev/zunder/issues/23) for versioned
JSON. `--json` is an alias for `--format json`. Accept equivalent selections.
Reject conflicts and unknown schemas before dispatch with exit 2, regardless
of argument order.

`--output-schema v1|legacy` selects the JSON contract independently of
`--format`. It never turns on JSON. Preserve human output and emit paths
and shell code as raw streams, including their original newlines. Keep
progress and logs on stderr.

Write one JSON document to stdout in the fixed field order emitted by
[bumpthis v0.12.0](https://github.com/kirchDev/bumpthis/releases/tag/bumpthis-v0.12.0).

1. `command` is a string.
2. A completed command, including a finding, carries its result object in
   `data`. An execution failure carries a diagnostic object in `error`.
   Omit the other field.
3. `ok` is `true` for a completed command and `false` for a failure.
4. `schemaVersion` is the integer `1`.

For example, `bumpthis --json --version` produced this document.

```json
{
  "command": "bumpthis",
  "data": { "version": "0.12.0" },
  "ok": true,
  "schemaVersion": 1
}
```

An error carries a stable `code`, a `message` and a `suggestion`, all strings.
When the source is known, insert `location` after `code` with string fields
`kind` and `value`. Omit `location` otherwise.

## Consequences

Consumers can distinguish a finding from an error even when both exit
nonzero. During [migration](/adr/0004-stage-visible-changes), `legacy`
preserves the command's previous JSON, including an existing envelope
without wrapping it again. Reject a legacy JSON request before execution
when the command has no earlier JSON contract.
