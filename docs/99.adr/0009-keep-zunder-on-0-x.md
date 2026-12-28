---
title: 'Keep zunder on 0.x'
description: 'Let tools adopt breaking framework changes on independent schedules.'
status: accepted
date: 2026-12-28
---

# ADR-0009 — Keep zunder on 0.x

## Context

The [migration order](/concepts/roadmap) gives each tool a chance to
expose gaps in the framework. A breaking API change for the next tool
could otherwise force a simultaneous migration of earlier tools.

## Decision

Follow the [versioning policy](/concepts/roadmap#versioning). Keep zunder
on 0.x while the tools are pre-1.0. Ship a breaking framework change in a
new minor release with a changelog entry. Each tool pins its zunder
version and upgrades independently.

## Consequences

A tool can stay on its previous pin while its maintainers adapt their
code. Several framework minors can therefore coexist across the tools.
An upgrade preserves published tags, release asset names, npm package
names and environment variable names byte for byte. A framework minor
bump does not replace the tool's own
[deprecation period](/adr/0004-stage-visible-changes).
