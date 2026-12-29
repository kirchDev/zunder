---
title: 'Stage visible changes'
description: 'Give scripts time to migrate even when a tool ships several minors in quick succession.'
status: accepted
date: 2026-12-28
---

# ADR-0004 — Stage visible changes

## Context

Changing a default can break a script without changing its command line.
Release counts alone give users little time when releases cluster. Time
alone gives them no guarantee that a compatible version shipped.

## Decision

Apply the [deprecation rule](https://github.com/kirchDev/zunder/issues/11)
to visible changes such as exit codes, color and JSON. Count stable minor
releases of each tool separately. Patches never advance a stage.

- **N** announces the change and offers the new behavior. Keep the old
  default and provide an explicit legacy selector.
- **N+1** is the earliest possible switch. Wait at least 30 days after N.
  Before changing the JSON default, require both the MCP adapter and the
  GitHub Action to pin and test the schema each consumes under both defaults.
- **N+2** is the earliest possible removal. Keep explicit legacy support
  until a later minor at least 30 days after the actual switch. Removal
  requires a separate recorded decision and a changelog entry.

## Consequences

At N a script can pin `--json --output-schema legacy` while its tests try
`--json --output-schema v1`. Once the parser reads `data` on
success and `error` on failure, the script can pin v1 before the switch.

If N+1 ships on day 20 and the integrations finish testing on day 35, the
default can switch at N+2 on day 40. The old script still works with its
legacy pin. Removal must wait until at least day 70 and N+3, even if a
patch ships in between.
