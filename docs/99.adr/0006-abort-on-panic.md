---
title: 'Abort on panic'
description: 'Separate unrecoverable Rust panics from the outcomes that CLI callers can handle.'
status: accepted
date: 2026-12-28
---

# ADR-0006 — Abort on panic

## Context

A panic can leave a command halfway through a change. Treating that as
a routine command failure would imply the tool can safely finish its
cleanup and report a result.

## Decision

Use [`panic = "abort"`](https://github.com/kirchDev/zunder/issues/11)
for release binaries. Terminate the process on a Rust panic without
unwinding the stack. Handle expected errors and user interrupts explicitly
through the [CLI exit codes](/adr/0002-distinguish-findings-from-errors).

## Consequences

Release binaries can omit panic unwinding machinery. Destructors cannot
guarantee cleanup after a panic, and callers cannot rely on a final JSON
document or a particular CLI status. Reserve 130 for a handled user abort.
