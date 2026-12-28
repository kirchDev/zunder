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
