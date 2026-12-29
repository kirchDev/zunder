#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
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
    let run = |cmd: &str| {
        Command::new(target.join("debug/zunder"))
            .env_clear()
            .current_dir(dir)
            .env(
                "PATH",
                format!("{}:{}", dir.display(), std::env::var("PATH").unwrap()),
            )
            .env("UNRELATED", "marker")
            .args([cmd])
            .arg(&project)
            .output()
            .unwrap()
    };
    let mut cli = binary_reads(&target, "zunder.mir");
    cli.exit("standard", "all", "error", status(&run("status")));
    cli.exit("standard", "all", "success", status(&run("new")));
    shim(
        dir,
        "node",
        r#"test -z "${UNRELATED-}" && printf '%s' "$PATH" > ../search"#,
    );
    let output = run("status");
    assert!(output.status.success());
    assert!(
        fs::read_to_string(dir.join("search"))
            .unwrap()
            .starts_with(dir.to_str().unwrap())
    );
    fs::write(project.join("deny.toml"), "changed").unwrap();
    cli.exit("standard", "all", "finding", status(&run("status")));
    Registry::developer()
        .unwrap()
        .check(Some(&cli), None)
        .unwrap();
}

// The template uses lowercase locals and positional arguments. Uppercase
// expansions are runtime inputs, including optional reads such as ${NAME:-}.
fn shell_reads(script: &str) -> Evidence {
    let mut evidence = Evidence::default();
    for word in script.split('$').skip(1) {
        let name = word
            .trim_start_matches('{')
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap();
        if name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_') {
            evidence.reads.insert(name.into());
        }
    }
    evidence
}

fn installer(dir: &Path, script: &Path) -> Evidence {
    let mut evidence = shell_reads(&fs::read_to_string(script).unwrap());
    // Local command doubles leave a marker in place of a downloaded executable.
    let bin = dir.join("bin");
    fs::create_dir(&bin).unwrap();
    shim(
        &bin,
        "uname",
        r#"case $1 in -s) echo Linux;; -m) echo x86_64;; esac"#,
    );
    let home = dir.join("false");
    for empty in [true, false] {
        let mut sh = Command::new("/bin/sh");
        sh.arg(script)
            .arg("1.0")
            .current_dir(dir)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        if empty {
            sh.env("HOME", "");
        }
        let output = sh.output().unwrap();
        assert!(
            !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("HOME")
        );
    }
    let run = |arg: &str| {
        let output = Command::new("/bin/sh")
            .arg(script)
            .arg(arg)
            .current_dir(dir)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()
            .unwrap();
        status(&output)
    };
    evidence.exit(
        "standard",
        "install",
        "invalid version or unsupported platform",
        run("bad"),
    );
    for code in [17, 23] {
        shim(&bin, "curl", &format!("exit {code}"));
        evidence.forwarded("standard", "install", "command failure", run("1.0"), code);
    }
    shim(&bin, "curl", ":");
    shim(&bin, "shasum", "echo 123");
    shim(&bin, "minisign", "echo invalid");
    evidence.exit("standard", "install", "validation failed", run("1.0"));
    shim(
        &bin,
        "minisign",
        r#"echo "oak tag=v1.0 file=$6 sha256=123""#,
    );
    shim(&bin, "awk", "echo 123");
    shim(
        &bin,
        "tar",
        r#"case $1 in -tzf) echo oak;; -xOzf) echo installed;; esac"#,
    );
    evidence.exit("standard", "install", "installed", run("1.0"));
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
    let shell = installer(dir, &path.join("install.sh"));
    registry.check(Some(&binary), Some(&shell)).unwrap();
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
