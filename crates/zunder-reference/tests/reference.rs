use clap::Subcommand;
use zunder::{App, Builtin};
use zunder_reference::Reference;

#[derive(Subcommand)]
enum Tool {
    #[command(subcommand, visible_alias = "i", alias = "internal")]
    Item(Item),
    Info,
    #[command(hide = true)]
    Private,
}

#[derive(Subcommand)]
enum Item {
    #[command(
        short_flag = 'r',
        long_flag = "run",
        visible_short_flag_alias = 'R',
        visible_long_flag_alias = "start",
        short_flag_alias = 'x',
        long_flag_alias = "old"
    )]
    #[command(about = ".Display *literal* \\item")]
    Show {
        name: String,
        #[arg(long, visible_alias="order", alias="internal-sort", value_parser=["asc", "desc"])]
        sort: Option<String>,
        #[arg(long, value_parser = clap::value_parser!(u16).range(1024..))]
        port: Vec<u16>,
        #[arg(long, ignore_case = true, value_delimiter = ',', value_parser = clap::builder::PossibleValuesParser::new([
            clap::builder::PossibleValue::new("one").alias("old"),
            clap::builder::PossibleValue::new("two").hide(true),
        ]))]
        mode: Vec<String>,
        #[arg(long, hide = true)]
        secret: bool,
    },
    Write,
}

fn app() -> App<'static, Tool> {
    App::new("demo", "1.0", |_, _| panic!("dispatch"))
        .builtin(Builtin::SelfUpdate, |_, _| panic!("update"))
}

#[test]
fn renders_public_paths_and_literal_help() {
    let tree = app().command().unwrap();
    let pages = Reference::render(&tree);
    assert_eq!(pages, Reference::render(&tree));
    for page in [&pages.markdown, &pages.skill] {
        for text in [
            "demo item show",
            "demo self-update",
            "demo info",
            "aliases: i",
            "<NAME>",
            "--order",
            "--sort",
            "asc",
            "desc",
            "--quiet",
            "    .Display *literal*",
        ] {
            assert!(page.contains(text), "{text}: {page}");
        }
    }
    for text in [
        "demo item show",
        r"\&.Display *literal* \eitem",
        r"\-\-sort",
        "asc",
        "desc",
    ] {
        assert!(pages.man.contains(text), "{text}: {}", pages.man);
    }
    for page in [&pages.markdown, &pages.skill, &pages.man] {
        for hidden in ["secret", "private", "internal"] {
            assert!(!page.contains(hidden), "{page}");
        }
    }
}

#[test]
fn bare_handler_only_changes_the_empty_invocation() {
    let demo = || app().bare(|| zunder::Outcome::Success("bare".into()));
    let mut out = vec![];
    assert_eq!(
        demo().run_from(["demo", "--help"], &mut out, Vec::new()),
        std::process::ExitCode::SUCCESS
    );
    let help = String::from_utf8(out).unwrap();
    let usage = help
        .lines()
        .find(|line| line.starts_with("Usage:"))
        .unwrap();
    assert!(usage.ends_with("<COMMAND>"));
    let pages = Reference::render(&demo().command().unwrap());
    for page in [pages.markdown, pages.man, pages.skill] {
        assert!(page.contains(usage), "{usage}");
    }
    out = vec![];
    assert_eq!(
        demo().run_from(["demo"], &mut out, Vec::new()),
        std::process::ExitCode::SUCCESS
    );
    assert_eq!(out, b"bare");
    assert!(zunder_reference::validate(&demo(), &[], "README.md", "`demo`").is_ok());
}

#[test]
fn placeholders_keep_the_declared_type_and_do_not_authorize_execution() {
    let check = |text: &str| zunder_reference::validate(&app(), &[], "README.md", text);
    let sample = check("`demo item show <NAME> --port=<PORT>`").unwrap();
    for port in ["<PORT>", "1", "8080"] {
        let args = ["item", "show", "<NAME>", &format!("--port={port}")].map(String::from);
        assert!(!sample[0].matches("demo", &args));
    }
    for line in [
        "demo item show a --port <PORT>",
        "demo item show a --mode <MODE> --mode ONE",
        "demo item show a --format <FORMAT> --format json",
        "demo item show a --port 8080",
        "demo --color <COLOR> item show a --format <FORMAT>",
        "demo item show --port <PORT> -- <NAME>",
    ] {
        check(&format!("`{line}`")).unwrap();
    }
}

