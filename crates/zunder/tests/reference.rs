use clap::Subcommand;
use zunder::{App, Builtin};

#[derive(Subcommand)]
enum Tool {
    Pass {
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
    #[command(visible_alias = "i", alias = "internal")]
    Item {
        #[arg(short, long, visible_alias = "tag", visible_short_alias = 'L')]
        label: Option<String>,
        #[arg(long, num_args = 0..=1, default_missing_value = "auto")]
        style: Option<String>,
        #[arg(long, num_args = 2)]
        pair: Vec<String>,
        #[arg(long)]
        top: bool,
        #[command(subcommand)]
        command: Option<Item>,
    },
    Select {
        #[command(flatten)]
        options: Options,
        #[command(subcommand)]
        command: Option<Child>,
    },
    Plain(Options),
    #[command(subcommand_precedence_over_arg = true)]
    Prefer {
        #[command(flatten)]
        options: Options,
        #[command(subcommand)]
        command: Option<Child>,
    },
    Choose {
        #[arg(short, long, value_parser = ["show", "print"])]
        action: Option<String>,
        #[arg(long, value_parser = ["read", "write"])]
        operation: Option<String>,
        #[arg(long, value_parser = ["display", "internal-read"])]
        spelling: Option<String>,
        #[arg(value_parser = ["show", "read", "print"])]
        values: Vec<String>,
        #[command(subcommand)]
        command: Option<Child>,
    },
    Info,
    #[command(hide = true)]
    Private,
}

#[derive(clap::Args)]
struct Options {
    #[arg(short, long, visible_alias = "act", visible_short_alias = 'A', num_args = 0..=1, value_parser = ["show", "print"])]
    action: Option<String>,
    #[arg(long, num_args = 0..=1, allow_hyphen_values = true, value_parser = ["--test", "print"])]
    literal: Option<String>,
    #[arg(long, require_equals = true, num_args = 0..=1, value_parser = ["print"])]
    mode: Option<String>,
    #[arg(long, num_args = 1..=3, value_terminator = "end", value_parser = ["show", "print"])]
    many: Vec<String>,
    #[arg(long)]
    top: bool,
    #[arg(value_parser = ["show", "display", "read", "write", "internal-read"])]
    values: Vec<String>,
}

#[derive(Subcommand)]
enum Item {
    /// Display a *literal* item.
    #[command(
        short_flag = 'r',
        long_flag = "run",
        visible_short_flag_alias = 'R',
        visible_long_flag_alias = "start",
        short_flag_alias = 'x',
        long_flag_alias = "old"
    )]
    Show {
        name: String,
        #[arg(short, visible_short_alias='S', short_alias='z', long, visible_alias="order", alias="internal-sort", value_parser=["asc", "desc"])]
        sort: Option<String>,
    },
    Write,
}

#[derive(Subcommand)]
enum Child {
    #[command(visible_alias = "display")]
    Show {
        #[arg(long)]
        child: bool,
    },
    #[command(hide = true, visible_alias = "internal-read")]
    Read,
}

fn app() -> App<'static, Tool> {
    App::new("demo", "1.0", |_, _| panic!("dispatch"))
        .builtin(Builtin::SelfUpdate, |_, _| panic!("update"))
}

#[test]
fn public_help_matches_dispatch() {
    let mut tree = app().command().unwrap();
    let mut stdout = Vec::new();
    assert_eq!(
        app().run_from(["demo", "i", "show", "--help"], &mut stdout, Vec::new()),
        std::process::ExitCode::SUCCESS
    );
    let show = tree
        .find_subcommand_mut("item")
        .unwrap()
        .find_subcommand_mut("show")
        .unwrap();
    let help = show.render_help().to_string();
    assert_eq!(String::from_utf8(stdout).unwrap().trim(), help.trim());
    for name in [
        "demo item {show|--run|-r}",
        "<NAME>",
        "--sort",
        "asc",
        "desc",
        "--quiet",
    ] {
        assert!(help.contains(name), "{help}");
    }
    assert!(tree.find_subcommand("info").is_some());
    assert!(tree.find_subcommand("self-update").is_some());
}

