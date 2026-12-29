---
title: 'Distinguish findings from errors'
description: 'Let scripts tell a completed check with findings from a failure to run the check.'
status: accepted
date: 2026-12-28
---

# ADR-0002 — Distinguish findings from errors

## Context

A script deciding whether to fix a file needs to know whether the check
finished. The [pre-migration cases](https://github.com/kirchDev/zunder/blob/3238275f1d9365507df23a3aa08a1b1e6482f870/fixtures/expected/cases.json)
include operational failures that returned 1.

## Decision

Use the [shared CLI exit codes](https://github.com/kirchDev/zunder/issues/11)
across tools.

| Exit | Meaning | Example                                                   |
| :--- | :------ | :-------------------------------------------------------- |
| 0    | Success | The check completed and found no drift.                   |
| 1    | Finding | The check completed and found drift.                      |
| 2    | Error   | The tool could not read its input or parse the arguments. |
| 130  | Abort   | The user interrupted the command.                         |

## Consequences

A script can act on findings without parsing human diagnostics. At exit 1
it can still consume a completed [JSON result](/adr/0003-version-machine-output).
A script that used 1 for any failure needs the
[deprecation window](/adr/0004-stage-visible-changes) to update its branches.
A [Rust panic](/adr/0006-abort-on-panic) falls outside these ordinary outcomes.
