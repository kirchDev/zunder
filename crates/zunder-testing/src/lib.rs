//! Test support for CLI migrations.
//!
//! On x86_64 Linux, provide Git and the read-only release cache described in
//! `fixtures/README.md`. Run `cargo test --locked -p zunder-testing -- --include-ignored`
//! to include the archived executables. No assets are fetched by this crate.
//!
//! ```no_run
//! # #[cfg(unix)] {
//! use std::path::Path;
//! let cache = std::env::var_os("ZUNDER_FIXTURE_CACHE").unwrap();
//! let old = zunder_testing::Frozen::load("bumpthis", Path::new(&cache)).unwrap();
//! old.cases()["next"].compare(old.binary(), Path::new("target/debug/bumpthis")).unwrap();
//! # }
//! ```
//!
//! Supply separately reviewed bytes to `Case::transition` for a staged default
//! change. Test the explicit selector with `Case::legacy`. Keep historical MCP
//! transcripts separate from the live protocol checks in `Mcp::check`.
//!
//! Process, shim and mode checks use Unix APIs. Run trusted test programs in
//! an offline sandbox. Private working directories do not restrict system access.
#![forbid(unsafe_code)]

#[cfg(unix)]
mod compare;
#[cfg(unix)]
mod process;
#[cfg(unix)]
pub use compare::*;
#[cfg(unix)]
mod tree;
#[cfg(unix)]
pub use tree::{FileState, Tree};
#[cfg(unix)]
mod shim;
#[cfg(unix)]
pub use shim::Shim;
#[cfg(unix)]
mod frozen;
#[cfg(unix)]
pub use frozen::Frozen;
#[cfg(unix)]
mod mcp;
#[cfg(unix)]
pub use mcp::Mcp;
mod release;
pub use release::Release;
mod skill;
pub use skill::{SkillDrift, check_skill};
/// Check handwritten Markdown against the configured app alongside skill drift.
pub use zunder_reference::validate as check_examples;