#[test]
#[cfg(feature = "completion")]
fn shell_registration_and_dynamic_candidates() {
    use std::{
        env,
        process::{Command, ExitCode},
    };
    if env::var_os("DEMO_COMPLETE").is_some() {
        for name in ["select", "plain"] {
            let candidates = |path: &[&str]| {
                let args = ["demo", "--", "demo", name]
                    .into_iter()
                    .chain(path.iter().copied());
                let mut out = vec![];
                assert_eq!(
                    app().completion().run_from(args, &mut out, Vec::new()),
                    ExitCode::SUCCESS
                );
                String::from_utf8(out).unwrap()
            };
            let all = candidates(&["--action", ""]);
            let mut values: Vec<_> = all.lines().filter(|s| !s.starts_with('-')).collect();
            values.sort_unstable();
            assert_eq!(values, ["print", "show"]);
            for (path, expected) in [
                (vec!["--action", "d"], vec![]),
                (vec!["--action", "i"], vec![]),
                (vec!["--action", "r"], vec![]),
                (vec!["--action", "w"], vec![]),
                (vec!["--action", "s"], vec!["show"]),
                (vec!["--act", "p"], vec!["print"]),
                (vec!["-A", "s"], vec!["show"]),
                (vec!["--literal", "--t"], vec!["--test"]),
                (vec!["--act=s"], vec!["--act=show"]),
                (vec!["--action", "--mode=p"], vec!["--mode=print"]),
                (vec!["--action=d"], vec![]),
                (vec!["--action=s"], vec!["--action=show"]),
                (vec!["--action", "--to"], vec!["--top"]),
                (vec!["--action", "show", "w"], vec!["write"]),
                (vec!["--action=show", "w"], vec!["write"]),
                (vec!["--action", "--", "d"], vec!["display"]),
                (vec!["--many", "w"], vec![]),
                (vec!["--many", "show", "w"], vec![]),
                (vec!["--many", "show", "s"], vec!["show"]),
                (vec!["--many", "show", "print", "show", "w"], vec!["write"]),
                (vec!["--mode", "p"], vec![]),
                (vec!["--mode", "w"], vec!["write"]),
                (vec!["--mode=p"], vec!["--mode=print"]),
                (vec!["--many", "print", "end", "p"], vec![]),
                (vec!["--many", "print", "end", "w"], vec!["write"]),
            ] {
                let text = candidates(&path);
                assert_eq!(
                    text.lines().collect::<Vec<_>>(),
                    expected,
                    "{name} {path:?}"
                );
            }
        }
        for (path, expected) in [
            (vec!["--action", ""], vec!["print", "show"]),
            (vec!["--operation", ""], vec!["read", "write"]),
            (vec!["--spelling", ""], vec!["display", "internal-read"]),
            (vec!["--operation=r"], vec!["--operation=read"]),
            (vec!["--spelling=d"], vec!["--spelling=display"]),
            (vec!["--action=s"], vec!["--action=show"]),
            (vec!["-as"], vec!["-ashow"]),
            (vec!["--", "s"], vec!["show"]),
            (vec!["--", "r"], vec!["read"]),
            (vec!["print", "s"], vec!["show"]),
            (vec!["print", "r"], vec!["read"]),
            (vec!["r"], vec![]),
            (vec!["s"], vec!["show"]),
            (vec!["dis"], vec!["display"]),
            (vec!["display", "--ch"], vec!["--child"]),
        ] {
            let args = ["demo", "--", "demo", "choose"]
                .into_iter()
                .chain(path.iter().copied());
            let mut out = vec![];
            assert_eq!(
                app().completion().run_from(args, &mut out, Vec::new()),
                ExitCode::SUCCESS
            );
            let text = String::from_utf8(out).unwrap();
            let mut candidates: Vec<_> = text.lines().collect();
            candidates.sort_unstable();
            assert_eq!(candidates, expected, "{path:?}");
        }
        for (path, prefix, wanted, hidden) in [
            (vec!["prefer", "--action"], "d", "display", "read"),
            (
                vec!["prefer", "--action", "display"],
                "--ch",
                "--child",
                "--top",
            ),
            (
                vec!["select", "--action", "show"],
                "--to",
                "--top",
                "--child",
            ),
            (vec!["select", "display"], "--ch", "--child", "--top"),
            (vec![], "", "item", "private"),
            (vec![], "priv", "", "private"),
            (vec![], "intern", "", "internal"),
            (vec!["i"], "sh", "show", "write"),
            (vec!["i"], "--r", "--run", "--start"),
            (vec!["item"], "--st", "--start", "--run"),
            (vec!["item", "--"], "-", "", "--run"),
            (vec![], "-", "", "--start"),
            (vec!["item", "--style"], "sh", "", "show"),
            (vec!["item", "--style", "auto"], "sh", "show", "write"),
            (vec!["item", "--style"], "--", "--top", "--sort"),
            (vec!["item", "--style", "show"], "--", "--top", "--sort"),
            (
                vec!["item", "--pair", "key", "show"],
                "--",
                "--top",
                "--sort",
            ),
            (
                vec!["item", "--pair", "key", "show", "show"],
                "--",
                "--sort",
                "--top",
            ),
            (vec!["pass", "--cache", "show"], "--", "", "--child"),
            (vec!["pass", "--cache", "display"], "--", "", "--child"),
            (
                vec!["trail", "one", "--literal", "show"],
                "--",
                "",
                "--child",
            ),
            (
                vec!["trail", "one", "--verbose", "show"],
                "--",
                "",
                "--child",
            ),
            (vec!["pass", "show"], "--", "--child", "--cache"),
            (vec!["trail", "display"], "--", "--child", "--literal"),
            (vec!["bulk", "one"], "sh", "", "show"),
            (vec!["bulk", "one"], "dis", "", "display"),
            (vec!["bulk"], "dis", "display", "show"),
            (vec!["bulk", "one", "show"], "--", "--top", "--child"),
            (vec!["bulk", "one", "display"], "--", "--top", "--child"),
            (vec!["bulk", "show"], "--", "--child", "--top"),
            (vec!["bulk", "display"], "--", "--child", "--top"),
            (
                vec!["bulk", "one", "end", "display"],
                "--",
                "--child",
                "--top",
            ),
            (vec!["item", "--label", "show"], "--", "--top", "--sort"),
            (vec!["item", "--tag", "show"], "--", "--top", "--sort"),
            (vec!["item", "-l", "show"], "--", "--top", "--sort"),
            (vec!["item", "-L", "show"], "--", "--top", "--sort"),
            (vec!["item", "--label=show"], "--", "--top", "--sort"),
            (
                vec!["item", "--label", "show", "show"],
                "--",
                "--sort",
                "--top",
            ),
            (vec!["item", "--label"], "--r", "", "--run"),
            (vec!["item", "show"], "--", "--order", "--internal-sort"),
            (vec!["i", "-r"], "--", "--order", "--version"),
            (vec!["i", "--run"], "--", "--sort", "--version"),
            (vec!["i", "--start"], "--", "--order", "--version"),
            (vec!["i", "-R"], "--", "--sort", "--version"),
            (vec!["i", "-x"], "--", "", "--sort"),
            (vec!["i", "--old"], "--", "", "--sort"),
            (vec!["i", "--", "-r"], "--", "", "--sort"),
            (vec!["item", "show"], "--s", "--sort", "--secret"),
            (vec!["item", "show"], "--qui", "--quiet", "--secret"),
        ] {
            let mut out = vec![];
            let args = ["demo", "--", "demo"]
                .into_iter()
                .chain(path.iter().copied())
                .chain([prefix]);
            assert_eq!(
                app().completion().run_from(args, &mut out, Vec::new()),
                ExitCode::SUCCESS
            );
            let text = String::from_utf8(out).unwrap();
            assert!(
                text.contains(wanted) && !text.contains(hidden),
                "{path:?} {prefix}: {text}"
            );
        }
        let mut out = vec![];
        assert_eq!(
            app()
                .completion()
                .run_from(["demo", "--", "demo", "item", "-"], &mut out, Vec::new()),
            ExitCode::SUCCESS
        );
        let text = String::from_utf8(out).unwrap();
        let flags: Vec<_> = text.lines().collect();
        for flag in ["--run", "--start", "-r", "-R"] {
            assert_eq!(flags.iter().filter(|&&s| s == flag).count(), 1, "{text}");
        }
        for hidden in ["--old", "-x"] {
            assert!(!flags.contains(&hidden), "{text}");
        }
        for name in ["show", "-r", "--run", "-R", "--start"] {
            let mut out = vec![];
            assert_eq!(
                app().completion().run_from(
                    ["demo", "--", "demo", "i", name, "-"],
                    &mut out,
                    Vec::new(),
                ),
                ExitCode::SUCCESS
            );
            let text = String::from_utf8(out).unwrap();
            let flags: Vec<_> = text.lines().collect();
            for expected in ["-s", "-S", "--sort", "--order"] {
                assert!(flags.contains(&expected), "{name}: {text}");
            }
            assert!(!flags.contains(&"-z"));
        }
        return;
    }
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let mut out = vec![];
        assert_eq!(
            app()
                .completion()
                .run_from(["demo", "completion", shell], &mut out, Vec::new()),
            ExitCode::SUCCESS
        );
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("DEMO_COMPLETE")
                && text.contains(shell)
                && !text.contains("Invoke-Expression"),
            "{text}"
        );
        assert!(
            Command::new(env::current_exe().unwrap())
                .args(["--exact", "shell_registration_and_dynamic_candidates"])
                .env("DEMO_COMPLETE", shell)
                .status()
                .unwrap()
                .success()
        );
    }
}

#[test]
#[cfg(feature = "completion")]
fn completion_name_after_double_dash_is_external_data() {
    #[derive(Subcommand)]
    enum External {
        #[command(external_subcommand)]
        Other(Vec<String>),
    }
    let mut output = Vec::new();
    let status = App::new("demo", "1.0", |External::Other(words), _| {
        zunder::Outcome::Success(words.join(" "))
    })
    .completion()
    .run_from(
        ["demo", "--", "completion", "bash"],
        &mut output,
        Vec::new(),
    );
    assert_eq!(status, std::process::ExitCode::SUCCESS);
    assert_eq!(output, b"completion bash");
}
