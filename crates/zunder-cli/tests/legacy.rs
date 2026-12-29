#![cfg(unix)]
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
use zunder_registry::{
    Evidence, Exit,
    Reader::{Binary, Installer},
    Registry,
    Status::Fixed,
    Variable,
};

const API: &str = "GITIGNORE_SYNC_API_URL";
const DOWNLOAD: &str = "GITIGNORE_SYNC_DOWNLOAD_URL";
const RELEASE: &str = "GITIGNORE_SYNC_RELEASE_URL";
const INPUTS: [(&str, &str); 3] = [
    (API, "http://api.invalid"),
    (DOWNLOAD, "http://download.invalid"),
    (RELEASE, "http://release.invalid"),
];

const CHECK: Exit = Exit {
    reader: Binary,
    mode: "legacy",
    command: "check",
    status: Fixed(1),
    meaning: "finding or failure",
};

fn fixture() -> Registry {
    let url = Variable {
        name: API,
        readers: &[Binary, Installer],
        values: "release API base URL",
        unset: "GitHub API",
        empty: "empty base in this fixture",
        exception: "Shared by both readers.",
        sensitive: false,
        internal: false,
    };
    Registry::resolve(
        "gitignore-sync",
        "GITIGNORE_SYNC",
        &[
            url,
            Variable {
                name: DOWNLOAD,
                readers: &[Binary],
                values: "asset base URL",
                unset: "GitHub releases",
                exception: "Binary only, unlike RELEASE_URL.",
                ..url
            },
            Variable {
                name: RELEASE,
                readers: &[Installer],
                values: "release base URL",
                unset: "GitHub releases",
                exception: "Installer only, unlike DOWNLOAD_URL.",
                ..url
            },
        ],
        &[
            Exit {
                reader: Installer,
                command: "install",
                status: Fixed(0),
                meaning: "success",
                ..CHECK
            },
            Exit {
                command: "self-update",
                status: Fixed(0),
                meaning: "success",
                ..CHECK
            },
        ],
        &[],
    )
    .unwrap()
}

fn run(dir: &Path, mut command: Command) -> (Evidence, u8) {
    let output = command
        .env_clear()
        .envs(INPUTS)
        .current_dir(dir)
        .output()
        .unwrap();
    let mut evidence = Evidence::default();
    for value in String::from_utf8(output.stdout).unwrap().lines() {
        let (key, _) = INPUTS
            .iter()
            .find(|(_, url)| *url == value)
            .expect("unknown URL");
        evidence.reads.insert((*key).into());
    }
    (evidence, output.status.code().unwrap().try_into().unwrap())
}

#[test]
fn legacy_reader_and_status_drift() {
    let registry = fixture();
    let (page, _) = registry.references();
    assert!(page.contains("| GITIGNORE_SYNC_RELEASE_URL | Installer |"));
    assert!(page.contains("| GITIGNORE_SYNC_DOWNLOAD_URL | Binary |"));
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let binary = include_str!("fixtures/gis.rs");
    let shell = include_str!("fixtures/gis-install.sh");
    let check = |rust: &str, script: &str| {
        fs::write(dir.join("gis.rs"), rust).unwrap();
        fs::write(dir.join("install.sh"), script).unwrap();
        assert!(
            Command::new("rustc")
                .args(["gis.rs", "-o", "gis"])
                .current_dir(dir)
                .status()
                .unwrap()
                .success()
        );
        let (mut cli, status) = run(dir, Command::new(dir.join("gis")));
        cli.exit("legacy", "self-update", "success", status);
        let mut sh = Command::new("/bin/sh");
        sh.arg("install.sh");
        let (mut installer, status) = run(dir, sh);
        installer.exit("legacy", "install", "success", status);
        registry.check(Some(&cli), Some(&installer))
    };
    check(binary, shell).unwrap();
    let err = check(
        &binary.replace(DOWNLOAD, RELEASE),
        &shell.replace(RELEASE, DOWNLOAD),
    )
    .unwrap_err();
    assert!(err.contains("Binary") && err.contains(RELEASE));
    let err = check(binary, &shell.replace("\"$GITIGNORE_SYNC_API_URL\"", "")).unwrap_err();
    assert!(err.contains("Installer") && err.contains(API));
    let err = check(binary, &format!("{shell}\nexit 9\n")).unwrap_err();
    assert!(err.contains("Installer") && err.contains('9'));
}

#[test]
#[ignore = "requires the pinned Linux x86_64 fixture cache"]
fn archived_gitignore_sync() {
    let cache =
        std::env::var_os("ZUNDER_FIXTURE_CACHE").expect("unverified: missing archive cache");
    let frozen = zunder_testing::Frozen::load("gitignore-sync", Path::new(&cache)).unwrap();
    let root = tempdir().unwrap();
    let dir = root.path();
    let execute = |args: &[&str]| {
        Command::new(frozen.binary())
            .env_clear()
            .envs(INPUTS)
            .env("HOME", dir)
            .env("CI", "1")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
    };
    // Plain HTTP is refused before a request. The error identifies the selected API base.
    let refusal = execute(&["self-update", "--check"]);
    assert_eq!(refusal.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&refusal.stderr).contains("http://api.invalid/releases/latest")
    );
    let image = fs::read(frozen.binary()).unwrap();
    let present = |name: &str| {
        image
            .windows(name.len())
            .any(|bytes| bytes == name.as_bytes())
    };
    assert!(present(DOWNLOAD) && !present(RELEASE));
    let failure = execute(&["check"]);
    assert!(String::from_utf8_lossy(&failure.stderr).contains("no managed region"));
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/expected/cases.json")).unwrap();
    fs::write(
        dir.join(".gitignore"),
        cases["gitignore-sync sync"]["changes"][0]["before"]["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let finding = execute(&["check"]);
    assert_ne!(failure.stderr, finding.stderr);
    let registry =
        Registry::resolve("gitignore-sync", "GITIGNORE_SYNC", &[], &[CHECK], &[]).unwrap();
    assert!(
        registry
            .references()
            .1
            .contains("| Binary | legacy | check | 1 | finding or failure |")
    );
    for result in [failure, finding] {
        let mut cli = Evidence::default();
        cli.exit(
            "legacy",
            "check",
            "finding or failure",
            result.status.code().unwrap().try_into().unwrap(),
        );
        registry.check(Some(&cli), None).unwrap();
    }
}
