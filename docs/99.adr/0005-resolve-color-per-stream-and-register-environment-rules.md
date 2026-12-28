---
title: 'Resolve color per stream and register environment rules'
description: 'Preserve named exceptions while giving new switches a common interpretation.'
status: accepted
date: 2026-12-28
---

# ADR-0005 — Resolve color per stream and register environment rules

## Context

A user may pipe stdout to a file and still read diagnostics on a terminal.
[gitignore-sync v0.13.0](https://github.com/kirchDev/gitignore-sync/blob/ef481b0603358a420dee9c57b7d40ce5cac9cb54/src/ui.rs#L61-L73)
cached a choice based on stdout and the presence of two variables. Treating
every environment value as a switch would also change existing opt-outs.

## Decision

Keep published variable names byte-identical. Use [one registry](https://github.com/kirchDev/zunder/issues/31)
for each name's readers, accepted values, sensitivity and exceptions.
For new framework switches, unset, empty, `0` and `false` mean off.
Every other nonempty value means on. Keep shipped exceptions, including
opt-outs and CI detection, until they go through
[deprecation](/adr/0004-stage-visible-changes). Parse paths, explicit
filenames and log levels as their own types.

Apply the [color convention](https://github.com/kirchDev/zunder/issues/22)
separately to human output on stdout and stderr. The first matching rule
wins. Ignore empty color overrides.

1. An explicit `--color` choice forcing color on or off wins.
2. Nonempty `NO_COLOR` disables color, even `NO_COLOR=0`.
3. `FORCE_COLOR=0` disables color. Other nonempty values enable it.
4. `TERM=dumb` disables color.
5. Enable color only if this stream is a terminal.

## Consequences

Forcing color on with `--color` wins over `NO_COLOR=1`. Without that flag,
`NO_COLOR=1` wins over `FORCE_COLOR=1`. With no overrides and a normal
terminal, redirecting stdout leaves the file plain and interactive stderr
colored. A file named `false` remains a filename.
