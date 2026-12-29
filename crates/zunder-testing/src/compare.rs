use crate::{FileState, Shim, Tree, process::Session, tree};
use std::{
    collections::BTreeMap,
    fmt, fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Input,
    Integrity,
    Protocol(&'static str),
    Spawn,
    Timeout,
    Interrupted,
    Capture,
    Drift(Vec<Field>),
}
impl From<io::Error> for Fault {
    fn from(_: io::Error) -> Self {
        Self::Capture
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Field {
    Stdout,
    Stderr,
    Status,
    Content,
    Mode,
    Created,
    Deleted,
    Calls,
}

pub struct Failure {
    tool: String,
    name: String,
    side: &'static str,
    pub fault: Fault,
}
impl fmt::Debug for Failure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{} {} {}: ", self.tool, self.name, self.side)?;
        match &self.fault {
            Fault::Drift(fields) => fields.fmt(out),
            fault => fault.fmt(out),
        }
    }
}

/// Expected streams and exit status, plus changed files relative to the starting tree.
/// A missing value at a recorded path means deletion.
#[derive(Default)]
pub struct Observation {
    pub changes: BTreeMap<PathBuf, Option<FileState>>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: i32,
}
struct Capture {
    output: Observation,
    files: Tree,
    calls_match: bool,
}

impl Observation {
    fn check(
        &self,
        initial: &Tree,
        capture: Capture,
        approved: Option<&[u8]>,
    ) -> Result<(), Fault> {
        let mut fields = Vec::new();
        let actual = capture.output;
        if self.stdout != actual.stdout {
            fields.push(Field::Stdout);
        }
        if self.stderr != actual.stderr {
            fields.push(Field::Stderr);
        }
        if self.status != actual.status {
            fields.push(Field::Status);
        }
        let mut expected = initial.clone();
        for (path, state) in &self.changes {
            if let Some(state) = state {
                expected.insert(path.clone(), state.clone());
            } else {
                expected.remove(path);
            }
        }
        tree::differences(&expected, &capture.files, &mut fields);
        if !capture.calls_match {
            fields.push(Field::Calls);
        }
        let matches = match approved {
            Some(bytes) => fields == [Field::Stdout] && actual.stdout == bytes,
            None => fields.is_empty(),
        };
        if matches {
            return Ok(());
        }
        if fields.is_empty() {
            fields.push(Field::Stdout)
        }
        Err(Fault::Drift(fields))
    }
}

/// Reviewed bytes for one migration stage. Never derive them from a candidate run.
pub struct StdoutChange<'a> {
    pub tool: &'a str,
    pub case: &'a str,
    pub stage: &'a str,
    pub before: &'a [u8],
    pub after: &'a [u8],
}

/// Use non-sensitive tool and case identifiers. Only these and field names enter diagnostics.
pub struct Case {
    tool: String,
    name: String,
    expected: Observation,
    pub(crate) git: bool,
    pub shims: BTreeMap<String, Shim>,
    pub files: Tree,
    /// HOME, TMPDIR and PATH are managed by the harness. XDG_CACHE_HOME
    /// overrides are rejected so both runs use a fresh cache under HOME.
    pub env: BTreeMap<String, String>,
    pub args: Vec<String>,
    pub stdin: Vec<u8>,
    pub timeout: Duration,
}
impl Case {
    pub fn new(tool: &str, name: &str, expected: Observation) -> Self {
        Self {
            tool: tool.into(),
            name: name.into(),
            expected,
            git: false,
            shims: BTreeMap::new(),
            files: Tree::new(),
            env: BTreeMap::new(),
            args: vec![],
            stdin: vec![],
            timeout: Duration::from_secs(10),
        }
    }
    fn failure(&self, side: &'static str, fault: Fault) -> Failure {
        Failure {
            tool: self.tool.clone(),
            name: self.name.clone(),
            side,
            fault,
        }
    }

    /// One maintainer-reviewed read-only entry. Both the binary and the entire
    /// argument vector come from the test, never from Markdown. Repeated mentions
    /// of the same invocation authorize only one run.
    pub fn run_read_only(
        &self,
        binary: &Path,
        examples: &[zunder_reference::Example],
    ) -> Result<bool, Failure> {
        if !examples.iter().any(|e| e.matches(&self.tool, &self.args)) {
            return Ok(false);
        }
        if !self.stdin.is_empty() || !self.expected.changes.is_empty() || self.timeout.is_zero() {
            return Err(self.failure("example", Fault::Input));
        }
        let dir = self.fixture_dir()?;
        self.observe(&dir.path().join("case"), binary, false)
            .and_then(|capture| self.expected.check(&self.files, capture, None))
            .map_err(|e| self.failure("example", e))?;
        Ok(true)
    }

