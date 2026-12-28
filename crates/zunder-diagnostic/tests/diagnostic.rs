use zunder_diagnostic::{Diagnostic, Location};

#[test]
fn the_code_survives_changes_to_the_argument_and_help() {
    for (argument, help) in [("--invalid", "Run with --help."), ("--old", "Use --new.")] {
        let diagnostic = Diagnostic::new(
            "cli.invalid_arguments",
            format!("unexpected argument found: {argument}"),
            help,
        );
        let error: &dyn std::error::Error = &diagnostic;

        assert_eq!(diagnostic.code, "cli.invalid_arguments");
        assert_eq!(diagnostic.location, None);
        assert_eq!(
            error.to_string(),
            format!(
                "error[cli.invalid_arguments]: unexpected argument found: {argument}\nhelp: {help}"
            )
        );
    }
}

#[test]
fn the_command_error_matches_bumpthis() {
    let diagnostic = Diagnostic::new(
        "cli.invalid_arguments",
        "unexpected argument found: --invalid",
        "Run `bumpthis --help` to see the supported arguments.",
    )
    .at(Location::Command("bumpthis".into()));

    assert_eq!(
        diagnostic.location,
        Some(Location::Command("bumpthis".into()))
    );
    assert_eq!(
        diagnostic.to_string(),
        "error[cli.invalid_arguments]: unexpected argument found: --invalid\n\
         command: bumpthis\n\
         help: Run `bumpthis --help` to see the supported arguments."
    );
}

#[test]
fn the_location_distinguishes_subjects_with_the_same_name() {
    for (location, text) in [
        (Location::File("main".into()), "file: main"),
        (Location::Tag("main".into()), "tag: main"),
        (Location::Commit("main".into()), "commit: main"),
        (Location::Command("main".into()), "command: main"),
        (Location::Repository("main".into()), "repository: main"),
    ] {
        assert_eq!(location.to_string(), text);
    }
}

#[test]
fn only_an_exact_registry_match_supplies_a_link() {
    let url = String::from("https://docs.example.org/CLI?tool=demo#invalid%20arguments");
    let registry = [
        ("cli.invalid_arguments", Some(url.as_str())),
        ("cli.missing_command", None),
    ];
    let lookup = |code: &str| {
        registry
            .iter()
            .find(|(key, _)| *key == code)
            .and_then(|(_, link)| *link)
    };

    for (code, expected) in [
        ("cli.invalid_arguments", Some(url.as_str())),
        ("CLI.invalid_arguments", None),
        ("cli.invalid_arguments ", None),
        ("cli.missing_command", None),
        ("cli.unknown", None),
    ] {
        let diagnostic = Diagnostic::new(code, "Invalid command", "Run --help")
            .at(Location::Command("demo".into()));
        let original = diagnostic.clone();
        assert_eq!(diagnostic.doc_link(lookup), expected);
        assert_eq!(diagnostic, original);
    }
}
