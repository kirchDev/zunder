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
    (API, "https://api.invalid"),
    (DOWNLOAD, "https://download.invalid"),
    (RELEASE, "https://release.invalid"),
];

fn fixture() -> Registry {
    let exit = |reader, command, status, meaning| Exit {
        reader,
        mode: "legacy",
        command,
        status: Fixed(status),
        meaning,
    };
    let url = Variable {
        name: API,
        readers: &[Binary, Installer],
        values: "release API base URL",
        unset: "GitHub API",
        empty: "GitHub API",
        exception: "Latest release lookup. The binary requires HTTPS.",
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
                empty: "GitHub releases",
                exception: "Binary only, unlike RELEASE_URL.",
                ..url
            },
            Variable {
                name: RELEASE,
                readers: &[Installer],
                values: "release base URL",
                unset: "GitHub releases",
                empty: "GitHub releases",
                exception: "Installer only, unlike DOWNLOAD_URL.",
                ..url
            },
            Variable {
                name: "NO_COLOR",
                readers: &[Binary],
                values: "presence disables color",
                unset: "no override",
                empty: "disables color",
                exception: "Even 0 disables color.",
                ..url
            },
            Variable {
                name: "FORCE_COLOR",
                readers: &[Binary],
                values: "presence enables color",
                unset: "stdout terminal detection",
                empty: "enables color",
                exception: "Even 0 enables color. NO_COLOR wins.",
                ..url
            },
        ],
        &[
            exit(Binary, "check", 0, "success"),
            exit(Binary, "check", 1, "finding or failure"),
            exit(Binary, "self-update", 0, "success"),
            exit(Binary, "self-update", 1, "failure"),
            exit(Installer, "install", 0, "success"),
            exit(Installer, "install", 1, "failure"),
        ],
        &[],
    )
    .unwrap()
}

const DEFAULT_API: &str = "https://api.github.com/repos/kirchDev/gitignore-sync";
const DEFAULT_ASSETS: &str = "https://github.com/kirchDev/gitignore-sync/releases/download";

fn status(output: &std::process::Output) -> u8 {
    output.status.code().unwrap().try_into().unwrap()
}

fn urls(command: &mut Command, operation: &'static str) -> Evidence {
    let mut evidence = Evidence::default();
    let output = command.env_clear().envs(INPUTS).output().unwrap();
    evidence.exit("legacy", operation, "success", status(&output));
    for value in String::from_utf8(output.stdout).unwrap().lines() {
        let (key, _) = INPUTS
            .iter()
            .find(|(_, url)| *url == value)
            .expect("unknown URL");
        evidence.reads.insert((*key).into());
    }
    evidence
}

fn defaults(command: &mut Command, operation: &'static str, evidence: &mut Evidence) {
    for values in [&[][..], &[(API, ""), (DOWNLOAD, ""), (RELEASE, "")]] {
        let output = command
            .env_clear()
            .envs(values.iter().copied())
            .output()
            .unwrap();
        assert_eq!(
            output.stdout,
            format!("{DEFAULT_API}\n{DEFAULT_ASSETS}\n").as_bytes()
        );
        evidence.exit("legacy", operation, "success", status(&output));
    }
}

