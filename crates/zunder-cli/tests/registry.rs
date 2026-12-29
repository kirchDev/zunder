#![cfg(unix)]
use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::Path,
    process::Command,
};
use tempfile::tempdir;
use zunder_registry::{Evidence, Registry};

#[path = "fixtures/pack.rs"]
mod release_fixture;

fn status(output: &std::process::Output) -> u8 {
    u8::try_from(output.status.code().expect("process terminated by signal")).unwrap()
}

fn shim(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn developer_cli_passes_only_the_search_path_to_policy() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let project = dir.join("demo");
    let target = dir.join("target");
    assert!(
        Command::new(env!("CARGO"))
            .env("CARGO_TARGET_DIR", &target)
            .env("RUSTFLAGS", "--emit=mir")
            .args(["build", "--bin", "zunder", "--locked", "--offline"])
            .status()
            .unwrap()
            .success()
    );
    let search = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    let run = |cmd: &str| {
        Command::new(target.join("debug/zunder"))
            .env_clear()
            .current_dir(dir)
            .env("PATH", &search)
            .env("UNRELATED", "marker")
            .env("DEMO_COMPLETE", "invalid")
            .env("ZUNDER_COMPLETE", "invalid")
            .args([cmd])
            .arg(&project)
            .output()
            .unwrap()
    };
    let mut cli = binary_reads(&target, "zunder.mir");
    for command in ["status", "sync"] {
        cli.exit("standard", command, "error", status(&run(command)));
    }
    cli.exit("standard", "new", "success", status(&run("new")));
    cli.exit("standard", "new", "error", status(&run("new")));
    shim(
        dir,
        "node",
        r#"test -z "${UNRELATED-}" && printf '%s' "$PATH" > ../search"#,
    );
    for command in ["status", "sync"] {
        cli.exit("standard", command, "success", status(&run(command)));
    }
    assert_eq!(fs::read_to_string(dir.join("search")).unwrap(), search);
    fs::write(project.join("deny.toml"), "changed").unwrap();
    for command in ["status", "sync"] {
        let output = run(command);
        assert!(String::from_utf8_lossy(&output.stdout).contains("conflict deny.toml"));
        cli.exit("standard", command, "finding", status(&output));
    }
    let stage = tempdir().unwrap();
    release_fixture::project(stage.path(), "demo", b"offline release");
    for meaning in ["success", "error"] {
        let output = release_fixture::pack(stage.path())
            .env_clear()
            .env("PATH", &search)
            .output()
            .unwrap();
        cli.exit("standard", "pack", meaning, status(&output));
    }
    assert!(stage.path().join("out/inventory.json").is_file());
    Registry::developer()
        .unwrap()
        .check(Some(&cli), None)
        .unwrap();
}

// The generated script binds locals with simple assignments, case arms and
// for loops. Inspect each right-hand side before binding its destination.
fn shell_reads(script: &str) -> Evidence {
    fn identifier(text: &str) -> &str {
        if !text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            return "";
        }
        let end = text
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(text.len());
        &text[..end]
    }

    let mut evidence = Evidence::default();
    let mut locals = std::collections::BTreeSet::new();
    let mut literal = false;
    for line in shell_statements(script) {
        if !literal && line.starts_with('#') {
            continue;
        }
        let mut quoted = false;
        let mut chars = line.char_indices();
        while let Some((i, ch)) = chars.next() {
            if literal {
                literal = ch != '\'';
                continue;
            }
            match ch {
                '#' if !quoted && (i == 0 || line[..i].ends_with(char::is_whitespace)) => break,
                '\\' => {
                    chars.next();
                }
                '\'' if !quoted => literal = true,
                '"' => quoted = !quoted,
                '$' => {
                    let rest = chars.as_str();
                    let name = identifier(
                        rest.strip_prefix("{#")
                            .or_else(|| rest.strip_prefix('{'))
                            .unwrap_or(rest),
                    );
                    if !name.is_empty() && !locals.contains(name) {
                        evidence.reads.insert(name.into());
                    }
                }
                _ => {}
            }
        }
        if literal {
            continue;
        }
        if let Some(binding) = line.strip_prefix("for ") {
            locals.insert(identifier(binding));
        } else {
            let assignment = line
                .split_once(") ")
                .filter(|(pattern, _)| !pattern.contains(char::is_whitespace))
                .map_or(line, |(_, arm)| arm.trim_start());
            if let Some((name, _)) = assignment.split_once('=')
                && identifier(name) == name
            {
                locals.insert(name);
            }
        }
    }
    assert!(!literal, "installer: unterminated literal");
    evidence
}

