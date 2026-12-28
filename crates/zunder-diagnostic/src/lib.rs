//! Structured failures for CLI tools, independent of process exit status and output format.

#![forbid(unsafe_code)]

use std::fmt;

/// The subject of a failure, when known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    File(String),
    Tag(String),
    Commit(String),
    Command(String),
    Repository(String),
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(file) => write!(f, "file: {file}"),
            Self::Tag(tag) => write!(f, "tag: {tag}"),
            Self::Commit(commit) => write!(f, "commit: {commit}"),
            Self::Command(command) => write!(f, "command: {command}"),
            Self::Repository(repo) => write!(f, "repository: {repo}"),
        }
    }
}

/// Callers can branch on the stable code even when the human-readable text changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub message: String,
    pub suggestion: String,
    pub location: Option<Location>,
}

impl Diagnostic {
    pub fn new(
        code: &'static str,
        message: impl Into<String>,
        suggestion: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            suggestion: suggestion.into(),
            location: None,
        }
    }

    #[must_use]
    pub fn at(mut self, location: Location) -> Self {
        self.location = Some(location);
        self
    }

    /// Ask the caller's tool registry for the exact code. The returned link
    /// borrows from the registry and stays separate from the error text.
    pub fn doc_link<'a>(&self, lookup: impl FnOnce(&str) -> Option<&'a str>) -> Option<&'a str> {
        lookup(self.code)
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "error[{}]: {}", self.code, self.message)?;
        if let Some(location) = &self.location {
            writeln!(f, "{location}")?;
        }
        write!(f, "help: {}", self.suggestion)
    }
}

impl std::error::Error for Diagnostic {}