#[test]
fn repeated_arguments_validate_each_literal_alongside_placeholders() {
    for (first, second) in [("<PORT>", "8081"), ("8081", "<PORT>"), ("<PORT>", "<PORT>")] {
        let line = format!("demo item show a --port {first} --port {second}");
        let args: Vec<_> = line.split_whitespace().map(String::from).collect();
        let examples =
            zunder_reference::validate(&app(), &[], "docs/demo.md", &format!("`{line}`")).unwrap();
        assert!(!examples[0].matches("demo", &args[1..]));
    }
    for value in ["80", "invalid", "<NAME>"] {
        let text = format!("line\n`demo item show a --port <PORT> --port {value}`");
        let err = zunder_reference::validate(&app(), &[], "docs/demo.md", &text).unwrap_err();
        assert!(err.contains("docs/demo.md:2"), "{err}");
    }
}

#[test]
fn schema_placeholder_is_symbolic_only_in_its_declared_position() {
    let check = |text: &str| zunder_reference::validate(&app(), &[], "README.md", text);
    for line in [
        "demo info --output-schema <v1|legacy>",
        "demo --output-schema '<v1|legacy>' info",
        "demo info --output-schema=<v1|legacy> --output-schema legacy",
    ] {
        let examples = check(&format!("`{line}`")).unwrap();
        let args: Vec<_> = line.split_whitespace().skip(1).map(String::from).collect();
        assert!(!examples[0].matches("demo", &args));
    }
    for line in [
        "demo info --output-schema <v1|other>",
        "demo info --output-schema <v1|legacy> --output-schema other",
        "demo info --output-schema <v1|legacy> --output-schema v1 --output-schema legacy",
        "demo info --format <FORMAT> --format yaml",
        "demo info --output-schema <v1|legacy>|cat",
        "demo info --output-schema v1|legacy",
        "demo item show <v1|legacy>",
        "demo item show a|cat",
    ] {
        assert!(check(&format!("`{line}`")).is_err(), "{line}");
    }
    assert!(
        app()
            .check_args(&["demo", "info", "--output-schema", "<v1|legacy>"].map(String::from))
            .is_err()
    );
}

#[test]
fn public_command_flags_select_the_same_path_as_names() {
    for name in ["show", "-r", "--run", "-R", "--start"] {
        let line = format!("demo i {name} example --sort asc");
        let args: Vec<_> = line.split_whitespace().map(String::from).collect();
        app().check_args(&args).unwrap();
        let examples =
            zunder_reference::validate(&app(), &[], "docs/demo.md", &format!("`{line}`")).unwrap();
        assert!(examples[0].matches("demo", &args[1..]));
    }
    zunder_reference::validate(&app(), &[], "docs/demo.md", "`demo i show -- --run`").unwrap();
}

#[test]
fn validate_markdown_against_the_live_app() {
    let check = |text: &str| zunder_reference::validate(&app(), &["d"], "docs/guide.md", text);
    let valid = check("Try `d i show 'two words' --order asc`.\n~~~bash\n$ demo item show <NAME> --sort <SORT>\ndemo item show -- --old\n~~~").unwrap();
    check("`demo item show a --mode ONE`").unwrap();
    assert_eq!(valid.len(), 3);
    assert_eq!(valid[0].line(), 1);
    assert_eq!(valid[1].line(), 3);
    for line in [
        "demo item show a --mode old",
        "demo item show a --mode=OLD",
        "demo item show a --mode one,old",
        "demo item show a --mode two",
        "demo item show a --port 80",
        "demo item show a --port <NAME>",
        "demo item show a --port <PORT> --sort bad",
        "demo item show a --port <PORT> --format yaml",
        "demo item show a --port <PORT> --quiet --verbose",
        "demo item show --port <PORT>",
        "demo item --old x",
        "demo item -x x",
        "demo --run x",
        "demo item -- --run x",
        "demo item show a --old-format json",
        "demo item write --sort asc",
        "demo item show a --sort maybe",
        "demo item show <SORT>",
        "demo item show a --sort <NAME>",
        "demo item show a --format yaml",
        "demo private",
        "demo internal show x",
        "demo item show a --internal-sort asc",
        "demo item show a --secret",
        "demo item show $(echo x)",
        "demo item show x | cat",
        "demo item show 'incomplete",
        "demo item show x && demo item write",
        "d gone",
    ] {
        for text in [format!("line\n`{line}`"), format!("```sh\n{line}\n```")] {
            let error = check(&text).unwrap_err();
            assert!(
                error.contains("docs/guide.md:2") && error.len() > 19,
                "{error}"
            );
        }
    }
}

