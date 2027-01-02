# 0.7.0 (2027-01-02)

## Features

- add upgrade-zunder for verified Rust CLI migrations ([68f19cc](https://github.com/kirchdev/zunder/commit/68f19cc63eaaab20867225b7140f5ef4ebc471f1))

The default zunder facade now builds for `wasm32-unknown-unknown`. Embedded
commands can use `App::run_from` without pulling in native pipe handling.

**Migration** — Native tools need no changes. For an existing lockfile,
run `cargo update -p zunder-term --precise 0.1.1` before building for
WebAssembly. Supply arguments and output buffers from the host.

# 0.6.0 (2027-01-01)

The developer CLI now records the repository release in `.zunder/state.json`.

**Migration** — Save local edits and run `zunder sync` with the target generator.
On conflict, restore the reported sections from the last successful generation
and retry. Run sync again to confirm it reports `current` with no further changes.
Review and commit the state and generated changes together. No intermediate
generator or manual version edit is needed.

# 0.5.2 (2027-01-01)

## Bug fixes

- **deps:** bump js-yaml from 4.3.2 to 4.3.3 ([450bc10](https://github.com/kirchdev/zunder/commit/450bc100ae75460d1f896f392a98cb237774a05b))

# 0.5.1 (2027-01-01)

## Bug fixes

- **mcp:** let started changes finish when the Windows server exits ([c1c06dd](https://github.com/kirchdev/zunder/commit/c1c06ddc2c5d87fed346fc6b300fc147df0669fa))

# 0.5.0 (2027-01-01)

## Features

- **runtime:** share shell profiles, MCP command adapters and verified updates ([be23ebb](https://github.com/kirchdev/zunder/commit/be23ebb47a306362c82561998483b55572524dec))

# 0.4.0 (2027-01-01)

## Features

- preserve CLI dispatch and support structured MCP re-execution ([300ccc6](https://github.com/kirchdev/zunder/commit/300ccc677f828b3fb963c79cf06ac5e2136edb17))

# 0.3.1 (2027-01-01)

## Bug fixes

- **cli:** track the bundled runtime and check scaffold upgrades in CI ([656ac7e](https://github.com/kirchdev/zunder/commit/656ac7e311d514f2947c57006e91d270a8588b5d))

# 0.3.0 (2026-12-31)

## Features

- support legacy JSON and shared asset verification for gitignore-sync ([33d3d0c](https://github.com/kirchdev/zunder/commit/33d3d0cccc128553a336d2839d5873e4524880b1))

# 0.2.0 (2026-12-31)

## Features

- publish zunder and MCP with crates.io trusted publishing ([615ad3d](https://github.com/kirchdev/zunder/commit/615ad3d2e2f7765568b39842144fccf3f87cb07c))

# 0.1.2 (2026-12-30)

Test direct upgrades from the v0.1.0 scaffold and document how to check 0.x migration steps.

# 0.1.1 (2026-12-29)

## Bug fixes

- **deps:** update tar, minimatch and zod in the Duxt site preset ([48af63d](https://github.com/kirchdev/zunder/commit/48af63d1d8288aa8bc63db6c8dfa0bea4ae8e974))
- **deps:** remove the site tar override and node-pre-gyp patch ([040dfab](https://github.com/kirchdev/zunder/commit/040dfab8560d4666af6119898cffac0a23ad6cab))

# 0.1.0 (2026-12-29)

## Features

- add checked release and development identities ([6a978de](https://github.com/kirchdev/zunder/commit/6a978de6389c4447c99f51f4c3003685c733c133))
- add stable diagnostics with optional documentation links ([3b05d29](https://github.com/kirchdev/zunder/commit/3b05d295c718a73c21e13fd56ad1b623ba19a8ee))
- add shared terminal output and interrupt handling ([5c50a36](https://github.com/kirchdev/zunder/commit/5c50a36df385f384d5a2c4da50a279d37aaeeb15))
- select and deliver versioned command output ([8df832a](https://github.com/kirchdev/zunder/commit/8df832a5027e3d6ff7be30302154b09672fac80a))
- add stderr reporting and bounded confirmation ([2692234](https://github.com/kirchdev/zunder/commit/2692234cf7edae4f13a64fd95316c8546cdffc17))
- add typed configuration loading with provenance ([156b12f](https://github.com/kirchdev/zunder/commit/156b12f6695c5ed7b0f2177f7e14bbd38a39f496))
- run typed commands and opt-in built-ins through zunder App ([05adbd9](https://github.com/kirchdev/zunder/commit/05adbd96f60f66a61c73904df3b27fcebb1941f4))
- serve registered CLI commands over MCP ([41a0b52](https://github.com/kirchdev/zunder/commit/41a0b5263eb6da2dda7e52f4a08375b1f15a2034))
- verify and recover standalone updates in zunder ([2fba9ef](https://github.com/kirchdev/zunder/commit/2fba9efa46cadd09302ca9b0f3710c147475e1ee))
- add shared CLI migration tests with frozen release replay ([32ce6b4](https://github.com/kirchdev/zunder/commit/32ce6b4d44be6ea23cb879f785ba61d4826daf17))
- create and safely sync zunder tool projects ([9c7200f](https://github.com/kirchdev/zunder/commit/9c7200ff2861c836b479d6fedd9c1640f1feac13))
- sync the shared cargo-deny policy across tools ([3b7c0a2](https://github.com/kirchdev/zunder/commit/3b7c0a2aa5a61069953ff51439aba19cb73a2399))
- run owned subprocesses and scheduled hooks ([c04d94d](https://github.com/kirchdev/zunder/commit/c04d94d12f806b241da58c2263e824e3ad101813))
- add a zunder skill for Rust CLI authors ([b25b373](https://github.com/kirchdev/zunder/commit/b25b3737664c814c1c6c95bfb7f65f044c4ae988))
- protect standalone updates on Unix and Windows ([d698837](https://github.com/kirchdev/zunder/commit/d6988373eea7d8fa06a2366452e023bec47c727a))
- generate terminal and clap colors from brand.json ([92498cb](https://github.com/kirchdev/zunder/commit/92498cb32e0592e91c6c1632b8eae89f94db171c))
- sync the Rust minimum and toolchain per zunder release ([e54491f](https://github.com/kirchdev/zunder/commit/e54491fd0e82a0a9a8824f02c1f2c6bbe2695b35))
- stage verified tool releases with zunder pack ([96ddb1c](https://github.com/kirchdev/zunder/commit/96ddb1c1f078794f4c6e794b5fa0aa5592507201))
- scaffold versioned Duxt sites for CLI tools ([f481f64](https://github.com/kirchdev/zunder/commit/f481f64abefedc0963c48061b113bf4ced76cbe1))
- generate CLI references and validate examples from clap ([d7fc0a3](https://github.com/kirchdev/zunder/commit/d7fc0a34da6c90b2134c8669bbb44ed316b27796))
- register runtime environment reads and exit codes ([59c15a4](https://github.com/kirchdev/zunder/commit/59c15a4919d7583b0c7b2f3cac75dcf2f625f72c))
- add an offline info report to the zunder facade ([95ae3e6](https://github.com/kirchdev/zunder/commit/95ae3e6302eef85c1e52cc698c8c72d644b56344))
- package and verify the zunder 0.1.0 facade ([90cac77](https://github.com/kirchdev/zunder/commit/90cac7758e0b214791af25b5b186bedddda28250))

## Bug fixes

- **deps:** bump es-toolkit from 1.51.0 to 1.54.0 ([16af2e6](https://github.com/kirchdev/zunder/commit/16af2e6afcb2112101bbc20a83485716f8e28552))
- align generated Cargo updates with the shared Dependabot policy ([58fa0c5](https://github.com/kirchdev/zunder/commit/58fa0c5989bf73213d32aa2fb69ce1ac2635f7cd))
- release the updater lock when an operation ends ([5de4cb2](https://github.com/kirchdev/zunder/commit/5de4cb2037289722d0ad77ea857b536354bb3ae4))
