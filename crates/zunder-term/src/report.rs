use crate::{CheckedWriter, ColorChoice, ColorEnv, Palette, Role, Stream, sanitize};
use std::ffi::OsStr;
use std::io::{self, Write};
#[cfg(any(unix, windows))]
use std::time::{Duration, Instant};
#[cfg(any(unix, windows))]
use zunder_platform::{PipeSource, pipe_byte};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

#[derive(Default)]
pub struct ReportOptions<'a> {
    pub stdin_terminal: bool,
    pub no_input: bool,
    pub json: bool,
    pub mcp: bool,
    pub stderr_terminal: bool,
    pub ci: bool,
    pub color: ColorChoice,
    pub palette: Option<Palette>,
    pub truecolor: bool,
    pub color_env: ColorEnv<'a>,
    pub quiet: bool,
    pub verbose: u8,
    /// The tool's unmodified log environment value.
    pub log: Option<&'a OsStr>,
    /// Include values from every sensitive entry in the tool's environment registry.
    pub sensitive: &'a [&'a OsStr],
}

pub struct Reporter<W> {
    stderr: CheckedWriter<W>,
    level: Level,
    sensitive: Vec<String>,
    interactive: bool,
    #[cfg(any(unix, windows))]
    pipe: bool,
    progress: bool,
    color: bool,
    palette: Option<Palette>,
    truecolor: bool,
}

impl<W: Write> Reporter<W> {
    /// Resolve once before dispatch. InvalidInput indicates conflicting flags.
    pub fn new(stderr: W, options: ReportOptions<'_>) -> io::Result<Self> {
        let allow_input = !options.mcp && !options.json && !options.no_input;
        let mut reporter = Self {
            stderr: CheckedWriter::new(Stream::Stderr, stderr),
            level: Level::Warn,
            interactive: options.stderr_terminal
                && options.stdin_terminal
                && !options.ci
                && allow_input,
            #[cfg(any(unix, windows))]
            pipe: !options.stdin_terminal && allow_input,
            progress: options.stderr_terminal && !options.ci && !options.quiet,
            palette: options.palette,
            truecolor: options.truecolor,
            color: (options.palette.is_none() || (!options.json && !options.mcp))
                && options
                    .color
                    .enabled(options.color_env, options.stderr_terminal),
            sensitive: options
                .sensitive
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string_lossy().into_owned())
                .collect(),
        };
        reporter.level = match (options.quiet, options.verbose) {
            (true, 0) => Level::Error,
            (true, _) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "conflicting quiet and verbose flags",
                ));
            }
            (false, 0) => match options.log.unwrap_or_default().to_str() {
                Some("" | "warn") => Level::Warn,
                Some("error") => Level::Error,
                Some("info") => Level::Info,
                Some("debug") => Level::Debug,
                _ => {
                    reporter.log(Level::Warn, "invalid log level, using warn")?;
                    Level::Warn
                }
            },
            (false, 1) => Level::Info,
            (false, _) => Level::Debug,
        };
        Ok(reporter)
    }

    pub fn log(&mut self, level: Level, message: &str) -> io::Result<()> {
        if level <= self.level {
            let message = self.safe(message);
            let label = match level {
                Level::Error => "error",
                Level::Warn => "warn",
                Level::Info => "info",
                Level::Debug => "debug",
            };
            if let Some(palette) = self.palette.filter(|_| self.color) {
                let role = match level {
                    Level::Error => Role::Error,
                    Level::Warn => Role::Warning,
                    Level::Info | Level::Debug => Role::Info,
                };
                let label = palette.style(role, label, self.truecolor);
                self.write(&format!("{label}: {message}\n"))?;
            } else if self.color {
                self.write(&format!("\x1b[1m{label}\x1b[0m: {message}\n"))?;
            } else {
                self.write(&format!("{label}: {message}\n"))?;
            }
        }
        Ok(())
    }

    pub fn progress(&mut self, message: &str) -> io::Result<()> {
        if self.progress {
            self.write(&format!("{}\n", self.safe(message)))?;
        }
        Ok(())
    }

    /// Ask for a complete yes line. Only Ok(true) authorizes the operation.
    /// Input must correspond to the terminal status supplied at construction.
    pub fn confirm(&mut self, input: &mut impl io::Read, question: &str) -> io::Result<bool> {
        if !self.interactive {
            return Ok(false);
        }
        self.write(&format!("{} [yes/no] ", self.safe(question)))?;
        read_yes(&mut self.interactive, || {
            let mut byte = [0];
            Ok((input.read(&mut byte)? == 1).then_some(byte[0]))
        })
    }

    /// Only for bumpthis operations with existing typed pipe confirmation.
    /// Pass the exclusively held, unbuffered input before any other stdin reads.
    #[cfg(any(unix, windows))]
    pub fn confirm_bumpthis_pipe(&mut self, input: &mut impl PipeSource) -> io::Result<bool> {
        if !self.pipe {
            return Ok(false);
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        let accepted = read_yes(&mut self.pipe, || pipe_byte(input, deadline))?;
        Ok(accepted && Instant::now() < deadline)
    }

    fn write(&mut self, text: &str) -> io::Result<()> {
        self.stderr.write_all(text.as_bytes())?;
        self.stderr.flush()?;
        Ok(())
    }

    fn safe(&self, message: &str) -> String {
        if self.sensitive.is_empty() {
            return sanitize(message);
        }
        let mut text = String::new();
        let mut end = 0;
        // Cover overlapping values without exposing a suffix or scanning replacements.
        for (start, ch) in message.char_indices() {
            let previous = end;
            for secret in &self.sensitive {
                if message[start..].starts_with(secret) {
                    end = end.max(start + secret.len());
                }
            }
            if start >= end {
                text.push(ch);
            } else if start >= previous {
                text.push_str("[redacted]");
            }
        }
        sanitize(&text)
    }
}

fn read_yes(
    enabled: &mut bool,
    mut next: impl FnMut() -> io::Result<Option<u8>>,
) -> io::Result<bool> {
    // A partial, interrupted or overlong line must never feed a later prompt.
    *enabled = false;
    let mut answer = [0; 5];
    for index in 0..answer.len() {
        let Some(byte) = next()? else {
            return Ok(false);
        };
        answer[index] = byte;
        if byte == b'\n' {
            *enabled = true;
            return Ok(matches!(&answer[..=index], b"yes\n" | b"yes\r\n"));
        }
    }
    Ok(false)
}