// The generated installer calls its multiline functions as simple commands,
// in command substitutions or after a pipe. Their inputs are expanded on
// invocation, after locals such as the release tag have been initialized.
fn shell_statements(script: &str) -> Vec<&str> {
    let mut lines = script.lines().map(str::trim_start);
    let mut functions = std::collections::BTreeMap::new();
    let mut statements = Vec::new();
    while let Some(line) = lines.next() {
        if let Some(name) = line.strip_suffix("() {") {
            let body: Vec<_> = lines.by_ref().take_while(|line| *line != "}").collect();
            functions.insert(name, body);
            continue;
        }
        for (&name, body) in &functions {
            if line.split_whitespace().next() == Some(name)
                || line.contains(&format!("$({name} "))
                || line.contains(&format!("$({name})"))
                || line.contains(&format!("| {name})"))
            {
                statements.extend(body);
            }
        }
        statements.push(line);
    }
    statements
}

fn installer(script: &Path, shell: &str, expected: Option<u8>) -> Evidence {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let mut evidence = shell_reads(&fs::read_to_string(script).unwrap());
    // Route release requests to the signed local fixture and check the installed bytes.
    let bin = dir.join("bin");
    fs::create_dir(&bin).unwrap();
    let home = dir.join("false");
    fs::create_dir(&home).unwrap();
    let release = script.parent().unwrap().parent().unwrap();
    let invoke = |file: &Path, args: &[&str], destination: Option<&Path>| {
        let mut sh = Command::new(shell);
        sh.arg0("sh")
            .arg(file)
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("FIXTURES", release.join("assets"))
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        if let Some(value) = destination {
            sh.env("HOME", value);
        }
        sh.output().unwrap()
    };
    let control = dir.join("expansion.sh");
    fs::write(&control, "set -eu\nvalue=${1:?missing}\n").unwrap();
    let expansion = status(&invoke(&control, &[], None));
    assert_ne!(expansion, 0);
    if let Some(code) = expected {
        assert_eq!(expansion, code, "{shell} as sh");
    }
    let run = |args: &[&str], destination: Option<&Path>| invoke(script, args, destination);
    shim(&bin, "curl", "exit 99");
    shim(&bin, "uname", "echo unsupported");
    fs::copy(release.join("minisign"), bin.join("minisign")).unwrap();
    let mut invalid = |args: &[&str], message: &str| {
        let output = run(args, Some(&home));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{output:?}"
        );
        evidence.exit("standard", "install", "validation failed", status(&output));
    };
    invalid(&["0.1.0"], "Unsupported platform");
    shim(
        &bin,
        "uname",
        r#"case $1 in -s) echo Linux;; -m) echo x86_64;; esac"#,
    );
    invalid(&["bad"], "unlisted release");
    invalid(&["1/2"], "unlisted release");
    invalid(&["--bad"], "unknown option");
    invalid(&["--dir=", "0.1.0"], "missing directory");
    let mut missing = |args: &[&str], destination: Option<&Path>, message: &str| {
        let output = run(args, destination);
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
        evidence.shell_expansion(
            "standard",
            "install",
            "missing or empty HOME or option argument (Dash 2, Bash as sh 1)",
            status(&output),
            expansion,
        );
    };
    missing(&["--version"], Some(&home), "missing version");
    missing(&["--version", ""], Some(&home), "missing version");
    missing(&["--dir"], Some(&home), "missing directory");
    missing(&["--dir", ""], Some(&home), "missing directory");
    missing(&["0.1.0"], None, "HOME");
    missing(&["0.1.0"], Some(Path::new("")), "HOME");
    let exact = || run(&["0.1.0"], Some(&home));
    for code in [17, 23] {
        shim(&bin, "curl", &format!("exit {code}"));
        for output in [exact(), run(&[], Some(&home))] {
            evidence.forwarded(
                "standard",
                "install",
                "command failure",
                status(&output),
                code,
            );
        }
    }
    shim(
        &bin,
        "curl",
        r#"
while [ $# -gt 0 ]; do
    case "$1" in
        https://*) url=$1 ;;
        -o) shift; output=$1 ;;
    esac
    shift
done
if [ "$url" = https://api.github.com/repos/kirchDev/oak/releases/latest ]; then
    echo '{"tag_name":"v0.1.0"}'
else
    cp "$FIXTURES/$output" "$output"
fi"#,
    );
    for body in ["echo mismatch", r#"case $1 in -tzf) echo oak;; esac"#] {
        shim(&bin, "tar", body);
        let output = exact();
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("archive members")
                || String::from_utf8_lossy(&output.stderr).contains("expected one executable"),
            "{output:?}"
        );
        evidence.exit("standard", "install", "validation failed", status(&output));
    }
    fs::remove_file(bin.join("tar")).unwrap();
    shim(&bin, "awk", "echo mismatch");
    let checksum = exact();
    assert!(String::from_utf8_lossy(&checksum.stderr).contains("checksum"));
    evidence.exit(
        "standard",
        "install",
        "validation failed",
        status(&checksum),
    );
    fs::remove_file(bin.join("awk")).unwrap();
    for (args, dest) in [
        (&[][..], home.join(".local/bin")),
        (&["--dir", "nearby", "0.1.0"][..], dir.join("nearby")),
    ] {
        let output = run(args, Some(&home));
        assert!(output.status.success(), "{output:?}");
        evidence.exit("standard", "install", "installed or help", status(&output));
        assert_eq!(
            fs::read(dest.join("oak")).unwrap(),
            b"#!/bin/sh\necho 'oak 0.1.0'\n"
        );
        assert!(dest.join(".oak.receipt").is_file());
    }
    evidence.exit(
        "standard",
        "install",
        "installed or help",
        status(&run(&["--help"], Some(&home))),
    );
    evidence
}

