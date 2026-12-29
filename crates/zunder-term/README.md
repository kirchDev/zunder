# zunder-term

## Human output

Pass the parsed `ColorChoice` and the original `NO_COLOR`, `FORCE_COLOR`
and `TERM` values to the renderer. Call `enabled` twice, once with stdout's
`is_terminal()` and once with stderr's. Only `Auto` consults the environment.
See the [color rules](../../docs/99.adr/0005-resolve-color-per-stream-and-register-environment-rules.md).

For an existing tool, start with its current behavior. Use
`ColorChoice::Legacy(previous_decision)` for that destination, including
when a script explicitly selects legacy behavior after the default switches.
For example, gitignore-sync v0.13.0 used stdout for both streams and
colored redirected output even with `FORCE_COLOR=0`. Shared `Auto` disables
color in that case. Keep each tool's existing status mapping and version
spelling on its compatibility path. Follow the [deprecation window](../../docs/99.adr/0004-stage-visible-changes.md)
for switching defaults and retiring that path. The crate adds no CLI flags.

Call `sanitize` on each foreign display field before applying trusted styles
or joining fields with newlines, even in plain mode. Redact secrets separately.
Use the original inputs for machine serialization, filesystem and shell use.

Keep one `CheckedWriter` per stream. Check both `write_all` and `flush`.
On `Delivery::Closed`, continue the command and return its own status.
Do not retry a partially emitted message. Other errors, including a broken
stderr pipe, reach the caller. A protocol response needs a complete write
and flush.

## Reporting and confirmation

Create one `Reporter` over stderr before dispatch. The facade supplies
`ReportOptions` from the parsed invocation, both terminal checks, the tool's
CI detection, color settings and the raw `<TOOL>_LOG` value. Count verbose
flags on both sides of the subcommand. Quiet and verbose together are a
usage error (exit 2). Keep `gis -v` for version and use only `--verbose`
for verbosity there.

| CLI selection           | Most detailed level |
| ----------------------- | ------------------- |
| `-q` or `--quiet`       | `error`             |
| One `-v` or `--verbose` | `info`              |
| Two or more             | `debug`             |

With no flags, accept `error`, `warn`, `info` or `debug`. An unset or empty
value selects `warn`. Any other value selects `warn` with one warning.
Progress uses complete plain lines on terminal stderr outside CI unless
quiet, even with color disabled. Only log labels use the stderr color decision.

Pass the registry's sensitive environment values and any command secrets in
`sensitive`. Supply raw text to the reporter. It masks exact nonempty values
before escaping controls in logs, progress and questions. Keep secrets out
of command results and diagnostics before serialization. Propagate write
and flush errors without retrying on stdout.

Set `json` from the resolved format, including `--format json`. JSON, MCP
and `--no-input` disable both confirmation paths before any I/O. Use
`confirm` only with terminal stdin and stderr outside CI. Only `Ok(true)`
authorizes an action. Handle interruption as an abort.

Only bumpthis operations that already accept typed confirmation on a pipe
may call `confirm_bumpthis_pipe`. Give it exclusive access to unbuffered
stdin. Even in CI, it reads silently for **one second total**, at most five
bytes. Send exactly `yes` with LF or CRLF. A mismatch, EOF before the line
ending or a timeout refuses the operation. No reader stays behind. A partial
or overlong answer disables further reads on that reporter.

### Migration checks

Run `cargo test --locked -p zunder-term -p zunder-output`. The sample command
exercises the reporter alongside command output. Connect the facade and
sensitivity registry when available and replay the
[release fixtures](../../fixtures/README.md) at each tool migration.

Gitignore-sync v0.13.0 printed `0.13.0` for `-v` and rejected `--verbose`.
Bumpthis v0.12.0 printed a question on stdout during piped `tui` approval.
The new silent, timed read changes that behavior. Follow the
[deprecation window](../../docs/99.adr/0004-stage-visible-changes.md) for
these visible changes. Announce and offer the new path at minor N with the
old default and an explicit legacy selector. Switch no earlier than N+1
and 30 days later. Keep the selector through the switch until a separate
decision and changelog entry at N+2 or later, at least 30 days after switching.

## Interrupts

Install one `InterruptGuard` per command. The event source calls
`Interrupt::trigger` on an ordinary thread and returns a subscription that
unregisters and joins on drop. Failed setup must unwind its own partial
registration. A busy guard leaves the existing subscription untouched.

Register each owned child group with the process layer's teardown callback.
Keep the returned registration until child exit, or consume it with
`cancel` for a request-local cancellation. The callback runs synchronously
once, so it must finish without waiting for another group's callback.
Report teardown errors through the process layer. Check `interrupted()`
during work and `finish()` on return to include events during unsubscribe.
Map `Interrupted` to exit 130.

Run `cargo test -p zunder-term --locked` for the public contracts. Tests
inject interrupts and use pipes to control worker lifetimes. Native signal
delivery, Unix process groups and Windows jobs need integration tests once
the platform and process adapters land. On each platform, interrupt a real
group with a grandchild holding a pipe, race child exit, verify bounded
cleanup and reaping, and check that an unrelated group survives. Rerun the
[legacy fixtures](../../fixtures/README.md) against each migrating tool
under both defaults.
