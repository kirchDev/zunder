#![cfg(feature = "completion")]

use std::fs;
use zunder::shell::{Integration, Shell};

#[test]
fn explicit_shell_and_distinct_wrappers() {
    for name in ["bash", "zsh", "fish", "powershell"] {
        let shell = Shell::detect(Some(name)).unwrap();
        assert_eq!(shell.name(), name);
        let mut bytes = vec![];
        shell
            .register("DEMO_COMPLETE", "demo", "jump", &mut bytes)
            .unwrap();
        let registration = String::from_utf8(bytes).unwrap();
        assert!(registration.contains("jump") && registration.contains("demo"));
        assert!(
            shell
                .register("DEMO_COMPLETE", "demo", "a; b", &mut vec![])
                .is_err()
        );
        assert!(
            shell
                .register("BAD-NAME", "demo", "a", &mut vec![])
                .is_err()
        );
    }
    assert!(Shell::detect(Some("unknown")).is_err());
}

#[test]
fn replace_only_our_block_and_preserve_encoding() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("my profile.ps1");
    let encode = |s: &str| {
        let mut bytes = vec![0xfe, 0xff];
        bytes.extend(s.encode_utf16().flat_map(u16::to_be_bytes));
        bytes
    };
    let other = "# >>> another shell >>>\r\n# λ\r\n# <<< another shell <<<\r\n";
    let old = "# >>> demo shell-init >>>\r\nold\r\n# <<< demo shell-init <<<\r\n";
    fs::write(&file, encode(&format!("{other}{old}# tail"))).unwrap();
    let install = || {
        Shell::Powershell.install(
            &file,
            "demo",
            Integration::Shell,
            &[&["init", "--alias", "go"]],
        )
    };
    let expected = encode(&format!(
        "{other}# >>> demo shell >>>\r\ndemo init --alias go | Out-String | Invoke-Expression\r\n# <<< demo shell <<<\r\n# tail"
    ));
    for _ in 0..2 {
        install().unwrap();
        assert_eq!(fs::read(&file).unwrap(), expected);
    }
}

#[test]
fn invalid_inputs_and_incomplete_blocks_do_not_consume_user_content() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".bashrc");
    let install =
        |arg: &str| Shell::Bash.install(&file, "demo", Integration::Shell, &[&["init", arg]]);
    assert!(install("$(uname)").is_err());
    assert!(!file.exists());
    for bytes in [
        &b"# <<< demo shell <<<\n"[..],
        b"# >>> demo shell >>>\n# still mine",
        b"# >>> demo shell >>>\n# >>> another shell >>>\n# <<< demo shell <<<\n",
        b"# \xff",
    ] {
        fs::write(&file, bytes).unwrap();
        assert!(install("bash").is_err());
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
}

#[cfg(unix)]
#[test]
fn preserve_dotfile_symlink_and_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let rc = dir.path().join(".zshrc");
    let store = dir.path().join("settings");
    fs::write(&store, "unalias old").unwrap();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o640)).unwrap();
    symlink(&store, &rc).unwrap();
    Shell::Zsh
        .install(
            &rc,
            "demo",
            Integration::Completion,
            &[&["completion", "zsh"]],
        )
        .unwrap();
    assert!(rc.is_symlink());
    assert!(
        fs::read_to_string(&store)
            .unwrap()
            .starts_with("unalias old\n\n# >>> demo completion >>>")
    );
    assert_eq!(
        fs::metadata(store).unwrap().permissions().mode() & 0o777,
        0o640
    );
}