// MIR includes unused library functions. Record calls from the binary and
// keep opt-in reads separate until the dispatch path has been identified.
#[derive(Default)]
struct Calls {
    direct: Evidence,
    colors: Vec<String>,
    completion: Vec<String>,
    shell_selectors: usize,
    seen: bool,
    runs: bool,
    palette: bool,
    completes: bool,
}

impl Calls {
    fn scan(&mut self, mir: &str, binary: bool, facade: bool) {
        self.seen |= binary;
        let mut early = false;
        let mut detect = false;
        for line in mir.lines() {
            if line.starts_with("fn ") {
                early = facade && line.starts_with("fn early(_1: &mut clap::Command,");
                detect = facade
                    && line.starts_with("fn globals::")
                    && line.contains("::detect(_1: &mut Terminal)");
            }
            if binary && line.contains(" -> [") && line.contains("App") {
                self.runs |= line.contains(">::run(") || line.contains(">::run_from");
                self.completes |= line.contains(">::completion(");
                self.palette |= line.contains(">::palette(");
            }
            assert!(
                !line.contains("vars() ->") && !line.contains("vars_os() ->"),
                "Binary: unbounded environment read"
            );
            if !line.contains("var_os::<") && !line.contains("var::<") {
                continue;
            }
            let key = line
                .split_once("(const \"")
                .and_then(|(_, s)| s.split_once("\")"))
                .map(|(key, _)| key.to_owned());
            match key {
                None if early => self.shell_selectors += 1,
                None => panic!("Binary: dynamic environment read needs a probe"),
                Some(name) if early => self.completion.push(name),
                Some(name) if detect => self.colors.push(name),
                Some(name) => {
                    self.direct.reads.insert(name);
                }
            }
        }
    }

    fn visit(&mut self, dir: &Path, binary: &str) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                self.visit(&path, binary);
                continue;
            }
            let name = path.file_name().unwrap().to_str().unwrap();
            if name.ends_with(".mir") && (name == binary || name.starts_with("zunder")) {
                self.scan(
                    &fs::read_to_string(&path).unwrap(),
                    name == binary,
                    name.starts_with("zunder-"),
                );
            }
        }
    }
}

