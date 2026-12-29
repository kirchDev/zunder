use clap::Subcommand;
use std::{
    env,
    process::{Command, ExitCode},
};
use zunder::{App, Outcome};

#[derive(Subcommand)]
enum Tool {
    Info,
    Item {
        #[arg(short, long, visible_short_alias = 'A', visible_alias = "act", short_alias = 'H', num_args = 0..=1, value_parser = ["show", "print"])]
        action: Option<String>,
        #[arg(short, long, require_equals = true, num_args = 0..=1, value_parser = ["print"])]
        mode: Option<String>,
        #[arg(long, value_parser = ["two words"])]
        caption: Option<String>,
        #[arg(long, value_parser = [r#"O'Brien "$HOME" \file"#])]
        note: Option<String>,
        #[arg(value_parser = ["display", "other"])]
        value: Option<String>,
        #[command(subcommand)]
        command: Option<Child>,
    },
    Plain {
        #[arg(long, visible_alias = "act", num_args = 0..=1, value_parser = ["show", "print"])]
        action: Option<String>,
        #[arg(value_parser = ["display", "other"])]
        value: Option<String>,
    },
    Hidden {
        #[arg(hide = true, short = 'x', long, value_parser = ["staff", "private"])]
        level: Option<String>,
        #[arg(hide = true, value_parser = ["staff", "private"])]
        name: Option<String>,
        #[arg(long, value_parser = ["staff"])]
        public: Option<String>,
    },
}

#[derive(Subcommand)]
enum Child {
    #[command(
        short_flag = 'r',
        visible_short_flag_alias = 'R',
        short_flag_alias = 'z'
    )]
    Show {
        #[arg(short = 'S', long, short_alias = 'Z')]
        child: bool,
        #[arg(short = 'F', long, value_parser = ["asc", "desc"])]
        sort: Option<String>,
    },
}

fn app() -> App<'static, Tool> {
    App::new("demo", "1.0", |_, _| Outcome::Success("dispatched".into())).completion()
}

#[test]
fn public_clusters_preserve_literal_argv() {
    for line in [
        "demo -vv info",
        "demo item -vR --child",
        "demo item -vr --child",
        "demo item -RS",
        "demo item -RFasc",
        "demo item -Ashow",
        "demo item -A=show",
        "demo item -vAprint",
        "demo item -mR --child",
        "demo plain --act=print",
    ] {
        let args: Vec<_> = line.split_whitespace().map(String::from).collect();
        app()
            .command()
            .unwrap()
            .try_get_matches_from(&args)
            .unwrap();
        let mut out = vec![];
        assert_eq!(
            app().run_from(&args, &mut out, Vec::new()),
            ExitCode::SUCCESS
        );
        assert!(out.starts_with(b"dispatched"));
        let examples =
            zunder_reference::validate(&app(), &[], "docs/demo.md", &format!("`{line}`")).unwrap();
        assert!(examples[0].matches("demo", &args[1..]), "{line}");
    }
    let symbolic =
        zunder_reference::validate(&app(), &[], "docs/demo.md", "`demo item -RF<SORT>`").unwrap();
    assert!(!symbolic[0].matches("demo", &["item".into(), "-RF<SORT>".into()]));
    for line in [
        "item -RF<ACTION>",
        "item -vz",
        "item -RZ",
        "item -Aother",
        "item -vHshow",
        "item -RFbad",
        "hidden -xstaff",
    ] {
        let error =
            zunder_reference::validate(&app(), &[], "docs/demo.md", &format!("\n`demo {line}`"))
                .unwrap_err();
        assert!(error.contains("docs/demo.md:2"));
    }
}

