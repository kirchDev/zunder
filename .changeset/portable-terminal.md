---
'.': minor
---

The default zunder facade now builds for `wasm32-unknown-unknown`. Embedded
commands can use `App::run_from` without pulling in native pipe handling.

**Migration** — Native tools need no changes. For an existing lockfile,
run `cargo update -p zunder-term --precise 0.1.1` before building for
WebAssembly. Supply arguments and output buffers from the host.