fn binary_reads(root: &Path, binary: &str) -> Evidence {
    let mut calls = Calls::default();
    calls.visit(root, binary);
    assert!(calls.seen, "Binary: missing compiled read evidence");
    if !calls.colors.is_empty() {
        calls.colors.sort();
        assert_eq!(
            calls.colors,
            ["COLORTERM", "FORCE_COLOR", "NO_COLOR", "TERM"]
        );
        if calls.runs && calls.palette {
            calls.direct.reads.extend(calls.colors);
        }
    }
    if calls.shell_selectors != 0 || !calls.completion.is_empty() {
        assert_eq!(calls.shell_selectors, 1, "Binary: unprobed dynamic read");
        calls.completion.sort();
        assert_eq!(calls.completion, ["_CLAP_COMPLETE_INDEX", "_CLAP_IFS"]);
        if calls.runs && calls.completes {
            calls.direct.reads.extend(calls.completion);
            // The real selector is checked with a fresh process below.
            let name = binary.strip_suffix(".mir").unwrap();
            calls.direct.reads.insert(format!(
                "{}_COMPLETE",
                name.to_ascii_uppercase().replace('-', "_")
            ));
        }
    }
    calls.direct
}

fn check_completion(exe: &Path) {
    let run = |shell: &str, args: &[&str], vars: &[(&str, &str)]| {
        Command::new(exe)
            .env_clear()
            .env("OAK_COMPLETE", shell)
            .envs(vars.iter().copied())
            .args(args)
            .output()
            .unwrap()
    };
    for off in ["", "0"] {
        let output = run(off, &["inspect", "chosen"], &[]);
        assert_eq!(status(&output), 0);
        assert_eq!(output.stdout, b"chosen\n");
    }
    assert_eq!(status(&run("unknown", &["inspect", "chosen"], &[])), 2);
    for shell in ["fish", "powershell"] {
        let out = run(
            shell,
            &["--", "oak", "ins"],
            &[("_CLAP_COMPLETE_INDEX", "42"), ("_CLAP_IFS", "|")],
        );
        assert!(out.status.success());
        assert_eq!(out.stdout.trim_ascii_end(), b"inspect");
    }
    for shell in ["bash", "zsh"] {
        let args = ["--", "oak", "", "ins"];
        let last = run(shell, &args, &[]);
        assert!(last.status.success());
        assert_eq!(last.stdout.trim_ascii_end(), b"inspect");
        for value in ["", "invalid"] {
            let ignored = run(shell, &args, &[("_CLAP_COMPLETE_INDEX", value)]);
            assert!(ignored.status.success());
            assert_eq!(ignored.stdout, last.stdout);
        }
        let index = ("_CLAP_COMPLETE_INDEX", "1");
        let list = run(shell, &args, &[index]);
        let joined = run(shell, &args, &[index, ("_CLAP_IFS", "|")]);
        assert!(list.status.success() && joined.status.success());
        let text = std::str::from_utf8(&list.stdout).unwrap().trim_end();
        assert!(text.lines().any(|name| name == "mcp"));
        assert!(text.lines().any(|name| name == "inspect"));
        let empty = run(shell, &args, &[index, ("_CLAP_IFS", "")]);
        assert!(empty.status.success());
        assert_eq!(
            empty.stdout.trim_ascii_end(),
            text.replace('\n', "").as_bytes()
        );
        assert_eq!(
            joined.stdout.trim_ascii_end(),
            text.replace('\n', "|").as_bytes()
        );
        assert_eq!(
            status(&run(shell, &args, &[("_CLAP_COMPLETE_INDEX", "4")])),
            2
        );
    }
}

