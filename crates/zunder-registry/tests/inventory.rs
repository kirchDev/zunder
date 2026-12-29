use zunder_registry::*;

#[test]
fn product_names_resolve_before_collision_checks() {
    let registry = Registry::resolve("oak", "TREE", &[LOG], &STANDARD, &[]).unwrap();
    assert!(registry.reads(Reader::Binary, "TREE_LOG"));
    assert!(!registry.reads(Reader::Installer, "TREE_LOG"));
    let alias = Variable {
        name: "TREE_LOG",
        ..LOG
    };
    let error = Registry::resolve("oak", "TREE", &[LOG, alias], &STANDARD, &[]).unwrap_err();
    assert!(error.contains("TREE_LOG") && error.contains("Binary"));
}

#[test]
fn rejects_incomplete_and_ambiguous_contracts() {
    use Reader::Binary;
    for invalid in [
        Variable { values: "", ..LOG },
        Variable { unset: " ", ..LOG },
        Variable { empty: "", ..LOG },
        Variable {
            readers: &[Binary, Binary],
            ..LOG
        },
        Variable {
            readers: &[],
            ..LOG
        },
    ] {
        let err = Registry::resolve("oak", "TREE", &[invalid], &STANDARD, &[]).unwrap_err();
        assert!(err.contains("TREE_LOG") && err.contains("reader"));
    }
    for conflict in [
        STANDARD[0],
        Exit {
            meaning: "other",
            ..STANDARD[0]
        },
        Exit {
            command: "check",
            ..STANDARD[0]
        },
        Exit {
            status: Status::Fixed(7),
            ..STANDARD[0]
        },
    ] {
        let err = Registry::resolve("oak", "TREE", &[], &[STANDARD[0], conflict], &[]).unwrap_err();
        assert!(err.contains("Binary") && err.contains("status"));
    }
    assert!(Registry::resolve("oak", "", &[], &STANDARD, &[]).is_err());
    assert!(
        Registry::resolve(
            "oak",
            "TREE",
            &[],
            &STANDARD,
            &[("E1", "one"), ("E1", "two")]
        )
        .is_err()
    );
}

#[test]
fn references_publish_controls_only_and_keep_reader_exceptions() {
    let registry = Registry::resolve(
        "oak",
        "TREE",
        &[PATH, LOG, NO_COLOR, FORCE_COLOR, TERM],
        &STANDARD,
        &[("E.01", "https://oak.invalid/#Intro")],
    )
    .unwrap();
    let (env, exits) = registry.references();
    assert!(env.contains("| TREE_LOG | Binary | error, warn, info, debug | warn | warn |"));
    assert!(env.contains("| NO_COLOR | Binary | nonempty disables color | ignored | ignored | no | Even 0 disables color. |"));
    assert!(env.contains("FORCE_COLOR") && env.contains("TERM"));
    assert!(!env.contains("PATH"));
    assert!(exits.contains("| Binary | standard | all | 130 | abort |"));
    assert_eq!(registry.link("E.01"), Some("https://oak.invalid/#Intro"));
    assert_eq!(registry.link("e.01"), None);
    assert_eq!(registry.link("130"), None);
}

#[test]
fn compares_each_reader_and_outcome_in_both_directions() {
    use Reader::{Binary, Installer};
    let registry = Registry::resolve("oak", "TREE", &[LOG, PATH], &STANDARD, &[]).unwrap();
    let mut binary = Evidence::default();
    let error = registry.check(None, None).unwrap_err();
    assert!(error.contains("Binary") && error.contains("unverified"));
    binary.reads.extend(["TREE_LOG".into(), "PATH".into()]);
    for (meaning, status) in [("abort", 130), ("error", 2), ("success", 0), ("finding", 1)] {
        binary.exit("standard", "all", meaning, status);
    }
    registry.check(Some(&binary), None).unwrap();
    binary.reads.insert("OTHER".into());
    let err = registry.check(Some(&binary), None).unwrap_err();
    assert!(err.contains("Binary") && err.contains("OTHER"));
    binary.reads.remove("OTHER");
    binary.reads.remove("PATH");
    assert!(
        registry
            .check(Some(&binary), None)
            .unwrap_err()
            .contains("PATH")
    );
    binary.reads.insert("PATH".into());
    binary.exit("standard", "all", "failure", 3);
    assert!(
        registry
            .check(Some(&binary), None)
            .unwrap_err()
            .contains("3")
    );
    let registry = Registry::resolve(
        "oak",
        "TREE",
        &[],
        &[Exit {
            reader: Installer,
            status: Status::Forwarded,
            ..STANDARD[2]
        }],
        &[],
    )
    .unwrap();
    let mut shell = Evidence::default();
    assert!(
        registry
            .check(None, Some(&shell))
            .unwrap_err()
            .contains("Installer")
    );
    shell.forwarded("standard", "all", "error", 23, 23);
    registry.check(None, Some(&shell)).unwrap();
    shell.forwarded("standard", "all", "error", 22, 23);
    assert!(
        registry
            .check(None, Some(&shell))
            .unwrap_err()
            .contains("22")
    );
    assert!(!registry.reads(Binary, "TREE_LOG"));
}

