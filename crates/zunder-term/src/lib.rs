//! Human terminal output and process interruption for command-line tools.

#![forbid(unsafe_code)]

use std::ffi::OsStr;

/// The command's parsed choice. Resolve it separately for each human stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
    /// During migration, use the tool’s original decision for this destination.
    Legacy(bool),
}

/// Unmodified values of NO_COLOR, FORCE_COLOR and TERM.
#[derive(Clone, Copy, Debug, Default)]
pub struct ColorEnv<'a> {
    pub no_color: Option<&'a OsStr>,
    pub force_color: Option<&'a OsStr>,
    pub term: Option<&'a OsStr>,
}

impl ColorChoice {
    pub fn enabled(self, env: ColorEnv<'_>, is_terminal: bool) -> bool {
        match self {
            Self::Always => return true,
            Self::Never => return false,
            Self::Legacy(enabled) => return enabled,
            Self::Auto => {}
        }
        if env.no_color.is_some_and(|value| !value.is_empty()) {
            return false;
        }
        if let Some(value) = env.force_color.filter(|value| !value.is_empty()) {
            return value != "0";
        }
        env.term != Some(OsStr::new("dumb")) && is_terminal
    }
}

/// Escape a foreign human-readable field before adding trusted styles.
/// Keep the original value for paths, shell output and machine protocols.
pub fn sanitize(field: &str) -> String {
    let mut safe = String::with_capacity(field.len());
    for ch in field.chars() {
        if ch.is_control()
            || matches!(ch, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            safe.extend(ch.escape_default());
        } else {
            safe.push(ch);
        }
    }
    safe
}

mod writer;
pub use writer::{CheckedWriter, Delivery, Stream};

mod interrupt;
pub use interrupt::{Group, GroupEnd, InstallError, Interrupt, InterruptGuard, Interrupted};

mod report;
pub use report::{Level, ReportOptions, Reporter};

mod palette;
pub use palette::{BrandColor, Palette, Role};
