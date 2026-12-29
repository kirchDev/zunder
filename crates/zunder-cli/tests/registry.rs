#![cfg(unix)]
use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::Path,
    process::Command,
};
use tempfile::tempdir;
use zunder_registry::{Evidence, Registry};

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
    for line in script.lines().map(str::trim_start) {
        if line.starts_with('#') {
            continue;
        }
        let mut quoted = false;
        let mut chars = line.char_indices();
        while let Some((i, ch)) = chars.next() {
            match ch {
                '#' if !quoted && (i == 0 || line[..i].ends_with(char::is_whitespace)) => break,
                '\\' => {
                    chars.next();
                }
                '\'' if !quoted => {
                    chars
                        .find(|(_, c)| *c == '\'')
                        .expect("installer: unterminated literal");
                }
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
    evidence
}

fn installer(script: &Path, shell: &str, expected: Option<u8>) -> Evidence {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let mut evidence = shell_reads(&fs::read_to_string(script).unwrap());
    // Local command doubles leave a marker in place of a downloaded executable.
    let bin = dir.join("bin");
    fs::create_dir(&bin).unwrap();
    let home = dir.join("false");
    let invoke = |file: &Path, args: &[&str], destination: Option<&Path>| {
        let mut sh = Command::new(shell);
        sh.arg0("sh")
            .arg(file)
            .args(args)
            .current_dir(dir)
            .env_clear()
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
    let mut invalid = |version: &str, message: &str| {
        let output = run(&[version], Some(&home));
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
        evidence.exit(
            "standard",
            "install",
            "invalid version or unsupported platform",
            status(&output),
        );
    };
    shim(&bin, "curl", "exit 99");
    shim(&bin, "uname", "echo unsupported");
    invalid("1.0", "Unsupported platform");
    shim(
        &bin,
        "uname",
        r#"case $1 in -s) echo Linux;; -m) echo x86_64;; esac"#,
    );
    invalid("bad", "");
    invalid("1/2", "");
    let mut missing = |args: &[&str], destination: Option<&Path>, message: &str| {
        let output = run(args, destination);
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
        evidence.shell_expansion(
            "standard",
            "install",
            "missing or empty version or HOME (Dash 2, Bash as sh 1)",
            status(&output),
            expansion,
        );
    };
    missing(&[], Some(&home), "supply an exact release version");
    missing(&[""], Some(&home), "supply an exact release version");
    missing(&["1.0"], None, "HOME");
    missing(&["1.0"], Some(Path::new("")), "HOME");
    let install = || status(&run(&["1.0"], Some(&home)));
    for code in [17, 23] {
        shim(&bin, "curl", &format!("exit {code}"));
        evidence.forwarded("standard", "install", "command failure", install(), code);
    }
    shim(&bin, "curl", ":");
    shim(&bin, "shasum", "echo 123");
    shim(&bin, "minisign", "echo invalid");
    evidence.exit("standard", "install", "validation failed", install());
    shim(
        &bin,
        "minisign",
        r#"echo "oak tag=v1.0 file=$6 sha256=123""#,
    );
    shim(&bin, "awk", "echo mismatch");
    evidence.exit("standard", "install", "validation failed", install());
    shim(&bin, "awk", "echo 123");
    for body in ["echo wrong-name", r#"case $1 in -tzf) echo oak;; esac"#] {
        shim(&bin, "tar", body);
        evidence.exit("standard", "install", "validation failed", install());
    }
    shim(
        &bin,
        "tar",
        r#"case $1 in -tzf) echo oak;; -xOzf) echo installed;; esac"#,
    );
    evidence.exit("standard", "install", "installed", install());
    assert_eq!(
        fs::read(home.join(".local/bin/oak")).unwrap(),
        b"installed\n"
    );
    evidence
}

// Inspect compiled calls, so renamed imports are included but build scripts,
// cfg(test) inputs and compile-time env! expansions are not.
fn binary_reads(root: &Path, binary: &str) -> Evidence {
    fn visit(dir: &Path, binary: &str, evidence: &mut Evidence, seen: &mut bool) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(&path, binary, evidence, seen);
                continue;
            }
            let name = path.file_name().unwrap().to_str().unwrap();
            if !name.ends_with(".mir") || !(name == binary || name.starts_with("zunder")) {
                continue;
            }
            *seen |= name == binary;
            for line in fs::read_to_string(path).unwrap().lines() {
                if line.contains("var_os::<") || line.contains("var::<") {
                    let key = line
                        .split_once("(const \"")
                        .and_then(|(_, s)| s.split_once("\")"))
                        .expect("Binary: dynamic environment read needs a probe")
                        .0;
                    evidence.reads.insert(key.to_owned());
                }
                assert!(
                    !line.contains("vars() ->") && !line.contains("vars_os() ->"),
                    "Binary: unbounded environment read"
                );
            }
        }
    }
    let mut evidence = Evidence::default();
    let mut seen = false;
    visit(root, binary, &mut evidence, &mut seen);
    assert!(seen, "Binary: missing compiled read evidence");
    evidence
}

#[test]
fn generated_pair() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("oak");
    let key = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
        .unwrap()
        .pk
        .to_base64();
    assert!(
        Command::new(env!("CARGO_BIN_EXE_zunder"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .current_dir(dir)
            .args(["new", "--public-key", &key])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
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
    let shell = shell_reads("echo \"${HOME}\" \"${UNDOCUMENTED:-}\"");
    let mut cli = Evidence::default();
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
"#;
    assert_eq!(
        shell_reads(script).reads,
        ["MixedCase", "fallback", "https_proxy", "length"]
            .map(String::from)
            .into()
    );
}