fn binary_cases(dir: &Path, model: &Path, archive: Option<&Path>, cli: &mut Evidence) {
    let execute = |args: &[&str], vars: &[(&str, &str)]| {
        Command::new(archive.unwrap_or(model))
            .env_clear()
            .env("HOME", dir)
            .env("CI", "1")
            .envs(vars.iter().copied())
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
    };
    let refusal = execute(&["self-update", "--check"], &[(API, "http://api.invalid")]);
    assert!(
        String::from_utf8_lossy(&refusal.stderr).contains("http://api.invalid/releases/latest")
    );
    cli.exit("legacy", "self-update", "failure", status(&refusal));

    if archive.is_some() {
        // The network-isolated runner forces the default lookup to fail locally.
        for vars in [&[][..], &[(API, "")]] {
            let output = execute(&["self-update", "--check"], vars);
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains(&format!("{DEFAULT_API}/releases/latest"))
            );
            cli.exit("legacy", "self-update", "failure", status(&output));
        }
    }

    for (vars, colored) in [
        (&[][..], false),
        (&[("FORCE_COLOR", "")], true),
        (&[("FORCE_COLOR", "0")], true),
        (&[("FORCE_COLOR", "0"), ("NO_COLOR", "0")], false),
        (&[("FORCE_COLOR", "1"), ("NO_COLOR", "")], false),
    ] {
        let failure = execute(&["check"], vars);
        assert!(String::from_utf8_lossy(&failure.stderr).contains("no managed region"));
        assert_eq!(failure.stderr.contains(&0x1b), colored);
        cli.exit("legacy", "check", "finding or failure", status(&failure));
    }
    cli.reads.extend(["FORCE_COLOR".into(), "NO_COLOR".into()]);

    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/expected/cases.json")).unwrap();
    for (state, meaning) in [("before", "finding or failure"), ("after", "success")] {
        fs::write(
            dir.join(".gitignore"),
            cases["gitignore-sync sync"]["changes"][0][state]["content"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        let result = execute(&["check"], &[]);
        assert!(!String::from_utf8_lossy(&result.stderr).contains("no managed region"));
        cli.exit("legacy", "check", meaning, status(&result));
    }
}

const RUST: &str = include_str!("fixtures/gis.rs");
const SHELL: &str = include_str!("fixtures/gis-install.sh");

fn check(rust: &str, script: &str, archive: Option<&Path>) -> Result<(), String> {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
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
    let model = dir.join("gis");
    let mut binary = Command::new(&model);
    binary.current_dir(dir);
    let mut sh = Command::new("/bin/sh");
    sh.arg("install.sh").current_dir(dir);
    let mut cli = urls(&mut binary, "self-update");
    let mut installer = urls(&mut sh, "install");
    binary_cases(dir, &model, archive, &mut cli);
    let failed = Command::new("/bin/sh")
        .env_clear()
        .current_dir(dir)
        .args(["install.sh", "download-failed"])
        .output()
        .unwrap();
    installer.exit("legacy", "install", "failure", status(&failed));
    let registry = fixture();
    registry.check(Some(&cli), Some(&installer))?;

    defaults(&mut binary, "self-update", &mut cli);
    defaults(&mut sh, "install", &mut installer);
    registry.check(Some(&cli), Some(&installer))
}

#[test]
fn legacy_reader_and_status_drift() {
    check(RUST, SHELL, None).unwrap();
    let err = check(
        &RUST.replace(DOWNLOAD, RELEASE),
        &SHELL.replace(RELEASE, DOWNLOAD),
        None,
    )
    .unwrap_err();
    assert!(err.contains("Binary") && err.contains(RELEASE));
    let missing = SHELL
        .lines()
        .filter(|line| !line.starts_with("api="))
        .collect::<Vec<_>>()
        .join("\n");
    let err = check(RUST, &missing.replace(r#""${api%/}""#, ""), None).unwrap_err();
    assert!(err.contains("Installer") && err.contains(API));
    let err = check(RUST, &format!("{SHELL}\nexit 9\n"), None).unwrap_err();
    assert!(err.contains("Installer") && err.contains('9'));
}

#[test]
#[ignore = "requires network isolation and the pinned Linux x86_64 fixture cache"]
fn archived_gitignore_sync() {
    let cache =
        std::env::var_os("ZUNDER_FIXTURE_CACHE").expect("unverified: missing archive cache");
    let frozen = zunder_testing::Frozen::load("gitignore-sync", Path::new(&cache)).unwrap();
    let image = fs::read(frozen.binary()).unwrap();
    let present = |name: &str| {
        image
            .windows(name.len())
            .any(|bytes| bytes == name.as_bytes())
    };
    assert!(present(DOWNLOAD) && !present(RELEASE));
    check(RUST, SHELL, Some(frozen.binary())).unwrap();
}

#[test]
fn legacy_reference_includes_defaults_exceptions_and_failures() {
    let (page, exits) = fixture().references();
    for reader in ["Binary", "Installer"] {
        assert!(page.contains(&format!(
            "| GITIGNORE_SYNC_API_URL | {reader} | release API base URL | GitHub API | GitHub API |"
        )));
    }
    assert!(page.contains("| GITIGNORE_SYNC_RELEASE_URL | Installer | release base URL | GitHub releases | GitHub releases |"));
    assert!(page.contains("| GITIGNORE_SYNC_DOWNLOAD_URL | Binary | asset base URL | GitHub releases | GitHub releases |"));
    assert!(page.contains("| FORCE_COLOR | Binary | presence enables color | stdout terminal detection | enables color | no | Even 0 enables color. NO_COLOR wins. |"));
    assert!(page.contains("| NO_COLOR | Binary | presence disables color | no override | disables color | no | Even 0 disables color. |"));
    assert!(exits.contains("| Binary | legacy | check | 1 | finding or failure |"));
    assert!(exits.contains("| Binary | legacy | self-update | 1 | failure |"));
    assert!(exits.contains("| Installer | legacy | install | 1 | failure |"));
}
