use super::*;
use std::{env, fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn interrupted_activation() {
    if let Some(path) = env::var_os("INTERRUPT_PROJECT") {
        let result = execute(Operation::Sync { path: path.into() });
        if env::var("FAILURE").unwrap() == "handled" {
            assert_eq!(
                result.unwrap_err().to_string(),
                "injected replacement failure"
            );
            std::process::exit(76)
        }
        if env::var("FAILURE").unwrap() == "edit" {
            assert!(result.unwrap_err().to_string().contains("manual repair"));
            std::process::exit(78)
        }
        result.unwrap();
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("demo");
    execute(Operation::New {
        path: path.clone(),
        public_key: None,
    })
    .unwrap();
    let cargo = path.join("Cargo.toml");
    let public = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
        .unwrap()
        .pk
        .to_base64();
    let original = fs::read_to_string(&cargo).unwrap().replace(
        "[package.metadata.zunder]",
        &format!("[package.metadata.zunder]\npublic-key = \"{public}\""),
    );
    fs::write(&cargo, &original).unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o640)).unwrap();
    let state = path.join(".zunder/state.json");
    let previous = fs::read(&state).unwrap();
    for failure in ["handled", "edit", "crash", "after-state"] {
        let child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "recovery_tests::interrupted_activation"])
            .env("INTERRUPT_PROJECT", &path)
            .env("FAILURE", failure)
            .output()
            .unwrap();
        let install = path.join("install.sh");
        if failure == "edit" {
            assert_eq!(child.status.code(), Some(78));
            assert_eq!(fs::read_to_string(&install).unwrap(), "intervening edit");
            fs::remove_file(&install).unwrap();
            assert!(execute(Operation::Sync { path: path.clone() }).unwrap());
        } else if failure != "handled" {
            assert_eq!(child.status.code(), Some(77));
            assert!(install.exists());
            assert_eq!(fs::read(&state).unwrap() == previous, failure == "crash");
            let staged = fs::read(&install).unwrap();
            assert!(execute(Operation::Status { path: path.clone() }).unwrap());
            assert_eq!(fs::read(&install).unwrap(), staged);
            let staged_cargo = fs::read(&cargo).unwrap();
            fs::write(&install, "local edit").unwrap();
            assert!(
                execute(Operation::Sync { path: path.clone() })
                    .unwrap_err()
                    .to_string()
                    .contains("manual repair")
            );
            assert_eq!(fs::read(&cargo).unwrap(), staged_cargo);
            assert_eq!(fs::read_to_string(&install).unwrap(), "local edit");
            fs::write(&install, staged).unwrap();
            assert!(execute(Operation::Sync { path: path.clone() }).unwrap());
        } else {
            assert_eq!(child.status.code(), Some(76));
        }
        assert_eq!(fs::read_to_string(&cargo).unwrap(), original);
        assert_eq!(
            fs::metadata(&cargo).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(!install.exists());
        assert!(!path.join("release.pub").exists());
        assert_eq!(fs::read(&state).unwrap(), previous);
    }
    for _ in 0..2 {
        assert!(!execute(Operation::Sync { path: path.clone() }).unwrap());
    }
    assert!(path.join("release.pub").exists());
}

pub fn before_replace(path: &str) -> std::io::Result<()> {
    if env::var_os("INTERRUPT_PROJECT").is_some() {
        match (env::var("FAILURE").unwrap().as_str(), path) {
            ("after-state", "commit") | ("crash", ".zunder/state.json") => std::process::exit(77),
            ("edit", "install.sh") => fs::write(
                PathBuf::from(env::var_os("INTERRUPT_PROJECT").unwrap()).join(path),
                "intervening edit",
            )?,
            ("handled", "release.pub") => {
                return Err(io::Error::other("injected replacement failure"));
            }
            _ => {}
        }
    }
    Ok(())
}

#[test]
fn failed_creation_never_publishes_a_project() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("demo");
    let result = destination::create(&path, "demo", |stage| {
        fs::write(stage.join("Cargo.toml"), "partial")?;
        for operation in [
            Operation::New {
                path: path.clone(),
                public_key: None,
            },
            Operation::Sync { path: path.clone() },
            Operation::Status { path: path.clone() },
        ] {
            assert!(execute(operation).unwrap_err().to_string().contains("busy"));
        }
        Err(io::Error::other("staging failed"))
    });
    assert_eq!(result.unwrap_err().to_string(), "staging failed");
    assert!(!path.exists());
    execute(Operation::New {
        path,
        public_key: None,
    })
    .unwrap();
}