#[test]
fn switch_semantics_are_opt_in_and_values_remain_outside_the_registry() {
    use std::ffi::OsStr;
    for (value, enabled) in [
        (None, false),
        (Some(""), false),
        (Some("0"), false),
        (Some("false"), false),
        (Some("FALSE"), true),
        (Some("1"), true),
    ] {
        assert_eq!(switch(value.map(OsStr::new)), enabled);
    }
    let token = Variable {
        name: "<TOOL>_TOKEN",
        sensitive: true,
        values: "credential",
        unset: "anonymous",
        empty: "anonymous",
        exception: "none",
        ..LOG
    };
    let registry = Registry::resolve("oak", "TREE", &[token, LOG], &STANDARD, &[]).unwrap();
    let secrets = registry.sensitive(Reader::Binary, |key| match key {
        "TREE_TOKEN" => Some(OsStr::new("synthetic-secret")),
        "TREE_LOG" => Some(OsStr::new("false")),
        _ => None,
    });
    assert_eq!(secrets, [OsStr::new("synthetic-secret")]);
    assert!(!registry.references().0.contains("synthetic-secret"));
}

#[test]
fn scaffold_checks_the_pair_as_shipped() {
    let registry = Registry::generated("oak", "TREE").unwrap();
    let (env, exits) = registry.references();
    assert!(!env.contains("HOME") && !env.contains("TREE_LOG"));
    for row in [
        "1 | validation failed",
        "0 | installed or help",
        "shell-dependent | missing or empty HOME or option argument (Dash 2, Bash as sh 1)",
        "pass-through | command failure",
    ] {
        assert!(
            exits.contains(&format!("| Installer | standard | install | {row} |")),
            "{exits}"
        );
    }
    assert!(registry.reads(Reader::Installer, "HOME"));
    assert!(registry.reads(Reader::Installer, "PWD"));
    assert!(!env.contains("PWD"));
    assert!(!registry.reads(Reader::Binary, "PWD"));
    assert!(env.contains("| OAK_COMPLETE | Binary | bash, zsh, fish or powershell |"));
    assert!(!env.contains("TREE_COMPLETE") && !env.contains("_CLAP_"));
    let other = Registry::generated("oak-tree", "OAK").unwrap();
    assert!(other.reads(Reader::Binary, "OAK_TREE_COMPLETE"));
    assert!(!other.reads(Reader::Binary, "OAK_COMPLETE"));
    let mut cli = Evidence::default();
    cli.reads
        .extend(["OAK_COMPLETE", "_CLAP_COMPLETE_INDEX", "_CLAP_IFS"].map(String::from));
    cli.exit("standard", "all", "success", 0);
    cli.exit("standard", "all", "error", 2);
    assert!(
        registry
            .check(Some(&cli), None)
            .unwrap_err()
            .contains("Installer")
    );
}

#[test]
fn expansion_status_must_match_the_observed_shell_even_after_a_valid_probe() {
    let registry = Registry::resolve(
        "oak",
        "TREE",
        &[],
        &[Exit {
            reader: Reader::Installer,
            command: "install",
            mode: "standard",
            meaning: "missing input",
            status: Status::ShellExpansion,
        }],
        &[],
    )
    .unwrap();
    for (control, drift) in [(1, 2), (2, 1), (2, 9), (0, 0)] {
        let mut shell = Evidence::default();
        shell.shell_expansion("standard", "install", "missing input", 1, 1);
        registry.check(None, Some(&shell)).unwrap();
        shell.shell_expansion("standard", "install", "missing input", drift, control);
        let error = registry.check(None, Some(&shell)).unwrap_err();
        assert!(error.contains("Installer") && error.contains(&drift.to_string()));
    }
}

#[test]
fn ambient_names_preserve_case_without_relaxing_product_prefixes() {
    let proxy = Variable {
        name: "https_proxy",
        readers: &[Reader::Installer],
        ..PATH
    };
    let registry = Registry::resolve("oak", "TREE", &[proxy], &[], &[]).unwrap();
    assert!(registry.reads(Reader::Installer, "https_proxy"));
    assert!(!registry.reads(Reader::Installer, "HTTPS_PROXY"));
    assert!(!registry.references().0.contains("https_proxy"));
    assert!(Registry::resolve("oak", "tree", &[proxy], &[], &[]).is_err());
}

#[test]
fn developer_findings_are_command_specific() {
    let (_, page) = Registry::developer().unwrap().references();
    for cmd in ["new", "pack", "status", "sync"] {
        assert!(page.contains(&format!("| Binary | standard | {cmd} | 0 | success |")));
        assert!(page.contains(&format!("| Binary | standard | {cmd} | 2 | error |")));
        assert_eq!(
            page.contains(&format!("| Binary | standard | {cmd} | 1 | finding |")),
            matches!(cmd, "status" | "sync")
        );
    }
    assert!(!page.contains("| all | 1 |"));
}