#[test]
fn generated_pair() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("oak");
    release_fixture::project(dir, "oak", b"#!/bin/sh\necho 'oak 0.1.0'\n");
    release_fixture::verifier(dir);
    let cargo: toml::Table =
        toml::from_str(&fs::read_to_string(path.join("Cargo.toml")).unwrap()).unwrap();
    let product = &cargo["package"]["metadata"]["zunder"];
    let registry = Registry::generated(
        product["bin"].as_str().unwrap(),
        product["env"].as_str().unwrap(),
    )
    .unwrap();
    let target = dir.join("target");
    assert!(
        Command::new(env!("CARGO"))
            .current_dir(&path)
            .env("CARGO_TARGET_DIR", &target)
            .env("RUSTFLAGS", "--emit=mir")
            .args(["build", "--offline"])
            .status()
            .unwrap()
            .success()
    );
    let mut binary = binary_reads(&target, "oak.mir");
    check_completion(&target.join("debug/oak"));
    let run = |args: &[&str]| {
        Command::new(target.join("debug/oak"))
            .env_clear()
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
    };
    let success = run(&["inspect", "value"]);
    assert_eq!(success.stdout, b"value\n");
    binary.exit("standard", "all", "success", status(&success));
    binary.exit("standard", "all", "error", status(&run(&["inspect"])));
    let script = path.join("install.sh");
    for (shell, expected) in [
        ("/bin/sh", None),
        ("/bin/dash", Some(2)),
        ("/bin/bash", Some(1)),
    ] {
        if expected.is_some() && !Path::new(shell).try_exists().unwrap() {
            continue;
        }
        let evidence = installer(&script, shell, expected);
        registry
            .check(Some(&binary), Some(&evidence))
            .unwrap_or_else(|error| panic!("{shell} as sh: {error}"));
    }

    let mut changed = fs::read_to_string(script).unwrap();
    let mut without_pwd = shell_reads(&changed);
    assert!(without_pwd.reads.remove("PWD"));
    let error = registry
        .check(Some(&binary), Some(&without_pwd))
        .unwrap_err();
    assert!(error.contains("Installer") && error.contains("PWD"));
    changed.push_str(
        r#"
echo "${https_proxy-}" > marker
"#,
    );
    let error = registry
        .check(Some(&binary), Some(&shell_reads(&changed)))
        .unwrap_err();
    assert!(error.contains("Installer") && error.contains("https_proxy"));
}

#[test]
fn extra_reads_are_visible_without_printing_values() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    // Check the pinned compiler's representation against an independent control.
    fs::write(
        dir.join("oak.rs"),
        r#"use std::env::var_os as read;
        fn main() { let _ = read("NEW_CONTROL"); }"#,
    )
    .unwrap();
    assert!(
        Command::new("rustc")
            .args(["--emit=mir", "oak.rs"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success()
    );
    let registry = Registry::generated("oak", "OAK").unwrap();
    let error = registry
        .check(Some(&binary_reads(dir, "oak.mir")), None)
        .unwrap_err();
    assert!(error.contains("Binary") && error.contains("NEW_CONTROL"));
    let shell = shell_reads(r#"echo "$HOME" "$PWD" "${UNDOCUMENTED:-}""#);
    let mut cli = Evidence::default();
    cli.reads
        .extend(["OAK_COMPLETE", "_CLAP_COMPLETE_INDEX", "_CLAP_IFS"].map(String::from));
    cli.exit("standard", "all", "success", 0);
    cli.exit("standard", "all", "error", 2);
    let error = registry.check(Some(&cli), Some(&shell)).unwrap_err();
    assert!(error.contains("Installer") && error.contains("UNDOCUMENTED"));
}

#[test]
fn shell_reads_distinguish_inputs_from_locals_and_literals() {
    let script = r#"
# echo "$HOME"
LOCAL=oak
value="${https_proxy-}"
echo "$LOCAL" "$value" '${LITERAL}' "\$ESCAPED" # $COMMENT
echo "${MixedCase:-$fallback}" "${#length}"
fetch() {
    echo "$tag" "$FROM_FUNCTION"
}
tag=v1
fetch a b
perl -e '
    my $IGNORED = 0;
' "$EXTERNAL"
"#;
    assert_eq!(
        shell_reads(script).reads,
        [
            "EXTERNAL",
            "FROM_FUNCTION",
            "MixedCase",
            "fallback",
            "https_proxy",
            "length"
        ]
        .map(String::from)
        .into()
    );
}