#[test]
#[cfg(unix)]
fn local_edit_after_planning_prevents_every_replacement() {
    use std::fs;
    use zunder_reference::{
        transaction,
        writer::{self, Entry, Image, STATE},
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let reference = "docs/reference.md";
    let skill = "skills/demo/SKILL.md";
    for path in [reference, skill, STATE] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "previous").unwrap();
    }
    let entries = [reference, skill, STATE].map(|path| Entry {
        path: path.into(),
        before: writer::read(root, path).unwrap(),
        after: Some(Image {
            text: "new".into(),
            mode: 0o644,
        }),
    });
    fs::write(root.join(skill), "local edit").unwrap();
    let error = transaction::apply(root, &entries, |_| Ok(())).unwrap_err();
    assert!(error.to_string().contains(skill));
    assert_eq!(fs::read(root.join(skill)).unwrap(), b"local edit");
    assert_eq!(fs::read(root.join(reference)).unwrap(), b"previous");
    assert_eq!(fs::read(root.join(STATE)).unwrap(), b"previous");
    assert!(!transaction::pending(root).unwrap());
}

fn choices() -> clap::builder::PossibleValuesParser {
    clap::builder::PossibleValuesParser::new([
        clap::builder::PossibleValue::new("one").alias("old"),
        clap::builder::PossibleValue::new("two").hide(true),
    ])
}

#[derive(Subcommand)]
enum Arguments {
    #[command(allow_missing_positional = true)]
    Pair {
        first: Option<String>,
        #[arg(value_parser = choices())]
        second: String,
    },
    Split {
        #[arg(required = true)]
        first: Vec<String>,
        #[arg(value_parser = choices())]
        second: String,
    },
    Last {
        first: Option<String>,
        #[arg(last = true, value_parser = choices())]
        tail: Vec<String>,
    },
    Pass {
        #[arg(long, hide = true)]
        internal: bool,
        #[arg(allow_hyphen_values = true)]
        values: Vec<String>,
        #[command(subcommand)]
        command: Option<Child>,
    },
    Trail {
        #[arg(trailing_var_arg = true)]
        values: Vec<String>,
        #[command(subcommand)]
        command: Option<Child>,
    },
    Bulk {
        #[arg(value_terminator = "end")]
        names: Vec<String>,
        #[arg(long)]
        top: bool,
        #[command(subcommand)]
        command: Option<Child>,
    },
    Read {
        #[arg(long, num_args = 0..=1, default_missing_value = "auto")]
        style: Option<String>,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new([
            clap::builder::PossibleValue::new("one").alias("old"),
            clap::builder::PossibleValue::new("two").hide(true),
        ]))]
        mode: Option<String>,
        #[arg(long, hide = true)]
        internal: bool,
        #[arg(long, num_args = 2, value_names = ["FROM", "TO"], value_parser = clap::value_parser!(u16).range(1024..))]
        range: Vec<u16>,
        #[arg(long, num_args = 2, value_names = ["A", "B"], value_parser = clap::builder::PossibleValuesParser::new([
            clap::builder::PossibleValue::new("one").alias("old"),
            clap::builder::PossibleValue::new("two").hide(true),
        ]))]
        choices: Vec<String>,
    },
    Item {
        #[arg(long, num_args = 2)]
        pair: Vec<String>,
        #[arg(long)]
        top: bool,
        #[command(subcommand)]
        command: Option<Child>,
    },
}

#[derive(Subcommand)]
enum Child {
    #[command(visible_alias = "display")]
    Show {
        #[arg(long)]
        child: bool,
    },
}

#[derive(PartialEq)]
enum Expect {
    Literal,
    Symbolic,
    Hidden,
    Invalid,
}

fn check_example(line: &str, expected: Expect) {
    let demo = App::new("demo", "1.0", |_: Arguments, _| panic!("dispatch"));
    let args: Vec<_> = line.split_whitespace().map(String::from).collect();
    if matches!(expected, Expect::Literal | Expect::Hidden) {
        demo.check_args(&args).unwrap();
    }
    if expected == Expect::Invalid && !line.contains('<') {
        assert!(demo.check_args(&args).is_err(), "{line}");
    }
    let result =
        zunder_reference::validate(&demo, &[], "docs/probe.md", &format!("line\n`{line}`"));
    if matches!(expected, Expect::Literal | Expect::Symbolic) {
        let examples = result.unwrap();
        assert_eq!(
            examples[0].matches("demo", &args[1..]),
            expected == Expect::Literal,
            "{line}"
        );
    } else {
        let err = result.unwrap_err();
        assert!(err.contains("docs/probe.md:2"), "{line}: {err}");
    }
}