#[test]
fn public_candidates() {
    // Forward completion requests to the same App without running a consumer binary.
    if let Ok(args) = env::var("DEMO_ARGS") {
        use std::io::Write;
        let mut out = vec![];
        assert_eq!(
            app().run_from(
                std::iter::once("demo").chain(args.split('\x1f')),
                &mut out,
                Vec::new()
            ),
            ExitCode::SUCCESS
        );
        std::io::stderr().write_all(&out).unwrap();
        return;
    }
    if env::var_os("DEMO_COMPLETE").is_some() {
        let mut failures = vec![];
        for (path, expected) in [
            ("item --caption t", "two words"),
            ("item --caption=t", "--caption=two words"),
            ("hidden s", ""),
            ("hidden --level s", ""),
            ("hidden --level=s", ""),
            ("hidden -x s", ""),
            ("hidden -xs", ""),
            ("hidden -x=s", ""),
            ("hidden --public s", "staff"),
            ("item --act=d", ""),
            ("plain --act=d", ""),
            ("plain --act=p", "--act=print"),
            ("item -mR --ch", "--child"),
            ("item -vR --ch", "--child"),
            ("item -vr --ch", "--child"),
            ("item -RS --so", "--sort"),
            ("item -RF a", "asc"),
            ("item -vA p", "print"),
            ("item -As", "-Ashow"),
            ("item -A=s", "-A=show"),
            ("item -RFa", "-RFasc"),
            ("item -vz --ch", ""),
        ] {
            let mut out = vec![];
            let args = ["demo", "--", "demo"].into_iter().chain(path.split(' '));
            assert_eq!(
                app().run_from(args, &mut out, Vec::new()),
                ExitCode::SUCCESS
            );
            let actual = String::from_utf8(out).unwrap();
            if actual != expected {
                failures.push((path, actual));
            }
        }
        let mut out = vec![];
        assert_eq!(
            app().run_from(["demo", "--", "demo", "hidden", ""], &mut out, Vec::new()),
            ExitCode::SUCCESS
        );
        assert!(
            !String::from_utf8(out)
                .unwrap()
                .lines()
                .any(|s| matches!(s, "staff" | "private")),
            "{failures:?}"
        );
        assert!(failures.is_empty(), "{failures:?}");
        return;
    }
    let mut failures = vec![];
    for shell in ["bash", "zsh", "fish", "powershell"] {
        if !Command::new(env::current_exe().unwrap())
            .args(["--exact", "public_candidates"])
            .env("DEMO_COMPLETE", shell)
            .status()
            .unwrap()
            .success()
        {
            failures.push(shell);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[cfg(target_os = "linux")]
fn interactive_bash() {
    use std::{io::Write, process::Stdio};
    let tmp = tempfile::tempdir().unwrap();
    let mut script = vec![];
    assert_eq!(
        app().run_from(["demo", "completion", "bash"], &mut script, Vec::new()),
        ExitCode::SUCCESS
    );
    let mut bash = Command::new("bash")
        .args(["--noprofile", "--norc", "-i"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", tmp.path())
        .env("TEST", env::current_exe().unwrap())
        .current_dir(tmp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    script.extend_from_slice(
        r#"
demo() {
    if [[ $DEMO_COMPLETE == bash ]]; then
        local IFS=$'\037'
        DEMO_ARGS="$*" "$TEST" --exact public_candidates 2>&1 >/dev/null
    else
        printf '<%s>' "$@"
        echo
    fi
}
breaks=$COMP_WORDBREAKS
[[ $breaks == *"="* ]] || exit 1
demo plain --act=d<TAB>
demo item   --action=p<TAB>
demo item --act=d<TAB>
demo item --action=d<TAB>
demo item --act="p<TAB>
demo item -A=p<TAB>
demo item -vR --ch<TAB>
demo item --mode=<TAB>
demo item --act=p<TAB>
demo item --mode=p<TAB>
demo item --action='p<TAB>
demo item --action=show -vR --ch<TAB>
demo item --caption t<TAB>
demo item --caption=t<TAB>
demo item --caption "two w<TAB>
demo item --caption 'two w<TAB>
demo item --caption="two w<TAB>
demo item --caption='two w<TAB>
demo item --caption="two words" --mode=p<TAB>
demo item --mode= d<TAB>
demo item --note O<TAB>
demo item --note="O<TAB>
demo item --note='O<TAB>
[[ $breaks == "$COMP_WORDBREAKS" ]]
exit $?
"#
        .replace("<TAB>", "\t")
        .as_bytes(),
    );
    bash.stdin.take().unwrap().write_all(&script).unwrap();
    let output = bash.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            "<plain><--act=d>",
            "<item><--action=print>",
            "<item><--act=d>",
            "<item><--action=d>",
            "<item><--act=print>",
            "<item><-A=print>",
            "<item><-vR><--child>",
            "<item><--mode=print>",
            "<item><--act=print>",
            "<item><--mode=print>",
            "<item><--action=print>",
            "<item><--action=show><-vR><--child>",
            "<item><--caption><two words>",
            "<item><--caption=two words>",
            "<item><--caption><two words>",
            "<item><--caption><two words>",
            "<item><--caption=two words>",
            "<item><--caption=two words>",
            "<item><--caption=two words><--mode=print>",
            "<item><--mode=><display>",
            r#"<item><--note><O'Brien "$HOME" \file>"#,
            r#"<item><--note=O'Brien "$HOME" \file>"#,
            r#"<item><--note=O'Brien "$HOME" \file>"#,
        ],
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[cfg(target_os = "linux")]
fn powershell_replacements() {
    use std::{fs, os::unix::fs::PermissionsExt};

    let tmp = tempfile::tempdir().unwrap();
    let demo = tmp.path().join("demo");
    fs::write(
        &demo,
        r#"#!/bin/bash
[[ $DEMO_COMPLETE == powershell ]] || exit 1
IFS=$'\037'
DEMO_ARGS="$*" exec "$TEST" --exact public_candidates 2>&1 >/dev/null
"#,
    )
    .unwrap();
    fs::set_permissions(demo, fs::Permissions::from_mode(0o700)).unwrap();
    let mut script = vec![];
    assert_eq!(
        app().run_from(
            ["demo", "completion", "powershell"],
            &mut script,
            Vec::new()
        ),
        ExitCode::SUCCESS
    );
    script.extend_from_slice(
        br#"
$ErrorActionPreference = 'Stop'
foreach ($case in @(
    @('caption', 't', 'two words'),
    @('caption', "'two w", 'two words'),
    @('caption', '"two w', 'two words'),
    @('note', 'O', 'O''Brien "$HOME" \file')
)) {
    $option, $prefix, $value = $case
    foreach ($separator in @(' ', '=')) {
        $line = "demo item --$option$separator$prefix"
        $result = [System.Management.Automation.CommandCompletion]::CompleteInput($line, $line.Length, $null)
        if ($result.CompletionMatches.Count -ne 1) { throw $line }
        $after = $line.Remove($result.ReplacementIndex, $result.ReplacementLength).Insert(
            $result.ReplacementIndex, $result.CompletionMatches[0].CompletionText)
        $tokens = $errors = $null
        $ast = [System.Management.Automation.Language.Parser]::ParseInput($after, [ref]$tokens, [ref]$errors)
        $argv = $ast.EndBlock.Statements[0].PipelineElements[0].CommandElements.Value
        $expected = if ($separator -eq '=') { "demo|item|--$option=$value" } else { "demo|item|--$option|$value" }
        if ($errors.Count -or ($argv -join '|') -cne $expected -or $env:DEMO_COMPLETE) { throw $after }
    }
}
"#,
    );
    fs::write(tmp.path().join("probe.ps1"), script).unwrap();
    let path = env::var_os("PATH").unwrap_or_default();
    let paths = std::iter::once(tmp.path().to_owned()).chain(env::split_paths(&path));
    let output = Command::new("pwsh")
        .args(["-NoProfile", "-NonInteractive", "-File", "probe.ps1"])
        .env_clear()
        .env("HOME", tmp.path())
        .env("PATH", env::join_paths(paths).unwrap())
        .env("TEST", env::current_exe().unwrap())
        .current_dir(tmp.path())
        .output();
    if matches!(&output, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        return;
    }
    let output = output.unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
