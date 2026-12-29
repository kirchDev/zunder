use std::{
    env,
    ffi::OsStr,
    fs,
    process::{Command, ExitCode},
};
use zunder::{App, Outcome};
use zunder_diagnostic::Diagnostic;
use zunder_registry::*;
use zunder_term::{ColorEnv, Level, ReportOptions, Reporter};

#[derive(clap::Subcommand)]
enum Action {
    Probe { outcome: String },
}

fn product(tool: &str, invalid: bool) -> Result<Registry, String> {
    let (prefix, link) = match tool {
        "oak" => ("OAK", "https://oak.invalid/#Code"),
        "elm" => ("ELM", "https://elm.invalid/error"),
        _ => unreachable!(),
    };
    let token = Variable {
        name: "<TOOL>_TOKEN",
        values: "credential",
        sensitive: true,
        unset: "anonymous",
        empty: "anonymous",
        exception: "none",
        ..LOG
    };
    let mut vars = vec![NO_COLOR, FORCE_COLOR, TERM, LOG, token];
    if invalid {
        vars.push(token);
    }
    Registry::resolve(tool, prefix, &vars, &STANDARD, &[("E.01", link)])
}

fn main() -> ExitCode {
    let arg = env::args().nth(1);
    let Some(tool @ ("oak" | "elm")) = arg.as_deref() else {
        std::thread::scope(|scope| {
            for name in ["oak", "elm"] {
                scope.spawn(move || verify(name));
            }
        });
        return ExitCode::SUCCESS;
    };
    let app = App::new("sample", "1", |Action::Probe { outcome }, globals| {
        let registry = match product(tool, outcome == "invalid") {
            Ok(valid) => valid,
            Err(error) => return Outcome::Error(error),
        };
        let prefix = tool.to_ascii_uppercase();
        let read = |key: &str| {
            println!("{key}");
            env::var_os(key)
        };
        let key = format!("{prefix}_TOKEN");
        let token = read(&key).filter(|value| !value.is_empty());
        let secrets = registry.sensitive(Reader::Binary, |name| {
            token.as_deref().filter(|_| name == key)
        });
        let mut reporter = Reporter::new(
            std::io::stderr(),
            ReportOptions {
                sensitive: &secrets,
                log: read(&format!("{prefix}_LOG")).as_deref(),
                color_env: ColorEnv {
                    no_color: read("NO_COLOR").as_deref(),
                    force_color: read("FORCE_COLOR").as_deref(),
                    term: read("TERM").as_deref(),
                },
                ..globals.into()
            },
        )
        .unwrap();
        let identity = token
            .as_deref()
            .unwrap_or(OsStr::new("anonymous"))
            .to_string_lossy();
        reporter
            .log(Level::Debug, &format!("probe {identity}"))
            .unwrap();
        let diagnostic = Diagnostic::new("E.01", "sample", "help");
        let link = diagnostic.doc_link(|code| registry.link(code)).unwrap();
        let miss = Diagnostic::new("E.1", "sample", "help");
        assert_eq!(miss.doc_link(|code| registry.link(code)), None);
        let (environment, exits) = registry.references();
        fs::write("environment.md", environment).unwrap();
        fs::write("exits.md", exits).unwrap();
        fs::write("link", link).unwrap();
        match outcome.as_str() {
            "success" => Outcome::Success(String::new()),
            "finding" => Outcome::Finding(String::new()),
            "error" => Outcome::Error("error\n".into()),
            "abort" => Outcome::Abort("abort\n".into()),
            _ => unreachable!(),
        }
    });
    app.run_from(env::args_os().skip(1), std::io::stdout(), std::io::stderr())
}

fn verify(tool: &str) {
    let root = tempfile::tempdir().unwrap();
    let prefix = tool.to_ascii_uppercase();
    let secret = format!("{tool}-synthetic-secret");
    let run = |outcome: &str, token: Option<&str>| {
        let output = Command::new(env::current_exe().unwrap())
            .env_clear()
            .current_dir(root.path())
            .args([tool, "-vv", "probe", outcome])
            .envs(token.map(|value| (format!("{prefix}_TOKEN"), value)))
            .env(format!("{prefix}_LOG"), "false")
            .env("NO_COLOR", "0")
            .env("FORCE_COLOR", "1")
            .output()
            .unwrap();
        for bytes in [&output.stdout, &output.stderr] {
            assert!(!String::from_utf8_lossy(bytes).contains(&secret));
        }
        output
    };
    let pages = || {
        ["environment.md", "exits.md", "link"]
            .map(|file| fs::read_to_string(root.path().join(file)).unwrap())
    };
    let anonymous = |token| {
        let output = run("success", token);
        assert_eq!(output.status.code(), Some(0), "{tool} anonymous probe");
        assert_eq!(output.stderr, b"debug: probe anonymous\n");
        pages()
    };
    let original = anonymous(None);
    assert_eq!(anonymous(Some("")), original);
    assert!(original[0].contains(&format!(
        "| {prefix}_TOKEN | Binary | credential | anonymous | anonymous | yes | none |"
    )));
    let mut evidence = Evidence::default();
    for meaning in ["success", "finding", "error", "abort"] {
        let output = run(meaning, Some(&secret));
        evidence.exit(
            "standard",
            "all",
            meaning,
            output.status.code().unwrap().try_into().unwrap(),
        );
        evidence.reads.extend(
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .map(String::from),
        );
        assert!(output.stderr.starts_with(b"debug: probe [redacted]\n"));
        let current = pages();
        assert!(current.iter().all(|text| !text.contains(&secret)));
        assert_eq!(original, current);
    }
    product(tool, false)
        .unwrap()
        .check(Some(&evidence), None)
        .unwrap();
    assert!(!original[0].contains(if tool == "oak" { "ELM_" } else { "OAK_" }));
    assert_eq!(
        original[2],
        if tool == "oak" {
            "https://oak.invalid/#Code"
        } else {
            "https://elm.invalid/error"
        }
    );
    assert_eq!(run("invalid", Some(&secret)).status.code(), Some(2));
    assert_eq!(pages(), original);
}