#[test]
fn optional_values_leave_the_next_option_visible_to_validation() {
    check_example("demo read --style <STYLE>", Expect::Symbolic);
    for flag in ["--mode=old", "--mode=two", "--internal"] {
        check_example(&format!("demo read --style {flag}"), Expect::Hidden);
    }
    for tail in ["", "auto", "--mode=one", "auto --mode one"] {
        check_example(&format!("demo read --style {tail}"), Expect::Literal);
    }
}

#[test]
fn option_slots_keep_their_own_names_and_literal_parsers() {
    check_example("demo read --range 1024 8081", Expect::Literal);
    for values in ["<FROM> <TO>", "<FROM> 8081", "1024 <TO>"] {
        check_example(&format!("demo read --range {values}"), Expect::Symbolic);
    }
    for values in [
        "1024",
        "1024 80",
        "1024 8081 9999",
        "<FROM>",
        "<TO> <FROM>",
        "<FROM> <FROM>",
        "<FROM> 80",
        "no <TO>",
    ] {
        check_example(&format!("demo read --range {values}"), Expect::Invalid);
    }
    for hidden in ["two", "old"] {
        check_example(&format!("demo read --choices one {hidden}"), Expect::Hidden);
        check_example(
            &format!("demo read --choices <A> {hidden}"),
            Expect::Invalid,
        );
    }
    check_example("demo item --pair key show --top", Expect::Literal);
    check_example("demo item --pair key show show --child", Expect::Literal);
    check_example("demo item --pair key show --child", Expect::Invalid);
}

#[test]
fn active_variadic_positionals_take_command_names_until_terminated() {
    for name in ["show", "display"] {
        check_example(&format!("demo bulk one {name} --top"), Expect::Literal);
        check_example(&format!("demo bulk one {name} --child"), Expect::Invalid);
        check_example(&format!("demo bulk {name} --child"), Expect::Literal);
        check_example(&format!("demo bulk end {name} --child"), Expect::Literal);
        check_example(
            &format!("demo bulk one end {name} --child"),
            Expect::Literal,
        );
    }
}

#[test]
fn skipped_positionals_use_the_receiving_arguments_choices() {
    for path in [
        "pair",
        "pair first",
        "split first",
        "last --",
        "last first --",
    ] {
        check_example(&format!("demo {path} one"), Expect::Literal);
        for value in ["old", "two"] {
            check_example(&format!("demo {path} {value}"), Expect::Hidden);
        }
    }
}

#[test]
fn skipped_positionals_use_the_receiving_arguments_placeholder() {
    for (path, name) in [
        ("pair", "SECOND"),
        ("split first", "SECOND"),
        ("last --", "TAIL"),
    ] {
        check_example(&format!("demo {path} <{name}>"), Expect::Symbolic);
        check_example(&format!("demo {path} <FIRST>"), Expect::Invalid);
    }
}

#[test]
fn hyphens_and_child_names_can_be_positional_data() {
    check_example("demo pass --internal one --internal", Expect::Hidden);
    check_example("demo pass one --internal", Expect::Literal);
    check_example("demo pass --verbose show --child", Expect::Literal);
    check_example("demo pass --cache --verbose show --child", Expect::Literal);
    check_example("demo last -- one old", Expect::Hidden);
    check_example("demo last -- <TAIL> one", Expect::Symbolic);
    for name in ["show", "display"] {
        for prefix in ["pass --cache", "trail one --literal", "trail one --verbose"] {
            let line = format!("demo {prefix} {name} --child");
            let demo = App::new("demo", "1.0", |_: Arguments, _| panic!("dispatch"));
            let matches = demo
                .command()
                .unwrap()
                .try_get_matches_from(line.split_whitespace())
                .unwrap();
            let (_, level) = matches.subcommand().unwrap();
            assert!(level.subcommand().is_none());
            assert!(
                level
                    .get_many::<String>("values")
                    .unwrap()
                    .eq(line.split_whitespace().skip(2))
            );
            check_example(&line, Expect::Literal);
        }
        for command in ["pass", "trail"] {
            check_example(&format!("demo {command} {name} --child"), Expect::Literal);
        }
    }
}