    /// Validate the reference against the independent expectation before starting the candidate.
    pub fn compare(&self, reference: &Path, candidate: &Path) -> Result<(), Failure> {
        self.run(reference, candidate, None, false)
    }

    /// Require exactly the reviewed stdout difference for this stage.
    pub fn transition(
        &self,
        reference: &Path,
        candidate: &Path,
        stage: &str,
        change: &StdoutChange<'_>,
    ) -> Result<(), Failure> {
        if self.tool != change.tool
            || self.name != change.case
            || stage != change.stage
            || self.expected.stdout != change.before
            || change.before == change.after
        {
            return Err(self.failure("transition", Fault::Input));
        }
        self.run(reference, candidate, Some(change.after), false)
    }
    /// Run the old invocation unchanged and pin the candidate's legacy JSON selector.
    pub fn legacy(&self, reference: &Path, candidate: &Path) -> Result<(), Failure> {
        self.run(reference, candidate, None, true)
    }
    fn run(
        &self,
        reference: &Path,
        candidate: &Path,
        approved: Option<&[u8]>,
        legacy: bool,
    ) -> Result<(), Failure> {
        if self
            .expected
            .changes
            .iter()
            .any(|(path, after)| self.files.get(path) == after.as_ref())
        {
            return Err(self.failure("setup", Fault::Input));
        }
        let dir = self.fixture_dir()?;
        for (side, path, change, select) in [
            ("reference", reference, None, false),
            ("candidate", candidate, approved, legacy),
        ] {
            let root = dir.path().join("case");
            self.observe(&root, path, select)
                .and_then(|o| self.expected.check(&self.files, o, change))
                .map_err(|e| self.failure(side, e))?;
            fs::remove_dir_all(&root).map_err(|e| self.failure(side, e.into()))?;
        }
        Ok(())
    }
    fn fixture_dir(&self) -> Result<tempfile::TempDir, Failure> {
        if self.env.contains_key("XDG_CACHE_HOME") {
            return Err(self.failure("setup", Fault::Input));
        }
        tempfile::tempdir().map_err(|e| self.failure("setup", e.into()))
    }

    fn observe(&self, dir: &Path, path: &Path, legacy: bool) -> Result<Capture, Fault> {
        fs::create_dir(dir)?;
        let repo = dir.join("repo");
        let home = dir.join("home");
        fs::create_dir(&home)?;
        tree::restore(&repo, &self.files)?;
        let mut cmd = Command::new(path.canonicalize().map_err(|_| Fault::Spawn)?);
        cmd.env_clear()
            .envs(&self.env)
            .env("HOME", &home)
            .env("TMPDIR", dir)
            .env("PATH", "/usr/bin:/bin")
            .current_dir(&repo)
            .args(&self.args);
        if self.git {
            crate::frozen::init_git(&cmd, self)?;
        }
        if !self.shims.is_empty() {
            let bin = dir.join("bin");
            fs::create_dir(&bin)?;
            for (name, shim) in &self.shims {
                shim.install(dir, name)?;
            }
            cmd.env(
                "PATH",
                std::env::join_paths([bin, "/usr/bin".into(), "/bin".into()])
                    .map_err(|_| Fault::Input)?,
            );
        }
        if legacy {
            cmd.args(["--output-schema", "legacy"]);
        }
        let mut session = Session::spawn(&mut cmd, self.timeout)?;
        session.send(&self.stdin)?;
        let mut output = session.finish()?;
        if self.tool == "gitignore-sync" {
            let path = repo.join(".gitignore");
            for stream in [&mut output.stdout, &mut output.stderr] {
                if let Ok(text) = std::str::from_utf8(stream) {
                    *stream = text
                        .replace(path.to_str().ok_or(Fault::Input)?, "<repo>/.gitignore")
                        .into_bytes();
                }
            }
        }
        let files = tree::snapshot(&repo)?;
        let mut calls_match = true;
        for (name, shim) in &self.shims {
            calls_match &= shim.matches(dir, name)?;
        }
        Ok(Capture {
            output,
            files,
            calls_match,
        })
    }
}
